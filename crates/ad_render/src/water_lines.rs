use ad_core::Vec3;
use ad_world::{
    ColliderShape, ComponentKind, LineComponent, OceanComponent, ParticleComponent, RigidBodyMode, TerrainComponent,
    World, MAX_WATER_VOLUMES,
};
use bytemuck::{Pod, Zeroable};
use std::collections::HashMap;
use wgpu::util::DeviceExt;

use crate::cull::sphere_visible;
use crate::scene_pipelines::Needs;

const INNER_PATCH_HALF: f32 = 120.0;
const INNER_CELLS: u32 = 240;
const OUTER_RING_CELLS: u32 = 12;
const OCEAN_SEGMENTS: u32 = INNER_CELLS + OUTER_RING_CELLS * 2;
const OUTER_HORIZON_HALF: f32 = 2200.0;
/// The grid is cut into squares of this many cells each way, and those out of view are not drawn.
const OCEAN_TILE_CELLS: u32 = 16;
const SHORE_MASK_N: usize = 96;
const SHORE_MASK_UPDATE_DIST: f32 = 4.0;
const MAX_LINE_VERTICES: usize = 65536;

/// A square of the water's grid: its corners around the middle of the waves and its indices.
struct OceanTile {
    min: [f32; 2],
    max: [f32; 2],
    indices: std::ops::Range<u32>,
}

