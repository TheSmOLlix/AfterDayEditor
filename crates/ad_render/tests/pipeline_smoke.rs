use ad_core::{Quat, Vec3};
use ad_render::{AfterDayRenderer, CameraView};
use ad_world::{GraphicsQuality, World};

#[test]
fn wgsl_shaders_and_render_passes_execute_cleanly() {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::PRIMARY,
        flags: wgpu::InstanceFlags::VALIDATION,
        memory_budget_thresholds: wgpu::MemoryBudgetThresholds::default(),
        backend_options: wgpu::BackendOptions::default(),
        display: None,
    });

    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface: None,
        force_fallback_adapter: false,
        ..Default::default()
    }))
    .or_else(|_| {
        pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            compatible_surface: None,
            force_fallback_adapter: true,
            ..Default::default()
        }))
    });

    let Ok(adapter) = adapter else {
        eprintln!("Skipping GPU headless render test: no wgpu adapter available in environment");
        return;
    };

    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("HeadlessTestDevice"),
        required_features: wgpu::Features::empty(),
        required_limits: wgpu::Limits::default(),
        memory_hints: Default::default(),
        trace: Default::default(),
        experimental_features: Default::default(),
    }))
    .expect("Failed to create test wgpu device");

    let mut renderer = AfterDayRenderer::new(&device, 320, 180);
    assert!(renderer.ensure_size(&device, 640, 360));
    assert_eq!(renderer.viewport_size(), (640, 360));

    let cam = CameraView {
        position: Vec3::new(0.0, 3.6, 9.5),
        rotation: Quat::IDENTITY,
        fov_deg: 60.0,
        near_plane: 0.1,
        far_plane: 450.0,
    };
    // On a computer and on a phone, with the engine's own light and with that of Godot's worlds,
    // with everything that costs time and without it.
    for (mobile, classic, quality) in [
        (false, false, GraphicsQuality::High),
        (false, true, GraphicsQuality::High),
        (false, true, GraphicsQuality::Low),
        (true, false, GraphicsQuality::Medium),
        (true, true, GraphicsQuality::Medium),
    ] {
        let mut world = World::create_default_showcase();
        world.environment.classic = classic.then(Default::default);
        world.environment.apply_quality(quality);
        renderer.mobile = mobile;
        for frame in 0..5 {
            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("TestFrameEncoder"),
            });
            renderer.ensure_custom_meshes(&device, &world);
            renderer.render_world(&queue, &mut encoder, &world, &cam, 0.25 + frame as f32 * 0.02);
            queue.submit(std::iter::once(encoder.finish()));
        }
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        assert!(renderer.stats_drawn > 0);
    }
}
