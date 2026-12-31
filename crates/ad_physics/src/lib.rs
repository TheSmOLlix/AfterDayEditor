use std::collections::HashMap;

use ad_core::{EulerRot, FastMap, FastSet, Quat, Vec3};
use ad_world::{
    ActorId, ColliderShape, ComponentKind, RigidBodyComponent, RigidBodyMode, TerrainComponent,
    World,
};
use rapier3d::parry::utils::Array2;
use rapier3d::prelude::*;

mod mesh_collision;
mod nav;
mod player;

pub struct RaycastHit {
    pub actor_id: ActorId,
    pub distance: f32,
    pub point: Vec3,
    pub normal: Vec3,
}

struct BodyRecord {
    body: RigidBodyHandle,
    collider: ColliderHandle,
    mode: RigidBodyMode,
    shape: ColliderShape,
    half_extents: Vec3,
    scale: Vec3,
    mass: f32,
    friction: f32,
    restitution: f32,
    linear_damping: f32,
    lock_rotation: bool,
    is_trigger: bool,
    mesh_path: String,
    /// Where the actor was when the body was last brought there, or it by the body.
    at: ad_core::Transform,
}

impl BodyRecord {
    fn matches(&self, rb: &RigidBodyComponent, scale: Vec3, remote: bool) -> bool {
        self.mode == effective_mode(rb.mode, remote)
            && self.shape == rb.shape
            && (self.half_extents - rb.half_extents).length_squared() < 1e-6
            && (self.scale - scale).length_squared() < 1e-6
            && (self.mass - rb.mass).abs() < 1e-5
            && (self.friction - rb.friction).abs() < 1e-5
            && (self.restitution - rb.restitution).abs() < 1e-5
            && (self.linear_damping - rb.linear_damping).abs() < 1e-5
            && self.lock_rotation == rb.lock_rotation
            && self.is_trigger == rb.is_trigger
            && self.mesh_path == rb.mesh_path
    }
}

/// Wireframe of one collider, for the editor overlay.
#[derive(Debug, Clone)]
pub struct DebugCollider {
    pub actor_id: ActorId,
    pub center: Vec3,
    pub half_extents: Vec3,
    pub trigger: bool,
}

struct TerrainBodyRecord {
    body: RigidBodyHandle,
    collider: ColliderHandle,
    revision: u64,
    pos: Vec3,
    rot: Quat,
    scale: Vec3,
}

impl TerrainBodyRecord {
    fn matches(&self, revision: u64, pos: Vec3, rot: Quat, scale: Vec3) -> bool {
        self.revision == revision
            && (self.pos - pos).length_squared() < 1e-6
            && self.rot.angle_between(rot) < 1e-5
            && (self.scale - scale).length_squared() < 1e-6
    }
}

pub struct PhysicsRuntime {
    world: PhysicsWorld,
    actor_bodies: FastMap<ActorId, BodyRecord>,
    terrain_colliders: FastMap<ActorId, TerrainBodyRecord>,
    collider_to_actor: FastMap<ColliderHandle, ActorId>,
    mesh_paths: HashMap<uuid::Uuid, std::path::PathBuf>,
    implicit_meshes: FastMap<ActorId, BodyRecord>,
    accumulator: f32,
}

impl Default for PhysicsRuntime {
    fn default() -> Self {
        Self::new()
    }
}

impl PhysicsRuntime {
    pub fn new() -> Self {
        Self {
            world: PhysicsWorld::new(),
            actor_bodies: Default::default(),
            terrain_colliders: Default::default(),
            collider_to_actor: Default::default(),
            mesh_paths: HashMap::new(),
            implicit_meshes: Default::default(),
            accumulator: 0.0,
        }
    }

    pub fn set_mesh_paths(&mut self, paths: HashMap<uuid::Uuid, std::path::PathBuf>) {
        self.mesh_paths = paths;
    }

    pub fn reset(&mut self) {
        self.world = PhysicsWorld::new();
        self.actor_bodies.clear();
        self.terrain_colliders.clear();
        self.implicit_meshes.clear();
        self.collider_to_actor.clear();
        self.accumulator = 0.0;
    }

    /// Axis-aligned boxes around every live collider.
    pub fn debug_colliders(&self) -> Vec<DebugCollider> {
        let mut out = Vec::new();
        for (id, rec) in self
            .actor_bodies
            .iter()
            .chain(self.implicit_meshes.iter())
        {
            if let Some(collider) = self.world.colliders.get(rec.collider) {
                let aabb = collider.compute_aabb();
                let mins = aabb.mins;
                let maxs = aabb.maxs;
                out.push(DebugCollider {
                    actor_id: *id,
                    center: Vec3::new(
                        (mins.x + maxs.x) * 0.5,
                        (mins.y + maxs.y) * 0.5,
                        (mins.z + maxs.z) * 0.5,
                    ),
                    half_extents: Vec3::new(
                        (maxs.x - mins.x) * 0.5,
                        (maxs.y - mins.y) * 0.5,
                        (maxs.z - mins.z) * 0.5,
                    ),
                    trigger: rec.is_trigger,
                });
            }
        }
        out
    }

