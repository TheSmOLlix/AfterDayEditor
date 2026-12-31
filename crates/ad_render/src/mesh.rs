use std::f32::consts::{PI, TAU};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;

use ad_core::Vec3;
use ad_world::MeshShape;
use wgpu::util::DeviceExt;

use crate::gltf_mesh::{Dress, GltfMaterialInfo, MeshData};
use crate::gpu_types::{Vertex, DEFAULT_JOINTS, DEFAULT_WEIGHTS};
use crate::pick::Shape;
use crate::material_textures::{decode_all, DecodedTexture, TextureKind};
use crate::skinning::Skeleton;

type LoadedMesh = (MeshData, Vec<DecodedTexture>);

pub struct GpuMesh {
    pub vertex_buffer: wgpu::Buffer,
    pub index_buffer: wgpu::Buffer,
    pub index_count: u32,
    pub lod_ranges: [(u32, u32); 3],
    pub bounds_center: [f32; 3],
    pub bounds_radius: f32,
    /// The mesh as it rests, for an editor in which it can be tapped.
    pub shape: Option<Shape>,
    pub submeshes: Vec<([(u32, u32); 3], GltfMaterialInfo)>,
    pub skeleton: Option<Arc<Skeleton>>,
}

impl GpuMesh {
    pub fn from_raw(
        device: &wgpu::Device,
        label: &str,
        vertices: &[Vertex],
        indices: &[u32],
    ) -> Self {
        let vertex_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some(&format!("{label}_vb")),
            contents: bytemuck::cast_slice(vertices),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let index_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some(&format!("{label}_ib")),
            contents: bytemuck::cast_slice(indices),
            usage: wgpu::BufferUsages::INDEX,
        });
        let (bounds_center, bounds_radius) = compute_bounding_sphere(vertices);
        Self {
            vertex_buffer,
            index_buffer,
            index_count: indices.len() as u32,
            lod_ranges: [(0, indices.len() as u32); 3],
            bounds_center,
            bounds_radius,
            shape: Shape::of(vertices, indices),
            submeshes: Vec::new(),
            skeleton: None,
        }
    }
}

fn compute_bounding_sphere(vertices: &[Vertex]) -> ([f32; 3], f32) {
    if vertices.is_empty() {
        return ([0.0, 0.0, 0.0], 0.0);
    }
    let mut min = Vec3::splat(f32::INFINITY);
    let mut max = Vec3::splat(f32::NEG_INFINITY);
    for v in vertices {
        let p = Vec3::from(v.position);
        min = min.min(p);
        max = max.max(p);
    }
    let center = (min + max) * 0.5;
    let mut max_dist_sq = 0.0f32;
    for v in vertices {
        let p = Vec3::from(v.position);
        max_dist_sq = max_dist_sq.max(p.distance_squared(center));
    }
    (center.to_array(), max_dist_sq.sqrt())
}

enum Source {
    Dress(Dress),
    Shape(String),
}

