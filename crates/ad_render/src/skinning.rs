//! CPU evaluation of glTF node hierarchies, skeletal skins, and keyframe animations.

use ad_world::BoneMove;
use glam::{Mat4, Quat, Vec3};

pub const MAX_JOINTS_PER_SKELETON: usize = 128;
pub const MAX_SKINNED_INSTANCES: usize = 64;

#[derive(Debug, Clone)]
pub struct JointNode {
    pub name: String,
    pub parent: Option<usize>,
    pub base_translation: Vec3,
    pub base_rotation: Quat,
    pub base_scale: Vec3,
}

#[derive(Debug, Clone)]
pub enum ChannelValues {
    Translation(Vec<Vec3>),
    Rotation(Vec<Quat>),
    Scale(Vec<Vec3>),
}

#[derive(Debug, Clone)]
pub struct AnimationChannel {
    pub node_index: usize,
    pub times: Vec<f32>,
    pub values: ChannelValues,
}

#[derive(Debug, Clone)]
pub struct AnimationClip {
    pub name: String,
    pub duration: f32,
    pub channels: Vec<AnimationChannel>,
}

#[derive(Debug, Clone)]
pub struct Skeleton {
    pub nodes: Vec<JointNode>,
    pub joint_node_indices: Vec<usize>,
    pub inverse_bind_matrices: Vec<Mat4>,
    pub clips: Vec<AnimationClip>,
}

/// Local transforms of all skeleton nodes at one moment.
pub struct Pose {
    translations: Vec<Vec3>,
    rotations: Vec<Quat>,
    scales: Vec<Vec3>,
}

impl Pose {
    /// Moves this pose towards `other`: 0 keeps it, 1 replaces it.
    pub fn blend_towards(&mut self, other: &Pose, amount: f32) {
        for (a, b) in self.translations.iter_mut().zip(&other.translations) {
            *a = a.lerp(*b, amount);
        }
        for (a, b) in self.rotations.iter_mut().zip(&other.rotations) {
            *a = a.slerp(*b, amount);
        }
        for (a, b) in self.scales.iter_mut().zip(&other.scales) {
            *a = a.lerp(*b, amount);
        }
    }
}

impl Skeleton {
    /// Where the bones lie in a pose: from each joint to those that hang on it.
    pub fn bones(&self, pose: &Pose) -> Vec<[Vec3; 2]> {
        let places = self.global_matrices(pose);
        let joint: std::collections::HashSet<usize> = self.joint_node_indices.iter().copied().collect();
        (0..self.nodes.len())
            .filter(|i| joint.contains(i))
            .filter_map(|i| {
                let parent = self.nodes[i].parent.filter(|p| joint.contains(p))?;
                Some([places[parent], places[i]].map(|m| m.transform_point3(Vec3::ZERO)))
            })
            .collect()
    }

    /// Moves single bones on top of an animation. Unknown names are ignored.
    pub fn apply_moves(&self, pose: &mut Pose, moves: &std::collections::BTreeMap<String, BoneMove>) {
        if moves.is_empty() {
            return;
        }
        for (i, node) in self.nodes.iter().enumerate() {
            let Some(bone) = moves.get(&node.name) else {
                continue;
            };
            let turn = bone.rotation_deg * (std::f32::consts::PI / 180.0);
            pose.rotations[i] *= Quat::from_euler(glam::EulerRot::YXZ, turn.y, turn.x, turn.z);
            pose.translations[i] += bone.offset;
            pose.scales[i] *= bone.scale;
        }
    }

    /// Evaluates skinning matrices (`global_joint * inverse_bind`) for `clip_index` at `time`.
    pub fn evaluate(&self, clip_index: usize, time: f32, looping: bool) -> Vec<Mat4> {
        self.skin_matrices(&self.pose(clip_index, time, looping))
    }

