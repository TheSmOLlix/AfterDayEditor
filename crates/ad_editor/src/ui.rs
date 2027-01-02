use std::fs;
use std::path::{Path, PathBuf};

use ad_core::{Color, EngineLog, EulerRot, LogLevel, Quat, Transform, Vec3};
use ad_render::CameraView;
use ad_world::{
    Actor, ActorId, AnimatorComponent, AudioSourceComponent, CameraComponent, ColliderShape,
    ComponentKind, DirectionalLightComponent, LuaScriptComponent, MaterialAsset, MaterialInput,
    MaterialNodeKind, MaterialPreset, MeshShape, PbrMaterial, PointLightComponent,
    RigidBodyComponent, RigidBodyMode, ShaderParameter, ShaderParameterValue, SpotLightComponent,
    StaticMeshComponent, SurfacePattern, TerrainBrushKind, TerrainComponent, TerrainPreset,
    TonemapMode, World, WorldHistory,
};

use crate::dock;
use crate::settings::{Settings, SCALES};
use crate::browse::{kind_icon, Browser, Purpose};
use crate::game::Game;
use crate::gestures::Hand;
use crate::gizmo::{self, project_to_viewport, viewport_ray, GizmoDrag, GizmoMode};
use crate::icons::IconTextures;
use crate::projects::{self, Template};
use crate::script_help;
use crate::script_window::ScriptWindow;
use crate::tablet::{self, Tablet};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InspectorTab {
    Details,
    WorldEnvironment,
}

pub struct EditorUiState {
    pub selected_actor: Option<ActorId>,
    pub outliner_filter: String,
    pub content_browser_path: PathBuf,
    pub content_browser_filter: String,
    pub selected_asset: Option<PathBuf>,
    pub new_asset_name: String,
    /// Looks for files to import, or for a project.
    pub browser: Option<Browser>,
    pub script: Option<ScriptWindow>,
    #[cfg(not(target_arch = "wasm32"))]
    pub github: crate::github::GitHub,
    #[cfg(not(target_arch = "wasm32"))]
    pub agent: crate::agent::Agent,
    #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
    pub builder: crate::builder::Builder,
    /// Where the 3D view was drawn the last time.
    pub viewport_rect: Option<egui::Rect>,
    /// Waits for a yes.
    pub asset_to_delete: Option<PathBuf>,
    pub material_graph_asset: Option<MaterialAsset>,
    pub material_graph_path: Option<PathBuf>,
    pub terrain_edit_mode: bool,
    pub terrain_brush_kind: TerrainBrushKind,
    pub terrain_brush_radius: f32,
    pub terrain_brush_strength: f32,
    pub terrain_brush_falloff: f32,
    pub terrain_paint_layer: usize,
    pub terrain_flatten_height: Option<f32>,
    pub terrain_gen_seed: u32,
    pub terrain_gen_amplitude: f32,
    pub terrain_gen_frequency: f32,
    pub project_manager_open: bool,
    pub known: projects::Known,
    pub new_project: String,
    pub new_project_template: Template,
    pub recent_projects: Vec<PathBuf>,
    pub project_manager_message: String,
    pub active_project_name: String,
    pub active_project_path: PathBuf,
    pub gizmo_mode: GizmoMode,
    pub gizmo_drag: Option<GizmoDrag>,
    pub inspector_tab: InspectorTab,
    pub world_snapshot_before_play: Option<World>,
    pub history: WorldHistory,
    pub assets: Option<ad_assets::AssetRegistry>,
    pub asset_paths: AssetPaths,
    pub viewport_texture_id: Option<egui::TextureId>,
    pub desired_viewport_size: [u32; 2],
    pub viewport_hovered: bool,
    pub fps: f32,
    pub frame_ms: f32,
    pub drawn_instances: u32,
    pub culled_instances: u32,
    pub lod_counts: [u32; 3],
    pub show_physics_debug: bool,
    pub show_profiler: bool,
    pub profile_ms: f32,
    pub world_file_path: String,
    pub use_gameplay_camera_in_play: bool,
    pub hud_lines: Vec<String>,
    pub icons: IconTextures,
    /// The project has its own menu to start with.
    pub project_has_menu: bool,
    pub settings: Settings,
    pub tablet: Tablet,
    /// Work that was not saved when the editor was closed last time.
    pub rescued: Option<PathBuf>,
    /// The name of the actor that is edited alone in this window, away from its scene.
    pub alone: Option<String>,
}

impl Default for EditorUiState {
    fn default() -> Self {
        Self {
            selected_actor: None,
            outliner_filter: String::new(),
            content_browser_path: PathBuf::from("Content"),
            content_browser_filter: String::new(),
            selected_asset: None,
            new_asset_name: String::new(),
            browser: None,
            script: None,
            #[cfg(not(target_arch = "wasm32"))]
            github: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            agent: Default::default(),
            #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
            builder: Default::default(),
            viewport_rect: None,
            asset_to_delete: None,
            material_graph_asset: None,
            material_graph_path: None,
            terrain_edit_mode: false,
            terrain_brush_kind: TerrainBrushKind::Sculpt,
            terrain_brush_radius: 8.0,
            terrain_brush_strength: 0.6,
            terrain_brush_falloff: 0.5,
            terrain_paint_layer: 2,
            terrain_flatten_height: None,
            terrain_gen_seed: 42,
            terrain_gen_amplitude: 14.0,
            terrain_gen_frequency: 0.022,
            project_manager_open: true,
            known: projects::Known::default(),
            new_project: String::new(),
            new_project_template: Template::Start,
            recent_projects: Vec::new(),
            project_manager_message: String::new(),
            active_project_name: "AfterDay Showcase".to_string(),
            active_project_path: std::env::current_dir().unwrap_or_default(),
            gizmo_mode: GizmoMode::Location,
            gizmo_drag: None,
            inspector_tab: InspectorTab::Details,
            world_snapshot_before_play: None,
            history: WorldHistory::default(),
            assets: None,
            asset_paths: AssetPaths::default(),
            viewport_texture_id: None,
            desired_viewport_size: [1280, 720],
            viewport_hovered: false,
            fps: 0.0,
            frame_ms: 0.0,
            drawn_instances: 0,
            culled_instances: 0,
            lod_counts: [0; 3],
            show_physics_debug: false,
            show_profiler: false,
            profile_ms: 0.0,
            world_file_path: "Scenes/Untitled.adworld.json".to_string(),
            use_gameplay_camera_in_play: false,
            hud_lines: Vec::new(),
            icons: IconTextures::default(),
            project_has_menu: false,
            settings: Settings::default(),
            tablet: Tablet::default(),
            rescued: None,
            alone: None,
        }
    }
}

pub enum UiCommand {
    None,
    /// Straight into the level.
    StartPlay,
    /// The way players start: with the game's menu.
    StartGame,
    StopPlay,
    Undo,
    Redo,
    ReloadLua,
    SaveWorld(PathBuf),
    LoadWorld(PathBuf),
    ResetShowcase,
    OpenProject(PathBuf),
    CreateProject(PathBuf, Template),
    ShowProjectManager,
    CreateFolder(PathBuf),
    CreateSceneAsset(PathBuf),
    CreateMaterialAsset(PathBuf),
    CreateActorAsset(PathBuf),
    /// Saves an actor of the scene as a template for `World.spawn`.
    SaveAsActorAsset(ad_world::ActorId),
    CreateTerrainAsset(PathBuf),
    CreateScript(PathBuf),
    ImportAssets {
        sources: Vec<PathBuf>,
        folder: PathBuf,
    },
    DeleteAsset(PathBuf),
    SpawnModel(PathBuf),
    /// The nearest thing on this ray.
    Pick {
        from: Vec3,
        dir: Vec3,
    },
    Duplicate(ActorId),
    /// Brings the camera to the selected thing.
    Focus,
    /// Of an actor that is edited alone.
    SaveActor,
    CloseActor,
    /// Takes up the rescued work, or forgets it.
    Rescue(bool),
    SpawnActorAsset(PathBuf),
    OpenActorAsset(PathBuf),
    OpenActorInWorld(ActorId),
    ApplyMaterialAsset(PathBuf),
    OpenMaterialGraph(PathBuf),
    SaveMaterialGraph(PathBuf, MaterialAsset),
    CreateTerrain,
    ApplyTerrainBrush {
        actor_id: ActorId,
        local_position: Vec3,
        kind: TerrainBrushKind,
        radius: f32,
        strength: f32,
        falloff: f32,
        invert: bool,
        target_height: f32,
        paint_layer: usize,
    },
}

pub struct FlyCamera {
    pub position: Vec3,
    pub yaw_deg: f32,
    pub pitch_deg: f32,
    pub speed: f32,
    pub fov_deg: f32,
}

impl Default for FlyCamera {
    fn default() -> Self {
        Self {
            position: Vec3::new(0.0, 3.6, 9.5),
            yaw_deg: 0.0,
            pitch_deg: -16.0,
            speed: 8.5,
            fov_deg: 60.0,
        }
    }
}

impl FlyCamera {
    pub fn rotation(&self) -> Quat {
        Quat::from_euler(
            EulerRot::YXZ,
            self.yaw_deg.to_radians(),
            self.pitch_deg.to_radians(),
            0.0,
        )
    }
}

/// Text from project scripts (`Engine.hud`) plus the cursor hint.
fn draw_player_hud(ui: &egui::Ui, world: &World, hud: &[String], rect: egui::Rect) {
    let mut lines = hud.to_vec();
    if world.local_player().is_some() && !ad_core::by_touch() {
        lines.push("[Esc] free the mouse   click: play on".to_string());
    }
    ui.painter().text(
        rect.left_bottom() + egui::vec2(12.0, -12.0),
        egui::Align2::LEFT_BOTTOM,
        lines.join("\n"),
        egui::FontId::proportional(15.0),
        egui::Color32::WHITE,
    );
}

