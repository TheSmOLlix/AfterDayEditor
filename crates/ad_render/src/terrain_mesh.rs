use ad_world::TerrainComponent;
use glam::Vec3;

use crate::gpu_types::{Vertex, DEFAULT_JOINTS};
use crate::mesh::GpuMesh;

const SKIRT_DROP: f32 = 0.5;

/// Builds GPU chunk meshes (each with 3 LOD index ranges + skirts) for `terrain`.
pub fn build_terrain_chunks(device: &wgpu::Device, terrain: &TerrainComponent) -> Vec<GpuMesh> {
    let chunks = terrain.chunk_grid.clamp(1, 8);
    let mut out = Vec::with_capacity((chunks * chunks) as usize);
    for cz in 0..chunks {
        for cx in 0..chunks {
            let (vertices, indices, lod_ranges) = build_terrain_chunk_geometry(terrain, cx, cz);
            let mut mesh = GpuMesh::from_raw(
                device,
                &format!("TerrainChunk_{cx}_{cz}"),
                &vertices,
                &indices,
            );
            mesh.lod_ranges = lod_ranges;
            out.push(mesh);
        }
    }
    out
}

/// Generates vertices, combined LOD0/LOD1/LOD2 indices, and per-LOD index ranges for one chunk.
pub fn build_terrain_chunk_geometry(
    terrain: &TerrainComponent,
    cx: u32,
    cz: u32,
) -> (Vec<Vertex>, Vec<u32>, [(u32, u32); 3]) {
    let res = terrain.resolution.clamp(17, 257);
    let chunks = terrain.chunk_grid.clamp(1, 8);
    let quads = res - 1;

    let x0 = cx.min(chunks - 1) * quads / chunks;
    let x1 = (cx.min(chunks - 1) + 1) * quads / chunks;
    let z0 = cz.min(chunks - 1) * quads / chunks;
    let z1 = (cz.min(chunks - 1) + 1) * quads / chunks;

    let nx = x1 - x0 + 1;
    let nz = z1 - z0 + 1;

    let mut vertices = Vec::with_capacity((nx * nz + 2 * (nx + nz)) as usize);
    for z in z0..=z1 {
        for x in x0..=x1 {
            vertices.push(make_terrain_vertex(terrain, x, z, quads, 0.0));
        }
    }

    // Perimeter skirts prevent visible cracks when neighboring chunks switch LODs.
    let mut top_skirt = Vec::with_capacity(nx as usize);
    let mut bot_skirt = Vec::with_capacity(nx as usize);
    let mut left_skirt = Vec::with_capacity(nz as usize);
    let mut right_skirt = Vec::with_capacity(nz as usize);

    for x in x0..=x1 {
        top_skirt.push(vertices.len() as u32);
        vertices.push(make_terrain_vertex(terrain, x, z0, quads, SKIRT_DROP));
    }
    for x in x0..=x1 {
        bot_skirt.push(vertices.len() as u32);
        vertices.push(make_terrain_vertex(terrain, x, z1, quads, SKIRT_DROP));
    }
    for z in z0..=z1 {
        left_skirt.push(vertices.len() as u32);
        vertices.push(make_terrain_vertex(terrain, x0, z, quads, SKIRT_DROP));
    }
    for z in z0..=z1 {
        right_skirt.push(vertices.len() as u32);
        vertices.push(make_terrain_vertex(terrain, x1, z, quads, SKIRT_DROP));
    }

    let ground = Ground { terrain, x0, z0 };
    let mut indices = Vec::new();
    let mut lod_ranges = [(0u32, 0u32); 3];
    for (range, step) in lod_ranges.iter_mut().zip([1u32, 2, 4]) {
        let start = indices.len() as u32;
        let (xs, zs) = (sample_axis_coords(nx, step), sample_axis_coords(nz, step));
        let mut blocks = Vec::new();
        ground.split(&xs, &zs, (0, 0), &mut blocks);
        emit_blocks(nx, nz, &blocks, [&top_skirt, &bot_skirt, &left_skirt, &right_skirt], &mut indices);
        *range = (start, indices.len() as u32 - start);
    }

    // Only what some triangle uses is kept: on flat ground that is little.
    let mut kept = vec![u32::MAX; vertices.len()];
    for i in &indices {
        kept[*i as usize] = 0;
    }
    let mut used = Vec::new();
    for (place, vertex) in kept.iter_mut().zip(&vertices).filter(|(place, _)| **place == 0) {
        *place = used.len() as u32;
        used.push(*vertex);
    }
    for i in &mut indices {
        *i = kept[*i as usize];
    }
    (used, indices, lod_ranges)
}

/// A piece of ground drawn as one: a cell, or many that lie in one plane.
struct Block {
    x: [u32; 2],
    z: [u32; 2],
    /// A point inside, if it is more than a cell.
    middle: Option<[u32; 2]>,
    /// Which way the diagonal of a cell goes.
    odd: bool,
}