    pub fn sync_from_world(&mut self, world: &mut World) {
        // A big level is many megabytes, and nearly all of it stays as it is: one look at every
        // actor finds the few there is something to do for.
        let mut todo = Vec::new();
        // How many of the bodies there are still wanted.
        let (mut bodies_kept, mut terrains_kept, mut implicit_kept) = (0, 0, 0);
        let mut stale_ids = Vec::new();
        let mut stale_terrains = Vec::new();
        for (index, actor) in world.actors.iter().enumerate() {
            if !actor.enabled || actor.pending_destroy {
                continue;
            }
            let mut changed = false;
            if let Some((t, t_pos, t_rot, t_scale)) = actor_terrain(actor) {
                changed = match self.terrain_colliders.get(&actor.id) {
                    Some(rec) => {
                        terrains_kept += 1;
                        let same = rec.matches(t.revision.max(1), t_pos, t_rot, t_scale);
                        if !same {
                            stale_terrains.push(actor.id);
                        }
                        !same
                    }
                    None => true,
                };
            }
            if let Some(rb) = actor_rigid_body(actor) {
                changed |= match self.actor_bodies.get(&actor.id) {
                    Some(rec) => {
                        bodies_kept += 1;
                        let scale = actor.root_transform.scale.abs().max(Vec3::splat(0.01));
                        if rec.matches(rb, scale, actor.remote) {
                            rec.at != actor.root_transform
                                || rb.pending_linear_velocity.is_some()
                                || rb.pending_impulse != Vec3::ZERO
                        } else {
                            stale_ids.push(actor.id);
                            true
                        }
                    }
                    None => true,
                };
            } else if collides_as_it_looks(actor) {
                changed |= match self.implicit_meshes.get(&actor.id) {
                    Some(rec) => {
                        implicit_kept += 1;
                        rec.at != actor.root_transform
                    }
                    None => true,
                };
            }
            if changed {
                todo.push(index);
            }
        }

        // Bodies of actors that are gone, or that no longer want one.
        let live = |wanted: fn(&ad_world::Actor) -> bool| -> FastSet<ActorId> {
            let actors = world.actors.iter().filter(|a| a.enabled && !a.pending_destroy);
            actors.filter(|a| wanted(a)).map(|a| a.id).collect()
        };
        if bodies_kept < self.actor_bodies.len() {
            let live = live(|a| actor_rigid_body(a).is_some());
            stale_ids.extend(self.actor_bodies.keys().filter(|id| !live.contains(id)));
        }
        if terrains_kept < self.terrain_colliders.len() {
            let live = live(|a| actor_terrain(a).is_some());
            stale_terrains.extend(self.terrain_colliders.keys().filter(|id| !live.contains(id)));
        }
        let mut stale_implicit: Vec<ActorId> = Vec::new();
        if implicit_kept < self.implicit_meshes.len() {
            let live = live(|a| actor_rigid_body(a).is_none() && collides_as_it_looks(a));
            stale_implicit.extend(self.implicit_meshes.keys().filter(|id| !live.contains(id)));
        }

        let just_loaded = self.actor_bodies.is_empty() && self.terrain_colliders.is_empty();
        let mut new_loose = false;
        let mut had_topology_change = !stale_ids.is_empty() || !stale_terrains.is_empty();

        for id in stale_ids {
            if let Some(rec) = self.actor_bodies.remove(&id) {
                self.collider_to_actor.remove(&rec.collider);
                self.world.remove_body(rec.body);
            }
        }
        for id in stale_terrains {
            if let Some(rec) = self.terrain_colliders.remove(&id) {
                self.collider_to_actor.remove(&rec.collider);
                self.world.remove_body(rec.body);
            }
        }
        for id in stale_implicit {
            if let Some(rec) = self.implicit_meshes.remove(&id) {
                self.collider_to_actor.remove(&rec.collider);
                self.world.remove_body(rec.body);
            }
        }

        for index in todo {
            let actor = &mut world.actors[index];
            let actor_id = actor.id;

            if let Some((t, t_pos, t_rot, t_scale)) = actor_terrain(actor) {
                if !self.terrain_colliders.contains_key(&actor_id) {
                    let res = t.resolution.clamp(17, 257) as usize;
                    let heights = Array2::from_fn(res, res, |i, j| {
                        t.height_at_grid(j as u32, i as u32)
                    });
                    let col_builder = ColliderBuilder::heightfield(
                        heights,
                        Vector::new(t.size_xz * t_scale.x, t_scale.y, t_size_z(t) * t_scale.z),
                    )
                    .friction(0.85)
                    .restitution(0.05);
                    let rb_builder =
                        RigidBodyBuilder::fixed().translation(Vector::new(t_pos.x, t_pos.y, t_pos.z));
                    let (bh, ch) = self.world.insert(rb_builder, col_builder);
                    if let Some(body) = self.world.bodies.get_mut(bh) {
                        body.set_rotation(
                            Rotation::from_xyzw(t_rot.x, t_rot.y, t_rot.z, t_rot.w),
                            false,
                        );
                    }
                    self.collider_to_actor.insert(ch, actor_id);
                    self.terrain_colliders.insert(
                        actor_id,
                        TerrainBodyRecord {
                            body: bh,
                            collider: ch,
                            revision: t.revision.max(1),
                            pos: t_pos,
                            rot: t_rot,
                            scale: t_scale,
                        },
                    );
                    had_topology_change = true;
                }
            }

            let pos = actor.root_transform.position;
            let q = actor.root_transform.rotation_quat();
            let scale = actor.root_transform.scale.abs().max(Vec3::splat(0.01));
            let remote = actor.remote;

            let at = actor.root_transform;
            if actor_rigid_body(actor).is_none() {
                if collides_as_it_looks(actor) {
                    if let Some(path) = actor.primary_mesh().and_then(|mesh| {
                        mesh.mesh_asset
                            .and_then(|id| self.mesh_paths.get(&id.0).cloned())
                    }) {
                    if !self.implicit_meshes.contains_key(&actor_id) {
                        if let Ok(mesh) = mesh_collision::load_collision_mesh(&path) {
                            let points: Vec<Vector> = mesh
                                .points
                                .iter()
                                .map(|p| Vector::new(p.x * scale.x, p.y * scale.y, p.z * scale.z))
                                .collect();
                            let builder = ColliderBuilder::trimesh(points.clone(), mesh.indices)
                                .ok()
                                .or_else(|| ColliderBuilder::convex_hull(&points))
                                .unwrap_or_else(|| ColliderBuilder::cuboid(0.5, 0.5, 0.5))
                                .friction(0.7);
                            let rb_builder = RigidBodyBuilder::fixed()
                                .translation(Vector::new(pos.x, pos.y, pos.z));
                            let (bh, ch) = self.world.insert(rb_builder, builder);
                            if let Some(body) = self.world.bodies.get_mut(bh) {
                                body.set_rotation(Rotation::from_xyzw(q.x, q.y, q.z, q.w), false);
                            }
                            self.collider_to_actor.insert(ch, actor_id);
                            self.implicit_meshes.insert(
                                actor_id,
                                BodyRecord {
                                    body: bh,
                                    collider: ch,
                                    mode: RigidBodyMode::Fixed,
                                    shape: ColliderShape::Trimesh,
                                    half_extents: Vec3::splat(0.5),
                                    scale,
                                    mass: 1.0,
                                    friction: 0.7,
                                    restitution: 0.0,
                                    linear_damping: 0.0,
                                    lock_rotation: true,
                                    is_trigger: false,
                                    mesh_path: path.display().to_string(),
                                    at,
                                },
                            );
                            had_topology_change = true;
                        }
                    } else if let Some(rec) = self.implicit_meshes.get_mut(&actor_id) {
                        rec.at = at;
                        place_fixed(&mut self.world.bodies, rec.body, pos, q);
                    }
                }
                }
                continue;
            }

            let mesh_path = actor_rigid_body(actor)
                .and_then(|rb| mesh_path_of(actor, rb, &self.mesh_paths));
            let Some(rb) = actor_rigid_body_mut(actor) else {
                continue;
            };

            let mode = effective_mode(rb.mode, remote);
            if !self.actor_bodies.contains_key(&actor_id) {
                let mut rb_builder = match mode {
                    RigidBodyMode::Fixed => RigidBodyBuilder::fixed(),
                    RigidBodyMode::Dynamic => RigidBodyBuilder::dynamic(),
                    RigidBodyMode::Kinematic => RigidBodyBuilder::kinematic_position_based(),
                }
                .translation(Vector::new(pos.x, pos.y, pos.z))
                .linear_damping(rb.linear_damping);
                if rb.lock_rotation {
                    rb_builder = rb_builder.lock_rotations();
                }

                let he = rb.half_extents.abs().max(Vec3::splat(0.01)) * scale;
                let col_builder = collider_builder(rb, he, scale, mesh_path.as_deref())
                    .mass(rb.mass.max(0.01))
                    .friction(rb.friction)
                    .restitution(rb.restitution)
                    .sensor(rb.is_trigger);
                // Players and what scripts move are kinematic, and most volumes are fixed. The
                // physics library would not look at such a pair.
                let col_builder = if rb.is_trigger {
                    col_builder.active_collision_types(
                        ActiveCollisionTypes::default()
                            | ActiveCollisionTypes::KINEMATIC_FIXED
                            | ActiveCollisionTypes::KINEMATIC_KINEMATIC,
                    )
                } else {
                    col_builder
                };

                let (bh, ch) = self.world.insert(rb_builder, col_builder);
                had_topology_change = true;
                new_loose |= mode == RigidBodyMode::Dynamic;
                if let Some(body) = self.world.bodies.get_mut(bh) {
                    body.set_rotation(Rotation::from_xyzw(q.x, q.y, q.z, q.w), false);
                }
                self.collider_to_actor.insert(ch, actor_id);
                self.actor_bodies.insert(
                    actor_id,
                    BodyRecord {
                        body: bh,
                        collider: ch,
                        mode,
                        shape: rb.shape,
                        half_extents: rb.half_extents,
                        scale,
                        mass: rb.mass,
                        friction: rb.friction,
                        restitution: rb.restitution,
                        linear_damping: rb.linear_damping,
                        lock_rotation: rb.lock_rotation,
                        is_trigger: rb.is_trigger,
                        mesh_path: rb.mesh_path.clone(),
                        at,
                    },
                );
            }

            if let Some(rec) = self.actor_bodies.get_mut(&actor_id) {
                let before = std::mem::replace(&mut rec.at, at);
                let bodies = &mut self.world.bodies;
                match mode {
                    RigidBodyMode::Fixed => place_fixed(bodies, rec.body, pos, q),
                    RigidBodyMode::Kinematic => {
                        if let Some(body) = bodies.get_mut(rec.body) {
                            let (to, turn) = place(pos, q);
                            body.set_next_kinematic_translation(to);
                            body.set_next_kinematic_rotation(turn);
                        }
                    }
                    RigidBodyMode::Dynamic => {
                        if let Some(body) = bodies.get_mut(rec.body) {
                            // A script has put it somewhere else.
                            let (to, turn) = place(pos, q);
                            if before.position != pos {
                                body.set_translation(to, true);
                            }
                            if before.rotation_deg != at.rotation_deg {
                                body.set_rotation(turn, true);
                            }
                            if let Some(vel) = rb.pending_linear_velocity.take() {
                                body.set_linvel(Vector::new(vel.x, vel.y, vel.z), true);
                            }
                            let imp = std::mem::take(&mut rb.pending_impulse);
                            if imp.length_squared() > 1e-8 {
                                body.apply_impulse(Vector::new(imp.x, imp.y, imp.z), true);
                            }
                        }
                    }
                }
            }
        }

        // Makes a level that was just loaded visible to ray casts and paths before its first
        // step. Later, or with loose bodies, the physics library trips over this shortcut: it
        // loses track of who is asleep. Then new bodies are only missing until the next step.
        if had_topology_change && just_loaded && !new_loose {
            self.world.detect_collisions(&(), &());
        }
    }