pub fn draw_editor_ui(
    ui: &mut egui::Ui,
    world: &mut World,
    ui_state: &mut EditorUiState,
    log: &mut EngineLog,
    camera: &CameraView,
    game: &mut Game,
) -> UiCommand {
    let mut cmd = UiCommand::None;

    let fingers = ui_state.settings.touch;
    scale_keys(ui.ctx(), &mut ui_state.settings);
    if fingers && ui_state.settings.keyboard {
        ui_state.tablet.keyboard.show(ui);
    }
    #[cfg(not(target_arch = "wasm32"))]
    ui_state.agent.draw(ui, &mut ui_state.settings);
    if ui_state.project_manager_open {
        projects::draw(ui, ui_state, &mut cmd);
        draw_browser(ui.ctx(), ui_state, &mut cmd);
        draw_github(ui.ctx(), ui_state, &mut cmd);
        return cmd;
    }

    if !world.is_playing
        && !ui.ctx().egui_wants_keyboard_input()
        && ui.input(|input| input.key_pressed(egui::Key::Delete))
    {
        if let Some(actor_id) = ui_state.selected_actor.take() {
            world.mark_destroy(actor_id);
            world.flush_destroyed();
            log.info("World", "Deleted selected actor.");
        }
    }

    if !world.is_playing && !ui.ctx().egui_wants_keyboard_input() {
        if let Some(id) = ui_state.selected_actor {
            if ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::D)) {
                cmd = UiCommand::Duplicate(id);
            } else if ui.input(|i| i.key_pressed(egui::Key::F)) {
                cmd = UiCommand::Focus;
            }
        }
        if ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::S)) {
            cmd = save_command(ui_state);
        }
    }

    if !ui.ctx().egui_wants_keyboard_input() {
        ui.input(|input| {
            if input.key_pressed(egui::Key::W) {
                ui_state.gizmo_mode = GizmoMode::Location;
            } else if input.key_pressed(egui::Key::E) {
                ui_state.gizmo_mode = GizmoMode::Rotation;
            } else if input.key_pressed(egui::Key::R) {
                ui_state.gizmo_mode = GizmoMode::Scale;
            }
        });
    }

    if fingers {
        tablet::draw(ui, world, ui_state, log, camera, game, &mut cmd);
        draw_windows(ui.ctx(), world, ui_state, log, &mut cmd);
        return cmd;
    }

    // 1. Top Toolbar
    egui::Panel::top("afterday_toolbar").show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            let logo = ui_state.icons.engine(ui.ctx());
            ui.image((logo, egui::Vec2::splat(18.0)));
            ui.strong(format!("AfterDay Engine {}", ad_core::engine_version()));
            ui.separator();
            let project = &ui_state.active_project_path;
            if let Some(icon) = ui_state.icons.project(ui.ctx(), project) {
                ui.image((icon, egui::Vec2::splat(18.0)));
            }
            ui.label(&ui_state.active_project_name);
            if ui.button("Project Manager").clicked() {
                cmd = UiCommand::ShowProjectManager;
            }
            github_button(ui, ui_state);
            agent_button(ui, ui_state);
            #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
            if ui
                .selectable_label(ui_state.builder.open, "Build")
                .on_hover_text("Make the game: Windows, Linux, web or Android")
                .clicked()
            {
                ui_state.builder.open = !ui_state.builder.open;
            }
            ui.separator();

            if !world.is_playing {
                if ui.button("▶ Play (PIE)").clicked() {
                    cmd = UiCommand::StartPlay;
                }
                if ui_state.project_has_menu
                    && ui
                        .button("▶ Play with menu")
                        .on_hover_text("Menu, rooms with friends, pause: the whole game")
                        .clicked()
                {
                    cmd = UiCommand::StartGame;
                }
            } else {
                if ui.button("⏹ Stop").clicked() {
                    cmd = UiCommand::StopPlay;
                }
                ui.separator();
                ui.label("Play lighting");
                ui.add(
                    egui::Slider::new(&mut world.environment.post_process.exposure_ev, -2.0..=2.0)
                        .text("Exposure"),
                );
                for actor in &mut world.actors {
                    for comp in &mut actor.components {
                        if let ComponentKind::SpotLight(light) = &mut comp.kind {
                            ui.add(
                                egui::Slider::new(&mut light.intensity, 0.0..=80.0)
                                    .text(format!("{} light", actor.name)),
                            );
                        }
                    }
                }
            }

            if !world.is_playing {
                if ui
                    .add_enabled(ui_state.history.can_undo(), egui::Button::new("⟲ Undo"))
                    .on_hover_text("Ctrl+Z")
                    .clicked()
                {
                    cmd = UiCommand::Undo;
                }
                if ui
                    .add_enabled(ui_state.history.can_redo(), egui::Button::new("⟳ Redo"))
                    .on_hover_text("Ctrl+Y / Ctrl+Shift+Z")
                    .clicked()
                {
                    cmd = UiCommand::Redo;
                }
            }

            if ui.button("↻ Reload Lua").clicked() {
                cmd = UiCommand::ReloadLua;
            }

            ui.separator();
            ui.selectable_value(
                &mut ui_state.gizmo_mode,
                GizmoMode::Location,
                "Location (W)",
            );
            ui.selectable_value(
                &mut ui_state.gizmo_mode,
                GizmoMode::Rotation,
                "Rotation (E)",
            );
            ui.selectable_value(&mut ui_state.gizmo_mode, GizmoMode::Scale, "Scale (R)");

            ui.separator();

            ui.menu_button("+ Spawn Actor", |ui| draw_spawn_menu(ui, world, ui_state, camera, &mut cmd));

            ui.separator();

            if ui.button("Save World").clicked() {
                cmd = UiCommand::SaveWorld(PathBuf::from(&ui_state.world_file_path));
            }
            if ui.button("Load World").clicked() {
                cmd = UiCommand::LoadWorld(PathBuf::from(&ui_state.world_file_path));
            }
            if ui.button("Reset Showcase").clicked() {
                cmd = UiCommand::ResetShowcase;
            }

            ui.separator();
            scale_menu(ui, &mut ui_state.settings);
            ui.checkbox(
                &mut ui_state.use_gameplay_camera_in_play,
                "Use CameraActor in Play",
            );
            ui.checkbox(&mut ui_state.settings.snap, "Snap").on_hover_text("Move, turn and scale in steps");
            if ui.checkbox(&mut ui_state.settings.touch, "Touch interface").changed() {
                ui_state.settings.save();
            }
            ui.checkbox(&mut ui_state.show_physics_debug, "Physics debug");
            ui.checkbox(&mut ui_state.show_profiler, "Profiler");
            if ui_state.show_profiler {
                ui.label(format!("Frame {:.2} ms", ui_state.profile_ms));
            }

            let stats = format!(
                "{:.0} FPS ({:.2} ms) | Actors: {} | Drawn: {} | Culled: {} | LOD: {}/{}/{}",
                ui_state.fps,
                ui_state.frame_ms,
                world.actors.len(),
                ui_state.drawn_instances,
                ui_state.culled_instances,
                ui_state.lod_counts[0],
                ui_state.lod_counts[1],
                ui_state.lod_counts[2]
            );
            // At the right end while there is room; a narrow window gives them a row of their own,
            // so that they are not written over the buttons.
            let font = egui::TextStyle::Body.resolve(ui.style());
            let width = ui
                .painter()
                .layout_no_wrap(stats.clone(), font, ui.visuals().text_color())
                .size()
                .x;
            if width + ui.spacing().item_spacing.x <= ui.available_size_before_wrap().x {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(stats);
                });
            } else {
                ui.end_row();
                ui.label(stats);
            }
        });
    });

    draw_panels(ui, world, ui_state, log, &mut cmd);

    // 5. Center Panel: Live 3D Viewport (must be declared last in egui)
    egui::CentralPanel::default().show(ui, |ui| {
        if let Some(resp) = show_viewport(ui, ui_state) {
            if !world.is_playing && ui_state.terrain_edit_mode {
                let hand = Hand::of_mouse(ui, &resp);
                let pointer = resp.hover_pos().or(hand.at);
                let applies = resp.clicked_by(egui::PointerButton::Primary) || (hand.drags && resp.hovered());
                let brush = Brush { pointer, applies, invert: ui.input(|i| i.modifiers.shift) };
                draw_terrain_tools(ui, world, ui_state, camera, resp.rect, brush, &mut cmd);
            } else if !world.is_playing {
                ui_state.terrain_flatten_height = None;
                let hand = Hand::of_mouse(ui, &resp);
                draw_marks(ui, world, camera, resp.rect);
                draw_gizmo(ui, world, ui_state, camera, resp.rect, hand);
                let clicked = resp.interact_pointer_pos().filter(|_| resp.clicked());
                if let Some(dir) = clicked.and_then(|at| viewport_ray(at, resp.rect, camera)) {
                    cmd = UiCommand::Pick { from: camera.position, dir };
                }
            } else {
                ui_state.terrain_flatten_height = None;
                ui_state.gizmo_drag = None;
                draw_game(ui, resp.rect, world, ui_state, log, game);
            }
        }
    });

    draw_windows(ui.ctx(), world, ui_state, log, &mut cmd);
    cmd
}

/// Bigger, smaller and back to normal.
fn set_scale(settings: &mut Settings, scale: f32) {
    let scale = (scale * 10.0).round() / 10.0;
    settings.scale = scale.clamp(*SCALES.start(), *SCALES.end());
    settings.save();
}

fn scale_keys(ctx: &egui::Context, settings: &mut Settings) {
    let pressed = |key| ctx.input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, key));
    if pressed(egui::Key::Plus) | pressed(egui::Key::Equals) {
        set_scale(settings, settings.scale + 0.1);
    } else if pressed(egui::Key::Minus) {
        set_scale(settings, settings.scale - 0.1);
    } else if pressed(egui::Key::Num0) {
        set_scale(settings, 1.0);
    }
}

/// The size of the interface and the way back for pulled out panels.
fn scale_menu(ui: &mut egui::Ui, settings: &mut Settings) {
    let label = format!("UI {:.0}%", settings.scale * 100.0);
    lasting_menu(ui, &label, false, |ui| {
        ui.horizontal(|ui| {
            if ui.button("−").on_hover_text("Ctrl -").clicked() {
                set_scale(settings, settings.scale - 0.1);
            }
            ui.label(format!("{:.0}%", settings.scale * 100.0));
            if ui.button("+").on_hover_text("Ctrl +").clicked() {
                set_scale(settings, settings.scale + 0.1);
            }
        });
        for percent in [80, 100, 125, 150, 175] {
            if ui.button(format!("{percent}%")).clicked() {
                // Not through set_scale: a quarter is not a whole tenth.
                settings.scale = percent as f32 / 100.0;
                settings.save();
            }
        }
        ui.separator();
        let any = !settings.floating.is_empty();
        if ui.add_enabled(any, egui::Button::new("Put all windows back")).clicked() {
            settings.floating.clear();
            settings.save();
        }
    });
}

/// The list of the scene, the content browser, the details and the log: each at its edge of the
/// screen, or in a window.
fn draw_panels(
    ui: &mut egui::Ui,
    world: &mut World,
    ui_state: &mut EditorUiState,
    log: &mut EngineLog,
    cmd: &mut UiCommand,
) {
    let before = ui_state.settings.floating.clone();
    let mut floating = before.clone();
    let outliner = !before.contains(dock::OUTLINER);
    let content = !before.contains(dock::CONTENT);

    if outliner || content {
        egui::Panel::left("world_outliner").default_size(250.0).resizable(true).show(ui, |ui| {
            if !outliner {
                dock::docked(ui, dock::CONTENT, &mut floating, |ui| {
                    draw_content_browser(ui, ui_state, ui.available_height(), cmd);
                });
                return;
            }
            if content {
                let room = ui.available_height();
                // Its upper edge is dragged to make it higher.
                egui::Panel::bottom("content_browser")
                    .resizable(true)
                    .default_size((room * 0.38).clamp(120.0, 320.0))
                    .size_range(90.0..=(room - 90.0).max(90.0))
                    .show(ui, |ui| {
                        dock::docked(ui, dock::CONTENT, &mut floating, |ui| {
                            draw_content_browser(ui, ui_state, ui.available_height(), cmd);
                        });
                    });
            }
            dock::docked(ui, dock::OUTLINER, &mut floating, |ui| {
                ui.heading("World Outliner");
                draw_outliner(ui, world, ui_state, cmd);
            });
        });
    }

    if !before.contains(dock::DETAILS) {
        egui::Panel::right("details_inspector").default_size(340.0).resizable(true).show(ui, |ui| {
            dock::docked(ui, dock::DETAILS, &mut floating, |ui| draw_details(ui, world, ui_state));
        });
    }

    if !before.contains(dock::LOG) {
        egui::Panel::bottom("output_log").default_size(135.0).resizable(true).show(ui, |ui| {
            dock::docked(ui, dock::LOG, &mut floating, |ui| draw_log(ui, log));
        });
    }

    let ctx = ui.ctx().clone();
    let settings = &mut ui_state.settings;
    if floating != before {
        settings.floating = floating;
        settings.save();
    }
    let open = settings.floating.clone();
    // Closing a window changes the settings, which the panels read from too.
    let mut settings = ui_state.settings.clone();
    if open.contains(dock::OUTLINER) {
        dock::window(&ctx, &mut settings, dock::OUTLINER, "World Outliner", [20.0, 90.0, 260.0, 360.0], |ui| {
            draw_outliner(ui, world, ui_state, cmd);
        });
    }
    if open.contains(dock::CONTENT) {
        dock::window(&ctx, &mut settings, dock::CONTENT, "Content Browser", [300.0, 90.0, 340.0, 400.0], |ui| {
            draw_content_browser(ui, ui_state, ui.available_height(), cmd);
        });
    }
    if open.contains(dock::DETAILS) {
        dock::window(&ctx, &mut settings, dock::DETAILS, "Details", [660.0, 90.0, 360.0, 500.0], |ui| {
            draw_details(ui, world, ui_state);
        });
    }
    if open.contains(dock::LOG) {
        dock::window(&ctx, &mut settings, dock::LOG, "Output Log", [320.0, 500.0, 600.0, 200.0], |ui| {
            draw_log(ui, log);
        });
    }
    ui_state.settings.floating = settings.floating;
}

fn draw_details(ui: &mut egui::Ui, world: &mut World, ui_state: &mut EditorUiState) {
    ui.horizontal(|ui| {
        ui.selectable_value(&mut ui_state.inspector_tab, InspectorTab::Details, "Details");
        ui.selectable_value(&mut ui_state.inspector_tab, InspectorTab::WorldEnvironment, "World & Shaders");
    });
    ui.separator();
    draw_inspector(ui, world, ui_state);
}

/// The windows over the editor, the same for mouse and fingers.
fn draw_windows(
    ctx: &egui::Context,
    world: &World,
    ui_state: &mut EditorUiState,
    log: &mut EngineLog,
    cmd: &mut UiCommand,
) {
    if world.is_playing {
        return;
    }
    let room = ui_state.tablet.keyboard.room(ctx);
    draw_material_graph_window(ctx, room, ui_state, cmd);
    draw_browser(ctx, ui_state, cmd);
    draw_github(ctx, ui_state, cmd);
    #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
    if ui_state.builder.draw(ctx, &ui_state.active_project_path) {
        *cmd = save_command(ui_state);
    }
    if let Some(window) = &mut ui_state.script {
        if !window.draw(ctx, room, log) {
            ui_state.script = None;
        }
    }
    if let Some(path) = ui_state.asset_to_delete.clone() {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let answer = ask(ctx, &format!("Delete {name}?"), "It cannot be brought back.", ["Delete", "Keep"]);
        if answer == Some(true) {
            *cmd = UiCommand::DeleteAsset(path);
        }
        if answer.is_some() {
            ui_state.asset_to_delete = None;
        }
    }
    if ui_state.rescued.is_some() {
        let text = "When the editor was closed last time, this scene had changes that were not saved.";
        if let Some(yes) = ask(ctx, "Bring back unsaved work?", text, ["Bring back", "Forget it"]) {
            *cmd = UiCommand::Rescue(yes);
        }
    }
}

/// A question over everything else: true for the first answer, false for the second.
pub fn ask(ctx: &egui::Context, title: &str, text: &str, answers: [&str; 2]) -> Option<bool> {
    egui::Modal::new(egui::Id::unique("question"))
        .show(ctx, |ui| {
            ui.set_max_width(380.0);
            ui.heading(title);
            ui.label(text);
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let yes = ui.button(answers[0]).clicked().then_some(true);
                yes.or(ui.button(answers[1]).clicked().then_some(false))
            })
            .inner
        })
        .inner
}

/// A field for one line, as high as a finger needs it.
pub fn line(text: &mut String) -> egui::TextEdit<'_> {
    egui::TextEdit::singleline(text).align(egui::Align2::LEFT_CENTER)
}

/// Opens the window for GitHub and says how much waits there.
pub fn github_button(ui: &mut egui::Ui, ui_state: &mut EditorUiState) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let label = match ui_state.github.waiting() {
            0 => "GitHub".to_string(),
            count => format!("GitHub ({count})"),
        };
        if ui.button(label).clicked() {
            ui_state.github.show();
            ui.close();
        }
    }
    #[cfg(target_arch = "wasm32")]
    let _ = (ui, ui_state);
}

