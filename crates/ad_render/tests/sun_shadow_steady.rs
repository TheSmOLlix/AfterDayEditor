//! The sun goes on a little in every picture. The shadows have to go with it softly, also far
//! from the middle of the world, and not tremble.

use ad_core::{Quat, Transform, Vec3};
use ad_render::{AfterDayRenderer, CameraView};
use ad_world::{Actor, ComponentKind, MeshShape, StaticMeshComponent, World};

const SIZE: u32 = 256;

fn block(world: &mut World, center: Vec3, size: Vec3) {
    let mut actor = Actor::new("Block", "AStaticMeshActor").with_transform(Transform::from_pos_rot_scale(center, Vec3::ZERO, size));
    actor.add_component(
        "Mesh",
        ComponentKind::StaticMesh(StaticMeshComponent {
            shape: MeshShape::Cube,
            ..Default::default()
        }),
    );
    world.spawn_actor(actor);
}

#[test]
fn shadows_do_not_tremble_as_the_sun_goes_on() {
    let instance = wgpu::Instance::default();
    let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else {
        eprintln!("Skipping: no wgpu adapter");
        return;
    };
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).unwrap();

    let here = Vec3::new(-720.0, 0.0, 410.0);
    let mut world = World::new("Sun");
    world.environment.height_fog.enabled = false;
    let post = &mut world.environment.post_process;
    post.bloom_enabled = false;
    post.ssao_enabled = false;
    post.taa_enabled = false;
    post.contact_shadows = false;
    post.volumetrics = false;
    post.film_grain = 0.0;
    block(&mut world, here - Vec3::Y * 0.5, Vec3::new(80.0, 1.0, 80.0));
    for i in 0..6 {
        block(&mut world, here + Vec3::new(i as f32 * 3.0 - 7.0, 1.5, -6.0 - i as f32 * 2.0), Vec3::new(0.4, 3.0, 0.4));
    }
    let camera = CameraView {
        position: here + Vec3::new(0.0, 9.0, 6.0),
        rotation: Quat::from_rotation_x(-0.6),
        fov_deg: 60.0,
        near_plane: 0.25,
        far_plane: 1200.0,
    };
    let mut renderer = AfterDayRenderer::new(&device, SIZE, SIZE);
    let mut pictures: Vec<Vec<f32>> = Vec::new();
    for i in 0..24 {
        world.environment.atmosphere.sun_elevation_deg = 40.0;
        // A quarter of a degree in a second.
        world.environment.atmosphere.sun_azimuth_deg = 30.0 + i as f32 * 0.25 / 60.0;
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(SIZE * 4 * SIZE),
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
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        let pixels = buffer.slice(..).get_mapped_range().unwrap();
        pictures.push(pixels.chunks(4).map(|p| f32::from(p[1])).collect());
    }
    let change = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(a, b)| (a - b).abs()).sum::<f32>();
    // The first ones still fill what is kept from picture to picture.
    let pictures = &pictures[3..];
    let way: f32 = pictures.windows(2).map(|w| change(&w[0], &w[1])).sum();
    let straight = change(&pictures[0], pictures.last().unwrap());
    println!("changed {way:.0} on the way, {straight:.0} from first to last");
    assert!(straight > 50.0, "nothing moved");
    assert!(way < straight * 2.1, "the shadows tremble: {way} of change for {straight}");
}