    pub fn step_world(&mut self, world: &mut World, dt: f32) {
        self.step_bodies(world, dt);
        for actor in world.actors.iter_mut().filter(|a| a.enabled && !a.pending_destroy) {
            let root = actor.root_transform.to_matrix();
            for comp in actor.components.iter_mut().filter(|c| c.active) {
                match &mut comp.kind {
                    ComponentKind::Strands(strands) => {
                        let matrix = root * strands.scene.relative_transform.to_matrix();
                        let floor = self.floor_below(matrix.transform_point3(Vec3::ZERO));
                        strands.swing(matrix, floor, dt);
                    }
                    ComponentKind::PaintLayer(layer) => layer.dry(dt),
                    ComponentKind::Particles(particles) => {
                        let matrix = root * particles.scene.relative_transform.to_matrix();
                        particles.step(matrix.transform_point3(Vec3::ZERO), dt);
                    }
                    _ => {}
                }
            }
        }
        world.trigger_overlaps = self.collect_triggers();
        self.update_look(world);
    }

    pub fn update_look(&self, world: &mut World) {
        world.look_actor = None;
        world.look_distance = 0.0;
        let Some((pos, rot, _, _, _)) = world.active_camera_transform() else {
            return;
        };
        let dir = rot * Vec3::NEG_Z;
        let me = world.local_player().map(|p| p.id);
        if let Some(hit) = self.look(pos, dir, me) {
            world.look_actor = Some(hit.actor_id);
            world.look_distance = hit.distance;
        }
    }