/// Which parts of the index buffer lie in view, neighbours joined into one draw.
fn tiles_in_view(
    tiles: &[OceanTile],
    planes: &[glam::Vec4; 6],
    center: [f32; 2],
    low: f32,
    high: f32,
) -> Vec<std::ops::Range<u32>> {
    let mut ranges: Vec<std::ops::Range<u32>> = Vec::new();
    for tile in tiles {
        let min = [center[0] + tile.min[0], low, center[1] + tile.min[1]];
        let max = [center[0] + tile.max[0], high, center[1] + tile.max[1]];
        // Out of view when even the corner farthest along a plane's normal is behind it.
        let visible = planes.iter().all(|p| {
            let far = |i: usize, n: f32| if n >= 0.0 { max[i] * n } else { min[i] * n };
            far(0, p.x) + far(1, p.y) + far(2, p.z) + p.w >= 0.0
        });
        if !visible {
            continue;
        }
        match ranges.last_mut() {
            Some(last) if last.end == tile.indices.start => last.end = tile.indices.end,
            _ => ranges.push(tile.indices.clone()),
        }
    }
    ranges
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct OceanVertex {
    pos: [f32; 3],
    uv: [f32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct GpuOceanVolume {
    pos_shape: [f32; 4],
    extents_fade: [f32; 4],
    inv_rot: [f32; 4],
    shallow_col: [f32; 4],
    deep_col: [f32; 4],
    foam_col: [f32; 4],
    lava: [f32; 4],
    obsidian: [f32; 4],
}

impl Default for GpuOceanVolume {
    fn default() -> Self {
        Self {
            pos_shape: [0.0; 4],
            extents_fade: [1.0, 1.0, 1.0, 1.0],
            inv_rot: [0.0, 0.0, 0.0, 1.0],
            shallow_col: [0.0; 4],
            deep_col: [0.0; 4],
            foam_col: [0.0; 4],
            lava: [0.0; 4],
            obsidian: [0.0; 4],
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct OceanUniforms {
    shallow_color_opacity: [f32; 4],
    deep_color_scale: [f32; 4],
    foam_color_strength: [f32; 4],
    params: [f32; 4],
    shore_params: [f32; 4],
    depth_params: [f32; 4],
    vol_meta: [f32; 4],
    volumes: [GpuOceanVolume; MAX_WATER_VOLUMES],
    hulls: [[f32; 4]; ad_world::MAX_HULLS],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct LineVertex {
    pos: [f32; 3],
    color: [f32; 4],
    /// Where on a card (-1..1), which card (0 none), and 1 if it adds light.
    card: [f32; 4],
}

struct PierBox {
    center_xz: [f32; 2],
    inv_rot: ad_core::Quat,
    half_xz: [f32; 2],
}

struct Pipelines {
    ocean: wgpu::RenderPipeline,
    line: wgpu::RenderPipeline,
}

pub struct OceanAndLines {
    ocean_shader: wgpu::ShaderModule,
    ocean_layout: wgpu::PipelineLayout,
    line_shader: wgpu::ShaderModule,
    line_layout: wgpu::PipelineLayout,
    pipelines: HashMap<Needs, Pipelines>,
    ocean_bgl: wgpu::BindGroupLayout,
    ocean_vbuf: wgpu::Buffer,
    ocean_ibuf: wgpu::Buffer,
    ocean_tiles: Vec<OceanTile>,
    ocean_draws: Vec<std::ops::Range<u32>>,
    ocean_ubuf: wgpu::Buffer,
    shore_mask_tex: wgpu::Texture,
    shore_mask_view: wgpu::TextureView,
    shore_sampler: wgpu::Sampler,
    mask_center: [f32; 2],
    last_water_y: f32,

    line_vbuf: wgpu::Buffer,
    line_vertex_count: u32,
    /// The first of them: snowflakes, which the water is drawn over.
    under_vertex_count: u32,
    has_ocean: bool,
}

impl OceanAndLines {
    pub fn new(device: &wgpu::Device, frame_bgl: &wgpu::BindGroupLayout) -> Self {
        let ocean_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("OceanShader"),
            source: wgpu::ShaderSource::Wgsl(
                concat!(
                    include_str!("../../../assets/shaders/ocean.wgsl"),
                    include_str!("../../../assets/shaders/snow.wgsl")
                )
                .into(),
            ),
        });
        let ocean_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("OceanBGL"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });

        let shore_mask_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("OceanShoreMask"),
            size: wgpu::Extent3d {
                width: SHORE_MASK_N as u32,
                height: SHORE_MASK_N as u32,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let shore_mask_view = shore_mask_tex.create_view(&wgpu::TextureViewDescriptor::default());
        let shore_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("OceanShoreSampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });

        let ocean_ubuf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("OceanUniforms"),
            size: std::mem::size_of::<OceanUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let ocean_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("OceanPipelineLayout"),
            bind_group_layouts: &[Some(frame_bgl), Some(&ocean_bgl)],
            immediate_size: 0,
        });
        let (verts, indices, ocean_tiles) = build_ocean_grid();
        let ocean_vbuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("OceanVertices"),
            contents: bytemuck::cast_slice(&verts),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let ocean_ibuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("OceanIndices"),
            contents: bytemuck::cast_slice(&indices),
            usage: wgpu::BufferUsages::INDEX,
        });

        // 3D ribbon lines (fishing line, cast indicator, ropes)
        let line_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("LineShader"),
            source: wgpu::ShaderSource::Wgsl(
                include_str!("../../../assets/shaders/line.wgsl").into(),
            ),
        });
        let line_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("LinePipelineLayout"),
            bind_group_layouts: &[Some(frame_bgl)],
            immediate_size: 0,
        });
        let line_vbuf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("LineVertices"),
            size: (MAX_LINE_VERTICES * std::mem::size_of::<LineVertex>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        Self {
            ocean_shader,
            ocean_layout,
            line_shader,
            line_layout,
            pipelines: HashMap::new(),
            ocean_bgl,
            ocean_vbuf,
            ocean_ibuf,
            ocean_tiles,
            ocean_draws: Vec::new(),
            ocean_ubuf,
            shore_mask_tex,
            shore_mask_view,
            shore_sampler,
            mask_center: [f32::INFINITY, f32::INFINITY],
            last_water_y: f32::NAN,
            line_vbuf,
            line_vertex_count: 0,
            under_vertex_count: 0,
            has_ocean: false,
        }
    }

    fn make_pipelines(&self, device: &wgpu::Device, needs: Needs) -> Pipelines {
        let ocean_attributes = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x2];
        let line_attributes = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x4, 2 => Float32x4];
        let make = |label, module, layout, constants: &[(&str, f64)], stride: usize, attributes, blend, motion| {
            let compilation_options =
                wgpu::PipelineCompilationOptions { constants, ..Default::default() };
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module,
                    entry_point: Some("vs_main"),
                    compilation_options: compilation_options.clone(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: stride as u64,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes,
                    })],
                },
                primitive: Default::default(),
                // What is seen through the water shows in it, whether it was drawn before or after.
                depth_stencil: Some(needs.depth(false)),
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module,
                    entry_point: Some("fs_main"),
                    compilation_options,
                    targets: &needs.targets(Some(blend), motion),
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        Pipelines {
            ocean: make(
                "OceanPipeline",
                &self.ocean_shader,
                &self.ocean_layout,
                &needs.constants(),
                std::mem::size_of::<OceanVertex>(),
                &ocean_attributes[..],
                wgpu::BlendState::ALPHA_BLENDING,
                true,
            ),
            line: make(
                "LinePipeline",
                &self.line_shader,
                &self.line_layout,
                &[("VIEW", f64::from(needs.view as u32))],
                std::mem::size_of::<LineVertex>(),
                &line_attributes[..],
                wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING,
                false,
            ),
        }
    }

    fn update_shore_mask(&mut self, queue: &wgpu::Queue, world: &World, cx: f32, cz: f32, wy: f32) {
        let mut terrains: Vec<(Vec3, &TerrainComponent)> = Vec::new();
        let mut piers: Vec<PierBox> = Vec::new();

        for actor in &world.actors {
            if !actor.enabled {
                continue;
            }
            for comp in &actor.components {
                if !comp.active {
                    continue;
                }
                match &comp.kind {
                    ComponentKind::Terrain(t) if t.scene.visible => {
                        let mat = actor.component_world_matrix(comp);
                        let (_, _, pos) = mat.to_scale_rotation_translation();
                        let half = t.size_xz * 0.5;
                        if pos.x + half >= cx - INNER_PATCH_HALF - 4.0
                            && pos.x - half <= cx + INNER_PATCH_HALF + 4.0
                            && pos.z + half >= cz - INNER_PATCH_HALF - 4.0
                            && pos.z - half <= cz + INNER_PATCH_HALF + 4.0
                        {
                            terrains.push((pos, t));
                        }
                    }
                    ComponentKind::RigidBody(rb)
                        if rb.mode == RigidBodyMode::Fixed
                            && !rb.is_trigger
                            && rb.shape == ColliderShape::Cuboid =>
                    {
                        let mat = actor.component_world_matrix(comp);
                        let (s, rot, pos) = mat.to_scale_rotation_translation();
                        let he = rb.half_extents * s.abs();
                        if pos.y + he.y > wy - 0.25
                            && pos.y - he.y < wy + 8.0
                            && he.x < 80.0
                            && he.z < 80.0
                            && (pos.x - cx).abs() <= INNER_PATCH_HALF + he.x + 4.0
                            && (pos.z - cz).abs() <= INNER_PATCH_HALF + he.z + 4.0
                        {
                            piers.push(PierBox {
                                center_xz: [pos.x, pos.z],
                                inv_rot: rot.inverse(),
                                half_xz: [he.x, he.z],
                            });
                        }
                    }
                    _ => {}
                }
            }
        }

        let step = (INNER_PATCH_HALF * 2.0) / SHORE_MASK_N as f32;
        let mut land = [false; SHORE_MASK_N * SHORE_MASK_N];
        for j in 0..SHORE_MASK_N {
            let z = cz - INNER_PATCH_HALF + (j as f32 + 0.5) * step;
            let row = j * SHORE_MASK_N;
            for i in 0..SHORE_MASK_N {
                let x = cx - INNER_PATCH_HALF + (i as f32 + 0.5) * step;
                let mut is_land = false;
                for (tpos, t) in &terrains {
                    if let Some(lh) = t.sample_height_local(x - tpos.x, z - tpos.z) {
                        if tpos.y + lh > wy - 0.30 {
                            is_land = true;
                            break;
                        }
                    }
                }
                if !is_land {
                    for pier in &piers {
                        let rel = pier.inv_rot
                            * Vec3::new(x - pier.center_xz[0], 0.0, z - pier.center_xz[1]);
                        if rel.x.abs() <= pier.half_xz[0] && rel.z.abs() <= pier.half_xz[1] {
                            is_land = true;
                            break;
                        }
                    }
                }
                land[row + i] = is_land;
            }
        }

        // Exact 3x3 dilation from ocean_waves.gd: neighbors of land/pier get 0 wave amplitude.
        let mut mask_bytes = [255u8; SHORE_MASK_N * SHORE_MASK_N];
        for j in 0..SHORE_MASK_N {
            let row = j * SHORE_MASK_N;
            for i in 0..SHORE_MASK_N {
                if !land[row + i] {
                    continue;
                }
                let j0 = j.saturating_sub(1);
                let j1 = (j + 1).min(SHORE_MASK_N - 1);
                let i0 = i.saturating_sub(1);
                let i1 = (i + 1).min(SHORE_MASK_N - 1);
                for jj in j0..=j1 {
                    let drow = jj * SHORE_MASK_N;
                    for ii in i0..=i1 {
                        mask_bytes[drow + ii] = 0;
                    }
                }
            }
        }

        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.shore_mask_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &mask_bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(SHORE_MASK_N as u32),
                rows_per_image: Some(SHORE_MASK_N as u32),
            },
            wgpu::Extent3d {
                width: SHORE_MASK_N as u32,
                height: SHORE_MASK_N as u32,
                depth_or_array_layers: 1,
            },
        );
        self.mask_center = [cx, cz];
        ad_world::Sea::update(|sea| sea.mask = mask_bytes.to_vec());
        self.last_water_y = wy;
    }

    #[allow(clippy::too_many_arguments)]
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        needs: Needs,
        queue: &wgpu::Queue,
        camera: &crate::renderer::CameraView,
        world: &World,
        ocean: Option<(&OceanComponent, f32)>,
        lines: &[&LineComponent],
        cards: &[&ParticleComponent],
        time: f32,
        view: &[glam::Vec4; 6],
    ) {
        if !self.pipelines.contains_key(&needs) {
            let made = self.make_pipelines(device, needs);
            self.pipelines.insert(needs, made);
        }
        let camera_pos = camera.position;
        if let Some((o, water_y)) = ocean {
            self.has_ocean = true;
            // Snap wave patch center to 1m steps just like ocean_waves.gd `snappedf(..., 1.0)`.
            let snap_x = camera_pos.x.round();
            let snap_z = camera_pos.z.round();
            let dx = snap_x - self.mask_center[0];
            let dz = snap_z - self.mask_center[1];
            if !dx.is_finite()
                || !dz.is_finite()
                || (dx * dx + dz * dz) >= SHORE_MASK_UPDATE_DIST * SHORE_MASK_UPDATE_DIST
                || (water_y - self.last_water_y).abs() > 0.05
            {
                self.update_shore_mask(queue, world, snap_x, snap_z, water_y);
            }

            ad_world::Sea::update(|sea| {
                sea.time = time * o.wave_speed;
                sea.amp = o.wave_amp;
                sea.center = [snap_x, snap_z];
                sea.half = INNER_PATCH_HALF;
                sea.mask_center = self.mask_center;
            });
            let mut hulls = [[0.0; 4]; ad_world::MAX_HULLS];
            for (dst, src) in hulls.iter_mut().zip(&o.hulls) {
                *dst = *src;
            }

            let mut volumes = [GpuOceanVolume::default(); MAX_WATER_VOLUMES];
            // Every pixel of the water looks through them all, so those that color none are left out.
            let in_view = o.volumes.iter().filter(|v| {
                let reach = Vec3::from(v.half_extents).length() + v.edge_fade * 1.5;
                // The waves are calmer near lava, also just beside the picture.
                sphere_visible(view, Vec3::from(v.center), reach + 4.0)
            });
            let mut vcount = 0;
            for (dst, src) in volumes.iter_mut().zip(in_view) {
                vcount += 1;
                dst.pos_shape = [src.center[0], src.center[1], src.center[2], src.shape];
                dst.extents_fade = [
                    src.half_extents[0],
                    src.half_extents[1],
                    src.half_extents[2],
                    src.edge_fade,
                ];
                dst.inv_rot = src.inv_rot;
                dst.shallow_col = src.shallow_color;
                dst.deep_col = src.deep_color;
                dst.foam_col = src.foam_color;
                dst.lava = src.lava;
                dst.obsidian = src.obsidian;
            }
            let u = OceanUniforms {
                shallow_color_opacity: [
                    o.shallow_color.r,
                    o.shallow_color.g,
                    o.shallow_color.b,
                    o.opacity,
                ],
                deep_color_scale: [
                    o.deep_color.r,
                    o.deep_color.g,
                    o.deep_color.b,
                    o.wave_scale,
                ],
                foam_color_strength: [
                    o.foam_color.r,
                    o.foam_color.g,
                    o.foam_color.b,
                    o.foam_strength,
                ],
                params: [water_y, o.wave_amp, o.wave_speed, o.caustic_strength],
                shore_params: [
                    self.mask_center[0],
                    self.mask_center[1],
                    o.foam_width.max(0.02),
                    INNER_PATCH_HALF,
                ],
                depth_params: [
                    o.max_depth.max(0.1),
                    o.lava_glow,
                    o.lava_noise_scale.max(0.01),
                    o.obsidian_scale.max(0.01),
                ],
                vol_meta: [vcount as f32, snap_x, snap_z, 1.0],
                volumes,
                hulls,
            };
            queue.write_buffer(&self.ocean_ubuf, 0, bytemuck::bytes_of(&u));
            // Waves only raise the water, by no more than a few times their height.
            self.ocean_draws = tiles_in_view(
                &self.ocean_tiles,
                view,
                [snap_x, snap_z],
                water_y - 1.0,
                water_y + o.wave_amp.max(0.0) * 4.0 + 1.0,
            );
        } else {
            self.has_ocean = false;
        }

        let mut verts: Vec<LineVertex> = Vec::new();
        for line in lines {
            let segs = line.segments.clamp(1, 64);
            let half_w = (line.width * 0.5).max(0.004);
            let col = [line.color.r, line.color.g, line.color.b, line.color.a];
            let pts: Vec<Vec3> = (0..=segs)
                .map(|i| line.sample(i as f32 / segs as f32))
                .collect();
            for i in 0..segs as usize {
                if verts.len() + 6 > MAX_LINE_VERTICES {
                    break;
                }
                let p0 = pts[i];
                let p1 = pts[i + 1];
                let dir = (p1 - p0).normalize_or_zero();
                let to_cam = (camera_pos - (p0 + p1) * 0.5).normalize_or_zero();
                let mut side = dir.cross(to_cam);
                if side.length_squared() < 1e-5 {
                    side = Vec3::X;
                } else {
                    side = side.normalize();
                }
                let s = side * half_w;
                let a = LineVertex {
                    pos: (p0 - s).to_array(),
                    color: col,
                    card: [0.0; 4],
                };
                let b = LineVertex {
                    pos: (p0 + s).to_array(),
                    color: col,
                    card: [0.0; 4],
                };
                let c = LineVertex {
                    pos: (p1 + s).to_array(),
                    color: col,
                    card: [0.0; 4],
                };
                let d = LineVertex {
                    pos: (p1 - s).to_array(),
                    color: col,
                    card: [0.0; 4],
                };
                verts.extend_from_slice(&[a, b, c, a, c, d]);
            }
        }
        // Particles that face the camera, the farthest first.
        let (right, up) = (camera.rotation * Vec3::X, camera.rotation * Vec3::Y);
        // How far, where, half its width and height, colour and look.
        let mut flakes: Vec<(f32, Vec3, [Vec3; 2], [f32; 4], [f32; 2])> = Vec::new();
        for emitter in cards {
            let look = [emitter.card as f32, emitter.additive as u8 as f32];
            for p in &emitter.particles {
                let t = (p.age / p.lifetime.max(0.01)).clamp(0.0, 1.0);
                let color = emitter.color_at(t);
                if color[3] > 0.004 {
                    let half = p.size * emitter.swell_at(t) * 0.5;
                    let way = p.velocity * emitter.streak;
                    let way = right * way.dot(right) + up * way.dot(up);
                    let long = way.length();
                    let (at, axes) = if long > half * 0.1 {
                        let along = way / long;
                        let side = along.cross(camera.rotation * Vec3::Z);
                        (p.position - way * 0.5, [side * half, along * (half + long * 0.5)])
                    } else {
                        (p.position, [right * half, up * half])
                    };
                    flakes.push((p.position.distance_squared(camera_pos), at, axes, color, look));
                }
            }
        }
        flakes.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut under: Vec<LineVertex> = Vec::new();
        for (_, at, [side, along], color, look) in flakes {
            if verts.len() + under.len() + 6 > MAX_LINE_VERTICES {
                break;
            }
            let verts = if look[0] == 2.0 { &mut under } else { &mut verts };
            for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                verts.push(LineVertex {
                    pos: (at + side * x + along * y).to_array(),
                    color,
                    card: [x, y, look[0], look[1]],
                });
            }
        }
        self.under_vertex_count = under.len() as u32;
        under.append(&mut verts);
        let verts = under;
        self.line_vertex_count = verts.len() as u32;
        if !verts.is_empty() {
            queue.write_buffer(&self.line_vbuf, 0, bytemuck::cast_slice(&verts));
        }
    }

    pub fn water_in_view(&self) -> bool {
        self.has_ocean && !self.ocean_draws.is_empty()
    }

    pub fn create_ocean_bind_group(
        &self,
        device: &wgpu::Device,
        depth_view: &wgpu::TextureView,
        ground_points: &wgpu::Buffer,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("OceanBindGroup"),
            layout: &self.ocean_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.ocean_ubuf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(depth_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&self.shore_mask_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(&self.shore_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: ground_points.as_entire_binding(),
                },
            ],
        })
    }

    pub fn render<'a>(
        &'a self,
        pass: &mut wgpu::RenderPass<'a>,
        needs: Needs,
        frame_bg: &'a wgpu::BindGroup,
        ocean_bg: &'a wgpu::BindGroup,
    ) {
        let pipelines = &self.pipelines[&needs];
        if self.under_vertex_count > 0 {
            pass.set_pipeline(&pipelines.line);
            pass.set_bind_group(0, frame_bg, &[]);
            pass.set_vertex_buffer(0, self.line_vbuf.slice(..));
            pass.draw(0..self.under_vertex_count, 0..1);
        }
        if self.water_in_view() {
            pass.set_pipeline(&pipelines.ocean);
            pass.set_bind_group(0, frame_bg, &[]);
            pass.set_bind_group(1, ocean_bg, &[]);
            pass.set_vertex_buffer(0, self.ocean_vbuf.slice(..));
            pass.set_index_buffer(self.ocean_ibuf.slice(..), wgpu::IndexFormat::Uint32);
            for range in &self.ocean_draws {
                pass.draw_indexed(range.clone(), 0, 0..1);
            }
        }
    }

    pub fn has_lines(&self) -> bool {
        self.line_vertex_count > self.under_vertex_count
    }

    /// Lines and sparks are thinner than a pixel and move on their own: averaged over frames they
    /// would be gone, so they come after that.
    pub fn render_lines<'a>(
        &'a self,
        pass: &mut wgpu::RenderPass<'a>,
        needs: Needs,
        frame_bg: &'a wgpu::BindGroup,
    ) {
        if !self.has_lines() {
            return;
        }
        pass.set_pipeline(&self.pipelines[&needs].line);
        pass.set_bind_group(0, frame_bg, &[]);
        pass.set_vertex_buffer(0, self.line_vbuf.slice(..));
        pass.draw(self.under_vertex_count..self.line_vertex_count, 0..1);
    }
}