/// Opens or closes the chat with the AI.
pub fn agent_button(ui: &mut egui::Ui, ui_state: &mut EditorUiState) {
    #[cfg(not(target_arch = "wasm32"))]
    if ui.selectable_label(ui_state.agent.open, "AI agent").clicked() {
        ui_state.agent.open = !ui_state.agent.open;
        ui.close();
    }
    #[cfg(target_arch = "wasm32")]
    let _ = (ui, ui_state);
}

fn draw_github(ctx: &egui::Context, ui_state: &mut EditorUiState, cmd: &mut UiCommand) {
    #[cfg(not(target_arch = "wasm32"))]
    if ui_state.github.is_open() {
        let known = ui_state.known_projects(ctx.input(|i| i.time));
        let room = ui_state.tablet.keyboard.room(ctx);
        if let Some(crate::github::Act::Open(root)) = ui_state.github.draw(ctx, room, &known) {
            *cmd = UiCommand::OpenProject(root);
        }
    }
    #[cfg(target_arch = "wasm32")]
    let _ = (ctx, ui_state, cmd);
}

fn draw_browser(ctx: &egui::Context, ui_state: &mut EditorUiState, cmd: &mut UiCommand) {
    if let Some(browser) = &mut ui_state.browser {
        if !browser.draw(ctx, cmd) {
            ui_state.browser = None;
        }
    }
}

pub fn save_command(ui_state: &EditorUiState) -> UiCommand {
    match ui_state.alone {
        Some(_) => UiCommand::SaveActor,
        None => UiCommand::SaveWorld(PathBuf::from(&ui_state.world_file_path)),
    }
}

pub fn draw_gizmo(
    ui: &egui::Ui,
    world: &mut World,
    ui_state: &mut EditorUiState,
    camera: &CameraView,
    viewport: egui::Rect,
    hand: Hand,
) -> bool {
    let how = (ui_state.gizmo_mode, ui_state.settings.snap);
    gizmo::draw(ui, world, ui_state.selected_actor, how, &mut ui_state.gizmo_drag, camera, viewport, hand)
}

/// Signs for what has no body: lamps, cameras, sounds.
pub fn draw_marks(ui: &egui::Ui, world: &World, camera: &CameraView, viewport: egui::Rect) {
    let painter = ui.painter_at(viewport);
    for actor in world.actors.iter().filter(|a| a.enabled && !a.pending_destroy) {
        let sign = |kind: &ComponentKind| match kind {
            ComponentKind::PointLight(_) | ComponentKind::SpotLight(_) => Some("💡"),
            ComponentKind::DirectionalLight(_) => Some("☀"),
            ComponentKind::Camera(_) => Some("🎥"),
            ComponentKind::AudioSource(_) => Some("🔊"),
            ComponentKind::Particles(_) => Some("✨"),
            _ => None,
        };
        let has_body = |kind: &ComponentKind| {
            matches!(kind, ComponentKind::StaticMesh(_) | ComponentKind::Terrain(_) | ComponentKind::Ocean(_))
        };
        if actor.components.iter().any(|comp| has_body(&comp.kind)) {
            continue;
        }
        let Some(sign) = actor.components.iter().find_map(|comp| sign(&comp.kind)) else { continue };
        if let Some(at) = project_to_viewport(actor.root_transform.position, camera, viewport) {
            painter.circle_filled(at, 14.0, egui::Color32::from_black_alpha(110));
            painter.text(at, egui::Align2::CENTER_CENTER, sign, egui::FontId::proportional(17.0), egui::Color32::WHITE);
        }
    }
}

pub fn draw_inspector(ui: &mut egui::Ui, world: &mut World, ui_state: &mut EditorUiState) {
    ui.data_mut(|data| data.insert_temp(AssetPaths::id(), ui_state.asset_paths.clone()));
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        match ui_state.inspector_tab {
            InspectorTab::Details => draw_actor_details(ui, world, ui_state),
            InspectorTab::WorldEnvironment => draw_world_environment(ui, world),
        }
        ui_state.tablet.keep_field_in_sight(ui);
    });
}

pub fn draw_log(ui: &mut egui::Ui, log: &mut EngineLog) {
    ui.horizontal(|ui| {
        ui.strong("Output Log (Lua & Engine)");
        if ui.button("Clear").clicked() {
            log.clear();
        }
    });
    ui.separator();
    egui::ScrollArea::vertical().auto_shrink(false).stick_to_bottom(true).show(ui, |ui| {
        for entry in &log.entries {
            let color = match entry.level {
                LogLevel::Info => egui::Color32::from_rgb(205, 214, 224),
                LogLevel::Warn => egui::Color32::from_rgb(245, 194, 66),
                LogLevel::Error => egui::Color32::from_rgb(242, 95, 92),
            };
            ui.colored_label(color, format!("[{}] {}", entry.source, entry.message));
        }
    });
}

/// The list of all actors.
pub fn draw_outliner(ui: &mut egui::Ui, world: &mut World, ui_state: &mut EditorUiState, cmd: &mut UiCommand) {
    let filter = line(&mut ui_state.outliner_filter).hint_text("Search actors...");
    ui.add(filter.desired_width(f32::INFINITY));
    ui.separator();
    let filter_lower = ui_state.outliner_filter.to_ascii_lowercase();
    let mut actor_to_delete: Option<ActorId> = None;
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        for actor in world.actors.iter().filter(|actor| !actor.pending_destroy) {
            if !filter_lower.is_empty() && !actor.name.to_ascii_lowercase().contains(&filter_lower) {
                continue;
            }
            let selected = ui_state.selected_actor == Some(actor.id);
            let row = egui::Button::selectable(selected, format!("{}  [{}]", actor.name, actor.class_name));
            let row = row.min_size(egui::vec2(ui.available_width(), 0.0)).truncate();
            let response = ui.add(row);
            if response.clicked() {
                ui_state.selected_actor = Some(actor.id);
                ui_state.inspector_tab = InspectorTab::Details;
            }
            if response.double_clicked() && ui_state.alone.is_none() {
                *cmd = UiCommand::OpenActorInWorld(actor.id);
            }
            if selected {
                ui.indent(actor.id.0, |ui| {
                    for comp in &actor.components {
                        ui.small(format!("  • {} ({})", comp.name, comp.kind.type_name()));
                    }
                    ui.horizontal_wrapped(|ui| {
                        if ui_state.alone.is_none() && ui.button("Duplicate").clicked() {
                            *cmd = UiCommand::Duplicate(actor.id);
                        }
                        if ui_state.alone.is_none() && !actor.is_player() {
                            let button = ui.button("Save as template");
                            if button.on_hover_text("Scripts make copies of it with World.spawn").clicked() {
                                *cmd = UiCommand::SaveAsActorAsset(actor.id);
                            }
                        }
                        if ui.button("Find").clicked() {
                            *cmd = UiCommand::Focus;
                        }
                        if ui_state.alone.is_none() && ui.button("Edit alone").clicked() {
                            *cmd = UiCommand::OpenActorInWorld(actor.id);
                        }
                        if ui_state.alone.is_none() && ui.button("Delete").clicked() {
                            actor_to_delete = Some(actor.id);
                        }
                    });
                });
            }
        }
    });
    if let Some(id) = actor_to_delete {
        delete_actor(world, ui_state, id);
    }
}

pub fn delete_actor(world: &mut World, ui_state: &mut EditorUiState, id: ActorId) {
    world.mark_destroy(id);
    world.flush_destroyed();
    if ui_state.selected_actor == Some(id) {
        ui_state.selected_actor = None;
    }
}

/// Where a new thing appears: on the ground that the camera looks at, or in front of it.
pub fn new_place(from: Vec3, rotation: Quat) -> Vec3 {
    let forward = rotation * Vec3::NEG_Z;
    let ground = -from.y / forward.y;
    let far = if ground.is_finite() && ground > 1.0 { ground.min(12.0) } else { 7.0 };
    let place = from + forward * far;
    (place * 4.0).round() / 4.0
}

/// A menu that does not close when something in it is touched, for those with more than buttons.
/// What is chosen has to close it. The keyboard on the screen lies outside: with a field to type
/// in, no touch may close it at all.
pub fn lasting_menu(ui: &mut egui::Ui, label: &str, types: bool, add: impl FnOnce(&mut egui::Ui)) {
    use egui::containers::menu::{MenuButton, MenuConfig};
    let close = if types { egui::PopupCloseBehavior::IgnoreClicks } else { egui::PopupCloseBehavior::CloseOnClickOutside };
    MenuButton::new(label).config(MenuConfig::new().close_behavior(close)).ui(ui, add);
}

/// What can be put into the scene.
pub fn draw_spawn_menu(
    ui: &mut egui::Ui,
    world: &mut World,
    ui_state: &mut EditorUiState,
    camera: &CameraView,
    cmd: &mut UiCommand,
) {
    let place = new_place(camera.position, camera.rotation);
    let count = world.actors.len() + 1;
    let mut spawned = None;
    for shape in MeshShape::ALL {
        if ui.button(format!("StaticMesh: {}", shape.label())).clicked() {
            // A cube or a ball stands on the ground.
            let up = if shape == MeshShape::Plane { 0.02 } else { 0.5 };
            let name = format!("{}_{}", shape.label(), count);
            spawned = Some(world.spawn_primitive_actor(name, shape, place + Vec3::Y * up));
        }
    }
    ui.separator();
    if ui.button("PointLight").clicked() {
        let warm = Color::rgb(1.0, 0.85, 0.65);
        spawned = Some(world.spawn_point_light_actor(format!("PointLight_{count}"), place + Vec3::Y * 2.5, warm, 20.0));
    }
    if ui.button("SpotLight").clicked() {
        let mut lamp = Actor::new(format!("SpotLight_{count}"), "ASpotLight");
        // Under the ceiling, shining straight down.
        lamp.root_transform.position = place + Vec3::Y * 3.0;
        lamp.root_transform.rotation_deg.x = -90.0;
        lamp.add_component("SpotLight", ComponentKind::SpotLight(SpotLightComponent::default()));
        spawned = Some(world.spawn_actor(lamp));
    }
    if ui.button("Sun (DirectionalLight)").clicked() {
        let mut sun = Actor::new(format!("Sun_{count}"), "ADirectionalLight").with_tag("Sun");
        sun.root_transform.position = place + Vec3::Y * 4.0;
        sun.add_component("DirectionalLight", ComponentKind::DirectionalLight(DirectionalLightComponent::default()));
        spawned = Some(world.spawn_actor(sun));
    }
    if ui.button("CameraActor").clicked() {
        let mut cam = Actor::new(format!("CameraActor_{count}"), "ACameraActor");
        cam.root_transform.position = place + Vec3::Y * 2.5;
        cam.add_component("Camera", ComponentKind::Camera(CameraComponent::default()));
        spawned = Some(world.spawn_actor(cam));
    }
    ui.separator();
    if ui.button("Player (first person)").clicked() {
        spawned = Some(world.spawn_player_actor(format!("Player_{count}"), place + Vec3::Y));
    }
    if ui.button("Empty Actor").clicked() {
        let actor = Actor::new(format!("Actor_{count}"), "AActor").with_transform(Transform::from_position(place));
        spawned = Some(world.spawn_actor(actor));
    }
    if ui.button("Landscape (129x129)").clicked() {
        *cmd = UiCommand::CreateTerrain;
        ui.close();
    }
    if let Some(id) = spawned {
        ui_state.selected_actor = Some(id);
        ui_state.inspector_tab = InspectorTab::Details;
        ui.close();
    }
}

/// The picture of the 3D scene, as big as the space that is left.
pub fn show_viewport(ui: &mut egui::Ui, ui_state: &mut EditorUiState) -> Option<egui::Response> {
    let size = ui.available_size().max(egui::Vec2::splat(64.0));
    let pixels = size * ui.ctx().pixels_per_point();
    ui_state.desired_viewport_size = [pixels.x.round() as u32, pixels.y.round() as u32];
    let picture = egui::load::SizedTexture::new(ui_state.viewport_texture_id?, size);
    let response = ui.add(egui::Image::new(picture).sense(egui::Sense::click_and_drag()));
    ui_state.viewport_hovered = response.hovered();
    ui_state.viewport_rect = Some(response.rect);
    if !ad_core::by_touch() {
        let painter = ui.painter_at(response.rect);
        let text = painter.layout_no_wrap(
            format!("Camera speed {:.1}  (wheel)", ui_state.settings.camera_speed),
            egui::FontId::proportional(13.0),
            egui::Color32::WHITE,
        );
        let at = response.rect.right_top() + egui::vec2(-text.size().x - 14.0, 10.0);
        let back = egui::Rect::from_min_size(at, text.size()).expand(5.0);
        painter.rect_filled(back, 4.0, egui::Color32::from_black_alpha(130));
        painter.galley(at, text, egui::Color32::WHITE);
    }
    Some(response)
}

/// What the player sees over the 3D scene.
pub fn draw_game(
    ui: &egui::Ui,
    viewport: egui::Rect,
    world: &World,
    ui_state: &EditorUiState,
    log: &mut EngineLog,
    game: &mut Game,
) {
    if game.wants_mouse() {
        // Under the game's screens, so that menus cover the names.
        draw_world_labels(ui, viewport, world, true);
    }
    if game.has_screens() {
        game.draw(ui, viewport, world, &ui_state.hud_lines, log);
    } else {
        draw_player_hud(ui, world, &ui_state.hud_lines, viewport);
    }
    game.draw_console(ui.ctx(), viewport, log);
    if !world.is_playing {
        draw_world_labels(ui, viewport, world, false);
    }
}