/// See [`ad_world::made_mesh`].
fn shape_from_text(spec: &str) -> anyhow::Result<MeshData> {
    let mut parts = spec.split(':').skip(1);
    let kind = parts.next().unwrap_or_default();
    let (vertices, indices) = if kind == "triangles" {
        build_triangles(parts.next().unwrap_or_default())
    } else if kind == "balls" {
        // `shape:balls:<radius>:x,y,z,...` many small balls as one mesh.
        let radius = parts.next().and_then(|r| r.parse().ok()).unwrap_or(0.1);
        let places: Vec<f32> =
            parts.next().unwrap_or_default().split(',').filter_map(|p| p.parse().ok()).collect();
        let (ball, faces) = scaled(build_sphere(6, 4), Vec3::splat(radius * 2.0));
        let (mut vertices, mut indices) = (Vec::new(), Vec::new());
        for at in places.chunks_exact(3) {
            let first = vertices.len() as u32;
            vertices.extend(ball.iter().map(|v| Vertex {
                position: (Vec3::from(v.position) + Vec3::new(at[0], at[1], at[2])).to_array(),
                ..*v
            }));
            indices.extend(faces.iter().map(|i| i + first));
        }
        (vertices, indices)
    } else {
        let n: Vec<f32> = parts.filter_map(|p| p.parse().ok()).collect();
        let sides = |i: usize, usual: u32| n.get(i).map_or(usual, |s| (*s as u32).clamp(3, 64));
        let n = |i: usize| n.get(i).copied().unwrap_or(1.0);
        match kind {
            "sphere" => scaled(build_sphere(sides(2, 32), sides(3, 16)), Vec3::new(n(0) * 2.0, n(1), n(0) * 2.0)),
            "cylinder" => build_cone(n(0), n(1), n(2), sides(3, 32)),
            "torus" => build_torus(48, 12, (n(0) + n(1)) * 0.5, (n(1) - n(0)) * 0.5),
            "box" => scaled(build_cube(), Vec3::new(n(0), n(1), n(2))),
            "quad" => {
                let (w, h) = (n(0) * 0.5, n(1) * 0.5);
                build_triangles(&format!(
                    "{},{h},0,{},{},0,{w},{},0,{},{h},0,{w},{},0,{w},{h},0",
                    -w, -w, -h, -h, -w, -h
                ))
            }
            _ => anyhow::bail!("unknown shape {spec}"),
        }
    };
    let whole = (0, indices.len() as u32);
    Ok(MeshData {
        vertices,
        indices,
        lod_ranges: [whole; 3],
        submeshes: Vec::new(),
        base_color: [1.0; 4],
        metallic: 0.0,
        roughness: 1.0,
        base_color_image: None,
        normal_image: None,
        metallic_roughness_image: None,
        skeleton: None,
    })
}

fn scaled((mut verts, indices): (Vec<Vertex>, Vec<u32>), size: Vec3) -> (Vec<Vertex>, Vec<u32>) {
    let size = size.max(Vec3::splat(1e-5));
    for v in &mut verts {
        v.position = (Vec3::from(v.position) * size).to_array();
        v.normal = (Vec3::from(v.normal) / size).normalize_or(Vec3::Y).to_array();
    }
    (verts, indices)
}

fn build_cone(top: f32, bottom: f32, height: f32, segments: u32) -> (Vec<Vertex>, Vec<u32>) {
    let (mut verts, indices) = build_cylinder(segments);
    let slope = (bottom - top) / height.max(1e-5);
    for v in &mut verts {
        let up = v.position[1] > 0.0;
        let r = if up { top } else { bottom } * 2.0;
        v.position = [v.position[0] * r, v.position[1] * height, v.position[2] * r];
        if v.normal[1].abs() < 0.5 {
            v.normal = Vec3::new(v.normal[0], slope, v.normal[2]).normalize().to_array();
        }
    }
    (verts, indices)
}

/// Every triangle twice, so that both sides can be seen.
fn build_triangles(numbers: &str) -> (Vec<Vertex>, Vec<u32>) {
    let n: Vec<f32> = numbers.split(',').filter_map(|p| p.trim().parse().ok()).collect();
    let mut verts = Vec::new();
    for t in n.chunks_exact(9) {
        let p = [Vec3::new(t[0], t[1], t[2]), Vec3::new(t[3], t[4], t[5]), Vec3::new(t[6], t[7], t[8])];
        let normal = (p[1] - p[0]).cross(p[2] - p[0]).normalize_or(Vec3::Y);
        for (corners, normal) in [([0, 1, 2], normal), ([0, 2, 1], -normal)] {
            for i in corners {
                verts.push(Vertex {
                    position: p[i].to_array(),
                    normal: normal.to_array(),
                    uv: [0.0, 0.0],
                    tangent: [1.0, 0.0, 0.0, 1.0],
                    joints: DEFAULT_JOINTS,
                    weights: DEFAULT_WEIGHTS,
                });
            }
        }
    }
    let indices = (0..verts.len() as u32).collect();
    (verts, indices)
}

pub struct MeshLibrary {
    pub cube: GpuMesh,
    pub sphere: GpuMesh,
    pub plane: GpuMesh,
    pub cylinder: GpuMesh,
    pub torus: GpuMesh,
    /// Imported meshes keyed by asset GUID.
    pub custom: std::collections::HashMap<uuid::Uuid, GpuMesh>,
    pub custom_paths: std::collections::HashMap<uuid::Uuid, std::path::PathBuf>,
    failed: std::collections::HashSet<uuid::Uuid>,
    pending: std::collections::HashSet<uuid::Uuid>,
    tx: Sender<(uuid::Uuid, Result<LoadedMesh, String>)>,
    rx: Receiver<(uuid::Uuid, Result<LoadedMesh, String>)>,
}

