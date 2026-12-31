//! glTF 2.0 / GLB loader: merges every mesh primitive of the default scene into one
//! vertex/index buffer (node transforms baked in), and extracts the first base-color PBR material.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ad_core::files;
use glam::{Mat3, Mat4, Quat, Vec2, Vec3};

use crate::gpu_types::{Vertex, DEFAULT_JOINTS, DEFAULT_WEIGHTS};
use crate::skinning::{
    AnimationChannel, AnimationClip, ChannelValues, JointNode, Skeleton, MAX_JOINTS_PER_SKELETON,
};

#[derive(Debug, Clone, PartialEq)]
pub struct GltfMaterialInfo {
    pub base_color: [f32; 4],
    pub metallic: f32,
    pub roughness: f32,
    pub emissive: [f32; 3],
    pub emissive_strength: f32,
    pub pattern_id: f32,
    pub pattern_param: f32,
    pub base_color_image: Option<PathBuf>,
    pub normal_image: Option<PathBuf>,
    pub metallic_roughness_image: Option<PathBuf>,
    pub occlusion_image: Option<PathBuf>,
    pub emissive_image: Option<PathBuf>,
}

impl Default for GltfMaterialInfo {
    fn default() -> Self {
        Self {
            base_color: [1.0, 1.0, 1.0, 1.0],
            metallic: 0.0,
            roughness: 0.5,
            emissive: [0.0, 0.0, 0.0],
            emissive_strength: 0.0,
            pattern_id: 0.0,
            pattern_param: 0.0,
            base_color_image: None,
            normal_image: None,
            metallic_roughness_image: None,
            occlusion_image: None,
            emissive_image: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct SubMesh {
    pub index_start: u32,
    pub index_count: u32,
    pub lod_ranges: [(u32, u32); 3],
    pub material: GltfMaterialInfo,
}

pub struct MeshData {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    pub lod_ranges: [(u32, u32); 3],
    pub submeshes: Vec<SubMesh>,
    pub base_color: [f32; 4],
    pub metallic: f32,
    pub roughness: f32,
    pub base_color_image: Option<PathBuf>,
    pub normal_image: Option<PathBuf>,
    pub metallic_roughness_image: Option<PathBuf>,
    pub skeleton: Option<Arc<Skeleton>>,
}

fn parse_emissive_strengths(raw: &[u8]) -> Vec<f32> {
    let json_bytes = if raw.len() >= 20 && &raw[0..4] == b"glTF" {
        let len = u32::from_le_bytes([raw[12], raw[13], raw[14], raw[15]]) as usize;
        raw.get(20..20usize.saturating_add(len))
    } else {
        Some(raw)
    };
    let Some(val) = json_bytes.and_then(|b| serde_json::from_slice::<serde_json::Value>(b).ok())
    else {
        return Vec::new();
    };
    val.get("materials")
        .and_then(|m| m.as_array())
        .map(|arr| {
            arr.iter()
                .map(|mat| {
                    mat.get("extensions")
                        .and_then(|e| e.get("KHR_materials_emissive_strength"))
                        .and_then(|k| k.get("emissiveStrength"))
                        .and_then(|s| s.as_f64())
                        .unwrap_or(1.0) as f32
                })
                .collect()
        })
        .unwrap_or_default()
}

fn open(path: &Path) -> anyhow::Result<(gltf::Gltf, Vec<gltf::buffer::Data>, Vec<f32>)> {
    let raw = files::read(path)?;
    let emissive_strengths = parse_emissive_strengths(&raw);
    let mut gltf = gltf::Gltf::from_slice(&raw)?;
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
    Ok((gltf, buffers, emissive_strengths))
}

/// What an avatar wears: parts that are left out or shown, and other colours.
#[derive(Debug, Clone, Default)]
pub struct Dress {
    hide: Vec<String>,
    show: Vec<String>,
    /// `Node/Material` or only one of the two, and nine numbers: colour, metallic, roughness, glow.
    paint: Vec<(String, [f32; 9])>,
    /// Another model that moves with a bone: its file, the bone and its place there.
    wear: Vec<(PathBuf, String, Mat4)>,
}

impl Dress {
    pub fn parse(text: &str, file_of: impl Fn(&str) -> Option<PathBuf>) -> Self {
        let mut dress = Self::default();
        for part in text.split(';') {
            let Some((kind, value)) = part.split_once('=') else { continue };
            let names = || value.split(',').filter(|n| !n.is_empty()).map(String::from);
            match kind {
                "hide" => dress.hide.extend(names()),
                "show" => dress.show.extend(names()),
                "paint" => {
                    if let Some((target, numbers)) = value.rsplit_once(':') {
                        let mut paint = [1.0, 1.0, 1.0, 1.0, 0.0, 1.0, 0.0, 0.0, 0.0];
                        for (slot, n) in paint.iter_mut().zip(numbers.split(',')) {
                            *slot = n.parse().unwrap_or(*slot);
                        }
                        dress.paint.push((target.to_string(), paint));
                    }
                }
                "wear" => {
                    let Some((model, rest)) = value.split_once('@') else { continue };
                    let Some((bone, numbers)) = rest.rsplit_once(':') else { continue };
                    let mut n = [0.0f32, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0];
                    for (slot, text) in n.iter_mut().zip(numbers.split(',')) {
                        *slot = text.parse().unwrap_or(*slot);
                    }
                    if let Some(file) = file_of(model) {
                        let turn = Quat::from_euler(
                            glam::EulerRot::YXZ,
                            n[4].to_radians(),
                            n[3].to_radians(),
                            n[5].to_radians(),
                        );
                        let place = Mat4::from_scale_rotation_translation(
                            Vec3::splat(n[6]),
                            turn,
                            Vec3::new(n[0], n[1], n[2]),
                        );
                        dress.wear.push((file, bone.to_string(), place));
                    }
                }
                _ => {}
            }
        }
        dress
    }

    fn skips(&self, node: &str) -> bool {
        if self.hide.iter().any(|n| n == node) {
            return true;
        }
        !self.show.iter().any(|n| n == node) && should_skip_visual_node(node)
    }

    fn paint(&self, node: &str, material_name: Option<&str>, material: &mut GltfMaterialInfo) {
        for (target, p) in &self.paint {
            let hit = match target.split_once('/') {
                Some((n, m)) => (n.is_empty() || n == node) && Some(m) == material_name,
                None => target == node,
            };
            if hit {
                material.base_color = [p[0], p[1], p[2], p[3]];
                material.metallic = p[4];
                material.roughness = p[5];
                material.emissive = [p[6], p[7], p[8]];
                material.emissive_strength = if p[6] + p[7] + p[8] > 0.0 { 1.0 } else { 0.0 };
            }
        }
    }
}

pub fn load_gltf(path: &Path) -> anyhow::Result<MeshData> {
    load_dressed(path, &Dress::default())
}

pub fn load_dressed(path: &Path, dress: &Dress) -> anyhow::Result<MeshData> {
    let (gltf, buffers, emissive_strengths) = open(path)?;
    let scene = gltf
        .document
        .default_scene()
        .or_else(|| gltf.document.scenes().next())
        .ok_or_else(|| anyhow::anyhow!("glTF has no scene"))?;

    let mat = extract_first_material(path, &scene, &buffers, &emissive_strengths);
    // Read once per file: many primitives share a material and its images.
    let materials: Vec<GltfMaterialInfo> = gltf
        .document
        .materials()
        .map(|mat| {
            let strength = mat
                .index()
                .and_then(|i| emissive_strengths.get(i).copied())
                .unwrap_or(1.0);
            material_info(path, &mat, &buffers, strength)
        })
        .collect();
    let mut anim_builder = SkeletonBuilder::from_document(&gltf.document, &scene, &buffers);
    let mut data = MeshData {
        vertices: Vec::new(),
        indices: Vec::new(),
        lod_ranges: [(0, 0); 3],
        submeshes: Vec::new(),
        base_color: mat.base_color,
        metallic: mat.metallic,
        roughness: mat.roughness,
        base_color_image: mat.base_color_image,
        normal_image: mat.normal_image,
        metallic_roughness_image: mat.metallic_roughness_image,
        skeleton: None,
    };
    for node in scene.nodes() {
        visit(&materials, dress, &node, Mat4::IDENTITY, &buffers, &mut anim_builder, &mut data);
    }
    for (file, bone, place) in &dress.wear {
        let slot = (0..anim_builder.joint_node_indices.len()).find(|&i| {
            let node = anim_builder.joint_node_indices[i];
            gltf.document.nodes().nth(node).and_then(|n| n.name()) == Some(bone.as_str())
        });
        let Some(slot) = slot else { continue };
        let (worn, buffers, strengths) = open(file)?;
        let materials: Vec<GltfMaterialInfo> = worn
            .document
            .materials()
            .map(|mat| {
                let strength = mat.index().and_then(|i| strengths.get(i).copied());
                material_info(file, &mat, &buffers, strength.unwrap_or(1.0))
            })
            .collect();
        let bind = anim_builder.inverse_bind_matrices[slot].inverse();
        anim_builder.worn_on = Some(slot as u32);
        for node in worn.document.scenes().next().into_iter().flat_map(|s| s.nodes()) {
            visit(
                &materials,
                &Dress::default(),
                &node,
                bind * *place,
                &buffers,
                &mut anim_builder,
                &mut data,
            );
        }
        anim_builder.worn_on = None;
    }
    anyhow::ensure!(
        !data.indices.is_empty(),
        "glTF contains no triangle geometry: {}",
        path.display()
    );
    data.skeleton = anim_builder.finish();
    join_materials(&mut data);
    data.lod_ranges =
        crate::lod::build_mesh_lods(&mut data.vertices, &mut data.indices, &mut data.submeshes);
    Ok(data)
}

/// Lightweight glTF material reader: extracts base color, metallic, roughness, and base-color texture path without building mesh buffers.
pub fn read_gltf_material(path: &Path) -> anyhow::Result<GltfMaterialInfo> {
    let (gltf, buffers, emissive_strengths) = open(path)?;
    let scene = gltf
        .document
        .default_scene()
        .or_else(|| gltf.document.scenes().next())
        .ok_or_else(|| anyhow::anyhow!("glTF has no scene"))?;
    Ok(extract_first_material(path, &scene, &buffers, &emissive_strengths))
}

fn extract_first_material(
    path: &Path,
    scene: &gltf::Scene,
    buffers: &[gltf::buffer::Data],
    emissive_strengths: &[f32],
) -> GltfMaterialInfo {
    for node in scene.nodes() {
        if let Some(info) = find_material_in_node(path, &node, buffers, emissive_strengths) {
            return info;
        }
    }
    GltfMaterialInfo::default()
}

fn material_info(
    path: &Path,
    mat: &gltf::Material<'_>,
    buffers: &[gltf::buffer::Data],
    ext_emissive_strength: f32,
) -> GltfMaterialInfo {
    let pbr = mat.pbr_metallic_roughness();
    let base_color_image = pbr.base_color_texture().and_then(|tex| {
        let src = tex.texture().source();
        resolve_image_source(path, src.index(), src.source(), buffers)
    });
    let normal_image = mat.normal_texture().and_then(|tex| {
        let src = tex.texture().source();
        resolve_image_source(path, src.index(), src.source(), buffers)
    });
    let metallic_roughness_image = pbr.metallic_roughness_texture().and_then(|tex| {
        let src = tex.texture().source();
        resolve_image_source(path, src.index(), src.source(), buffers)
    });
    let occlusion_image = mat.occlusion_texture().and_then(|tex| {
        let src = tex.texture().source();
        resolve_image_source(path, src.index(), src.source(), buffers)
    });
    let emissive_image = mat.emissive_texture().and_then(|tex| {
        let src = tex.texture().source();
        resolve_image_source(path, src.index(), src.source(), buffers)
    });
    let emissive = mat.emissive_factor();
    let has_emissive =
        emissive[0] > 0.0 || emissive[1] > 0.0 || emissive[2] > 0.0 || emissive_image.is_some();
    GltfMaterialInfo {
        base_color: pbr.base_color_factor(),
        metallic: pbr.metallic_factor(),
        roughness: pbr.roughness_factor(),
        emissive,
        emissive_strength: if has_emissive { ext_emissive_strength } else { 0.0 },
        pattern_id: 0.0,
        pattern_param: 0.0,
        base_color_image,
        normal_image,
        metallic_roughness_image,
        occlusion_image,
        emissive_image,
    }
}

/// The glTF default material, used by primitives without one.
fn default_material(mat: &gltf::Material<'_>) -> GltfMaterialInfo {
    let pbr = mat.pbr_metallic_roughness();
    GltfMaterialInfo {
        base_color: pbr.base_color_factor(),
        metallic: pbr.metallic_factor(),
        roughness: pbr.roughness_factor(),
        ..Default::default()
    }
}

fn find_material_in_node(
    path: &Path,
    node: &gltf::Node,
    buffers: &[gltf::buffer::Data],
    emissive_strengths: &[f32],
) -> Option<GltfMaterialInfo> {
    if let Some(mesh) = node.mesh() {
        for prim in mesh.primitives() {
            let mat = prim.material();
            if let Some(idx) = mat.index() {
                let strength = emissive_strengths.get(idx).copied().unwrap_or(1.0);
                return Some(material_info(path, &mat, buffers, strength));
            }
        }
    }
    for child in node.children() {
        if let Some(info) = find_material_in_node(path, &child, buffers, emissive_strengths) {
            return Some(info);
        }
    }
    None
}

fn resolve_image_source(
    gltf_path: &Path,
    image_index: usize,
    source: gltf::image::Source<'_>,
    buffers: &[gltf::buffer::Data],
) -> Option<PathBuf> {
    let gltf_dir = gltf_path.parent().unwrap_or_else(|| Path::new("."));
    match source {
        gltf::image::Source::Uri { uri, .. } => {
            if uri.starts_with("data:") {
                None
            } else {
                Some(gltf_dir.join(uri))
            }
        }
        gltf::image::Source::View { view, mime_type } => {
            let buf = buffers.get(view.buffer().index())?;
            let start = view.offset();
            let end = start.checked_add(view.length())?;
            let bytes = buf.0.get(start..end)?;
            let ext = if mime_type.contains("jpeg") || mime_type.contains("jpg") {
                "jpg"
            } else {
                "png"
            };
            let cache_dir = gltf_dir.join(".adcache");
            let stem = gltf_path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("mesh");
            let out_path = cache_dir.join(format!("{stem}_img{image_index}.{ext}"));
            files::put(&out_path, bytes).ok()?;
            Some(out_path)
        }
    }
}

struct SkeletonBuilder {
    nodes: Vec<JointNode>,
    joint_node_indices: Vec<usize>,
    inverse_bind_matrices: Vec<Mat4>,
    clips: Vec<AnimationClip>,
    has_skin: bool,
    rigid_joint_slots: HashMap<usize, u32>,
    /// Everything that is read now moves with this joint.
    worn_on: Option<u32>,
}

impl SkeletonBuilder {
    fn from_document(
        doc: &gltf::Document,
        scene: &gltf::Scene,
        buffers: &[gltf::buffer::Data],
    ) -> Self {
        let mut nodes: Vec<JointNode> = doc
            .nodes()
            .map(|n| {
                let (t, r, s) = n.transform().decomposed();
                JointNode {
                    name: n.name().unwrap_or("Node").to_string(),
                    parent: None,
                    base_translation: Vec3::from(t),
                    base_rotation: Quat::from_xyzw(r[0], r[1], r[2], r[3]).normalize(),
                    base_scale: Vec3::from(s),
                }
            })
            .collect();
        for n in doc.nodes() {
            let parent_idx = n.index();
            for child in n.children() {
                if let Some(entry) = nodes.get_mut(child.index()) {
                    entry.parent = Some(parent_idx);
                }
            }
        }

        let clips = extract_animations(doc, buffers);

        let mut joint_node_indices = Vec::new();
        let mut inverse_bind_matrices = Vec::new();
        let mut has_skin = false;
        if let Some(skin) = find_first_skin(scene) {
            has_skin = true;
            for j in skin.joints().take(MAX_JOINTS_PER_SKELETON) {
                joint_node_indices.push(j.index());
            }
            let ibms = skin
                .reader(|b| buffers.get(b.index()).map(|d| &d.0[..]))
                .read_inverse_bind_matrices()
                .map(|it| it.map(|m| Mat4::from_cols_array_2d(&m)).collect::<Vec<_>>())
                .unwrap_or_default();
            for i in 0..joint_node_indices.len() {
                inverse_bind_matrices.push(ibms.get(i).copied().unwrap_or(Mat4::IDENTITY));
            }
        }

        Self {
            nodes,
            joint_node_indices,
            inverse_bind_matrices,
            clips,
            has_skin,
            rigid_joint_slots: HashMap::new(),
            worn_on: None,
        }
    }

    fn rigid_joint_for_node(&mut self, node_index: usize, world: Mat4) -> Option<u32> {
        if self.worn_on.is_some() {
            return self.worn_on;
        }
        if self.has_skin || self.clips.is_empty() {
            return None;
        }
        if let Some(&slot) = self.rigid_joint_slots.get(&node_index) {
            return Some(slot);
        }
        if self.joint_node_indices.len() >= MAX_JOINTS_PER_SKELETON {
            return Some((MAX_JOINTS_PER_SKELETON - 1) as u32);
        }
        let slot = self.joint_node_indices.len() as u32;
        self.joint_node_indices.push(node_index);
        self.inverse_bind_matrices.push(world.inverse());
        self.rigid_joint_slots.insert(node_index, slot);
        Some(slot)
    }

    fn finish(self) -> Option<Arc<Skeleton>> {
        if self.joint_node_indices.is_empty() && self.clips.is_empty() {
            return None;
        }
        Some(Arc::new(Skeleton {
            nodes: self.nodes,
            joint_node_indices: self.joint_node_indices,
            inverse_bind_matrices: self.inverse_bind_matrices,
            clips: self.clips,
        }))
    }
}

fn find_first_skin<'a>(scene: &'a gltf::Scene<'a>) -> Option<gltf::Skin<'a>> {
    for node in scene.nodes() {
        if let Some(skin) = find_skin_in_node(node) {
            return Some(skin);
        }
    }
    None
}

fn find_skin_in_node<'a>(node: gltf::Node<'a>) -> Option<gltf::Skin<'a>> {
    if let Some(skin) = node.skin() {
        return Some(skin);
    }
    for child in node.children() {
        if let Some(skin) = find_skin_in_node(child) {
            return Some(skin);
        }
    }
    None
}

fn extract_animations(doc: &gltf::Document, buffers: &[gltf::buffer::Data]) -> Vec<AnimationClip> {
    let mut clips = Vec::new();
    for anim in doc.animations() {
        let mut channels = Vec::new();
        let mut duration = 0.0f32;
        for channel in anim.channels() {
            let reader = channel.reader(|b| buffers.get(b.index()).map(|d| &d.0[..]));
            let Some(times) = reader.read_inputs().map(|it| it.collect::<Vec<_>>()) else {
                continue;
            };
            if times.is_empty() {
                continue;
            }
            if let Some(&last) = times.last() {
                duration = duration.max(last);
            }
            let values = match reader.read_outputs() {
                Some(gltf::animation::util::ReadOutputs::Translations(it)) => {
                    ChannelValues::Translation(it.map(Vec3::from).collect())
                }
                Some(gltf::animation::util::ReadOutputs::Rotations(it)) => ChannelValues::Rotation(
                    it.into_f32()
                        .map(|q| Quat::from_xyzw(q[0], q[1], q[2], q[3]).normalize())
                        .collect(),
                ),
                Some(gltf::animation::util::ReadOutputs::Scales(it)) => {
                    ChannelValues::Scale(it.map(Vec3::from).collect())
                }
                _ => continue,
            };
            channels.push(AnimationChannel {
                node_index: channel.target().node().index(),
                times,
                values,
            });
        }
        if !channels.is_empty() {
            clips.push(AnimationClip {
                name: anim.name().unwrap_or("Animation").to_string(),
                duration,
                channels,
            });
        }
    }
    clips
}

fn should_skip_visual_node(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with("-colonly") || lower.ends_with("-noimp") {
        return true;
    }
    if name == "SmokePuff" || name == "Hair_FullTop" {
        return true;
    }
    for prefix in ["Hat_", "Neck_", "Top_", "Bottom_", "Shoes_"] {
        if let Some(rest) = name.strip_prefix(prefix) {
            if matches!(rest, "1" | "2" | "3") {
                return true;
            }
        }
    }
    false
}

fn visit(
    materials: &[GltfMaterialInfo],
    dress: &Dress,
    node: &gltf::Node,
    parent: Mat4,
    buffers: &[gltf::buffer::Data],
    skel: &mut SkeletonBuilder,
    out: &mut MeshData,
) {
    let node_name = node.name().unwrap_or("");
    let world = parent * Mat4::from_cols_array_2d(&node.transform().matrix());
    if !dress.skips(node_name) {
        let has_skin = node.skin().is_some();
        if let Some(mesh) = node.mesh() {
            let rigid_joint = if has_skin {
                None
            } else {
                skel.rigid_joint_for_node(node.index(), world)
            };
            let vertex_world = if has_skin { Mat4::IDENTITY } else { world };
            for prim in mesh.primitives() {
                if prim.mode() != gltf::mesh::Mode::Triangles {
                    continue;
                }
                add_primitive(
                    materials,
                    dress,
                    node_name,
                    &prim,
                    vertex_world,
                    has_skin,
                    rigid_joint,
                    buffers,
                    out,
                );
            }
        }
    }
    for child in node.children() {
        visit(materials, dress, &child, world, buffers, skel, out);
    }
}

fn add_primitive(
    materials: &[GltfMaterialInfo],
    dress: &Dress,
    node_name: &str,
    prim: &gltf::Primitive,
    world: Mat4,
    use_prim_skin: bool,
    rigid_joint: Option<u32>,
    buffers: &[gltf::buffer::Data],
    out: &mut MeshData,
) {
    let reader = prim.reader(|b| buffers.get(b.index()).map(|d| &d.0[..]));
    let Some(positions) = reader.read_positions().map(|p| p.collect::<Vec<_>>()) else {
        return;
    };
    let count = positions.len();
    let indices: Vec<u32> = match reader.read_indices() {
        Some(i) => i.into_u32().collect(),
        None => (0..count as u32).collect(),
    };
    let normals: Option<Vec<[f32; 3]>> = reader.read_normals().map(|n| n.collect());
    let uvs: Option<Vec<[f32; 2]>> = reader.read_tex_coords(0).map(|u| u.into_f32().collect());
    let tangents: Option<Vec<[f32; 4]>> = reader.read_tangents().map(|t| t.collect());
    let prim_joints: Option<Vec<[u16; 4]>> = if use_prim_skin {
        reader.read_joints(0).map(|j| j.into_u16().collect())
    } else {
        None
    };
    let prim_weights: Option<Vec<[f32; 4]>> = if use_prim_skin {
        reader.read_weights(0).map(|w| w.into_f32().collect())
    } else {
        None
    };

    let normal_mat = Mat3::from_mat4(world).inverse().transpose();
    let det_negative = world.determinant() < 0.0;

    let pos: Vec<Vec3> = positions
        .iter()
        .map(|p| world.transform_point3(Vec3::from(*p)))
        .collect();

    let nrm: Vec<Vec3> = match &normals {
        Some(n) => n
            .iter()
            .map(|n| (normal_mat * Vec3::from(*n)).normalize_or(Vec3::Y))
            .collect(),
        None => smooth_normals(&pos, &indices),
    };
    let uv: Vec<Vec2> = match &uvs {
        Some(u) => u.iter().map(|u| Vec2::from(*u)).collect(),
        None => vec![Vec2::ZERO; count],
    };
    let tan: Vec<[f32; 4]> = match &tangents {
        Some(t) => t
            .iter()
            .map(|t| {
                let v = (Mat3::from_mat4(world) * Vec3::new(t[0], t[1], t[2])).normalize_or(Vec3::X);
                [v.x, v.y, v.z, t[3]]
            })
            .collect(),
        None => compute_tangents(&pos, &nrm, &uv, &indices),
    };

    let max_joint = (MAX_JOINTS_PER_SKELETON - 1) as u32;
    let base = out.vertices.len() as u32;
    for i in 0..count {
        let (joints, weights) = if use_prim_skin {
            let j = prim_joints
                .as_ref()
                .and_then(|arr| arr.get(i))
                .map(|raw| {
                    [
                        (raw[0] as u32).min(max_joint),
                        (raw[1] as u32).min(max_joint),
                        (raw[2] as u32).min(max_joint),
                        (raw[3] as u32).min(max_joint),
                    ]
                })
                .unwrap_or(DEFAULT_JOINTS);
            let w = prim_weights
                .as_ref()
                .and_then(|arr| arr.get(i).copied())
                .map(|raw| {
                    let sum = raw[0] + raw[1] + raw[2] + raw[3];
                    if sum > 1e-6 {
                        [raw[0] / sum, raw[1] / sum, raw[2] / sum, raw[3] / sum]
                    } else {
                        DEFAULT_WEIGHTS
                    }
                })
                .unwrap_or(DEFAULT_WEIGHTS);
            (j, w)
        } else if let Some(slot) = rigid_joint {
            ([slot.min(max_joint), 0, 0, 0], DEFAULT_WEIGHTS)
        } else {
            (DEFAULT_JOINTS, DEFAULT_WEIGHTS)
        };
        out.vertices.push(Vertex {
            position: pos[i].to_array(),
            normal: nrm[i].to_array(),
            uv: uv[i].to_array(),
            tangent: tan[i],
            joints,
            weights,
        });
    }
    let index_start = out.indices.len() as u32;
    for tri in indices.chunks_exact(3) {
        if det_negative {
            // Mirrored transform flips winding.
            out.indices
                .extend_from_slice(&[base + tri[0], base + tri[2], base + tri[1]]);
        } else {
            out.indices
                .extend_from_slice(&[base + tri[0], base + tri[1], base + tri[2]]);
        }
    }
    let index_count = out.indices.len() as u32 - index_start;
    if index_count > 0 {
        let mut material = match prim.material().index().and_then(|i| materials.get(i)) {
            Some(material) => material.clone(),
            None => default_material(&prim.material()),
        };
        if node_name.starts_with("Lava") {
            material.pattern_id = 6.0; // SurfacePattern::LavaCozy (volcano.gd _apply_lava_shader)
            material.emissive_strength = 1.3;
            material.pattern_param = if node_name.starts_with("Lava_Pool") {
                0.08
            } else {
                0.22
            };
        }
        dress.paint(node_name, prim.material().name(), &mut material);
        out.submeshes.push(SubMesh {
            index_start,
            index_count,
            lod_ranges: [(index_start, index_count); 3],
            material,
        });
    }
}

/// What is made of the same material becomes one part: every part is a draw of its own, and a hut
/// may have a hundred planks.
fn join_materials(data: &mut MeshData) {
    let mut parts: Vec<(GltfMaterialInfo, Vec<u32>)> = Vec::new();
    for sub in std::mem::take(&mut data.submeshes) {
        let range = sub.index_start as usize..(sub.index_start + sub.index_count) as usize;
        let place = parts.iter().position(|(material, _)| *material == sub.material);
        let place = place.unwrap_or_else(|| {
            parts.push((sub.material, Vec::new()));
            parts.len() - 1
        });
        parts[place].1.extend_from_slice(&data.indices[range]);
    }
    data.indices.clear();
    for (material, indices) in parts {
        let (index_start, index_count) = (data.indices.len() as u32, indices.len() as u32);
        data.indices.extend(indices);
        data.submeshes.push(SubMesh {
            index_start,
            index_count,
            lod_ranges: [(index_start, index_count); 3],
            material,
        });
    }
}

fn smooth_normals(pos: &[Vec3], indices: &[u32]) -> Vec<Vec3> {
    let mut n = vec![Vec3::ZERO; pos.len()];
    for tri in indices.chunks_exact(3) {
        let (a, b, c) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
        let face = (pos[b] - pos[a]).cross(pos[c] - pos[a]);
        n[a] += face;
        n[b] += face;
        n[c] += face;
    }
    n.into_iter().map(|v| v.normalize_or(Vec3::Y)).collect()
}

fn compute_tangents(pos: &[Vec3], nrm: &[Vec3], uv: &[Vec2], indices: &[u32]) -> Vec<[f32; 4]> {
    let mut tan = vec![Vec3::ZERO; pos.len()];
    let mut bit = vec![Vec3::ZERO; pos.len()];
    for tri in indices.chunks_exact(3) {
        let (a, b, c) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
        let e1 = pos[b] - pos[a];
        let e2 = pos[c] - pos[a];
        let d1 = uv[b] - uv[a];
        let d2 = uv[c] - uv[a];
        let det = d1.x * d2.y - d2.x * d1.y;
        if det.abs() < 1e-12 {
            continue;
        }
        let r = 1.0 / det;
        let t = (e1 * d2.y - e2 * d1.y) * r;
        let bt = (e2 * d1.x - e1 * d2.x) * r;
        for i in [a, b, c] {
            tan[i] += t;
            bit[i] += bt;
        }
    }
    (0..pos.len())
        .map(|i| {
            let n = nrm[i];
            let mut t = tan[i] - n * n.dot(tan[i]);
            if t.length_squared() < 1e-12 {
                t = n.any_orthonormal_vector();
            }
            let t = t.normalize();
            let w = if n.cross(t).dot(bit[i]) < 0.0 { -1.0 } else { 1.0 };
            [t.x, t.y, t.z, w]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn planks_of_the_same_wood_are_one_part() {
        let part = |start: u32, red: f32| SubMesh {
            index_start: start,
            index_count: 3,
            lod_ranges: [(start, 3); 3],
            material: GltfMaterialInfo { base_color: [red, 0.0, 0.0, 1.0], ..Default::default() },
        };
        let mut data = MeshData {
            vertices: Vec::new(),
            indices: (0..12).collect(),
            lod_ranges: [(0, 12); 3],
            submeshes: vec![part(0, 1.0), part(3, 0.5), part(6, 1.0), part(9, 0.5)],
            base_color: [1.0; 4],
            metallic: 0.0,
            roughness: 1.0,
            base_color_image: None,
            normal_image: None,
            metallic_roughness_image: None,
            skeleton: None,
        };
        join_materials(&mut data);
        assert_eq!(data.indices, [0, 1, 2, 6, 7, 8, 3, 4, 5, 9, 10, 11]);
        let parts: Vec<_> = data.submeshes.iter().map(|s| (s.index_start, s.index_count, s.material.base_color[0])).collect();
        assert_eq!(parts, [(0, 6, 1.0), (6, 6, 0.5)]);
    }
}