/// `names_only` draws just the name tags, as the game does.
fn draw_world_labels(ui: &egui::Ui, viewport: egui::Rect, world: &World, names_only: bool) {
    let Some((cam_pos, cam_rot, fov, _, _)) = world.active_camera_transform() else {
        return;
    };
    let painter = ui.painter_at(viewport);
    for actor in &world.actors {
        if !actor.enabled || actor.pending_destroy {
            continue;
        }
        if names_only && !actor.tags.iter().any(|t| t == ad_world::actor::NAME_TAG) {
            continue;
        }
        for comp in &actor.components {
            let ComponentKind::WorldLabel(label) = &comp.kind else {
                continue;
            };
            if !comp.active || !label.scene.visible {
                continue;
            }
            let pos = actor.component_world_matrix(comp).transform_point3(Vec3::ZERO);
            let to = pos - cam_pos;
            let local = cam_rot.inverse() * to;
            if local.z >= -0.05 {
                continue;
            }
            let aspect = viewport.width() / viewport.height().max(1.0);
            let f = 1.0 / (fov.to_radians() * 0.5).tan();
            let ndc_x = (local.x / -local.z) * f / aspect;
            let ndc_y = (local.y / -local.z) * f;
            if ndc_x.abs() > 1.2 || ndc_y.abs() > 1.2 {
                continue;
            }
            let screen = egui::pos2(
                viewport.center().x + ndc_x * viewport.width() * 0.5,
                viewport.center().y - ndc_y * viewport.height() * 0.5,
            );
            painter.text(
                screen,
                egui::Align2::CENTER_CENTER,
                &label.text,
                egui::FontId::proportional(label.size),
                egui::Color32::from_rgb(
                    (label.color.r * 255.0) as u8,
                    (label.color.g * 255.0) as u8,
                    (label.color.b * 255.0) as u8,
                ),
            );
        }
    }
}

/// The window of a game that runs on its own, without the editor.
pub fn draw_game_window(
    ui: &mut egui::Ui,
    world: &World,
    ui_state: &mut EditorUiState,
    log: &mut EngineLog,
    game: &mut Game,
) {
    let nothing = egui::Frame::new().fill(egui::Color32::BLACK);
    egui::CentralPanel::default().frame(nothing).show(ui, |ui| {
        if let Some(response) = show_viewport(ui, ui_state) {
            draw_game(ui, response.rect, world, ui_state, log, game);
        }
    });
}

pub fn draw_actor_editor_ui(
    ui: &mut egui::Ui,
    actor: &mut Actor,
    viewport_texture: egui::TextureId,
    save_status: &str,
) -> bool {
    let mut save_requested = false;
    let mut preview_world = World::new(format!("{} Preview", actor.name));
    preview_world.actors.push(actor.clone());
    let mut ui_state = EditorUiState {
        selected_actor: Some(actor.id),
        project_manager_open: false,
        ..Default::default()
    };

    egui::Panel::top("actor_editor_toolbar").show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.strong(format!("Actor: {}", actor.name));
            ui.separator();
            if ui.button("Save Actor").clicked() {
                save_requested = true;
            }
            if !save_status.is_empty() {
                let color = match save_status {
                    status if status.starts_with("Save failed:") => egui::Color32::LIGHT_RED,
                    "Unsaved changes" => egui::Color32::YELLOW,
                    _ => egui::Color32::LIGHT_GREEN,
                };
                ui.colored_label(color, save_status);
            }
        });
    });
    egui::Panel::left("actor_editor_components")
        .default_size(360.0)
        .resizable(true)
        .show(ui, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                draw_actor_details(ui, &mut preview_world, &mut ui_state);
            });
        });
    egui::CentralPanel::default().show(ui, |ui| {
        ui.heading("Viewport");
        ui.separator();
        let size = ui.available_size();
        ui.add(egui::Image::new(egui::load::SizedTexture::new(
            viewport_texture,
            size,
        )));
    });

    if let Some(updated) = preview_world.actors.into_iter().next() {
        *actor = updated;
    }
    save_requested
}

/// Where the brush for the landscape is, and whether it works.
pub struct Brush {
    pub pointer: Option<egui::Pos2>,
    pub applies: bool,
    /// Digs instead of raising.
    pub invert: bool,
}

pub fn draw_terrain_tools(
    ui: &mut egui::Ui,
    world: &World,
    ui_state: &mut EditorUiState,
    camera: &CameraView,
    viewport: egui::Rect,
    brush: Brush,
    cmd: &mut UiCommand,
) {
    if !ui_state.settings.touch {
        draw_brush_hint(ui, ui_state, viewport);
    }
    let Some(pointer) = brush.pointer else {
        ui_state.terrain_flatten_height = None;
        return;
    };
    let Some(ray_dir) = viewport_ray(pointer, viewport, camera) else {
        return;
    };

    let mut best_hit: Option<(ActorId, Vec3, ad_core::Mat4, f32, &TerrainComponent)> = None;
    for actor in &world.actors {
        if !actor.enabled || actor.pending_destroy {
            continue;
        }
        for comp in &actor.components {
            if !comp.active {
                continue;
            }
            let ComponentKind::Terrain(t) = &comp.kind else {
                continue;
            };
            let world_mat = actor.component_world_matrix(comp);
            let inv = world_mat.inverse();
            let local_origin = inv.transform_point3(camera.position);
            let local_dir = inv.transform_vector3(ray_dir).normalize_or_zero();
            if let Some(local_hit) = t.raycast_local(local_origin, local_dir, 2000.0) {
                let world_hit = world_mat.transform_point3(local_hit);
                let dist = world_hit.distance(camera.position);
                if best_hit
                    .as_ref()
                    .map_or(true, |(_, _, _, best_d, _)| dist < *best_d)
                {
                    best_hit = Some((actor.id, local_hit, world_mat, dist, t));
                }
            }
        }
    }

    let Some((actor_id, local_hit, world_mat, _, terrain)) = best_hit else {
        if !brush.applies {
            ui_state.terrain_flatten_height = None;
        }
        return;
    };

    // Draw a 24-segment 3D brush ring projected onto the terrain surface.
    const RING_SEGS: usize = 24;
    let mut ring_pts: Vec<Option<egui::Pos2>> = Vec::with_capacity(RING_SEGS);
    let r = ui_state.terrain_brush_radius.max(0.5);
    for i in 0..RING_SEGS {
        let angle = (i as f32 / RING_SEGS as f32) * std::f32::consts::TAU;
        let sx = local_hit.x + r * angle.cos();
        let sz = local_hit.z + r * angle.sin();
        let sy = terrain.sample_height_local(sx, sz).unwrap_or(local_hit.y) + 0.08;
        let wp = world_mat.transform_point3(Vec3::new(sx, sy, sz));
        ring_pts.push(project_to_viewport(wp, camera, viewport));
    }
    let stroke = egui::Stroke::new(2.0, egui::Color32::from_rgb(100, 225, 255));
    for i in 0..RING_SEGS {
        if let (Some(a), Some(b)) = (ring_pts[i], ring_pts[(i + 1) % RING_SEGS]) {
            ui.painter().line_segment([a, b], stroke);
        }
    }

    if !brush.applies {
        ui_state.terrain_flatten_height = None;
        return;
    }

    let target_height = *ui_state.terrain_flatten_height.get_or_insert(local_hit.y);

    *cmd = UiCommand::ApplyTerrainBrush {
        actor_id,
        local_position: local_hit,
        kind: ui_state.terrain_brush_kind,
        radius: ui_state.terrain_brush_radius,
        strength: ui_state.terrain_brush_strength,
        falloff: ui_state.terrain_brush_falloff,
        invert: brush.invert,
        target_height,
        paint_layer: ui_state.terrain_paint_layer,
    };
}

fn draw_brush_hint(ui: &egui::Ui, ui_state: &EditorUiState, viewport: egui::Rect) {
    ui.painter().text(
        viewport.left_top() + egui::vec2(16.0, 14.0),
        egui::Align2::LEFT_TOP,
        format!(
            "Landscape Mode: {} | Radius {:.1}m | Strength {:.2} | LMB: apply | Shift+LMB: invert",
            ui_state.terrain_brush_kind.label(),
            ui_state.terrain_brush_radius,
            ui_state.terrain_brush_strength
        ),
        egui::FontId::proportional(14.0),
        egui::Color32::from_rgb(240, 245, 250),
    );
}

/// The files of the project.
pub fn draw_content_browser(ui: &mut egui::Ui, ui_state: &mut EditorUiState, height: f32, cmd: &mut UiCommand) {
    let top = ui.cursor().top();
    let content = ui_state.content_browser_path.starts_with("Content");
    let asset_root = PathBuf::from(if content { "Content" } else { "assets" });

    ui.horizontal(|ui| {
        let above = ui_state.content_browser_path != asset_root;
        if ui.add_enabled(above, egui::Button::new("⬆")).on_hover_text("Parent folder").clicked() {
            if let Some(parent) = ui_state.content_browser_path.parent() {
                ui_state.content_browser_path = parent.to_path_buf();
            }
        }
        lasting_menu(ui, "+ Add", true, |ui| {
            ui.label("Name");
            ui.add(line(&mut ui_state.new_asset_name).hint_text("NewAsset"));
            let folder = ui_state.content_browser_path.clone();
            let name = safe_asset_name(&ui_state.new_asset_name);
            let mut made = false;
            let mut new = |label: &str, make: &dyn Fn() -> UiCommand| {
                if ui.button(label).clicked() {
                    *cmd = make();
                    made = true;
                }
            };
            new("New Script", &|| UiCommand::CreateScript(folder.join(format!("{name}.lua"))));
            new("New Scene", &|| UiCommand::CreateSceneAsset(folder.join(format!("{name}.adworld.json"))));
            new("New Material", &|| UiCommand::CreateMaterialAsset(folder.join(format!("{name}.admat.json"))));
            new("New Actor Asset", &|| UiCommand::CreateActorAsset(folder.join(format!("{name}.adactor.json"))));
            new("New Terrain Asset", &|| {
                UiCommand::CreateTerrainAsset(folder.join(format!("{name}_Terrain.adactor.json")))
            });
            new("New Folder", &|| UiCommand::CreateFolder(folder.join(&name)));
            ui.separator();
            if ui.button("Cancel").clicked() || made {
                ui_state.new_asset_name.clear();
                ui.close();
            }
        });
        if ui.button("Import...").clicked() {
            ui_state.browser = Some(Browser::new(Purpose::Import(ui_state.content_browser_path.clone())));
        }
    });
    ui.add(egui::Label::new(egui::RichText::new(ui_state.content_browser_path.display().to_string()).small()).truncate());
    let filter = line(&mut ui_state.content_browser_filter).hint_text("Search assets...");
    ui.add(filter.desired_width(f32::INFINITY));

    let filter = ui_state.content_browser_filter.to_ascii_lowercase();
    let list_height = (height - (ui.cursor().top() - top)).max(48.0);
    let list = egui::ScrollArea::vertical().id_salt("assets").max_height(list_height).auto_shrink([false, true]);
    list.show(ui, |ui| {
        let entries = match fs::read_dir(&ui_state.content_browser_path) {
            Ok(entries) => entries,
            Err(error) => {
                ui.small(format!("Could not read folder: {error}"));
                return;
            }
        };
        let mut entries: Vec<(bool, String, PathBuf)> = entries
            .filter_map(Result::ok)
            .map(|entry| (!entry.path().is_dir(), entry.file_name().to_string_lossy().into_owned(), entry.path()))
            // What the engine notes about a file is nothing to open.
            .filter(|(_, name, _)| !name.ends_with(".meta") && !name.starts_with('.'))
            .filter(|(_, name, _)| filter.is_empty() || name.to_ascii_lowercase().contains(&filter))
            .collect();
        entries.sort_by_key(|(is_file, name, _)| (*is_file, name.to_ascii_lowercase()));
        for (is_file, name, path) in entries {
            let icon = if is_file { kind_icon(&path) } else { "📁" };
            let chosen = is_file && ui_state.selected_asset.as_ref() == Some(&path);
            let row = egui::Button::selectable(chosen, format!("{icon} {name}"));
            let response = ui.add(row.min_size(egui::vec2(ui.available_width(), 0.0)).truncate());
            if !is_file {
                if response.clicked() {
                    ui_state.content_browser_path = path;
                    ui_state.selected_asset = None;
                }
                continue;
            }
            if response.clicked() {
                ui_state.selected_asset = Some(path.clone());
            }
            if response.double_clicked() {
                open_asset(ui_state, &path, cmd);
            }
            // Under it, as in the list of the scene: above, they would push the list away from
            // under the finger, and the second tap would hit "Delete".
            if chosen {
                ui.indent("asset_buttons", |ui| ui.horizontal_wrapped(|ui| draw_asset_buttons(ui, ui_state, &path, cmd)));
            }
        }
    });
}

fn open_asset(ui_state: &mut EditorUiState, path: &Path, cmd: &mut UiCommand) {
    let opened = match ad_assets::AssetKind::from_path(path) {
        ad_assets::AssetKind::Scene => UiCommand::LoadWorld(path.to_path_buf()),
        ad_assets::AssetKind::Actor => UiCommand::OpenActorAsset(path.to_path_buf()),
        ad_assets::AssetKind::Material => UiCommand::OpenMaterialGraph(path.to_path_buf()),
        ad_assets::AssetKind::Model => UiCommand::SpawnModel(path.to_path_buf()),
        _ => {
            if ScriptWindow::opens(path) {
                ui_state.script = Some(ScriptWindow::new(path.to_path_buf()));
            }
            return;
        }
    };
    // The scene around it would be lost out of sight.
    if ui_state.alone.is_none() {
        *cmd = opened;
    }
}

