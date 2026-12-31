//! Every view and filter for testers draws something of its own, on both kinds of renderer.
//! `cargo test -p ad_render --features debug_views --test debug_views`; with PICTURES=folder the
//! pictures are kept.
#![cfg(feature = "debug_views")]

use ad_core::{Color, Quat, Transform, Vec3};
use ad_render::debug::{Filter, Options, View, Wire};
use ad_render::gpu_timer::GpuTimer;
use ad_render::{AfterDayRenderer, CameraView};
use ad_world::{
    Actor, ComponentKind, MeshShape, OceanComponent, PbrMaterial, SurfacePattern, PointLightComponent, StaticMeshComponent, World,
};

const SIZE: u32 = 128;

fn model(world: &mut World, shape: MeshShape, at: Vec3, size: Vec3, material: PbrMaterial) {
    let mut actor = Actor::new("Model", "AStaticMeshActor")
        .with_transform(Transform::from_pos_rot_scale(at, Vec3::ZERO, size));
    actor.add_component(
        "Mesh",
        ComponentKind::StaticMesh(StaticMeshComponent { shape, material, ..Default::default() }),
    );
    world.spawn_actor(actor);
}

fn scene() -> World {
    let mut world = World::new("Views");
    world.environment.post_process.film_grain = 0.0;
    world.environment.post_process.taa_enabled = false;
    world.environment.height_fog.density = 0.03;
    let paint = |r, g, b| PbrMaterial { base_color: Color::rgb(r, g, b), ..Default::default() };
    model(&mut world, MeshShape::Cube, Vec3::new(0.0, -0.5, 0.0), Vec3::new(12.0, 1.0, 12.0), paint(0.3, 0.6, 0.2));
    let metal = PbrMaterial { surface_pattern: SurfacePattern::ConcreteNoise, detail_strength: 1.0, detail_scale: 4.0, metallic: 1.0, roughness: 0.2, ..paint(0.9, 0.7, 0.3) };
    model(&mut world, MeshShape::Sphere, Vec3::new(-1.5, 1.0, 0.0), Vec3::splat(2.0), metal);
    let lamp = PbrMaterial { emissive_color: Color::rgb(1.0, 0.4, 0.1), emissive_strength: 3.0, ao: 0.5, ..paint(0.5, 0.1, 0.1) };
    model(&mut world, MeshShape::Cube, Vec3::new(1.8, 1.0, 0.5), Vec3::new(1.0, 2.0, 1.0), lamp);
    let mut light = Actor::new("Lamp", "APointLight").with_transform(Transform::from_pos_rot_scale(
        Vec3::new(0.5, 2.0, 2.0),
        Vec3::ZERO,
        Vec3::ONE,
    ));
    light.add_component("Light", ComponentKind::PointLight(PointLightComponent { radius: 6.0, ..Default::default() }));
    world.spawn_actor(light);
    let mut sea = Actor::new("Sea", "AOcean")
        .with_transform(Transform::from_pos_rot_scale(Vec3::new(0.0, -0.8, 0.0), Vec3::ZERO, Vec3::ONE));
    sea.add_component("Ocean", ComponentKind::Ocean(OceanComponent::default()));
    world.spawn_actor(sea);
    world
}

struct Studio {
    device: wgpu::Device,
    queue: wgpu::Queue,
    renderer: AfterDayRenderer,
    world: World,
    /// The camera steps aside in every picture, so that there is motion.
    step: f32,
}

impl Studio {
    fn new(mobile: bool) -> Option<Self> {
        let instance = wgpu::Instance::default();
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).ok()?;
        let wanted = wgpu::Features::TIMESTAMP_QUERY | wgpu::Features::POLYGON_MODE_LINE;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_features: adapter.features() & wanted,
            ..Default::default()
        }))
        .unwrap();
        let mut renderer = AfterDayRenderer::new(&device, SIZE, SIZE);
        renderer.mobile = mobile;
        renderer.timer = GpuTimer::new(&device, &queue);
        Some(Self { device, queue, renderer, world: scene(), step: 0.0 })
    }

    fn picture(&mut self, name: &str, options: Options) -> Vec<u8> {
        self.renderer.debug = options;
        self.step = 0.05 - self.step;
        let camera = CameraView {
            position: Vec3::new(self.step, 3.0, 8.0),
            rotation: Quat::from_rotation_x(-0.25),
            fov_deg: 60.0,
            near_plane: 0.25,
            far_plane: 400.0,
        };
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(SIZE * 4 * SIZE),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        self.renderer.render_world(&self.queue, &mut encoder, &self.world, &camera, 0.0);
        self.renderer.end_frame(&mut encoder);
        let texture = self.renderer.output_view().texture();
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(SIZE * 4), rows_per_image: None },
            },
            texture.size(),
        );
        self.queue.submit([encoder.finish()]);
        buffer.slice(..).map_async(wgpu::MapMode::Read, |r| r.unwrap());
        let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
        let pixels = buffer.slice(..).get_mapped_range().unwrap().to_vec();
        if let Some(folder) = std::env::var_os("PICTURES") {
            let kind = if self.renderer.mobile { "m" } else { "d" };
            let file = std::path::Path::new(&folder).join(format!("{kind}_{name}.png"));
            image::save_buffer(file, &pixels, SIZE, SIZE, image::ColorType::Rgba8).unwrap();
        }
        pixels
    }
}

