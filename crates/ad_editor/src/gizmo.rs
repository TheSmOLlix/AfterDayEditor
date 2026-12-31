//! The handles that move, turn and scale the selected thing.

use ad_core::{Transform, Vec3};
use ad_render::CameraView;
use ad_world::{ActorId, World};

use crate::gestures::Hand;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GizmoMode {
    Location,
    Rotation,
    Scale,
}

/// Steps in metres, degrees and parts of the size, when things snap.
const STEPS: (f32, f32, f32) = (0.25, 15.0, 0.1);
/// The handle in the middle, beside those of the three axes.
const MIDDLE: usize = 3;
const AXES: [Vec3; 3] = [Vec3::X, Vec3::Y, Vec3::Z];
const COLORS: [egui::Color32; 3] = [
    egui::Color32::from_rgb(240, 76, 76),
    egui::Color32::from_rgb(94, 220, 112),
    egui::Color32::from_rgb(83, 157, 255),
];

#[derive(Debug, Clone, Copy)]
pub struct GizmoDrag {
    actor_id: ActorId,
    mode: GizmoMode,
    axis: usize,
    start_transform: Transform,
    start_pointer: egui::Pos2,
    axis_screen: egui::Vec2,
    world_units_per_point: f32,
    /// Where the finger met the plane through the thing.
    grabbed: Option<Vec3>,
}

/// The sizes of the handles, in points.
struct Sizes {
    axis: f32,
    line: f32,
    end: f32,
    middle: f32,
    rings: [f32; 3],
    /// How far beside a handle still hits it.
    reach: f32,
    ring_reach: f32,
}

const FOR_MOUSE: Sizes =
    Sizes { axis: 84.0, line: 3.0, end: 5.0, middle: 5.0, rings: [30.0, 45.0, 60.0], reach: 10.0, ring_reach: 7.0 };
const FOR_FINGERS: Sizes =
    Sizes { axis: 125.0, line: 5.0, end: 11.0, middle: 12.0, rings: [58.0, 90.0, 122.0], reach: 26.0, ring_reach: 16.0 };

/// Which steps a value takes, or none.
fn snapped(value: f32, step: f32, snap: bool) -> f32 {
    if snap { (value / step).round() * step } else { value }
}

/// The ray through a point of the view.
pub fn viewport_ray(pointer: egui::Pos2, viewport: egui::Rect, camera: &CameraView) -> Option<Vec3> {
    if !viewport.contains(pointer) {
        return None;
    }
    let ndc_x = ((pointer.x - viewport.left()) / viewport.width()) * 2.0 - 1.0;
    let ndc_y = 1.0 - ((pointer.y - viewport.top()) / viewport.height()) * 2.0;
    let tan_half_fov = (camera.fov_deg.to_radians() * 0.5).tan();
    let aspect = viewport.width() / viewport.height().max(1.0);
    let local = Vec3::new(ndc_x * aspect * tan_half_fov, ndc_y * tan_half_fov, -1.0);
    Some((camera.rotation * local).normalize())
}

pub fn project_to_viewport(position: Vec3, camera: &CameraView, viewport: egui::Rect) -> Option<egui::Pos2> {
    let local = camera.rotation.conjugate() * (position - camera.position);
    let depth = -local.z;
    if depth <= camera.near_plane {
        return None;
    }
    let half_fov = (camera.fov_deg.to_radians() * 0.5).tan();
    let aspect = viewport.width() / viewport.height().max(1.0);
    let ndc_x = local.x / (depth * half_fov * aspect);
    let ndc_y = local.y / (depth * half_fov);
    Some(egui::pos2(
        viewport.left() + (ndc_x + 1.0) * viewport.width() * 0.5,
        viewport.top() + (1.0 - ndc_y) * viewport.height() * 0.5,
    ))
}

fn distance_to_segment(point: egui::Pos2, start: egui::Pos2, end: egui::Pos2) -> f32 {
    let segment = end - start;
    let length_squared = segment.length_sq();
    if length_squared <= f32::EPSILON {
        return point.distance(start);
    }
    let t = ((point - start).dot(segment) / length_squared).clamp(0.0, 1.0);
    point.distance(start + segment * t)
}

/// Where a ray meets the level plane through `middle`, or, if it looks along that plane, the one
/// that faces the camera.
fn on_plane(ray: Vec3, middle: Vec3, camera: &CameraView) -> Option<Vec3> {
    let forward = camera.rotation * Vec3::NEG_Z;
    let normal = if forward.y.abs() > 0.2 { Vec3::Y } else { forward };
    let t = (middle - camera.position).dot(normal) / ray.dot(normal);
    (t.is_finite() && t > 0.0 && t < 2000.0).then(|| camera.position + ray * t)
}