/// What can be done with the chosen file.
fn draw_asset_buttons(ui: &mut egui::Ui, ui_state: &mut EditorUiState, path: &Path, cmd: &mut UiCommand) {
    use ad_assets::AssetKind;
    let kind = AssetKind::from_path(path);
    let label = match kind {
        AssetKind::Scene => Some("Open Scene"),
        AssetKind::Actor => Some("Edit Actor"),
        AssetKind::Material => Some("Edit Graph"),
        AssetKind::Model => Some("Add to Scene"),
        _ if ScriptWindow::opens(path) => Some("Edit"),
        _ => None,
    };
    if label.is_some_and(|label| ui.button(label).clicked()) {
        open_asset(ui_state, path, cmd);
    }
    match kind {
        AssetKind::Actor if ui_state.alone.is_none() && ui.button("Add to Scene").clicked() => {
            *cmd = UiCommand::SpawnActorAsset(path.to_path_buf());
        }
        AssetKind::Material if ui.button("Apply to Actor").clicked() => {
            *cmd = UiCommand::ApplyMaterialAsset(path.to_path_buf());
        }
        _ => {}
    }
    if ui.button("Delete").clicked() {
        ui_state.asset_to_delete = Some(path.to_path_buf());
    }
}

/// The files of the project by kind, for fields that want the path of one.
#[derive(Clone, Default)]
pub struct AssetPaths(std::sync::Arc<Vec<(ad_assets::AssetKind, String)>>);

impl AssetPaths {
    fn id() -> egui::Id {
        egui::Id::unique("asset_paths")
    }
}

/// A button that puts the path of a file into `value`.
fn pick_path(ui: &mut egui::Ui, kind: ad_assets::AssetKind, value: &mut String) -> bool {
    let paths: AssetPaths = ui.data(|data| data.get_temp(AssetPaths::id())).unwrap_or_default();
    let mut picked = false;
    ui.menu_button("📂", |ui| {
        ui.set_min_width(260.0);
        egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
            let mut found = false;
            for (_, path) in paths.0.iter().filter(|(of, _)| *of == kind) {
                found = true;
                if ui.selectable_label(value == path, path).clicked() {
                    value.clone_from(path);
                    picked = true;
                    ui.close();
                }
            }
            if !found {
                ui.weak("The project has no such file yet. Import one under Files.");
            }
        });
    });
    picked
}

fn path_row(ui: &mut egui::Ui, label: &str, kind: ad_assets::AssetKind, value: &mut String) -> bool {
    ui.horizontal(|ui| {
        ui.label(label);
        let picked = pick_path(ui, kind, value);
        ui.add(line(value)).changed() || picked
    })
    .inner
}

impl EditorUiState {
    pub fn set_assets(&mut self, registry: ad_assets::AssetRegistry) {
        let mut paths: Vec<_> = registry.entries().map(|entry| (entry.kind, entry.path.clone())).collect();
        paths.sort_by(|a, b| a.1.cmp(&b.1));
        self.asset_paths = AssetPaths(std::sync::Arc::new(paths));
        self.assets = Some(registry);
    }
}

pub fn safe_asset_name(name: &str) -> String {
    let safe: String = name
        .trim()
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || character == '_' || character == '-' {
                character
            } else {
                '_'
            }
        })
        .collect();
    if safe.is_empty() {
        "NewAsset".to_string()
    } else {
        safe
    }
}

fn draw_material_graph_window(
    ctx: &egui::Context,
    room: egui::Rect,
    ui_state: &mut EditorUiState,
    cmd: &mut UiCommand,
) {
    let (Some(path), Some(asset)) = (
        ui_state.material_graph_path.clone(),
        ui_state.material_graph_asset.as_mut(),
    ) else {
        return;
    };

    let mut open = true;
    egui::Window::new(format!("Material Graph - {}", asset.name))
        .default_size(egui::vec2(760.0, 460.0).min(room.shrink(20.0).size()))
        .constrain_to(room)
        .scroll(true)
        .open(&mut open)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                if ui.button("+ Color").clicked() {
                    asset
                        .graph
                        .add_color(MaterialInput::BaseColor, Color::WHITE);
                }
                if ui.button("+ Scalar").clicked() {
                    asset.graph.add_scalar(MaterialInput::Roughness, 0.5);
                }
                if ui.button("+ Texture Var").clicked() {
                    let name = if asset
                        .parameters
                        .iter()
                        .any(|parameter| parameter.name == "BaseColorTexture")
                    {
                        format!("Texture{}", asset.parameters.len())
                    } else {
                        "BaseColorTexture".to_string()
                    };
                    asset.parameters.push(ShaderParameter {
                        name,
                        value: ShaderParameterValue::Texture2D(String::new()),
                    });
                }
                if ui.button("+ Int Var").clicked() {
                    asset.parameters.push(ShaderParameter {
                        name: format!("Integer{}", asset.parameters.len()),
                        value: ShaderParameterValue::Integer(0),
                    });
                }
                if ui.button("+ String Var").clicked() {
                    asset.parameters.push(ShaderParameter {
                        name: format!("String{}", asset.parameters.len()),
                        value: ShaderParameterValue::String(String::new()),
                    });
                }
                ui.separator();
                if ui.button("Save Material").clicked() {
                    *cmd = UiCommand::SaveMaterialGraph(path.clone(), asset.clone());
                }
                let preview = asset.compiled_material().base_color;
                ui.colored_label(
                    egui::Color32::from_rgb(
                        (preview.r.clamp(0.0, 1.0) * 255.0) as u8,
                        (preview.g.clamp(0.0, 1.0) * 255.0) as u8,
                        (preview.b.clamp(0.0, 1.0) * 255.0) as u8,
                    ),
                    "Material preview",
                );
            });
            ui.collapsing("Shader Variables", |ui| {
                ui.label(format!("Shader: {}", asset.shader));
                let mut remove_parameters = Vec::new();
                for (index, parameter) in asset.parameters.iter_mut().enumerate() {
                    ui.group(|ui| {
                        ui.horizontal(|ui| {
                            ui.add(
                                line(&mut parameter.name)
                                    .desired_width(125.0),
                            );
                            match &mut parameter.value {
                                ShaderParameterValue::Texture2D(path) => {
                                    ui.add(
                                        line(path)
                                            .desired_width(260.0)
                                            .hint_text("assets/textures/albedo.png"),
                                    );
                                }
                                ShaderParameterValue::Integer(value) => {
                                    ui.add(egui::DragValue::new(value));
                                }
                                ShaderParameterValue::String(value) => {
                                    ui.add(
                                        line(value)
                                            .desired_width(220.0)
                                            .hint_text("string value"),
                                    );
                                }
                            }
                            if ui.button("Remove").clicked() {
                                remove_parameters.push(index);
                            }
                        });
                    });
                }
                for index in remove_parameters.into_iter().rev() {
                    asset.parameters.remove(index);
                }
            });
            ui.label("Connect each value node to a material output using its target selector.");
            ui.separator();

            let mut remove_nodes = Vec::new();
            let mut links = Vec::new();
            let mut output_rect = egui::Rect::NOTHING;

            egui::ScrollArea::both().show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    for node in asset
                        .graph
                        .nodes
                        .iter_mut()
                        .filter(|node| node.kind != MaterialNodeKind::Output)
                    {
                        let response = ui
                            .group(|ui| {
                                ui.set_min_width(190.0);
                                ui.strong(match node.kind {
                                    MaterialNodeKind::Color => "Color Constant",
                                    MaterialNodeKind::Scalar => "Scalar Constant",
                                    MaterialNodeKind::Output => "Material Output",
                                });
                                ui.separator();
                                match node.kind {
                                    MaterialNodeKind::Color => {
                                        let mut rgb = [node.color.r, node.color.g, node.color.b];
                                        ui.color_edit_button_rgb(&mut rgb);
                                        node.color = Color::rgb(rgb[0], rgb[1], rgb[2]);
                                        egui::ComboBox::from_id_salt(("mat_target", node.id))
                                            .selected_text(
                                                node.target
                                                    .unwrap_or(MaterialInput::BaseColor)
                                                    .label(),
                                            )
                                            .show_ui(ui, |ui| {
                                                ui.selectable_value(
                                                    &mut node.target,
                                                    Some(MaterialInput::BaseColor),
                                                    "Base Color",
                                                );
                                            });
                                    }
                                    MaterialNodeKind::Scalar => {
                                        ui.add(
                                            egui::Slider::new(&mut node.value, 0.0..=1.0)
                                                .text("Value"),
                                        );
                                        egui::ComboBox::from_id_salt(("mat_target", node.id))
                                            .selected_text(
                                                node.target
                                                    .unwrap_or(MaterialInput::Roughness)
                                                    .label(),
                                            )
                                            .show_ui(ui, |ui| {
                                                for target in [
                                                    MaterialInput::Metallic,
                                                    MaterialInput::Roughness,
                                                    MaterialInput::Clearcoat,
                                                ] {
                                                    ui.selectable_value(
                                                        &mut node.target,
                                                        Some(target),
                                                        target.label(),
                                                    );
                                                }
                                            });
                                    }
                                    MaterialNodeKind::Output => {}
                                }
                                if ui.button("Remove Node").clicked() {
                                    remove_nodes.push(node.id);
                                }
                            })
                            .response;
                        if let Some(target) = node.target {
                            links.push((response.rect.right_center(), target));
                        }
                    }

                    output_rect = ui
                        .group(|ui| {
                            ui.set_min_width(190.0);
                            ui.strong("Material Output");
                            ui.separator();
                            for target in [
                                MaterialInput::BaseColor,
                                MaterialInput::Metallic,
                                MaterialInput::Roughness,
                                MaterialInput::Clearcoat,
                            ] {
                                ui.horizontal(|ui| {
                                    ui.label(target.label());
                                    ui.colored_label(egui::Color32::LIGHT_BLUE, "⚫");
                                });
                            }
                        })
                        .response
                        .rect;
                });
            });

            asset.graph.nodes.retain(|node| {
                !remove_nodes.contains(&node.id) || node.kind == MaterialNodeKind::Output
            });

            let painter = ui.painter();
            for (start, target) in links {
                let input_index = match target {
                    MaterialInput::BaseColor => 0.0,
                    MaterialInput::Metallic => 1.0,
                    MaterialInput::Roughness => 2.0,
                    MaterialInput::Clearcoat => 3.0,
                };
                let end = egui::pos2(
                    output_rect.left() + 8.0,
                    output_rect.top() + 48.0 + input_index * 26.0,
                );
                painter.line_segment(
                    [start, end],
                    egui::Stroke::new(2.0, egui::Color32::from_rgb(93, 171, 230)),
                );
                painter.circle_filled(start, 4.0, egui::Color32::from_rgb(93, 171, 230));
                painter.circle_filled(end, 4.0, egui::Color32::from_rgb(93, 171, 230));
            }
        });

    if !open {
        ui_state.material_graph_asset = None;
        ui_state.material_graph_path = None;
    }
}

/// Words by which scripts find actors, written with commas between them.
fn draw_tags(ui: &mut egui::Ui, actor: ActorId, tags: &mut Vec<String>) {
    let id = egui::Id::unique(("tags", actor.0));
    let field = id.with("field");
    // While it is written, the text may end with a comma.
    let mut text = match ui.data(|data| data.get_temp::<String>(id)) {
        Some(text) if ui.memory(|memory| memory.has_focus(field)) => text,
        _ => tags.join(", "),
    };
    let row = ui
        .add(line(&mut text).id(field).hint_text("enemy, coin"))
        .on_hover_text("Scripts find actors by these words: World.find_by_tag");
    if row.changed() {
        *tags = text.split(',').map(str::trim).filter(|tag| !tag.is_empty()).map(String::from).collect();
    }
    ui.data_mut(|data| data.insert_temp(id, text));
}

