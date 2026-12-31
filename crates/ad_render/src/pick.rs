//! What lies under a finger or the mouse, for the editor.

use std::sync::atomic::{AtomicBool, Ordering};

use ad_core::{Mat4, Vec3};
use ad_world::{Actor, ActorId, ComponentKind, World};

use crate::gpu_types::Vertex;
use crate::renderer::AfterDayRenderer;

static WANTED: AtomicBool = AtomicBool::new(false);

/// Meshes that are loaded from now on can be picked. A game has no need for it and saves the
/// memory.
pub fn keep_shapes() {
    WANTED.store(true, Ordering::Relaxed);
}

/// Half the size of what stands for a lamp, a camera or a sound, in metres.
const SMALL: f32 = 0.3;

pub struct Shape {
    min: Vec3,
    max: Vec3,
    points: Vec<[f32; 3]>,
    triangles: Vec<u32>,
}

impl Shape {
    pub(crate) fn of(vertices: &[Vertex], indices: &[u32]) -> Option<Self> {
        if !WANTED.load(Ordering::Relaxed) || vertices.is_empty() {
            return None;
        }
        let points: Vec<[f32; 3]> = vertices.iter().map(|v| v.position).collect();
        let all = || points.iter().map(|p| Vec3::from(*p));
        Some(Self {
            min: all().fold(Vec3::INFINITY, Vec3::min),
            max: all().fold(Vec3::NEG_INFINITY, Vec3::max),
            points,
            triangles: indices.to_vec(),
        })
    }

    /// How many times `dir` it is from `from` to the nearest triangle.
    fn hit(&self, from: Vec3, dir: Vec3) -> Option<f32> {
        // A flat mesh has a box without a height.
        box_hit(self.min - 1e-3, self.max + 1e-3, from, dir)?;
        let point = |i: u32| Vec3::from(self.points[i as usize]);
        let corners = self.triangles.chunks_exact(3);
        let hits = corners.filter_map(|t| triangle_hit([point(t[0]), point(t[1]), point(t[2])], from, dir));
        hits.min_by(f32::total_cmp)
    }
}

fn box_hit(min: Vec3, max: Vec3, from: Vec3, dir: Vec3) -> Option<f32> {
    let (a, b) = ((min - from) / dir, (max - from) / dir);
    let near = a.min(b).max_element().max(0.0);
    let far = a.max(b).min_element();
    (near <= far).then_some(near)
}

/// Möller and Trumbore's way, from both sides.
fn triangle_hit([a, b, c]: [Vec3; 3], from: Vec3, dir: Vec3) -> Option<f32> {
    let (ab, ac) = (b - a, c - a);
    let p = dir.cross(ac);
    let det = ab.dot(p);
    if det == 0.0 {
        return None;
    }
    let to = from - a;
    let u = to.dot(p) / det;
    let q = to.cross(ab);
    let v = dir.dot(q) / det;
    let t = ac.dot(q) / det;
    (u >= 0.0 && v >= 0.0 && u + v <= 1.0 && t > 0.0).then_some(t)
}

impl AfterDayRenderer {
    /// The nearest actor on a ray, and how far away it is.
    pub fn pick(&self, world: &World, from: Vec3, dir: Vec3) -> Option<(ActorId, f32)> {
        let dir = dir.normalize_or_zero();
        let there = world.actors.iter().filter(|a| a.enabled && !a.pending_destroy);
        let hits = there.filter_map(|actor| Some((actor.id, self.actor_hit(actor, from, dir)?)));
        hits.min_by(|a, b| a.1.total_cmp(&b.1))
    }