    pub fn pose(&self, clip_index: usize, time: f32, looping: bool) -> Pose {
        let node_count = self.nodes.len();
        let mut translations: Vec<Vec3> = self.nodes.iter().map(|n| n.base_translation).collect();
        let mut rotations: Vec<Quat> = self.nodes.iter().map(|n| n.base_rotation).collect();
        let mut scales: Vec<Vec3> = self.nodes.iter().map(|n| n.base_scale).collect();

        if let Some(clip) = self.clips.get(clip_index) {
            let sample_time = if clip.duration > 1e-6 {
                if looping {
                    time.rem_euclid(clip.duration)
                } else {
                    time.clamp(0.0, clip.duration)
                }
            } else {
                0.0
            };

            for channel in &clip.channels {
                if channel.node_index >= node_count || channel.times.is_empty() {
                    continue;
                }
                match &channel.values {
                    ChannelValues::Translation(keys) => {
                        if let Some(v) = sample_vec3(&channel.times, keys, sample_time) {
                            translations[channel.node_index] = v;
                        }
                    }
                    ChannelValues::Rotation(keys) => {
                        if let Some(q) = sample_quat(&channel.times, keys, sample_time) {
                            rotations[channel.node_index] = q;
                        }
                    }
                    ChannelValues::Scale(keys) => {
                        if let Some(s) = sample_vec3(&channel.times, keys, sample_time) {
                            scales[channel.node_index] = s;
                        }
                    }
                }
            }
        }

        Pose {
            translations,
            rotations,
            scales,
        }
    }

    fn global_matrices(&self, pose: &Pose) -> Vec<Mat4> {
        let node_count = self.nodes.len();
        let locals: Vec<Mat4> = (0..node_count)
            .map(|i| {
                Mat4::from_scale_rotation_translation(
                    pose.scales[i],
                    pose.rotations[i],
                    pose.translations[i],
                )
            })
            .collect();

        let mut globals = vec![Mat4::IDENTITY; node_count];
        let mut resolved = vec![false; node_count];
        for i in 0..node_count {
            resolve_global(i, &self.nodes, &locals, &mut globals, &mut resolved);
        }
        globals
    }

    pub fn skin_matrices(&self, pose: &Pose) -> Vec<Mat4> {
        let globals = self.global_matrices(pose);
        let joint_count = self.joint_node_indices.len().min(MAX_JOINTS_PER_SKELETON);
        let mut out = Vec::with_capacity(joint_count);
        for i in 0..joint_count {
            let node_idx = self.joint_node_indices[i];
            let global = globals.get(node_idx).copied().unwrap_or(Mat4::IDENTITY);
            let ibm = self
                .inverse_bind_matrices
                .get(i)
                .copied()
                .unwrap_or(Mat4::IDENTITY);
            out.push(global * ibm);
        }
        out
    }
}

fn resolve_global(
    idx: usize,
    nodes: &[JointNode],
    locals: &[Mat4],
    globals: &mut [Mat4],
    resolved: &mut [bool],
) -> Mat4 {
    if resolved[idx] {
        return globals[idx];
    }
    // Guard against cyclic node graphs by marking resolved before recursing.
    resolved[idx] = true;
    let global = match nodes[idx].parent {
        Some(parent) if parent < nodes.len() && parent != idx => {
            resolve_global(parent, nodes, locals, globals, resolved) * locals[idx]
        }
        _ => locals[idx],
    };
    globals[idx] = global;
    global
}

fn find_keyframe_pair(times: &[f32], t: f32) -> (usize, usize, f32) {
    if times.len() <= 1 || t <= times[0] {
        return (0, 0, 0.0);
    }
    let last = times.len() - 1;
    if t >= times[last] {
        return (last, last, 0.0);
    }
    let next = times.partition_point(|&kt| kt <= t).clamp(1, last);
    let prev = next - 1;
    let dt = (times[next] - times[prev]).max(1e-6);
    let alpha = ((t - times[prev]) / dt).clamp(0.0, 1.0);
    (prev, next, alpha)
}

fn sample_vec3(times: &[f32], keys: &[Vec3], t: f32) -> Option<Vec3> {
    if keys.is_empty() {
        return None;
    }
    let (a, b, alpha) = find_keyframe_pair(times, t);
    let va = keys[a.min(keys.len() - 1)];
    let vb = keys[b.min(keys.len() - 1)];
    Some(va.lerp(vb, alpha))
}

