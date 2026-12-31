//! A lamp in the middle of a room. Every wall is lit, except behind the one post that stands in
//! its way, whichever of the six sides that is.

use ad_core::{Quat, Transform, Vec3};
use ad_render::debug::{Options, View};
use ad_render::{AfterDayRenderer, CameraView};
use ad_world::{Actor, ComponentKind, MeshShape, PointLightComponent, StaticMeshComponent, World};

const SIZE: u32 = 128;
const ROOM: f32 = 4.0;

fn block(world: &mut World, center: Vec3, size: Vec3) {
    let mut actor =
        Actor::new("Block", "AStaticMeshActor").with_transform(Transform::from_pos_rot_scale(center, Vec3::ZERO, size));
    actor.add_component("Mesh", ComponentKind::StaticMesh(StaticMeshComponent { shape: MeshShape::Cube, ..Default::default() }));
    world.spawn_actor(actor);
}

#[test]
fn a_lamp_throws_shadows_away_from_itself() {
    let instance = wgpu::Instance::default();
    let Ok(adapter) = pollster::block_on(instance.request_adapter(&Default::default())) else {
        eprintln!("Skipping: no wgpu adapter");
        return;
    };
    let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).unwrap();
    let mut renderer = AfterDayRenderer::new(&device, SIZE, SIZE);
    renderer.debug = Options { view: View::Lamps, ..Default::default() };
    for forward in [Vec3::X, -Vec3::X, Vec3::Y, -Vec3::Y, Vec3::Z, -Vec3::Z] {
        let up = if forward.y.abs() > 0.5 { Vec3::Z } else { Vec3::Y };
        let right = forward.cross(up);
        let mut world = World::new("Room");
        world.environment.height_fog.enabled = false;
        let post = &mut world.environment.post_process;
        (post.bloom_enabled, post.ssao_enabled, post.taa_enabled) = (false, false, false);
        (post.contact_shadows, post.volumetrics, post.film_grain, post.vignette_intensity) = (false, false, 0.0, 0.0);
        block(&mut world, forward * (ROOM + 0.5), Vec3::splat(2.0 * ROOM) * (Vec3::ONE - forward.abs()) + forward.abs());
        // Between the lamp and the upper right part of the wall.
        block(&mut world, forward * 2.0 + (up + right) * 0.8, Vec3::splat(0.5));
        let mut lamp = Actor::new("Lamp", "APointLight");
        lamp.add_component(
            "Light",
            ComponentKind::PointLight(PointLightComponent { radius: 20.0, intensity: 60.0, ..Default::default() }),
        );
        world.spawn_actor(lamp);
        // From the lower left, so that the post does not cover its shadow.
        let place = forward * 1.0 - (up + right) * 1.5;
        let camera = CameraView {
            position: place,
            rotation: Quat::from_mat3(&glam::Mat3::from_cols(right, up, -forward)),
            fov_deg: 120.0,
            near_plane: 0.1,
            far_plane: 50.0,
        };
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(SIZE * 4 * SIZE),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        renderer.render_world(&queue, &mut encoder, &world, &camera, 0.0);
        let texture = renderer.output_view().texture();
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(SIZE * 4), rows_per_image: None },
            },
            texture.size(),
        );
        queue.submit([encoder.finish()]);
        buffer.slice(..).map_async(wgpu::MapMode::Read, |r| r.unwrap());
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        let pixels = buffer.slice(..).get_mapped_range().unwrap();
        // How bright the wall is, so far to the right and up from its middle.
        let wall = |x: f32, y: f32| {
            let scale = 0.5 * SIZE as f32 / (ROOM - 1.0) / 60f32.to_radians().tan();
            let column = SIZE as f32 * 0.5 + (x + 1.5) * scale;
            let row = SIZE as f32 * 0.5 - (y + 1.5) * scale;
            pixels[(row as usize * SIZE as usize + column as usize) * 4 + 1]
        };
        let lit = [(0.0, 0.0), (-1.6, 1.6), (1.6, -1.6), (-1.6, -1.6), (0.0, 1.6), (-2.4, 0.0)].map(|(x, y)| wall(x, y));
        let shade = wall(1.6, 1.6);
        println!("{forward}: lit {lit:?}, behind the post {shade}");
        assert!(lit.iter().all(|v| *v > 60), "{forward}: the wall is dark: {lit:?}");
        assert!(shade < 20, "{forward}: no shadow: {shade} beside {lit:?}");
    }
}
