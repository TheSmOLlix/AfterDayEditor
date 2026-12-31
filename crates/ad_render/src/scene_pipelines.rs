//! The pipelines that draw the models, the ground and the sky behind them, each with only the parts
//! of `pbr.wgsl` that it needs.

use crate::debug;
use crate::gpu_types::{InstanceData, Vertex};

/// What the pictures of a frame need of the shaders.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Needs {
    /// How things moved is drawn too. Only the smoothing over frames reads it.
    pub motion: bool,
    /// `classic` light without spots, paint, probes or anything read from the screen.
    pub lean: bool,
    /// What a tester wants to see instead.
    pub view: debug::View,
    /// Only the edges of the triangles.
    pub wire: bool,
}

impl Needs {
    pub fn constants(self) -> [(&'static str, f64); 3] {
        [("MOTION", self.motion.into()), ("LEAN", self.lean.into()), ("VIEW", f64::from(self.view as u32))]
    }

    /// The formats of a pass: the light, and the motion if it is wanted.
    pub fn targets(
        self,
        blend: Option<wgpu::BlendState>,
        write_motion: bool,
    ) -> Vec<Option<wgpu::ColorTargetState>> {
        let sum = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        };
        let blend = if self.view.counts() { Some(wgpu::BlendState { color: sum, alpha: sum }) } else { blend };
        let mut targets = vec![Some(wgpu::ColorTargetState {
            format: wgpu::TextureFormat::Rgba16Float,
            blend,
            write_mask: wgpu::ColorWrites::ALL,
        })];
        if self.motion {
            targets.push(Some(wgpu::ColorTargetState {
                format: wgpu::TextureFormat::Rg16Float,
                blend: None,
                write_mask: if write_motion { wgpu::ColorWrites::ALL } else { wgpu::ColorWrites::empty() },
            }));
        }
        targets
    }

    /// Behind what is already drawn nothing shows.
    pub fn depth(self, write: bool) -> wgpu::DepthStencilState {
        let all = self.view == debug::View::Layers;
        wgpu::DepthStencilState {
            format: wgpu::TextureFormat::Depth32Float,
            depth_write_enabled: Some(write && !all),
            depth_compare: Some(if all { wgpu::CompareFunction::Always } else { wgpu::CompareFunction::LessEqual }),
            stencil: Default::default(),
            bias: Default::default(),
        }
    }
}

/// `SURFACE` in `pbr.wgsl`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Surface {
    Any = 0,
    Plain = 1,
    Ground = 2,
}

impl Surface {
    /// What a model with this material needs.
    pub fn of(i: &InstanceData) -> Self {
        let ground = i.texture_params[3] <= -1.5;
        let coat = i.coat_sss_params[0] > 0.0 || i.coat_sss_params[2] > 0.0 || i.surface_params[2] > 0.0;
        let pattern = i.surface_params[3].round() != 0.0 || i.subsurface_color[3] > 0.0;
        let relief = i.texture_params2[1] >= 0.0 && i.filter_params[3] > 0.0001;
        match (ground, coat || pattern || relief) {
            (true, _) => Self::Ground,
            (false, true) => Self::Any,
            (false, false) => Self::Plain,
        }
    }
}

pub struct ScenePipelines {
    /// By `Surface`.
    solid: [wgpu::RenderPipeline; 3],
    pub glass: wgpu::RenderPipeline,
    pub sky: wgpu::RenderPipeline,
}

/// What the pipelines are made of.
pub struct SceneShaders {
    pub models: wgpu::ShaderModule,
    pub models_layout: wgpu::PipelineLayout,
    pub sky: wgpu::ShaderModule,
    pub sky_layout: wgpu::PipelineLayout,
}

impl ScenePipelines {
    pub fn new(device: &wgpu::Device, shaders: &SceneShaders, needs: Needs) -> Self {
        let models = |surface: Surface, glass: bool| {
            let mut constants = needs.constants().to_vec();
            constants.push(("SURFACE", f64::from(surface as u32)));
            constants.push(("WIRE", needs.wire.into()));
            let compilation_options =
                wgpu::PipelineCompilationOptions { constants: &constants, ..Default::default() };
            let blend = if glass { wgpu::BlendState::ALPHA_BLENDING } else { wgpu::BlendState::REPLACE };
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(if glass { "GlassPipeline" } else { "PbrPipeline" }),
                layout: Some(&shaders.models_layout),
                vertex: wgpu::VertexState {
                    module: &shaders.models,
                    entry_point: Some("vs_main"),
                    compilation_options: compilation_options.clone(),
                    buffers: &[Some(Vertex::desc()), Some(Vertex::instance_id_desc())],
                },
                primitive: wgpu::PrimitiveState {
                    cull_mode: glass.then_some(wgpu::Face::Back),
                    polygon_mode: if needs.wire { wgpu::PolygonMode::Line } else { wgpu::PolygonMode::Fill },
                    ..Default::default()
                },
                depth_stencil: Some(needs.depth(!glass)),
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shaders.models,
                    entry_point: Some("fs_main"),
                    compilation_options,
                    targets: &needs.targets(Some(blend), !glass),
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        Self {
            solid: [Surface::Any, Surface::Plain, Surface::Ground].map(|s| models(s, false)),
            glass: models(Surface::Any, true),
            sky: device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("SkyInScenePipeline"),
                layout: Some(&shaders.sky_layout),
                vertex: wgpu::VertexState {
                    module: &shaders.sky,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: Default::default(),
                depth_stencil: Some(needs.depth(false)),
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shaders.sky,
                    entry_point: Some("fs_main"),
                    compilation_options: Default::default(),
                    targets: &needs.targets(None, false),
                }),
                multiview_mask: None,
                cache: None,
            }),
        }
    }

    pub fn solid(&self, surface: Surface) -> &wgpu::RenderPipeline {
        &self.solid[surface as usize]
    }
}