fn sample_quat(times: &[f32], keys: &[Quat], t: f32) -> Option<Quat> {
    if keys.is_empty() {
        return None;
    }
    let (a, b, alpha) = find_keyframe_pair(times, t);
    let qa = keys[a.min(keys.len() - 1)].normalize();
    let mut qb = keys[b.min(keys.len() - 1)].normalize();
    if qa.dot(qb) < 0.0 {
        qb = -qb;
    }
    Some(qa.slerp(qb, alpha).normalize())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::FRAC_PI_2;

    #[test]
    fn evaluates_two_bone_skeleton_animation() {
        // Root bone at origin, child bone offset +1 along Y.
        let child_bind = Mat4::from_translation(Vec3::new(0.0, 1.0, 0.0));
        let skeleton = Skeleton {
            nodes: vec![
                JointNode {
                    name: "Root".into(),
                    parent: None,
                    base_translation: Vec3::ZERO,
                    base_rotation: Quat::IDENTITY,
                    base_scale: Vec3::ONE,
                },
                JointNode {
                    name: "Child".into(),
                    parent: Some(0),
                    base_translation: Vec3::new(0.0, 1.0, 0.0),
                    base_rotation: Quat::IDENTITY,
                    base_scale: Vec3::ONE,
                },
            ],
            joint_node_indices: vec![0, 1],
            inverse_bind_matrices: vec![Mat4::IDENTITY, child_bind.inverse()],
            clips: vec![AnimationClip {
                name: "Wave".into(),
                duration: 1.0,
                channels: vec![AnimationChannel {
                    node_index: 0,
                    times: vec![0.0, 1.0],
                    values: ChannelValues::Rotation(vec![
                        Quat::IDENTITY,
                        Quat::from_rotation_z(-FRAC_PI_2),
                    ]),
                }],
            }],
        };

        let at_zero = skeleton.evaluate(0, 0.0, false);
        assert_eq!(at_zero.len(), 2);
        let tip_zero = at_zero[1].transform_point3(Vec3::new(0.0, 1.0, 0.0));
        assert!((tip_zero - Vec3::new(0.0, 1.0, 0.0)).length() < 1e-4);

        // At t = 0.5, root rotates -45 deg around Z -> child bind tip (0, 1, 0) lands at (~0.707, ~0.707, 0).
        let at_half = skeleton.evaluate(0, 0.5, false);
        let tip_half = at_half[1].transform_point3(Vec3::new(0.0, 1.0, 0.0));
        let expected = Quat::from_rotation_z(-FRAC_PI_2 * 0.5).mul_vec3(Vec3::Y);
        assert!(
            (tip_half - expected).length() < 1e-4,
            "tip_half={tip_half:?} expected={expected:?}"
        );

        // Halfway between the first and the last pose is the same as halfway through the clip.
        let mut pose = skeleton.pose(0, 0.0, false);
        pose.blend_towards(&skeleton.pose(0, 1.0, false), 0.5);
        let tip_mixed = skeleton.skin_matrices(&pose)[1].transform_point3(Vec3::Y);
        assert!((tip_mixed - expected).length() < 1e-4, "{tip_mixed:?}");
    }

    #[test]
    fn scripts_move_bones_on_top_of_the_animation() {
        let node = |name: &str, parent| JointNode {
            name: name.into(),
            parent,
            base_translation: Vec3::Y,
            base_rotation: Quat::IDENTITY,
            base_scale: Vec3::ONE,
        };
        let skeleton = Skeleton {
            nodes: vec![node("Head", None), node("Jaw", Some(0))],
            joint_node_indices: vec![0, 1],
            inverse_bind_matrices: vec![Mat4::IDENTITY; 2],
            clips: vec![],
        };
        let mut pose = skeleton.pose(0, 0.0, true);
        let open = BoneMove {
            rotation_deg: Vec3::new(90.0, 0.0, 0.0),
            scale: Vec3::splat(2.0),
            offset: Vec3::X,
        };
        let moves = [("Jaw".to_string(), open), ("Tail".to_string(), open)];
        skeleton.apply_moves(&mut pose, &moves.into_iter().collect());
        let bones = skeleton.skin_matrices(&pose);
        let chin = bones[1].transform_point3(Vec3::Y);
        assert!(chin.distance(Vec3::new(1.0, 2.0, 2.0)) < 1e-5, "{chin}");
        let nose = bones[0].transform_point3(Vec3::ZERO);
        assert!(nose.distance(Vec3::Y) < 1e-6, "the head stays: {nose}");
    }
}
