//! Renders a lamp above a floor and checks where its light and shadow land.

use ad_core::{Quat, Transform, Vec3};
use ad_render::{AfterDayRenderer, CameraView};
use ad_world::{Actor, ComponentKind, MeshShape, SpotLightComponent, StaticMeshComponent, World};

const SIZE: u32 = 512;
const CAMERA_HEIGHT: f32 = 9.0;
const FOV_DEG: f32 = 60.0;

fn block(world: &mut World, center: Vec3, size: Vec3) {
    let mut actor = Actor::new("Block", "AStaticMeshActor")
        .with_transform(Transform::from_pos_rot_scale(center, Vec3::ZERO, size));
    actor.add_component(
        "Mesh",
        ComponentKind::StaticMesh(StaticMeshComponent {
            shape: MeshShape::Cube,
            ..Default::default()
        }),
    );
    world.spawn_actor(actor);
}

/// A lamp 4 m above the floor with a 30 degree cone, and a small board halfway down at x = 0.5.
/// The cone reaches x = 2.3 on the floor and the board's shadow covers x = 0.5 to 1.5.
fn lamp_world(cast_shadows: bool) -> World {
    let mut world = World::new("SpotTest");
    world.environment.atmosphere.sun_elevation_deg = -30.0;
    world.environment.atmosphere.sky_intensity = 0.0;
    world.environment.height_fog.enabled = false;
    let post = &mut world.environment.post_process;
    post.bloom_enabled = false;
    post.ssao_enabled = false;
    post.taa_enabled = false;
    post.film_grain = 0.0;
    post.vignette_intensity = 0.0;
    post.chromatic_aberration = 0.0;

    block(&mut world, Vec3::new(0.0, -0.5, 0.0), Vec3::new(20.0, 1.0, 20.0));
    block(&mut world, Vec3::new(0.5, 2.0, 0.0), Vec3::new(0.5, 0.05, 0.5));
    let mut lamp = Actor::new("Lamp", "ASpotLight").with_transform(Transform::from_pos_rot_scale(
        Vec3::new(0.0, 4.0, 0.0),
        Vec3::new(-90.0, 0.0, 0.0),
        Vec3::ONE,
    ));
    lamp.add_component(
        "SpotLight",
        ComponentKind::SpotLight(SpotLightComponent {
            intensity: 60.0,
            radius: 12.0,
            inner_angle_deg: 25.0,
            outer_angle_deg: 30.0,
            cast_shadows,
            ..Default::default()
        }),
    );
    world.spawn_actor(lamp);
    world
}

/// Brightness (0-255) of floor points on the X axis, seen from straight above.
fn floor_brightness(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    world: &World,
    xs: &[f32],
) -> Vec<f32> {
    let mut renderer = AfterDayRenderer::new(device, SIZE, SIZE);
    let camera = CameraView {
        position: Vec3::new(0.0, CAMERA_HEIGHT, 0.0),
        rotation: Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2),
        fov_deg: FOV_DEG,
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
    renderer.render_world(queue, &mut encoder, world, &camera, 0.0);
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
    buffer
        .slice(..)
        .map_async(wgpu::MapMode::Read, |r| r.unwrap());
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    let pixels = buffer.slice(..).get_mapped_range().unwrap();

    let half_width = CAMERA_HEIGHT * (FOV_DEG.to_radians() * 0.5).tan();
    xs.iter()
        .map(|x| {
            let center = ((x / half_width * 0.5 + 0.5) * SIZE as f32) as u32;
            // Average a small patch, because shadow edges are dithered.
            let mut sum = 0.0;
            for y in SIZE / 2 - 2..SIZE / 2 + 2 {
                for x in center - 2..center + 2 {
                    sum += f32::from(pixels[((y * SIZE + x) * 4) as usize]);
                }
            }
            sum / 16.0
        })
        .collect()
}

#[test]
fn spot_light_has_a_cone_and_casts_shadows() {
    let instance = wgpu::Instance::default();
    let Ok(adapter) =
        pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))
    else {
        eprintln!("Skipping: no wgpu adapter");
        return;
    };
    let (device, queue) =
        pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).unwrap();

    // Lit floor, the same distance behind the board, and outside the cone.
    let points = [-1.2, 1.2, 3.5];
    let with = floor_brightness(&device, &queue, &lamp_world(true), &points);
    let without = floor_brightness(&device, &queue, &lamp_world(false), &points);
    println!("lit/behind board/outside: {with:?}, without shadows: {without:?}");

    assert!(with[0] > 60.0, "lit floor is too dark: {with:?}");
    assert!(with[1] < with[0] * 0.2, "no shadow behind the board: {with:?}");
    assert!(with[2] < with[0] * 0.2, "light leaks out of the cone: {with:?}");
    assert!(
        (without[1] - without[0]).abs() < without[0] * 0.1,
        "shadow although it is turned off: {without:?}"
    );
    assert!(
        (with[0] - without[0]).abs() < without[0] * 0.03,
        "flat lit floor shadows itself: {with:?} vs {without:?}"
    );
}
