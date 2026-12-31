use ad_core::Vec3;
use ad_world::{ComponentKind, MeshShape, World};
use glam::camera::rh::{proj::directx, view as rh_view};
use std::collections::HashMap;
use wgpu::util::DeviceExt;

use crate::cull::{frustum_planes, join_parts, sphere_visible, Draw, Item, Part, View, MAX_DRAWN};
use crate::gpu_types::{
    BloomUniforms, ClassicUniforms, FrameUniforms, GpuPointLight, GpuTerrainMaterial,
    IblBakeUniforms, InstanceData, PassUniforms, SsaoUniforms, TaaUniforms,
    TonemapUniforms, Vertex,
};
use crate::material_textures::{MaterialTextures, TextureKind};
use crate::mesh::{GpuMesh, MeshLibrary};
use crate::paint_layer::PaintLayerGpu;
use crate::debug;
use crate::gpu_timer::GpuTimer;
use crate::scene_pipelines::{Needs, ScenePipelines, SceneShaders, Surface};
use crate::skinning::{MAX_JOINTS_PER_SKELETON, MAX_SKINNED_INSTANCES};
use crate::point_shadows::{PointShadowCaster, PointShadows, MAX_POINT_SHADOWS};
use crate::spot_lights::{PlacedSpot, SpotFrame, SpotLights};

/// Joint matrices of one frame. The buffer holds this frame's, then the previous frame's.
/// Keep in step with `PREVIOUS_SKIN` in `pbr.wgsl`.
const MAX_SKIN_MATRICES: usize = MAX_SKINNED_INSTANCES * MAX_JOINTS_PER_SKELETON;

const SHADOW_MAP_SIZE: u32 = 2048;
const SHADOW_CASCADES: u32 = 3;

/// A shadow map and the view it was drawn for.
#[derive(Clone, Copy, Default)]
struct ShadowKept {
    sun: Vec3,
    forward: Vec3,
    position: Vec3,
    reach: f32,
    view_proj: glam::Mat4,
}

#[derive(Default)]
struct ShadowsKept {
    maps: [ShadowKept; SHADOW_CASCADES as usize],
}

/// A browser counts as one: that is where it is slowest.
const ON_PHONE: bool = cfg!(any(target_os = "android", target_os = "ios", target_arch = "wasm32"));

const MAX_INSTANCES: usize = 16384;
const MAX_POINT_LIGHTS: usize = 32;
const MAX_TERRAINS: usize = 16;
const MAX_GROUND_POINTS: usize = 257 * 257;
/// After the points: how snow lies around the player (128 x 128 bytes), then the boot prints.
const SNOW_COVER: &[u8] = include_bytes!("../../../assets/textures/snow_cover.bin");
const MAX_BOOT_PRINTS: usize = 256;
/// One around every eight prints and, first, one around them all.
const PRINT_CIRCLES: usize = 1 + MAX_BOOT_PRINTS / 8;
const GROUND_BUFFER_WORDS: usize =
    MAX_GROUND_POINTS * MAX_TERRAINS + SNOW_COVER.len() / 4 + 3 + MAX_BOOT_PRINTS * 5 + PRINT_CIRCLES * 3;
/// The heights of the points come last, with one more row and column: the start of the next terrain.
const MAX_GROUND_HEIGHTS: usize = 258 * 258;
const HEIGHTS_AT: usize = GROUND_BUFFER_WORDS;
const BLOOM_MIPS: usize = 5;
const IBL_CUBE_SIZE: u32 = 64;
const IBL_CUBE_MIPS: u32 = 5;

struct IblBakeSlice {
    view: wgpu::TextureView,
    uniform_buf: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    mip: u32,
    face: u32,
}

#[derive(Clone, Copy, Debug)]
pub struct CameraView {
    pub position: Vec3,
    pub rotation: ad_core::Quat,
    pub fov_deg: f32,
    pub near_plane: f32,
    pub far_plane: f32,
}

#[derive(Clone, Copy)]
struct Passes {
    cast_shadow: bool,
    hidden_from_camera: bool,
    /// The component it belongs to, for its parts are told apart by their materials.
    owner: u32,
}

struct DrawBatch {
    shape: MeshShape,
    custom: Option<uuid::Uuid>,
    terrain_chunk: Option<(uuid::Uuid, usize)>,
    index_start: u32,
    index_count: u32,
    glass: Glass,
    surface: Surface,
}

/// What can be seen through is drawn after everything solid, the farthest first.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Glass {
    Solid,
    /// Farther than the middle of the water: the water covers it.
    BeforeWater,
    AfterWater,
}

struct BloomMip {
    view: wgpu::TextureView,
    width: u32,
    height: u32,
    down_bind_group: wgpu::BindGroup,
    up_bind_group: wgpu::BindGroup,
    down_uniform: wgpu::Buffer,
    up_uniform: wgpu::Buffer,
}

struct ViewportTargets {
    width: u32,
    height: u32,
    depth_tex: wgpu::Texture,
    depth_view: wgpu::TextureView,
    depth_sample: wgpu::Texture,
    #[allow(dead_code)]
    depth_sample_view: wgpu::TextureView,
    ssao_raw_view: wgpu::TextureView,
    ssao_blur_view: wgpu::TextureView,
    ssao_bind_group: wgpu::BindGroup,
    ssao_blur_bind_group: wgpu::BindGroup,
    hdr_texture: wgpu::Texture,
    hdr_view: wgpu::TextureView,
    hdr_prev: wgpu::Texture,
    #[allow(dead_code)]
    hdr_prev_view: wgpu::TextureView,
    #[allow(dead_code)]
    probe_tex: wgpu::Texture,
    probe_views: Vec<wgpu::TextureView>,
    #[allow(dead_code)]
    probe_cube_view: wgpu::TextureView,
    probe_depth_view: wgpu::TextureView,
    probe_velocity_view: wgpu::TextureView,
    velocity_view: wgpu::TextureView,
    taa_history_textures: [wgpu::Texture; 2],
    taa_history_views: [wgpu::TextureView; 2],
    taa_bind_groups: [wgpu::BindGroup; 2],
    taa_output_index: usize,
    bloom_mips: Vec<BloomMip>,
    #[allow(dead_code)]
    ldr_texture: wgpu::Texture,
    ldr_view: wgpu::TextureView,
    frame_bind_group: wgpu::BindGroup,
    probe_bind_group: wgpu::BindGroup,
    tonemap_bind_group: wgpu::BindGroup,
}

type Sky = [[f32; 4]; 6];

/// When the sky of the reflections is drawn anew. The sun of a game goes on all the time, and all
/// sides at once would take a phone long enough to miss a frame, twice a second.
#[derive(Default)]
struct SkyBake {
    /// The sky that is being drawn, or was last.
    sky: Sky,
    /// How many of the pieces show it.
    done: usize,
}

impl SkyBake {
    const PIECES: usize = 3;

    /// The pieces, of `count`, that this frame has to draw.
    fn next(&mut self, sky: &Sky, count: usize) -> std::ops::Range<usize> {
        let differs = |much: f32| {
            self.sky.iter().flatten().zip(sky.iter().flatten()).any(|(a, b)| (a - b).abs() > much * b.abs().max(1.0))
        };
        // The first one, or another hour or place: nobody may see the old one.
        if self.done == 0 || differs(0.06) {
            (self.sky, self.done) = (*sky, count);
            return 0..count;
        }
        // A sun that moves on in every frame changes it by less than anybody sees.
        let from = match self.done >= count {
            true if !differs(0.008) => return count..count,
            true => {
                self.sky = *sky;
                0
            }
            false => self.done,
        };
        self.done = (from + Self::PIECES).min(count);
        from..self.done
    }
}

pub struct AfterDayRenderer {
    device: wgpu::Device,
    meshes: MeshLibrary,

    // Shared samplers & buffers
    linear_sampler: wgpu::Sampler,
    shadow_sampler: wgpu::Sampler,
    frame_uniform_buf: wgpu::Buffer,
    depth_pass_uniform_buf: wgpu::Buffer,
    shadow_pass_uniform_bufs: Vec<wgpu::Buffer>,
    ssao_uniform_buf: wgpu::Buffer,
    taa_uniform_buf: wgpu::Buffer,
    tonemap_uniform_buf: wgpu::Buffer,
    point_lights_buf: wgpu::Buffer,
    spot_lights: SpotLights,
    point_shadows: PointShadows,
    paint_layer: PaintLayerGpu,
    /// Where every strand was in the last frame.
    prev_strands: HashMap<uuid::Uuid, Vec<Vec3>>,
    instances_buf: wgpu::Buffer,
    skin_matrices_buf: wgpu::Buffer,
    terrain_materials_buf: wgpu::Buffer,
    ground_points_buf: wgpu::Buffer,
    /// Which terrain, and which revision of it, each part of the buffer holds.
    boot_prints_held: Vec<[f32; 5]>,
    ground_points_held: Vec<Option<(uuid::Uuid, u64)>>,
    terrain_meshes: HashMap<uuid::Uuid, (u64, Vec<GpuMesh>)>,
    material_textures: MaterialTextures,
    material_sampler: wgpu::Sampler,
    nearest_sampler: wgpu::Sampler,
    /// Collider boxes drawn in the editor when physics debug is on.
    pub debug_boxes: Vec<(Vec3, Vec3, bool)>,
    /// What a tester changed. A game for players leaves it alone.
    pub debug: debug::Options,
    /// What the last frame was made of, while `debug.watch` is on.
    pub seen: debug::Seen,
    /// How long the GPU takes for every pass, if somebody asked for it.
    pub timer: Option<GpuTimer>,

    // Shadow map (3-cascade array)
    shadow_view: wgpu::TextureView,
    shadow_layer_views: Vec<wgpu::TextureView>,
    shadow_pass_bind_groups: Vec<wgpu::BindGroup>,
    depth_prepass_bind_group: wgpu::BindGroup,
    instance_bind_group: wgpu::BindGroup,

    // Prefiltered IBL cubemap
    ibl_cube_view: wgpu::TextureView,
    ibl_slices: Vec<IblBakeSlice>,
    ibl_pipeline: wgpu::RenderPipeline,
    sky_bake: SkyBake,

    /// The numbers of the instances that each view draws, one after another.
    drawn_ids_buf: wgpu::Buffer,

    // Layouts needed on resize and when the material textures grow
    instance_bgl: wgpu::BindGroupLayout,
    frame_bgl: wgpu::BindGroupLayout,
    ssao_bgl: wgpu::BindGroupLayout,
    bloom_bgl: wgpu::BindGroupLayout,
    taa_bgl: wgpu::BindGroupLayout,
    tonemap_bgl: wgpu::BindGroupLayout,

    // Pipelines
    depth_pipeline: wgpu::RenderPipeline,
    ssao_pipeline: wgpu::RenderPipeline,
    ssao_blur_pipeline: wgpu::RenderPipeline,
    scene_shaders: SceneShaders,
    scene_pipelines: HashMap<Needs, ScenePipelines>,
    /// The graphics of phones and tablets draw a screen piece by piece, and every pass loads
    /// and stores all of it in slow memory. There the scene is drawn in as few passes as it
    /// can be: no depth pass ahead (which would also move every corner twice) and no
    /// smoothing over frames.
    pub mobile: bool,
    /// The shadow maps as they were last drawn, and from where: far ones are kept some frames.
    shadows_kept: Option<ShadowsKept>,
    shadow_frame: u32,
    taa_pipeline: wgpu::RenderPipeline,
    bloom_down_pipeline: wgpu::RenderPipeline,
    bloom_up_pipeline: wgpu::RenderPipeline,
    tonemap_pipeline: wgpu::RenderPipeline,
    ocean_and_lines: crate::water_lines::OceanAndLines,
    ocean_bind_group: Option<wgpu::BindGroup>,

    targets: ViewportTargets,
    frame_index: u32,
    last_frame: FrameUniforms,
    prev_view_proj: glam::Mat4,
    history_valid: bool,
    prev_component_models: HashMap<uuid::Uuid, glam::Mat4>,
    prev_skins: HashMap<uuid::Uuid, Vec<[[f32; 4]; 4]>>,

    pub stats_drawn: u32,
    pub stats_culled: u32,
    pub stats_lod: [u32; 3],
}