    /// What somebody sees within reach, but not the own body, which the eyes are in. Trigger
    /// volumes are only seen where nothing solid is.
    pub fn look(&self, eyes: Vec3, dir: Vec3, me: Option<ActorId>) -> Option<RaycastHit> {
        const REACH: f32 = 3.2;
        let me = me.and_then(|id| self.actor_bodies.get(&id)).map(|rec| rec.body);
        let others = |filter: QueryFilter<'static>| match me {
            Some(body) => filter.exclude_rigid_body(body),
            None => filter,
        };
        self.cast(eyes, dir, REACH, others(QueryFilter::default().exclude_sensors()))
            .or_else(|| self.cast(eyes, dir, REACH, others(QueryFilter::default().exclude_solids())))
    }

    fn collect_triggers(&self) -> Vec<(ActorId, ActorId)> {
        let mut pairs = Vec::new();
        for (handle, collider) in self.world.colliders.iter() {
            if !collider.is_sensor() {
                continue;
            }
            let Some(&a) = self.collider_to_actor.get(&handle) else {
                continue;
            };
            for pair in self.world.contact_pairs_with(handle) {
                let other = if pair.collider1 == handle {
                    pair.collider2
                } else {
                    pair.collider1
                };
                if let Some(&b) = self.collider_to_actor.get(&other) {
                    if a != b {
                        pairs.push((a, b));
                    }
                }
            }
            for (h1, _, h2, _, intersecting) in self.world.intersection_pairs_with(handle) {
                if intersecting {
                    let other = if h1 == handle { h2 } else { h1 };
                    if let Some(&b) = self.collider_to_actor.get(&other) {
                        if a != b {
                            pairs.push((a, b));
                        }
                    }
                }
            }
        }
        pairs.sort_by_key(|(a, b)| (a.0, b.0));
        pairs.dedup();
        pairs
    }

    /// Height of the level under a point, or a little above it.
    fn floor_below(&self, point: Vec3) -> Option<f32> {
        let top = point.y + 0.2;
        let ray = Ray::new(
            Vector::new(point.x, top, point.z),
            Vector::new(0.0, -1.0, 0.0),
        );
        let level = QueryFilter::only_fixed().exclude_sensors();
        let (_, distance) = self.world.query_pipeline_with_filter(level).cast_ray(&ray, 3.0, true)?;
        Some(top - distance)
    }

    fn step_bodies(&mut self, world: &mut World, dt: f32) {
        self.sync_from_world(world);

        const FIXED_DT: f32 = 1.0 / 60.0;
        self.accumulator = (self.accumulator + dt.clamp(0.0, 0.1)).min(FIXED_DT * 4.0);
        self.world.integration_parameters.dt = FIXED_DT;
        while self.accumulator >= FIXED_DT {
            self.world.step();
            self.accumulator -= FIXED_DT;
        }

        for (id, rec) in &mut self.actor_bodies {
            if rec.mode != RigidBodyMode::Dynamic {
                continue;
            }
            // What sleeps lies where it lay.
            let Some(body) = self.world.bodies.get(rec.body).filter(|body| !body.is_sleeping()) else {
                continue;
            };
            let Some(actor) = world.find_actor_mut(*id) else {
                continue;
            };
            let t = body.translation();
            actor.root_transform.position = Vec3::new(t.x, t.y, t.z);
            let r = body.rotation();
            let q = Quat::from_xyzw(r.x, r.y, r.z, r.w);
            let (yaw, pitch, roll) = q.to_euler(EulerRot::YXZ);
            actor.root_transform.rotation_deg =
                Vec3::new(pitch.to_degrees(), yaw.to_degrees(), roll.to_degrees());
            rec.at = actor.root_transform;
        }
    }

    pub fn raycast(&self, origin: Vec3, dir: Vec3, max_dist: f32) -> Option<RaycastHit> {
        self.cast(origin, dir, max_dist, QueryFilter::default())
    }

    /// Only what never moves: the ground and buildings, not players or loose things.
    pub fn raycast_solid(&self, origin: Vec3, dir: Vec3, max_dist: f32) -> Option<RaycastHit> {
        self.cast(origin, dir, max_dist, QueryFilter::only_fixed().exclude_sensors())
    }

    /// Only the landscape.
    pub fn raycast_ground(&self, origin: Vec3, dir: Vec3, max_dist: f32) -> Option<RaycastHit> {
        let ground = |_: ColliderHandle, c: &Collider| c.shape().as_heightfield().is_some();
        self.cast(origin, dir, max_dist, QueryFilter::only_fixed().predicate(&ground))
    }

    fn cast(
        &self,
        origin: Vec3,
        dir: Vec3,
        max_dist: f32,
        filter: QueryFilter,
    ) -> Option<RaycastHit> {
        let d = dir.normalize_or_zero();
        if d.length_squared() < 1e-6 {
            return None;
        }
        let ray = Ray::new(
            Vector::new(origin.x, origin.y, origin.z),
            Vector::new(d.x, d.y, d.z),
        );
        let (col, hit) =
            self.world
                .cast_ray_and_get_normal(&ray, max_dist, true, filter)?;
        let actor_id = *self.collider_to_actor.get(&col)?;
        Some(RaycastHit {
            actor_id,
            distance: hit.time_of_impact,
            point: origin + d * hit.time_of_impact,
            normal: Vec3::new(hit.normal.x, hit.normal.y, hit.normal.z),
        })
    }
}