impl MeshLibrary {
    pub fn new(device: &wgpu::Device) -> Self {
        let (cv, ci) = build_cube();
        let (sv, si) = build_sphere(48, 24);
        let (pv, pi) = build_plane();
        let (cyv, cyi) = build_cylinder(36);
        let (tv, ti) = build_torus(48, 24, 0.72, 0.28);
        let (tx, rx) = mpsc::channel();

        Self {
            cube: GpuMesh::from_raw(device, "Cube", &cv, &ci),
            sphere: GpuMesh::from_raw(device, "Sphere", &sv, &si),
            plane: GpuMesh::from_raw(device, "Plane", &pv, &pi),
            cylinder: GpuMesh::from_raw(device, "Cylinder", &cyv, &cyi),
            torus: GpuMesh::from_raw(device, "Torus", &tv, &ti),
            custom: Default::default(),
            custom_paths: Default::default(),
            failed: Default::default(),
            pending: Default::default(),
            tx,
            rx,
        }
    }

    /// True while `id` is being read in the background.
    pub fn is_loading(&self, id: &uuid::Uuid) -> bool {
        self.pending.contains(id)
    }

    /// Drops a loaded or failed mesh so the next [`Self::ensure_custom`] reads the file again.
    pub fn forget(&mut self, id: uuid::Uuid) {
        self.custom.remove(&id);
        self.failed.remove(&id);
        self.pending.remove(&id);
    }

    /// Queues `id` for asynchronous loading on a background thread if not yet resident/pending/failed.
    /// `with_textures` also decodes the textures of its own glTF materials.
    pub fn ensure_custom(&mut self, id: uuid::Uuid, with_textures: bool) {
        if self.custom.contains_key(&id)
            || self.failed.contains(&id)
            || self.pending.contains(&id)
        {
            return;
        }
        let Some((path, dress)) = self.source_of(&id) else {
            return;
        };
        self.pending.insert(id);
        let tx = self.tx.clone();
        ad_core::tasks::later(move || {
            let loaded = match dress {
                Source::Dress(dress) => crate::gltf_mesh::load_dressed(&path, &dress),
                Source::Shape(spec) => shape_from_text(&spec),
            };
            let res = loaded
                .map(|data| {
                    let textures = if with_textures {
                        decode_all(&texture_files(&data))
                    } else {
                        Vec::new()
                    };
                    (data, textures)
                })
                .map_err(|e| e.to_string());
            let _ = tx.send((id, res));
        });
    }

    fn source_of(&self, id: &uuid::Uuid) -> Option<(std::path::PathBuf, Source)> {
        if let Some(path) = self.custom_paths.get(id) {
            return Some((path.clone(), Source::Dress(Default::default())));
        }
        let spec = ad_world::made_mesh_spec(id)?;
        if let Some((model, dress)) = spec.split_once('#') {
            let path = self.custom_paths.get(&uuid::Uuid::parse_str(model).ok()?)?;
            return Some((path.clone(), Source::Dress(Dress::parse(dress, |id| {
                self.custom_paths.get(&uuid::Uuid::parse_str(id).ok()?).cloned()
            }))));
        }
        Some((Default::default(), Source::Shape(spec)))
    }

    /// Uploads any custom meshes that finished loading on background threads and returns
    /// their decoded textures.
    pub fn poll_loaded(&mut self, device: &wgpu::Device) -> Vec<DecodedTexture> {
        let mut decoded = Vec::new();
        for (id, result) in self.rx.try_iter() {
            self.pending.remove(&id);
            let label = self
                .custom_paths
                .get(&id)
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| id.to_string());
            match result {
                Ok((data, textures)) => {
                    decoded.extend(textures);
                    log::info!(
                        "Loaded mesh {label} ({} verts, {} tris)",
                        data.vertices.len(),
                        data.indices.len() / 3
                    );
                    let mut mesh = GpuMesh::from_raw(device, &label, &data.vertices, &data.indices);
                    mesh.lod_ranges = data.lod_ranges;
                    mesh.submeshes = data
                        .submeshes
                        .into_iter()
                        .map(|s| (s.lod_ranges, s.material))
                        .collect();
                    mesh.skeleton = data.skeleton;
                    self.custom.insert(id, mesh);
                }
                Err(error) => {
                    log::error!("Failed to load mesh {label}: {error}");
                    self.failed.insert(id);
                }
            }
        }
        decoded
    }

    pub fn get_batch(&self, shape: MeshShape, custom: Option<uuid::Uuid>) -> &GpuMesh {
        custom
            .and_then(|id| self.custom.get(&id))
            .unwrap_or_else(|| self.get(shape))
    }

    pub fn get(&self, shape: MeshShape) -> &GpuMesh {
        match shape {
            MeshShape::Cube => &self.cube,
            MeshShape::Sphere => &self.sphere,
            MeshShape::Plane => &self.plane,
            MeshShape::Cylinder => &self.cylinder,
            MeshShape::Torus => &self.torus,
        }
    }
}