impl AfterDayRenderer {
    pub fn new(device: &wgpu::Device, initial_width: u32, initial_height: u32) -> Self {
        let meshes = MeshLibrary::new(device);

        let linear_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("LinearClampSampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });

        let shadow_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("ShadowCompareSampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            compare: Some(wgpu::CompareFunction::LessEqual),
            ..Default::default()
        });

        let frame_uniform_buf = create_zeroed_uniform::<FrameUniforms>(device, "FrameUniforms");
        let depth_pass_uniform_buf =
            create_zeroed_uniform::<PassUniforms>(device, "DepthPassUniforms");
        let shadow_pass_uniform_bufs: Vec<wgpu::Buffer> = (0..SHADOW_CASCADES)
            .map(|i| create_zeroed_uniform::<PassUniforms>(device, &format!("ShadowPassUniforms{i}")))
            .collect();
        let ssao_uniform_buf = create_zeroed_uniform::<SsaoUniforms>(device, "SsaoUniforms");
        let taa_uniform_buf = create_zeroed_uniform::<TaaUniforms>(device, "TaaUniforms");
        let tonemap_uniform_buf =
            create_zeroed_uniform::<TonemapUniforms>(device, "TonemapUniforms");

        let point_lights_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("PointLightsStorage"),
            size: (std::mem::size_of::<GpuPointLight>() * MAX_POINT_LIGHTS) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let instances_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("InstancesStorage"),
            size: (std::mem::size_of::<InstanceData>() * MAX_INSTANCES) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let initial_skin_matrices =
            vec![glam::Mat4::IDENTITY.to_cols_array_2d(); 2 * MAX_SKIN_MATRICES];
        let skin_matrices_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("SkinMatricesStorage"),
            contents: bytemuck::cast_slice(&initial_skin_matrices),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        });

        let terrain_materials_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("TerrainMaterialsStorage"),
            size: (std::mem::size_of::<GpuTerrainMaterial>() * MAX_TERRAINS) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let ground_points_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("GroundPointsStorage"),
            size: (4 * (HEIGHTS_AT + MAX_GROUND_HEIGHTS * MAX_TERRAINS)) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: true,
        });
        let snow_at = (4 * MAX_GROUND_POINTS * MAX_TERRAINS) as u64;
        ground_points_buf
            .slice(snow_at..snow_at + SNOW_COVER.len() as u64)
            .get_mapped_range_mut()
            .expect("the buffer was made mapped")
            .copy_from_slice(SNOW_COVER);
        ground_points_buf.unmap();

        let drawn_ids_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("DrawnInstanceIds"),
            size: (MAX_DRAWN * std::mem::size_of::<u32>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        // Shared texture arrays keep material texture selection per-instance, so
        // meshes can still be drawn in the existing instanced batches.
        let material_textures = MaterialTextures::new(device);
        let material_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("MaterialTextureSampler"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            address_mode_w: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            // Keeps floors and walls sharp at grazing angles.
            anisotropy_clamp: if ON_PHONE { 4 } else { 16 },
            ..Default::default()
        });
        let nearest_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("MaterialNearestSampler"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            address_mode_w: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });

        let shadow_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("DirectionalShadowMap"),
            size: wgpu::Extent3d {
                width: SHADOW_MAP_SIZE,
                height: SHADOW_MAP_SIZE,
                depth_or_array_layers: SHADOW_CASCADES,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Depth32Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let shadow_view = shadow_tex.create_view(&wgpu::TextureViewDescriptor {
            label: Some("DirectionalShadowMapArrayView"),
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        let shadow_layer_views: Vec<wgpu::TextureView> = (0..SHADOW_CASCADES)
            .map(|i| {
                shadow_tex.create_view(&wgpu::TextureViewDescriptor {
                    label: Some(&format!("ShadowCascadeView{i}")),
                    dimension: Some(wgpu::TextureViewDimension::D2),
                    base_array_layer: i,
                    array_layer_count: Some(1),
                    ..Default::default()
                })
            })
            .collect();

        // Bind Group Layouts
        let pass_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("PassBGL"),
            entries: &[uniform_entry(0, wgpu::ShaderStages::VERTEX)],
        });

        let spot_lights = SpotLights::new(device, &pass_bgl);
        let point_shadows = PointShadows::new(device, &pass_bgl);
        let paint_layer = PaintLayerGpu::new(device);

        let instance_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("InstanceBGL"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 6,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 7,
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

        let frame_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("FrameBGL"),
            entries: &[
                uniform_entry(0, wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                    count: None,
                },
                tex_2d_entry(4, wgpu::ShaderStages::FRAGMENT),
                sampler_entry(5, wgpu::ShaderStages::FRAGMENT),
                wgpu::BindGroupLayoutEntry {
                    binding: 6,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::Cube,
                        multisampled: false,
                    },
                    count: None,
                },
                uniform_entry(9, wgpu::ShaderStages::FRAGMENT),
                tex_2d_entry(10, wgpu::ShaderStages::FRAGMENT),
                storage_entry(7, wgpu::ShaderStages::FRAGMENT, true),
                wgpu::BindGroupLayoutEntry {
                    binding: 8,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 11,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                tex_2d_entry(12, wgpu::ShaderStages::FRAGMENT),
                wgpu::BindGroupLayoutEntry {
                    binding: 13,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 14,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::Cube,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });

        let ssao_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("SsaoBGL"),
            entries: &[
                uniform_entry(0, wgpu::ShaderStages::FRAGMENT),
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
                tex_2d_entry(2, wgpu::ShaderStages::FRAGMENT),
                sampler_entry(3, wgpu::ShaderStages::FRAGMENT),
            ],
        });

        let bloom_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("BloomBGL"),
            entries: &[
                uniform_entry(0, wgpu::ShaderStages::FRAGMENT),
                tex_2d_entry(1, wgpu::ShaderStages::FRAGMENT),
                sampler_entry(2, wgpu::ShaderStages::FRAGMENT),
            ],
        });

        let tonemap_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("TonemapBGL"),
            entries: &[
                uniform_entry(0, wgpu::ShaderStages::FRAGMENT),
                tex_2d_entry(1, wgpu::ShaderStages::FRAGMENT),
                tex_2d_entry(2, wgpu::ShaderStages::FRAGMENT),
                sampler_entry(3, wgpu::ShaderStages::FRAGMENT),
            ],
        });

        let taa_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("TaaBGL"),
            entries: &[
                uniform_entry(0, wgpu::ShaderStages::FRAGMENT),
                tex_2d_entry(1, wgpu::ShaderStages::FRAGMENT),
                tex_2d_entry(2, wgpu::ShaderStages::FRAGMENT),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                sampler_entry(4, wgpu::ShaderStages::FRAGMENT),
                tex_2d_entry(5, wgpu::ShaderStages::FRAGMENT),
            ],
        });

        let shadow_pass_bind_groups: Vec<wgpu::BindGroup> = shadow_pass_uniform_bufs
            .iter()
            .enumerate()
            .map(|(i, buf)| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some(&format!("ShadowPassBG{i}")),
                    layout: &pass_bgl,
                    entries: &[wgpu::BindGroupEntry {
                        binding: 0,
                        resource: buf.as_entire_binding(),
                    }],
                })
            })
            .collect();

        let depth_prepass_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("DepthPrepassBG"),
            layout: &pass_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: depth_pass_uniform_buf.as_entire_binding(),
            }],
        });

        let instance_bind_group = create_instance_bind_group(
            device,
            &instance_bgl,
            &instances_buf,
            &material_textures,
            &material_sampler,
            &nearest_sampler,
            &skin_matrices_buf,
            &terrain_materials_buf,
            &ground_points_buf,
        );

        // Shaders
        let depth_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("depth.wgsl"),
            source: wgpu::ShaderSource::Wgsl(
                include_str!("../../../assets/shaders/depth.wgsl").into(),
            ),
        });
        let sky_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("sky_atmosphere.wgsl"),
            source: wgpu::ShaderSource::Wgsl(
                include_str!("../../../assets/shaders/sky_atmosphere.wgsl").into(),
            ),
        });
        let pbr_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("pbr.wgsl"),
            source: wgpu::ShaderSource::Wgsl(
                concat!(
                    include_str!("../../../assets/shaders/pbr.wgsl"),
                    include_str!("../../../assets/shaders/snow.wgsl")
                )
                .into(),
            ),
        });
        let ssao_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("ssao.wgsl"),
            source: wgpu::ShaderSource::Wgsl(
                include_str!("../../../assets/shaders/ssao.wgsl").into(),
            ),
        });
        let bloom_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("bloom.wgsl"),
            source: wgpu::ShaderSource::Wgsl(
                include_str!("../../../assets/shaders/bloom.wgsl").into(),
            ),
        });
        let tonemap_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("tonemap.wgsl"),
            source: wgpu::ShaderSource::Wgsl(
                include_str!("../../../assets/shaders/tonemap.wgsl").into(),
            ),
        });
        let taa_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("taa.wgsl"),
            source: wgpu::ShaderSource::Wgsl(
                include_str!("../../../assets/shaders/taa.wgsl").into(),
            ),
        });
        let ibl_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("ibl_prefilter.wgsl"),
            source: wgpu::ShaderSource::Wgsl(
                include_str!("../../../assets/shaders/ibl_prefilter.wgsl").into(),
            ),
        });
        let ibl_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("IblBakeBGL"),
            entries: &[uniform_entry(0, wgpu::ShaderStages::FRAGMENT)],
        });
        let ibl_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("IblBakePipelineLayout"),
            bind_group_layouts: &[Some(&ibl_bgl)],
            immediate_size: 0,
        });
        let ibl_pipeline = create_fullscreen_pipeline(
            device,
            "IblPrefilterPipeline",
            &ibl_layout,
            &ibl_shader,
            "fs_main",
            wgpu::TextureFormat::Rgba16Float,
            None,
            None,
        );
        let ibl_cubemap = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("IblPrefilteredCubemap"),
            size: wgpu::Extent3d {
                width: IBL_CUBE_SIZE,
                height: IBL_CUBE_SIZE,
                depth_or_array_layers: 6,
            },
            mip_level_count: IBL_CUBE_MIPS,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let ibl_cube_view = ibl_cubemap.create_view(&wgpu::TextureViewDescriptor {
            label: Some("IblCubemapView"),
            dimension: Some(wgpu::TextureViewDimension::Cube),
            ..Default::default()
        });
        let mut ibl_slices = Vec::with_capacity((IBL_CUBE_MIPS * 6) as usize);
        for mip in 0..IBL_CUBE_MIPS {
            for face in 0..6u32 {
                let view = ibl_cubemap.create_view(&wgpu::TextureViewDescriptor {
                    label: Some(&format!("IblSlice_m{mip}_f{face}")),
                    dimension: Some(wgpu::TextureViewDimension::D2),
                    base_mip_level: mip,
                    mip_level_count: Some(1),
                    base_array_layer: face,
                    array_layer_count: Some(1),
                    ..Default::default()
                });
                let uniform_buf =
                    create_zeroed_uniform::<IblBakeUniforms>(device, &format!("IblBakeU_{mip}_{face}"));
                let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some(&format!("IblBakeBG_{mip}_{face}")),
                    layout: &ibl_bgl,
                    entries: &[wgpu::BindGroupEntry {
                        binding: 0,
                        resource: uniform_buf.as_entire_binding(),
                    }],
                });
                ibl_slices.push(IblBakeSlice {
                    view,
                    uniform_buf,
                    bind_group,
                    mip,
                    face,
                });
            }
        }


        // Pipeline Layouts
        let depth_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("DepthPipelineLayout"),
            bind_group_layouts: &[Some(&pass_bgl), Some(&instance_bgl)],
            immediate_size: 0,
        });
        let pbr_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("PbrPipelineLayout"),
            bind_group_layouts: &[Some(&frame_bgl), Some(&instance_bgl)],
            immediate_size: 0,
        });
        let sky_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("SkyPipelineLayout"),
            bind_group_layouts: &[Some(&frame_bgl)],
            immediate_size: 0,
        });
        let ssao_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("SsaoPipelineLayout"),
            bind_group_layouts: &[Some(&ssao_bgl)],
            immediate_size: 0,
        });
        let bloom_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("BloomPipelineLayout"),
            bind_group_layouts: &[Some(&bloom_bgl)],
            immediate_size: 0,
        });
        let tonemap_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("TonemapPipelineLayout"),
            bind_group_layouts: &[Some(&tonemap_bgl)],
            immediate_size: 0,
        });
        let taa_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("TaaPipelineLayout"),
            bind_group_layouts: &[Some(&taa_bgl)],
            immediate_size: 0,
        });

        // Pipelines
        let depth_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("DepthPipeline"),
            layout: Some(&depth_layout),
            vertex: wgpu::VertexState {
                module: &depth_shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(Vertex::desc()), Some(Vertex::instance_id_desc())],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                front_face: wgpu::FrontFace::Ccw,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Less),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            fragment: None,
            multiview_mask: None,
            cache: None,
        });

        let ssao_pipeline = create_fullscreen_pipeline(
            device,
            "SsaoPipeline",
            &ssao_layout,
            &ssao_shader,
            "fs_ssao",
            wgpu::TextureFormat::Rgba8Unorm,
            None,
            None,
        );
        let ssao_blur_pipeline = create_fullscreen_pipeline(
            device,
            "SsaoBlurPipeline",
            &ssao_layout,
            &ssao_shader,
            "fs_blur",
            wgpu::TextureFormat::Rgba8Unorm,
            None,
            None,
        );

        let bloom_down_pipeline = create_fullscreen_pipeline(
            device,
            "BloomDownsamplePipeline",
            &bloom_layout,
            &bloom_shader,
            "fs_downsample",
            wgpu::TextureFormat::Rgba16Float,
            None,
            None,
        );

        let additive_blend = wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent::OVER,
        };
        let bloom_up_pipeline = create_fullscreen_pipeline(
            device,
            "BloomUpsamplePipeline",
            &bloom_layout,
            &bloom_shader,
            "fs_upsample",
            wgpu::TextureFormat::Rgba16Float,
            None,
            Some(additive_blend),
        );

        let tonemap_pipeline = create_fullscreen_pipeline_with(
            device,
            "TonemapPipeline",
            &tonemap_layout,
            &tonemap_shader,
            "fs_main",
            wgpu::TextureFormat::Rgba8Unorm,
            None,
            None,
            &[("TOOLS", debug::TOOLS.into())],
        );
        let taa_pipeline = create_fullscreen_pipeline(
            device,
            "TaaPipeline",
            &taa_layout,
            &taa_shader,
            "fs_main",
            wgpu::TextureFormat::Rgba16Float,
            None,
            None,
        );

        let ocean_and_lines = crate::water_lines::OceanAndLines::new(device, &frame_bgl);
        let targets = Self::create_targets(
            device,
            initial_width.max(64),
            initial_height.max(64),
            &linear_sampler,
            &shadow_sampler,
            &shadow_view,
            &ibl_cube_view,
            &frame_uniform_buf,
            &ssao_uniform_buf,
            &taa_uniform_buf,
            &tonemap_uniform_buf,
            &point_lights_buf,
            &spot_lights,
            &point_shadows,
            &paint_layer,
            &frame_bgl,
            &ssao_bgl,
            &bloom_bgl,
            &taa_bgl,
            &tonemap_bgl,
        );

        Self {
            device: device.clone(),
            meshes,
            linear_sampler,
            shadow_sampler,
            frame_uniform_buf,
            depth_pass_uniform_buf,
            shadow_pass_uniform_bufs,
            ssao_uniform_buf,
            taa_uniform_buf,
            tonemap_uniform_buf,
            point_lights_buf,
            spot_lights,
            point_shadows,
            paint_layer,
            prev_strands: HashMap::new(),
            instances_buf,
            skin_matrices_buf,
            terrain_materials_buf,
            ground_points_buf,
            boot_prints_held: Vec::new(),
            ground_points_held: vec![None; MAX_TERRAINS],
            terrain_meshes: HashMap::new(),
            material_textures,
            material_sampler,
            nearest_sampler,
            debug_boxes: Vec::new(),
            debug: Default::default(),
            seen: Default::default(),
            timer: None,
            shadow_view,
            shadow_layer_views,
            shadow_pass_bind_groups,
            depth_prepass_bind_group,
            instance_bind_group,
            ibl_cube_view,
            ibl_slices,
            ibl_pipeline,
            sky_bake: SkyBake::default(),
            drawn_ids_buf,
            instance_bgl,
            frame_bgl,
            ssao_bgl,
            bloom_bgl,
            taa_bgl,
            tonemap_bgl,
            depth_pipeline,
            ssao_pipeline,
            ssao_blur_pipeline,
            scene_shaders: SceneShaders {
                models: pbr_shader,
                models_layout: pbr_layout,
                sky: sky_shader,
                sky_layout,
            },
            scene_pipelines: HashMap::new(),
            mobile: ON_PHONE,
            shadows_kept: None,
            shadow_frame: 0,
            taa_pipeline,
            bloom_down_pipeline,
            bloom_up_pipeline,
            tonemap_pipeline,
            ocean_and_lines,
            ocean_bind_group: None,
            targets,
            frame_index: 0,
            last_frame: FrameUniforms {
                view_proj: glam::Mat4::IDENTITY.to_cols_array_2d(),
                inv_view_proj: glam::Mat4::IDENTITY.to_cols_array_2d(),
                unjittered_view_proj: glam::Mat4::IDENTITY.to_cols_array_2d(),
                prev_view_proj: glam::Mat4::IDENTITY.to_cols_array_2d(),
                sun_view_proj: [glam::Mat4::IDENTITY.to_cols_array_2d(); 3],
                cascade_splits: [0.0; 4],
                camera_forward: [0.0; 4],
                camera_pos_time: [0.0; 4],
                sun_dir_intensity: [0.0; 4],
                sun_color_bias: [0.0; 4],
                sky_zenith_intensity: [0.0; 4],
                sky_horizon_rayleigh: [0.0; 4],
                sky_ground_mie: [0.0; 4],
                fog_color_density: [0.0; 4],
                fog_sun_falloff: [0.0; 4],
                fog_params: [0.0; 4],
                misc_params: [0.0; 4],
                screen_params: [0.0; 4],
                spot_params: [0.0; 4],
                classic: ClassicUniforms::of(None),
            },
            prev_view_proj: glam::Mat4::IDENTITY,
            history_valid: false,
            prev_component_models: HashMap::new(),
            prev_skins: HashMap::new(),
            stats_drawn: 0,
            stats_culled: 0,
            stats_lod: [0; 3],
        }
    }

    /// Registers the GUID -> file path table used to load imported meshes.
    pub fn set_mesh_paths(&mut self, paths: HashMap<uuid::Uuid, std::path::PathBuf>) {
        self.meshes.custom_paths = paths;
    }

    /// Reloads a material map after the file on disk changed.
    pub fn reload_texture(&mut self, path: &str) {
        self.material_textures.reload(path);
    }

    /// Drops a cached imported mesh so the next frame reads it again.
    pub fn reload_mesh(&mut self, id: uuid::Uuid) {
        self.meshes.forget(id);
    }

    /// Uploads finished background meshes and queues any newly referenced imported meshes.
    pub fn ensure_custom_meshes(&mut self, device: &wgpu::Device, world: &World) {
        let textures = self.meshes.poll_loaded(device);
        self.material_textures.add_decoded(textures);
        let mut live_terrains = std::collections::HashSet::new();
        for actor in &world.actors {
            if !actor.enabled || actor.pending_destroy {
                continue;
            }
            for comp in &actor.components {
                if !comp.active {
                    continue;
                }
                match &comp.kind {
                    ComponentKind::StaticMesh(sm) => {
                        if let Some(id) = sm.mesh_asset {
                            self.meshes.ensure_custom(id.0, sm.use_gltf_materials);
                        }
                    }
                    ComponentKind::Terrain(t) => {
                        live_terrains.insert(comp.id.0);
                        let rev = t.revision.max(1);
                        let needs_rebuild = self
                            .terrain_meshes
                            .get(&comp.id.0)
                            .map_or(true, |(cached_rev, _)| *cached_rev != rev);
                        if needs_rebuild {
                            let mut validated = t.clone();
                            validated.ensure_valid();
                            let chunks =
                                crate::terrain_mesh::build_terrain_chunks(device, &validated);
                            self.terrain_meshes.insert(comp.id.0, (rev, chunks));
                        }
                    }
                    _ => {}
                }
            }
        }
        self.terrain_meshes
            .retain(|id, _| live_terrains.contains(id));
    }

    /// What a component looks like, unless its model is still loading.
    pub(crate) fn mesh_of(&self, sm: &ad_world::StaticMeshComponent) -> Option<&GpuMesh> {
        let id = sm.mesh_asset.map(|id| id.0);
        if id.is_some_and(|id| self.meshes.is_loading(&id)) {
            return None;
        }
        Some(self.meshes.get_batch(sm.shape, id.filter(|id| self.meshes.custom.contains_key(id))))
    }

    pub fn viewport_size(&self) -> (u32, u32) {
        (self.targets.width, self.targets.height)
    }

    pub fn output_view(&self) -> &wgpu::TextureView {
        &self.targets.ldr_view
    }

    /// Resizes offscreen GPU targets if viewport size changed; returns true if recreated.
    pub fn ensure_size(&mut self, device: &wgpu::Device, width: u32, height: u32) -> bool {
        let w = width.max(64);
        let h = height.max(64);
        if self.targets.width == w && self.targets.height == h {
            return false;
        }
        self.ocean_bind_group = None;
        self.targets = Self::create_targets(
            device,
            w,
            h,
            &self.linear_sampler,
            &self.shadow_sampler,
            &self.shadow_view,
            &self.ibl_cube_view,
            &self.frame_uniform_buf,
            &self.ssao_uniform_buf,
            &self.taa_uniform_buf,
            &self.tonemap_uniform_buf,
            &self.point_lights_buf,
            &self.spot_lights,
            &self.point_shadows,
            &self.paint_layer,
            &self.frame_bgl,
            &self.ssao_bgl,
            &self.bloom_bgl,
            &self.taa_bgl,
            &self.tonemap_bgl,
        );
        self.history_valid = false;
        true
    }

    pub fn render_world(
        &mut self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        world: &World,
        camera: &CameraView,
        time_sec: f32,
    ) {
        if self.material_textures.upload(&self.device, queue) {
            self.instance_bind_group = create_instance_bind_group(
                &self.device,
                &self.instance_bgl,
                &self.instances_buf,
                &self.material_textures,
                &self.material_sampler,
                &self.nearest_sampler,
                &self.skin_matrices_buf,
                &self.terrain_materials_buf,
                &self.ground_points_buf,
            );
        }

        if let Some(timer) = &mut self.timer {
            timer.begin();
        }
        let options = self.debug;
        let mut seen = debug::Seen::default();
        let aspect = self.targets.width as f32 / self.targets.height.max(1) as f32;
        let post = &world.environment.post_process;
        let taa_enabled = post.taa_enabled && post.smooth_edges && !self.mobile;
        let unjittered_proj = directx::perspective(
            camera.fov_deg.to_radians(),
            aspect,
            camera.near_plane,
            camera.far_plane,
        );
        let view = rh_view::look_to_mat4(
            camera.position,
            camera.rotation * Vec3::NEG_Z,
            camera.rotation * Vec3::Y,
        );
        let unjittered_view_proj = unjittered_proj * view;
        let mut proj = unjittered_proj;
        if taa_enabled {
            let sample_idx = (self.frame_index % 8) + 1;
            let jx = halton(sample_idx, 2) - 0.5;
            let jy = halton(sample_idx, 3) - 0.5;
            proj.z_axis.x += jx * 2.0 / self.targets.width.max(1) as f32;
            proj.z_axis.y += jy * 2.0 / self.targets.height.max(1) as f32;
        }
        let view_proj = proj * view;
        let inv_view_proj = view_proj.inverse();
        let inv_proj = proj.inverse();

        let (sun_dir, sun_color, sun_intensity, cast_shadows, shadow_bias) =
            world.active_directional_light();
        let sun_dir = options.sun.unwrap_or(sun_dir);
        let sun_intensity = sun_intensity * if options.sun_power > 0.0 { options.sun_power } else { 1.0 };
        let cast_shadows = cast_shadows && !options.no_shadows;
        // Godot's formulas want colours made linear first.
        let classic = world.environment.classic.is_some();
        let tint = |c: ad_core::Color| if classic { c.to_linear() } else { c };
        let sun_color = tint(sun_color);
        // Below the horizon the sun gives no light (see `sun_vis` in pbr.wgsl).
        let cast_shadows = cast_shadows && sun_dir.y > -0.08;
        let mut atmosphere = world.environment.atmosphere.clone();
        atmosphere.zenith_tint = tint(atmosphere.zenith_tint);
        atmosphere.horizon_tint = tint(atmosphere.horizon_tint);
        atmosphere.ground_albedo = tint(atmosphere.ground_albedo);
        let env_atmo = &atmosphere;
        let sky = [
            [sun_dir.x, sun_dir.y, sun_dir.z, sun_intensity],
            [sun_color.r, sun_color.g, sun_color.b, 1.0],
            [env_atmo.zenith_tint.r, env_atmo.zenith_tint.g, env_atmo.zenith_tint.b, env_atmo.sky_intensity],
            [env_atmo.horizon_tint.r, env_atmo.horizon_tint.g, env_atmo.horizon_tint.b, env_atmo.rayleigh_scale],
            [env_atmo.ground_albedo.r, env_atmo.ground_albedo.g, env_atmo.ground_albedo.b, env_atmo.mie_scale],
            [env_atmo.mie_anisotropy, f32::from(classic), 0.0, 0.0],
        ];
        for slice in &self.ibl_slices[self.sky_bake.next(&sky, self.ibl_slices.len())] {
            let roughness = slice.mip as f32 / (IBL_CUBE_MIPS - 1) as f32;
            let [sun_dir_intensity, sun_color, sky_zenith_intensity, sky_horizon_rayleigh, sky_ground_mie, [mie, classic, ..]] =
                self.sky_bake.sky;
            let u = IblBakeUniforms {
                sun_dir_intensity,
                sun_color,
                sky_zenith_intensity,
                sky_horizon_rayleigh,
                sky_ground_mie,
                face_roughness: [slice.face as f32, roughness, mie, classic],
            };
            queue.write_buffer(&slice.uniform_buf, 0, bytemuck::bytes_of(&u));
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("IblBakePass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &slice.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: self.timer.as_ref().and_then(|t| t.pass("Niebo do odbić")),
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.ibl_pipeline);
            pass.set_bind_group(0, &slice.bind_group, &[]);
            pass.draw(0..3, 0..1);
        }

        // 3-cascade directional shadow frustums (practical split lambda=0.7) with texel snapping.
        let cam_forward = (camera.rotation * Vec3::NEG_Z).normalize_or_zero();
        let cam_right = (camera.rotation * Vec3::X).normalize_or_zero();
        let cam_up = (camera.rotation * Vec3::Y).normalize_or_zero();
        let csm_near = camera.near_plane.max(0.05);
        let csm_far = camera.far_plane.min(150.0).max(csm_near + 1.0);
        let lambda = 0.7_f32;
        let mut splits = [0.0_f32; 3];
        for i in 0..3 {
            let p = (i + 1) as f32 / 3.0;
            let log_s = csm_near * (csm_far / csm_near).powf(p);
            let uni_s = csm_near + (csm_far - csm_near) * p;
            splits[i] = uni_s * (1.0 - lambda) + log_s * lambda;
        }
        let tan_half_fov = (camera.fov_deg.to_radians() * 0.5).tan();
        let up_dir = if sun_dir.y.abs() > 0.99 {
            Vec3::Z
        } else {
            Vec3::Y
        };
        let mut sun_view_projs = [glam::Mat4::IDENTITY; 3];
        let mut shadow_texels = [0.0; 3];
        for c in 0..3 {
            let d_near = if c == 0 { csm_near } else { splits[c - 1] };
            let d_far = splits[c];
            let mut corners = [Vec3::ZERO; 8];
            let mut idx = 0;
            for d in [d_near, d_far] {
                let hh = d * tan_half_fov;
                let hw = hh * aspect;
                let center_d = camera.position + cam_forward * d;
                corners[idx] = center_d + cam_up * hh - cam_right * hw;
                corners[idx + 1] = center_d + cam_up * hh + cam_right * hw;
                corners[idx + 2] = center_d - cam_up * hh - cam_right * hw;
                corners[idx + 3] = center_d - cam_up * hh + cam_right * hw;
                idx += 4;
            }
            let center = corners.iter().copied().sum::<Vec3>() / 8.0;
            let raw_radius = corners
                .iter()
                .map(|p| p.distance(center))
                .fold(1.0_f32, f32::max);
            // A map that is kept for some frames has to reach a little further.
            let spare = if self.mobile && c > 0 { 1.06 } else { 1.0 };
            let radius = (raw_radius * spare * 2.0).ceil() * 0.5;
            let mut light_view =
                rh_view::look_at_mat4(center + sun_dir * (radius + 100.0), center, up_dir);
            let texel = (2.0 * radius) / SHADOW_MAP_SIZE as f32;
            shadow_texels[c] = texel;
            // The grid of the map is fixed to a place near by. Fixed to the middle of the world it
            // would leap about here by any part of a texel whenever the sun moves a little.
            let anchor = light_view.transform_point3((camera.position / 32.0).round() * 32.0);
            light_view.w_axis.x += (anchor.x / texel).round() * texel - anchor.x;
            light_view.w_axis.y += (anchor.y / texel).round() * texel - anchor.y;
            let light_proj = directx::orthographic(
                -radius,
                radius,
                -radius,
                radius,
                0.1,
                2.0 * radius + 200.0,
            );
            sun_view_projs[c] = light_proj * light_view;
        }

        // On a phone the far maps are drawn anew only every second and fourth frame, never both
        // in one, unless the view turned or moved much or the sun did.
        let mut shadow_due = [true; 3];
        self.shadow_frame = self.shadow_frame.wrapping_add(1);
        if self.mobile && !options.all_shadow_maps {
            let mut kept = self.shadows_kept.take().unwrap_or_default();
            for c in 0..3 {
                let due = match c {
                    0 => true,
                    1 => self.shadow_frame % 2 == 0,
                    _ => self.shadow_frame % 4 == 1,
                };
                let old = &kept.maps[c];
                let still = old.sun.dot(sun_dir) > 0.99999
                    && old.forward.dot(cam_forward) > 0.9976
                    && old.position.distance(camera.position) < splits[c] * 0.03
                    && old.reach == splits[c];
                if due || !still {
                    kept.maps[c] = ShadowKept {
                        sun: sun_dir,
                        forward: cam_forward,
                        position: camera.position,
                        reach: splits[c],
                        view_proj: sun_view_projs[c],
                    };
                } else {
                    sun_view_projs[c] = old.view_proj;
                    shadow_due[c] = false;
                }
            }
            self.shadows_kept = Some(kept);
        }

        // Gather mesh instances grouped by shape for instanced rendering (with frustum culling).
        let mut cam_planes = frustum_planes(unjittered_view_proj);
        let mut sun_planes_all = sun_view_projs.map(frustum_planes);
        if let Some(other) = &options.frozen {
            let view =
                rh_view::look_to_mat4(other.position, other.rotation * Vec3::NEG_Z, other.rotation * Vec3::Y);
            let proj =
                directx::perspective(other.fov_deg.to_radians(), aspect, other.near_plane, other.far_plane);
            cam_planes = frustum_planes(proj * view);
        }
        if options.no_culling {
            // Planes that everything lies in front of.
            cam_planes = [Vec3::ZERO.extend(1.0); 6];
            sun_planes_all = [cam_planes; 3];
        }
        let mut drawn_count = 0u32;
        let mut culled_count = 0u32;
        let mut lod_counts = [0u32; 3];

        /// What to draw, its bounding sphere and in which passes.
        type CullGroupItem = (InstanceData, Vec3, f32, Passes);
        let mut glass: Vec<(MeshShape, Option<uuid::Uuid>, Option<usize>, usize, bool, CullGroupItem)> = Vec::new();
        let mut grouped: [Vec<CullGroupItem>; 5] = Default::default();
        let mut custom_grouped: std::collections::BTreeMap<(uuid::Uuid, usize), Vec<CullGroupItem>> =
            Default::default();
        let mut owners = 0;
        let mut submesh_grouped: std::collections::BTreeMap<
            (uuid::Uuid, usize, usize),
            Vec<CullGroupItem>,
        > = Default::default();
        let mut terrain_grouped: std::collections::BTreeMap<
            (uuid::Uuid, usize, usize),
            Vec<CullGroupItem>,
        > = Default::default();
        let mut terrain_materials_upload: Vec<GpuTerrainMaterial> = Vec::new();
        let mut point_lights: Vec<GpuPointLight> = Vec::new();
        let mut point_casters: Vec<(usize, PointShadowCaster)> = Vec::new();
        let mut spots: Vec<PlacedSpot> = Vec::new();
        // A phone smooths nothing over frames and needs no yesterday.
        let remembers = !self.mobile || options.view == debug::View::Motion;
        let mut next_models: HashMap<uuid::Uuid, glam::Mat4> = HashMap::new();
        let mut next_skins: HashMap<uuid::Uuid, Vec<[[f32; 4]; 4]>> = HashMap::new();
        let mut skin_upload: Vec<[[f32; 4]; 4]> = Vec::new();
        let mut prev_skin_upload: Vec<[[f32; 4]; 4]> = Vec::new();
        let mut skin_slots_used = 0usize;
        let mut next_strands: HashMap<uuid::Uuid, Vec<Vec3>> = HashMap::new();
        let mut ocean_draw: Option<(&ad_world::OceanComponent, f32)> = None;
        let mut line_draws: Vec<&ad_world::LineComponent> = Vec::new();
        let mut card_draws: Vec<&ad_world::ParticleComponent> = Vec::new();

        // What casts no shadow into the picture and is not in it needs nothing at all, unless
        // a lamp stands near.
        let mut lamps: Vec<(Vec3, f32)> = Vec::new();
        for actor in world.actors.iter().filter(|a| a.enabled && !a.pending_destroy) {
            for comp in actor.components.iter().filter(|c| c.active) {
                let reach = match &comp.kind {
                    ComponentKind::PointLight(l) if l.scene.visible && l.cast_shadows => l.radius,
                    ComponentKind::SpotLight(l) if l.scene.visible && l.cast_shadows => l.radius,
                    _ => continue,
                };
                let place = actor.component_world_matrix(comp).transform_point3(Vec3::ZERO);
                lamps.push((place, reach));
            }
        }
        let probes = world.environment.post_process.probes;
        let unseen = |center: Vec3, radius: f32| {
            !probes && !lamps.iter().any(|(at, reach)| at.distance(center) < reach + radius)
        };

        let own_player = world
            .viewed_player()
            .filter(|_| world.is_playing)
            .map(|actor| actor.id);
        for actor in &world.actors {
            if !actor.enabled || actor.pending_destroy {
                continue;
            }
            // Models made while playing are not snowed on, unless they ask for it.
            let no_snow = actor.tags.iter().any(|t| t == ad_world::actor::NO_COLLISION)
                && !actor.tags.iter().any(|t| t == ad_world::actor::SNOWY);
            let over_water = actor.tags.iter().any(|t| t == ad_world::actor::OVER_WATER);
            let actor_animator = actor.components.iter().find_map(|c| {
                if c.active {
                    if let ComponentKind::Animator(anim) = &c.kind {
                        return Some(anim);
                    }
                }
                None
            });
            for comp in &actor.components {
                if !comp.active {
                    continue;
                }
                match &comp.kind {
                    // A model that is still loading is left out instead of showing its
                    // placeholder shape.
                    ComponentKind::StaticMesh(sm)
                        if sm
                            .mesh_asset
                            .is_some_and(|id| self.meshes.is_loading(&id.0)) => {}
                    ComponentKind::StaticMesh(sm) if sm.scene.visible => {
                        if options.hidden.models && actor_animator.is_none()
                            || options.hidden.animated && actor_animator.is_some()
                        {
                            continue;
                        }
                        let passes = Passes {
                            cast_shadow: sm.cast_shadow,
                            hidden_from_camera: sm.hide_from_owner
                                && own_player.is_some_and(|id| id == actor.id),
                            owner: {
                                owners += 1;
                                owners
                            },
                        };
                        let model = actor.component_world_matrix(comp);
                        let prev_model = if self.history_valid {
                            self.prev_component_models
                                .get(&comp.id.0)
                                .copied()
                                .unwrap_or(model)
                        } else {
                            model
                        };
                        if remembers {
                            next_models.insert(comp.id.0, model);
                        }
                        let custom_id = sm
                            .mesh_asset
                            .map(|id| id.0)
                            .filter(|id| self.meshes.custom.contains_key(id));
                        let gpu_mesh = self.meshes.get_batch(sm.shape, custom_id);
                        let world_center = model.transform_point3(Vec3::from(gpu_mesh.bounds_center));
                        let max_scale = model
                            .x_axis
                            .truncate()
                            .length()
                            .max(model.y_axis.truncate().length())
                            .max(model.z_axis.truncate().length());
                        // Bones that a script has moved may carry the mesh far from where it rests.
                        let moved: f32 = actor_animator
                            .map_or(0.0, |anim| anim.bones.values().map(|b| b.offset.length()).sum());
                        let world_radius = (gpu_mesh.bounds_radius + moved) * max_scale;
                        let in_cam = sphere_visible(&cam_planes, world_center, world_radius);
                        let in_sun = sm.cast_shadow
                            && cast_shadows
                            && sun_planes_all
                                .iter()
                                .any(|sp| sphere_visible(sp, world_center, world_radius));
                        let dist = camera.position.distance(world_center);
                        // Low-poly art shows its missing edges soon, so Godot's look keeps them longer.
                        let ratio = dist / world_radius.max(0.5) * if classic { 0.25 } else { 1.0 };
                        let lod = if custom_id.is_none() || ratio < 12.0 {
                            0
                        } else if ratio < 28.0 {
                            1
                        } else {
                            2
                        };
                        let lod = options.lod.filter(|_| custom_id.is_some()).unwrap_or(lod);
                        if options.watch {
                            seen.models.push(debug::SeenModel {
                                name: actor.name.clone(),
                                center: world_center,
                                radius: world_radius,
                                lod,
                                in_view: in_cam && !passes.hidden_from_camera,
                            });
                        }
                        if !in_cam && !in_sun {
                            culled_count += 1;
                            if unseen(world_center, world_radius) {
                                continue;
                            }
                        } else {
                            drawn_count += 1;
                            lod_counts[lod] += 1;
                        }

                        let normal_mat = model.inverse().transpose();
                        let m = &sm.material;
                        let skin_base = if let Some(skel) = gpu_mesh.skeleton.as_ref() {
                            if !skel.joint_node_indices.is_empty()
                                && skin_slots_used < MAX_SKINNED_INSTANCES
                            {
                                let slot = skin_slots_used;
                                skin_slots_used += 1;
                                let mats = match actor_animator {
                                    Some(anim) => {
                                        // In Play the game advances `anim.time`; the editor
                                        // previews the clip against the wall clock.
                                        let t = if anim.playing && !world.is_playing {
                                            time_sec * anim.speed + anim.time
                                        } else {
                                            anim.time
                                        };
                                        let mut pose = skel.pose(anim.clip_index, t, anim.looping);
                                        if let Some(old) = &anim.fading_out {
                                            let w = old.weight.clamp(0.0, 1.0);
                                            pose.blend_towards(
                                                &skel.pose(old.clip_index, old.time, old.looping),
                                                w * w * (3.0 - 2.0 * w),
                                            );
                                        }
                                        skel.apply_moves(&mut pose, &anim.bones);
                                        if options.watch {
                                            seen.bones.extend(
                                                skel.bones(&pose)
                                                    .into_iter()
                                                    .map(|ends| ends.map(|p| model.transform_point3(p))),
                                            );
                                        }
                                        skel.skin_matrices(&pose)
                                    }
                                    None => skel.evaluate(0, 0.0, false),
                                };
                                let skin: Vec<[[f32; 4]; 4]> = mats
                                    .iter()
                                    .copied()
                                    .chain(std::iter::repeat(glam::Mat4::IDENTITY))
                                    .take(MAX_JOINTS_PER_SKELETON)
                                    .map(|m| m.to_cols_array_2d())
                                    .collect();
                                skin_upload.extend_from_slice(&skin);
                                // TAA needs to know where every joint was a frame ago.
                                if remembers {
                                    prev_skin_upload.extend_from_slice(
                                        self.prev_skins
                                            .get(&comp.id.0)
                                            .filter(|_| self.history_valid)
                                            .unwrap_or(&skin),
                                    );
                                    next_skins.insert(comp.id.0, skin);
                                }
                                (slot * MAX_JOINTS_PER_SKELETON) as f32
                            } else {
                                -1.0
                            }
                        } else {
                            -1.0
                        };
                        let submesh_count = custom_id
                            .and_then(|id| self.meshes.custom.get(&id))
                            .map_or(0, |mesh| mesh.submeshes.len());
                        if sm.use_gltf_materials && submesh_count > 0 {
                            let id = custom_id.unwrap();
                            for sub_idx in 0..submesh_count {
                                let sub_mat = self.meshes.custom[&id].submeshes[sub_idx].1.clone();
                                let sub_tex_layer = sub_mat
                                    .base_color_image
                                    .as_deref()
                                    .and_then(|p| p.to_str())
                                    .and_then(|p| self.material_textures.layer(p, TextureKind::Color))
                                    .map(|layer| layer as f32)
                                    .unwrap_or(-1.0);
                                let sub_normal_layer = sub_mat
                                    .normal_image
                                    .as_deref()
                                    .and_then(|p| p.to_str())
                                    .and_then(|p| self.material_textures.layer(p, TextureKind::Data))
                                    .map(|layer| layer as f32)
                                    .unwrap_or(-1.0);
                                let sub_mr_layer = sub_mat
                                    .metallic_roughness_image
                                    .as_deref()
                                    .and_then(|p| p.to_str())
                                    .and_then(|p| self.material_textures.layer(p, TextureKind::Data))
                                    .map(|layer| layer as f32)
                                    .unwrap_or(-1.0);
                                let mut gltf_maps = m.clone();
                                if gltf_maps.ao_texture.is_none() {
                                    gltf_maps.ao_texture = sub_mat
                                        .occlusion_image
                                        .as_ref()
                                        .and_then(|p| p.to_str())
                                        .map(str::to_owned);
                                }
                                if gltf_maps.emissive_texture.is_none() {
                                    gltf_maps.emissive_texture = sub_mat
                                        .emissive_image
                                        .as_ref()
                                        .and_then(|p| p.to_str())
                                        .map(str::to_owned);
                                }
                                let use_sub_pattern = sub_mat.pattern_id > 0.0;
                                let sub_emissive = if use_sub_pattern {
                                    [
                                        sub_mat.emissive[0],
                                        sub_mat.emissive[1],
                                        sub_mat.emissive[2],
                                        if m.emissive_strength > 0.0 {
                                            m.emissive_strength
                                        } else {
                                            1.3
                                        },
                                    ]
                                } else if m.emissive_strength > 0.0 {
                                    [
                                        m.emissive_color.r,
                                        m.emissive_color.g,
                                        m.emissive_color.b,
                                        m.emissive_strength,
                                    ]
                                } else if sub_mat.emissive_strength > 0.0 {
                                    [
                                        sub_mat.emissive[0],
                                        sub_mat.emissive[1],
                                        sub_mat.emissive[2],
                                        sub_mat.emissive_strength,
                                    ]
                                } else {
                                    [0.0, 0.0, 0.0, 0.0]
                                };
                                let data = InstanceData {
                                    model: model.to_cols_array_2d(),
                                    prev_model: prev_model.to_cols_array_2d(),
                                    normal_matrix: normal_mat.to_cols_array_2d(),
                                    base_color: sub_mat.base_color,
                                    material_params: [
                                        sub_mat.metallic,
                                        sub_mat.roughness,
                                        m.reflectance,
                                        m.ao,
                                    ],
                                    coat_sss_params: [
                                        m.clearcoat,
                                        m.clearcoat_roughness,
                                        m.subsurface,
                                        if use_sub_pattern {
                                            sub_mat.pattern_param
                                        } else {
                                            m.detail_scale
                                        },
                                    ],
                                    subsurface_color: [
                                        m.subsurface_color.r,
                                        m.subsurface_color.g,
                                        m.subsurface_color.b,
                                        m.detail_strength,
                                    ],
                                    emissive_color: sub_emissive,
                                    texture_params: [
                                        sub_tex_layer,
                                        sub_normal_layer,
                                        sub_mr_layer,
                                        skin_base,
                                    ],
                                    surface_params: [
                                        m.uv_scale.max(0.01),
                                        m.normal_strength.clamp(0.0, 2.5),
                                        m.sheen.clamp(0.0, 1.0),
                                        if use_sub_pattern {
                                            sub_mat.pattern_id
                                        } else {
                                            m.surface_pattern.shader_id()
                                        },
                                    ],
                                    filter_params: [
                                        crisp_maps(
                                            &self.material_textures,
                                            m.pixel_filter,
                                            sub_mat.base_color_image.as_deref().and_then(|p| p.to_str()),
                                            sub_mat.normal_image.as_deref().and_then(|p| p.to_str()),
                                            sub_mat
                                                .metallic_roughness_image
                                                .as_deref()
                                                .and_then(|p| p.to_str()),
                                    ) + if no_snow { 0.25 } else { 0.0 },
                                    uv_fit_of(
                                        &self.material_textures,
                                        sub_mat.base_color_image.as_deref().and_then(|p| p.to_str()),
                                    )[0],
                                    uv_fit_of(
                                        &self.material_textures,
                                        sub_mat.base_color_image.as_deref().and_then(|p| p.to_str()),
                                    )[1],
                                    m.height_scale.max(0.0),
                                ],
                                texture_params2: extra_maps(&mut self.material_textures, &gltf_maps),
                                veil: sm.veil,
                            };
                                if classic && data.base_color[3] < 0.99 {
                                    let passes = Passes { cast_shadow: false, ..passes };
                                    glass.push((
                                        MeshShape::Cube,
                                        Some(id),
                                        Some(sub_idx),
                                        lod,
                                        over_water,
                                        (data, world_center, world_radius, passes),
                                    ));
                                    continue;
                                }
                                submesh_grouped
                                    .entry((id, sub_idx, lod))
                                    .or_default()
                                    .push((data, world_center, world_radius, passes));
                            }
                        } else {
                            let texture_layer = m
                                .base_color_texture
                                .as_deref()
                                .and_then(|path| self.material_textures.layer(path, TextureKind::Color))
                                .map(|layer| layer as f32)
                                .unwrap_or(-1.0);
                            let normal_layer = m
                                .normal_texture
                                .as_deref()
                                .and_then(|path| self.material_textures.layer(path, TextureKind::Data))
                                .map(|layer| layer as f32)
                                .unwrap_or(-1.0);
                            let mr_layer = m
                                .metallic_roughness_texture
                                .as_deref()
                                .and_then(|path| self.material_textures.layer(path, TextureKind::Data))
                                .map(|layer| layer as f32)
                                .unwrap_or(-1.0);
                            let data = InstanceData {
                                model: model.to_cols_array_2d(),
                                prev_model: prev_model.to_cols_array_2d(),
                                normal_matrix: normal_mat.to_cols_array_2d(),
                                base_color: m.base_color.to_array(),
                                material_params: [m.metallic, m.roughness, m.reflectance, m.ao],
                                coat_sss_params: [
                                    m.clearcoat,
                                    m.clearcoat_roughness,
                                    m.subsurface,
                                    m.detail_scale,
                                ],
                                subsurface_color: [
                                    m.subsurface_color.r,
                                    m.subsurface_color.g,
                                    m.subsurface_color.b,
                                    m.detail_strength,
                                ],
                                emissive_color: [
                                    m.emissive_color.r,
                                    m.emissive_color.g,
                                    m.emissive_color.b,
                                    m.emissive_strength,
                                ],
                                texture_params: [texture_layer, normal_layer, mr_layer, skin_base],
                                surface_params: [
                                    m.uv_scale.max(0.01),
                                    m.normal_strength.clamp(0.0, 2.5),
                                    m.sheen.clamp(0.0, 1.0),
                                    m.surface_pattern.shader_id(),
                                ],
                                filter_params: [
                                    crisp_maps(
                                        &self.material_textures,
                                        m.pixel_filter,
                                        m.base_color_texture.as_deref(),
                                        m.normal_texture.as_deref(),
                                        m.metallic_roughness_texture.as_deref(),
                                    ) + if no_snow { 0.25 } else { 0.0 },
                                    uv_fit_of(&self.material_textures, m.base_color_texture.as_deref())[0],
                                    uv_fit_of(&self.material_textures, m.base_color_texture.as_deref())[1],
                                    m.height_scale.max(0.0),
                                ],
                                texture_params2: extra_maps(&mut self.material_textures, &m),
                                veil: sm.veil,
                            };
                            let slot = shape_slot(sm.shape);
                            if classic && m.base_color.a < 0.99 {
                                let passes = Passes { cast_shadow: false, ..passes };
                                glass.push((
                                    sm.shape,
                                    custom_id,
                                    None,
                                    lod,
                                    over_water,
                                    (data, world_center, world_radius, passes),
                                ));
                                continue;
                            }
                            match custom_id {
                                Some(id) => custom_grouped
                                    .entry((id, lod))
                                    .or_default()
                                    .push((data, world_center, world_radius, passes)),
                                None => grouped[slot].push((
                                    data,
                                    world_center,
                                    world_radius,
                                    passes,
                                )),
                            }
                        }
                    }
                    ComponentKind::Ocean(ocean)
                        if ocean.scene.visible && ocean_draw.is_none() && !options.hidden.water =>
                    {
                        let mat = actor.component_world_matrix(comp);
                        let water_y = mat.transform_point3(Vec3::ZERO).y;
                        ocean_draw = Some((ocean, water_y));
                    }
                    ComponentKind::Line(line) if line.scene.visible && !options.hidden.lines => {
                        line_draws.push(line);
                    }
                    ComponentKind::Strands(strands) if strands.scene.visible => {
                        let matrix = actor.component_world_matrix(comp);
                        let points = if world.is_playing && !strands.motion.points.is_empty() {
                            strands.motion.points.clone()
                        } else {
                            strands.at_rest(matrix)
                        };
                        let before = self
                            .prev_strands
                            .get(&comp.id.0)
                            .filter(|before| self.history_valid && before.len() == points.len())
                            .unwrap_or(&points);
                        let per_strand = strands.points_per_strand();
                        for i in (0..points.len()).filter(|i| i % per_strand + 1 < per_strand) {
                            // Thinner towards the end.
                            let along = (i % per_strand) as f32 / per_strand as f32;
                            let width = strands.thickness * (1.0 - 0.35 * along);
                            let model = strand_piece(points[i], points[i + 1], width);
                            let prev_model = strand_piece(before[i], before[i + 1], width);
                            let center = (points[i] + points[i + 1]) * 0.5;
                            let shade = 0.82 + 0.18 * ((i / per_strand) % 3) as f32 * 0.5;
                            let color = &strands.color;
                            let data = InstanceData {
                                model: model.to_cols_array_2d(),
                                prev_model: prev_model.to_cols_array_2d(),
                                normal_matrix: model.inverse().transpose().to_cols_array_2d(),
                                base_color: [
                                    color.r * shade,
                                    color.g * shade,
                                    color.b * shade,
                                    1.0,
                                ],
                                material_params: [0.0, strands.roughness, 0.4, 1.0],
                                coat_sss_params: [0.0, 0.2, 0.0, 1.0],
                                subsurface_color: [0.0; 4],
                                emissive_color: [0.0; 4],
                                texture_params: [-1.0; 4],
                                surface_params: [1.0, 1.0, 0.0, 0.0],
                                filter_params: [0.0; 4],
                                texture_params2: [-1.0; 4],
                                veil: [0.0; 4],
                            };
                            let radius = points[i].distance(points[i + 1]) * 0.5 + width;
                            let passes = Passes {
                                cast_shadow: true,
                                hidden_from_camera: false,
                                owner: 0,
                            };
                            grouped[shape_slot(MeshShape::Cube)].push((data, center, radius, passes));
                        }
                        drawn_count += 1;
                        next_strands.insert(comp.id.0, points);
                    }
                    ComponentKind::Particles(particles) if particles.scene.visible && !options.hidden.lines => {
                        if matches!(particles.card, 1..=3) {
                            card_draws.push(particles);
                            drawn_count += 1;
                            continue;
                        }
                        let ball = particles.card == 4;
                        let shape = if ball { MeshShape::Sphere } else { MeshShape::Cube };
                        for particle in &particles.particles {
                            let t = (particle.age / particle.lifetime.max(0.01)).clamp(0.0, 1.0);
                            let color = particles.color_at(t);
                            let size = particle.size * particles.swell_at(t);
                            let model = glam::Mat4::from_scale_rotation_translation(
                                glam::Vec3::splat(size),
                                glam::Quat::IDENTITY,
                                particle.position,
                            );
                            let data = InstanceData {
                                model: model.to_cols_array_2d(),
                                prev_model: model.to_cols_array_2d(),
                                normal_matrix: model.inverse().transpose().to_cols_array_2d(),
                                base_color: color,
                                material_params: [0.0, 0.7, 0.3, 1.0],
                                coat_sss_params: [0.0, 0.2, 0.0, 1.0],
                                subsurface_color: [0.0; 4],
                                emissive_color: [color[0], color[1], color[2], if ball { 0.0 } else { 2.4 }],
                                texture_params: [-1.0; 4],
                                surface_params: [1.0, 1.0, 0.0, 0.0],
                                filter_params: [0.0; 4],
                                texture_params2: [-1.0; 4],
                                veil: [0.0; 4],
                            };
                            grouped[shape_slot(shape)].push((
                                data,
                                particle.position,
                                size,
                                Passes {
                                    cast_shadow: ball,
                                    hidden_from_camera: false,
                                    owner: 0,
                                },
                            ));
                        }
                        drawn_count += 1;
                    }
                    ComponentKind::PointLight(pl)
                        if pl.scene.visible && point_lights.len() < MAX_POINT_LIGHTS =>
                    {
                        let mat = actor.component_world_matrix(comp);
                        let pos = mat.transform_point3(Vec3::ZERO);
                        // It lights nothing in the picture.
                        if pl.intensity == 0.0 || !probes && !sphere_visible(&cam_planes, pos, pl.radius) {
                            continue;
                        }
                        let index = point_lights.len();
                        let color = tint(pl.color);
                        point_lights.push(GpuPointLight {
                            pos_radius: [pos.x, pos.y, pos.z, pl.radius],
                            color_intensity: [color.r, color.g, color.b, pl.intensity],
                            shadow_params: [-1.0, pl.radius, 0.0, 0.0],
                        });
                        if pl.cast_shadows {
                            point_casters.push((
                                index,
                                PointShadowCaster {
                                    position: pos,
                                    radius: pl.radius,
                                },
                            ));
                        }
                    }
                    ComponentKind::SpotLight(light)
                        if light.scene.visible && light.intensity > 0.0 =>
                    {
                        let (_, rotation, position) = actor
                            .component_world_matrix(comp)
                            .to_scale_rotation_translation();
                        if sphere_visible(&cam_planes, position, light.radius) {
                            spots.push(PlacedSpot {
                                position,
                                rotation,
                                light,
                            });
                        }
                    }
                    ComponentKind::Terrain(t)
                        if !options.hidden.ground && t.scene.visible && terrain_materials_upload.len() < MAX_TERRAINS =>
                    {
                        let model = actor.component_world_matrix(comp);
                        let prev_model = if self.history_valid {
                            self.prev_component_models
                                .get(&comp.id.0)
                                .copied()
                                .unwrap_or(model)
                        } else {
                            model
                        };
                        if remembers {
                            next_models.insert(comp.id.0, model);
                        }
                        let normal_mat = model.inverse().transpose();
                        let max_scale = model
                            .x_axis
                            .truncate()
                            .length()
                            .max(model.y_axis.truncate().length())
                            .max(model.z_axis.truncate().length());

                        let terrain_slot = terrain_materials_upload.len();
                        let mut layer_colors = [[1.0f32; 4]; 8];
                        let mut layer_params = [[0.85f32, 0.0, 0.2, -1.0]; 8];
                        let mut layer_normal_tex = [-1.0f32; 4];
                        for (i, layer) in t.layers.iter().chain(&t.more_layers).take(8).enumerate() {
                            layer_colors[i] = layer.color.to_array();
                            let color_tex = layer
                                .base_color_texture
                                .as_deref()
                                .and_then(|p| self.material_textures.layer(p, TextureKind::Color))
                                .map(|idx| idx as f32)
                                .unwrap_or(-1.0);
                            let normal_tex = layer
                                .normal_texture
                                .as_deref()
                                .and_then(|p| self.material_textures.layer(p, TextureKind::Data))
                                .map(|idx| idx as f32)
                                .unwrap_or(-1.0);
                            layer_params[i] = [
                                layer.roughness,
                                layer.metallic,
                                layer.uv_scale.max(0.01),
                                color_tex,
                            ];
                            if let Some(slot) = layer_normal_tex.get_mut(i) {
                                *slot = normal_tex;
                            }
                        }
                        let points = &t.ground_points;
                        let has_points = !points.is_empty()
                            && points.len() == (t.resolution * t.resolution) as usize
                            && points.len() == t.heights.len()
                            && points.len() <= MAX_GROUND_POINTS;
                        let first_point = terrain_slot * MAX_GROUND_POINTS;
                        if has_points {
                            let held = Some((comp.id.0, t.revision));
                            if self.ground_points_held[terrain_slot] != held {
                                queue.write_buffer(
                                    &self.ground_points_buf,
                                    (first_point * 4) as u64,
                                    bytemuck::cast_slice(points),
                                );
                                queue.write_buffer(
                                    &self.ground_points_buf,
                                    ((HEIGHTS_AT + terrain_slot * MAX_GROUND_HEIGHTS) * 4) as u64,
                                    bytemuck::cast_slice(&heights_with_next(world, t, &model)),
                                );
                                self.ground_points_held[terrain_slot] = held;
                            }
                        }
                        let corner = model.transform_point3(Vec3::new(
                            -t.size_xz * 0.5,
                            0.0,
                            -t.size_xz * 0.5,
                        ));
                        terrain_materials_upload.push(GpuTerrainMaterial {
                            ground: [
                                if has_points { first_point as f32 } else { -1.0 },
                                t.resolution as f32,
                                t.cell_size(),
                                0.0,
                            ],
                            ground_origin: [corner.x, corner.y, corner.z, 0.0],
                            layer_colors,
                            layer_params,
                            layer_normal_tex,
                            slope_params: [
                                if t.auto_slope_rock { 1.0 } else { 0.0 },
                                t.slope_rock_start,
                                t.slope_rock_end,
                                0.0,
                            ],
                        });

                        if let Some((_, chunks)) = self.terrain_meshes.get(&comp.id.0) {
                            let inst_data = InstanceData {
                                model: model.to_cols_array_2d(),
                                prev_model: prev_model.to_cols_array_2d(),
                                normal_matrix: normal_mat.to_cols_array_2d(),
                                base_color: [1.0, 1.0, 1.0, 1.0],
                                material_params: [0.0, 0.9, 0.35, 1.0],
                                coat_sss_params: [0.0, 0.2, 0.0, 1.0],
                                subsurface_color: [0.0, 0.0, 0.0, 0.0],
                                emissive_color: [0.0, 0.0, 0.0, 0.0],
                                texture_params: [
                                    -1.0,
                                    -1.0,
                                    -1.0,
                                    -(2.0 + terrain_slot as f32),
                                ],
                                surface_params: [1.0, 1.0, 0.0, 0.0],
                                filter_params: [0.0; 4],
                                texture_params2: [-1.0; 4],
                                veil: [0.0; 4],
                            };
                            for (chunk_idx, chunk) in chunks.iter().enumerate() {
                                let world_center =
                                    model.transform_point3(Vec3::from(chunk.bounds_center));
                                let world_radius = chunk.bounds_radius * max_scale;
                                let in_cam = sphere_visible(&cam_planes, world_center, world_radius);
                                let in_sun = t.cast_shadow
                                    && cast_shadows
                                    && sun_planes_all
                                        .iter()
                                        .any(|sp| sphere_visible(sp, world_center, world_radius));
                                let dist = camera.position.distance(world_center);
                                let ratio = dist / world_radius.max(1.0);
                                let lod = if ratio < 3.5 {
                                    0
                                } else if ratio < 8.0 {
                                    1
                                } else {
                                    2
                                };
                                let lod = options.lod.unwrap_or(lod);
                                if !in_cam && !in_sun {
                                    culled_count += 1;
                                    if unseen(world_center, world_radius) {
                                        continue;
                                    }
                                }
                                drawn_count += 1;
                                lod_counts[lod] += 1;
                                terrain_grouped
                                    .entry((comp.id.0, chunk_idx, lod))
                                    .or_default()
                                    .push((
                                        inst_data,
                                        world_center,
                                        world_radius,
                                        Passes {
                                            cast_shadow: t.cast_shadow,
                                            hidden_from_camera: false,
                                            owner: 0,
                                        },
                                    ));
                            }
                        }
                    }
                    _ => {}
                }
            }
        }

        for (center, half, trigger) in &self.debug_boxes {
            let color = if *trigger {
                [0.2, 0.9, 0.95, 1.0]
            } else {
                [0.2, 0.95, 0.35, 1.0]
            };
            let edges = [
                (Vec3::new(half.x, 0.0, 0.0), Vec3::new(0.02, half.y * 2.0, 0.02)),
                (Vec3::new(0.0, half.y, 0.0), Vec3::new(half.x * 2.0, 0.02, 0.02)),
                (Vec3::new(0.0, 0.0, half.z), Vec3::new(0.02, 0.02, half.z * 2.0)),
            ];
            for (offset, scale) in edges {
                for sign in [-1.0f32, 1.0] {
                    let pos = *center + offset * sign;
                    let model = glam::Mat4::from_scale_rotation_translation(
                        scale,
                        glam::Quat::IDENTITY,
                        pos,
                    );
                    let data = InstanceData {
                        model: model.to_cols_array_2d(),
                        prev_model: model.to_cols_array_2d(),
                        normal_matrix: model.inverse().transpose().to_cols_array_2d(),
                        base_color: color,
                        material_params: [0.0, 0.4, 0.3, 1.0],
                        coat_sss_params: [0.0, 0.2, 0.0, 1.0],
                        subsurface_color: [0.0; 4],
                        emissive_color: [color[0], color[1], color[2], 1.5],
                        texture_params: [-1.0; 4],
                        surface_params: [1.0, 1.0, 0.0, 0.0],
                        filter_params: [0.0; 4],
                        texture_params2: [-1.0; 4],
                        veil: [0.0; 4],
                    };
                    grouped[shape_slot(MeshShape::Cube)].push((
                        data,
                        pos,
                        scale.length(),
                        Passes {
                            cast_shadow: false,
                            hidden_from_camera: false,
                            owner: 0,
                        },
                    ));
                }
            }
        }

        point_casters.sort_by(|a, b| {
            a.1.position
                .distance_squared(camera.position)
                .total_cmp(&b.1.position.distance_squared(camera.position))
        });
        point_casters.truncate(MAX_POINT_SHADOWS);
        let caster_data: Vec<PointShadowCaster> = point_casters
            .iter()
            .map(|(_, caster)| PointShadowCaster {
                position: caster.position,
                radius: caster.radius,
            })
            .collect();
        let point_views = self.point_shadows.upload(queue, &caster_data, time_sec);
        for (slot, (index, caster)) in point_casters.iter().enumerate() {
            point_lights[*index].shadow_params = [(slot * 6) as f32, caster.radius, 0.0, 0.0];
        }

        let spot_frame = SpotFrame::new(spots, camera.position);
        self.spot_lights.upload(queue, &spot_frame, time_sec);
        self.paint_layer.upload(queue, world);
        self.prev_strands = next_strands;

        self.stats_drawn = drawn_count;
        self.stats_culled = culled_count;
        self.stats_lod = lod_counts;

        let mut flat_instances: Vec<InstanceData> = Vec::new();
        let mut items: Vec<Item> = Vec::new();
        let mut batches: Vec<DrawBatch> = Vec::new();
        let mut members: Vec<std::ops::Range<usize>> = Vec::new();

        let tagged = matches!(options.view, debug::View::Lod | debug::View::Batches);
        let mut push_batch = |shape: MeshShape,
                              custom: Option<uuid::Uuid>,
                              terrain_chunk: Option<(uuid::Uuid, usize)>,
                              index_start: u32,
                              index_count: u32,
                              glass: Glass,
                              lod: usize,
                              list: Vec<CullGroupItem>| {
            if list.is_empty() || index_count == 0 || flat_instances.len() >= MAX_INSTANCES {
                return;
            }
            let first = flat_instances.len();
            for (mut inst, center, radius, passes) in list.into_iter().take(MAX_INSTANCES - first) {
                if tagged {
                    inst.veil = [lod as f32, batches.len() as f32, 0.0, 0.0];
                }
                flat_instances.push(inst);
                items.push(Item {
                    center,
                    radius,
                    cast_shadow: passes.cast_shadow,
                    hidden_from_camera: passes.hidden_from_camera,
                    owner: passes.owner,
                });
            }
            let mut kinds = flat_instances[first..].iter().map(Surface::of);
            let surface = kinds.next().unwrap_or(Surface::Any);
            let surface = if kinds.all(|k| k == surface) { surface } else { Surface::Any };
            members.push(first..flat_instances.len());
            batches.push(DrawBatch {
                shape,
                custom,
                terrain_chunk,
                index_start,
                index_count,
                glass,
                surface,
            });
        };

        for ((tid, chunk_idx, lod), list) in terrain_grouped {
            let (index_start, index_count) = self
                .terrain_meshes
                .get(&tid)
                .and_then(|(_, chunks)| chunks.get(chunk_idx))
                .map_or((0, 0), |c| c.lod_ranges[lod]);
            push_batch(
                MeshShape::Cube,
                None,
                Some((tid, chunk_idx)),
                index_start,
                index_count,
                Glass::Solid,
                lod,
                list,
            );
        }
        for (slot, list) in grouped.into_iter().enumerate() {
            let shape = MeshShape::ALL[slot];
            let index_count = self.meshes.get(shape).index_count;
            push_batch(shape, None, None, 0, index_count, Glass::Solid, 0, list);
        }
        for ((id, lod), list) in custom_grouped {
            let (index_start, index_count) = self
                .meshes
                .custom
                .get(&id)
                .map_or((0, 0), |m| m.lod_ranges[lod]);
            push_batch(MeshShape::Cube, Some(id), None, index_start, index_count, Glass::Solid, lod, list);
        }
        for ((id, sub_idx, lod), list) in submesh_grouped {
            let (index_start, index_count) = self
                .meshes
                .custom
                .get(&id)
                .and_then(|m| m.submeshes.get(sub_idx))
                .map_or((0, 0), |s| s.0[lod]);
            push_batch(MeshShape::Cube, Some(id), None, index_start, index_count, Glass::Solid, lod, list);
        }

        let far = |item: &CullGroupItem| item.1.distance_squared(camera.position);
        glass.sort_by(|a, b| far(&b.5).total_cmp(&far(&a.5)));
        // Godot sorts the water by the middle of its near part, which follows the player.
        let water_far = world.environment.classic.as_ref().map_or(f32::INFINITY, |c| {
            camera.position.distance_squared(c.snow_center)
        });
        for (shape, custom, sub_idx, lod, over_water, item) in glass {
            let layer = if over_water || far(&item) <= water_far { Glass::AfterWater } else { Glass::BeforeWater };
            let (index_start, index_count) = match custom {
                Some(id) => self.meshes.custom.get(&id).map_or((0, 0), |m| match sub_idx {
                    Some(i) => m.submeshes.get(i).map_or((0, 0), |s| s.0[lod]),
                    None => m.lod_ranges[lod],
                }),
                None => (0, self.meshes.get(shape).index_count),
            };
            push_batch(shape, custom, None, index_start, index_count, layer, lod, vec![item]);
        }

        if let Some(classic) = &world.environment.classic {
            let prints = &classic.prints[..classic.prints.len().min(MAX_BOOT_PRINTS)];
            if self.boot_prints_held != prints {
                let mut words = vec![
                    prints.len() as u32,
                    classic.print_size[0].to_bits(),
                    classic.print_size[1].to_bits(),
                ];
                words.extend(prints.iter().flatten().map(|v| v.to_bits()));
                let at = 4 * MAX_GROUND_POINTS * MAX_TERRAINS + SNOW_COVER.len();
                queue.write_buffer(&self.ground_points_buf, at as u64, bytemuck::cast_slice(&words));
                let reach = classic.print_size[0].hypot(classic.print_size[1]) * 0.5;
                let circles: Vec<[f32; 3]> = std::iter::once(prints)
                    .chain(prints.chunks(8))
                    .map(|p| circle_around(p, reach))
                    .collect();
                queue.write_buffer(
                    &self.ground_points_buf,
                    (at + 4 * (3 + MAX_BOOT_PRINTS * 5)) as u64,
                    bytemuck::cast_slice(&circles),
                );
                self.boot_prints_held = prints.to_vec();
            }
        }

        if !terrain_materials_upload.is_empty() {
            queue.write_buffer(
                &self.terrain_materials_buf,
                0,
                bytemuck::cast_slice(&terrain_materials_upload),
            );
        }

        if !skin_upload.is_empty() {
            queue.write_buffer(
                &self.skin_matrices_buf,
                0,
                bytemuck::cast_slice(&skin_upload),
            );
            if remembers {
                queue.write_buffer(
                    &self.skin_matrices_buf,
                    (MAX_SKIN_MATRICES * std::mem::size_of::<[[f32; 4]; 4]>()) as u64,
                    bytemuck::cast_slice(&prev_skin_upload),
                );
            }
        }

        if !flat_instances.is_empty() {
            queue.write_buffer(
                &self.instances_buf,
                0,
                bytemuck::cast_slice(&flat_instances),
            );
        }
        let mut ids: Vec<u32> = Vec::new();
        let mut drawn_by = |view: View| view.draws(&items, &members, &mut ids);
        let mut sun_draws: Vec<Vec<Draw>> = (0..SHADOW_CASCADES as usize)
            .map(|c| {
                let due = shadow_due[c] && cast_shadows;
                drawn_by(if due { View::Shadow { planes: sun_planes_all[c], least: if options.no_culling { 0.0 } else { shadow_texels[c] } } } else { View::Kept })
            })
            .collect();
        // Half a pixel, a metre away.
        let pixel = (camera.fov_deg.to_radians() * 0.5).tan() / self.targets.height.max(1) as f32;
        let least = if options.no_culling || options.frozen.is_some() { 0.0 } else { pixel };
        let mut camera_draws = drawn_by(View::Camera { planes: cam_planes, from: camera.position, least });
        // What stands in front hides what is behind it before that is painted. The ground comes
        // last: nearly everything stands on it.
        camera_draws.sort_by(|a, b| {
            let key = |d: &Draw| (batches[d.batch].glass, batches[d.batch].terrain_chunk.is_some());
            key(a).cmp(&key(b)).then_with(|| match key(a).0 {
                Glass::Solid => a.near.total_cmp(&b.near),
                // Already sorted, the farthest first.
                _ => a.batch.cmp(&b.batch),
            })
        });
        let mut spot_draws: Vec<Vec<Draw>> =
            spot_frame.shadow_views.iter().map(|m| drawn_by(View::shadow(*m))).collect();
        let mut point_draws: Vec<Vec<Draw>> =
            point_views.iter().map(|m| drawn_by(View::shadow(*m))).collect();
        let probe_draws = drawn_by(if probes { View::Around } else { View::Kept });
        // Shadow maps know no materials.
        let join = |draws: Vec<Draw>| {
            let part = |batch: usize| {
                let batch = &batches[batch];
                let mesh = batch.custom.filter(|_| batch.glass == Glass::Solid)?.as_u128();
                Some(Part { mesh, indices: (batch.index_start, batch.index_count) })
            };
            // Some patterns move the surface, in `depth.wgsl` too, by these numbers.
            let moved = |i: usize| {
                let i = &flat_instances[i];
                (i.surface_params[3] >= 5.5).then_some((i.surface_params[3], i.coat_sss_params, i.subsurface_color[3]))
            };
            if options.no_culling {
                return draws;
            }
            join_parts(draws, &ids, part, |a, b| items[a].owner == items[b].owner && moved(a) == moved(b))
        };
        for draws in sun_draws.iter_mut().chain(&mut spot_draws).chain(&mut point_draws) {
            *draws = join(std::mem::take(draws));
        }
        let depth_draws = if self.mobile { Vec::new() } else { join(camera_draws.clone()) };
        if !ids.is_empty() {
            queue.write_buffer(&self.drawn_ids_buf, 0, bytemuck::cast_slice(&ids));
        }
        if !point_lights.is_empty() {
            queue.write_buffer(
                &self.point_lights_buf,
                0,
                bytemuck::cast_slice(&point_lights),
            );
        }

        if options.hidden.glass {
            camera_draws.retain(|d| batches[d.batch].glass == Glass::Solid);
        }
        if options.watch {
            let count = |name, views: &[&[Draw]]| {
                let all = || views.iter().flat_map(|draws| draws.iter());
                debug::Drawn {
                    name,
                    calls: all().count(),
                    objects: all().map(|d| d.ids.len()).sum(),
                    triangles: all().map(|d| d.ids.len() * (batches[d.batch].index_count + d.more) as usize / 3).sum(),
                }
            };
            let sun: Vec<&[Draw]> = sun_draws.iter().map(Vec::as_slice).collect();
            let lamps: Vec<&[Draw]> = spot_draws.iter().chain(&point_draws).map(Vec::as_slice).collect();
            seen.passes = vec![count("Obraz", &[&camera_draws]), count("Cienie słońca", &sun), count("Cienie lamp", &lamps)];
            seen.lamps = point_lights.iter().map(|l| {
                let [x, y, z, reach] = l.pos_radius;
                (Vec3::new(x, y, z), reach, false)
            }).chain(spot_frame.lights.iter().map(|l| {
                let [x, y, z, reach] = l.pos_range;
                (Vec3::new(x, y, z), reach, true)
            })).collect();
        }
        self.seen = seen;

        let env = &world.environment;
        let fog_color = tint(env.height_fog.inscattering_color);
        let frame_u = FrameUniforms {
            view_proj: view_proj.to_cols_array_2d(),
            inv_view_proj: inv_view_proj.to_cols_array_2d(),
            unjittered_view_proj: unjittered_view_proj.to_cols_array_2d(),
            prev_view_proj: if self.history_valid {
                self.prev_view_proj
            } else {
                unjittered_view_proj
            }
            .to_cols_array_2d(),
            sun_view_proj: sun_view_projs.map(|m| m.to_cols_array_2d()),
            cascade_splits: [
                splits[0],
                splits[1],
                splits[2],
                if env.post_process.contact_shadows { 1.0 } else { 0.0 },
            ],
            camera_forward: [
                cam_forward.x,
                cam_forward.y,
                cam_forward.z,
                if env.post_process.probes { 1.0 } else { 0.0 },
            ],
            camera_pos_time: [
                camera.position.x,
                camera.position.y,
                camera.position.z,
                time_sec,
            ],
            sun_dir_intensity: [sun_dir.x, sun_dir.y, sun_dir.z, sun_intensity],
            sun_color_bias: [sun_color.r, sun_color.g, sun_color.b, shadow_bias],
            sky_zenith_intensity: [
                env_atmo.zenith_tint.r,
                env_atmo.zenith_tint.g,
                env_atmo.zenith_tint.b,
                env_atmo.sky_intensity,
            ],
            sky_horizon_rayleigh: [
                env_atmo.horizon_tint.r,
                env_atmo.horizon_tint.g,
                env_atmo.horizon_tint.b,
                env_atmo.rayleigh_scale,
            ],
            sky_ground_mie: [
                env_atmo.ground_albedo.r,
                env_atmo.ground_albedo.g,
                env_atmo.ground_albedo.b,
                env_atmo.mie_scale,
            ],
            fog_color_density: [
                fog_color.r,
                fog_color.g,
                fog_color.b,
                env.height_fog.density,
            ],
            fog_sun_falloff: [
                env.height_fog.directional_inscattering_color.r,
                env.height_fog.directional_inscattering_color.g,
                env.height_fog.directional_inscattering_color.b,
                env.height_fog.height_falloff,
            ],
            fog_params: [
                env.height_fog.base_height,
                env.height_fog.max_opacity,
                env.classic
                    .as_ref()
                    .map_or(env.height_fog.directional_inscattering_exponent, |c| c.haze_sun),
                if env.height_fog.enabled { 1.0 } else { 0.0 },
            ],
            misc_params: [
                env_atmo.mie_anisotropy,
                point_lights.len() as f32,
                if env.post_process.ssao_enabled {
                    1.0
                } else {
                    0.0
                },
                env.post_process.ssao_intensity,
            ],
            screen_params: [
                self.targets.width as f32,
                self.targets.height as f32,
                camera.near_plane,
                camera.far_plane,
            ],
            spot_params: [
                spot_frame.lights.len() as f32,
                // Shadow noise changes every frame only if TAA averages it out.
                if taa_enabled {
                    (self.frame_index % 64) as f32
                } else {
                    0.0
                },
                if env.post_process.ssr_enabled && self.history_valid {
                    1.0
                } else {
                    0.0
                },
                if env.post_process.volumetrics { 1.0 } else { 0.0 },
            ],
            classic: ClassicUniforms::of(env.classic.as_ref()),
        };
        self.last_frame = frame_u;
        queue.write_buffer(&self.frame_uniform_buf, 0, bytemuck::bytes_of(&frame_u));
        for (c, buf) in self.shadow_pass_uniform_bufs.iter().enumerate() {
            queue.write_buffer(
                buf,
                0,
                bytemuck::bytes_of(&PassUniforms {
                    view_proj: sun_view_projs[c].to_cols_array_2d(),
                    params: [time_sec, 0.0, 0.0, 0.0],
                }),
            );
        }
        queue.write_buffer(
            &self.depth_pass_uniform_buf,
            0,
            bytemuck::bytes_of(&PassUniforms {
                view_proj: view_proj.to_cols_array_2d(),
                params: [time_sec, 0.0, 0.0, 0.0],
            }),
        );
        queue.write_buffer(
            &self.ssao_uniform_buf,
            0,
            bytemuck::bytes_of(&SsaoUniforms {
                inv_proj: inv_proj.to_cols_array_2d(),
                proj: proj.to_cols_array_2d(),
                screen_params: [
                    (self.targets.width / 2).max(1) as f32,
                    (self.targets.height / 2).max(1) as f32,
                    env.post_process.ssao_radius,
                    env.post_process.ssao_intensity,
                ],
            }),
        );

        let pp = &env.post_process;
        let tonemap_u = TonemapUniforms {
            color_params: [
                2.0_f32.powf(pp.exposure_ev),
                pp.contrast,
                pp.saturation,
                pp.tonemap.as_u32() as f32,
            ],
            effect_params: [
                pp.bloom_intensity,
                pp.vignette_intensity,
                pp.chromatic_aberration,
                pp.film_grain,
            ],
            misc: [
                time_sec,
                if pp.bloom_enabled { 1.0 } else { 0.0 },
                // What the averaging over frames takes from fine detail is given back.
                if taa_enabled && env.classic.is_some() && pp.ssr_enabled { 0.45 } else { 0.0 },
                if env.classic.is_some() && pp.ssr_enabled { 0.22 } else { 0.0 },
            ],
            style: [
                pp.pixel_rows as f32,
                pp.color_levels as f32,
                pp.dithering.clamp(0.0, 1.0),
                pp.lens_distortion.clamp(0.0, 1.0),
            ],
            // Where frames are not averaged, the edges are smoothed in the finished picture.
            edges: [
                if pp.smooth_edges && !taa_enabled { 1.0 } else { 0.0 },
                match (options.view.counts(), options.view.is_raw()) {
                    (true, _) => debug::Filter::Heat,
                    (_, true) => debug::Filter::Raw,
                    _ => options.filter,
                } as u32 as f32,
                options.zoom,
                0.0,
            ],
        };
        queue.write_buffer(&self.tonemap_uniform_buf, 0, bytemuck::bytes_of(&tonemap_u));

        // 1. Directional Cascaded Shadow Passes (3 cascades)
        for c in (0..SHADOW_CASCADES as usize).filter(|c| shadow_due[*c]) {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("ShadowPass"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.shadow_layer_views[c],
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: self.timer.as_ref().and_then(|t| t.pass("Cienie słońca")),
                occlusion_query_set: None,
                multiview_mask: None,
            });
            if cast_shadows {
                pass.set_pipeline(&self.depth_pipeline);
                pass.set_bind_group(0, &self.shadow_pass_bind_groups[c], &[]);
                pass.set_bind_group(1, &self.instance_bind_group, &[]);
                self.draw(&mut pass, &batches, &sun_draws[c], Glass::Solid);
            }
        }

        // 1b. Spot Light Shadow Passes
        for i in 0..spot_frame.shadow_views.len() {
            let mut pass = self.spot_lights.begin_shadow_pass(encoder, i, self.timer.as_ref());
            pass.set_pipeline(&self.depth_pipeline);
            pass.set_bind_group(1, &self.instance_bind_group, &[]);
            self.draw(&mut pass, &batches, &spot_draws[i], Glass::Solid);
        }

        // 1c. Point light cube shadows
        for (layer, draws) in point_draws.iter().enumerate() {
            let mut pass = self.point_shadows.begin_shadow_pass(encoder, layer, self.timer.as_ref());
            pass.set_pipeline(&self.depth_pipeline);
            pass.set_bind_group(1, &self.instance_bind_group, &[]);
            self.draw(&mut pass, &batches, draws, Glass::Solid);
        }

        if !self.mobile {
            // 2. Camera Depth Pre-Pass + 3. SSAO + Blur (if enabled)
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("DepthPrepass"),
                    color_attachments: &[],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &self.targets.depth_view,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(1.0),
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    }),
                    timestamp_writes: self.timer.as_ref().and_then(|t| t.pass("Głębia")),
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_pipeline(&self.depth_pipeline);
                pass.set_bind_group(0, &self.depth_prepass_bind_group, &[]);
                pass.set_bind_group(1, &self.instance_bind_group, &[]);
                self.draw(&mut pass, &batches, &depth_draws, Glass::Solid);
            }
            encoder.copy_texture_to_texture(
                self.targets.depth_tex.as_image_copy(),
                self.targets.depth_sample.as_image_copy(),
                wgpu::Extent3d {
                    width: self.targets.width,
                    height: self.targets.height,
                    depth_or_array_layers: 1,
                },
            );
        }
        if pp.ssao_enabled && !self.mobile {
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("SsaoPass"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &self.targets.ssao_raw_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::WHITE),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: self.timer.as_ref().and_then(|t| t.pass("SSAO")),
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_pipeline(&self.ssao_pipeline);
                pass.set_bind_group(0, &self.targets.ssao_bind_group, &[]);
                pass.draw(0..3, 0..1);
            }

            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("SsaoBlurPass"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &self.targets.ssao_blur_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::WHITE),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: self.timer.as_ref().and_then(|t| t.pass("SSAO")),
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_pipeline(&self.ssao_blur_pipeline);
                pass.set_bind_group(0, &self.targets.ssao_blur_bind_group, &[]);
                pass.draw(0..3, 0..1);
            }
        }

        // What the shaders of this frame can do without.
        let needs = Needs {
            motion: !self.mobile,
            view: options.view,
            wire: options.wire == debug::Wire::Only,
            lean: env.classic.is_some()
                && spot_frame.lights.is_empty()
                && !self.paint_layer.present
                && !(pp.ssao_enabled || pp.ssr_enabled || pp.contact_shadows || pp.volumetrics || pp.probes),
        };
        self.scene_pipelines
            .entry(needs)
            .or_insert_with(|| ScenePipelines::new(&self.device, &self.scene_shaders, needs));
        self.ocean_and_lines
            .prepare(&self.device, needs, queue, camera, world, ocean_draw, &line_draws, &card_draws, time_sec, &cam_planes);
        let ocean_bg = self.ocean_bind_group.take().unwrap_or_else(|| {
            self.ocean_and_lines
                .create_ocean_bind_group(&self.device, &self.targets.depth_sample_view, &self.ground_points_buf)
        });
        let ink = Needs { view: debug::View::Ink, wire: true, ..needs };
        if options.wire == debug::Wire::Over {
            self.scene_pipelines
                .entry(ink)
                .or_insert_with(|| ScenePipelines::new(&self.device, &self.scene_shaders, ink));
        }
        let pipelines = &self.scene_pipelines[&needs];
        let copy_depth = |encoder: &mut wgpu::CommandEncoder| {
            encoder.copy_texture_to_texture(
                self.targets.depth_tex.as_image_copy(),
                self.targets.depth_sample.as_image_copy(),
                wgpu::Extent3d {
                    width: self.targets.width,
                    height: self.targets.height,
                    depth_or_array_layers: 1,
                },
            );
        };
        let glass = |pass: &mut wgpu::RenderPass<'_>, layer: Glass| {
            if camera_draws.iter().any(|d| batches[d.batch].glass == layer) {
                pass.set_pipeline(&pipelines.glass);
                pass.set_bind_group(0, &self.targets.frame_bind_group, &[]);
                pass.set_bind_group(1, &self.instance_bind_group, &[]);
                self.draw(pass, &batches, &camera_draws, layer);
            }
        };

        // A phone draws a picture in small tiles of fast memory, and every pass more carries them out
        // and back. There all is one pass, or two when water needs to know how deep the ground lies.
        let two = !self.mobile || !needs.lean || options.wire == debug::Wire::Over || self.ocean_and_lines.water_in_view();
        // 4. The solid scene, then the sky where nothing stands
        {
            // Without the depth pass ahead this one starts from nothing.
            let mut pass = self.scene_pass(encoder, ("ScenePass", "Scena"), needs, self.mobile || needs.wire, true, two);
            pass.set_bind_group(0, &self.targets.frame_bind_group, &[]);
            pass.set_bind_group(1, &self.instance_bind_group, &[]);
            self.draw_solid(&mut pass, pipelines, &batches, &camera_draws);
            if options.view.has_sky() && !needs.wire && !options.hidden.sky {
                pass.set_pipeline(&pipelines.sky);
                pass.set_bind_group(0, &self.targets.frame_bind_group, &[]);
                pass.draw(0..3, 0..1);
            }
            glass(&mut pass, Glass::BeforeWater);
            if !two {
                self.ocean_and_lines.render(&mut pass, needs, &self.targets.frame_bind_group, &ocean_bg);
                glass(&mut pass, Glass::AfterWater);
                self.ocean_and_lines.render_lines(&mut pass, needs, &self.targets.frame_bind_group);
            }
        }
        if options.wire == debug::Wire::Over {
            let mut pass = self.scene_pass(encoder, ("WirePass", "Siatka"), ink, false, false, true);
            pass.set_bind_group(0, &self.targets.frame_bind_group, &[]);
            pass.set_bind_group(1, &self.instance_bind_group, &[]);
            self.draw_solid(&mut pass, &self.scene_pipelines[&ink], &batches, &camera_draws);
        }
        // 5. The water and what is seen through or in front of it
        if two {
            if self.mobile {
                copy_depth(encoder);
            }
            let mut pass = self.scene_pass(encoder, ("WaterPass", "Woda i szkło"), needs, false, false, !self.mobile);
            self.ocean_and_lines.render(&mut pass, needs, &self.targets.frame_bind_group, &ocean_bg);
            glass(&mut pass, Glass::AfterWater);
            if self.mobile {
                self.ocean_and_lines.render_lines(&mut pass, needs, &self.targets.frame_bind_group);
            }
        }

        self.ocean_bind_group = Some(ocean_bg);

        // Only reflections read the picture of the frame before.
        if pp.ssr_enabled {
            encoder.copy_texture_to_texture(
                self.targets.hdr_texture.as_image_copy(),
                self.targets.hdr_prev.as_image_copy(),
                wgpu::Extent3d {
                    width: self.targets.width,
                    height: self.targets.height,
                    depth_or_array_layers: 1,
                },
            );
        }

        if pp.probes {
            self.render_probe_face(queue, encoder, camera, needs, &batches, &probe_draws);
        }

        // 5b. Temporal Anti-Aliasing (TAA) -> writes resolved HDR and copies back to hdr_texture
        if taa_enabled {
            let out_idx = self.targets.taa_output_index;
            let taa_u = TaaUniforms {
                inv_view_proj: unjittered_view_proj.inverse().to_cols_array_2d(),
                prev_view_proj: self.prev_view_proj.to_cols_array_2d(),
                params: [
                    self.targets.width as f32,
                    self.targets.height as f32,
                    0.1,
                    if self.history_valid { 1.0 } else { 0.0 },
                ],
            };
            queue.write_buffer(&self.taa_uniform_buf, 0, bytemuck::bytes_of(&taa_u));
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("TaaPass"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &self.targets.taa_history_views[out_idx],
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: self.timer.as_ref().and_then(|t| t.pass("Wygładzanie TAA")),
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_pipeline(&self.taa_pipeline);
                pass.set_bind_group(0, &self.targets.taa_bind_groups[out_idx], &[]);
                pass.draw(0..3, 0..1);
            }
            encoder.copy_texture_to_texture(
                self.targets.taa_history_textures[out_idx].as_image_copy(),
                self.targets.hdr_texture.as_image_copy(),
                wgpu::Extent3d {
                    width: self.targets.width,
                    height: self.targets.height,
                    depth_or_array_layers: 1,
                },
            );
            self.targets.taa_output_index = 1 - out_idx;
            self.history_valid = true;
            self.frame_index = self.frame_index.wrapping_add(1);
        } else {
            // Whoever wants to see how things move needs to know where they were.
            self.history_valid = options.view == debug::View::Motion;
        }
        // 5c. Lines and sparks: averaged over frames they would be gone, so they come after that.
        if !self.mobile && self.ocean_and_lines.has_lines() {
            let mut pass = self.scene_pass(encoder, ("LinesPass", "Linie"), needs, false, false, true);
            self.ocean_and_lines.render_lines(&mut pass, needs, &self.targets.frame_bind_group);
        }
        self.prev_view_proj = unjittered_view_proj;
        self.prev_component_models = next_models;
        self.prev_skins = next_skins;

        // 6. HDR Bloom Downsample + Tent Upsample
        if pp.bloom_enabled {
            let mut src_w = self.targets.width as f32;
            let mut src_h = self.targets.height as f32;
            for (idx, mip) in self.targets.bloom_mips.iter().enumerate() {
                let bu = BloomUniforms {
                    texel_size_threshold: [
                        1.0 / src_w.max(1.0),
                        1.0 / src_h.max(1.0),
                        pp.bloom_threshold,
                        pp.bloom_threshold * 0.5,
                    ],
                    params: [if idx == 0 { 1.0 } else { 0.0 }, 1.0, 0.0, 0.0],
                };
                queue.write_buffer(&mip.down_uniform, 0, bytemuck::bytes_of(&bu));
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("BloomDownPass"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &mip.view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: self.timer.as_ref().and_then(|t| t.pass("Poświata")),
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_pipeline(&self.bloom_down_pipeline);
                pass.set_bind_group(0, &mip.down_bind_group, &[]);
                pass.draw(0..3, 0..1);

                src_w = mip.width as f32;
                src_h = mip.height as f32;
            }

            for idx in (0..self.targets.bloom_mips.len() - 1).rev() {
                let src_mip = &self.targets.bloom_mips[idx + 1];
                let dst_mip = &self.targets.bloom_mips[idx];
                let bu = BloomUniforms {
                    texel_size_threshold: [
                        1.0 / src_mip.width.max(1) as f32,
                        1.0 / src_mip.height.max(1) as f32,
                        0.0,
                        0.0,
                    ],
                    params: [0.0, 1.15, 0.0, 0.0],
                };
                queue.write_buffer(&dst_mip.up_uniform, 0, bytemuck::bytes_of(&bu));
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("BloomUpPass"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &dst_mip.view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: self.timer.as_ref().and_then(|t| t.pass("Poświata")),
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_pipeline(&self.bloom_up_pipeline);
                pass.set_bind_group(0, &dst_mip.up_bind_group, &[]);
                pass.draw(0..3, 0..1);
            }
        }

        // 7. ACES / AgX Tonemapping -> Rgba8Unorm Output Texture
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("TonemapPass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.targets.ldr_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: self.timer.as_ref().and_then(|t| t.pass("Obraz końcowy")),
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.tonemap_pipeline);
            pass.set_bind_group(0, &self.targets.tonemap_bind_group, &[]);
            pass.draw(0..3, 0..1);
        }
    }

    /// After everything of a frame is drawn, also what others draw into it.
    pub fn end_frame(&mut self, encoder: &mut wgpu::CommandEncoder) {
        if let Some(timer) = &mut self.timer {
            timer.end(encoder);
        }
    }

    fn render_probe_face(
        &mut self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        camera: &CameraView,
        needs: Needs,
        batches: &[DrawBatch],
        draws: &[Draw],
    ) {
        let face = (self.frame_index % 6) as usize;
        let dirs = [
            (Vec3::X, Vec3::NEG_Y),
            (Vec3::NEG_X, Vec3::NEG_Y),
            (Vec3::Y, Vec3::Z),
            (Vec3::NEG_Y, Vec3::NEG_Z),
            (Vec3::Z, Vec3::NEG_Y),
            (Vec3::NEG_Z, Vec3::NEG_Y),
        ];
        let (dir, up) = dirs[face];
        let view = rh_view::look_to_mat4(camera.position, dir, up);
        let proj = directx::perspective(
            std::f32::consts::FRAC_PI_2,
            1.0,
            camera.near_plane,
            camera.far_plane,
        );
        let view_proj = proj * view;
        let mut probe = self.last_frame;
        probe.view_proj = view_proj.to_cols_array_2d();
        probe.inv_view_proj = view_proj.inverse().to_cols_array_2d();
        probe.unjittered_view_proj = probe.view_proj;
        probe.prev_view_proj = probe.view_proj;
        probe.camera_forward = [dir.x, dir.y, dir.z, 0.0];
        probe.screen_params = [64.0, 64.0, camera.near_plane, camera.far_plane];
        probe.spot_params[2] = 0.0;
        probe.cascade_splits[3] = 0.0;
        queue.write_buffer(&self.frame_uniform_buf, 0, bytemuck::bytes_of(&probe));

        {
            let attachments = [
                Some(wgpu::RenderPassColorAttachment {
                    view: &self.targets.probe_views[face],
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                }),
                Some(wgpu::RenderPassColorAttachment {
                    view: &self.targets.probe_velocity_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                }),
            ];
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("ProbeFacePass"),
                color_attachments: &attachments[..if needs.motion { 2 } else { 1 }],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.targets.probe_depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: self.timer.as_ref().and_then(|t| t.pass("Sonda odbić")),
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, &self.targets.probe_bind_group, &[]);
            pass.set_bind_group(1, &self.instance_bind_group, &[]);
            self.draw_solid(&mut pass, &self.scene_pipelines[&needs], batches, draws);
        }
        queue.write_buffer(
            &self.frame_uniform_buf,
            0,
            bytemuck::bytes_of(&self.last_frame),
        );
    }

    /// A pass over the picture of the scene. Without `motion` nobody reads how things moved, so
    /// that picture is left out.
    fn scene_pass<'e>(
        &self,
        encoder: &'e mut wgpu::CommandEncoder,
        (label, time): (&str, &'static str),
        needs: Needs,
        clear_depth: bool,
        clear_light: bool,
        keep_depth: bool,
    ) -> wgpu::RenderPass<'e> {
        let load = |clear: bool, color| if clear { wgpu::LoadOp::Clear(color) } else { wgpu::LoadOp::Load };
        let attach = |view, color| {
            Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: load(clear_light, color), store: wgpu::StoreOp::Store },
            })
        };
        let attachments = [
            attach(&self.targets.hdr_view, wgpu::Color::BLACK),
            attach(&self.targets.velocity_view, wgpu::Color::TRANSPARENT),
        ];
        encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some(label),
            color_attachments: &attachments[..if needs.motion { 2 } else { 1 }],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &self.targets.depth_view,
                depth_ops: Some(wgpu::Operations {
                    load: if clear_depth { wgpu::LoadOp::Clear(1.0) } else { wgpu::LoadOp::Load },
                    store: if keep_depth { wgpu::StoreOp::Store } else { wgpu::StoreOp::Discard },
                }),
                stencil_ops: None,
            }),
            timestamp_writes: self.timer.as_ref().and_then(|t| t.pass(time)),
            occlusion_query_set: None,
            multiview_mask: None,
        })
    }

    /// Draws everything solid, each batch with the simplest shader that does.
    fn draw_solid(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        pipelines: &ScenePipelines,
        batches: &[DrawBatch],
        draws: &[Draw],
    ) {
        for draws in draws.chunk_by(|a, b| batches[a.batch].surface == batches[b.batch].surface) {
            pass.set_pipeline(pipelines.solid(batches[draws[0].batch].surface));
            self.draw(pass, batches, draws, Glass::Solid);
        }
    }

    /// Draws one layer of what a view sees.
    fn draw(&self, pass: &mut wgpu::RenderPass<'_>, batches: &[DrawBatch], draws: &[Draw], layer: Glass) {
        pass.set_vertex_buffer(1, self.drawn_ids_buf.slice(..));
        let mut held = None;
        for draw in draws.iter().filter(|d| batches[d.batch].glass == layer) {
            let batch = &batches[draw.batch];
            let mesh = match batch.terrain_chunk {
                Some((terrain, chunk)) => &self.terrain_meshes[&terrain].1[chunk],
                None => self.meshes.get_batch(batch.shape, batch.custom),
            };
            if held.replace(mesh as *const GpuMesh) != Some(mesh as *const GpuMesh) {
                pass.set_vertex_buffer(0, mesh.vertex_buffer.slice(..));
                pass.set_index_buffer(mesh.index_buffer.slice(..), wgpu::IndexFormat::Uint32);
            }
            let indices = batch.index_start..batch.index_start + batch.index_count + draw.more;
            pass.draw_indexed(indices, 0, draw.ids.clone());
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn create_targets(
        device: &wgpu::Device,
        width: u32,
        height: u32,
        linear_sampler: &wgpu::Sampler,
        shadow_sampler: &wgpu::Sampler,
        shadow_view: &wgpu::TextureView,
        ibl_cube_view: &wgpu::TextureView,
        frame_uniform_buf: &wgpu::Buffer,
        ssao_uniform_buf: &wgpu::Buffer,
        taa_uniform_buf: &wgpu::Buffer,
        tonemap_uniform_buf: &wgpu::Buffer,
        point_lights_buf: &wgpu::Buffer,
        spot_lights: &SpotLights,
        point_shadows: &PointShadows,
        paint_layer: &PaintLayerGpu,
        frame_bgl: &wgpu::BindGroupLayout,
        ssao_bgl: &wgpu::BindGroupLayout,
        bloom_bgl: &wgpu::BindGroupLayout,
        taa_bgl: &wgpu::BindGroupLayout,
        tonemap_bgl: &wgpu::BindGroupLayout,
    ) -> ViewportTargets {
        let depth_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("ViewportDepth"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Depth32Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let depth_view = depth_tex.create_view(&wgpu::TextureViewDescriptor::default());
        let depth_sample = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("ViewportDepthSample"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Depth32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let depth_sample_view = depth_sample.create_view(&wgpu::TextureViewDescriptor::default());

        let half_w = (width / 2).max(1);
        let half_h = (height / 2).max(1);
        let ssao_raw_tex = create_color_tex(
            device,
            "SsaoRaw",
            half_w,
            half_h,
            wgpu::TextureFormat::Rgba8Unorm,
        );
        let ssao_blur_tex = create_color_tex(
            device,
            "SsaoBlur",
            half_w,
            half_h,
            wgpu::TextureFormat::Rgba8Unorm,
        );
        let ssao_raw_view = ssao_raw_tex.create_view(&wgpu::TextureViewDescriptor::default());
        let ssao_blur_view = ssao_blur_tex.create_view(&wgpu::TextureViewDescriptor::default());

        let ssao_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("SsaoBG"),
            layout: ssao_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: ssao_uniform_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&depth_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&ssao_blur_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(linear_sampler),
                },
            ],
        });
        let ssao_blur_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("SsaoBlurBG"),
            layout: ssao_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: ssao_uniform_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&depth_sample_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&ssao_raw_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(linear_sampler),
                },
            ],
        });

        let hdr_texture = create_color_tex(
            device,
            "HdrColor",
            width,
            height,
            wgpu::TextureFormat::Rgba16Float,
        );
        let hdr_view = hdr_texture.create_view(&wgpu::TextureViewDescriptor::default());
        let hdr_prev = create_color_tex(
            device,
            "HdrPrev",
            width,
            height,
            wgpu::TextureFormat::Rgba16Float,
        );
        let hdr_prev_view = hdr_prev.create_view(&wgpu::TextureViewDescriptor::default());
        let probe_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("LocalProbe"),
            size: wgpu::Extent3d {
                width: 64,
                height: 64,
                depth_or_array_layers: 6,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let probe_cube_view = probe_tex.create_view(&wgpu::TextureViewDescriptor {
            label: Some("LocalProbeCube"),
            dimension: Some(wgpu::TextureViewDimension::Cube),
            ..Default::default()
        });
        let probe_views = (0..6)
            .map(|face| {
                probe_tex.create_view(&wgpu::TextureViewDescriptor {
                    label: Some("LocalProbeFace"),
                    dimension: Some(wgpu::TextureViewDimension::D2),
                    base_array_layer: face,
                    array_layer_count: Some(1),
                    ..Default::default()
                })
            })
            .collect();
        let velocity_tex = create_color_tex(
            device,
            "VelocityBuffer",
            width,
            height,
            wgpu::TextureFormat::Rg16Float,
        );
        let velocity_view = velocity_tex.create_view(&wgpu::TextureViewDescriptor::default());

        let taa_hist_0 = create_color_tex(
            device,
            "TaaHistory0",
            width,
            height,
            wgpu::TextureFormat::Rgba16Float,
        );
        let taa_hist_1 = create_color_tex(
            device,
            "TaaHistory1",
            width,
            height,
            wgpu::TextureFormat::Rgba16Float,
        );
        let taa_view_0 = taa_hist_0.create_view(&wgpu::TextureViewDescriptor::default());
        let taa_view_1 = taa_hist_1.create_view(&wgpu::TextureViewDescriptor::default());
        let taa_bg_0 = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("TaaBG0"),
            layout: taa_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: taa_uniform_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&hdr_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&taa_view_1),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&depth_view),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::Sampler(linear_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(&velocity_view),
                },
            ],
        });
        let taa_bg_1 = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("TaaBG1"),
            layout: taa_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: taa_uniform_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&hdr_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&taa_view_0),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&depth_view),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::Sampler(linear_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(&velocity_view),
                },
            ],
        });

        // Bloom mip chain
        let mut mip_views = Vec::with_capacity(BLOOM_MIPS);
        let mut mip_sizes = Vec::with_capacity(BLOOM_MIPS);
        let mut mw = (width / 2).max(1);
        let mut mh = (height / 2).max(1);
        for i in 0..BLOOM_MIPS {
            let tex = create_color_tex(
                device,
                &format!("BloomMip{i}"),
                mw,
                mh,
                wgpu::TextureFormat::Rgba16Float,
            );
            mip_views.push(tex.create_view(&wgpu::TextureViewDescriptor::default()));
            mip_sizes.push((mw, mh));
            mw = (mw / 2).max(1);
            mh = (mh / 2).max(1);
        }

        let mut bloom_mips = Vec::with_capacity(BLOOM_MIPS);
        for i in 0..BLOOM_MIPS {
            let down_uniform = create_zeroed_uniform::<BloomUniforms>(device, "BloomDownU");
            let up_uniform = create_zeroed_uniform::<BloomUniforms>(device, "BloomUpU");
            let down_src = if i == 0 { &hdr_view } else { &mip_views[i - 1] };
            let up_src = if i + 1 < BLOOM_MIPS {
                &mip_views[i + 1]
            } else {
                &mip_views[i]
            };

            let down_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("BloomDownBG"),
                layout: bloom_bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: down_uniform.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(down_src),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(linear_sampler),
                    },
                ],
            });
            let up_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("BloomUpBG"),
                layout: bloom_bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: up_uniform.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(up_src),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(linear_sampler),
                    },
                ],
            });

            bloom_mips.push(BloomMip {
                view: mip_views[i].clone(),
                width: mip_sizes[i].0,
                height: mip_sizes[i].1,
                down_bind_group,
                up_bind_group,
                down_uniform,
                up_uniform,
            });
        }

        let ldr_texture = create_color_tex(
            device,
            "LdrViewportOutput",
            width,
            height,
            wgpu::TextureFormat::Rgba8Unorm,
        );
        let ldr_view = ldr_texture.create_view(&wgpu::TextureViewDescriptor::default());

        let frame_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("FrameBG"),
            layout: frame_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: frame_uniform_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: point_lights_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(shadow_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(shadow_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(&ssao_blur_view),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::Sampler(linear_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: wgpu::BindingResource::TextureView(ibl_cube_view),
                },
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: spot_lights.buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 8,
                    resource: wgpu::BindingResource::TextureView(&spot_lights.shadow_maps),
                },
                wgpu::BindGroupEntry {
                    binding: 9,
                    resource: paint_layer.uniforms.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 10,
                    resource: wgpu::BindingResource::TextureView(&paint_layer.view),
                },
                wgpu::BindGroupEntry {
                    binding: 11,
                    resource: wgpu::BindingResource::TextureView(&depth_sample_view),
                },
                wgpu::BindGroupEntry {
                    binding: 12,
                    resource: wgpu::BindingResource::TextureView(&hdr_prev_view),
                },
                wgpu::BindGroupEntry {
                    binding: 13,
                    resource: wgpu::BindingResource::TextureView(&point_shadows.shadow_maps),
                },
                wgpu::BindGroupEntry {
                    binding: 14,
                    resource: wgpu::BindingResource::TextureView(&probe_cube_view),
                },
            ],
        });
        let probe_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ProbeBG"),
            layout: frame_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: frame_uniform_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: point_lights_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(shadow_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(shadow_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(&ssao_blur_view),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::Sampler(linear_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: wgpu::BindingResource::TextureView(ibl_cube_view),
                },
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: spot_lights.buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 8,
                    resource: wgpu::BindingResource::TextureView(&spot_lights.shadow_maps),
                },
                wgpu::BindGroupEntry {
                    binding: 9,
                    resource: paint_layer.uniforms.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 10,
                    resource: wgpu::BindingResource::TextureView(&paint_layer.view),
                },
                wgpu::BindGroupEntry {
                    binding: 11,
                    resource: wgpu::BindingResource::TextureView(&depth_sample_view),
                },
                wgpu::BindGroupEntry {
                    binding: 12,
                    resource: wgpu::BindingResource::TextureView(&hdr_prev_view),
                },
                wgpu::BindGroupEntry {
                    binding: 13,
                    resource: wgpu::BindingResource::TextureView(&point_shadows.shadow_maps),
                },
                wgpu::BindGroupEntry {
                    binding: 14,
                    resource: wgpu::BindingResource::TextureView(ibl_cube_view),
                },
            ],
        });

        let tonemap_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("TonemapBG"),
            layout: tonemap_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: tonemap_uniform_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&hdr_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&bloom_mips[0].view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(linear_sampler),
                },
            ],
        });

        ViewportTargets {
            width,
            height,
            depth_tex,
            depth_view,
            depth_sample,
            depth_sample_view,
            ssao_raw_view,
            ssao_blur_view,
            ssao_bind_group,
            ssao_blur_bind_group,
            hdr_texture,
            hdr_view,
            hdr_prev,
            hdr_prev_view,
            probe_tex,
            probe_views,
            probe_cube_view,
            probe_depth_view: {
                let tex = device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("ProbeDepth"),
                    size: wgpu::Extent3d {
                        width: 64,
                        height: 64,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Depth32Float,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                    view_formats: &[],
                });
                tex.create_view(&wgpu::TextureViewDescriptor::default())
            },
            probe_velocity_view: create_color_tex(
                device,
                "ProbeVelocity",
                64,
                64,
                wgpu::TextureFormat::Rg16Float,
            )
            .create_view(&wgpu::TextureViewDescriptor::default()),
            velocity_view,
            taa_history_textures: [taa_hist_0, taa_hist_1],
            taa_history_views: [taa_view_0, taa_view_1],
            taa_bind_groups: [taa_bg_0, taa_bg_1],
            taa_output_index: 0,
            bloom_mips,
            ldr_texture,
            ldr_view,
            frame_bind_group,
            probe_bind_group,
            tonemap_bind_group,
        }
    }
}