fn draw_actor_details(ui: &mut egui::Ui, world: &mut World, ui_state: &mut EditorUiState) {
    let Some(actor_id) = ui_state.selected_actor else {
        ui.label("Select an Actor in the World Outliner.");
        ui.add_space(8.0);
        ui.small(if ui_state.settings.touch {
            "Tap a thing in the view, or open Scene and choose one."
        } else {
            "Tip: WASD/QE flies the camera over the viewport. Hold right mouse to look around. Click a thing to select it."
        });
        return;
    };

    let Some(actor) = world.find_actor_mut(actor_id) else {
        ui.label("Selected Actor no longer exists.");
        return;
    };

    ui.horizontal(|ui| {
        ui.label("Name:");
        ui.add(line(&mut actor.name));
        ui.checkbox(&mut actor.enabled, "Enabled");
    });
    ui.horizontal(|ui| {
        ui.label("Class:");
        ui.add(line(&mut actor.class_name));
    });
    ui.horizontal(|ui| {
        ui.label("Tags:");
        draw_tags(ui, actor_id, &mut actor.tags);
    });
    ui.separator();

    ui.strong("Transform (RootComponent)");
    vec3_drag_row(ui, "Location", &mut actor.root_transform.position, 0.05);
    vec3_drag_row(ui, "Rotation", &mut actor.root_transform.rotation_deg, 0.5);
    vec3_drag_row(ui, "Scale", &mut actor.root_transform.scale, 0.02);

    ui.separator();
    ui.horizontal(|ui| {
        ui.strong("Components");
        ui.menu_button("+ Add", |ui| {
            if ui.button("StaticMeshComponent").clicked() {
                actor.add_component(
                    "StaticMesh",
                    ComponentKind::StaticMesh(StaticMeshComponent::default()),
                );
                ui.close();
            }
            if ui.button("PointLightComponent").clicked() {
                actor.add_component(
                    "PointLight",
                    ComponentKind::PointLight(PointLightComponent::default()),
                );
                ui.close();
            }
            if ui.button("SpotLightComponent").clicked() {
                actor.add_component(
                    "SpotLight",
                    ComponentKind::SpotLight(SpotLightComponent::default()),
                );
                ui.close();
            }
            if ui.button("DirectionalLightComponent").clicked() {
                actor.add_component(
                    "DirectionalLight",
                    ComponentKind::DirectionalLight(DirectionalLightComponent::default()),
                );
                ui.close();
            }
            if ui.button("CameraComponent").clicked() {
                actor.add_component("Camera", ComponentKind::Camera(CameraComponent::default()));
                ui.close();
            }
            if ui.button("LuaScriptComponent").clicked() {
                actor.add_component(
                    "LuaScript",
                    ComponentKind::LuaScript(LuaScriptComponent::default()),
                );
                ui.close();
            }
            if ui.button("RigidBodyComponent").clicked() {
                actor.add_component(
                    "RigidBody",
                    ComponentKind::RigidBody(RigidBodyComponent::default()),
                );
                ui.close();
            }
            if ui.button("AudioSourceComponent").clicked() {
                actor.add_component(
                    "AudioSource",
                    ComponentKind::AudioSource(AudioSourceComponent::default()),
                );
                ui.close();
            }
            if ui.button("AnimatorComponent").clicked() {
                actor.add_component(
                    "Animator",
                    ComponentKind::Animator(AnimatorComponent::default()),
                );
                ui.close();
            }
            if ui.button("PaintLayerComponent").clicked() {
                actor.add_component("Paint", ComponentKind::PaintLayer(Default::default()));
                ui.close();
            }
            if ui.button("StrandsComponent").clicked() {
                actor.add_component("Strands", ComponentKind::Strands(Default::default()));
                ui.close();
            }
            if ui.button("ParticleComponent").clicked() {
                actor.add_component("Particles", ComponentKind::Particles(Default::default()));
                ui.close();
            }
            if ui.button("WorldLabelComponent").clicked() {
                actor.add_component("Label", ComponentKind::WorldLabel(Default::default()));
                ui.close();
            }
            if ui.button("TerrainComponent").clicked() {
                actor.add_component(
                    "Terrain",
                    ComponentKind::Terrain(TerrainComponent::default()),
                );
                ui.close();
            }
        });
    });

    let mut remove_idx: Option<usize> = None;
    for (idx, comp) in actor.components.iter_mut().enumerate() {
        ui.push_id(comp.id.0, |ui| {
            egui::CollapsingHeader::new(format!("{} ({})", comp.name, comp.kind.type_name()))
                .default_open(true)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Component Name:");
                        ui.add(line(&mut comp.name));
                    });
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut comp.active, "Active");
                        if ui.button("Remove").clicked() {
                            remove_idx = Some(idx);
                        }
                    });

                    if let Some(scene) = comp.kind.scene_component_mut() {
                        ui.separator();
                        ui.strong("Relative Transform");
                        vec3_drag_row(ui, "Location", &mut scene.relative_transform.position, 0.05);
                        vec3_drag_row(
                            ui,
                            "Rotation",
                            &mut scene.relative_transform.rotation_deg,
                            0.5,
                        );
                        vec3_drag_row(ui, "Scale", &mut scene.relative_transform.scale, 0.02);
                    }

                    match &mut comp.kind {
                        ComponentKind::StaticMesh(sm) => {
                            ui.checkbox(&mut sm.scene.visible, "Visible");
                            ui.checkbox(&mut sm.cast_shadow, "Cast Shadow");
                            egui::ComboBox::from_label("Mesh")
                                .selected_text(sm.shape.label())
                                .show_ui(ui, |ui| {
                                    for shape in MeshShape::ALL {
                                        ui.selectable_value(&mut sm.shape, shape, shape.label());
                                    }
                                });
                            if let Some(registry) = &ui_state.assets {
                                let current = sm
                                    .mesh_asset
                                    .and_then(|id| registry.get(ad_assets::AssetId(id.0)))
                                    .map(|e| e.path.clone())
                                    .unwrap_or_else(|| "None (use primitive)".to_string());
                                egui::ComboBox::from_label("Mesh Asset")
                                    .selected_text(current)
                                    .show_ui(ui, |ui| {
                                        if ui
                                            .selectable_label(
                                                sm.mesh_asset.is_none(),
                                                "None (use primitive)",
                                            )
                                            .clicked()
                                        {
                                            sm.mesh_asset = None;
                                        }
                                        let mut models: Vec<_> =
                                            registry.of_kind(ad_assets::AssetKind::Model).collect();
                                        models.sort_by(|a, b| a.path.cmp(&b.path));
                                        for entry in models {
                                            let id = ad_core::EntityId(entry.id.0);
                                            if ui
                                                .selectable_label(
                                                    sm.mesh_asset == Some(id),
                                                    &entry.path,
                                                )
                                                .clicked()
                                            {
                                                sm.mesh_asset = Some(id);
                                            }
                                        }
                                    });
                                if let Some(asset_id) = sm.mesh_asset {
                                    if ui.button("Import glTF Material").clicked() {
                                        if let Some(path) =
                                            registry.path_of(ad_assets::AssetId(asset_id.0))
                                        {
                                            match ad_render::gltf_mesh::read_gltf_material(&path) {
                                                Ok(mat) => {
                                                    sm.material.base_color = Color::rgba(
                                                        mat.base_color[0],
                                                        mat.base_color[1],
                                                        mat.base_color[2],
                                                        mat.base_color[3],
                                                    );
                                                    sm.material.metallic = mat.metallic;
                                                    sm.material.roughness = mat.roughness;
                                                    sm.material.base_color_texture = mat
                                                        .base_color_image
                                                        .map(|p| p.to_string_lossy().into_owned());
                                                    sm.material.normal_texture = mat
                                                        .normal_image
                                                        .map(|p| p.to_string_lossy().into_owned());
                                                    sm.material.metallic_roughness_texture = mat
                                                        .metallic_roughness_image
                                                        .map(|p| p.to_string_lossy().into_owned());
                                                }
                                                Err(err) => {
                                                    log::warn!(
                                                        "glTF material import failed for {}: {err}",
                                                        path.display()
                                                    );
                                                }
                                            }
                                        }
                                    }
                                    ui.checkbox(
                                        &mut sm.use_gltf_materials,
                                        "Use glTF materials (per sub-mesh)",
                                    );
                                }
                            }

                            ui.separator();
                            ui.horizontal(|ui| {
                                ui.label("PBR Material");
                                ui.menu_button("Apply Preset", |ui| {
                                    for preset in MaterialPreset::ALL {
                                        if ui.button(preset.label()).clicked() {
                                            sm.material = PbrMaterial::from_preset(preset);
                                            ui.close();
                                        }
                                    }
                                });
                            });
                            color_edit(ui, "Base Color", &mut sm.material.base_color);
                            ui.add(
                                egui::Slider::new(&mut sm.material.metallic, 0.0..=1.0)
                                    .text("Metallic"),
                            );
                            ui.add(
                                egui::Slider::new(&mut sm.material.roughness, 0.05..=1.0)
                                    .text("Roughness"),
                            );
                            ui.add(
                                egui::Slider::new(&mut sm.material.reflectance, 0.0..=1.0)
                                    .text("Reflectance"),
                            );
                            ui.add(
                                egui::Slider::new(&mut sm.material.sheen, 0.0..=1.0)
                                    .text("Sheen (Velvet)"),
                            );
                            ui.add(
                                egui::Slider::new(&mut sm.material.clearcoat, 0.0..=1.0)
                                    .text("ClearCoat"),
                            );
                            ui.add(
                                egui::Slider::new(&mut sm.material.clearcoat_roughness, 0.05..=1.0)
                                    .text("ClearCoat Roughness"),
                            );
                            ui.add(
                                egui::Slider::new(&mut sm.material.subsurface, 0.0..=1.0)
                                    .text("Subsurface"),
                            );
                            if sm.material.subsurface > 0.01 {
                                color_edit(ui, "SSS Color", &mut sm.material.subsurface_color);
                            }
                            color_edit(ui, "Emissive", &mut sm.material.emissive_color);
                            ui.add(
                                egui::Slider::new(&mut sm.material.emissive_strength, 0.0..=15.0)
                                    .text("Emissive Strength"),
                            );
                            egui::ComboBox::from_label("Surface Pattern")
                                .selected_text(sm.material.surface_pattern.label())
                                .show_ui(ui, |ui| {
                                    for pat in SurfacePattern::ALL {
                                        ui.selectable_value(
                                            &mut sm.material.surface_pattern,
                                            pat,
                                            pat.label(),
                                        );
                                    }
                                });
                            ui.add(
                                egui::Slider::new(&mut sm.material.detail_scale, 0.5..=24.0)
                                    .text("Pattern Scale"),
                            );
                            ui.add(
                                egui::Slider::new(&mut sm.material.detail_strength, 0.0..=1.0)
                                    .text("Pattern Strength"),
                            );
                            ui.add(
                                egui::Slider::new(&mut sm.material.uv_scale, 0.1..=16.0)
                                    .text("UV Tiling"),
                            );
                            ui.add(
                                egui::Slider::new(&mut sm.material.normal_strength, 0.0..=2.0)
                                    .text("Normal Strength"),
                            );
                            optional_path_row(
                                ui,
                                "Base Color Map",
                                &mut sm.material.base_color_texture,
                            );
                            optional_path_row(ui, "Normal Map", &mut sm.material.normal_texture);
                            optional_path_row(
                                ui,
                                "Metallic-Rough Map",
                                &mut sm.material.metallic_roughness_texture,
                            );
                            optional_path_row(ui, "AO Map", &mut sm.material.ao_texture);
                            optional_path_row(ui, "Height Map", &mut sm.material.height_texture);
                            optional_path_row(ui, "Emissive Map", &mut sm.material.emissive_texture);
                            optional_path_row(ui, "Roughness Map", &mut sm.material.roughness_texture);
                            ui.add(
                                egui::Slider::new(&mut sm.material.height_scale, 0.0..=0.2)
                                    .text("Height Scale"),
                            );
                            ui.checkbox(&mut sm.material.pixel_filter, "Sharp pixel filter");
                        }
                        ComponentKind::DirectionalLight(dl) => {
                            ui.checkbox(&mut dl.scene.visible, "Visible");
                            ui.checkbox(&mut dl.cast_shadows, "Cast Shadows");
                            color_edit(ui, "Color", &mut dl.color);
                            ui.add(
                                egui::Slider::new(&mut dl.intensity, 0.0..=16.0).text("Intensity"),
                            );
                            ui.add(
                                egui::Slider::new(&mut dl.shadow_bias, 0.0001..=0.01)
                                    .text("Shadow Bias"),
                            );
                        }
                        ComponentKind::PointLight(pl) => {
                            ui.checkbox(&mut pl.scene.visible, "Visible");
                            color_edit(ui, "Color", &mut pl.color);
                            ui.add(
                                egui::Slider::new(&mut pl.intensity, 0.0..=120.0).text("Intensity"),
                            );
                            ui.add(egui::Slider::new(&mut pl.radius, 0.5..=40.0).text("Radius"));
                            ui.checkbox(&mut pl.cast_shadows, "Cast Shadows");
                        }
                        ComponentKind::SpotLight(sl) => {
                            ui.checkbox(&mut sl.scene.visible, "Visible");
                            ui.checkbox(&mut sl.cast_shadows, "Cast Shadows");
                            color_edit(ui, "Color", &mut sl.color);
                            ui.add(
                                egui::Slider::new(&mut sl.intensity, 0.0..=200.0).text("Intensity"),
                            );
                            ui.add(egui::Slider::new(&mut sl.radius, 0.5..=60.0).text("Radius"));
                            ui.add(
                                egui::Slider::new(&mut sl.half_distance, 0.1..=20.0)
                                    .text("Half Brightness At (m)"),
                            );
                            ui.add(
                                egui::Slider::new(&mut sl.outer_angle_deg, 1.0..=80.0)
                                    .text("Outer Angle (deg)"),
                            );
                            ui.add(
                                egui::Slider::new(&mut sl.inner_angle_deg, 0.0..=80.0)
                                    .text("Inner Angle (deg)"),
                            );
                        }
                        ComponentKind::Camera(cam) => {
                            ui.checkbox(&mut cam.is_primary, "Primary Camera");
                            ui.add(
                                egui::Slider::new(&mut cam.fov_deg, 25.0..=110.0).text("FOV (deg)"),
                            );
                        }
                        ComponentKind::LuaScript(script) => {
                            ui.checkbox(&mut script.enabled, "Script Enabled");
                            path_row(ui, "Script File:", ad_assets::AssetKind::Script, &mut script.script_path);
                            ui.label("Lua 5.4 Source (BeginPlay / Tick / EndPlay):");
                            draw_lua_editor(ui, &mut script.source, 10);
                        }
                        ComponentKind::RigidBody(rb) => {
                            egui::ComboBox::from_label("Body Mode")
                                .selected_text(rb.mode.label())
                                .show_ui(ui, |ui| {
                                    for mode in RigidBodyMode::ALL {
                                        ui.selectable_value(&mut rb.mode, mode, mode.label());
                                    }
                                });
                            egui::ComboBox::from_label("Collider Shape")
                                .selected_text(rb.shape.label())
                                .show_ui(ui, |ui| {
                                    for shape in ColliderShape::ALL {
                                        ui.selectable_value(&mut rb.shape, shape, shape.label());
                                    }
                                });
                            vec3_drag_row(ui, "Half Extents", &mut rb.half_extents, 0.05);
                            ui.add(egui::Slider::new(&mut rb.mass, 0.05..=200.0).text("Mass (kg)"));
                            ui.add(egui::Slider::new(&mut rb.friction, 0.0..=2.0).text("Friction"));
                            ui.add(
                                egui::Slider::new(&mut rb.restitution, 0.0..=1.0)
                                    .text("Restitution"),
                            );
                            ui.checkbox(&mut rb.lock_rotation, "Lock Rotation");
                            ui.checkbox(&mut rb.is_trigger, "Trigger (overlap only)");
                            path_row(ui, "Mesh Path:", ad_assets::AssetKind::Model, &mut rb.mesh_path);
                        }
                        ComponentKind::AudioSource(audio) => {
                            path_row(ui, "Clip Path:", ad_assets::AssetKind::Audio, &mut audio.clip_path);
                            ui.add(egui::Slider::new(&mut audio.volume, 0.0..=2.0).text("Volume"));
                            ui.add(egui::Slider::new(&mut audio.pitch, 0.25..=2.5).text("Pitch"));
                            ui.checkbox(&mut audio.looping, "Looping");
                            ui.checkbox(&mut audio.play_on_start, "Play On Start");
                            ui.checkbox(&mut audio.spatial, "3D Spatial Audio");
                            if audio.spatial {
                                ui.add(
                                    egui::Slider::new(&mut audio.min_distance, 0.1..=25.0)
                                        .text("Min Distance"),
                                );
                                ui.add(
                                    egui::Slider::new(&mut audio.max_distance, 1.0..=200.0)
                                        .text("Max Distance"),
                                );
                            }
                            ui.horizontal(|ui| {
                                if ui.button("Play").clicked() {
                                    audio.pending_play = true;
                                }
                                if ui.button("Stop").clicked() {
                                    audio.pending_stop = true;
                                }
                            });
                        }
                        ComponentKind::Animator(anim) => {
                            ui.horizontal(|ui| {
                                ui.label("Clip Index:");
                                ui.add(egui::DragValue::new(&mut anim.clip_index).range(0..=32));
                            });
                            ui.add(egui::Slider::new(&mut anim.speed, 0.0..=3.0).text("Speed"));
                            ui.checkbox(&mut anim.playing, "Playing");
                            ui.checkbox(&mut anim.looping, "Looping");
                            ui.add(
                                egui::Slider::new(&mut anim.time, 0.0..=30.0).text("Time Offset"),
                            );
                            ui.label(format!("State: {}", anim.current_state));
                            if ui.button("Add Idle / Walk states").clicked() && anim.states.is_empty()
                            {
                                anim.states = vec![
                                    ad_world::AnimState {
                                        name: "Idle".into(),
                                        clip_index: 0,
                                        looping: true,
                                        speed: 1.0,
                                        fade: 0.2,
                                    },
                                    ad_world::AnimState {
                                        name: "Walk".into(),
                                        clip_index: 1,
                                        looping: true,
                                        speed: 1.0,
                                        fade: 0.15,
                                    },
                                ];
                                anim.transitions = vec![
                                    ad_world::AnimTransition {
                                        from: "Idle".into(),
                                        to: "Walk".into(),
                                        param: "speed".into(),
                                        threshold: 0.1,
                                        greater: true,
                                    },
                                    ad_world::AnimTransition {
                                        from: "Walk".into(),
                                        to: "Idle".into(),
                                        param: "speed".into(),
                                        threshold: 0.1,
                                        greater: false,
                                    },
                                ];
                            }
                        }
                        ComponentKind::Player(p) => {
                            ui.add(
                                egui::Slider::new(&mut p.walk_speed, 0.5..=10.0).text("Walk Speed"),
                            );
                            ui.add(
                                egui::Slider::new(&mut p.sprint_speed, 0.5..=14.0)
                                    .text("Sprint Speed"),
                            );
                            ui.add(
                                egui::Slider::new(&mut p.mouse_sensitivity, 0.02..=0.5)
                                    .text("Mouse Sensitivity"),
                            );
                        }
                        ComponentKind::Terrain(t) => {
                            draw_terrain_inspector(ui, t, ui_state);
                        }
                        ComponentKind::PaintLayer(layer) => {
                            color_edit(ui, "Paint Color", &mut layer.color);
                            color_edit(ui, "Glow Color", &mut layer.glow_color);
                            ui.add(egui::Slider::new(&mut layer.glow, 0.0..=1.0).text("Glow"));
                            ui.add(
                                egui::Slider::new(&mut layer.roughness, 0.05..=1.0)
                                    .text("Roughness"),
                            );
                            ui.add(
                                egui::Slider::new(&mut layer.drying, 1.0..=120.0)
                                    .text("Drying (s)"),
                            );
                            ui.weak(format!(
                                "{} x {} cells of {} m",
                                layer.cells_x, layer.cells_z, layer.cell
                            ));
                        }
                        ComponentKind::Strands(strands) => {
                            ui.add(egui::Slider::new(&mut strands.count, 1..=64).text("Strands"));
                            ui.add(egui::Slider::new(&mut strands.segments, 1..=12).text("Pieces"));
                            for (value, most, label) in [
                                (&mut strands.length, 2.0, "Length"),
                                (&mut strands.thickness, 0.2, "Thickness"),
                                (&mut strands.spread_x, 1.0, "Spread X"),
                                (&mut strands.spread_z, 1.0, "Spread Z"),
                                (&mut strands.stiffness, 1.0, "Stiffness"),
                                (&mut strands.drag, 10.0, "Drag"),
                            ] {
                                ui.add(egui::Slider::new(value, 0.0..=most).text(label));
                            }
                            color_edit(ui, "Color", &mut strands.color);
                        }
                        ComponentKind::Particles(particles) => {
                            ui.checkbox(&mut particles.scene.visible, "Visible");
                            ui.checkbox(&mut particles.emitting, "Emitting");
                            ui.checkbox(&mut particles.looping, "Looping");
                            ui.add(egui::Slider::new(&mut particles.rate, 0.0..=200.0).text("Rate"));
                            ui.add(
                                egui::Slider::new(&mut particles.lifetime, 0.05..=8.0)
                                    .text("Lifetime"),
                            );
                            ui.add(egui::Slider::new(&mut particles.speed, 0.0..=12.0).text("Speed"));
                            ui.add(egui::Slider::new(&mut particles.size, 0.02..=1.0).text("Size"));
                            ui.add(
                                egui::Slider::new(&mut particles.gravity, -20.0..=4.0).text("Gravity"),
                            );
                            color_edit(ui, "Color", &mut particles.color);
                            color_edit(ui, "End Color", &mut particles.color_end);
                        }
                        ComponentKind::WorldLabel(label) => {
                            ui.checkbox(&mut label.scene.visible, "Visible");
                            ui.add(line(&mut label.text));
                            color_edit(ui, "Color", &mut label.color);
                            ui.add(egui::Slider::new(&mut label.size, 8.0..=48.0).text("Size"));
                        }
                        ComponentKind::Ocean(ocean) => {
                            ui.checkbox(&mut ocean.scene.visible, "Visible");
                            ui.add(egui::Slider::new(&mut ocean.size, 64.0..=2000.0).text("Size"));
                            ui.add(egui::Slider::new(&mut ocean.wave_amp, 0.0..=2.0).text("Wave Amp"));
                            ui.add(egui::Slider::new(&mut ocean.wave_speed, 0.0..=4.0).text("Wave Speed"));
                            ui.add(egui::Slider::new(&mut ocean.wave_scale, 0.1..=4.0).text("Wave Scale"));
                            ui.add(egui::Slider::new(&mut ocean.opacity, 0.2..=1.0).text("Opacity"));
                            ui.add(egui::Slider::new(&mut ocean.caustic_strength, 0.0..=1.5).text("Caustics"));
                            ui.add(egui::Slider::new(&mut ocean.foam_strength, 0.0..=1.5).text("Foam"));
                            ui.add(egui::Slider::new(&mut ocean.shore_radius, 0.0..=200.0).text("Shore Radius"));
                            color_edit(ui, "Shallow", &mut ocean.shallow_color);
                            color_edit(ui, "Deep", &mut ocean.deep_color);
                            color_edit(ui, "Foam Color", &mut ocean.foam_color);
                        }
                        ComponentKind::Line(line) => {
                            ui.checkbox(&mut line.scene.visible, "Visible");
                            ui.add(egui::Slider::new(&mut line.sag, 0.0..=4.0).text("Sag"));
                            ui.add(egui::Slider::new(&mut line.width, 0.005..=0.5).text("Width"));
                            color_edit(ui, "Color", &mut line.color);
                        }
                    }
                });
        });
    }

    if let Some(idx) = remove_idx {
        actor.components.remove(idx);
    }
}