fn differs(a: &[u8], b: &[u8]) -> f32 {
    a.iter().zip(b).map(|(a, b)| f32::from(a.abs_diff(*b))).sum::<f32>() / a.len() as f32
}

fn all_views(mobile: bool) {
    let Some(mut studio) = Studio::new(mobile) else {
        eprintln!("Skipping: no wgpu adapter");
        return;
    };
    let mut pictures = Vec::new();
    for view in View::ALL {
        let options = Options { view: *view, watch: true, ..Default::default() };
        // The second one knows where everything was.
        studio.picture("first", options);
        let name = format!("{:02}_{view:?}", *view as u32);
        pictures.push((name.clone(), studio.picture(&name, options)));
    }
    for filter in &Filter::ALL[3..] {
        let name = format!("filter_{filter:?}");
        pictures.push((name.clone(), studio.picture(&name, Options { filter: *filter, ..Default::default() })));
    }
    let mut same = Vec::new();
    for (i, (name, picture)) in pictures.iter().enumerate() {
        let darkest = picture.chunks(4).map(|p| p[..3].iter().map(|v| *v as u32).sum::<u32>()).min().unwrap();
        let brightest = picture.chunks(4).map(|p| p[..3].iter().map(|v| *v as u32).sum::<u32>()).max().unwrap();
        assert!(brightest > darkest + 20, "{name} shows nothing");
        for (other, before) in &pictures[..i] {
            if differs(picture, before) < 0.05 {
                same.push(format!("{name} looks like {other}"));
            }
        }
    }
    assert!(same.is_empty(), "{same:#?}");
    let seen = &studio.renderer.seen;
    assert!(seen.passes.is_empty(), "nobody asked for the last picture's");
    studio.picture("seen", Options { watch: true, ..Default::default() });
    let seen = studio.renderer.seen.clone();
    assert_eq!((seen.models.len(), seen.lamps.len()), (3, 1));
    assert!(seen.passes[0].calls >= 2 && seen.passes[0].triangles > 12, "{:?}", seen.passes);

    // Cut out of the picture, but still drawn if nothing may be cut.
    let away = CameraView {
        position: Vec3::new(0.0, 3.0, 8.0),
        rotation: Quat::from_rotation_y(std::f32::consts::PI),
        fov_deg: 60.0,
        near_plane: 0.25,
        far_plane: 400.0,
    };
    let options = Options { frozen: Some(away), watch: true, ..Default::default() };
    studio.picture("frozen", options);
    // The ground reaches behind the camera.
    assert!(studio.renderer.seen.passes[0].objects <= 1);
    studio.picture("everything", Options { no_culling: true, ..options });
    assert!(studio.renderer.seen.passes[0].objects >= 3);

    let plain = studio.picture("plain", Options::default());
    let zoomed = studio.picture("zoom", Options { zoom: 4.0, ..Default::default() });
    assert!(differs(&plain, &zoomed) > 1.0);
    if studio.device.features().contains(wgpu::Features::POLYGON_MODE_LINE) {
        for wire in [Wire::Over, Wire::Only] {
            let picture = studio.picture(&format!("wire_{wire:?}"), Options { wire, ..Default::default() });
            assert!(differs(&plain, &picture) > 0.2, "{wire:?} changes nothing");
        }
    }
    let times = studio.renderer.timer.as_ref().map(|t| t.times().to_vec());
    println!("{times:?}");
    if let Some(times) = times {
        assert!(times.iter().any(|(name, _)| *name == "Scena") && times.iter().all(|(_, ms)| *ms < 5000.0));
    }
}

#[test]
fn on_a_computer() {
    all_views(false);
}

#[test]
fn on_a_phone() {
    all_views(true);
}