struct Ground<'a> {
    terrain: &'a TerrainComponent,
    x0: u32,
    z0: u32,
}

impl Ground<'_> {
    /// How far ground may lie from the plane that is drawn in its place, in metres.
    const SLACK: f32 = 0.002;

    /// Halves the ground until every piece is flat or a single cell. `first` is the place of its
    /// first cell in the whole chunk.
    fn split(&self, xs: &[u32], zs: &[u32], first: (usize, usize), out: &mut Vec<Block>) {
        let (w, h) = (xs.len() - 1, zs.len() - 1);
        let cell = w == 1 && h == 1;
        if cell || (w > 1 && h > 1 && self.is_flat(xs, zs)) {
            out.push(Block {
                x: [xs[0], xs[w]],
                z: [zs[0], zs[h]],
                middle: (!cell).then(|| [xs[w / 2], zs[h / 2]]),
                odd: (first.0 + first.1) % 2 == 1,
            });
            return;
        }
        let halves = |n: usize| if n > 1 { vec![0..n / 2, n / 2..n] } else { vec![0..n] };
        for z in halves(h) {
            for x in halves(w) {
                let first = (first.0 + x.start, first.1 + z.start);
                self.split(&xs[x.start..=x.end], &zs[z.start..=z.end], first, out);
            }
        }
    }

    fn is_flat(&self, xs: &[u32], zs: &[u32]) -> bool {
        let t = self.terrain;
        let height = |x: u32, z: u32| t.height_at_grid(self.x0 + x, self.z0 + z);
        // Ground given by points is lit by its heights, other ground by what its corners say.
        let look = |x: u32, z: u32| {
            t.ground_points.is_empty().then(|| {
                let (x, z) = (self.x0 + x, self.z0 + z);
                (t.sample_normal_local(x, z), t.splat_at_grid(x, z))
            })
        };
        let (left, right) = (xs[0], xs[xs.len() - 1]);
        let (near, far) = (zs[0], zs[zs.len() - 1]);
        let corner = height(left, near);
        let along_x = (height(right, near) - corner) / (right - left) as f32;
        let along_z = (height(left, far) - corner) / (far - near) as f32;
        let same = look(left, near);
        (near..=far).all(|z| {
            (left..=right).all(|x| {
                let plane = corner + along_x * (x - left) as f32 + along_z * (z - near) as f32;
                (height(x, z) - plane).abs() <= Self::SLACK && look(x, z) == same
            })
        })
    }
}

fn make_terrain_vertex(
    terrain: &TerrainComponent,
    gx: u32,
    gz: u32,
    quads: u32,
    y_drop: f32,
) -> Vertex {
    let (lx, lz) = terrain.grid_to_local_xz(gx, gz);
    let h = terrain.height_at_grid(gx, gz) - y_drop;
    let n = terrain.sample_normal_local(gx, gz);
    let t = (Vec3::X - n * n.x).normalize_or(Vec3::Z);
    Vertex {
        position: [lx, h, lz],
        normal: n.to_array(),
        uv: [gx as f32 / quads as f32, gz as f32 / quads as f32],
        tangent: [t.x, t.y, t.z, 1.0],
        joints: DEFAULT_JOINTS,
        weights: terrain.splat_at_grid(gx, gz),
    }
}

fn sample_axis_coords(count: u32, step: u32) -> Vec<u32> {
    let max_i = count - 1;
    let mut coords = Vec::new();
    let mut i = 0;
    while i < max_i {
        coords.push(i);
        i += step;
    }
    coords.push(max_i);
    coords
}