/// A body that another computer simulates is only shown here, so nothing may push it.
fn place(pos: Vec3, q: Quat) -> (Vector, Rotation) {
    (Vector::new(pos.x, pos.y, pos.z), Rotation::from_xyzw(q.x, q.y, q.z, q.w))
}

/// Moves a body that nothing pushes. One that stays where it is must not even be touched: the
/// physics library looks again at every body it hands out.
fn place_fixed(bodies: &mut RigidBodySet, body: RigidBodyHandle, pos: Vec3, q: Quat) {
    let (to, turn) = place(pos, q);
    if bodies.get(body).is_some_and(|b| b.translation() == to && *b.rotation() == turn) {
        return;
    }
    if let Some(body) = bodies.get_mut(body) {
        body.set_translation(to, false);
        body.set_rotation(turn, false);
    }
}

fn effective_mode(mode: RigidBodyMode, remote: bool) -> RigidBodyMode {
    match mode {
        RigidBodyMode::Dynamic if remote => RigidBodyMode::Kinematic,
        mode => mode,
    }
}

fn mesh_path_of(
    actor: &ad_world::Actor,
    rb: &RigidBodyComponent,
    paths: &HashMap<uuid::Uuid, std::path::PathBuf>,
) -> Option<std::path::PathBuf> {
    if !rb.mesh_path.trim().is_empty() {
        return Some(std::path::PathBuf::from(rb.mesh_path.trim()));
    }
    actor.primary_mesh().and_then(|mesh| {
        mesh.mesh_asset
            .and_then(|id| paths.get(&id.0).cloned())
    })
}

