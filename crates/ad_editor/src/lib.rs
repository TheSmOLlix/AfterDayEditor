//! The editor and the player of games. `main.rs` starts it on a computer, `android.rs` on a phone
//! and `web.rs` in a browser.

#[cfg(not(target_arch = "wasm32"))]
mod agent;
#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
mod builder;
#[cfg(target_os = "android")]
mod android;
#[cfg(target_arch = "wasm32")]
mod web;
mod console;
mod dock;
#[cfg(feature = "debug_tools")]
mod debug_menu;
mod game;
#[cfg(target_os = "android")]
mod hint;
mod icons;
mod keys;
mod perf;
mod rows;
mod saves;
mod screen;
#[cfg_attr(not(any(target_os = "android", target_arch = "wasm32")), allow(dead_code))]
mod touch;
#[cfg(windows)]
mod wine;
mod browse;
mod gestures;
#[cfg(not(target_arch = "wasm32"))]
mod github;
mod gizmo;
mod keyboard;
mod projects;
mod script_help;
mod script_window;
mod settings;
mod tablet;
mod ui;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ad_audio::AudioRuntime;
use ad_core::{files, EngineLog, InputState, Vec3};
use ad_lua::LuaRuntime;
use crate::keys::keycode_name;
use ad_render::{AfterDayRenderer, CameraView};
use ad_world::{
    Actor, ActorId, ComponentId, ComponentKind, MaterialAsset, MaterialGraph, PbrMaterial,
    ShaderParameter, ShaderParameterValue, TerrainComponent, World,
};
use web_time::Instant;
use winit::application::ApplicationHandler;
use winit::event::{
    DeviceEvent, ElementState, MouseButton, MouseScrollDelta, TouchPhase, WindowEvent,
};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, NamedKey, PhysicalKey};
use winit::window::{CursorGrabMode, Fullscreen, Window, WindowAttributes, WindowId};

use crate::game::{Game, Request};
use crate::ui::{
    draw_actor_editor_ui, draw_editor_ui, draw_game_window, EditorUiState, FlyCamera, UiCommand,
};

/// What was copied last, in this program or another one.
fn copied_text(_state: &mut egui_winit::State) -> Option<String> {
    #[cfg(target_os = "android")]
    return android::copied_text();
    #[cfg(not(target_os = "android"))]
    _state.clipboard_text()
}

struct GpuApp {
    instance: wgpu::Instance,
    adapter: wgpu::Adapter,
    window: Arc<Window>,
    /// A phone takes it away while the game is in the background.
    surface: Option<wgpu::Surface<'static>>,
    touch: touch::Touch,
    perf: perf::Perf,
    #[cfg(feature = "debug_tools")]
    debug: debug_menu::DebugMenu,
    rows: rows::Rows,
    device: wgpu::Device,
    queue: wgpu::Queue,
    surface_config: wgpu::SurfaceConfiguration,
    /// The picture did not fit the window the last time and has to be tried again.
    misfit: bool,
    egui_ctx: egui::Context,
    egui_state: egui_winit::State,
    egui_renderer: egui_wgpu::Renderer,
    scene_renderer: AfterDayRenderer,
    engine_root: PathBuf,

    world: World,
    lua_runtime: LuaRuntime,
    audio_runtime: AudioRuntime,
    ui_state: EditorUiState,
    fly_cam: FlyCamera,
    input: InputState,
    log: EngineLog,
    rmb_held: bool,
    /// True while the cursor is locked to the viewport for first-person play.
    mouse_captured: bool,
    screen_holds_mouse: bool,
    start_time: Instant,
    last_frame: Instant,
    pending_actor_editor: Option<ActorEditorDocument>,
    actor_editor: Option<ActorEditorWindow>,
    parked: Option<Parked>,
    /// Fingers that began on the interface, and not in a game that is played.
    editor_fingers: std::collections::HashSet<u64>,
    mouse_at: egui::Pos2,
    /// The mouse is held down in a game.
    mouse_plays: bool,
    /// The interface that egui is dressed for: for fingers, and how big.
    dressed: Option<(bool, f32)>,
    /// When somebody last did something, to spare the battery.
    last_input: Instant,
    held_modifiers: winit::keyboard::ModifiersState,
    project_icon: Option<image::RgbaImage>,
    game: Game,
    /// Only the game fills the window, without the editor around it.
    game_only: bool,
    /// Whether the game wanted the mouse in the last frame.
    mouse_wanted: bool,
    quit: bool,
    /// How much of the log was already printed.
    printed: u64,
    asset_loader: ad_assets::AssetLoader,
    watched: std::collections::HashMap<PathBuf, std::time::SystemTime>,
    /// When it was last tried to put an update into the project.
    #[cfg(not(target_arch = "wasm32"))]
    asked_for_room: Instant,
}

enum ActorEditorSource {
    Asset(PathBuf),
    World {
        actor_id: ActorId,
        scene_path: PathBuf,
    },
}

struct ActorEditorDocument {
    world: World,
    source: ActorEditorSource,
}

/// The scene while one of its actors is edited alone in its place. A tablet has only one window.
struct Parked {
    world: World,
    source: ActorEditorSource,
    camera: (Vec3, f32, f32),
}

struct ActorEditorWindow {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    surface_config: wgpu::SurfaceConfiguration,
    egui_ctx: egui::Context,
    egui_state: egui_winit::State,
    egui_renderer: egui_wgpu::Renderer,
    scene_renderer: AfterDayRenderer,
    viewport_texture: egui::TextureId,
    document: ActorEditorDocument,
    save_status: String,
}

impl ActorEditorWindow {
    fn new(
        event_loop: &ActiveEventLoop,
        instance: &wgpu::Instance,
        adapter: &wgpu::Adapter,
        device: &wgpu::Device,
        document: ActorEditorDocument,
    ) -> anyhow::Result<Self> {
        let actor_name = document
            .world
            .actors
            .first()
            .map(|actor| actor.name.as_str())
            .unwrap_or("Actor");
        let window = Arc::new(
            event_loop.create_window(
                WindowAttributes::default()
                    .with_title(format!("Actor Editor - {actor_name} - AfterDay Engine"))
                    .with_inner_size(winit::dpi::LogicalSize::new(1280.0, 800.0)),
            )?,
        );
        icons::set_window_icon(&window, &icons::engine());
        let size = window.inner_size();
        let surface = instance.create_surface(window.clone())?;
        let capabilities = surface.get_capabilities(adapter);
        let format = capabilities
            .formats
            .iter()
            .copied()
            .find(|format| !format.is_srgb())
            .unwrap_or(capabilities.formats[0]);
        let surface_config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: size.width.max(1),
            height: size.height.max(1),
            present_mode: wgpu::PresentMode::AutoVsync,
            alpha_mode: capabilities.alpha_modes[0],
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
            color_space: wgpu::SurfaceColorSpace::Auto,
        };
        surface.configure(device, &surface_config);

        let egui_ctx = egui::Context::default();
        let egui_state = egui_winit::State::new(
            egui_ctx.clone(),
            egui::ViewportId::ROOT,
            &window,
            Some(window.scale_factor() as f32),
            None,
            None,
        );
        let mut egui_renderer =
            egui_wgpu::Renderer::new(device, format, egui_wgpu::RendererOptions::default());
        let scene_renderer = AfterDayRenderer::new(device, size.width.max(64), size.height.max(64));
        let viewport_texture = egui_renderer.register_native_texture(
            device,
            scene_renderer.output_view(),
            wgpu::FilterMode::Linear,
        );
        Ok(Self {
            window,
            surface,
            surface_config,
            egui_ctx,
            egui_state,
            egui_renderer,
            scene_renderer,
            viewport_texture,
            document,
            save_status: String::new(),
        })
    }

    fn resize(&mut self, device: &wgpu::Device, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }
        self.surface_config.width = width;
        self.surface_config.height = height;
        fit(&self.surface, device, &self.surface_config);
    }

    fn render_frame(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, time_sec: f32) -> bool {
        let size = self.window.inner_size();
        let viewport_width = (size.width as f32 * 0.70) as u32;
        let viewport_height = (size.height as f32 * 0.82) as u32;
        if self
            .scene_renderer
            .ensure_size(device, viewport_width, viewport_height)
        {
            self.egui_renderer.update_egui_texture_from_wgpu_texture(
                device,
                self.scene_renderer.output_view(),
                wgpu::FilterMode::Linear,
                self.viewport_texture,
            );
        }

        let frame = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame)
            | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => frame,
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.resize(device, size.width, size.height);
                return false;
            }
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
                return false;
            }
            wgpu::CurrentSurfaceTexture::Validation => return false,
        };
        let surface_view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let target = self
            .document
            .world
            .actors
            .first()
            .map(|actor| actor.root_transform.position)
            .unwrap_or(Vec3::ZERO);
        let camera = CameraView {
            position: target + Vec3::new(0.0, 3.6, 9.5),
            rotation: ad_core::Quat::from_euler(
                ad_core::EulerRot::YXZ,
                0.0,
                -16.0_f32.to_radians(),
                0.0,
            ),
            fov_deg: 60.0,
            near_plane: 0.1,
            far_plane: 450.0,
        };
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("ActorEditorFrameEncoder"),
        });
        self.scene_renderer.render_world(
            queue,
            &mut encoder,
            &self.document.world,
            &camera,
            time_sec,
        );

        let raw_input = self.egui_state.take_egui_input(&self.window);
        let actor_before_ui = self.document.world.actors.first().cloned();
        let mut save_requested = false;
        let mut full_output = self.egui_ctx.run_ui(raw_input, |ui| {
            if let Some(actor) = self.document.world.actors.first_mut() {
                save_requested =
                    draw_actor_editor_ui(ui, actor, self.viewport_texture, &self.save_status);
            }
        });
        let actor_changed = actor_before_ui
            .as_ref()
            .zip(self.document.world.actors.first())
            .is_some_and(|(before, after)| before != after);
        if actor_changed {
            self.save_status = "Unsaved changes".to_string();
        }
        self.egui_state
            .handle_platform_output(&self.window, full_output.platform_output);
        let screen = egui_wgpu::ScreenDescriptor {
            size_in_pixels: [self.surface_config.width, self.surface_config.height],
            pixels_per_point: self.window.scale_factor() as f32,
        };
        for (id, deltas) in &full_output.textures_delta.set {
            for delta in deltas {
                self.egui_renderer.update_texture(device, queue, *id, delta);
            }
        }
        let paint_jobs = self
            .egui_ctx
            .tessellate(full_output.shapes, full_output.pixels_per_point);
        let extra_commands =
            self.egui_renderer
                .update_buffers(device, queue, &mut encoder, &paint_jobs, &screen);
        {
            let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("ActorEditorEguiPass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &surface_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            self.egui_renderer
                .render(&mut pass.forget_lifetime(), &paint_jobs, &screen);
        }
        for id in &full_output.textures_delta.free {
            self.egui_renderer.free_texture(id);
        }
        full_output.textures_delta.clear();
        let mut commands = extra_commands;
        commands.push(encoder.finish());
        queue.submit(commands);
        queue.present(frame);
        save_requested
    }
}

/// The game runs on a phone, a tablet or a web page: the picture has fewer pixels than the
/// screen.
pub(crate) const IN_HAND: bool = cfg!(any(target_os = "android", target_arch = "wasm32"));

/// What draws, as soon as the system has given it to the game.
struct Gpu {
    instance: wgpu::Instance,
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
}

/// Fits the picture to its window, or says that this did not work, where it would otherwise end the
/// program.
fn fit(surface: &wgpu::Surface<'_>, device: &wgpu::Device, wanted: &wgpu::SurfaceConfiguration) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    surface.configure(device, wanted);
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(error) = pollster::block_on(scope.pop()) {
        log::error!("The window's picture of {}x{}: {error}", wanted.width, wanted.height);
        return false;
    }
    true
}

impl Gpu {
    fn instance() -> wgpu::Instance {
        // WGPU_BACKEND=vulkan or =dx12 decides, where it is set.
        if let Some(wanted) = wgpu::Backends::from_env() {
            return Self::instance_with(wanted);
        }
        // Wine has to turn DirectX into Vulkan, so there Vulkan itself is quicker and surer.
        #[cfg(windows)]
        if wine::here() {
            let instance = Self::instance_with(wgpu::Backends::VULKAN);
            if !pollster::block_on(instance.enumerate_adapters(wgpu::Backends::VULKAN)).is_empty() {
                return instance;
            }
        }
        // Medal's Vulkan overlay leaves broken layer JSON behind and wgpu prints
        // loader errors even though the GPU still starts. DirectX 12 skips that path.
        Self::instance_with(if cfg!(windows) {
            wgpu::Backends::DX12
        } else {
            wgpu::Backends::PRIMARY
        })
    }

    fn instance_with(backends: wgpu::Backends) -> wgpu::Instance {
        wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends,
            // WGPU_DEBUG=1 and WGPU_VALIDATION=1 let DirectX and Vulkan say more.
            flags: wgpu::InstanceFlags::default().with_env(),
            memory_budget_thresholds: wgpu::MemoryBudgetThresholds::default(),
            backend_options: wgpu::BackendOptions::default(),
            display: None,
        })
    }

    async fn new(
        instance: wgpu::Instance,
        surface: Option<&wgpu::Surface<'_>>,
    ) -> anyhow::Result<Self> {
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: surface,
                force_fallback_adapter: false,
                ..Default::default()
            })
            .await?;
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("AfterDayDevice"),
                // Testers want to see wires and to know how long the GPU took.
                required_features: if cfg!(feature = "debug_tools") {
                    adapter.features() & (wgpu::Features::TIMESTAMP_QUERY | wgpu::Features::POLYGON_MODE_LINE)
                } else {
                    wgpu::Features::empty()
                },
                // Phones offer less than the defaults ask for.
                required_limits: if IN_HAND {
                    adapter.limits()
                } else {
                    wgpu::Limits::default()
                },
                memory_hints: Default::default(),
                trace: Default::default(),
                experimental_features: Default::default(),
            })
            .await?;
        device.set_device_lost_callback(|reason, text| {
            log::error!("The GPU gave up: {reason:?} {text}");
        });
        Ok(Self {
            instance,
            adapter,
            device,
            queue,
        })
    }
}

