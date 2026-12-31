use bytemuck::{Pod, Zeroable};

pub const DEFAULT_JOINTS: [u32; 4] = [0; 4];
pub const DEFAULT_WEIGHTS: [f32; 4] = [1.0, 0.0, 0.0, 0.0];

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct Vertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
    pub tangent: [f32; 4],
    pub joints: [u32; 4],
    pub weights: [f32; 4],
}

impl Vertex {
    pub fn desc() -> wgpu::VertexBufferLayout<'static> {
        wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<Vertex>() as wgpu::BufferAddress,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &[
                wgpu::VertexAttribute {
                    offset: 0,
                    shader_location: 0,
                    format: wgpu::VertexFormat::Float32x3,
                },
                wgpu::VertexAttribute {
                    offset: 12,
                    shader_location: 1,
                    format: wgpu::VertexFormat::Float32x3,
                },
                wgpu::VertexAttribute {
                    offset: 24,
                    shader_location: 2,
                    format: wgpu::VertexFormat::Float32x2,
                },
                wgpu::VertexAttribute {
                    offset: 32,
                    shader_location: 3,
                    format: wgpu::VertexFormat::Float32x4,
                },
                wgpu::VertexAttribute {
                    offset: 48,
                    shader_location: 5,
                    format: wgpu::VertexFormat::Uint32x4,
                },
                wgpu::VertexAttribute {
                    offset: 64,
                    shader_location: 6,
                    format: wgpu::VertexFormat::Float32x4,
                },
            ],
        }
    }

    pub fn instance_id_desc() -> wgpu::VertexBufferLayout<'static> {
        wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<u32>() as wgpu::BufferAddress,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &[wgpu::VertexAttribute {
                offset: 0,
                shader_location: 4,
                format: wgpu::VertexFormat::Uint32,
            }],
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct PassUniforms {
    pub view_proj: [[f32; 4]; 4],
    pub params: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct FrameUniforms {
    pub view_proj: [[f32; 4]; 4],
    pub inv_view_proj: [[f32; 4]; 4],
    pub unjittered_view_proj: [[f32; 4]; 4],
    pub prev_view_proj: [[f32; 4]; 4],
    pub sun_view_proj: [[[f32; 4]; 4]; 3],
    pub cascade_splits: [f32; 4],
    pub camera_forward: [f32; 4],
    pub camera_pos_time: [f32; 4],
    pub sun_dir_intensity: [f32; 4],
    pub sun_color_bias: [f32; 4],
    pub sky_zenith_intensity: [f32; 4],
    pub sky_horizon_rayleigh: [f32; 4],
    pub sky_ground_mie: [f32; 4],
    pub fog_color_density: [f32; 4],
    pub fog_sun_falloff: [f32; 4],
    pub fog_params: [f32; 4],
    pub misc_params: [f32; 4],
    pub screen_params: [f32; 4],
    pub spot_params: [f32; 4],
    pub classic: ClassicUniforms,
}

/// `ad_world::ClassicLight` for the shaders.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct ClassicUniforms {
    /// x=1 if it rules, y=ambient, z=aerial perspective, w=density of the haze
    pub params: [f32; 4],
    /// rgb, w=anisotropy
    pub haze: [f32; 4],
    /// xyz, w=density
    pub mist_center: [f32; 4],
    /// xyz=half the size, w=falloff
    pub mist_half: [f32; 4],
    /// rgb, w=edge
    pub mist_color: [f32; 4],
    /// rgb, w=how much of the sky lights the haze
    pub mist_glow: [f32; 4],
    /// xyz=center, w=how much
    pub snow: [f32; 4],
}

impl ClassicUniforms {
    pub fn of(light: Option<&ad_world::ClassicLight>) -> Self {
        let Some(l) = light else { return Self::zeroed() };
        let rgb = |c: ad_core::Color, w: f32| {
            let c = c.to_linear();
            [c.r, c.g, c.b, w]
        };
        Self {
            params: [1.0, l.ambient, l.aerial_perspective, l.haze_density],
            haze: rgb(l.haze_color, l.haze_anisotropy),
            mist_center: l.mist_center.extend(l.mist_density).to_array(),
            mist_half: l.mist_half.extend(l.mist_falloff).to_array(),
            mist_color: rgb(l.mist_color, l.mist_edge),
            mist_glow: rgb(l.mist_glow, l.haze_ambient),
            snow: l.snow_center.extend(l.snow).to_array(),
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct GpuPointLight {
    pub pos_radius: [f32; 4],
    pub color_intensity: [f32; 4],
    /// x = first cube-face layer, or -1 when this light casts no shadow.
    pub shadow_params: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct GpuSpotLight {
    pub pos_range: [f32; 4],
    pub dir_cos_outer: [f32; 4],
    pub radiance_falloff: [f32; 4],
    pub cone_shadow: [f32; 4],
    pub view_proj: [[f32; 4]; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct InstanceData {
    pub model: [[f32; 4]; 4],
    pub prev_model: [[f32; 4]; 4],
    pub normal_matrix: [[f32; 4]; 4],
    pub base_color: [f32; 4],
    pub material_params: [f32; 4],
    pub coat_sss_params: [f32; 4],
    pub subsurface_color: [f32; 4],
    pub emissive_color: [f32; 4],
    pub texture_params: [f32; 4],
    pub surface_params: [f32; 4],
    /// x = 1 when the colour/normal maps should stay crisp (nearest sampling).
    pub filter_params: [f32; 4],
    /// x=ao, y=height, z=emissive, w=roughness texture layers, -1=none.
    pub texture_params2: [f32; 4],
    /// A coat of the colour of water: direction x, z, how far it reaches that way, and 1 if there is one.
    pub veil: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct SsaoUniforms {
    pub inv_proj: [[f32; 4]; 4],
    pub proj: [[f32; 4]; 4],
    pub screen_params: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct BloomUniforms {
    pub texel_size_threshold: [f32; 4],
    pub params: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct TonemapUniforms {
    pub color_params: [f32; 4],
    pub effect_params: [f32; 4],
    pub misc: [f32; 4],
    pub style: [f32; 4],
    pub edges: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct TaaUniforms {
    pub inv_view_proj: [[f32; 4]; 4],
    pub prev_view_proj: [[f32; 4]; 4],
    pub params: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct IblBakeUniforms {
    pub sun_dir_intensity: [f32; 4],
    pub sun_color: [f32; 4],
    pub sky_zenith_intensity: [f32; 4],
    pub sky_horizon_rayleigh: [f32; 4],
    pub sky_ground_mie: [f32; 4],
    pub face_roughness: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct GpuTerrainMaterial {
    pub layer_colors: [[f32; 4]; 8],
    pub layer_params: [[f32; 4]; 8],
    pub layer_normal_tex: [f32; 4],
    pub slope_params: [f32; 4],
    /// First ground point (-1 for none), points in a row, step, unused.
    pub ground: [f32; 4],
    /// World position of the first point.
    pub ground_origin: [f32; 4],
}