/// Builds a 1:1 `240x240` 1.0-meter inner wave patch (`[-120m .. +120m]`) seamlessly surrounded
/// by a flat horizon skirt reaching `[-2200m .. +2200m]`.
fn build_ocean_grid() -> (Vec<OceanVertex>, Vec<u32>, Vec<OceanTile>) {
    let n = OCEAN_SEGMENTS;
    let stride = n + 1;
    let mut verts = Vec::with_capacity((stride * stride) as usize);

    let coord_at = |idx: u32| -> f32 {
        if idx < OUTER_RING_CELLS {
            let t = (OUTER_RING_CELLS - idx) as f32 / OUTER_RING_CELLS as f32;
            -(INNER_PATCH_HALF + t.powf(2.4) * (OUTER_HORIZON_HALF - INNER_PATCH_HALF))
        } else if idx <= OUTER_RING_CELLS + INNER_CELLS {
            let inner_i = (idx - OUTER_RING_CELLS) as f32;
            -INNER_PATCH_HALF + inner_i * ((INNER_PATCH_HALF * 2.0) / INNER_CELLS as f32)
        } else {
            let k = idx - (OUTER_RING_CELLS + INNER_CELLS);
            let t = k as f32 / OUTER_RING_CELLS as f32;
            INNER_PATCH_HALF + t.powf(2.4) * (OUTER_HORIZON_HALF - INNER_PATCH_HALF)
        }
    };

    for z in 0..=n {
        let v = z as f32 / n as f32;
        let pz = coord_at(z);
        for x in 0..=n {
            let u = x as f32 / n as f32;
            let px = coord_at(x);
            verts.push(OceanVertex {
                pos: [px, 0.0, pz],
                uv: [u, v],
            });
        }
    }
    let mut indices = Vec::with_capacity((n * n * 6) as usize);
    let mut tiles = Vec::new();
    for tz in (0..n).step_by(OCEAN_TILE_CELLS as usize) {
        for tx in (0..n).step_by(OCEAN_TILE_CELLS as usize) {
            let (x1, z1) = ((tx + OCEAN_TILE_CELLS).min(n), (tz + OCEAN_TILE_CELLS).min(n));
            let first = indices.len() as u32;
            for z in tz..z1 {
                for x in tx..x1 {
                    let i00 = z * stride + x;
                    let i10 = i00 + 1;
                    let i01 = i00 + stride;
                    let i11 = i01 + 1;
                    indices.extend_from_slice(&[i00, i01, i10, i10, i01, i11]);
                }
            }
            tiles.push(OceanTile {
                min: [coord_at(tx), coord_at(tz)],
                max: [coord_at(x1), coord_at(z1)],
                indices: first..indices.len() as u32,
            });
        }
    }
    (verts, indices, tiles)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_water_in_view_is_drawn() {
        let (_, indices, tiles) = build_ocean_grid();
        // The squares split the whole grid between them.
        let all: u32 = tiles.iter().map(|t| t.indices.len() as u32).sum();
        assert_eq!(all, indices.len() as u32);
        // A box from -10 to 10 on every side.
        let planes = [Vec3::X, -Vec3::X, Vec3::Y, -Vec3::Y, Vec3::Z, -Vec3::Z]
            .map(|n| n.extend(10.0));
        let drawn: u32 = tiles_in_view(&tiles, &planes, [0.0, 0.0], -1.0, 1.0)
            .iter()
            .map(|r| r.len() as u32)
            .sum();
        assert!(drawn > 0 && drawn < all / 20, "{drawn} of {all}");
        // Water far under the view is not drawn at all.
        assert!(tiles_in_view(&tiles, &planes, [0.0, 0.0], -90.0, -80.0).is_empty());
    }
}