impl GpuApp {
    /// A web page may not wait, so there `gpu` was made before.
    fn new(window: Arc<Window>, gpu: Option<Gpu>) -> anyhow::Result<Self> {
        let engine_root = std::env::current_dir().unwrap_or_default();
        let size = window.inner_size();
        let (surface, gpu) = match gpu {
            Some(gpu) => (gpu.instance.create_surface(window.clone())?, gpu),
            None => {
                let instance = Gpu::instance();
                let surface = instance.create_surface(window.clone())?;
                let gpu = pollster::block_on(Gpu::new(instance, Some(&surface)))?;
                (surface, gpu)
            }
        };
        let Gpu {
            instance,
            adapter,
            device,
            queue,
        } = gpu;

        let caps = surface.get_capabilities(&adapter);
        let surface_format = caps
            .formats
            .iter()
            .copied()
            .find(|f| !f.is_srgb())
            .unwrap_or(caps.formats[0]);

        let surface_config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format: surface_format,
            width: size.width.max(1),
            height: size.height.max(1),
            present_mode: wgpu::PresentMode::AutoVsync,
            alpha_mode: caps.alpha_modes[0],
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
            color_space: wgpu::SurfaceColorSpace::Auto,
        };
        surface.configure(&device, &surface_config);

        let egui_ctx = egui::Context::default();
        let egui_state = egui_winit::State::new(
            egui_ctx.clone(),
            egui::ViewportId::ROOT,
            &window,
            Some(window.scale_factor() as f32),
            None,
            None,
        );
        let mut egui_renderer = egui_wgpu::Renderer::new(
            &device,
            surface_format,
            egui_wgpu::RendererOptions::default(),
        );

        let scene_renderer = AfterDayRenderer::new(&device, 1280, 720);
        let viewport_tex_id = egui_renderer.register_native_texture(
            &device,
            scene_renderer.output_view(),
            wgpu::FilterMode::Linear,
        );

        let default_world_path = Path::new("assets/worlds/default_level.adworld.json");
        let world = if default_world_path.exists() {
            World::load_from_file(default_world_path)
                .unwrap_or_else(|_| World::create_default_showcase())
        } else {
            World::create_default_showcase()
        };

        let mut ui_state = EditorUiState {
            viewport_texture_id: Some(viewport_tex_id),
            selected_actor: world.actors.first().map(|a| a.id),
            settings: settings::Settings::load(),
            active_project_path: engine_root.clone(),
            recent_projects: load_recent_projects(),
            active_project_name: engine_root
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("AfterDay Showcase")
                .to_string(),
            ..Default::default()
        };
        #[cfg(not(target_arch = "wasm32"))]
        ui_state.agent.load();
        ui_state.desired_viewport_size = [1280, 720];

        let mut log = EngineLog::default();
        log.info(
            "AfterDay",
            format!(
                "Initialized AfterDay Engine {} on GPU: {} ({:?})",
                ad_core::engine_version(),
                adapter.get_info().name,
                adapter.get_info().backend
            ),
        );
        log.info(
            "AfterDay",
            "World/Actor/Component + Lua 5.4 + Clean-Room WGSL PBR Pipeline ready.",
        );

        #[cfg(feature = "debug_tools")]
        let debug = {
            let mut debug = debug_menu::DebugMenu::default();
            let info = adapter.get_info();
            debug.facts.gpu = format!("{} ({:?})", info.name, info.backend);
            debug.facts.wire = device.features().contains(wgpu::Features::POLYGON_MODE_LINE);
            debug
        };

        let lua_runtime = LuaRuntime::new()?;
        let audio_runtime = AudioRuntime::new();

