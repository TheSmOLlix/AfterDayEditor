//! Cube shadow maps for the nearest point lights.

use ad_core::Vec3;
use glam::camera::rh::{proj::directx, view as rh_view};

use crate::gpu_types::PassUniforms;

pub const MAX_POINT_SHADOWS: usize = 2;
pub const POINT_SHADOW_FACES: usize = MAX_POINT_SHADOWS * 6;
const SHADOW_SIZE: u32 = 512;
const NEAR_PLANE: f32 = 0.08;

const FACE_DIRS: [(Vec3, Vec3); 6] = [
    (Vec3::X, Vec3::NEG_Y),
    (Vec3::NEG_X, Vec3::NEG_Y),
    (Vec3::Y, Vec3::Z),
    (Vec3::NEG_Y, Vec3::NEG_Z),
    (Vec3::Z, Vec3::NEG_Y),
    (Vec3::NEG_Z, Vec3::NEG_Y),
];

pub struct PointShadowCaster {
    pub position: Vec3,
    pub radius: f32,
}

pub struct PointShadows {
    pub shadow_maps: wgpu::TextureView,
    layers: Vec<ShadowLayer>,
}

struct ShadowLayer {
    view: wgpu::TextureView,
    uniforms: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
}

impl PointShadows {
    pub fn new(device: &wgpu::Device, pass_layout: &wgpu::BindGroupLayout) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("PointShadowMaps"),
            size: wgpu::Extent3d {
                width: SHADOW_SIZE,
                height: SHADOW_SIZE,
                depth_or_array_layers: POINT_SHADOW_FACES as u32,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Depth32Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let layers = (0..POINT_SHADOW_FACES as u32)
            .map(|layer| {
                let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("PointShadowPassUniforms"),
                    size: std::mem::size_of::<PassUniforms>() as u64,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                ShadowLayer {
                    view: texture.create_view(&wgpu::TextureViewDescriptor {
                        label: Some("PointShadowLayerView"),
                        dimension: Some(wgpu::TextureViewDimension::D2),
                        base_array_layer: layer,
                        array_layer_count: Some(1),
                        ..Default::default()
                    }),
                    bind_group: device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("PointShadowPassBG"),
                        layout: pass_layout,
                        entries: &[wgpu::BindGroupEntry {
                            binding: 0,
                            resource: uniforms.as_entire_binding(),
                        }],
                    }),
                    uniforms,
                }
            })
            .collect();
        Self {
            shadow_maps: texture.create_view(&wgpu::TextureViewDescriptor {
                label: Some("PointShadowMapsView"),
                dimension: Some(wgpu::TextureViewDimension::D2Array),
                ..Default::default()
            }),
            layers,
        }
    }

    /// Picks the nearest shadow-casting lights and writes their face matrices, which it returns.
    pub fn upload(
        &self,
        queue: &wgpu::Queue,
        casters: &[PointShadowCaster],
        time_sec: f32,
    ) -> Vec<glam::Mat4> {
        let mut views = Vec::new();
        for (slot, caster) in casters.iter().take(MAX_POINT_SHADOWS).enumerate() {
            let range = caster.radius.max(NEAR_PLANE * 4.0);
            let proj = directx::perspective(std::f32::consts::FRAC_PI_2, 1.0, NEAR_PLANE, range);
            for (face, (dir, up)) in FACE_DIRS.iter().enumerate() {
                let view = rh_view::look_to_mat4(caster.position, *dir, *up);
                views.push(proj * view);
                let uniforms = PassUniforms {
                    view_proj: (proj * view).to_cols_array_2d(),
                    params: [time_sec, 0.0, 0.0, 0.0],
                };
                let layer = slot * 6 + face;
                queue.write_buffer(&self.layers[layer].uniforms, 0, bytemuck::bytes_of(&uniforms));
            }
        }
        views
    }

    pub fn begin_shadow_pass<'e>(
        &self,
        encoder: &'e mut wgpu::CommandEncoder,
        layer: usize,
        timer: Option<&crate::gpu_timer::GpuTimer>,
    ) -> wgpu::RenderPass<'e> {
        let face = &self.layers[layer];
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("PointShadowPass"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &face.view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: timer.and_then(|t| t.pass("Cienie lamp")),
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_bind_group(0, &face.bind_group, &[]);
        pass
    }
}
