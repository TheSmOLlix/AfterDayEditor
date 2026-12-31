//! A dark board, turned a little, before the bright sky: its edge must not be a staircase where
//! `smooth_edges` is on, and what is no edge must stay as it is.

use ad_core::{Color, Quat, Transform, Vec3};
use ad_render::{AfterDayRenderer, CameraView};
use ad_world::{Actor, ComponentKind, MeshShape, PbrMaterial, StaticMeshComponent, World};

const SIZE: u32 = 256;

fn picture(device: &wgpu::Device, queue: &wgpu::Queue, smooth: bool) -> Vec<f32> {
    let mut world = World::new("Edges");
    world.environment.height_fog.enabled = false;
    let post = &mut world.environment.post_process;
    post.bloom_enabled = false;
    post.ssao_enabled = false;
    post.taa_enabled = false;
    post.smooth_edges = smooth;
    post.film_grain = 0.0;
    post.vignette_intensity = 0.0;
    post.chromatic_aberration = 0.0;
    let mut board = Actor::new("Board", "AStaticMeshActor").with_transform(Transform::from_pos_rot_scale(
        Vec3::new(0.0, 0.0, -6.0),
        Vec3::new(0.0, 0.0, 12.0),
        Vec3::new(3.0, 3.0, 0.1),
    ));
    board.add_component(
        "Mesh",
        ComponentKind::StaticMesh(StaticMeshComponent {
            shape: MeshShape::Cube,
            material: PbrMaterial {
                base_color: Color::rgb(0.02, 0.02, 0.02),
                ..Default::default()
            },
            ..Default::default()
        }),
    );
    world.spawn_actor(board);

    let mut renderer = AfterDayRenderer::new(device, SIZE, SIZE);
    let camera = CameraView {
        position: Vec3::ZERO,
        rotation: Quat::IDENTITY,
        fov_deg: 60.0,
        near_plane: 0.1,
        far_plane: 50.0,
    };
    let bytes_per_row = SIZE * 4;
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: u64::from(bytes_per_row * SIZE),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    renderer.render_world(queue, &mut encoder, &world, &camera, 0.0);
    encoder.copy_texture_to_buffer(
        renderer.output_view().texture().as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(bytes_per_row),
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
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    let pixels = buffer.slice(..).get_mapped_range().unwrap();
    pixels.chunks(4).map(|p| (f32::from(p[0]) + f32::from(p[1]) + f32::from(p[2])) / 3.0).collect()
}

#[test]
fn a_slanted_edge_is_no_staircase() {
    let instance = wgpu::Instance::default();
    let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else {
        eprintln!("Skipping: no wgpu adapter");
        return;
    };
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).unwrap();
    let hard = picture(&device, &queue, false);
    let soft = picture(&device, &queue, true);

    // Row by row across the left edge of the board: shades between the board and the sky.
    let between = |p: &[f32]| {
        (100..156)
            .filter(|y| {
                let row = &p[y * SIZE as usize..(y + 1) * SIZE as usize];
                let (sky, board) = (row[20], row[128]);
                row[30..110].iter().any(|v| {
                    let k = (v - sky) / (board - sky);
                    (0.15..0.85).contains(&k)
                })
            })
            .count()
    };
    let (before, after) = (between(&hard), between(&soft));
    let middle = (SIZE / 2 * SIZE + SIZE / 2) as usize;
    println!("rows with a shade between: {before} -> {after} of 56; board {} -> {}", hard[middle], soft[middle]);
    assert!((hard[middle] - hard[(SIZE / 2 * SIZE + 20) as usize]).abs() > 20.0, "nothing to see");
    assert!(after >= before + 20, "{before} -> {after}");
    assert!((hard[middle] - soft[middle]).abs() < 1.0, "a plain surface changed");
}