        Ok(Self {
            instance,
            adapter,
            window,
            surface: Some(surface),
            touch: Default::default(),
            perf: Default::default(),
            #[cfg(feature = "debug_tools")]
            debug,
            rows: Default::default(),
            device,
            queue,
            surface_config,
            misfit: false,
            egui_ctx,
            egui_state,
            egui_renderer,
            scene_renderer,
            engine_root,
            world,
            lua_runtime,
            audio_runtime,
            ui_state,
            fly_cam: FlyCamera::default(),
            input: InputState::default(),
            log,
            rmb_held: false,
            mouse_captured: false,
            screen_holds_mouse: false,
            start_time: Instant::now(),
            last_frame: Instant::now(),
            pending_actor_editor: None,
            actor_editor: None,
            parked: None,
            editor_fingers: Default::default(),
            mouse_at: egui::Pos2::ZERO,
            mouse_plays: false,
            dressed: None,
            last_input: Instant::now(),
            held_modifiers: Default::default(),
            project_icon: None,
            game: Game::new(),
            game_only: false,
            mouse_wanted: false,
            quit: false,
            printed: 0,
            asset_loader: ad_assets::AssetLoader::new(2),
            watched: std::collections::HashMap::new(),
            #[cfg(not(target_arch = "wasm32"))]
            asked_for_room: Instant::now(),
        })
    }

    /// Loads files anew that somebody changed while the engine runs.
    fn poll_assets(&mut self) {
        if files::packed() {
            return;
        }
        for loaded in self.asset_loader.poll() {
            if loaded.result.is_ok() {
                if let Some(registry) = &self.ui_state.assets {
                    if let Some(path) = registry.path_of(loaded.id) {
                        if let Ok(stamp) = files::modified(&path) {
                            self.watched.insert(path, stamp);
                        }
                    }
                }
            }
        }
        let mut changed = Vec::new();
        for (path, stamp) in &self.watched {
            if files::modified(path).ok().is_some_and(|now| now != *stamp) {
                changed.push(path.clone());
            }
        }
        for path in changed {
            if let Ok(stamp) = files::modified(&path) {
                self.watched.insert(path.clone(), stamp);
            }
            let text = path.to_string_lossy();
            if text.ends_with(".png") || text.ends_with(".jpg") || text.ends_with(".jpeg") {
                self.scene_renderer.reload_texture(&text);
            }
            if let Some(registry) = &self.ui_state.assets {
                if let Some(id) = registry.id_of(&path) {
                    self.scene_renderer.reload_mesh(id.0);
                }
            }
        }
        if let Some(registry) = &self.ui_state.assets {
            for entry in registry.of_kind(ad_assets::AssetKind::Texture) {
                if let Some(path) = registry.path_of(entry.id) {
                    self.watched.entry(path.clone()).or_insert_with(|| {
                        files::modified(&path).unwrap_or(std::time::SystemTime::UNIX_EPOCH)
                    });
                    let _ = self.asset_loader.request(registry, entry.id);
                }
            }
            for entry in registry.of_kind(ad_assets::AssetKind::Model) {
                if let Some(path) = registry.path_of(entry.id) {
                    self.watched.entry(path).or_insert_with(|| {
                        files::modified(
                            registry
                                .path_of(entry.id)
                                .as_deref()
                                .unwrap_or(Path::new("")),
                        )
                        .unwrap_or(std::time::SystemTime::UNIX_EPOCH)
                    });
                }
            }
        }
    }

    fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }
        self.surface_config.width = width;
        self.surface_config.height = height;
        if let Some(surface) = &self.surface {
            self.misfit = !fit(surface, &self.device, &self.surface_config);
        }
    }

    fn open_pending_actor_editor(&mut self, event_loop: &ActiveEventLoop) {
        let Some(document) = self.pending_actor_editor.take() else {
            return;
        };
        if self.ui_state.settings.touch || IN_HAND {
            self.edit_alone(document);
            return;
        }
        match ActorEditorWindow::new(
            event_loop,
            &self.instance,
            &self.adapter,
            &self.device,
            document,
        ) {
            Ok(window) => self.actor_editor = Some(window),
            Err(error) => self
                .log
                .error("Actor Editor", format!("Could not create window: {error}")),
        }
    }

    /// The actor takes the place of the scene until it is done.
    fn edit_alone(&mut self, document: ActorEditorDocument) {
        if self.parked.is_some() || self.world.is_playing {
            return;
        }
        let mut world = document.world;
        world.environment = self.world.environment.clone();
        let Some(actor) = world.actors.first() else { return };
        let camera = &self.fly_cam;
        let camera = (camera.position, camera.yaw_deg, camera.pitch_deg);
        self.ui_state.alone = Some(actor.name.clone());
        self.ui_state.selected_actor = Some(actor.id);
        self.ui_state.terrain_edit_mode = false;
        let scene = std::mem::replace(&mut self.world, world);
        self.parked = Some(Parked { world: scene, source: document.source, camera });
        self.lua_runtime.reset(&mut self.world, &mut self.log);
        self.ui_state.history.reset(&self.world);
        self.focus();
    }

    fn save_alone(&mut self) {
        let Some(parked) = &mut self.parked else { return };
        let Some(actor) = self.world.actors.first().cloned() else { return };
        let scene = absolute_path(Path::new(&self.ui_state.world_file_path));
        match save_actor(actor, &parked.source, &scene, &mut parked.world) {
            Ok(message) => self.log.info("Actor Editor", message),
            Err(error) => self.log.error("Actor Editor", format!("Save failed: {error}")),
        }
    }

    /// Back to the scene, with the actor as it is now.
    fn close_alone(&mut self) {
        self.save_alone();
        let Some(parked) = self.parked.take() else { return };
        let id = self.world.actors.first().map(|actor| actor.id);
        self.lua_runtime.reset(&mut self.world, &mut self.log);
        self.world = parked.world;
        self.ui_state.alone = None;
        self.ui_state.selected_actor = id.filter(|id| self.world.find_actor(*id).is_some());
        (self.fly_cam.position, self.fly_cam.yaw_deg, self.fly_cam.pitch_deg) = parked.camera;
        self.ui_state.history.reset(&self.world);
    }

    fn save_actor_editor(&mut self) {
        let Some(editor) = self.actor_editor.as_mut() else {
            return;
        };
        let Some(actor) = editor.document.world.actors.first().cloned() else {
            return;
        };
        let scene = absolute_path(Path::new(&self.ui_state.world_file_path));
        match save_actor(actor, &editor.document.source, &scene, &mut self.world) {
            Ok(message) => {
                editor.save_status = message.clone();
                self.log.info("Actor Editor", message);
            }
            Err(error) => {
                let message = format!("Save failed: {error}");
                editor.save_status = message.clone();
                self.log.error("Actor Editor", message);
            }
        }
    }

    /// The window looks like the engine while editing and like the game while playing.
    fn refresh_window_identity(&self) {
        let project = &self.ui_state.active_project_name;
        let playing = self.game_only || self.world.is_playing;
        if playing {
            self.window.set_title(project);
        } else {
            self.window
                .set_title(&format!("{project} - AfterDay Engine {}", ad_core::engine_version()));
        }
        match &self.project_icon {
            Some(icon) if playing => icons::set_window_icon(&self.window, icon),
            _ => icons::set_window_icon(&self.window, &icons::engine()),
        }
    }

    /// Whether fingers play a game now, and do not edit.
    fn fingers_play(&self) -> bool {
        self.game_only
            || self.world.is_playing && (self.world.local_player().is_some() || self.game.has_screens())
    }

    /// Fingers and the phone's "back". True if egui must not see the event itself.
    fn touch_event(&mut self, event: &WindowEvent) -> bool {
        let scale = self.egui_ctx.pixels_per_point();
        let size = self.window.inner_size();
        let screen = egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(size.width as f32, size.height as f32) / scale,
        );
        match event {
            WindowEvent::Touch(finger) => {
                #[cfg(not(target_arch = "wasm32"))]
                if !ad_core::by_touch() {
                    // A computer with a touch screen shows it by the first touch.
                    ad_core::set_by_touch(true);
                    self.ui_state.settings.touch = true;
                }
                let phase = match finger.phase {
                    TouchPhase::Started => touch::Phase::Down,
                    TouchPhase::Moved => touch::Phase::Move,
                    TouchPhase::Ended | TouchPhase::Cancelled => touch::Phase::Up,
                };
                let at = finger.location.cast::<f32>();
                let place = egui::pos2(at.x, at.y) / scale;
                if self.ui_state.tablet.keyboard.finger(finger.id, phase, place) {
                    return true;
                }
                // Who gets the beginning gets all of it.
                let edits = match phase {
                    touch::Phase::Down if self.fingers_play() => false,
                    touch::Phase::Down => self.editor_fingers.insert(finger.id),
                    touch::Phase::Move => self.editor_fingers.contains(&finger.id),
                    touch::Phase::Up => self.editor_fingers.remove(&finger.id),
                };
                if edits {
                    return false;
                }
                let at = if finger.phase == TouchPhase::Cancelled {
                    // The system took it, for a gesture of its own: nothing was tapped.
                    egui::pos2(-1e4, -1e4)
                } else {
                    place
                };
                self.touch.finger(finger.id, phase, at, screen);
            }
            WindowEvent::KeyboardInput { event, .. }
                if matches!(event.logical_key, winit::keyboard::Key::Named(NamedKey::GoBack | NamedKey::BrowserBack)) =>
            {
                let down = event.state == ElementState::Pressed;
                if self.game_only {
                    self.touch.key(egui::Key::Escape, down);
                } else if down && self.ui_state.tablet.keyboard.is_open() {
                    self.ui_state.tablet.keyboard.hide();
                } else if down {
                    self.ui_state.tablet.back = true;
                }
            }
            _ => return false,
        }
        self.follow_touch_keys();
        true
    }

    /// In the interface for fingers a mouse is a finger too, also while a game is tried out.
    fn mouse_plays(&mut self, event: &WindowEvent) -> bool {
        const MOUSE: u64 = u64::MAX;
        if self.game_only || !self.ui_state.settings.touch {
            return false;
        }
        let size = self.window.inner_size();
        let size = egui::vec2(size.width as f32, size.height as f32) / self.egui_ctx.pixels_per_point();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
        match event {
            WindowEvent::CursorMoved { position, .. } => {
                let at = position.cast::<f32>();
                self.mouse_at = egui::pos2(at.x, at.y) / self.egui_ctx.pixels_per_point();
                if self.mouse_plays {
                    self.touch.finger(MOUSE, touch::Phase::Move, self.mouse_at, screen);
                }
            }
            WindowEvent::MouseInput { state, button: MouseButton::Left, .. } => {
                let phase = if *state == ElementState::Pressed {
                    let stops = self.ui_state.tablet.stop.is_some_and(|stop| stop.contains(self.mouse_at));
                    self.mouse_plays = self.fingers_play() && !stops;
                    touch::Phase::Down
                } else {
                    touch::Phase::Up
                };
                if self.mouse_plays {
                    self.touch.finger(MOUSE, phase, self.mouse_at, screen);
                    self.mouse_plays = phase == touch::Phase::Down;
                    self.follow_touch_keys();
                    return true;
                }
            }
            _ => {}
        }
        self.follow_touch_keys();
        self.mouse_plays
    }

    /// winit does not tell of these keys on Android, where egui needs them for a tablet's real
    /// keyboard.
    fn follow_modifiers(&mut self, code: KeyCode, down: bool) {
        use winit::keyboard::ModifiersState;
        let modifier = match code {
            KeyCode::ControlLeft | KeyCode::ControlRight => ModifiersState::CONTROL,
            KeyCode::ShiftLeft | KeyCode::ShiftRight => ModifiersState::SHIFT,
            KeyCode::AltLeft | KeyCode::AltRight => ModifiersState::ALT,
            _ => return,
        };
        self.held_modifiers.set(modifier, down);
        let event = WindowEvent::ModifiersChanged(self.held_modifiers.into());
        let _ = self.egui_state.on_window_event(&self.window, &event);
    }

    /// The level reads the keys of the stick and the buttons here, the screens through egui.
    fn follow_touch_keys(&mut self) {
        for (key, down) in self.touch.changed_keys() {
            self.input.set_key(&screen::key_name(key), down);
        }
        self.input.stick = match self.touch.stick() {
            Some((push, _)) => ad_core::Vec2::new(push.x, -push.y),
            None => ad_core::Vec2::ZERO,
        };
        // About as far as a mouse turns the player.
        let look = self.touch.take_look() * 2.2;
        self.input.mouse_delta += ad_core::Vec2::new(look.x, look.y);
    }

    fn set_mouse_capture(&mut self, capture: bool) {
        // Fingers have no pointer that could be held.
        let capture = capture && !ad_core::by_touch();
        if capture {
            let grabbed = self
                .window
                .set_cursor_grab(CursorGrabMode::Locked)
                .or_else(|_| self.window.set_cursor_grab(CursorGrabMode::Confined));
            if let Err(error) = grabbed {
                self.log
                    .warn("Input", format!("Could not capture the mouse: {error}"));
            }
        } else {
            let _ = self.window.set_cursor_grab(CursorGrabMode::None);
            self.input.pressed_keys.clear();
        }
        // During play the cursor stays hidden even if the grab itself failed.
        self.window.set_cursor_visible(!capture);
        self.mouse_captured = capture;
        self.rmb_held = false;
    }

    /// Takes the mouse when the level starts and gives it back to the game's screens.
    fn follow_game_mouse(&mut self) {
        let wanted = self.game.wants_mouse()
            && self.world.local_player().is_some()
            && !self.world.player_wants_free_cursor();
        if wanted == self.mouse_wanted {
            return;
        }
        self.mouse_wanted = wanted;
        if wanted && self.game.has_screens() && !self.window.has_focus() {
            // The player is busy in another window: wait there with the pause screen.
            self.game.pause();
            self.mouse_wanted = false;
        } else {
            self.set_mouse_capture(wanted);
        }
    }

    /// The game's screens may hold the mouse and still get the keys.
    fn hold_screen_mouse(&mut self) {
        let wanted = self.game.grabs_mouse() && !self.mouse_captured && self.window.has_focus();
        if wanted != self.screen_holds_mouse {
            self.screen_holds_mouse = wanted;
            let mode = if wanted {
                self.window
                    .set_cursor_grab(CursorGrabMode::Locked)
                    .or_else(|_| self.window.set_cursor_grab(CursorGrabMode::Confined))
            } else {
                self.window.set_cursor_grab(CursorGrabMode::None)
            };
            if let Err(error) = mode {
                self.log
                    .warn("Input", format!("Could not hold the mouse: {error}"));
            }
        }
    }

    /// Looking around in the editor while the right button is held: the cursor is hidden and
    /// kept in the middle of the viewport, so the mouse never runs out of room.
    fn set_mouse_look(&mut self, on: bool) {
        if on == self.rmb_held {
            return;
        }
        self.rmb_held = on;
        // Fingers have no pointer that could be held.
        if ad_core::by_touch() {
            return;
        }
        if on {
            self.center_cursor();
            // Where it cannot be locked (X11, Windows) it is put back after every movement.
            let grabbed = self
                .window
                .set_cursor_grab(CursorGrabMode::Locked)
                .or_else(|_| self.window.set_cursor_grab(CursorGrabMode::Confined));
            if let Err(error) = grabbed {
                self.log
                    .warn("Input", format!("Could not hold the mouse: {error}"));
            }
        } else {
            self.center_cursor();
            let _ = self.window.set_cursor_grab(CursorGrabMode::None);
        }
        self.window.set_cursor_visible(!on);
    }

    fn center_cursor(&self) {
        if let Some(view) = self.ui_state.viewport_rect {
            let middle = view.center();
            let scale = self.egui_ctx.pixels_per_point();
            // Refused where the cursor is locked or may not be moved, and then it stays put anyway.
            let _ = self.window.set_cursor_position(winit::dpi::PhysicalPosition::new(
                middle.x * scale,
                middle.y * scale,
            ));
        }
    }

    /// The player wants the cursor back, or another window is in front.
    fn release_mouse(&mut self) {
        self.game.pause();
        self.set_mouse_capture(false);
    }

    fn set_fullscreen(&self, on: bool) {
        // In the editor the setting is only remembered, and a browser wants the player to do it.
        if self.game_only && cfg!(not(target_arch = "wasm32")) {
            // Wine: always the whole screen, for a console has no other windows. Without winit's own
            // way, which tells the task bar about it: that ends the program where there is none.
            #[cfg(windows)]
            if wine::here() {
                self.window.set_decorations(false);
                if let Some(monitor) = self.window.current_monitor() {
                    self.window.set_outer_position(monitor.position());
                    let _ = self.window.request_inner_size(monitor.size());
                }
                return;
            }
            let mode = on.then_some(Fullscreen::Borderless(None));
            self.window.set_fullscreen(mode);
        }
    }

    fn set_vsync(&mut self, on: bool) {
        self.surface_config.present_mode = if on {
            wgpu::PresentMode::AutoVsync
        } else {
            wgpu::PresentMode::AutoNoVsync
        };
        self.resize(self.surface_config.width, self.surface_config.height);
    }

    fn change_camera_speed(&mut self, notches: f32) {
        let settings = &mut self.ui_state.settings;
        let speeds = settings::CAMERA_SPEEDS;
        let speed = (settings.camera_speed + notches * 0.5).clamp(*speeds.start(), *speeds.end());
        if speed != settings.camera_speed {
            settings.camera_speed = speed;
            settings.save();
        }
        self.window.request_redraw();
    }

    fn update_fly_camera(&mut self, dt: f32) {
        let speeds = settings::CAMERA_SPEEDS;
        let speed = self.ui_state.settings.camera_speed;
        self.fly_cam.speed = speed.clamp(*speeds.start(), *speeds.end());
        // WASD walks the editor camera whenever the viewport is under the cursor.
        // Right mouse still aims, but it is no longer required just to move.
        let motion = std::mem::take(&mut self.ui_state.tablet.motion);
        if self.ui_state.settings.touch {
            self.move_camera(motion, dt);
        }
        let playing_as_player =
            self.world.is_playing && self.world.local_player().is_some() && self.game.wants_mouse();
        if playing_as_player || self.game.has_screens() || self.game.console.is_open() {
            return;
        }
        if !self.rmb_held && !self.ui_state.viewport_hovered {
            return;
        }
        // Ctrl+D copies, and does not fly to the right.
        if self.egui_ctx.input(|i| i.modifiers.command) {
            return;
        }
        let rot = self.fly_cam.rotation();
        let forward = rot * Vec3::NEG_Z;
        let right = rot * Vec3::X;
        let up = Vec3::Y;

        let mut move_dir = Vec3::ZERO;
        if self.input.is_key_down("W") {
            move_dir += forward;
        }
        if self.input.is_key_down("S") {
            move_dir -= forward;
        }
        if self.input.is_key_down("D") {
            move_dir += right;
        }
        if self.input.is_key_down("A") {
            move_dir -= right;
        }
        if self.input.is_key_down("E") || self.input.is_key_down("SPACE") {
            move_dir += up;
        }
        if self.input.is_key_down("Q") {
            move_dir -= up;
        }

        let mult = if self.input.is_key_down("SHIFT") {
            2.2
        } else {
            1.0
        };
        if move_dir.length_squared() > 0.0 {
            self.fly_cam.position += move_dir.normalize() * self.fly_cam.speed * mult * dt;
        }
    }

    /// What the fingers asked for.
    fn move_camera(&mut self, motion: gestures::Motion, dt: f32) {
        let selected = self.ui_state.selected_actor.and_then(|id| self.world.find_actor(id));
        let target = selected.map(|actor| actor.root_transform.position);
        let camera = &mut self.fly_cam;
        let height = self.ui_state.tablet.view_height.max(100.0);
        let far = target.map_or(8.0, |target| target.distance(camera.position)).clamp(2.0, 80.0);
        let rotation = camera.rotation();
        // Around what the camera turns.
        let pivot = target.unwrap_or(camera.position + rotation * Vec3::NEG_Z * far);
        let away = rotation.conjugate() * (camera.position - pivot);

        let degrees = if self.ui_state.settings.orbit { 220.0 } else { camera.fov_deg * 1.4 } / height;
        camera.yaw_deg -= motion.turn.x * degrees;
        camera.pitch_deg = (camera.pitch_deg - motion.turn.y * degrees).clamp(-88.0, 88.0);
        if self.ui_state.settings.orbit && motion.turn != egui::Vec2::ZERO {
            camera.position = pivot + camera.rotation() * away;
        }

        let rotation = camera.rotation();
        let (right, up, forward) = (rotation * Vec3::X, rotation * Vec3::Y, rotation * Vec3::NEG_Z);
        // The scene stays under the fingers.
        let point = 2.0 * far * (camera.fov_deg.to_radians() * 0.5).tan() / height;
        camera.position += (up * motion.slide.y - right * motion.slide.x) * point;
        camera.position += forward * motion.pinch.clamp(-1.0, 1.0) * far;
        let [x, y, z] = motion.fly;
        camera.position += (right * x + Vec3::Y * y + forward * z) * camera.speed * dt;
    }

    /// Brings the camera to the selected thing.
    fn focus(&mut self) {
        let actor = self.ui_state.selected_actor.and_then(|id| self.world.find_actor(id));
        let Some(actor) = actor else { return };
        let (middle, radius) = self.scene_renderer.actor_sphere(actor);
        let half = (self.fly_cam.fov_deg.to_radians() * 0.5).sin();
        let far = (radius.clamp(0.4, 120.0) / half * 1.15).max(1.5);
        self.fly_cam.position = middle - self.fly_cam.rotation() * Vec3::NEG_Z * far;
    }

    fn scan_assets(&mut self) {
        let root = self.ui_state.active_project_path.canonicalize();
        let Ok((registry, _)) = root.map_err(anyhow::Error::from).and_then(|root| ad_assets::AssetRegistry::scan(&root))
        else {
            return;
        };
        let mesh_paths: std::collections::HashMap<_, _> = registry
            .of_kind(ad_assets::AssetKind::Model)
            .filter_map(|e| registry.path_of(e.id).map(|p| (e.id.0, p)))
            .collect();
        self.scene_renderer.set_mesh_paths(mesh_paths.clone());
        self.lua_runtime.set_mesh_paths(mesh_paths);
        self.ui_state.set_assets(registry);
    }

    /// Where the open scene is kept while the editor is away.
    fn rescue_file(&self) -> PathBuf {
        let scene = Path::new(&self.ui_state.world_file_path);
        let name = scene.file_name().unwrap_or_default();
        self.ui_state.active_project_path.join(".adcache/unsaved").join(name)
    }

    /// The scene as it is edited, also while something else is on the screen.
    fn edited_world(&self) -> &World {
        let playing = self.ui_state.world_snapshot_before_play.as_ref().filter(|_| self.world.is_playing);
        playing.or(self.parked.as_ref().map(|parked| &parked.world)).unwrap_or(&self.world)
    }

    fn is_saved(&self) -> bool {
        let text = |world: &World| serde_json::to_string(world).ok();
        let saved = World::load_from_file(Path::new(&self.ui_state.world_file_path));
        saved.is_ok_and(|saved| text(&saved) == text(self.edited_world()))
    }

    /// What GitHub brought.
    #[cfg(not(target_arch = "wasm32"))]
    fn follow_github(&mut self) {
        if self.game_only {
            return;
        }
        let project = self.ui_state.active_project_path.clone();
        let open = !self.ui_state.project_manager_open;
        match self.ui_state.github.follow(open.then_some(project.as_path())) {
            Some(github::Act::Open(root)) => {
                self.keep_unsaved_work();
                if let Err(error) = self.open_project(&root) {
                    self.log.error("GitHub", error.to_string());
                    self.ui_state.project_manager_message = error.to_string();
                }
            }
            Some(github::Act::Update) => self.update_from_github(&project),
            None => {}
        }
    }

    /// Why files of the project cannot be exchanged now.
    #[cfg(not(target_arch = "wasm32"))]
    fn busy_with(&self) -> Option<&'static str> {
        if self.world.is_playing {
            Some("Stop the game first, then update.")
        } else if self.parked.is_some() || self.ui_state.material_graph_asset.is_some() {
            Some("Finish the actor or material that you edit first, then update.")
        } else if self.ui_state.script.as_ref().is_some_and(script_window::ScriptWindow::is_changed) {
            Some("Save the text that you edit first, then update.")
        } else if !self.is_saved() {
            Some("The scene has changes. Save it first, then update.")
        } else {
            None
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn update_from_github(&mut self, root: &Path) {
        // An update that nobody waits for comes as soon as nothing is in its way.
        let by_itself = self.ui_state.github.updates_by_itself();
        if by_itself && self.asked_for_room.elapsed().as_secs_f32() < 2.0 {
            return;
        }
        self.asked_for_room = Instant::now();
        if let Some(why) = self.busy_with() {
            if !by_itself {
                self.ui_state.github.put_off(why);
            }
            return;
        }
        let Some(files) = self.ui_state.github.update() else { return };
        if files.is_empty() {
            return;
        }
        self.log.info("GitHub", format!("Updated: {}", files.join(", ")));
        let scene = PathBuf::from(&self.ui_state.world_file_path);
        let selected = self.ui_state.selected_actor;
        self.audio_runtime.forget_files();
        if let Err(error) = self.open_project(root) {
            self.log.error("GitHub", error.to_string());
            return;
        }
        if scene.is_file() && scene != Path::new(&self.ui_state.world_file_path) {
            self.execute_command(UiCommand::LoadWorld(scene));
        }
        if selected.is_some_and(|id| self.world.find_actor(id).is_some()) {
            self.ui_state.selected_actor = selected;
        }
    }

    /// Android may end a program that is not on the screen without asking it.
    fn keep_unsaved_work(&mut self) {
        if self.game_only || self.ui_state.project_manager_open {
            return;
        }
        let file = self.rescue_file();
        if self.is_saved() {
            let _ = fs::remove_file(file);
        } else if let Err(error) = self.edited_world().save_to_file(&file) {
            self.log.error("World", format!("Could not keep the unsaved scene: {error}"));
        }
    }

    fn execute_command(&mut self, cmd: UiCommand) {
        match cmd {
            UiCommand::None => {}
            UiCommand::StartPlay | UiCommand::StartGame => {
                self.ui_state.world_snapshot_before_play = Some(self.world.clone());
                let (world, lua, log) = (&mut self.world, &mut self.lua_runtime, &mut self.log);
                if matches!(cmd, UiCommand::StartGame) {
                    self.game.start(&self.egui_ctx, world, lua, log);
                } else {
                    self.game.start_level(world, lua, log);
                }
                if self.world.local_player().is_some() {
                    self.ui_state.use_gameplay_camera_in_play = true;
                }
                self.refresh_window_identity();
                self.log
                    .info("PIE", "Play In Editor started (BeginPlay + Tick active).");
            }
            UiCommand::StopPlay => {
                self.game
                    .finish(&mut self.world, &mut self.lua_runtime, &mut self.log);
                self.audio_runtime.stop_all();
                self.world.is_playing = false;
                if let Some(snapshot) = self.ui_state.world_snapshot_before_play.take() {
                    self.world = snapshot;
                }
                self.refresh_window_identity();
                self.log
                    .info("PIE", "Play In Editor stopped (World restored).");
            }
            UiCommand::Undo => {
                let restored = self.ui_state.history.undo();
                self.apply_history_world(restored, "Undo");
            }
            UiCommand::Redo => {
                let restored = self.ui_state.history.redo();
                self.apply_history_world(restored, "Redo");
            }
            UiCommand::ReloadLua => {
                self.lua_runtime.reset(&mut self.world, &mut self.log);
                self.log
                    .info("Lua", "Lua script environments reset for hot-reload.");
            }
            UiCommand::SaveWorld(path) => match self.world.save_to_file(&path) {
                Ok(()) => {
                    let _ = fs::remove_file(self.rescue_file());
                    self.log.info("World", format!("Saved World to {}", path.display()));
                }
                Err(e) => self.log.error("World", format!("Save failed: {e}")),
            },
            UiCommand::LoadWorld(path) => match World::load_from_file(&path) {
                Ok(loaded) => {
                    self.lua_runtime.reset(&mut self.world, &mut self.log);
                    self.audio_runtime.stop_all();
                    self.world = loaded;
                    self.ui_state.selected_actor = self.world.actors.first().map(|a| a.id);
                    self.ui_state.world_file_path = path.display().to_string();
                    self.log
                        .info("World", format!("Loaded World from {}", path.display()));
                }
                Err(e) => self.log.error("World", format!("Load failed: {e}")),
            },
            UiCommand::ResetShowcase => {
                self.lua_runtime.reset(&mut self.world, &mut self.log);
                self.audio_runtime.stop_all();
                self.world = World::create_default_showcase();
                self.ui_state.selected_actor = self.world.actors.first().map(|a| a.id);
                self.log
                    .info("World", "Reset to default AfterDay Showcase World.");
            }
            UiCommand::ShowProjectManager => {
                // From here another project may be opened over this one.
                self.keep_unsaved_work();
                self.ui_state.project_manager_message.clear();
                self.ui_state.project_manager_open = true;
            }
            UiCommand::OpenProject(path) => {
                self.keep_unsaved_work();
                if let Err(error) = self.open_project(&path) {
                    self.ui_state.project_manager_message = error.to_string();
                }
            }
            UiCommand::CreateProject(path, template) => {
                if let Err(error) = self.create_project(&path, template) {
                    self.ui_state.project_manager_message = error.to_string();
                }
            }
            UiCommand::CreateFolder(path) => match fs::create_dir_all(&path) {
                Ok(()) => self
                    .log
                    .info("Explorer", format!("Created folder {}", path.display())),
                Err(error) => self
                    .log
                    .error("Explorer", format!("Create folder failed: {error}")),
            },
            UiCommand::CreateSceneAsset(path) => {
                let name = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("NewScene")
                    .strip_suffix(".adworld.json")
                    .unwrap_or("NewScene");
                let new_world = World::new(name);
                let result = if path.exists() {
                    Err(anyhow::anyhow!("Asset already exists: {}", path.display()))
                } else {
                    new_world.save_to_file(&path)
                };
                match result {
                    Ok(()) => {
                        self.lua_runtime.reset(&mut self.world, &mut self.log);
                        self.audio_runtime.stop_all();
                        self.world = new_world;
                        self.ui_state.selected_actor = None;
                        self.ui_state.world_file_path = path.display().to_string();
                        self.log.info(
                            "Explorer",
                            format!("Created and opened scene {}", path.display()),
                        );
                    }
                    Err(error) => self
                        .log
                        .error("Explorer", format!("Create scene failed: {error}")),
                }
            }
            UiCommand::CreateMaterialAsset(path) => {
                let name = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("NewMaterial")
                    .strip_suffix(".admat.json")
                    .unwrap_or("NewMaterial");
                let asset = MaterialAsset {
                    name: name.to_string(),
                    shader: "PBR".to_string(),
                    graph: MaterialGraph::default(),
                    base_material: PbrMaterial::default(),
                    parameters: vec![ShaderParameter {
                        name: "BaseColorTexture".to_string(),
                        value: ShaderParameterValue::Texture2D(String::new()),
                    }],
                };
                let result = if path.exists() {
                    Err(anyhow::anyhow!("Asset already exists: {}", path.display()))
                } else {
                    serde_json::to_string_pretty(&asset)
                        .map_err(anyhow::Error::from)
                        .and_then(|json| fs::write(&path, json).map_err(anyhow::Error::from))
                };
                match result {
                    Ok(()) => {
                        self.ui_state.material_graph_path = Some(path.clone());
                        self.ui_state.material_graph_asset = Some(asset);
                        self.log
                            .info("Explorer", format!("Created material {}", path.display()));
                    }
                    Err(error) => self
                        .log
                        .error("Explorer", format!("Create material failed: {error}")),
                }
            }
            UiCommand::CreateActorAsset(path) => {
                let path = absolute_path(&unique_actor_asset_path(&path));
                let name = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("NewActor")
                    .strip_suffix(".adactor.json")
                    .unwrap_or("NewActor");
                let actor = Actor::new(name, "AActor");
                let result = if path.exists() {
                    Err(anyhow::anyhow!("Asset already exists: {}", path.display()))
                } else {
                    serde_json::to_string_pretty(&actor)
                        .map_err(anyhow::Error::from)
                        .and_then(|json| fs::write(&path, json).map_err(anyhow::Error::from))
                };
                match result {
                    Ok(()) => {
                        self.pending_actor_editor = Some(ActorEditorDocument {
                            world: World {
                                actors: vec![actor],
                                ..World::new(name)
                            },
                            source: ActorEditorSource::Asset(path.clone()),
                        });
                        self.log.info(
                            "Explorer",
                            format!("Created actor asset {}", path.display()),
                        );
                    }
                    Err(error) => self
                        .log
                        .error("Explorer", format!("Create actor failed: {error}")),
                }
            }
            UiCommand::SaveAsActorAsset(id) => {
                let Some(actor) = self.world.find_actor(id) else {
                    return;
                };
                let folder = self.ui_state.active_project_path.join("Content");
                let path = unique_actor_asset_path(&folder.join(format!("{}.adactor.json", ui::safe_asset_name(&actor.name))));
                let mut template = actor.clone();
                template.prefab_path = None;
                template.root_transform.position = Vec3::ZERO;
                let saved = serde_json::to_string_pretty(&template).map_err(anyhow::Error::from).and_then(|json| {
                    fs::create_dir_all(&folder)?;
                    Ok(fs::write(&path, json)?)
                });
                match saved {
                    Ok(()) => {
                        let name = path.file_name().unwrap_or_default().to_string_lossy();
                        let text = format!("Saved a template. In a script: World.spawn(\"Content/{name}\", x, y, z)");
                        self.log.info("Explorer", text);
                    }
                    Err(error) => self.log.error("Explorer", format!("Could not save the template: {error}")),
                }
                self.scan_assets();
            }
            UiCommand::ImportAssets { sources, folder } => {
                for source in sources {
                    match import_asset(&source, &folder) {
                        Ok(there) => self.log.info("Explorer", format!("Imported {}", there.display())),
                        Err(error) => {
                            let text = format!("Import of {} failed: {error}", source.display());
                            self.log.error("Explorer", text);
                        }
                    }
                }
                self.scan_assets();
            }
            UiCommand::CreateScript(path) => {
                let start = "function BeginPlay(self)\nend\n\nfunction Tick(self, dt)\nend\n";
                if path.exists() {
                    self.log.error("Explorer", format!("Asset already exists: {}", path.display()));
                } else if let Err(error) = fs::write(&path, start) {
                    self.log.error("Explorer", format!("Create script failed: {error}"));
                } else {
                    self.ui_state.script = Some(script_window::ScriptWindow::new(path));
                    self.scan_assets();
                }
            }
            UiCommand::DeleteAsset(path) => {
                let mut meta = path.clone().into_os_string();
                meta.push(".meta");
                match fs::remove_file(&path) {
                    Ok(()) => {
                        let _ = fs::remove_file(meta);
                        self.log.info("Explorer", format!("Deleted {}", path.display()));
                    }
                    Err(error) => self.log.error("Explorer", format!("Delete failed: {error}")),
                }
                self.ui_state.selected_asset = None;
                self.scan_assets();
            }
            UiCommand::SpawnModel(path) => {
                let id = self.ui_state.assets.as_ref().and_then(|assets| assets.id_of(&absolute_path(&path)));
                let Some(id) = id else {
                    self.log.error("Explorer", format!("Not a model of this project: {}", path.display()));
                    return;
                };
                let name = path.file_stem().unwrap_or_default().to_string_lossy();
                let mut actor = Actor::new(name, "AStaticMeshActor");
                actor.root_transform.position = ui::new_place(self.fly_cam.position, self.fly_cam.rotation());
                let mesh = ad_world::StaticMeshComponent {
                    mesh_asset: Some(ad_core::EntityId(id.0)),
                    use_gltf_materials: true,
                    ..Default::default()
                };
                actor.add_component("Mesh", ComponentKind::StaticMesh(mesh));
                self.ui_state.selected_actor = Some(self.world.spawn_actor(actor));
            }
            UiCommand::Pick { from, dir } => {
                let hit = self.scene_renderer.pick(&self.world, from, dir);
                self.ui_state.selected_actor = hit.map(|(id, _)| id);
                if hit.is_some() {
                    self.ui_state.inspector_tab = ui::InspectorTab::Details;
                }
            }
            UiCommand::Duplicate(id) => {
                if let Some(mut actor) = self.world.find_actor(id).cloned() {
                    actor.id = ActorId::new();
                    for component in &mut actor.components {
                        component.id = ComponentId::new();
                    }
                    actor.name.push_str(" copy");
                    actor.root_transform.position += Vec3::new(1.0, 0.0, 0.0);
                    self.ui_state.selected_actor = Some(self.world.spawn_actor(actor));
                }
            }
            UiCommand::Focus => self.focus(),
            UiCommand::SaveActor => self.save_alone(),
            UiCommand::CloseActor => self.close_alone(),
            UiCommand::Rescue(yes) => {
                let Some(file) = self.ui_state.rescued.take() else { return };
                if yes {
                    match World::load_from_file(&file) {
                        Ok(world) => {
                            self.world = world;
                            self.ui_state.selected_actor = None;
                            self.log.info("World", "Brought back the unsaved scene. Save it to keep it.");
                        }
                        Err(error) => self.log.error("World", format!("Could not bring it back: {error}")),
                    }
                }
                let _ = fs::remove_file(file);
            }
            UiCommand::SpawnActorAsset(path) => {
                let result = (|| -> anyhow::Result<Actor> {
                    let json = fs::read_to_string(&path)?;
                    Ok(serde_json::from_str(&json)?)
                })();
                match result {
                    Ok(mut actor) => {
                        actor.id = ad_world::ActorId::new();
                        for component in &mut actor.components {
                            component.id = ComponentId::new();
                        }
                        actor.root_transform.position = ui::new_place(self.fly_cam.position, self.fly_cam.rotation());
                        actor.prefab_path = Some(path.display().to_string());
                        let actor_id = self.world.spawn_actor(actor);
                        self.ui_state.selected_actor = Some(actor_id);
                        self.log
                            .info("Explorer", format!("Added actor from {}", path.display()));
                    }
                    Err(error) => self
                        .log
                        .error("Explorer", format!("Could not add actor: {error}")),
                }
            }
            UiCommand::OpenActorAsset(path) => {
                let path = absolute_path(&path);
                let result = (|| -> anyhow::Result<Actor> {
                    let json = fs::read_to_string(&path)?;
                    Ok(serde_json::from_str(&json)?)
                })();
                match result {
                    Ok(actor) => {
                        self.pending_actor_editor = Some(ActorEditorDocument {
                            world: World {
                                actors: vec![actor],
                                ..World::new("Actor Preview")
                            },
                            source: ActorEditorSource::Asset(path),
                        });
                    }
                    Err(error) => self
                        .log
                        .error("Actor Editor", format!("Could not open actor: {error}")),
                }
            }
            UiCommand::OpenActorInWorld(actor_id) => {
                if let Some(actor) = self.world.find_actor(actor_id).cloned() {
                    self.pending_actor_editor = Some(ActorEditorDocument {
                        world: World {
                            actors: vec![actor],
                            ..World::new("Actor Preview")
                        },
                        source: ActorEditorSource::World {
                            actor_id,
                            scene_path: absolute_path(Path::new(&self.ui_state.world_file_path)),
                        },
                    });
                }
            }
            UiCommand::ApplyMaterialAsset(path) => match read_material_asset(&path) {
                Ok(asset) => {
                    let material = resolve_material_asset(&asset, &path);
                    if let Some(actor_id) = self.ui_state.selected_actor {
                        if let Some(mesh) = self
                            .world
                            .find_actor_mut(actor_id)
                            .and_then(|actor| actor.primary_mesh_mut())
                        {
                            mesh.material = material;
                            self.log
                                .info("Explorer", format!("Applied material {}", path.display()));
                        } else {
                            self.log.warn(
                                "Explorer",
                                "Select an actor with a Static Mesh to apply a material.",
                            );
                        }
                    } else {
                        self.log
                            .warn("Explorer", "Select an actor before applying a material.");
                    }
                }
                Err(error) => self
                    .log
                    .error("Explorer", format!("Could not load material: {error}")),
            },
            UiCommand::OpenMaterialGraph(path) => match read_material_asset(&path) {
                Ok(asset) => {
                    self.ui_state.material_graph_path = Some(path);
                    self.ui_state.material_graph_asset = Some(asset);
                }
                Err(error) => self
                    .log
                    .error("Material", format!("Open graph failed: {error}")),
            },
            UiCommand::SaveMaterialGraph(path, asset) => {
                let result = serde_json::to_string_pretty(&asset)
                    .map_err(anyhow::Error::from)
                    .and_then(|json| fs::write(&path, json).map_err(anyhow::Error::from));
                match result {
                    Ok(()) => self
                        .log
                        .info("Material", format!("Saved {}", path.display())),
                    Err(error) => self.log.error("Material", format!("Save failed: {error}")),
                }
            }
            UiCommand::CreateTerrain => {
                let mut land = create_terrain_actor();
                if let Some(ComponentKind::Terrain(terrain)) = land.components.first().map(|comp| &comp.kind) {
                    // Its hills begin around what the scene has already, instead of burying it.
                    let near = (-20..=20).flat_map(|x| (-20..=20).map(move |z| (x as f32, z as f32)));
                    let top = near.filter_map(|(x, z)| terrain.sample_height_local(x, z)).fold(0.0, f32::max);
                    land.root_transform.position.y = -top - 0.05;
                }
                let actor_id = self.world.spawn_actor(land);
                self.ui_state.selected_actor = Some(actor_id);
                self.ui_state.terrain_edit_mode = true;
                self.log
                    .info("Terrain", "Created a 129x129 UE5-style Landscape.");
            }
            UiCommand::CreateTerrainAsset(path) => {
                let result = if path.exists() {
                    Err(anyhow::anyhow!("Asset already exists: {}", path.display()))
                } else {
                    serde_json::to_string_pretty(&create_terrain_actor())
                        .map_err(anyhow::Error::from)
                        .and_then(|json| fs::write(&path, json).map_err(anyhow::Error::from))
                };
                match result {
                    Ok(()) => self.log.info(
                        "Terrain",
                        format!("Created reusable terrain asset {}", path.display()),
                    ),
                    Err(error) => self
                        .log
                        .error("Terrain", format!("Create terrain asset failed: {error}")),
                }
            }
            UiCommand::ApplyTerrainBrush {
                actor_id,
                local_position,
                kind,
                radius,
                strength,
                falloff,
                invert,
                target_height,
                paint_layer,
            } => {
                if let Some(actor) = self.world.find_actor_mut(actor_id) {
                    for comp in &mut actor.components {
                        if let ComponentKind::Terrain(terrain) = &mut comp.kind {
                            if comp.active {
                                terrain.apply_brush(
                                    local_position,
                                    kind,
                                    radius,
                                    strength,
                                    falloff,
                                    invert,
                                    target_height,
                                    paint_layer,
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    fn open_project(&mut self, path: &Path) -> anyhow::Result<()> {
        let candidate = if path.is_file() {
            path.parent()
                .ok_or_else(|| anyhow::anyhow!("Project file has no parent folder"))?
        } else {
            path
        };
        // A web page has no folders: there the packed game has only a name.
        let on_disk = cfg!(not(target_arch = "wasm32"));
        let root = if on_disk { candidate.canonicalize()? } else { candidate.to_path_buf() };
        anyhow::ensure!(
            files::is_file(&root.join("afterday.project")),
            "No afterday.project file found in {}",
            root.display()
        );

        if on_disk {
            std::env::set_current_dir(&root)?;
        }
        self.load_project_world(&root)?;
        match ad_assets::AssetRegistry::scan(&root) {
            Ok((registry, report)) => {
                let kinds = registry
                    .kind_counts()
                    .iter()
                    .map(|(k, n)| format!("{k:?}={n}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                self.log.info(
                    "Assets",
                    format!(
                        "Indexed {} assets ({kinds}); {} new .meta, {} duplicate GUIDs fixed, {} orphan .meta",
                        report.total,
                        report.new_metas,
                        report.regenerated_duplicates,
                        report.orphan_metas.len()
                    ),
                );
                let mesh_paths: std::collections::HashMap<_, _> = registry
                    .of_kind(ad_assets::AssetKind::Model)
                    .filter_map(|e| registry.path_of(e.id).map(|p| (e.id.0, p)))
                    .collect();
                self.scene_renderer.set_mesh_paths(mesh_paths.clone());
                self.lua_runtime.set_mesh_paths(mesh_paths);
                if !files::packed() {
                    for entry in registry.of_kind(ad_assets::AssetKind::Texture) {
                        let _ = self.asset_loader.request(&registry, entry.id);
                    }
                }
                self.ui_state.set_assets(registry);
            }
            Err(error) => self
                .log
                .error("Assets", format!("Asset scan failed: {error}")),
        }
        if !files::packed() {
            self.remember_project(root.clone());
        }
        self.ui_state.active_project_path = root.clone();
        self.ui_state.active_project_name = files::read_to_string(&root.join("afterday.project"))?
            .trim()
            .to_string();
        self.ui_state.project_manager_open = false;
        self.ui_state.project_manager_message.clear();
        self.ui_state.new_project.clear();
        self.ui_state.known = Default::default();
        self.ui_state.browser = None;
        self.ui_state.script = None;
        self.ui_state.rescued = Some(self.rescue_file()).filter(|file| !self.game_only && file.is_file());
        self.ui_state.icons.forget_projects();
        self.project_icon = icons::of_project(&root);
        self.refresh_window_identity();
        self.game
            .open_project(&self.egui_ctx, &root, &self.ui_state.active_project_name, &mut self.log);
        self.ui_state.project_has_menu = self.game.has_menu();
        self.audio_runtime.set_master_volume(self.game.volume());
        Ok(())
    }

    fn create_project(&mut self, path: &Path, template: projects::Template) -> anyhow::Result<()> {
        let root = if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.engine_root.join(path)
        };
        fs::create_dir_all(&root)?;
        let root = root.canonicalize()?;
        let manifest = root.join("afterday.project");
        anyhow::ensure!(
            !manifest.exists(),
            "Project already exists in {}",
            root.display()
        );
        anyhow::ensure!(
            fs::read_dir(&root)?.next().is_none(),
            "Choose an empty folder for the new project"
        );

        // Start new projects with an empty user content folder.
        fs::create_dir_all(root.join("Content"))?;
        fs::create_dir_all(root.join("Scenes"))?;

        let project_name = root
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("New Project");
        fs::write(&manifest, project_name)?;
        let world_path = root.join("Scenes/Untitled.adworld.json");
        template.world(project_name).save_to_file(&world_path)?;

        self.open_project(&root)
    }

    fn load_project_world(&mut self, root: &Path) -> anyhow::Result<()> {
        let current_scene = root.join("Scenes/Untitled.adworld.json");
        let legacy_scene = root.join("assets/worlds/default_level.adworld.json");
        let first_scene = files::list(&root.join("Scenes"))
            .into_iter()
            .find(|path| path.to_string_lossy().ends_with(".adworld.json"));
        let scene_path = if files::is_file(&current_scene) {
            current_scene
        } else if files::is_file(&legacy_scene) {
            legacy_scene
        } else if let Some(first) = first_scene {
            first
        } else {
            current_scene
        };
        let content_path = if files::is_dir(&root.join("Content")) {
            PathBuf::from("Content")
        } else if files::is_dir(&root.join("assets")) {
            PathBuf::from("assets")
        } else {
            fs::create_dir_all(root.join("Content"))?;
            PathBuf::from("Content")
        };
        self.lua_runtime.reset(&mut self.world, &mut self.log);
        self.audio_runtime.stop_all();
        self.world = if files::is_file(&scene_path) {
            World::load_from_file(&scene_path)?
        } else {
            let project_name = root
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("UntitledProject");
            let world = World::new(project_name);
            fs::create_dir_all(scene_path.parent().unwrap_or(root))?;
            world.save_to_file(&scene_path)?;
            world
        };
        self.ui_state.selected_actor = self.world.actors.first().map(|actor| actor.id);
        self.ui_state.world_file_path = scene_path.display().to_string();
        self.ui_state.content_browser_path = content_path;
        self.ui_state.selected_asset = None;
        Ok(())
    }

    fn remember_project(&mut self, path: PathBuf) {
        self.ui_state
            .recent_projects
            .retain(|recent| recent != &path);
        self.ui_state.recent_projects.insert(0, path);
        self.ui_state.recent_projects.truncate(12);
        if let Some(recent_file) = recent_projects_file() {
            if let Some(parent) = recent_file.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let contents = self
                .ui_state
                .recent_projects
                .iter()
                .map(|path| path.display().to_string())
                .collect::<Vec<_>>()
                .join("\n");
            let _ = fs::write(recent_file, contents);
        }
    }

    /// The tester's camera, and how the renderer is to draw this picture.
    #[cfg(feature = "debug_tools")]
    fn debug_view(&mut self, camera: CameraView, dt: f32) -> CameraView {
        let held: Vec<String> = self.egui_ctx.input(|i| i.keys_down.iter().map(|key| screen::key_name(*key)).collect());
        let push = self.touch.stick().map(|(push, _)| push);
        let camera = self.debug.camera(camera, push, self.debug.turn(&self.egui_ctx), |key| held.iter().any(|k| k == key), dt);
        self.scene_renderer.debug = self.debug.options();
        if !self.debug.wants_gpu_times() {
            self.scene_renderer.timer = None;
            self.debug.gpu_times.clear();
        } else if self.scene_renderer.timer.is_none() {
            self.scene_renderer.timer = ad_render::gpu_timer::GpuTimer::new(&self.device, &self.queue);
        }
        if self.debug.wants_colliders() {
            let shapes = self.lua_runtime.debug_colliders();
            self.debug.colliders = shapes.into_iter().map(|c| (c.center, c.half_extents, c.trigger)).collect();
        }
        camera
    }

    /// A frame with the testers' menu is drawn: what it took, and what the tester wants.
    #[cfg(feature = "debug_tools")]
    fn after_debug_menu(&mut self, picture: [u32; 2]) {
        if let Some(timer) = &self.scene_renderer.timer {
            self.debug.gpu_times.clear();
            self.debug.gpu_times.extend_from_slice(timer.times());
        }
        let facts = &mut self.debug.facts;
        facts.picture = picture;
        facts.window = [self.surface_config.width, self.surface_config.height];
        facts.actors = self.world.actors.len();
        facts.mobile = self.scene_renderer.mobile;
        facts.lua_mb[1] = self.lua_runtime.memory() as f32 / 1e6;
        if let Some(screen) = self.game.debug_screen() {
            facts.lua_mb[0] = screen.memory() as f32 / 1e6;
            for (index, value) in self.debug.take_used() {
                screen.use_tool(index, value);
            }
            if self.debug.wants_tools() {
                self.debug.set_tools(screen.tools(&mut self.log));
            }
        }
        if let Some(mute) = self.debug.take_mute() {
            self.audio_runtime.set_master_volume(if mute { 0.0 } else { self.game.volume() });
        }
        let dt = self.debug.since_last_frame();
        self.debug.frame(dt, self.perf.parts());
    }

    /// Big and dark for fingers, as usual for a mouse.
    fn dress(&mut self) {
        if self.game_only {
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        ad_core::set_by_touch(self.ui_state.settings.touch);
        let wanted = (self.ui_state.settings.touch, self.ui_state.settings.scale);
        if self.dressed != Some(wanted) {
            self.dressed = Some(wanted);
            self.ui_state.tablet.gestures.clear();
            tablet::dress(&self.egui_ctx, wanted.0, wanted.1);
        }
    }

    /// Nobody touches the tablet and nothing moves: it need not draw as often as it can.
    fn agent_is_busy(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        return self.ui_state.agent.is_busy();
        #[cfg(target_arch = "wasm32")]
        false
    }

    /// Also what has to follow a command that puts another scene in place.
    fn run_command(&mut self, cmd: UiCommand) {
        let replaces_world = matches!(
            cmd,
            UiCommand::StopPlay
                | UiCommand::LoadWorld(_)
                | UiCommand::ResetShowcase
                | UiCommand::OpenProject(_)
                | UiCommand::CreateProject(..)
                | UiCommand::Rescue(true)
                | UiCommand::CreateSceneAsset(_)
        );
        self.execute_command(cmd);
        if replaces_world {
            self.ui_state.history.reset(&self.world);
        }
    }

    fn is_idle(&self) -> bool {
        cfg!(target_os = "android")
            && !self.game_only
            && !self.world.is_playing
            // A finger that holds the stick or a key says nothing while it lies still.
            && self.editor_fingers.is_empty()
            && !self.agent_is_busy()
            && !self.ui_state.tablet.keyboard.is_held()
            && self.last_input.elapsed().as_secs_f32() > 2.0
    }

    fn render_frame(&mut self) {
        // In the background there is nothing to draw on, and the game waits.
        if self.surface.is_none() {
            return;
        }
        let now = Instant::now();
        let whole_dt = (now - self.last_frame).as_secs_f32();
        let dt = whole_dt.clamp(0.0001, 0.1);
        self.last_frame = now;
        self.ui_state.frame_ms = self.ui_state.frame_ms * 0.9 + (dt * 1000.0) * 0.1;
        self.ui_state.fps = 1000.0 / self.ui_state.frame_ms.max(0.01);
        self.ui_state.profile_ms = dt * 1000.0;
        self.game
            .set_frame_stats(self.ui_state.fps, self.ui_state.frame_ms);
        self.lua_runtime
            .set_frame_stats(self.ui_state.fps, self.ui_state.frame_ms);
        self.poll_assets();
        #[cfg(not(target_arch = "wasm32"))]
        self.follow_github();
        self.dress();

        self.perf.start();
        ad_core::tasks::do_some();
        console::collect(&mut self.log);
        self.update_fly_camera(dt);
        #[cfg(not(feature = "debug_tools"))]
        let (input, game_dt) = (&self.input, dt);
        #[cfg(feature = "debug_tools")]
        let nothing = InputState::default();
        #[cfg(feature = "debug_tools")]
        let (input, game_dt) = {
            let flies = self.debug.flies();
            self.game.hold.all = flies || (self.debug.is_open() && self.egui_ctx.egui_wants_keyboard_input());
            self.game.hold.cursor = flies || self.debug.is_open();
            self.game.hold.pace = self.debug.pace();
            (if flies { &nothing } else { &self.input }, self.debug.game_time(dt))
        };
        self.game.step(
            &mut self.world,
            &mut self.lua_runtime,
            input,
            &mut self.log,
            self.start_time.elapsed().as_secs_f64(),
            game_dt,
        );
        self.perf.end(perf::WORLD);
        self.ui_state.hud_lines = self.game.hud_lines(&self.world, &self.lua_runtime);
        // Consumed by this tick; do not replay it if the frame is skipped below.
        self.input.clear_frame_deltas();
        self.follow_game_mouse();
        self.hold_screen_mouse();

        let [mut vw, mut vh] = self.ui_state.desired_viewport_size;
        // As many pixels as the GPU fills in time. A phone starts with few, and fewer still on low
        // quality, where the game asks for no smoothing.
        let screen_rows = vh;
        if self.game_only || IN_HAND {
            let first = match (IN_HAND, self.game.smooth_picture()) {
                (true, true) => 720,
                (true, false) => 540,
                (false, _) => u32::MAX,
            };
            let rows = self.rows.get(screen_rows, first);
            (vw, vh) = ((vw * rows / vh.max(1)).max(1), rows);
        }
        #[cfg(feature = "debug_tools")]
        if let Some(rows) = self.debug.rows() {
            let [w, h] = self.ui_state.desired_viewport_size;
            (vw, vh) = ((w * rows / h.max(1)).max(1), rows);
        }
        if self.scene_renderer.ensure_size(&self.device, vw, vh) {
            if let Some(tex_id) = self.ui_state.viewport_texture_id {
                self.egui_renderer.update_egui_texture_from_wgpu_texture(
                    &self.device,
                    self.scene_renderer.output_view(),
                    wgpu::FilterMode::Linear,
                    tex_id,
                );
            }
        }

        if self.misfit {
            self.resize(self.surface_config.width, self.surface_config.height);
        }
        let Some(surface) = self.surface.as_ref().filter(|_| !self.misfit) else {
            return;
        };
        let output_frame = match surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame)
            | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => frame,
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.resize(self.surface_config.width, self.surface_config.height);
                return;
            }
            wgpu::CurrentSurfaceTexture::Timeout
            | wgpu::CurrentSurfaceTexture::Occluded
            | wgpu::CurrentSurfaceTexture::Validation => {
                // Nobody sees the game. Without a display to wait for it would run flat out.
                #[cfg(not(target_arch = "wasm32"))]
                std::thread::sleep(std::time::Duration::from_millis(15));
                return;
            }
        };

        // Waiting for the screen, which also means waiting for the GPU.
        self.perf.end(perf::PRESENT);
        let surface_view = output_frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());

        let camera = if self.world.is_playing && self.ui_state.use_gameplay_camera_in_play {
            if let Some((pos, rot, fov_deg, near_plane, far_plane)) =
                self.world.active_camera_transform()
            {
                CameraView {
                    position: pos,
                    rotation: rot,
                    fov_deg,
                    near_plane,
                    far_plane,
                }
            } else {
                CameraView {
                    position: self.fly_cam.position,
                    rotation: self.fly_cam.rotation(),
                    fov_deg: self.fly_cam.fov_deg,
                    near_plane: 0.1,
                    far_plane: 450.0,
                }
            }
        } else {
            CameraView {
                position: self.fly_cam.position,
                rotation: self.fly_cam.rotation(),
                fov_deg: self.fly_cam.fov_deg,
                near_plane: 0.1,
                far_plane: 450.0,
            }
        };

        #[cfg(feature = "debug_tools")]
        let camera = self.debug_view(camera, dt);
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("MainFrameEncoder"),
            });

        self.audio_runtime.update(
            &mut self.world,
            camera.position,
            camera.rotation,
            self.game.level_is_running(),
        );
        self.audio_runtime.set_music(self.game.music());
        self.audio_runtime.set_loops(self.game.loops());
        self.audio_runtime.set_voice_volume(self.game.voice_volume());
        for (slot, packet) in self.game.take_voices() {
            self.audio_runtime.hear_voice(slot, &packet);
        }
        for heard in self.game.net().take_heard() {
            self.audio_runtime
                .hear_stream(heard.speaker, ad_lua::net::Heard::RATE, &heard.samples);
        }
        self.audio_runtime
            .place_streams(&self.game.net().speakers(), camera.position);
        self.scene_renderer
            .ensure_custom_meshes(&self.device, &self.world);
        if self.ui_state.show_physics_debug {
            self.scene_renderer.debug_boxes = self
                .lua_runtime
                .debug_colliders()
                .into_iter()
                .map(|c| (c.center, c.half_extents, c.trigger))
                .collect();
        } else {
            self.scene_renderer.debug_boxes.clear();
        }
        let time = self.start_time.elapsed().as_secs_f32();
        #[cfg(feature = "debug_tools")]
        let time = self.debug.scene_time(time);
        let mut raw_input = self.egui_state.take_egui_input(&self.window);
        if ad_core::by_touch() {
            let plays = self.fingers_play();
            self.touch.set_layout(if plays { self.game.touch_layout() } else { touch::Layout::None });
            self.touch.over = self.ui_state.tablet.stop.into_iter().collect();
            #[cfg(feature = "debug_tools")]
            {
                if self.debug.flies() {
                    self.touch.set_layout(debug_menu::flight_layout(self.egui_ctx.content_rect()));
                }
                self.touch.over.extend(self.debug.places());
            }
            self.follow_touch_keys();
        }
        self.game.stick = self.touch.stick();
        raw_input.events.extend(self.touch.take_events());
        let clipboard = || copied_text(&mut self.egui_state);
        raw_input.events.extend(self.ui_state.tablet.keyboard.take_events(clipboard));
        #[cfg(not(target_arch = "wasm32"))]
        if !self.game_only {
            self.ui_state.agent.take_input(&mut raw_input);
        }
        let touch = &self.touch;
        #[cfg(feature = "debug_tools")]
        let (debug, perf, captured) = (&mut self.debug, &self.perf, self.mouse_captured || self.screen_holds_mouse);
        // What the menu draws over the scene has to fit this very picture.
        #[cfg(feature = "debug_tools")]
        let (in_turn, level_look) = (debug.draws_on_the_scene(), debug.dress(&mut self.world));
        #[cfg(not(feature = "debug_tools"))]
        let in_turn = false;
        let mut pending_cmd = UiCommand::None;
        let mut full_output = if self.game_only {
            // The scripts of the screens and the 3D scene are the two long jobs of a frame,
            // and neither needs the other: each gets a core of its own.
            let (renderer, world, queue) = (&mut self.scene_renderer, &self.world, &self.queue);
            let encoder = &mut encoder;
            let mut draw = || renderer.render_world(queue, encoder, world, &camera, time);
            let screens = |_seen: Option<&AfterDayRenderer>| {
                self.egui_ctx.run_ui(raw_input, |ui| {
                    #[cfg(feature = "debug_tools")]
                    {
                        self.game.hold.mouse = !captured && debug.takes(ui.ctx());
                    }
                    draw_game_window(
                        ui,
                        world,
                        &mut self.ui_state,
                        &mut self.log,
                        &mut self.game,
                    );
                    touch.draw(ui.ctx(), ui.ctx().content_rect());
                    #[cfg(feature = "debug_tools")]
                    {
                        if let Some(renderer) = _seen {
                            debug.seen.clone_from(&renderer.seen);
                        }
                        debug.draw(ui.ctx(), &self.log, perf.text());
                    }
                })
            };
            if in_turn || cfg!(target_arch = "wasm32") {
                draw();
                screens(Some(&*renderer))
            } else {
                std::thread::scope(|scope| {
                    scope.spawn(draw);
                    screens(None)
                })
            }
        } else {
            if !self.ui_state.project_manager_open {
                self.scene_renderer
                    .render_world(&self.queue, &mut encoder, &self.world, &camera, time);
            }
            self.egui_ctx.run_ui(raw_input, |ui| {
                pending_cmd = draw_editor_ui(
                    ui,
                    &mut self.world,
                    &mut self.ui_state,
                    &mut self.log,
                    &camera,
                    &mut self.game,
                );
                touch.draw(ui.ctx(), ui.ctx().content_rect());
            })
        };
        #[cfg(feature = "debug_tools")]
        {
            self.world.environment = level_look;
            if !in_turn {
                self.debug.seen.clone_from(&self.scene_renderer.seen);
            }
        }
        self.ui_state.drawn_instances = self.scene_renderer.stats_drawn;
        self.ui_state.culled_instances = self.scene_renderer.stats_culled;
        self.ui_state.lod_counts = self.scene_renderer.stats_lod;

        self.perf.end(perf::SCREEN);
        // A field where text can be typed has the focus.
        let field = self.egui_ctx.memory(|memory| memory.focused());
        let typed = field.is_some_and(|id| egui::TextEdit::load_state(&self.egui_ctx, id).is_some());
        self.ui_state.tablet.keyboard.follow(typed);
        let output = &mut full_output.platform_output;
        if cfg!(target_os = "android") && !self.game_only && self.ui_state.settings.keyboard {
            // Two keyboards would be one too many.
            output.ime = None;
        }
        #[cfg(target_os = "android")]
        for command in &output.commands {
            if let egui::OutputCommand::CopyText(text) = command {
                android::copy_text(text);
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        self.ui_state.agent.saw(full_output.platform_output.accesskit_update.take());
        // Or the shape of the pointer would bring it back while it is used for looking around.
        if self.rmb_held && !ad_core::by_touch() {
            full_output.platform_output.cursor_icon = egui::CursorIcon::None;
        }
        self.egui_state
            .handle_platform_output(&self.window, full_output.platform_output);
        #[cfg(not(target_arch = "wasm32"))]
        if self.ui_state.agent.wants_to_paste() {
            self.ui_state.agent.paste(copied_text(&mut self.egui_state));
        }
        #[cfg(not(target_arch = "wasm32"))]
        if self.ui_state.github.wants_to_paste() {
            self.ui_state.github.paste(copied_text(&mut self.egui_state));
        }

        let screen_descriptor = egui_wgpu::ScreenDescriptor {
            size_in_pixels: [self.surface_config.width, self.surface_config.height],
            pixels_per_point: full_output.pixels_per_point,
        };

        for (id, deltas) in &full_output.textures_delta.set {
            for delta in deltas {
                self.egui_renderer
                    .update_texture(&self.device, &self.queue, *id, delta);
            }
        }

        let paint_jobs = self
            .egui_ctx
            .tessellate(full_output.shapes, full_output.pixels_per_point);

        let extra_cmds = self.egui_renderer.update_buffers(
            &self.device,
            &self.queue,
            &mut encoder,
            &paint_jobs,
            &screen_descriptor,
        );

        {
            let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("EguiPass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &surface_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                #[cfg(feature = "debug_tools")]
                timestamp_writes: self.scene_renderer.timer.as_ref().and_then(|t| t.pass("Interfejs")),
                #[cfg(not(feature = "debug_tools"))]
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            let mut static_pass = pass.forget_lifetime();
            self.egui_renderer
                .render(&mut static_pass, &paint_jobs, &screen_descriptor);
        }
        #[cfg(feature = "debug_tools")]
        self.scene_renderer.end_frame(&mut encoder);

        for id in &full_output.textures_delta.free {
            self.egui_renderer.free_texture(id);
        }
        full_output.textures_delta.clear();

        self.perf.end(perf::INTERFACE);
        let mut cmd_bufs = extra_cmds;
        cmd_bufs.push(encoder.finish());
        self.queue.submit(cmd_bufs);
        self.queue.present(output_frame);
        // DirectX refuses to resize the picture while anything still holds on to a part of it, and
        // the game may ask for that below.
        drop(surface_view);
        self.perf.end(perf::PRESENT);
        // The browser decides when it draws.
        let limit = self.game.fps_limit();
        #[cfg(feature = "debug_tools")]
        let limit = self.debug.fps_limit().unwrap_or(limit);
        let limit = if cfg!(target_arch = "wasm32") { 0 } else { limit };
        #[cfg(feature = "debug_tools")]
        let own_rows = self.debug.rows().is_some();
        #[cfg(not(feature = "debug_tools"))]
        let own_rows = false;
        // Not after a pause, as in the background.
        if !own_rows && whole_dt < 1.0 && !self.is_idle() && !self.ui_state.project_manager_open {
            self.rows.frame(screen_rows, whole_dt, self.perf.busy(), limit);
        }
        self.perf.frame([vw, vh]);
        #[cfg(feature = "debug_tools")]
        self.after_debug_menu([vw, vh]);

        let requests = self
            .game
            .obey(&mut self.world, &mut self.lua_runtime, &mut self.log);
        for request in requests {
            match request {
                Request::Quit if self.game_only => self.quit = true,
                Request::Quit => pending_cmd = UiCommand::StopPlay,
                Request::Copy(text) => self.egui_ctx.copy_text(text),
                Request::Volume(volume) => self.audio_runtime.set_master_volume(volume),
                Request::Fullscreen(on) => self.set_fullscreen(on),
                Request::Vsync(on) => self.set_vsync(on),
                Request::Sound(file, volume, pitch) => {
                    self.audio_runtime.play_once_at(&file, volume, pitch)
                }
                Request::SfxVolume(volume) => self.audio_runtime.set_sfx_volume(volume),
                Request::MusicVolume(volume) => self.audio_runtime.set_music_volume(volume),
            }
        }
        if self.world.is_playing {
            let stepped = self.world.actors.iter().any(|actor| {
                actor.components.iter().any(|comp| {
                    matches!(&comp.kind, ad_world::ComponentKind::Player(player) if player.stepped)
                })
            });
            if stepped {
                let path = "Content/Audio/footstep.wav";
                if std::path::Path::new(path).is_file() {
                    self.audio_runtime.play_once(path, 0.45);
                }
            }
        }
        if limit > 0 {
            let target = std::time::Duration::from_secs_f32(1.0 / limit as f32);
            let spent = self.last_frame.elapsed();
            if spent < target {
                std::thread::sleep(target - spent);
            }
        }
        if self.game_only {
            // There is no log panel to show them.
            let new = (self.log.pushed - self.printed) as usize;
            let old = self.log.entries.len().saturating_sub(new);
            for entry in &self.log.entries[old..] {
                if cfg!(target_arch = "wasm32") {
                    log::info!("[{}] {}", entry.source, entry.message);
                }
                eprintln!("[{}] {}", entry.source, entry.message);
                console::note(&format!("[{}] {}", entry.source, entry.message));
            }
            self.printed = self.log.pushed;
        }

        // Undo/redo: record settled edits, then handle shortcuts.
        if !self.world.is_playing && !self.ui_state.project_manager_open {
            let busy = self
                .egui_ctx
                .input(|i| i.pointer.any_down() || i.pointer.is_decidedly_dragging())
                || self.egui_ctx.egui_wants_keyboard_input();
            if !busy {
                self.ui_state.history.observe(&self.world);
                if matches!(pending_cmd, UiCommand::None) {
                    let (undo, redo) = self.egui_ctx.input(|i| {
                        let z = i.key_pressed(egui::Key::Z);
                        (
                            i.modifiers.command && !i.modifiers.shift && z,
                            i.modifiers.command
                                && ((i.modifiers.shift && z) || i.key_pressed(egui::Key::Y)),
                        )
                    });
                    if undo {
                        pending_cmd = UiCommand::Undo;
                    } else if redo {
                        pending_cmd = UiCommand::Redo;
                    }
                }
            }
        }

        self.run_command(pending_cmd);
        #[cfg(not(target_arch = "wasm32"))]
        {
            // It is taken out, so that its tools can have the whole editor.
            let mut agent = std::mem::take(&mut self.ui_state.agent);
            agent.step(self);
            self.ui_state.agent = agent;
        }
    }

    fn apply_history_world(&mut self, restored: Option<World>, label: &str) {
        match restored {
            Some(world) => {
                self.world = world;
                if self
                    .ui_state
                    .selected_actor
                    .is_some_and(|id| self.world.find_actor(id).is_none())
                {
                    self.ui_state.selected_actor = None;
                }
                self.log.info("World", label.to_string());
            }
            None => self
                .log
                .info("World", format!("Nothing to {}.", label.to_lowercase())),
        }
    }
}

/// Writes an actor back to where it came from. `world` is the scene that is open, from `active`.
fn save_actor(actor: Actor, source: &ActorEditorSource, active: &Path, world: &mut World) -> anyhow::Result<String> {
    match source {
        ActorEditorSource::World { actor_id, scene_path } => {
            let editing_active_scene = active == scene_path;
            let mut scene = if editing_active_scene { world.clone() } else { World::load_from_file(scene_path)? };
            let existing = scene
                .find_actor_mut(*actor_id)
                .ok_or_else(|| anyhow::anyhow!("Actor is no longer in this scene"))?;
            *existing = actor;
            scene.save_to_file(scene_path)?;
            if editing_active_scene {
                *world = scene;
            }
            Ok(format!("Saved actor to scene {}", scene_path.display()))
        }
        ActorEditorSource::Asset(path) => {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(path, serde_json::to_string_pretty(&actor)?)?;
            Ok(format!("Saved actor asset {}", path.display()))
        }
    }
}

fn read_material_asset(path: &Path) -> anyhow::Result<MaterialAsset> {
    let json = fs::read_to_string(path)?;
    if let Ok(asset) = serde_json::from_str::<MaterialAsset>(&json) {
        return Ok(asset);
    }
    let legacy: PbrMaterial = serde_json::from_str(&json)?;
    let name = path
        .file_stem()
        .and_then(|name| name.to_str())
        .unwrap_or("ImportedMaterial")
        .to_string();
    Ok(MaterialAsset {
        name,
        shader: "PBR".to_string(),
        graph: MaterialGraph::from_material(&legacy),
        parameters: vec![ShaderParameter {
            name: "BaseColorTexture".to_string(),
            value: ShaderParameterValue::Texture2D(
                legacy.base_color_texture.clone().unwrap_or_default(),
            ),
        }],
        base_material: legacy,
    })
}

fn resolve_material_asset(asset: &MaterialAsset, asset_path: &Path) -> PbrMaterial {
    let mut material = asset.compiled_material();
    let Some(texture_path) = material.base_color_texture.as_deref() else {
        return material;
    };
    let texture_path = Path::new(texture_path);
    if texture_path.is_absolute() || texture_path.exists() {
        return material;
    }

    // Let asset references be relative to either the material folder or the
    // project root, which keeps materials portable when the project moves.
    if let Some(resolved) = asset_path
        .parent()
        .into_iter()
        .flat_map(Path::ancestors)
        .map(|parent| parent.join(texture_path))
        .find(|candidate| candidate.is_file())
    {
        material.base_color_texture = Some(resolved.to_string_lossy().into_owned());
    }
    material
}

fn unique_actor_asset_path(path: &Path) -> PathBuf {
    if !path.exists() {
        return path.to_path_buf();
    }
    let stem = path
        .file_name()
        .and_then(|name| name.to_str())
        .and_then(|name| name.strip_suffix(".adactor.json"))
        .unwrap_or("NewActor");
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let mut suffix = 2_u32;
    loop {
        let candidate = parent.join(format!("{stem}_{suffix}.adactor.json"));
        if !candidate.exists() {
            return candidate;
        }
        suffix = suffix.saturating_add(1);
    }
}

/// Copies a file into the project's content.
fn import_asset(source: &Path, folder: &Path) -> anyhow::Result<PathBuf> {
    anyhow::ensure!(source.is_file(), "Source file does not exist");
    let project_root = std::env::current_dir()?;
    let content = if project_root.join("Content").is_dir() { "Content" } else { "assets" };
    let assets_root = project_root.join(content).canonicalize()?;
    let folder = folder.canonicalize()?;
    anyhow::ensure!(
        folder.starts_with(&assets_root),
        "Assets can only be imported into the project assets folder"
    );
    let name = source.file_name().ok_or_else(|| anyhow::anyhow!("Source has no file name"))?;
    let destination = folder.join(name);
    anyhow::ensure!(!destination.exists(), "An asset with that name already exists");
    fs::copy(source, &destination)?;
    Ok(destination)
}

fn absolute_path(path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().unwrap_or_default().join(path)
    }
}

fn create_terrain_actor() -> Actor {
    let mut terrain = Actor::new("Landscape", "ALandscape").with_tag("Terrain");
    terrain.add_component(
        "Terrain",
        ComponentKind::Terrain(TerrainComponent::default()),
    );
    terrain
}

fn recent_projects_file() -> Option<PathBuf> {
    if cfg!(target_arch = "wasm32") {
        return None;
    }
    Some(settings::folder()?.join("recent_projects.txt"))
}

fn load_recent_projects() -> Vec<PathBuf> {
    let Some(path) = recent_projects_file() else {
        return Vec::new();
    };
    let Ok(contents) = fs::read_to_string(path) else {
        return Vec::new();
    };
    contents
        .lines()
        .map(PathBuf::from)
        .filter_map(|path| path.canonicalize().ok())
        .filter(|path| path.join("afterday.project").is_file())
        .take(12)
        .collect()
}

struct AppRunner {
    app: Option<GpuApp>,
    /// Made before the window, where that takes a while and nothing may wait.
    gpu: Option<Gpu>,
    options: Options,
}

impl AppRunner {
    /// Ends the game and takes the window apart. Must happen while the event loop still lives:
    /// the clipboard of a Wayland window crashes if it outlives the connection.
    fn finish(&mut self) {
        if let Some(mut app) = self.app.take() {
            app.game
                .finish(&mut app.world, &mut app.lua_runtime, &mut app.log);
            // The last save must reach the server.
            app.game.net().finish(std::time::Duration::from_secs(5));
            // Dropping the app leaves an open room, before the online service is switched off.
        }
    }
}

/// `afterday_editor [project folder] [--play] [--local] [--console] [--mobile-renderer] [--touch]`
#[derive(Default)]
struct Options {
    project: Option<PathBuf>,
    /// Run the game instead of editing it.
    play: bool,
    /// Try out a game for several players in several windows of this computer.
    local: bool,
    /// Have the developer console even in a released game.
    console: bool,
    /// Draw as on a phone, in few passes: kinder to the graphics of Apple's chips and others
    /// built like a tablet's. Edges are not smoothed. Phones always draw this way.
    mobile_renderer: bool,
    /// Begin with the editor for fingers, in which a mouse is one too.
    touch: bool,
}

impl Options {
    fn from_command_line() -> anyhow::Result<Self> {
        let mut options = Self::default();
        // A game that is given to players lies next to this program: `Game.pak` beside
        // `Game.exe`. Then nothing has to be typed: starting the program starts the game.
        let program = std::env::current_exe()?;
        let folder = program.parent().unwrap_or(Path::new("")).to_path_buf();
        let archive = program.with_extension("pak");
        if files::FOR_ONE_GAME || archive.is_file() {
            files::mount(&archive, &folder)
                .map_err(|error| anyhow::anyhow!("{}: {error}", archive.display()))?;
        }
        if files::is_file(&folder.join("afterday.project")) {
            options.project = Some(folder);
            options.play = true;
        }
        for argument in std::env::args_os().skip(1) {
            match argument.to_str() {
                Some("--play") => options.play = true,
                Some("--local") => options.local = true,
                Some("--console") => options.console = true,
                Some("--mobile-renderer") => options.mobile_renderer = true,
                Some("--touch") => options.touch = true,
                _ if files::packed() => {}
                _ => options.project = Some(argument.into()),
            }
        }
        Ok(options)
    }

    /// The name and the icon of the game that is about to start, if it is one.
    fn game_identity(&self) -> Option<(String, Option<image::RgbaImage>)> {
        let project = self.project.as_deref().filter(|_| self.play)?;
        let name = files::read_to_string(&project.join("afterday.project")).ok()?;
        Some((name.trim().to_string(), icons::of_project(project)))
    }
}

impl ApplicationHandler for AppRunner {
    // The window must go while the event loop lives: dropping it later crashes on Wayland.
    fn exiting(&mut self, _: &ActiveEventLoop) {
        self.finish();
    }

    fn suspended(&mut self, event_loop: &ActiveEventLoop) {
        event_loop.set_control_flow(ControlFlow::Wait);
        if let Some(app) = self.app.as_mut() {
            app.touch.clear(egui::Rect::ZERO);
            app.editor_fingers.clear();
            app.ui_state.tablet.gestures.clear();
            app.keep_unsaved_work();
            app.input.pressed_keys.clear();
            app.surface = None;
            app.game.pause();
            app.game.hide(&mut app.world, &mut app.log);
            app.audio_runtime.set_master_volume(0.0);
        }
    }

    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(app) = self.app.as_mut() {
            if app.surface.is_none() {
                event_loop.set_control_flow(ControlFlow::Poll);
                match app.instance.create_surface(app.window.clone()) {
                    Ok(surface) => app.surface = Some(surface),
                    Err(error) => log::error!("No surface: {error}"),
                }
                // A window that does not know its size yet has the one from before: a surface must
                // not stay without any.
                let size = app.window.inner_size();
                let old = &app.surface_config;
                let (width, height) = if size.width == 0 || size.height == 0 {
                    (old.width, old.height)
                } else {
                    (size.width, size.height)
                };
                app.resize(width, height);
                app.last_frame = Instant::now();
                app.last_input = Instant::now();
                // Perhaps the user has just allowed the editor to see the files.
                app.ui_state.known = Default::default();
                app.audio_runtime.set_master_volume(app.game.volume());
            }
            return;
        }
        // Loading takes a few seconds, and a game never shows the engine's name meanwhile.
        let (title, icon) = self
            .options
            .game_identity()
            .unwrap_or(("AfterDay Engine".to_string(), None));
        let attrs = WindowAttributes::default()
            .with_title(title);
        #[cfg(target_arch = "wasm32")]
        let attrs = web::on_page(attrs);
        #[cfg(not(target_arch = "wasm32"))]
        let attrs = attrs.with_inner_size(winit::dpi::LogicalSize::new(1600.0, 960.0));
        let window = Arc::new(
            event_loop
                .create_window(attrs)
                .expect("Failed to create window"),
        );
        icons::set_window_icon(&window, &icon.unwrap_or_else(icons::engine));
        if !self.options.play {
            ad_render::pick::keep_shapes();
        }
        let mut app = GpuApp::new(window, self.gpu.take()).expect("Failed to initialize AfterDay Engine");
        app.scene_renderer.mobile |= self.options.mobile_renderer;
        app.ui_state.settings.touch |= self.options.touch;
        app.game.local_only = self.options.local;
        // The phone would have to ask for the microphone first.
        app.game.may_listen = !IN_HAND;
        app.game.console.allowed = self.options.console || cfg!(any(debug_assertions, feature = "debug_tools"));
        if let Some(project) = &self.options.project {
            app.game_only = self.options.play;
            match app.open_project(project) {
                Ok(()) if self.options.play => {
                    app.set_fullscreen(app.game.fullscreen() && !self.options.local);
                    app.set_vsync(app.game.vsync());
                    app.execute_command(UiCommand::StartGame);
                }
                Ok(()) => {}
                Err(error) => {
                    app.game_only = false;
                    app.log
                        .error("Project", format!("Could not open project: {error}"));
                    app.ui_state.project_manager_message = error.to_string();
                }
            }
        }
        self.app = Some(app);
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let Some(app) = self.app.as_mut() else {
            return;
        };

        let is_actor_editor = app
            .actor_editor
            .as_ref()
            .is_some_and(|editor| editor.window.id() == id);
        if is_actor_editor {
            let mut save_requested = false;
            if let Some(editor) = app.actor_editor.as_mut() {
                let _ = editor.egui_state.on_window_event(&editor.window, &event);
                match event {
                    WindowEvent::CloseRequested => app.actor_editor = None,
                    WindowEvent::Resized(size) => {
                        editor.resize(&app.device, size.width, size.height)
                    }
                    WindowEvent::RedrawRequested => {
                        save_requested = editor.render_frame(
                            &app.device,
                            &app.queue,
                            app.start_time.elapsed().as_secs_f32(),
                        );
                        editor.window.request_redraw();
                    }
                    _ => {}
                }
            }
            if save_requested {
                app.save_actor_editor();
            }
            return;
        }
        if id != app.window.id() {
            return;
        }
        if !matches!(event, WindowEvent::RedrawRequested) {
            app.last_input = Instant::now();
        }

        if let WindowEvent::KeyboardInput { event: key, .. } = &event {
            #[cfg(feature = "debug_tools")]
            if key.physical_key == PhysicalKey::Code(KeyCode::F2) && app.game_only {
                if key.state == ElementState::Pressed && !key.repeat {
                    app.debug.toggle();
                }
                return;
            }
            let toggles = matches!(
                key.physical_key,
                PhysicalKey::Code(KeyCode::F1 | KeyCode::Backquote)
            );
            let closes = key.physical_key == PhysicalKey::Code(KeyCode::Escape)
                && app.game.console.is_open();
            if app.world.is_playing && app.game.console.allowed && (toggles || closes) {
                if key.state == ElementState::Pressed && !key.repeat {
                    app.game.console.toggle();
                }
                return;
            }
        }

        // While the mouse is captured the game owns mouse and keyboard, not the editor UI.
        if app.mouse_captured {
            match &event {
                WindowEvent::KeyboardInput { event, .. } => {
                    if let PhysicalKey::Code(code) = event.physical_key {
                        let down = event.state == ElementState::Pressed;
                        if code == KeyCode::Escape && down {
                            app.release_mouse();
                        } else if let Some(name) = keycode_name(code) {
                            app.input.set_key(name, down);
                        }
                    }
                    return;
                }
                WindowEvent::MouseInput { state, button, .. } => {
                    let name = match button {
                        MouseButton::Left => "MOUSE1",
                        MouseButton::Right => "MOUSE2",
                        _ => return,
                    };
                    app.input.set_key(name, *state == ElementState::Pressed);
                    return;
                }
                WindowEvent::CursorMoved { .. }
                | WindowEvent::MouseWheel { .. } => return,
                WindowEvent::Focused(false) => app.release_mouse(),
                _ => {}
            }
        }

        if app.touch_event(&event) {
            return;
        }
        if let WindowEvent::KeyboardInput { event: key, .. } = &event {
            if let PhysicalKey::Code(code) = key.physical_key {
                if cfg!(target_os = "android") {
                    app.follow_modifiers(code, key.state == ElementState::Pressed);
                }
                // Somebody has a real keyboard.
                app.ui_state.tablet.keyboard.hide();
            }
        }
        if app.mouse_plays(&event) {
            return;
        }
        // The keyboard on the screen can be used with a mouse.
        if let (WindowEvent::MouseInput { state, button: MouseButton::Left, .. }, true) = (&event, app.ui_state.settings.touch) {
            let phase = if *state == ElementState::Pressed { touch::Phase::Down } else { touch::Phase::Up };
            let at = app.egui_ctx.input(|i| i.pointer.latest_pos());
            if at.is_some_and(|at| app.ui_state.tablet.keyboard.finger(u64::MAX, phase, at)) {
                return;
            }
        }
        // egui looks only at its own clipboard there.
        #[cfg(target_os = "android")]
        if let WindowEvent::KeyboardInput { event: key, .. } = &event {
            let paste = matches!(key.physical_key, PhysicalKey::Code(KeyCode::KeyV | KeyCode::Paste));
            if paste && key.state == ElementState::Pressed {
                if let Some(text) = android::copied_text() {
                    app.egui_state.set_clipboard_text(text);
                }
            }
        }
        let response = app.egui_state.on_window_event(&app.window, &event);
        match event {
            WindowEvent::CloseRequested => {
                app.keep_unsaved_work();
                console::note("[Game] The window was closed.");
                event_loop.exit();
            }
            WindowEvent::Resized(size) => app.resize(size.width, size.height),
            WindowEvent::Focused(false) => {
                app.set_mouse_look(false);
                app.input.pressed_keys.clear();
            }
            // Another app of an iPad or another tab: the browser may drop the page there.
            #[cfg(target_arch = "wasm32")]
            WindowEvent::Occluded(true) => app.game.hide(&mut app.world, &mut app.log),
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Right,
                ..
            } => {
                // In play the mouse is the player's already.
                let editing = app.ui_state.viewport_hovered
                    && !app.game.has_screens()
                    && !app.mouse_captured;
                if state == ElementState::Pressed && editing {
                    app.set_mouse_look(true);
                } else if state == ElementState::Released {
                    app.set_mouse_look(false);
                }
                let down = state == ElementState::Pressed;
                if !down || (app.game.wants_mouse() && app.ui_state.viewport_hovered) {
                    app.input.set_key("MOUSE2", down);
                }
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => {
                let down = state == ElementState::Pressed;
                if down {
                    // The game's screens have a button for that.
                    let in_level = app.game.wants_mouse() && app.world.local_player().is_some();
                    if in_level && !app.game.has_screens() && app.ui_state.viewport_hovered {
                        app.set_mouse_capture(true);
                    }
                }
                if !down || (app.game.wants_mouse() && app.ui_state.viewport_hovered) {
                    app.input.set_key("MOUSE1", down);
                }
            }
            // The wheel over the viewport sets how fast the editor camera flies.
            WindowEvent::MouseWheel { delta, .. } => {
                let editing = app.ui_state.viewport_hovered
                    && !app.game.has_screens()
                    && !app.game.console.is_open()
                    && !app.mouse_captured;
                if editing {
                    let notches = match delta {
                        MouseScrollDelta::LineDelta(_, y) => y,
                        // Touchpads tell pixels, many small ones.
                        MouseScrollDelta::PixelDelta(moved) => moved.y as f32 / 40.0,
                    };
                    app.change_camera_speed(notches);
                }
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if let PhysicalKey::Code(code) = event.physical_key {
                    let down = event.state == ElementState::Pressed;
                    if let Some(name) = keycode_name(code) {
                        // What is typed into menu/lobby/pause/console screens must not move the player,
                        // but in-level HUDs with free_cursor still pass gameplay keys through.
                        let free = !response.consumed || app.world.is_playing;
                        let screens = (app.game.has_screens() && !app.game.wants_mouse())
                            || app.game.console.is_open();
                        if !down || app.rmb_held || free && !screens {
                            app.input.set_key(name, down);
                        }
                    }
                }
            }
            WindowEvent::RedrawRequested => {
                app.render_frame();
                let idle = app.is_idle();
                if app.quit {
                    console::note("[Game] The player quit.");
                    #[cfg(target_arch = "wasm32")]
                    web::start_again();
                    event_loop.exit();
                }
                if !idle {
                    app.window.request_redraw();
                }
            }
            _ => {}
        }
    }

    fn device_event(
        &mut self,
        _event_loop: &ActiveEventLoop,
        _device_id: winit::event::DeviceId,
        event: DeviceEvent,
    ) {
        let Some(app) = self.app.as_mut() else {
            return;
        };
        if let DeviceEvent::MouseMotion { delta: (dx, dy) } = event {
            if app.rmb_held {
                app.fly_cam.yaw_deg -= dx as f32 * 0.18;
                app.fly_cam.pitch_deg =
                    (app.fly_cam.pitch_deg - dy as f32 * 0.18).clamp(-88.0, 88.0);
                app.center_cursor();
            }
            if app.screen_holds_mouse {
                app.game.mouse_motion[0] += dx as f32;
                app.game.mouse_motion[1] += dy as f32;
            }
            // Without capture or RMB the mouse is just a cursor, not a look input.
            if app.mouse_captured || app.rmb_held {
                app.input.mouse_delta.x += dx as f32;
                app.input.mouse_delta.y += dy as f32;
            }
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        #[cfg(windows)]
        wine::let_input_in();
        if let Some(app) = self.app.as_mut().filter(|app| app.surface.is_some()) {
            app.open_pending_actor_editor(event_loop);
            if app.is_idle() {
                let next = app.last_frame + std::time::Duration::from_millis(80);
                if Instant::now() < next {
                    #[cfg(not(target_arch = "wasm32"))]
                    event_loop.set_control_flow(ControlFlow::WaitUntil(next));
                    return;
                }
            } else if cfg!(target_os = "android") {
                event_loop.set_control_flow(ControlFlow::Poll);
            }
            app.window.request_redraw();
            if let Some(editor) = app.actor_editor.as_ref() {
                editor.window.request_redraw();
            }
        }
    }
}

pub fn desktop_main() -> anyhow::Result<()> {
    console::listen();
    console::note_crashes();
    let mut arguments = std::env::args_os().skip(1);
    if arguments.next().is_some_and(|a| a == "--pack") {
        let (Some(project), Some(archive)) = (arguments.next(), arguments.next()) else {
            anyhow::bail!("--pack <project folder> <archive>, and the files' names as input");
        };
        let names = std::io::read_to_string(std::io::stdin())?;
        let names: Vec<String> = names.lines().map(String::from).collect();
        // Not an argument: those are shown to every program of the computer.
        let key = std::env::var("PACK_KEY").ok();
        let key = key.as_deref().map(files::key_from_text).transpose()?;
        return Ok(files::pack(project.as_ref(), &names, archive.as_ref(), key)?);
    }
    let options = match Options::from_command_line() {
        Ok(options) => options,
        Err(error) => {
            console::note(&format!("{error}"));
            console::complain(&format!(
                "The game's files are missing or damaged. Unpack the whole game again.\n\n{error}"
            ));
            return Err(error);
        }
    };
    let event_loop = EventLoop::new()?;
    event_loop.set_control_flow(ControlFlow::Poll);
    let mut runner = AppRunner {
        app: None,
        gpu: None,
        options,
    };
    event_loop.run_app(&mut runner)?;
    // `exiting` has normally done this already.
    runner.finish();
    ad_net::eos::shut_down();
    console::note("[Game] Ended.");
    Ok(())
}
