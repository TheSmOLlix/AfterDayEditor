//! Spot lights (flashlights, lamps) and their shadow maps.

use ad_core::{Quat, Vec3};
use ad_world::SpotLightComponent;
use glam::camera::rh::{proj::directx, view as rh_view};
use glam::Mat4;

use crate::gpu_types::{GpuSpotLight, PassUniforms};

pub const MAX_SPOT_LIGHTS: usize = 16;
/// Lights that can cast shadows at the same time. The ones nearest to the camera win.
pub const MAX_SPOT_SHADOWS: usize = 4;
const SHADOW_SIZE: u32 = 2048;
const NEAR_PLANE: f32 = 0.05;
/// Widest usable half-angle: a flat shadow map cannot cover a full half-sphere.
const MAX_HALF_ANGLE_DEG: f32 = 80.0;

/// A spot light placed in the world.
pub struct PlacedSpot<'a> {
    pub position: Vec3,
    pub rotation: Quat,
    pub light: &'a SpotLightComponent,
}

/// The spot lights of one frame, in the form the shaders read.
#[derive(Default)]
pub struct SpotFrame {
    pub lights: Vec<GpuSpotLight>,
    /// View-projection of every shadow map in use.
    pub shadow_views: Vec<Mat4>,
}

impl SpotFrame {
    pub fn new(mut spots: Vec<PlacedSpot>, camera_position: Vec3) -> Self {
        spots.sort_by(|a, b| {
            let a = a.position.distance_squared(camera_position);
            let b = b.position.distance_squared(camera_position);
            a.total_cmp(&b)
        });
        spots.truncate(MAX_SPOT_LIGHTS);

        let mut frame = Self::default();
        for PlacedSpot {
            position,
            rotation,
            light,
        } in spots
        {
            let outer = light.outer_angle_deg.clamp(1.0, MAX_HALF_ANGLE_DEG);
            let inner = light.inner_angle_deg.clamp(0.0, outer - 0.5);
            let range = light.radius.max(NEAR_PLANE * 2.0);
            let forward = (rotation * Vec3::NEG_Z).normalize_or(Vec3::NEG_Z);
            // One degree of margin keeps soft shadow edges inside the map.
            let fov = (2.0 * outer + 1.0).to_radians();
            let view_proj = directx::perspective(fov, 1.0, NEAR_PLANE, range)
                * rh_view::look_to_mat4(position, forward, rotation * Vec3::Y);

            let shadow_layer = if light.cast_shadows && frame.shadow_views.len() < MAX_SPOT_SHADOWS
            {
                frame.shadow_views.push(view_proj);
                (frame.shadow_views.len() - 1) as f32
            } else {
                -1.0
            };
            frame.lights.push(GpuSpotLight {
                pos_range: position.extend(range).to_array(),
                dir_cos_outer: forward.extend(outer.to_radians().cos()).to_array(),
                radiance_falloff: [
                    light.color.r * light.intensity,
                    light.color.g * light.intensity,
                    light.color.b * light.intensity,
                    light.half_distance.max(0.01).powi(-2),
                ],
                cone_shadow: [
                    inner.to_radians().cos(),
                    shadow_layer,
                    2.0 * (fov * 0.5).tan(),
                    NEAR_PLANE,
                ],
                view_proj: view_proj.to_cols_array_2d(),
            });
        }
        frame
    }
}

/// GPU resources shared by all spot lights.
pub struct SpotLights {
    pub buffer: wgpu::Buffer,
    pub shadow_maps: wgpu::TextureView,
    layers: Vec<ShadowLayer>,
}

struct ShadowLayer {
    view: wgpu::TextureView,
    uniforms: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
}