/// Every distinct texture file used by the mesh's materials.
fn texture_files(data: &MeshData) -> Vec<(String, TextureKind)> {
    let mut files = Vec::new();
    for material in data.submeshes.iter().map(|s| &s.material) {
        for (image, kind) in [
            (&material.base_color_image, TextureKind::Color),
            (&material.normal_image, TextureKind::Data),
            (&material.metallic_roughness_image, TextureKind::Data),
        ] {
            if let Some(path) = image.as_deref().and_then(|p| p.to_str()) {
                let file = (path.to_owned(), kind);
                if !files.contains(&file) {
                    files.push(file);
                }
            }
        }
    }
    files
}

fn push_quad(
    verts: &mut Vec<Vertex>,
    indices: &mut Vec<u32>,
    p0: [f32; 3],
    p1: [f32; 3],
    p2: [f32; 3],
    p3: [f32; 3],
    n: [f32; 3],
    t: [f32; 4],
) {
    let base = verts.len() as u32;
    verts.push(Vertex {
        position: p0,
        normal: n,
        uv: [0.0, 1.0],
        tangent: t,
        joints: DEFAULT_JOINTS,
        weights: DEFAULT_WEIGHTS,
    });
    verts.push(Vertex {
        position: p1,
        normal: n,
        uv: [1.0, 1.0],
        tangent: t,
        joints: DEFAULT_JOINTS,
        weights: DEFAULT_WEIGHTS,
    });
    verts.push(Vertex {
        position: p2,
        normal: n,
        uv: [1.0, 0.0],
        tangent: t,
        joints: DEFAULT_JOINTS,
        weights: DEFAULT_WEIGHTS,
    });
    verts.push(Vertex {
        position: p3,
        normal: n,
        uv: [0.0, 0.0],
        tangent: t,
        joints: DEFAULT_JOINTS,
        weights: DEFAULT_WEIGHTS,
    });
    indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
}

pub fn build_plane() -> (Vec<Vertex>, Vec<u32>) {
    let mut v = Vec::with_capacity(4);
    let mut i = Vec::with_capacity(6);
    push_quad(
        &mut v,
        &mut i,
        [-0.5, 0.0, 0.5],
        [0.5, 0.0, 0.5],
        [0.5, 0.0, -0.5],
        [-0.5, 0.0, -0.5],
        [0.0, 1.0, 0.0],
        [1.0, 0.0, 0.0, 1.0],
    );
    (v, i)
}

pub fn build_cube() -> (Vec<Vertex>, Vec<u32>) {
    let mut v = Vec::with_capacity(24);
    let mut i = Vec::with_capacity(36);
    let h = 0.5;
    push_quad(
        &mut v,
        &mut i,
        [-h, -h, h],
        [h, -h, h],
        [h, h, h],
        [-h, h, h],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0, 1.0],
    );
    push_quad(
        &mut v,
        &mut i,
        [h, -h, -h],
        [-h, -h, -h],
        [-h, h, -h],
        [h, h, -h],
        [0.0, 0.0, -1.0],
        [-1.0, 0.0, 0.0, 1.0],
    );
    push_quad(
        &mut v,
        &mut i,
        [h, -h, h],
        [h, -h, -h],
        [h, h, -h],
        [h, h, h],
        [1.0, 0.0, 0.0],
        [0.0, 0.0, -1.0, 1.0],
    );
    push_quad(
        &mut v,
        &mut i,
        [-h, -h, -h],
        [-h, -h, h],
        [-h, h, h],
        [-h, h, -h],
        [-1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 1.0],
    );
    push_quad(
        &mut v,
        &mut i,
        [-h, h, h],
        [h, h, h],
        [h, h, -h],
        [-h, h, -h],
        [0.0, 1.0, 0.0],
        [1.0, 0.0, 0.0, 1.0],
    );
    push_quad(
        &mut v,
        &mut i,
        [-h, -h, -h],
        [h, -h, -h],
        [h, -h, h],
        [-h, -h, h],
        [0.0, -1.0, 0.0],
        [1.0, 0.0, 0.0, 1.0],
    );
    (v, i)
}

