//! Shows the level's paint layer (dirt, snow, blood) on every floor at its height.

use ad_world::{PaintLayerComponent, World, MAX_PAINT_CELLS};
use bytemuck::{Pod, Zeroable};

#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Pod, Zeroable)]
struct PaintUniforms {
    /// x, z = corner; y = height of the floor; w = cells per metre.
    corner: [f32; 4],
    /// x, y = number of cells; z = roughness; w = 1 if there is a layer.
    size: [f32; 4],
    color: [f32; 4],
    /// rgb times strength.
    glow: [f32; 4],
}

pub struct PaintLayerGpu {
    pub uniforms: wgpu::Buffer,
    /// Red is the paint, green the water left by wiping.
    texture: wgpu::Texture,
    pub view: wgpu::TextureView,
    shown: Option<(uuid::Uuid, u64)>,
    pub present: bool,
}

impl PaintLayerGpu {
    pub fn new(device: &wgpu::Device) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("PaintLayer"),
            size: wgpu::Extent3d {
                width: MAX_PAINT_CELLS,
                height: MAX_PAINT_CELLS,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rg8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        Self {
            uniforms: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("PaintUniforms"),
                size: std::mem::size_of::<PaintUniforms>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            view: texture.create_view(&Default::default()),
            texture,
            shown: None,
            present: false,
        }
    }

    pub fn upload(&mut self, queue: &wgpu::Queue, world: &World) {
        let layer = world.actors.iter().filter(|a| a.enabled).find_map(|actor| {
            actor.components.iter().find_map(|c| match &c.kind {
                ad_world::ComponentKind::PaintLayer(layer) if c.active => {
                    Some((c.id.0, actor.root_transform.position, layer))
                }
                _ => None,
            })
        });
        self.present = layer.is_some();
        let mut uniforms = PaintUniforms::default();
        if let Some((id, corner, layer)) = layer {
            let glow = |channel: f32| channel * layer.glow;
            uniforms = PaintUniforms {
                corner: [corner.x, corner.y, corner.z, 1.0 / layer.cell.max(0.01)],
                size: [
                    layer.cells_x.min(MAX_PAINT_CELLS) as f32,
                    layer.cells_z.min(MAX_PAINT_CELLS) as f32,
                    layer.roughness,
                    1.0,
                ],
                color: layer.color.to_array(),
                glow: [
                    glow(layer.glow_color.r),
                    glow(layer.glow_color.g),
                    glow(layer.glow_color.b),
                    0.0,
                ],
            };
            if self.shown != Some((id, layer.runtime.revision)) {
                self.shown = Some((id, layer.runtime.revision));
                self.write(queue, layer);
            }
        }
        queue.write_buffer(&self.uniforms, 0, bytemuck::bytes_of(&uniforms));
    }

    fn write(&self, queue: &wgpu::Queue, layer: &PaintLayerComponent) {
        let start;
        let paint = if layer.runtime.paint.len() == layer.cells() {
            &layer.runtime.paint
        } else {
            // Not playing: show the level as it will start.
            start = layer.starting_paint();
            &start
        };
        let wet = layer.runtime.wet.iter().copied().chain(std::iter::repeat(0.0));
        let texels: Vec<u8> = paint
            .iter()
            .zip(wet)
            .flat_map(|(paint, wet)| [*paint, (wet * 255.0) as u8])
            .collect();
        let (width, height) = (
            layer.cells_x.min(MAX_PAINT_CELLS),
            layer.cells_z.min(MAX_PAINT_CELLS),
        );
        if texels.is_empty() {
            return;
        }
        queue.write_texture(
            self.texture.as_image_copy(),
            &texels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * 2),
                rows_per_image: None,
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
    }
}