fn collider_builder(
    rb: &RigidBodyComponent,
    he: Vec3,
    scale: Vec3,
    mesh_path: Option<&std::path::Path>,
) -> ColliderBuilder {
    match rb.shape {
        ColliderShape::Cuboid => ColliderBuilder::cuboid(he.x, he.y, he.z),
        ColliderShape::Sphere => ColliderBuilder::ball(he.x.max(he.y).max(he.z)),
        ColliderShape::Capsule => {
            ColliderBuilder::capsule_y(he.y.max(0.05), he.x.max(he.z).max(0.05))
        }
        ColliderShape::ConvexHull | ColliderShape::Trimesh => {
            if let Some(path) = mesh_path {
                if let Ok(mesh) = mesh_collision::load_collision_mesh(path) {
                    let points: Vec<Vector> = mesh
                        .points
                        .iter()
                        .map(|p| Vector::new(p.x * scale.x, p.y * scale.y, p.z * scale.z))
                        .collect();
                    if rb.shape == ColliderShape::Trimesh
                        && rb.mode == RigidBodyMode::Fixed
                        && !mesh.indices.is_empty()
                    {
                        if let Ok(builder) = ColliderBuilder::trimesh(points.clone(), mesh.indices) {
                            return builder;
                        }
                    }
                    if let Some(builder) = ColliderBuilder::convex_hull(&points) {
                        return builder;
                    }
                }
            }
            ColliderBuilder::cuboid(he.x, he.y, he.z)
        }
    }
}

/// Whether the shape of its model is solid although nobody gave it a body.
fn collides_as_it_looks(actor: &ad_world::Actor) -> bool {
    actor.primary_mesh().is_some_and(|m| m.mesh_asset.is_some())
        && !actor.tags.iter().any(|t| t == ad_world::actor::NO_COLLISION)
        && !actor.components.iter().any(|c| matches!(c.kind, ComponentKind::Player(_)))
}

fn actor_rigid_body(actor: &ad_world::Actor) -> Option<&RigidBodyComponent> {
    actor.components.iter().find_map(|c| match &c.kind {
        ComponentKind::RigidBody(rb) if c.active => Some(rb),
        _ => None,
    })
}

fn actor_rigid_body_mut(actor: &mut ad_world::Actor) -> Option<&mut RigidBodyComponent> {
    actor.components.iter_mut().find_map(|c| match &mut c.kind {
        ComponentKind::RigidBody(rb) if c.active => Some(rb),
        _ => None,
    })
}

fn t_size_z(t: &TerrainComponent) -> f32 {
    t.size_xz
}