    fn actor_hit(&self, actor: &Actor, from: Vec3, dir: Vec3) -> Option<f32> {
        let mut nearest: Option<f32> = None;
        let mut has_body = false;
        for comp in actor.components.iter().filter(|c| c.active) {
            let back = actor.component_world_matrix(comp).inverse();
            // Not of length 1 there, so that distances stay those of the world.
            let (at, along) = (back.transform_point3(from), back.transform_vector3(dir));
            let hit = match &comp.kind {
                ComponentKind::StaticMesh(sm) if sm.scene.visible => {
                    has_body = true;
                    let shape = self.mesh_of(sm).and_then(|mesh| mesh.shape.as_ref());
                    shape.and_then(|shape| shape.hit(at, along))
                }
                ComponentKind::Terrain(terrain) if terrain.scene.visible => {
                    has_body = true;
                    let hit = terrain.raycast_local(at, along.normalize_or_zero(), 5000.0);
                    hit.map(|hit| hit.distance(at) / along.length().max(1e-6))
                }
                // They fill the view and would always be the nearest.
                ComponentKind::Ocean(_) => {
                    has_body = true;
                    None
                }
                _ => None,
            };
            nearest = match (nearest, hit) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            };
        }
        if has_body {
            return nearest;
        }
        let middle = actor.root_transform.position;
        box_hit(middle - SMALL, middle + SMALL, from, dir).filter(|t| *t > 0.0)
    }

    /// The middle and the radius of all that an actor shows.
    pub fn actor_sphere(&self, actor: &Actor) -> (Vec3, f32) {
        let mut corners = Vec::new();
        for comp in actor.components.iter().filter(|c| c.active) {
            let model = actor.component_world_matrix(comp);
            let mut add = |min: Vec3, max: Vec3| corners.extend(box_corners(model, min, max));
            match &comp.kind {
                ComponentKind::StaticMesh(sm) => {
                    if let Some(shape) = self.mesh_of(sm).and_then(|mesh| mesh.shape.as_ref()) {
                        add(shape.min, shape.max);
                    }
                }
                ComponentKind::Terrain(terrain) => {
                    let half = terrain.size_xz * 0.5;
                    add(Vec3::new(-half, 0.0, -half), Vec3::new(half, 0.0, half));
                }
                _ => {}
            }
        }
        if corners.is_empty() {
            return (actor.root_transform.position, SMALL);
        }
        let min = corners.iter().copied().fold(Vec3::INFINITY, Vec3::min);
        let max = corners.iter().copied().fold(Vec3::NEG_INFINITY, Vec3::max);
        ((min + max) * 0.5, (max - min).length() * 0.5)
    }
}

fn box_corners(model: Mat4, min: Vec3, max: Vec3) -> impl Iterator<Item = Vec3> {
    (0..8).map(move |i| {
        let pick = |bit: u32, low: f32, high: f32| if i & bit == 0 { low } else { high };
        model.transform_point3(Vec3::new(pick(1, min.x, max.x), pick(2, min.y, max.y), pick(4, min.z, max.z)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rays_hit_triangles_from_both_sides_and_miss_beside_them() {
        let corners = [Vec3::ZERO, Vec3::X, Vec3::Y];
        let from = Vec3::new(0.2, 0.2, 3.0);
        assert!((triangle_hit(corners, from, Vec3::NEG_Z).unwrap() - 3.0).abs() < 1e-5);
        let behind = Vec3::new(0.2, 0.2, -2.0);
        assert!((triangle_hit(corners, behind, Vec3::Z).unwrap() - 2.0).abs() < 1e-5);
        assert_eq!(triangle_hit(corners, from, Vec3::Z), None);
        assert_eq!(triangle_hit(corners, Vec3::new(0.8, 0.8, 3.0), Vec3::NEG_Z), None);
    }

    #[test]
    fn a_ray_enters_a_box_or_starts_in_it() {
        let hit = |from| box_hit(Vec3::splat(-1.0), Vec3::splat(1.0), from, Vec3::NEG_Z);
        assert_eq!(hit(Vec3::new(0.0, 0.0, 5.0)), Some(4.0));
        assert_eq!(hit(Vec3::ZERO), Some(0.0));
        assert_eq!(hit(Vec3::new(3.0, 0.0, 5.0)), None);
    }
}