impl SpotLights {
    pub fn new(device: &wgpu::Device, pass_layout: &wgpu::BindGroupLayout) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("SpotShadowMaps"),
            size: wgpu::Extent3d {
                width: SHADOW_SIZE,
                height: SHADOW_SIZE,
                depth_or_array_layers: MAX_SPOT_SHADOWS as u32,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Depth32Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let layers = (0..MAX_SPOT_SHADOWS as u32)
            .map(|layer| {
                let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("SpotShadowPassUniforms"),
                    size: std::mem::size_of::<PassUniforms>() as u64,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                ShadowLayer {
                    view: texture.create_view(&wgpu::TextureViewDescriptor {
                        label: Some("SpotShadowLayerView"),
                        dimension: Some(wgpu::TextureViewDimension::D2),
                        base_array_layer: layer,
                        array_layer_count: Some(1),
                        ..Default::default()
                    }),
                    bind_group: device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("SpotShadowPassBG"),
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
            buffer: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("SpotLightsStorage"),
                size: (std::mem::size_of::<GpuSpotLight>() * MAX_SPOT_LIGHTS) as u64,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            shadow_maps: texture.create_view(&wgpu::TextureViewDescriptor {
                label: Some("SpotShadowMapsView"),
                dimension: Some(wgpu::TextureViewDimension::D2Array),
                ..Default::default()
            }),
            layers,
        }
    }

    pub fn upload(&self, queue: &wgpu::Queue, frame: &SpotFrame, time_sec: f32) {
        if !frame.lights.is_empty() {
            queue.write_buffer(&self.buffer, 0, bytemuck::cast_slice(&frame.lights));
        }
        for (layer, view_proj) in self.layers.iter().zip(&frame.shadow_views) {
            let uniforms = PassUniforms {
                view_proj: view_proj.to_cols_array_2d(),
                params: [time_sec, 0.0, 0.0, 0.0],
            };
            queue.write_buffer(&layer.uniforms, 0, bytemuck::bytes_of(&uniforms));
        }
    }

    /// Starts the depth pass of shadow map `index`. The caller sets the pipeline and draws.
    pub fn begin_shadow_pass<'e>(
        &self,
        encoder: &'e mut wgpu::CommandEncoder,
        index: usize,
        timer: Option<&crate::gpu_timer::GpuTimer>,
    ) -> wgpu::RenderPass<'e> {
        let layer = &self.layers[index];
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("SpotShadowPass"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &layer.view,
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
        pass.set_bind_group(0, &layer.bind_group, &[]);
        pass
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn placed(light: &SpotLightComponent, x: f32) -> PlacedSpot<'_> {
        PlacedSpot {
            position: Vec3::new(x, 0.0, 0.0),
            rotation: Quat::IDENTITY,
            light,
        }
    }

    #[test]
    fn nearest_lights_get_the_shadow_maps() {
        let light = SpotLightComponent::default();
        let spots = (0..20).rev().map(|x| placed(&light, x as f32)).collect();
        let frame = SpotFrame::new(spots, Vec3::ZERO);
        assert_eq!(frame.lights.len(), MAX_SPOT_LIGHTS);
        assert_eq!(frame.shadow_views.len(), MAX_SPOT_SHADOWS);
        for (i, light) in frame.lights.iter().enumerate() {
            assert_eq!(light.pos_range[0], i as f32);
            let expected = if i < MAX_SPOT_SHADOWS { i as f32 } else { -1.0 };
            assert_eq!(light.cone_shadow[1], expected);
        }
    }

    #[test]
    fn lights_without_shadows_do_not_take_a_map() {
        let plain = SpotLightComponent {
            cast_shadows: false,
            ..Default::default()
        };
        let frame = SpotFrame::new(vec![placed(&plain, 0.0)], Vec3::ZERO);
        assert_eq!(frame.lights[0].cone_shadow[1], -1.0);
        assert!(frame.shadow_views.is_empty());
    }

    #[test]
    fn shadow_map_covers_the_whole_cone() {
        let light = SpotLightComponent {
            outer_angle_deg: 35.0,
            radius: 20.0,
            ..Default::default()
        };
        let frame = SpotFrame::new(vec![placed(&light, 0.0)], Vec3::ZERO);
        let project = |p: Vec3| frame.shadow_views[0].project_point3(p);
        let ahead = project(Vec3::new(0.0, 0.0, -5.0));
        assert!(ahead.truncate().length() < 1e-4 && ahead.z > 0.0 && ahead.z < 1.0);
        let edge = project(Vec3::new(5.0 * 35.0_f32.to_radians().tan(), 0.0, -5.0));
        assert!(edge.x > 0.9 && edge.x < 1.0, "cone edge at {edge}");
    }
}
