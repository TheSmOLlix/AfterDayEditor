//! Reads triangle positions from a glTF / GLB so physics can build a hull or a mesh collider.

use std::path::Path;

use ad_core::{files, Vec3};
use rapier3d::prelude::*;

pub struct CollisionMesh {
    pub points: Vec<Vector>,
    pub indices: Vec<[u32; 3]>,
}

pub fn load_collision_mesh(path: &Path) -> anyhow::Result<CollisionMesh> {
    let mut gltf = gltf::Gltf::from_slice(&files::read(path)?)?;
    let folder = path.parent().unwrap_or(Path::new(""));
    let mut buffers = Vec::new();
    for buffer in gltf.document.buffers() {
        buffers.push(match buffer.source() {
            gltf::buffer::Source::Uri(uri) if !uri.starts_with("data:") => {
                let mut bytes = files::read(&folder.join(uri.replace("%20", " ")))?;
                anyhow::ensure!(bytes.len() >= buffer.length(), "{uri} is too short");
                bytes.resize(bytes.len().next_multiple_of(4), 0);
                gltf::buffer::Data(bytes)
            }
            source => gltf::buffer::Data::from_source(source, None).or_else(|error| {
                gltf.blob.take().map(gltf::buffer::Data).ok_or(error)
            })?,
        });
    }
    let scene = gltf
        .document
        .default_scene()
        .or_else(|| gltf.document.scenes().next())
        .ok_or_else(|| anyhow::anyhow!("glTF has no scene"))?;

    let mut mesh = CollisionMesh {
        points: Vec::new(),
        indices: Vec::new(),
    };
    for node in scene.nodes() {
        visit(&node, glam::Mat4::IDENTITY, &buffers, &mut mesh);
    }
    anyhow::ensure!(!mesh.points.is_empty(), "glTF has no vertices");
    Ok(mesh)
}

fn visit(
    node: &gltf::Node,
    parent: glam::Mat4,
    buffers: &[gltf::buffer::Data],
    mesh: &mut CollisionMesh,
) {
    let world = parent * glam::Mat4::from_cols_array_2d(&node.transform().matrix());
    if let Some(gltf_mesh) = node.mesh() {
        for primitive in gltf_mesh.primitives() {
            let reader = primitive.reader(|buffer| Some(&buffers[buffer.index()]));
            let Some(positions) = reader.read_positions() else {
                continue;
            };
            let base = mesh.points.len() as u32;
            for p in positions {
                let world_p = world.transform_point3(Vec3::from(p));
                mesh.points
                    .push(Vector::new(world_p.x, world_p.y, world_p.z));
            }
            if let Some(indices) = reader.read_indices() {
                let idx: Vec<u32> = indices.into_u32().collect();
                for tri in idx.chunks_exact(3) {
                    mesh.indices
                        .push([base + tri[0], base + tri[1], base + tri[2]]);
                }
            } else {
                let count = mesh.points.len() as u32 - base;
                for i in (0..count).step_by(3) {
                    if i + 2 < count {
                        mesh.indices.push([base + i, base + i + 1, base + i + 2]);
                    }
                }
            }
        }
    }
    for child in node.children() {
        visit(&child, world, buffers, mesh);
    }
}