fn create_instance_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    instances_buf: &wgpu::Buffer,
    material_textures: &MaterialTextures,
    material_sampler: &wgpu::Sampler,
    nearest_sampler: &wgpu::Sampler,
    skin_matrices_buf: &wgpu::Buffer,
    terrain_materials_buf: &wgpu::Buffer,
    ground_points_buf: &wgpu::Buffer,
) -> wgpu::BindGroup {
    let color = material_textures.view(TextureKind::Color);
    let data = material_textures.view(TextureKind::Data);
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("InstanceBG"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: instances_buf.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(&color),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::Sampler(material_sampler),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::TextureView(&data),
            },
            wgpu::BindGroupEntry {
                binding: 4,
                resource: skin_matrices_buf.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 5,
                resource: terrain_materials_buf.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 6,
                resource: wgpu::BindingResource::Sampler(nearest_sampler),
            },
            wgpu::BindGroupEntry {
                binding: 7,
                resource: ground_points_buf.as_entire_binding(),
            },
        ],
    })
}

/// The heights of a terrain and, after its last row and column, one more step
/// into the terrain that lies there.
fn heights_with_next(world: &World, t: &ad_world::TerrainComponent, model: &glam::Mat4) -> Vec<f32> {
    let n = t.resolution;
    let step = t.cell_size();
    let half = t.size_xz * 0.5;
    let next = |x: u32, z: u32| {
        let at = model.transform_point3(Vec3::new(x as f32 * step - half, 0.0, z as f32 * step - half));
        world.actors.iter().flat_map(|a| a.components.iter().map(move |c| (a, c))).find_map(|(a, c)| {
            let ComponentKind::Terrain(other) = &c.kind else { return None };
            let to = a.component_world_matrix(c);
            let local = to.inverse().transform_point3(at);
            let reach = other.size_xz * 0.5;
            if std::ptr::eq(other, t) || local.x.abs() > reach || local.z.abs() > reach {
                return None;
            }
            let cell = other.cell_size();
            let (gx, gz) = (((local.x + reach) / cell).round() as u32, ((local.z + reach) / cell).round() as u32);
            let y = to.transform_point3(Vec3::new(0.0, other.height_at_grid(gx, gz), 0.0)).y;
            Some(y - model.w_axis.y)
        })
    };
    let mut out = Vec::with_capacity(((n + 1) * (n + 1)) as usize);
    for z in 0..=n {
        for x in 0..=n {
            let here = t.height_at_grid(x, z);
            out.push(if x == n || z == n { next(x, z).unwrap_or(here) } else { here });
        }
    }
    out
}