fn draw_terrain_inspector(
    ui: &mut egui::Ui,
    t: &mut TerrainComponent,
    ui_state: &mut EditorUiState,
) {
    ui.checkbox(
        &mut ui_state.terrain_edit_mode,
        "Landscape Edit Mode (Viewport)",
    );
    if ui_state.terrain_edit_mode {
        ui.horizontal_wrapped(|ui| {
            for kind in TerrainBrushKind::ALL {
                ui.selectable_value(&mut ui_state.terrain_brush_kind, kind, kind.label());
            }
        });
        ui.add(
            egui::Slider::new(&mut ui_state.terrain_brush_radius, 1.0..=32.0).text("Brush Radius"),
        );
        ui.add(
            egui::Slider::new(&mut ui_state.terrain_brush_strength, 0.05..=2.5)
                .text("Brush Strength"),
        );
        ui.add(egui::Slider::new(&mut ui_state.terrain_brush_falloff, 0.0..=1.0).text("Falloff"));
        if ui_state.terrain_brush_kind == TerrainBrushKind::Paint {
            ui.horizontal_wrapped(|ui| {
                ui.label("Paint Layer:");
                for i in 0..4 {
                    ui.selectable_value(&mut ui_state.terrain_paint_layer, i, &t.layers[i].name);
                }
            });
        }
    }

    ui.separator();
    ui.strong("Landscape Geometry");
    let mut geo_changed = false;
    ui.checkbox(&mut t.scene.visible, "Visible");
    ui.checkbox(&mut t.cast_shadow, "Cast Shadows");
    ui.horizontal(|ui| {
        ui.label(format!("Resolution: {}x{}", t.resolution, t.resolution));
        for &res in &[65u32, 129, 257] {
            if ui
                .selectable_label(t.resolution == res, format!("{res}"))
                .clicked()
            {
                t.resize(res);
            }
        }
    });
    if ui
        .add(egui::Slider::new(&mut t.size_xz, 32.0..=512.0).text("Size XZ (m)"))
        .changed()
    {
        geo_changed = true;
    }
    if ui
        .add(egui::Slider::new(&mut t.chunk_grid, 1..=8).text("Chunk Grid"))
        .changed()
    {
        geo_changed = true;
    }
    if geo_changed {
        t.bump_revision();
    }

    ui.separator();
    ui.strong("Procedural Generation");
    ui.horizontal(|ui| {
        ui.label("Seed:");
        ui.add(egui::DragValue::new(&mut ui_state.terrain_gen_seed).range(0..=99999));
    });
    ui.add(
        egui::Slider::new(&mut ui_state.terrain_gen_amplitude, 1.0..=64.0).text("Amplitude (m)"),
    );
    ui.add(egui::Slider::new(&mut ui_state.terrain_gen_frequency, 0.004..=0.10).text("Frequency"));
    ui.horizontal_wrapped(|ui| {
        for preset in TerrainPreset::ALL {
            if ui.button(preset.label()).clicked() {
                t.generate_preset(
                    preset,
                    ui_state.terrain_gen_seed,
                    ui_state.terrain_gen_amplitude,
                    ui_state.terrain_gen_frequency,
                );
            }
        }
    });

    ui.separator();
    ui.strong("Auto-Slope & Splat Layers");
    ui.checkbox(&mut t.auto_slope_rock, "Auto-Slope Cliff Rock");
    if t.auto_slope_rock {
        ui.add(egui::Slider::new(&mut t.slope_rock_start, 0.05..=0.8).text("Slope Start"));
        ui.add(egui::Slider::new(&mut t.slope_rock_end, 0.10..=0.95).text("Slope End"));
    }
    for (i, layer) in t.layers.iter_mut().enumerate() {
        ui.push_id(i, |ui| {
            egui::CollapsingHeader::new(format!("Layer {i}: {}", layer.name))
                .default_open(false)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Name:");
                        ui.add(line(&mut layer.name));
                    });
                    color_edit(ui, "Tint", &mut layer.color);
                    ui.add(egui::Slider::new(&mut layer.roughness, 0.05..=1.0).text("Roughness"));
                    ui.add(egui::Slider::new(&mut layer.metallic, 0.0..=1.0).text("Metallic"));
                    ui.add(egui::Slider::new(&mut layer.uv_scale, 0.02..=2.0).text("UV Scale"));
                    optional_path_row(ui, "Base Color", &mut layer.base_color_texture);
                    optional_path_row(ui, "Normal Map", &mut layer.normal_texture);
                });
        });
    }
}

