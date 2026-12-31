//! Checks the pixelated look: square blocks of one colour and a limited number of shades.

use ad_core::{Quat, Vec3};
use ad_render::{AfterDayRenderer, CameraView};
use ad_world::World;

const SIZE: u32 = 256;

/// The open sky at sunrise, a smooth gradient, as RGBA bytes.
fn sky(style: impl Fn(&mut ad_world::PostProcessSettings)) -> Option<Vec<[u8; 4]>> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = pollster::block_on(instance.request_adapter(&Default::default())).ok()?;
    let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).ok()?;
    let mut world = World::new("Sky");
    style(&mut world.environment.post_process);
    let mut renderer = AfterDayRenderer::new(&device, SIZE, SIZE);
    let camera = CameraView {
        position: Vec3::new(0.0, 2.0, 0.0),
        rotation: Quat::from_rotation_x(0.6),
        fov_deg: 70.0,
        near_plane: 0.1,
        far_plane: 50.0,
    };
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: u64::from(SIZE * SIZE * 4),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    renderer.render_world(&queue, &mut encoder, &world, &camera, 0.0);
    encoder.copy_texture_to_buffer(
        renderer.output_view().texture().as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(SIZE * 4),
                rows_per_image: None,
            },
        },
        wgpu::Extent3d {
            width: SIZE,
            height: SIZE,
            depth_or_array_layers: 1,
        },
    );
    queue.submit([encoder.finish()]);
    buffer.slice(..).map_async(wgpu::MapMode::Read, |r| r.unwrap());
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    let bytes = buffer.slice(..).get_mapped_range().unwrap().to_vec();
    Some(bytes.chunks_exact(4).map(|p| [p[0], p[1], p[2], p[3]]).collect())
}

fn colours(picture: &[[u8; 4]]) -> usize {
    picture.iter().collect::<std::collections::HashSet<_>>().len()
}

#[test]
fn pixels_are_square_blocks_with_few_shades() {
    let Some(plain) = sky(|_| {}) else {
        eprintln!("no GPU, skipped");
        return;
    };
    // 64 rows on 256 lines give blocks of 4 x 4.
    let retro = sky(|post| {
        post.pixel_rows = 64;
        post.color_levels = 8;
        post.dithering = 1.0;
        post.lens_distortion = 0.2;
        post.film_grain = 0.1;
    })
    .unwrap();
    for (i, pixel) in retro.iter().enumerate() {
        let (x, y) = (i as u32 % SIZE, i as u32 / SIZE);
        let corner = (y / 4 * 4) * SIZE + x / 4 * 4;
        assert_eq!(*pixel, retro[corner as usize], "block broken at {x}, {y}");
        for channel in &pixel[..3] {
            let shade = f32::from(*channel) / 255.0 * 7.0;
            assert!((shade - shade.round()).abs() < 0.03, "shade {channel}");
        }
    }
    assert!(colours(&retro) > 8, "the picture is empty");
    assert!(colours(&plain) > 4 * colours(&retro));
}