fn actor_terrain(actor: &ad_world::Actor) -> Option<(&TerrainComponent, Vec3, Quat, Vec3)> {
    actor.components.iter().find_map(|c| match &c.kind {
        ComponentKind::Terrain(t) if c.active => {
            let (scale, rot, pos) = actor
                .component_world_matrix(c)
                .to_scale_rotation_translation();
            Some((t, pos, rot, scale.abs().max(Vec3::splat(0.01))))
        }
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_core::Transform;
    use ad_world::Actor;

    fn make_physics_world() -> (World, ActorId, ActorId) {
        let mut world = World::new("PhysicsTest");

        let mut floor = Actor::new("Floor", "AStaticMeshActor")
            .with_transform(Transform::from_position(Vec3::new(0.0, -0.5, 0.0)));
        floor.add_component(
            "FloorBody",
            ComponentKind::RigidBody(RigidBodyComponent {
                mode: RigidBodyMode::Fixed,
                shape: ColliderShape::Cuboid,
                half_extents: Vec3::new(20.0, 0.5, 20.0),
                ..Default::default()
            }),
        );
        let floor_id = world.spawn_actor(floor);

        let mut ball = Actor::new("Ball", "AActor")
            .with_transform(Transform::from_position(Vec3::new(0.0, 3.0, 0.0)));
        ball.add_component(
            "BallBody",
            ComponentKind::RigidBody(RigidBodyComponent {
                mode: RigidBodyMode::Dynamic,
                shape: ColliderShape::Sphere,
                half_extents: Vec3::splat(0.5),
                ..Default::default()
            }),
        );
        let ball_id = world.spawn_actor(ball);
        (world, floor_id, ball_id)
    }

    #[test]
    fn dynamic_body_falls_onto_fixed_floor() {
        let (mut world, _, ball_id) = make_physics_world();
        let mut physics = PhysicsRuntime::new();
        for _ in 0..120 {
            physics.step_world(&mut world, 1.0 / 60.0);
        }
        let y = world.find_actor(ball_id).unwrap().root_transform.position.y;
        assert!(y < 2.0 && y > -0.1, "Expected ball to settle near floor, got y={y}");
    }

    #[test]
    fn raycast_hits_floor_with_upward_normal() {
        let mut world = World::new("RaycastTest");
        let mut floor = Actor::new("Floor", "AStaticMeshActor")
            .with_transform(Transform::from_position(Vec3::new(0.0, -0.5, 0.0)));
        floor.add_component(
            "FloorBody",
            ComponentKind::RigidBody(RigidBodyComponent {
                mode: RigidBodyMode::Fixed,
                shape: ColliderShape::Cuboid,
                half_extents: Vec3::new(20.0, 0.5, 20.0),
                ..Default::default()
            }),
        );
        let floor_id = world.spawn_actor(floor);

        let mut physics = PhysicsRuntime::new();
        physics.sync_from_world(&mut world);
        let hit = physics
            .raycast(Vec3::new(0.0, 5.0, 0.0), Vec3::new(0.0, -1.0, 0.0), 50.0)
            .expect("raycast should hit floor");
        assert_eq!(hit.actor_id, floor_id);
        assert!(hit.normal.y > 0.99, "Expected upward normal, got {:?}", hit.normal);
    }

    #[test]
    fn dynamic_body_lands_on_sculpted_terrain_heightfield() {
        let mut world = World::new("TerrainPhysicsTest");
        let mut terrain = TerrainComponent::new(33, 32.0);
        terrain.apply_brush(
            Vec3::ZERO,
            ad_world::TerrainBrushKind::Sculpt,
            8.0,
            6.0,
            0.3,
            false,
            0.0,
            0,
        );
        let hill_h = terrain.sample_height_local(0.0, 0.0).unwrap();
        assert!(hill_h > 3.0);

        let mut landscape = Actor::new("Landscape", "ALandscape");
        landscape.add_component("Terrain", ComponentKind::Terrain(terrain));
        world.spawn_actor(landscape);

        let mut ball = Actor::new("Ball", "AActor")
            .with_transform(Transform::from_position(Vec3::new(0.0, hill_h + 4.0, 0.0)));
        ball.add_component(
            "BallBody",
            ComponentKind::RigidBody(RigidBodyComponent {
                mode: RigidBodyMode::Dynamic,
                shape: ColliderShape::Sphere,
                half_extents: Vec3::splat(0.5),
                ..Default::default()
            }),
        );
        let ball_id = world.spawn_actor(ball);

        let mut physics = PhysicsRuntime::new();
        for _ in 0..180 {
            physics.step_world(&mut world, 1.0 / 60.0);
        }
        let ball_y = world.find_actor(ball_id).unwrap().root_transform.position.y;
        assert!(
            ball_y >= hill_h + 0.1 && ball_y < hill_h + 1.5,
            "Expected ball to rest on sculpted hill (h={hill_h}), got y={ball_y}"
        );
    }

    #[test]
    fn a_falling_thing_can_be_put_elsewhere_by_a_script_even_when_it_sleeps() {
        let mut world = World::new("Put");
        let body = |mode, half_extents| ComponentKind::RigidBody(RigidBodyComponent { mode, half_extents, ..Default::default() });
        let mut floor = Actor::new("Floor", "AActor");
        floor.root_transform.position.y = -0.5;
        floor.add_component("Body", body(RigidBodyMode::Fixed, Vec3::new(20.0, 0.5, 20.0)));
        world.spawn_actor(floor);
        let mut crate_ = Actor::new("Crate", "AActor");
        crate_.root_transform.position.y = 1.0;
        crate_.add_component("Body", body(RigidBodyMode::Dynamic, Vec3::splat(0.5)));
        let id = world.spawn_actor(crate_);
        let mut physics = PhysicsRuntime::new();
        let place = |w: &World| w.find_actor(id).unwrap().root_transform.position;
        (0..300).for_each(|_| physics.step_world(&mut world, 1.0 / 60.0));
        assert!((place(&world).y - 0.5).abs() < 0.02, "lies at {}", place(&world));

        world.find_actor_mut(id).unwrap().root_transform.position = Vec3::new(5.0, 3.0, 0.0);
        physics.step_world(&mut world, 1.0 / 60.0);
        assert!(place(&world).distance(Vec3::new(5.0, 3.0, 0.0)) < 0.05, "is at {}", place(&world));
        (0..120).for_each(|_| physics.step_world(&mut world, 1.0 / 60.0));
        assert!((place(&world) - Vec3::new(5.0, 0.5, 0.0)).length() < 0.05, "fell to {}", place(&world));

        // The floor goes away: what sleeps on it wakes up.
        world.mark_destroy(world.find_actor_by_name("Floor").unwrap().id);
        world.flush_destroyed();
        (0..60).for_each(|_| physics.step_world(&mut world, 1.0 / 60.0));
        assert!(place(&world).y < -1.0, "still at {}", place(&world));
    }

    #[test]
    fn a_thing_that_was_carried_can_be_dropped_and_is_not_in_the_way() {
        let mut world = World::new("Drop");
        let body = |mode, half: Vec3, mass| {
            ComponentKind::RigidBody(RigidBodyComponent {
                mode,
                half_extents: half,
                mass,
                ..Default::default()
            })
        };
        let mut floor = Actor::new("Floor", "AActor");
        floor.root_transform.position.y = -0.5;
        floor.add_component("Body", body(RigidBodyMode::Fixed, Vec3::new(20.0, 0.5, 20.0), 1.0));
        world.spawn_actor(floor);
        let mut mop = Actor::new("Mop", "AActor");
        mop.root_transform.position = Vec3::new(0.0, 1.5, -1.0);
        mop.add_component("Body", body(RigidBodyMode::Kinematic, Vec3::new(0.05, 0.5, 0.05), 1.0));
        world.spawn_actor(mop);
        let player = world.spawn_player_actor("Player", Vec3::new(0.0, 0.91, 1.0));
        let mut physics = PhysicsRuntime::new();
        let mut input = ad_core::InputState::default();
        let dt = 1.0 / 60.0;
        let mut step = |world: &mut World, input: &ad_core::InputState| {
            physics.sync_from_world(world);
            physics.update_players(world, input, dt);
            physics.step_world(world, dt);
        };
        let height = |w: &World| w.find_actor_by_name("Mop").unwrap().root_transform.position.y;
        (0..30).for_each(|_| step(&mut world, &input));
        assert_eq!(height(&world), 1.5, "held in the air");

        for mode in [RigidBodyMode::Dynamic, RigidBodyMode::Kinematic, RigidBodyMode::Dynamic] {
            let mop = world.find_actor_by_name_mut("Mop").unwrap();
            // Let go in the player's hands, touching them.
            mop.root_transform.position = Vec3::new(0.0, 1.5, 0.75);
            if let ComponentKind::RigidBody(rb) = &mut mop.components[0].kind {
                rb.mode = mode;
            }
            (0..90).for_each(|_| step(&mut world, &input));
        }
        assert!((0.0..0.7).contains(&height(&world)), "fell to {}", height(&world));

        input.set_key("W", true);
        (0..90).for_each(|_| step(&mut world, &input));
        let z = world.find_actor(player).unwrap().root_transform.position.z;
        assert!(z < -3.0, "stopped by the mop at {z}");
    }

    #[test]
    fn somebody_may_join_while_other_things_are_asleep_and_wake_up() {
        let mut world = World::new("Late");
        let block = |name: &str, mode, at: Vec3, half: Vec3| {
            let mut actor = Actor::new(name, "AActor");
            actor.root_transform.position = at;
            actor.add_component(
                "Body",
                ComponentKind::RigidBody(RigidBodyComponent {
                    mode,
                    half_extents: half,
                    ..Default::default()
                }),
            );
            actor
        };
        let floor = Vec3::new(20.0, 0.5, 20.0);
        world.spawn_actor(block("Floor", RigidBodyMode::Fixed, Vec3::Y * -0.5, floor));
        for i in 0..6 {
            let at = Vec3::new(i as f32 * 0.9, 1.0, 0.0);
            world.spawn_actor(block(&format!("Door_{i}"), RigidBodyMode::Kinematic, at, Vec3::splat(0.5)));
        }
        world.spawn_player_actor("Player", Vec3::new(0.0, 0.91, 5.0));
        let late = world.spawn_player_actor("Player_2", Vec3::new(1.0, 0.91, 5.0));
        world.find_actor_mut(late).unwrap().enabled = false;
        let mut physics = PhysicsRuntime::new();
        let input = ad_core::InputState::default();
        for frame in 0..900 {
            // Everything rests long enough to fall asleep, then moves just as somebody joins.
            if frame % 300 == 299 {
                for i in 0..6 {
                    let door = world.find_actor_by_name_mut(&format!("Door_{i}")).unwrap();
                    door.root_transform.position.z += 1.0;
                }
                let late = world.find_actor_mut(late).unwrap();
                late.enabled = !late.enabled;
            }
            physics.sync_from_world(&mut world);
            physics.update_players(&mut world, &input, 1.0 / 60.0);
            physics.step_world(&mut world, 1.0 / 60.0);
        }
        let ground = physics.raycast(Vec3::new(1.0, 0.8, 9.0), Vec3::NEG_Y, 5.0);
        assert!(ground.is_some());
    }
}
