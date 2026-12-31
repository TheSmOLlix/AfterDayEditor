//! What stands around the camera, for reflections: a small cube of pictures of which every frame
//! draws one side.

use ad_core::Vec3;
use glam::camera::rh::{proj::directx, view as rh_view};
use glam::{Mat4, Vec4};

use crate::cull::{frustum_planes, sphere_visible, View};
use crate::renderer::HDR_FORMAT;

/// Pixels along the edge of a side.
pub const SIZE: u32 = 64;
/// Down to a single pixel.
const MIPS: u32 = SIZE.ilog2() + 1;
/// What is farther away is as good as sky.
const REACH: f32 = 400.0;

/// The side that a frame draws.
pub struct Side {
    pub index: usize,
    pub direction: Vec3,
    pub view_proj: Mat4,
    from: Vec3,
    planes: [Vec4; 6],
}

impl Side {
    pub fn of_frame(frame: u32, from: Vec3, near: f32, far: f32) -> Self {
        // With these, a side only has to be turned upside down to fit into the cube.
        const SIDES: [(Vec3, Vec3); 6] = [
            (Vec3::X, Vec3::NEG_Y),
            (Vec3::NEG_X, Vec3::NEG_Y),
            (Vec3::Y, Vec3::Z),
            (Vec3::NEG_Y, Vec3::NEG_Z),
            (Vec3::Z, Vec3::NEG_Y),
            (Vec3::NEG_Z, Vec3::NEG_Y),
        ];
        let index = frame as usize % 6;
        let (direction, up) = SIDES[index];
        let proj = directx::perspective(std::f32::consts::FRAC_PI_2, 1.0, near, far.min(REACH).max(near + 1.0));
        let view_proj = proj * rh_view::look_to_mat4(from, direction, up);
        Self { index, direction, view_proj, from, planes: frustum_planes(view_proj) }
    }

    /// Smaller things do not fill a pixel.
    const LEAST: f32 = 1.0 / SIZE as f32;

    pub fn sees(&self, center: Vec3, radius: f32) -> bool {
        radius >= Self::LEAST * self.from.distance(center) && sphere_visible(&self.planes, center, radius)
    }

    pub fn view(&self) -> View {
        View::Camera { planes: self.planes, from: self.from, least: Self::LEAST }
    }
}

pub struct Probe {
    /// A side is drawn here first.
    pub color: wgpu::TextureView,
    pub velocity: wgpu::TextureView,
    pub depth: wgpu::TextureView,
    /// The finished pictures of all sides.
    pub cube: wgpu::TextureView,
    /// A side has a camera of its own. Written into those of the picture it would be drawn with
    /// whatever is written last.
    pub uniforms: wgpu::Buffer,
    face: wgpu::RenderPipeline,
    halve: wgpu::RenderPipeline,
    /// For every side and size: where it is drawn, and from what.
    steps: Vec<Vec<(wgpu::TextureView, wgpu::BindGroup)>>,
}

impl Probe {
    pub fn new(device: &wgpu::Device, uniforms_size: u64) -> Self {
        let texture = |label, layers, mips, format, more| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width: SIZE, height: SIZE, depth_or_array_layers: layers },
                mip_level_count: mips,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | more,
                view_formats: &[],
            })
        };
        let read = wgpu::TextureUsages::TEXTURE_BINDING;
        let none = wgpu::TextureUsages::empty();
        let color = texture("ProbeSide", 1, 1, HDR_FORMAT, read).create_view(&Default::default());
        let velocity = texture("ProbeVelocity", 1, 1, wgpu::TextureFormat::Rg16Float, none);
        let depth = texture("ProbeDepth", 1, 1, wgpu::TextureFormat::Depth32Float, none);
        let cube = texture("ProbeCube", 6, MIPS, HDR_FORMAT, read);

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("ProbeShader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../../../assets/shaders/probe.wgsl").into()),
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ProbeStepBGL"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("ProbeStepLayout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |entry| {
            crate::renderer::create_fullscreen_pipeline(device, "ProbeStep", &pipeline_layout, &shader, entry, HDR_FORMAT, None, None)
        };
        let steps = (0..6)
            .map(|side| {
                let level = |mip| {
                    cube.create_view(&wgpu::TextureViewDescriptor {
                        dimension: Some(wgpu::TextureViewDimension::D2),
                        base_array_layer: side,
                        array_layer_count: Some(1),
                        base_mip_level: mip,
                        mip_level_count: Some(1),
                        ..Default::default()
                    })
                };
                (0..MIPS)
                    .map(|mip| {
                        let from = if mip == 0 { color.clone() } else { level(mip - 1) };
                        let from = device.create_bind_group(&wgpu::BindGroupDescriptor {
                            label: Some("ProbeStepBG"),
                            layout: &layout,
                            entries: &[
                                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&from) },
                                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&sampler) },
                            ],
                        });
                        (level(mip), from)
                    })
                    .collect()
            })
            .collect();
        Self {
            velocity: velocity.create_view(&Default::default()),
            depth: depth.create_view(&Default::default()),
            cube: cube.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::Cube),
                ..Default::default()
            }),
            uniforms: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("ProbeUniforms"),
                size: uniforms_size,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            face: pipeline("fs_face"),
            halve: pipeline("fs_halve"),
            steps,
            color,
        }
    }

    /// Brings the side that was just drawn into the cube, in all sizes.
    pub fn keep(&self, encoder: &mut wgpu::CommandEncoder, side: &Side) {
        for (mip, (to, from)) in self.steps[side.index].iter().enumerate() {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("ProbeStepPass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: to,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(if mip == 0 { &self.face } else { &self.halve });
            pass.set_bind_group(0, from, &[]);
            pass.draw(0..3, 0..1);
        }
    }
}
