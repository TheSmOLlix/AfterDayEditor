use std::collections::HashMap;

use glam::{Vec2, Vec3};

use crate::gltf_mesh::SubMesh;
use crate::gpu_types::Vertex;

pub const LOD_LEVELS: usize = 3;

struct ClusterAccum {
    pos: Vec3,
    normal: Vec3,
    uv: Vec2,
    tangent: Vec3,
    tangent_w: f32,
    joints: [u32; 4],
    weights: [f32; 4],
    count: u32,
}

impl Default for ClusterAccum {
    fn default() -> Self {
        Self {
            pos: Vec3::ZERO,
            normal: Vec3::ZERO,
            uv: Vec2::ZERO,
            tangent: Vec3::ZERO,
            tangent_w: 0.0,
            joints: crate::gpu_types::DEFAULT_JOINTS,
            weights: crate::gpu_types::DEFAULT_WEIGHTS,
            count: 0,
        }
    }
}

/// Generates LOD 1 (28³ grid) and LOD 2 (14³ grid) via vertex clustering, appending
/// simplified vertices and indices into `vertices` and `indices` and populating
/// `lod_ranges` on the whole mesh and every [`SubMesh`].
pub fn build_mesh_lods(
    vertices: &mut Vec<Vertex>,
    indices: &mut Vec<u32>,
    submeshes: &mut [SubMesh],
) -> [(u32, u32); LOD_LEVELS] {
    let lod0_vert_count = vertices.len();
    let lod0_index_count = indices.len() as u32;
    let mut whole_ranges = [(0, lod0_index_count); LOD_LEVELS];
    for sub in submeshes.iter_mut() {
        sub.lod_ranges = [(sub.index_start, sub.index_count); LOD_LEVELS];
    }

    if lod0_index_count < 96 || lod0_vert_count == 0 {
        return whole_ranges;
    }

    let mut min = Vec3::splat(f32::INFINITY);
    let mut max = Vec3::splat(f32::NEG_INFINITY);
    for v in &vertices[..lod0_vert_count] {
        let p = Vec3::from(v.position);
        min = min.min(p);
        max = max.max(p);
    }
    let extent = (max - min).max(Vec3::splat(1e-4));

    for (lod, grid_div) in [(1usize, 28u32), (2usize, 14u32)] {
        let whole_start = indices.len() as u32;
        if submeshes.is_empty() {
            simplify_range(
                0,
                lod0_index_count,
                lod0_vert_count,
                min,
                extent,
                grid_div,
                vertices,
                indices,
            );
        } else {
            for sub in submeshes.iter_mut() {
                let sub_start = indices.len() as u32;
                simplify_range(
                    sub.index_start,
                    sub.index_count,
                    lod0_vert_count,
                    min,
                    extent,
                    grid_div,
                    vertices,
                    indices,
                );
                let sub_count = indices.len() as u32 - sub_start;
                sub.lod_ranges[lod] = (sub_start, sub_count);
            }
        }
        whole_ranges[lod] = (whole_start, indices.len() as u32 - whole_start);
    }

    whole_ranges
}

#[allow(clippy::too_many_arguments)]
fn simplify_range(
    index_start: u32,
    index_count: u32,
    lod0_vert_count: usize,
    min: Vec3,
    extent: Vec3,
    grid_div: u32,
    vertices: &mut Vec<Vertex>,
    indices: &mut Vec<u32>,
) {
    let start = index_start as usize;
    let end = (start + index_count as usize).min(indices.len());
    if end <= start {
        return;
    }

    let mut cell_to_cluster: HashMap<(u32, u32, u32), u32> = HashMap::new();
    let mut vert_to_cluster: HashMap<u32, u32> = HashMap::new();
    let mut clusters: Vec<ClusterAccum> = Vec::new();
    let scale = grid_div as f32;

    for idx_pos in start..end {
        let vi = indices[idx_pos];
        if (vi as usize) >= lod0_vert_count || vert_to_cluster.contains_key(&vi) {
            continue;
        }
        let v = &vertices[vi as usize];
        let p = Vec3::from(v.position);
        let rel = (p - min) / extent;
        let cell = (
            (rel.x.clamp(0.0, 0.99999) * scale) as u32,
            (rel.y.clamp(0.0, 0.99999) * scale) as u32,
            (rel.z.clamp(0.0, 0.99999) * scale) as u32,
        );
        let cluster_id = *cell_to_cluster.entry(cell).or_insert_with(|| {
            let id = clusters.len() as u32;
            clusters.push(ClusterAccum::default());
            id
        });
        let acc = &mut clusters[cluster_id as usize];
        acc.pos += p;
        acc.normal += Vec3::from(v.normal);
        acc.uv += Vec2::from(v.uv);
        acc.tangent += Vec3::new(v.tangent[0], v.tangent[1], v.tangent[2]);
        acc.tangent_w += v.tangent[3];
        if acc.count == 0 {
            acc.joints = v.joints;
            acc.weights = v.weights;
        }
        acc.count += 1;
        vert_to_cluster.insert(vi, cluster_id);
    }

    let base_vert = vertices.len() as u32;
    for acc in clusters {
        let inv = 1.0 / acc.count.max(1) as f32;
        let pos = (acc.pos * inv).to_array();
        let normal = if acc.normal.length_squared() > 1e-12 {
            acc.normal.normalize()
        } else {
            Vec3::Y
        };
        let uv = (acc.uv * inv).to_array();
        let tan = if acc.tangent.length_squared() > 1e-12 {
            acc.tangent.normalize()
        } else {
            normal.any_orthonormal_vector()
        };
        let w = if acc.tangent_w >= 0.0 { 1.0 } else { -1.0 };
        vertices.push(Vertex {
            position: pos,
            normal: normal.to_array(),
            uv,
            tangent: [tan.x, tan.y, tan.z, w],
            joints: acc.joints,
            weights: acc.weights,
        });
    }

    let out_start = indices.len();
    let mut pos = start;
    while pos + 2 < end {
        let (Some(&c0), Some(&c1), Some(&c2)) = (
            vert_to_cluster.get(&indices[pos]),
            vert_to_cluster.get(&indices[pos + 1]),
            vert_to_cluster.get(&indices[pos + 2]),
        ) else {
            pos += 3;
            continue;
        };
        if c0 != c1 && c1 != c2 && c0 != c2 {
            indices.push(base_vert + c0);
            indices.push(base_vert + c1);
            indices.push(base_vert + c2);
        }
        pos += 3;
    }

    // Fallback: if the grid collapsed every triangle, keep LOD 0 indices for this range.
    if indices.len() == out_start {
        for idx_pos in start..end {
            let v = indices[idx_pos];
            indices.push(v);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gltf_mesh::GltfMaterialInfo;

    #[test]
    fn simplifies_high_poly_sphere_into_decreasing_lods() {
        let (mut vertices, mut indices) = crate::mesh::build_sphere(48, 24);
        let lod0_count = indices.len() as u32;
        let mut submeshes = vec![SubMesh {
            index_start: 0,
            index_count: lod0_count,
            lod_ranges: [(0, lod0_count); LOD_LEVELS],
            material: GltfMaterialInfo::default(),
        }];

        let lods = build_mesh_lods(&mut vertices, &mut indices, &mut submeshes);
        assert_eq!(lods[0], (0, lod0_count));
        assert!(lods[1].1 < lods[0].1, "LOD 1 should reduce triangle count");
        assert!(lods[2].1 < lods[1].1, "LOD 2 should reduce further");
        assert!(lods[2].1 > 0);
        let max_v = vertices.len() as u32;
        assert!(indices.iter().all(|&i| i < max_v));
    }
}