/// Turns blocks into triangles. A large one has a corner wherever a small neighbour has one, so no
/// gap shows between them.
fn emit_blocks(nx: u32, nz: u32, blocks: &[Block], skirts: [&[u32]; 4], indices: &mut Vec<u32>) {
    let at = |x: u32, z: u32| z * nx + x;
    let mut corners = vec![false; (nx * nz) as usize];
    for b in blocks {
        for (x, z) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            corners[at(b.x[x], b.z[z]) as usize] = true;
        }
    }
    for b in blocks {
        let ([x0, x1], [z0, z1]) = (b.x, b.z);
        let Some([mx, mz]) = b.middle else {
            let (v00, v10, v01, v11) = (at(x0, z0), at(x1, z0), at(x0, z1), at(x1, z1));
            // Diagonals that take turns keep ridges from leaning one way.
            if b.odd {
                indices.extend_from_slice(&[v00, v01, v11, v00, v11, v10]);
            } else {
                indices.extend_from_slice(&[v00, v01, v10, v10, v01, v11]);
            }
            continue;
        };
        let around = (z0..z1)
            .map(|z| at(x0, z))
            .chain((x0..x1).map(|x| at(x, z1)))
            .chain((z0 + 1..=z1).rev().map(|z| at(x1, z)))
            .chain((x0 + 1..=x1).rev().map(|x| at(x, z0)));
        let around: Vec<u32> = around.filter(|v| corners[*v as usize]).collect();
        for (i, v) in around.iter().enumerate() {
            indices.extend_from_slice(&[*v, around[(i + 1) % around.len()], at(mx, mz)]);
        }
    }

    // Skirts along the 4 edges of the chunk.
    let edge = |count: u32, on_edge: &dyn Fn(u32) -> u32, skirt: &[u32], back: bool, out: &mut Vec<u32>| {
        let points: Vec<u32> = (0..count).filter(|i| corners[on_edge(*i) as usize]).collect();
        for pair in points.windows(2) {
            let (a, b) = if back { (pair[1], pair[0]) } else { (pair[0], pair[1]) };
            let (top_a, top_b) = (on_edge(a), on_edge(b));
            let (low_a, low_b) = (skirt[a as usize], skirt[b as usize]);
            out.extend_from_slice(&[top_a, top_b, low_a, top_b, low_b, low_a]);
        }
    };
    edge(nx, &|x| at(x, 0), skirts[0], false, indices);
    edge(nx, &|x| at(x, nz - 1), skirts[1], true, indices);
    edge(nz, &|z| at(0, z), skirts[2], true, indices);
    edge(nz, &|z| at(nx - 1, z), skirts[3], false, indices);
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_world::TerrainPreset;

    #[test]
    fn builds_chunked_terrain_with_seamless_normals_and_lods() {
        let mut terrain = TerrainComponent::new(65, 64.0);
        terrain.generate_preset(TerrainPreset::RollingHills, 9, 12.0, 0.04);

        let (v_left, i_left, lods_left) = build_terrain_chunk_geometry(&terrain, 0, 0);
        let (v_right, _, _) = build_terrain_chunk_geometry(&terrain, 1, 0);

        assert!(!v_left.is_empty());
        assert!(!i_left.is_empty());
        assert!(lods_left[0].1 > lods_left[1].1);
        assert!(lods_left[1].1 >= lods_left[2].1);

        // Chunks are 4x4 over 64 quads => each chunk is 17x17 surface vertices.
        let seam_left = v_left[16];
        let seam_right = v_right[0];
        assert!((Vec3::from(seam_left.position) - Vec3::from(seam_right.position)).length() < 1e-5);
        assert!((Vec3::from(seam_left.normal) - Vec3::from(seam_right.normal)).length() < 1e-5);
    }

    #[test]
    fn flat_ground_takes_few_triangles_and_has_no_gaps() {
        let mut terrain = TerrainComponent::new(65, 64.0);
        terrain.chunk_grid = 1;
        terrain.heights.fill(3.0);
        let (_, _, flat) = build_terrain_chunk_geometry(&terrain, 0, 0);
        assert!(flat[0].1 / 3 < 20, "{} triangles", flat[0].1 / 3);

        // One hill on flat ground.
        for z in 20..27 {
            for x in 33..41 {
                terrain.heights[z * 65 + x] = 3.0 + ((x * 7 + z * 13) % 5) as f32;
            }
        }
        let (vertices, indices, lods) = build_terrain_chunk_geometry(&terrain, 0, 0);
        assert!(lods[0].1 / 3 < 64 * 64 / 4);
        let surface: Vec<[u32; 3]> = indices[..lods[0].1 as usize]
            .chunks(3)
            .map(|t| [t[0], t[1], t[2]])
            .filter(|t| t.iter().all(|i| vertices[*i as usize].position[1] >= 3.0))
            .collect();
        // Every edge inside belongs to two triangles, which run along it in opposite ways.
        let mut edges = std::collections::HashMap::new();
        let mut area = 0.0;
        for t in &surface {
            let [a, b, c] = t.map(|i| Vec3::from(vertices[i as usize].position));
            area += (b - a).cross(c - a).y * 0.5;
            for (from, to) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                *edges.entry((from, to)).or_insert(0) += 1;
            }
        }
        assert!((area - 64.0 * 64.0).abs() < 0.01, "{area}");
        for ((from, to), count) in &edges {
            let on_rim = |i: &u32| {
                let p = vertices[*i as usize].position;
                p[0].abs() > 31.99 || p[2].abs() > 31.99
            };
            assert_eq!(*count, 1);
            assert!(edges.contains_key(&(*to, *from)) || (on_rim(from) && on_rim(to)));
        }
        // Everything keeps its height.
        for v in vertices.iter().filter(|v| v.position[1] >= 3.0) {
            let (x, z) = ((v.position[0] + 32.0).round() as usize, (v.position[2] + 32.0).round() as usize);
            assert_eq!(v.position[1], terrain.heights[z * 65 + x]);
        }
    }
}