/// `rows` is how high it is at least.
pub fn draw_lua_editor(ui: &mut egui::Ui, source: &mut String, rows: usize) {
    let mut layouter = |ui: &egui::Ui, buffer: &dyn egui::TextBuffer, wrap_width: f32| {
        let mut job = lua_syntax_layout(buffer.as_str(), ui.style());
        job.wrap.max_width = wrap_width;
        ui.fonts_mut(|fonts| fonts.layout_job(job))
    };
    let output = egui::TextEdit::multiline(source)
        .code_editor()
        .desired_rows(rows)
        .desired_width(f32::INFINITY)
        .layouter(&mut layouter)
        .show(ui);

    // A tap on a hint takes the focus from the text before the tap is over, so what was shown last
    // stays as long as the finger is on it.
    let popup = output.response.id.with("hints");
    let shown: Option<(usize, egui::Rect)> = ui.data(|data| data.get_temp(popup));
    let cursor = if output.response.has_focus() {
        output.cursor_range.filter(|range| range.is_empty()).map(|range| range.primary.index.0)
    } else {
        let finger = ui.input(|input| input.pointer.latest_pos());
        shown.filter(|(_, rect)| finger.is_some_and(|at| rect.contains(at))).map(|(cursor, _)| cursor)
    };
    let hints = cursor.and_then(|cursor| Some((cursor, script_help::suggest(source, cursor)?)));
    let Some((cursor, (place, hints))) = hints else {
        ui.data_mut(|data| data.remove::<(usize, egui::Rect)>(popup));
        return;
    };
    // By the line that is being written, above it where there is no room below.
    let line = output.galley.pos_from_cursor(egui::text::CCursor::new(cursor)).translate(output.galley_pos.to_vec2());
    let screen = ui.ctx().content_rect();
    let below = screen.bottom() - line.bottom();
    let above = line.top() - screen.top();
    let (at, pivot) = if below >= 200.0 || below >= above {
        (line.left_bottom() + egui::vec2(0.0, 4.0), egui::Align2::LEFT_TOP)
    } else {
        (line.left_top() - egui::vec2(0.0, 4.0), egui::Align2::LEFT_BOTTOM)
    };
    let mut chosen = None;
    let area = egui::Area::new(popup).order(egui::Order::Foreground).fixed_pos(at).pivot(pivot).constrain(true);
    let area = area.show(ui.ctx(), |ui| {
        egui::Frame::popup(ui.style()).show(ui, |ui| {
            ui.set_width(520.0_f32.min(screen.width() - 32.0));
            let height = (below.max(above) - 32.0).clamp(60.0, 180.0);
            egui::ScrollArea::vertical().max_height(height).show(ui, |ui| {
                for hint in hints {
                    let text = egui::RichText::new(hint.signature).monospace();
                    let row = ui.selectable_label(false, text).on_hover_text(&hint.description);
                    ui.add(egui::Label::new(egui::RichText::new(&hint.description).small().weak()).truncate());
                    if row.clicked() {
                        chosen = Some(hint);
                    }
                }
            });
        });
    });
    ui.data_mut(|data| data.insert_temp(popup, (cursor, area.response.rect)));
    let Some(hint) = chosen else {
        return;
    };
    let cursor = script_help::insert(source, place, hint);
    let mut state = egui::TextEdit::load_state(ui.ctx(), output.response.id).unwrap_or_default();
    state
        .cursor
        .set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(cursor))));
    state.store(ui.ctx(), output.response.id);
    // The next letters go on where the hint ended.
    output.response.request_focus();
}

fn lua_syntax_layout(source: &str, style: &egui::Style) -> egui::text::LayoutJob {
    use egui::{Color32, TextStyle};

    let font_id = TextStyle::Monospace.resolve(style);
    let default_color = style.visuals.text_color();
    let mut job = egui::text::LayoutJob::default();
    job.keep_trailing_whitespace = true;
    if source.is_empty() {
        return egui::text::LayoutJob::simple(String::new(), font_id, default_color, f32::INFINITY);
    }

    let bytes = source.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        let start = index;
        let color = if bytes[index].is_ascii_whitespace() {
            index += source[index..]
                .chars()
                .take_while(|character| character.is_whitespace())
                .map(char::len_utf8)
                .sum::<usize>();
            default_color
        } else if bytes[index] == b'-' && bytes.get(index + 1) == Some(&b'-') {
            if source[index..].starts_with("--[[") {
                index = source[index + 4..]
                    .find("]]")
                    .map_or(bytes.len(), |offset| index + 4 + offset + 2);
            } else {
                index = source[index..]
                    .find('\n')
                    .map_or(bytes.len(), |offset| index + offset);
            }
            Color32::from_rgb(106, 153, 85)
        } else if bytes[index] == b'\'' || bytes[index] == b'"' {
            let delimiter = bytes[index];
            index += 1;
            while index < bytes.len() {
                if bytes[index] == b'\\' {
                    index += 1;
                    if index < bytes.len() {
                        index += source[index..].chars().next().map_or(0, char::len_utf8);
                    }
                } else if bytes[index] == delimiter {
                    index += 1;
                    break;
                } else {
                    index += source[index..].chars().next().map_or(1, char::len_utf8);
                }
            }
            Color32::from_rgb(206, 145, 120)
        } else if source[index..].starts_with("[[") {
            index = source[index + 2..]
                .find("]]")
                .map_or(bytes.len(), |offset| index + 2 + offset + 2);
            Color32::from_rgb(206, 145, 120)
        } else if bytes[index].is_ascii_digit() {
            index += 1;
            while index < bytes.len()
                && (bytes[index].is_ascii_alphanumeric()
                    || bytes[index] == b'.'
                    || bytes[index] == b'_')
            {
                index += 1;
            }
            Color32::from_rgb(181, 206, 168)
        } else if bytes[index].is_ascii_alphabetic() || bytes[index] == b'_' {
            index += 1;
            while index < bytes.len()
                && (bytes[index].is_ascii_alphanumeric() || bytes[index] == b'_')
            {
                index += 1;
            }
            let identifier = &source[start..index];
            if matches!(
                identifier,
                "and"
                    | "break"
                    | "do"
                    | "else"
                    | "elseif"
                    | "end"
                    | "false"
                    | "for"
                    | "function"
                    | "goto"
                    | "if"
                    | "in"
                    | "local"
                    | "nil"
                    | "not"
                    | "or"
                    | "repeat"
                    | "return"
                    | "then"
                    | "true"
                    | "until"
                    | "while"
            ) {
                Color32::from_rgb(197, 134, 192)
            } else if matches!(identifier, "self" | "Engine" | "World" | "Input") {
                Color32::from_rgb(86, 156, 214)
            } else {
                default_color
            }
        } else {
            index += source[index..].chars().next().map_or(1, char::len_utf8);
            default_color
        };

        let format = egui::text::TextFormat {
            font_id: font_id.clone(),
            color,
            ..Default::default()
        };
        job.append(&source[start..index], 0.0, format);
    }
    job
}

fn draw_world_environment(ui: &mut egui::Ui, world: &mut World) {
    let env = &mut world.environment;

    egui::CollapsingHeader::new("Sky Atmosphere (Rayleigh + Mie)")
        .default_open(true)
        .show(ui, |ui| {
            ui.add(
                egui::Slider::new(&mut env.atmosphere.sun_elevation_deg, -8.0..=88.0)
                    .text("Sun Elevation"),
            );
            ui.add(
                egui::Slider::new(&mut env.atmosphere.sun_azimuth_deg, -180.0..=180.0)
                    .text("Sun Azimuth"),
            );
            ui.add(
                egui::Slider::new(&mut env.atmosphere.sky_intensity, 0.1..=4.0)
                    .text("Sky Intensity"),
            );
            ui.add(
                egui::Slider::new(&mut env.atmosphere.rayleigh_scale, 0.1..=3.0).text("Rayleigh"),
            );
            ui.add(egui::Slider::new(&mut env.atmosphere.mie_scale, 0.0..=3.0).text("Mie Haze"));
            ui.add(
                egui::Slider::new(&mut env.atmosphere.mie_anisotropy, 0.1..=0.92)
                    .text("Mie Anisotropy"),
            );
            color_edit(ui, "Zenith Tint", &mut env.atmosphere.zenith_tint);
            color_edit(ui, "Horizon Tint", &mut env.atmosphere.horizon_tint);
        });

    egui::CollapsingHeader::new("Exponential Height Fog")
        .default_open(true)
        .show(ui, |ui| {
            ui.checkbox(&mut env.height_fog.enabled, "Fog Enabled");
            ui.add(egui::Slider::new(&mut env.height_fog.density, 0.0..=0.08).text("Density"));
            ui.add(
                egui::Slider::new(&mut env.height_fog.height_falloff, 0.01..=1.0)
                    .text("Height Falloff"),
            );
            ui.add(
                egui::Slider::new(&mut env.height_fog.base_height, -20.0..=20.0)
                    .text("Base Height"),
            );
            color_edit(
                ui,
                "Inscatter Color",
                &mut env.height_fog.inscattering_color,
            );
            color_edit(
                ui,
                "Sun Inscatter",
                &mut env.height_fog.directional_inscattering_color,
            );
        });

    egui::CollapsingHeader::new("Post-Process (SSAO, Bloom, Tonemapping)")
        .default_open(true)
        .show(ui, |ui| {
            egui::ComboBox::from_label("Tonemapper")
                .selected_text(env.post_process.tonemap.label())
                .show_ui(ui, |ui| {
                    for mode in TonemapMode::ALL {
                        ui.selectable_value(&mut env.post_process.tonemap, mode, mode.label());
                    }
                });
            ui.add(
                egui::Slider::new(&mut env.post_process.exposure_ev, -4.0..=4.0)
                    .text("Exposure (EV)"),
            );
            ui.add(egui::Slider::new(&mut env.post_process.contrast, 0.6..=1.5).text("Contrast"));
            ui.add(
                egui::Slider::new(&mut env.post_process.saturation, 0.0..=1.8).text("Saturation"),
            );

            ui.separator();
            ui.checkbox(&mut env.post_process.bloom_enabled, "HDR Bloom");
            ui.add(
                egui::Slider::new(&mut env.post_process.bloom_threshold, 0.2..=4.0)
                    .text("Bloom Threshold"),
            );
            ui.add(
                egui::Slider::new(&mut env.post_process.bloom_intensity, 0.0..=1.5)
                    .text("Bloom Intensity"),
            );

            ui.separator();
            ui.checkbox(&mut env.post_process.ssao_enabled, "GTAO");
            ui.checkbox(&mut env.post_process.ssr_enabled, "Screen reflections");
            ui.checkbox(&mut env.post_process.contact_shadows, "Contact shadows");
            ui.checkbox(&mut env.post_process.volumetrics, "Volumetric light");
            ui.checkbox(&mut env.post_process.probes, "Local reflection probe");
            ui.add(
                egui::Slider::new(&mut env.post_process.ssao_radius, 0.2..=3.0).text("SSAO Radius"),
            );
            ui.add(
                egui::Slider::new(&mut env.post_process.ssao_intensity, 0.0..=2.0)
                    .text("SSAO Intensity"),
            );

            ui.separator();
            ui.checkbox(
                &mut env.post_process.taa_enabled,
                "TAA (Temporal Anti-Aliasing)",
            );
            ui.add(
                egui::Slider::new(&mut env.post_process.vignette_intensity, 0.0..=0.8)
                    .text("Vignette"),
            );
            ui.add(
                egui::Slider::new(&mut env.post_process.chromatic_aberration, 0.0..=0.01)
                    .text("Chromatic Aberration"),
            );
            ui.add(
                egui::Slider::new(&mut env.post_process.film_grain, 0.0..=0.2).text("Film Grain"),
            );

            ui.separator();
            ui.label("Retro look");
            ui.add(
                egui::Slider::new(&mut env.post_process.pixel_rows, 0..=720)
                    .text("Pixel Rows (0 = off)"),
            );
            ui.add(
                egui::Slider::new(&mut env.post_process.color_levels, 0..=64)
                    .text("Color Levels (0 = all)"),
            );
            ui.add(egui::Slider::new(&mut env.post_process.dithering, 0.0..=1.0).text("Dithering"));
            ui.add(
                egui::Slider::new(&mut env.post_process.lens_distortion, 0.0..=0.5)
                    .text("Lens Distortion"),
            );
        });
}

fn vec3_drag_row(ui: &mut egui::Ui, label: &str, v: &mut Vec3, speed: f32) {
    ui.horizontal(|ui| {
        ui.label(format!("{label:<9}"));
        ui.add(egui::DragValue::new(&mut v.x).speed(speed).prefix("X "));
        ui.add(egui::DragValue::new(&mut v.y).speed(speed).prefix("Y "));
        ui.add(egui::DragValue::new(&mut v.z).speed(speed).prefix("Z "));
    });
}

fn color_edit(ui: &mut egui::Ui, label: &str, color: &mut Color) {
    let mut rgb = [color.r, color.g, color.b];
    ui.horizontal(|ui| {
        if ui.color_edit_button_rgb(&mut rgb).changed() {
            color.r = rgb[0];
            color.g = rgb[1];
            color.b = rgb[2];
        }
        ui.label(label);
    });
}

/// The path of a picture, or none.
fn optional_path_row(ui: &mut egui::Ui, label: &str, value: &mut Option<String>) {
    let mut text = value.clone().unwrap_or_default();
    if path_row(ui, label, ad_assets::AssetKind::Texture, &mut text) {
        *value = Some(text.trim().to_string()).filter(|text| !text.is_empty());
    }
}