pub fn build_sphere(slices: u32, stacks: u32) -> (Vec<Vertex>, Vec<u32>) {
    let mut verts = Vec::new();
    let mut indices = Vec::new();
    let r = 0.5;

    for stack in 0..=stacks {
        let v = stack as f32 / stacks as f32;
        let phi = v * PI;
        let y = phi.cos();
        let sin_phi = phi.sin();

        for slice in 0..=slices {
            let u = slice as f32 / slices as f32;
            let theta = u * TAU;
            let x = sin_phi * theta.cos();
            let z = sin_phi * theta.sin();

            let normal = Vec3::new(x, y, z).normalize();
            let tangent = Vec3::new(-theta.sin(), 0.0, theta.cos()).normalize_or(Vec3::X);
            verts.push(Vertex {
                position: (normal * r).to_array(),
                normal: normal.to_array(),
                uv: [u, v],
                tangent: [tangent.x, tangent.y, tangent.z, 1.0],
                joints: DEFAULT_JOINTS,
                weights: DEFAULT_WEIGHTS,
            });
        }
    }

    let stride = slices + 1;
    for stack in 0..stacks {
        for slice in 0..slices {
            let i0 = stack * stride + slice;
            let i1 = i0 + stride;
            indices.extend_from_slice(&[i0, i0 + 1, i1, i0 + 1, i1 + 1, i1]);
        }
    }

    (verts, indices)
}

pub fn build_cylinder(segments: u32) -> (Vec<Vertex>, Vec<u32>) {
    let mut verts = Vec::new();
    let mut indices = Vec::new();
    let r = 0.5;
    let h = 0.5;

    for i in 0..=segments {
        let u = i as f32 / segments as f32;
        let theta = u * TAU;
        let (s, c) = theta.sin_cos();
        let n = [c, 0.0, s];
        let t = [-s, 0.0, c, 1.0];

        verts.push(Vertex {
            position: [c * r, -h, s * r],
            normal: n,
            uv: [u, 1.0],
            tangent: t,
            joints: DEFAULT_JOINTS,
            weights: DEFAULT_WEIGHTS,
        });
        verts.push(Vertex {
            position: [c * r, h, s * r],
            normal: n,
            uv: [u, 0.0],
            tangent: t,
            joints: DEFAULT_JOINTS,
            weights: DEFAULT_WEIGHTS,
        });
    }

    for i in 0..segments {
        let base = i * 2;
        indices.extend_from_slice(&[base, base + 3, base + 2, base, base + 1, base + 3]);
    }

    // Top cap
    let top_center = verts.len() as u32;
    verts.push(Vertex {
        position: [0.0, h, 0.0],
        normal: [0.0, 1.0, 0.0],
        uv: [0.5, 0.5],
        tangent: [1.0, 0.0, 0.0, 1.0],
        joints: DEFAULT_JOINTS,
        weights: DEFAULT_WEIGHTS,
    });
    for i in 0..=segments {
        let theta = (i as f32 / segments as f32) * TAU;
        let (s, c) = theta.sin_cos();
        verts.push(Vertex {
            position: [c * r, h, s * r],
            normal: [0.0, 1.0, 0.0],
            uv: [c * 0.5 + 0.5, s * 0.5 + 0.5],
            tangent: [1.0, 0.0, 0.0, 1.0],
            joints: DEFAULT_JOINTS,
            weights: DEFAULT_WEIGHTS,
        });
    }
    for i in 0..segments {
        indices.extend_from_slice(&[top_center, top_center + 1 + i + 1, top_center + 1 + i]);
    }

    // Bottom cap
    let bot_center = verts.len() as u32;
    verts.push(Vertex {
        position: [0.0, -h, 0.0],
        normal: [0.0, -1.0, 0.0],
        uv: [0.5, 0.5],
        tangent: [1.0, 0.0, 0.0, 1.0],
        joints: DEFAULT_JOINTS,
        weights: DEFAULT_WEIGHTS,
    });
    for i in 0..=segments {
        let theta = (i as f32 / segments as f32) * TAU;
        let (s, c) = theta.sin_cos();
        verts.push(Vertex {
            position: [c * r, -h, s * r],
            normal: [0.0, -1.0, 0.0],
            uv: [c * 0.5 + 0.5, s * 0.5 + 0.5],
            tangent: [1.0, 0.0, 0.0, 1.0],
            joints: DEFAULT_JOINTS,
            weights: DEFAULT_WEIGHTS,
        });
    }
    for i in 0..segments {
        indices.extend_from_slice(&[bot_center, bot_center + 1 + i, bot_center + 1 + i + 1]);
    }

    (verts, indices)
}