/// True while a hand holds one of the handles.
pub fn draw(
    ui: &egui::Ui,
    world: &mut World,
    selected: Option<ActorId>,
    (mode, snap): (GizmoMode, bool),
    drag: &mut Option<GizmoDrag>,
    camera: &CameraView,
    viewport: egui::Rect,
    hand: Hand,
) -> bool {
    let sizes = if hand.thick { FOR_FINGERS } else { FOR_MOUSE };
    let shown = selected.and_then(|id| {
        let transform = world.find_actor(id)?.root_transform;
        Some((id, transform, project_to_viewport(transform.position, camera, viewport)?))
    });
    let Some((actor_id, transform, origin)) = shown else {
        *drag = None;
        return false;
    };
    let depth = -(camera.rotation.conjugate() * (transform.position - camera.position)).z;
    let world_length =
        depth * (camera.fov_deg.to_radians() * 0.5).tan() * 2.0 * sizes.axis / viewport.height().max(1.0);
    let ends = AXES.map(|axis| {
        project_to_viewport(transform.position + axis * world_length, camera, viewport).unwrap_or(origin)
    });

    if let Some(from) = hand.began {
        let hit = match mode {
            GizmoMode::Location | GizmoMode::Scale => {
                let near = |axis: &usize| distance_to_segment(from, origin, ends[*axis]);
                let axis = (0..3)
                    .filter(|axis| origin.distance(ends[*axis]) > 1.0 && near(axis) <= sizes.reach)
                    .min_by(|a, b| near(a).total_cmp(&near(b)));
                Some(MIDDLE).filter(|_| from.distance(origin) <= sizes.middle * 1.6).or(axis)
            }
            GizmoMode::Rotation => {
                let off = |axis: &usize| (from.distance(origin) - sizes.rings[*axis]).abs();
                (0..3).filter(|axis| off(axis) <= sizes.ring_reach).min_by(|a, b| off(a).total_cmp(&off(b)))
            }
        };
        *drag = hit.map(|axis| {
            let way = if axis < 3 { ends[axis] - origin } else { egui::vec2(0.0, -1.0) };
            GizmoDrag {
                actor_id,
                mode,
                axis,
                start_transform: transform,
                start_pointer: from,
                axis_screen: way.normalized(),
                world_units_per_point: world_length / way.length().max(1.0),
                grabbed: viewport_ray(from, viewport, camera)
                    .and_then(|ray| on_plane(ray, transform.position, camera)),
            }
        });
    }

    if let (Some(held), Some(pointer), true) = (*drag, hand.at, hand.drags) {
        if let Some(actor) = world.find_actor_mut(held.actor_id) {
            let start = held.start_transform;
            let along = (pointer - held.start_pointer).dot(held.axis_screen);
            let now = &mut actor.root_transform;
            match held.mode {
                GizmoMode::Location if held.axis == MIDDLE => {
                    let ray = viewport_ray(pointer, viewport, camera);
                    let there = ray.and_then(|ray| on_plane(ray, start.position, camera));
                    if let (Some(grabbed), Some(there)) = (held.grabbed, there) {
                        let place = start.position + there - grabbed;
                        for axis in 0..3 {
                            // Heights that did not change are left alone.
                            if (place[axis] - start.position[axis]).abs() > 1e-4 {
                                now.position[axis] = snapped(place[axis], STEPS.0, snap);
                            }
                        }
                    }
                }
                GizmoMode::Location => {
                    now.position = start.position;
                    let place = start.position[held.axis] + along * held.world_units_per_point;
                    now.position[held.axis] = snapped(place, STEPS.0, snap);
                }
                GizmoMode::Rotation => {
                    let (from, to) = (held.start_pointer - origin, pointer - origin);
                    let angle = (from.x * to.y - from.y * to.x).atan2(from.dot(to)).to_degrees();
                    // Seen from behind, a turn goes the other way round.
                    let forward = camera.rotation * Vec3::NEG_Z;
                    let angle = if forward.dot(AXES[held.axis]) > 0.0 { angle } else { -angle };
                    now.rotation_deg = start.rotation_deg;
                    now.rotation_deg[held.axis] = snapped(start.rotation_deg[held.axis] + angle, STEPS.1, snap);
                }
                GizmoMode::Scale => {
                    let factor = (1.0 + along / 100.0).max(0.01);
                    now.scale = start.scale;
                    for axis in (0..3).filter(|axis| held.axis == MIDDLE || held.axis == *axis) {
                        now.scale[axis] = snapped(start.scale[axis] * factor, STEPS.2, snap).max(0.01);
                    }
                }
            }
        }
    }
    if hand.ended {
        *drag = None;
    }

    let painter = ui.painter_at(viewport);
    let held = drag.map(|drag| drag.axis);
    let color = |axis: usize| if held == Some(axis) { egui::Color32::YELLOW } else { COLORS[axis] };
    match mode {
        GizmoMode::Location | GizmoMode::Scale => {
            for (axis, end) in ends.into_iter().enumerate() {
                painter.line_segment([origin, end], egui::Stroke::new(sizes.line, color(axis)));
                if mode == GizmoMode::Location {
                    painter.circle_filled(end, sizes.end, color(axis));
                } else {
                    let square = egui::Rect::from_center_size(end, egui::Vec2::splat(sizes.end * 1.8));
                    painter.rect_filled(square, 1.5, color(axis));
                }
            }
            let fill = if held == Some(MIDDLE) { egui::Color32::YELLOW } else { egui::Color32::WHITE };
            painter.circle_filled(origin, sizes.middle, fill);
        }
        GizmoMode::Rotation => {
            for axis in 0..3 {
                painter.circle_stroke(origin, sizes.rings[axis], egui::Stroke::new(sizes.line, color(axis)));
            }
            painter.circle_filled(origin, 4.0, egui::Color32::WHITE);
        }
    }
    drag.is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_core::Quat;
    use ad_world::Actor;

    const VIEW: egui::Rect = egui::Rect { min: egui::Pos2::ZERO, max: egui::Pos2::new(1000.0, 600.0) };

    /// Drags in a view from the front, 10 m away and a little from above.
    fn drag(mode: GizmoMode, snap: bool, from: egui::Vec2, way: egui::Vec2) -> (bool, Transform) {
        let mut world = World::new("Test");
        let id = world.spawn_actor(Actor::new("Box", "AActor"));
        let rotation = Quat::from_rotation_x(-0.4);
        let camera = CameraView {
            position: rotation * Vec3::new(0.0, 0.0, 10.0),
            rotation,
            fov_deg: 60.0,
            near_plane: 0.1,
            far_plane: 100.0,
        };
        let start = VIEW.center() + from;
        let hands = [
            Hand { at: Some(start), began: Some(start), drags: true, ended: false, thick: true },
            Hand { at: Some(start + way), drags: true, thick: true, ..Default::default() },
        ];
        let ctx = egui::Context::default();
        let (mut held, mut kept) = (None, false);
        for hand in hands {
            let mut shown = ctx.run_ui(Default::default(), |ui| {
                kept = draw(ui, &mut world, Some(id), (mode, snap), &mut held, &camera, VIEW, hand);
            });
            // Nothing is drawn here, and egui minds that.
            shown.textures_delta.clear();
        }
        (kept, world.actors[0].root_transform)
    }

    #[test]
    fn an_axis_moves_along_itself_and_the_middle_over_the_ground() {
        let (held, moved) = drag(GizmoMode::Location, false, egui::vec2(70.0, 15.0), egui::vec2(100.0, 40.0));
        assert!(held);
        assert!(moved.position.x > 1.0 && moved.position.y == 0.0 && moved.position.z == 0.0, "{moved:?}");
        let (held, moved) = drag(GizmoMode::Location, false, egui::vec2(3.0, 3.0), egui::vec2(60.0, 60.0));
        assert!(held);
        assert!(moved.position.x > 0.5 && moved.position.z > 0.5 && moved.position.y.abs() < 1e-3, "{moved:?}");
        let (held, moved) = drag(GizmoMode::Location, false, egui::vec2(-200.0, 100.0), egui::vec2(60.0, 60.0));
        assert!(!held && moved.position == Vec3::ZERO);
    }

    #[test]
    fn steps_are_whole_when_things_snap() {
        let (_, moved) = drag(GizmoMode::Location, true, egui::vec2(70.0, 0.0), egui::vec2(61.0, 0.0));
        assert!(moved.position.x > 0.0 && (moved.position.x / STEPS.0).fract() == 0.0, "{moved:?}");
        let (_, turned) = drag(GizmoMode::Rotation, true, egui::vec2(122.0, 0.0), egui::vec2(-20.0, 70.0));
        assert!(turned.rotation_deg.z != 0.0 && (turned.rotation_deg.z / STEPS.1).fract() == 0.0, "{turned:?}");
    }

    #[test]
    fn the_middle_scales_all_sides_alike() {
        let (_, scaled) = drag(GizmoMode::Scale, false, egui::vec2(0.0, 0.0), egui::vec2(0.0, -100.0));
        assert!((scaled.scale - Vec3::splat(2.0)).length() < 1e-4, "{scaled:?}");
    }
}