/// Stretches a unit cube from one point to the next.
fn strand_piece(from: Vec3, to: Vec3, width: f32) -> glam::Mat4 {
    let along = to - from;
    let length = along.length().max(1e-4);
    let turn = glam::Quat::from_rotation_arc(Vec3::Y, along / length);
    // A little longer, so that no gap opens at the bends.
    let size = Vec3::new(width, length + width * 0.6, width);
    glam::Mat4::from_scale_rotation_translation(size, turn, (from + to) * 0.5)
}

fn shape_slot(shape: MeshShape) -> usize {
    match shape {
        MeshShape::Cube => 0,
        MeshShape::Sphere => 1,
        MeshShape::Plane => 2,
        MeshShape::Cylinder => 3,
        MeshShape::Torus => 4,
    }
}

fn create_zeroed_uniform<T: bytemuck::Pod + bytemuck::Zeroable>(
    device: &wgpu::Device,
    label: &str,
) -> wgpu::Buffer {
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some(label),
        contents: bytemuck::bytes_of(&T::zeroed()),
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
    })
}

fn create_color_tex(
    device: &wgpu::Device,
    label: &str,
    width: u32,
    height: u32,
    format: wgpu::TextureFormat,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

fn storage_entry(
    binding: u32,
    visibility: wgpu::ShaderStages,
    read_only: bool,
) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only },
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

