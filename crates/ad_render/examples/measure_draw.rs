//! How long the processor needs to say what is to be drawn in a big scene. The graphics card's
//! own time is not part of it.
//!
//!     cargo run --release -p ad_render --example measure_draw

use std::time::Instant;

use ad_core::{Color, Quat, Transform, Vec3};
use ad_render::{AfterDayRenderer, CameraView};
use ad_world::{Actor, ComponentKind, MeshShape, PbrMaterial, StaticMeshComponent, World};

fn main() {
    let instance = wgpu::Instance::default();
    let adapter = pollster::block_on(instance.request_adapter(&Default::default())).expect("no graphics card");
    let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).unwrap();
    for (count, towards) in [(0, 0.0), (1000, 0.0), (10_000, 0.0), (10_000, 180.0)] {
        let mut world = World::new("Many");
        for i in 0..count {
            let place = Vec3::new((i % 100) as f32 * 2.0 - 100.0, 0.0, -(i as f32 / 100.0).floor() * 2.0);
            let mut actor = Actor::new(format!("Thing {i}"), "AActor").with_transform(Transform::from_position(place));
            let shape = [MeshShape::Cube, MeshShape::Sphere, MeshShape::Cylinder][i % 3];
            let material = PbrMaterial { base_color: Color::rgb((i % 7) as f32 / 7.0, 0.5, 0.5), ..Default::default() };
            actor.add_component("Mesh", ComponentKind::StaticMesh(StaticMeshComponent { shape, material, ..Default::default() }));
            world.spawn_actor(actor);
        }
        let mut renderer = AfterDayRenderer::new(&device, 64, 64);
        let camera = CameraView {
            position: Vec3::new(0.0, 6.0, 5.0),
            rotation: Quat::from_rotation_y(f32::to_radians(towards)),
            fov_deg: 60.0,
            near_plane: 0.1,
            far_plane: 1000.0,
        };
        let mut times: Vec<f64> = (0..24)
            .map(|frame| {
                let start = Instant::now();
                let mut encoder = device.create_command_encoder(&Default::default());
                renderer.render_world(&queue, &mut encoder, &world, &camera, frame as f32 / 60.0);
                let took = start.elapsed().as_secs_f64() * 1e3;
                queue.submit([encoder.finish()]);
                let _ = device.poll(wgpu::PollType::wait_indefinitely());
                took
            })
            .collect();
        times.sort_by(f64::total_cmp);
        println!("{count:6} things, turned {towards:3} degrees: {:6.2} ms", times[12]);
    }
}
