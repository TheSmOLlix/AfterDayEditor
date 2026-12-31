//! What is out of the picture still belongs to it: as a reflection and by its shadow.

use ad_core::{Color, Quat, Transform, Vec3};
use ad_render::{AfterDayRenderer, CameraView};
use ad_world::{Actor, ComponentKind, MeshShape, PbrMaterial, StaticMeshComponent, World};

const SIZE: u32 = 256;

fn device() -> Option<(wgpu::Device, wgpu::Queue)> {
    let adapter = pollster::block_on(wgpu::Instance::default().request_adapter(&Default::default())).ok()?;
    pollster::block_on(adapter.request_device(&Default::default())).ok()
}

fn add(world: &mut World, shape: MeshShape, at: Vec3, size: Vec3, color: Color, metallic: f32, roughness: f32) {
    let mut actor = Actor::new("Thing", "AActor").with_transform(Transform::from_pos_rot_scale(at, Vec3::ZERO, size));
    let material = PbrMaterial { base_color: color, metallic, roughness, ..Default::default() };
    actor.add_component("Mesh", ComponentKind::StaticMesh(StaticMeshComponent { shape, material, ..Default::default() }));
    world.spawn_actor(actor);
}

/// The picture after some frames, as red, green and blue of a place.
fn picture(
    (device, queue): &(wgpu::Device, wgpu::Queue),
    world: &World,
    camera: &CameraView,
    no_culling: bool,
) -> impl Fn(u32, u32) -> Vec3 {
    let mut renderer = AfterDayRenderer::new(device, SIZE, SIZE);
    renderer.debug.no_culling = no_culling;
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: (SIZE * SIZE * 4).into(),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    for frame in 0..8 {
        let mut encoder = device.create_command_encoder(&Default::default());
        renderer.render_world(queue, &mut encoder, world, camera, frame as f32 / 60.0);
        encoder.copy_texture_to_buffer(
            renderer.output_view().texture().as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(SIZE * 4), rows_per_image: None },
            },
            wgpu::Extent3d { width: SIZE, height: SIZE, depth_or_array_layers: 1 },
        );
        queue.submit([encoder.finish()]);
    }
    buffer.slice(..).map_async(wgpu::MapMode::Read, |r| r.unwrap());
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    let pixels = buffer.slice(..).get_mapped_range().unwrap().to_vec();
    if let Ok(folder) = std::env::var("AD_TEST_PICTURES") {
        let name = format!("{folder}/{}_{no_culling}.png", world.name);
        image::save_buffer(name, &pixels, SIZE, SIZE, image::ColorType::Rgba8).unwrap();
    }
    move |x, y| {
        let at = ((y * SIZE + x) * 4) as usize;
        Vec3::new(pixels[at].into(), pixels[at + 1].into(), pixels[at + 2].into())
    }
}

fn plain(world: &mut World) {
    world.environment.height_fog.enabled = false;
    let post = &mut world.environment.post_process;
    post.bloom_enabled = false;
    post.taa_enabled = false;
    post.volumetrics = false;
    post.film_grain = 0.0;
    post.vignette_intensity = 0.0;
    post.chromatic_aberration = 0.0;
}

#[test]
fn a_mirror_ball_shows_the_walls_where_they_stand() {
    let Some(gpu) = device() else {
        eprintln!("Skipping: no wgpu adapter");
        return;
    };
    let mut world = World::new("Mirror");
    plain(&mut world);
    world.environment.post_process.ssr_enabled = false;
    let wall = |world: &mut World, at, size, color| add(world, MeshShape::Cube, at, size, color, 0.0, 0.9);
    // None of them is in the picture: left, right, behind the camera.
    wall(&mut world, Vec3::new(-6.0, 0.0, 0.0), Vec3::new(0.5, 12.0, 14.0), Color::rgb(0.0, 0.9, 0.0));
    wall(&mut world, Vec3::new(6.0, 0.0, 0.0), Vec3::new(0.5, 12.0, 14.0), Color::rgb(0.0, 0.0, 0.9));
    wall(&mut world, Vec3::new(0.0, 0.0, 8.0), Vec3::new(12.0, 12.0, 0.5), Color::rgb(0.9, 0.0, 0.0));
    add(&mut world, MeshShape::Sphere, Vec3::ZERO, Vec3::splat(2.0), Color::rgb(0.95, 0.95, 0.95), 1.0, 0.05);
    let camera = CameraView {
        position: Vec3::new(0.0, 0.0, 3.0),
        rotation: Quat::IDENTITY,
        fov_deg: 45.0,
        near_plane: 0.1,
        far_plane: 100.0,
    };
    let at = picture(&gpu, &world, &camera, false);
    let (left, middle, right) = (at(60, 128), at(128, 128), at(196, 128));
    assert!(middle.x > 1.3 * middle.y && middle.x > 1.3 * middle.z, "red behind the camera: {middle}");
    assert!(left.y > 1.2 * left.x && left.y > 1.05 * left.z, "green on the left: {left}");
    assert!(right.z > 1.3 * right.x && right.z > 1.3 * right.y, "blue on the right: {right}");
    // Nothing stands above it, so the sky is there and not a black hole.
    let above = at(128, 40);
    assert!(above.max_element() > 60.0, "the sky above: {above}");
}

#[test]
fn shadows_from_outside_the_picture_stay() {
    let Some(gpu) = device() else {
        eprintln!("Skipping: no wgpu adapter");
        return;
    };
    let mut world = World::new("Shadows");
    plain(&mut world);
    world.environment.atmosphere.sun_elevation_deg = 12.0;
    let grey = Color::rgb(0.6, 0.6, 0.6);
    add(&mut world, MeshShape::Cube, Vec3::new(0.0, -0.5, 0.0), Vec3::new(400.0, 1.0, 400.0), grey, 0.0, 0.9);
    // Poles all around, most of them behind the camera or beside it.
    for x in -8..=8 {
        for z in -8..=8 {
            let place = Vec3::new(x as f32 * 7.0 + 2.0, 3.0, z as f32 * 7.0 + 2.0);
            add(&mut world, MeshShape::Cube, place, Vec3::new(0.8, 6.0, 0.8), grey, 0.0, 0.9);
        }
    }
    let mut shadows = 0;
    for azimuth in [20.0, 140.0, 260.0] {
        world.environment.atmosphere.sun_azimuth_deg = azimuth;
        let camera = CameraView {
            position: Vec3::new(0.0, 5.0, 0.0),
            rotation: Quat::from_rotation_x(-0.5),
            fov_deg: 60.0,
            near_plane: 0.1,
            far_plane: 600.0,
        };
        let some = picture(&gpu, &world, &camera, false);
        let all = picture(&gpu, &world, &camera, true);
        for (x, y) in (0..SIZE).flat_map(|y| (0..SIZE).map(move |x| (x, y))) {
            let (a, b) = (some(x, y), all(x, y));
            assert!((a - b).abs().max_element() < 12.0, "sun {azimuth}, at {x}, {y}: {a} instead of {b}");
            shadows += u32::from(b.x < 0.8 * b.z);
        }
    }
    // What the sun does not reach is lit by the blue sky alone.
    assert!(shadows > 20_000, "only {shadows} spots in the shade");
}