fn uniform_entry(binding: u32, visibility: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

fn tex_2d_entry(binding: u32, visibility: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

fn sampler_entry(binding: u32, visibility: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
        count: None,
    }
}

#[allow(clippy::too_many_arguments)]
fn create_fullscreen_pipeline(
    device: &wgpu::Device,
    label: &str,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    fs_entry: &str,
    format: wgpu::TextureFormat,
    depth_stencil: Option<wgpu::DepthStencilState>,
    blend: Option<wgpu::BlendState>,
) -> wgpu::RenderPipeline {
    create_fullscreen_pipeline_with(device, label, layout, shader, fs_entry, format, depth_stencil, blend, &[])
}

#[allow(clippy::too_many_arguments)]
fn create_fullscreen_pipeline_with(
    device: &wgpu::Device,
    label: &str,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    fs_entry: &str,
    format: wgpu::TextureFormat,
    depth_stencil: Option<wgpu::DepthStencilState>,
    blend: Option<wgpu::BlendState>,
    constants: &[(&str, f64)],
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some(fs_entry),
            compilation_options: wgpu::PipelineCompilationOptions { constants, ..Default::default() },
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(blend.unwrap_or(wgpu::BlendState::REPLACE)),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

fn extra_maps(textures: &mut MaterialTextures, material: &ad_world::PbrMaterial) -> [f32; 4] {
    let mut layer = |path: &Option<String>, kind: TextureKind| {
        path.as_deref()
            .and_then(|path| textures.layer(path, kind))
            .map(|layer| layer as f32)
            .unwrap_or(-1.0)
    };
    [
        layer(&material.ao_texture, TextureKind::Data),
        layer(&material.height_texture, TextureKind::Data),
        layer(&material.emissive_texture, TextureKind::Color),
        layer(&material.roughness_texture, TextureKind::Data),
    ]
}

fn uv_fit_of(textures: &MaterialTextures, path: Option<&str>) -> [f32; 2] {
    path.map(|path| textures.uv_fit(path, TextureKind::Color))
        .unwrap_or([1.0, 1.0])
}

fn crisp_maps(
    textures: &MaterialTextures,
    forced: bool,
    color: Option<&str>,
    normal: Option<&str>,
    mr: Option<&str>,
) -> f32 {
    if forced
        || color.is_some_and(|path| textures.is_pixel_art(path, TextureKind::Color))
        || normal.is_some_and(|path| textures.is_pixel_art(path, TextureKind::Data))
        || mr.is_some_and(|path| textures.is_pixel_art(path, TextureKind::Data))
    {
        1.0
    } else {
        0.0
    }
}

/// Halton low-discrepancy sequence in [0, 1) for TAA sub-pixel jitter.
fn halton(mut index: u32, base: u32) -> f32 {
    let mut f = 1.0_f32;
    let mut r = 0.0_f32;
    let base_f = base as f32;
    while index > 0 {
        f /= base_f;
        r += f * (index % base) as f32;
        index /= base;
    }
    r
}

/// The middle (x, z) and the squared radius of a circle around boot prints, each `reach` wide.
fn circle_around(prints: &[[f32; 5]], reach: f32) -> [f32; 3] {
    let at = |p: &[f32; 5]| glam::Vec2::new(p[0], p[2]);
    let low = prints.iter().map(at).fold(glam::Vec2::INFINITY, glam::Vec2::min);
    let high = prints.iter().map(at).fold(glam::Vec2::NEG_INFINITY, glam::Vec2::max);
    let middle = (low + high) * 0.5;
    let far = prints.iter().map(|p| at(p).distance(middle)).fold(0.0, f32::max) + reach + 0.01;
    [middle.x, middle.y, far * far]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_moving_sun_never_costs_a_whole_sky_at_once() {
        let mut bake = SkyBake::default();
        let mut sky = Sky::default();
        assert_eq!(bake.next(&sky, 30), 0..30);
        assert!(bake.next(&sky, 30).is_empty());
        let mut drawn = 0;
        for i in 0..200 {
            sky[0][0] = i as f32 * 0.0003;
            let now = bake.next(&sky, 30).len();
            assert!(now <= SkyBake::PIECES);
            drawn += now;
        }
        assert!((120..=210).contains(&drawn), "{drawn}");
        // Night falls by a command.
        sky[0][1] = -1.0;
        assert_eq!(bake.next(&sky, 30), 0..30);
    }


    #[test]
    fn frustum_culling_accepts_front_and_rejects_behind() {
        let proj = directx::perspective(60.0_f32.to_radians(), 16.0 / 9.0, 0.1, 200.0);
        let view = rh_view::look_at_mat4(Vec3::new(0.0, 0.0, 10.0), Vec3::ZERO, Vec3::Y);
        let planes = frustum_planes(proj * view);

        assert!(sphere_visible(&planes, Vec3::ZERO, 1.0));
        assert!(!sphere_visible(&planes, Vec3::new(0.0, 0.0, 20.0), 1.0));
    }

    #[test]
    fn halton_sequence_matches_expected() {
        assert!((halton(1, 2) - 0.5).abs() < 1e-6);
        assert!((halton(1, 3) - (1.0 / 3.0)).abs() < 1e-6);
    }
}