pub fn build_torus(
    major_segs: u32,
    minor_segs: u32,
    major_r: f32,
    minor_r: f32,
) -> (Vec<Vertex>, Vec<u32>) {
    let mut verts = Vec::new();
    let mut indices = Vec::new();

    for i in 0..=major_segs {
        let u = i as f32 / major_segs as f32;
        let phi = u * TAU;
        let (sin_p, cos_p) = phi.sin_cos();

        for j in 0..=minor_segs {
            let v = j as f32 / minor_segs as f32;
            let theta = v * TAU;
            let (sin_t, cos_t) = theta.sin_cos();

            let ring = major_r + minor_r * cos_t;
            let pos = Vec3::new(ring * cos_p, minor_r * sin_t, ring * sin_p);
            let normal = Vec3::new(cos_t * cos_p, sin_t, cos_t * sin_p).normalize();
            let tangent = Vec3::new(-sin_p, 0.0, cos_p).normalize();

            verts.push(Vertex {
                position: pos.to_array(),
                normal: normal.to_array(),
                uv: [u, v],
                tangent: [tangent.x, tangent.y, tangent.z, 1.0],
                joints: DEFAULT_JOINTS,
                weights: DEFAULT_WEIGHTS,
            });
        }
    }

    let stride = minor_segs + 1;
    for i in 0..major_segs {
        for j in 0..minor_segs {
            let a = i * stride + j;
            let b = a + stride;
            indices.extend_from_slice(&[a, a + 1, b, a + 1, b + 1, b]);
        }
    }

    (verts, indices)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn procedural_meshes_have_valid_indices_and_unit_normals() {
        for (verts, indices) in [
            build_cube(),
            build_plane(),
            build_sphere(16, 8),
            build_cylinder(16),
            build_torus(16, 8, 0.7, 0.25),
        ] {
            assert!(!verts.is_empty());
            assert_eq!(indices.len() % 3, 0);
            for &idx in &indices {
                assert!((idx as usize) < verts.len());
            }
            for v in &verts {
                let n = Vec3::from_array(v.normal);
                assert!((n.length() - 1.0).abs() < 1e-3);
            }
        }
    }
}

#[cfg(test)]
mod winding_tests {
    use super::*;

    /// A triangle seen from its back is lit from the wrong side.
    #[test]
    fn faces_of_every_shape_look_the_way_of_their_normals() {
        let mut bad = Vec::new();
        for (name, (verts, indices)) in [
            ("cube", build_cube()),
            ("sphere", build_sphere(12, 6)),
            ("plane", build_plane()),
            ("cylinder", build_cylinder(9)),
            ("cone", build_cone(0.0, 1.0, 2.0, 7)),
            ("torus", build_torus(12, 8, 0.7, 0.2)),
        ] {
            for t in indices.chunks_exact(3) {
                let [a, b, c] = [t[0], t[1], t[2]].map(|i| &verts[i as usize]);
                let at = |v: &Vertex| Vec3::from(v.position);
                let face = (at(b) - at(a)).cross(at(c) - at(a));
                let normal = Vec3::from(a.normal) + Vec3::from(b.normal) + Vec3::from(c.normal);
                if face.length() > 1e-6 && face.dot(normal) <= 0.0 { bad.push(name); }
            }
        }
        bad.dedup();
        assert!(bad.is_empty(), "inside out: {bad:?}");
    }
}
