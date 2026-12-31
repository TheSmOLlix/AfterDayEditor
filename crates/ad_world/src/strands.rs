//! Hanging strands that swing and drag on the floor: a mop, hair, ropes, fringes.

use ad_core::{Color, Mat4, Transform, Vec3};
use serde::{Deserialize, Serialize};

use crate::component::SceneComponent;

pub const MAX_STRANDS: u32 = 64;
pub const MAX_STRAND_SEGMENTS: u32 = 12;

/// The strands start on an ellipse around the component's position and hang towards its -Y.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StrandsComponent {
    pub scene: SceneComponent,
    pub count: u32,
    /// Straight pieces of every strand. Few make a low-poly look.
    pub segments: u32,
    pub length: f32,
    pub thickness: f32,
    /// Half the size of the ellipse along X and Z.
    pub spread_x: f32,
    pub spread_z: f32,
    /// 0 hangs like wet string, 1 keeps its shape.
    pub stiffness: f32,
    /// Part of the speed that air and water take away every second.
    pub drag: f32,
    pub color: Color,
    pub roughness: f32,
    #[serde(skip)]
    pub motion: StrandMotion,
}

/// Where the strands are now, in world space: `segments + 1` points per strand.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StrandMotion {
    pub points: Vec<Vec3>,
    pub before: Vec<Vec3>,
    pub time: f32,
}

impl Default for StrandsComponent {
    fn default() -> Self {
        Self {
            scene: SceneComponent {
                relative_transform: Transform::default(),
                visible: true,
            },
            count: 14,
            segments: 3,
            length: 0.3,
            thickness: 0.03,
            spread_x: 0.12,
            spread_z: 0.04,
            stiffness: 0.15,
            drag: 2.0,
            color: Color::rgb(0.75, 0.72, 0.62),
            roughness: 0.95,
            motion: StrandMotion::default(),
        }
    }
}

const STEP: f32 = 1.0 / 60.0;
const GRAVITY: f32 = -14.0;
/// A jump longer than this is a teleport, not a swing.
const JUMP: f32 = 1.5;

impl StrandsComponent {
    pub fn points_per_strand(&self) -> usize {
        self.segments.clamp(1, MAX_STRAND_SEGMENTS) as usize + 1
    }

    /// The strands at rest, hanging straight from an actor's component matrix.
    pub fn at_rest(&self, matrix: Mat4) -> Vec<Vec3> {
        let points = self.points_per_strand();
        let count = self.count.min(MAX_STRANDS) as usize;
        let mut out = Vec::with_capacity(points * count);
        for strand in 0..count {
            // The golden angle covers the ellipse evenly.
            let angle = strand as f32 * 2.399_963;
            let r = ((strand as f32 + 0.5) / count as f32).sqrt();
            let root = Vec3::new(
                angle.cos() * r * self.spread_x,
                0.0,
                angle.sin() * r * self.spread_z,
            );
            let lean = Vec3::new(root.x, -self.spread_x.max(0.02) * 2.5, root.z).normalize_or_zero();
            for i in 0..points {
                let along = self.length * i as f32 / (points - 1) as f32;
                out.push(matrix.transform_point3(root + lean * along));
            }
        }
        out
    }

    /// Moves the strands on by `dt` seconds. `floor` is the height they cannot sink below.
    pub fn swing(&mut self, matrix: Mat4, floor: Option<f32>, dt: f32) {
        let rest = self.at_rest(matrix);
        let n = self.points_per_strand();
        let motion = &mut self.motion;
        let far = motion.points.len() != rest.len()
            || (0..rest.len())
                .step_by(n)
                .any(|root| motion.points[root].distance_squared(rest[root]) > JUMP * JUMP);
        if far {
            motion.before.clone_from(&rest);
            motion.points = rest;
            motion.time = 0.0;
            return;
        }
        motion.time = (motion.time + dt.max(0.0)).min(STEP * 4.0);
        let steps = (motion.time / STEP) as u32;
        motion.time -= steps as f32 * STEP;
        let keep = (1.0 - self.drag * STEP).clamp(0.0, 1.0);
        let piece = self.length / (n - 1) as f32;
        let shape = self.stiffness.clamp(0.0, 1.0).powi(2) * 0.5;
        let lowest = floor.map(|y| y + self.thickness * 0.5);
        let old_roots: Vec<Vec3> = motion.points.iter().step_by(n).copied().collect();
        for step in 1..=steps {
            let part = step as f32 / steps as f32;
            for (strand, old_root) in old_roots.iter().enumerate() {
                let root = strand * n;
                motion.points[root] = old_root.lerp(rest[root], part);
                for i in root + 1..root + n {
                    let now = motion.points[i];
                    let mut next = now + (now - motion.before[i]) * keep;
                    next.y += GRAVITY * STEP * STEP;
                    next += (rest[i] - next) * shape;
                    motion.before[i] = now;
                    motion.points[i] = next;
                }
                for _ in 0..4 {
                    for i in root + 1..root + n {
                        let between = motion.points[i] - motion.points[i - 1];
                        let length = between.length().max(1e-5);
                        let fix = between * ((length - piece) / length);
                        if i == root + 1 {
                            motion.points[i] -= fix;
                        } else {
                            motion.points[i] -= fix * 0.5;
                            motion.points[i - 1] += fix * 0.5;
                        }
                        if let Some(lowest) = lowest.filter(|y| motion.points[i].y < *y) {
                            motion.points[i].y = lowest;
                            // The floor holds what lies on it.
                            let slide = motion.points[i] - motion.before[i];
                            motion.before[i] += slide * 0.35;
                            motion.before[i].y = lowest;
                        }
                    }
                }
            }
        }
        for (root, now) in rest.iter().enumerate().step_by(n) {
            motion.points[root] = *now;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: f32, y: f32) -> Mat4 {
        Mat4::from_translation(Vec3::new(x, y, 0.0))
    }

    fn check_lengths(mop: &StrandsComponent) {
        let n = mop.points_per_strand();
        for strand in mop.motion.points.chunks(n) {
            for pair in strand.windows(2) {
                let length = pair[0].distance(pair[1]);
                assert!((0.05..0.17).contains(&length), "stretched to {length}");
            }
        }
    }

    #[test]
    fn strands_trail_behind_swing_and_settle() {
        let mut mop = StrandsComponent::default();
        mop.swing(at(0.0, 1.0), None, STEP);
        for i in 1..=12 {
            mop.swing(at(i as f32 * 0.04, 1.0), None, STEP);
        }
        check_lengths(&mop);
        let n = mop.points_per_strand();
        let behind = |mop: &StrandsComponent| {
            let tips = mop.motion.points.chunks(n).map(|s| s[n - 1].x - s[0].x);
            tips.sum::<f32>() / mop.count as f32
        };
        assert!(behind(&mop) < -0.05, "the tips trail: {}", behind(&mop));
        for _ in 0..600 {
            mop.swing(at(0.48, 1.0), None, STEP);
        }
        assert!(behind(&mop).abs() < 0.03, "at rest again: {}", behind(&mop));
    }

    #[test]
    fn strands_lie_on_the_floor_and_follow_a_teleport() {
        let mut mop = StrandsComponent::default();
        for i in 0..200 {
            mop.swing(at(i as f32 * 0.02, 0.1), Some(0.0), 1.0 / 144.0);
        }
        assert!(mop.motion.points.iter().all(|p| p.y > -0.001 && p.is_finite()));
        mop.swing(at(50.0, 0.1), Some(0.0), STEP);
        assert!(mop.motion.points.iter().all(|p| (p.x - 50.0).abs() < 0.5));
    }
}
