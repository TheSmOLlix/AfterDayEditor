//! The editor for fingers: a bar on top, a rail with panels that slide in, and the 3D view with
//! gestures. It shows the same parts as the editor for a mouse, see `ui.rs`.

use ad_core::EngineLog;
use ad_render::CameraView;
use ad_world::{ActorId, TerrainBrushKind, World};
use egui::{Color32, Pos2, Rect, Vec2};

use crate::game::Game;
use crate::gestures::{Controls, Gestures, Motion};
use crate::gizmo::{viewport_ray, GizmoMode};
use crate::keyboard::Keyboard;
use crate::settings::SCALES;
use crate::ui::{
    delete_actor, draw_content_browser, draw_game, draw_gizmo, draw_inspector, draw_log, draw_marks, draw_outliner,
    draw_spawn_menu, draw_terrain_tools, save_command, show_viewport, Brush, EditorUiState, InspectorTab, UiCommand,
};

#[derive(Clone, Copy, PartialEq, Debug)]
enum Side {
    Scene,
    Files,
    Log,
}

const BAR: f32 = 54.0;
const RAIL: f32 = 70.0;

#[derive(Default)]
pub struct Tablet {
    pub keyboard: Keyboard,
    pub gestures: Gestures,
    /// What the fingers want of the camera, until it takes it.
    pub motion: Motion,
    left: Option<Side>,
    right: bool,
    /// The tablet's "back" was pressed.
    pub back: bool,
    /// The brush digs instead of raising.
    dig: bool,
    /// Buttons over the view, where the last frame had them.
    covers: Vec<Rect>,
    /// The button that ends playing.
    pub stop: Option<Rect>,
    /// The height of the view in points, by which distances of fingers are measured.
    pub view_height: f32,
    keyboard_was_open: bool,
}

/// Makes everything big enough for a finger, or small again for a mouse.
pub fn dress(ctx: &egui::Context, touch: bool, scale: f32) {
    ctx.set_zoom_factor(scale);
    // Ctrl + and - change the setting, which is remembered, instead of egui's own zoom.
    ctx.options_mut(|options| options.zoom_with_keyboard = false);
    let mut style = egui::Style::default();
    if touch {
        let space = &mut style.spacing;
        space.item_spacing = Vec2::new(8.0, 7.0);
        space.button_padding = Vec2::new(11.0, 8.0);
        space.interact_size = Vec2::new(48.0, 38.0);
        space.icon_width = 24.0;
        space.icon_width_inner = 14.0;
        space.icon_spacing = 8.0;
        space.slider_width = 130.0;
        space.slider_rail_height = 10.0;
        space.combo_width = 150.0;
        space.text_edit_width = 170.0;
        space.menu_margin = 8.into();
        // Beside the sliders there is always a place to scroll by.
        space.scroll = egui::style::ScrollStyle::solid();
        space.scroll.bar_width = 14.0;
        space.scroll.handle_min_length = 40.0;
        style.interaction.resize_grab_radius_side = 14.0;
        style.interaction.interact_radius = 8.0;
        style.interaction.selectable_labels = false;
        style.interaction.tooltip_delay = 1.0;
        for (kind, size) in [
            (egui::TextStyle::Body, 14.5),
            (egui::TextStyle::Button, 14.5),
            (egui::TextStyle::Small, 11.5),
            (egui::TextStyle::Monospace, 14.5),
            (egui::TextStyle::Heading, 20.0),
        ] {
            if let Some(font) = style.text_styles.get_mut(&kind) {
                font.size = size;
            }
        }
        style.visuals = egui::Visuals::dark();
        let look = &mut style.visuals;
        look.panel_fill = Color32::from_rgb(27, 29, 34);
        look.window_fill = Color32::from_rgb(33, 36, 42);
        look.extreme_bg_color = Color32::from_rgb(17, 18, 22);
        look.selection.bg_fill = Color32::from_rgb(38, 104, 184);
        look.widgets.inactive.weak_bg_fill = Color32::from_rgb(52, 56, 65);
        look.widgets.inactive.bg_fill = Color32::from_rgb(66, 71, 82);
        for part in [&mut look.widgets.inactive, &mut look.widgets.hovered, &mut look.widgets.active, &mut look.widgets.open] {
            part.corner_radius = 7.into();
            part.expansion = 0.0;
        }
        look.widgets.noninteractive.fg_stroke.color = Color32::from_gray(200);
    }
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|old| {
        let animation = old.animation_time;
        *old = style.clone();
        old.animation_time = animation;
    });
}

impl Tablet {
    /// The keyboard has just covered the lower half: the field that is typed into comes up. Called
    /// at the end of what can be scrolled.
    pub fn keep_field_in_sight(&self, ui: &mut egui::Ui) {
        if self.keyboard.is_open() == self.keyboard_was_open {
            return;
        }
        let field = ui.memory(|memory| memory.focused());
        let Some(field) = field.and_then(|id| ui.ctx().read_response(id)) else { return };
        if ui.min_rect().x_range().contains(field.rect.center().x) {
            ui.scroll_to_rect(field.rect, Some(egui::Align::Center));
        }
    }

    fn open_right(&mut self, narrow: bool) {
        self.right = true;
        if narrow {
            self.left = None;
        }
    }
}

pub fn draw(
    ui: &mut egui::Ui,
    world: &mut World,
    ui_state: &mut EditorUiState,
    log: &mut EngineLog,
    camera: &CameraView,
    game: &mut Game,
    cmd: &mut UiCommand,
) {
    let back = std::mem::take(&mut ui_state.tablet.back);
    ui_state.tablet.stop = None;
    if world.is_playing {
        if back {
            *cmd = UiCommand::StopPlay;
        }
        draw_playing(ui, world, ui_state, log, game, cmd);
        return;
    }
    let screen = ui.ctx().content_rect();
    let upright = screen.width() < screen.height();
    // Too narrow for two panels beside the view.
    let narrow = upright || screen.width() < 940.0;
    if back {
        go_back(ui_state, cmd);
    }

    egui::Panel::top("touch_bar").exact_size(BAR).show(ui, |ui| draw_bar(ui, world, ui_state, camera, cmd));
    if upright {
        egui::Panel::bottom("touch_rail").exact_size(56.0).show(ui, |ui| {
            ui.horizontal_centered(|ui| draw_rail(ui, ui_state, narrow));
        });
        let tablet = &ui_state.tablet;
        if tablet.left.is_some() || tablet.right {
            let sheet = egui::Panel::bottom("touch_sheet").resizable(true).default_size(screen.height() * 0.4);
            sheet.size_range(120.0..=screen.height() * 0.7).show(ui, |ui| {
                if let Some(side) = ui_state.tablet.left {
                    draw_side(ui, side, world, ui_state, log, cmd);
                } else {
                    draw_inspector_tabs(ui, world, ui_state);
                }
            });
        }
    } else {
        egui::Panel::left("touch_rail").exact_size(RAIL).resizable(false).show(ui, |ui| {
            ui.vertical_centered(|ui| draw_rail(ui, ui_state, narrow));
        });
        let most = screen.width() * if narrow { 0.6 } else { 0.4 };
        if let Some(side) = ui_state.tablet.left {
            let panel = egui::Panel::left("touch_left").resizable(true).default_size(290.0);
            panel.size_range(220.0..=most.max(300.0)).show(ui, |ui| draw_side(ui, side, world, ui_state, log, cmd));
        }
        if ui_state.tablet.right {
            let panel = egui::Panel::right("touch_right").resizable(true).default_size(350.0);
            panel.size_range(300.0..=most.max(360.0)).show(ui, |ui| draw_inspector_tabs(ui, world, ui_state));
        }
    }
    let nothing = egui::Frame::new().fill(Color32::BLACK);
    egui::CentralPanel::default().frame(nothing).show(ui, |ui| {
        if let Some(view) = show_viewport(ui, ui_state) {
            draw_view(ui, view.rect, world, ui_state, camera, narrow, cmd);
        }
    });
    ui_state.tablet.keyboard_was_open = ui_state.tablet.keyboard.is_open();
}

/// What the tablet's "back" does: it closes the last thing that was opened.
fn go_back(ui_state: &mut EditorUiState, cmd: &mut UiCommand) {
    if ui_state.browser.take().is_some() || ui_state.material_graph_asset.take().is_some() {
        ui_state.material_graph_path = None;
    } else if ui_state.tablet.left.take().is_some() || std::mem::take(&mut ui_state.tablet.right) {
        // One panel at a time.
    } else if ui_state.terrain_edit_mode {
        ui_state.terrain_edit_mode = false;
    } else if ui_state.selected_actor.take().is_some() {
        // The next one leaves.
    } else if ui_state.alone.is_some() {
        *cmd = UiCommand::CloseActor;
    } else {
        *cmd = UiCommand::ShowProjectManager;
    }
}

fn draw_playing(
    ui: &mut egui::Ui,
    world: &World,
    ui_state: &mut EditorUiState,
    log: &mut EngineLog,
    game: &mut Game,
    cmd: &mut UiCommand,
) {
    let nothing = egui::Frame::new().fill(Color32::BLACK);
    egui::CentralPanel::default().frame(nothing).show(ui, |ui| {
        let Some(view) = show_viewport(ui, ui_state) else { return };
        if world.local_player().is_none() && !game.has_screens() {
            fly(ui, view.rect, ui_state);
        }
        draw_game(ui, view.rect, world, ui_state, log, game);
    });
    let place = egui::Area::new(egui::Id::unique("stop_playing"))
        .order(egui::Order::Foreground)
        .anchor(egui::Align2::CENTER_TOP, Vec2::new(0.0, 6.0))
        .show(ui.ctx(), |ui| {
            let button = egui::Button::new(egui::RichText::new("⏹ Stop").color(Color32::WHITE));
            if ui.add(button.fill(Color32::from_rgba_unmultiplied(170, 40, 40, 190))).clicked() {
                *cmd = UiCommand::StopPlay;
            }
        });
    ui_state.tablet.stop = Some(place.response.rect);
}

/// Without a player the fingers keep moving the editor's camera.
fn fly(ui: &egui::Ui, view: Rect, ui_state: &mut EditorUiState) {
    let controls = Controls::of(view);
    let tablet = &mut ui_state.tablet;
    let stop = tablet.stop;
    let read = tablet.gestures.read(ui, controls.as_ref(), |at| view.contains(at) && !stop.is_some_and(|r| r.contains(at)));
    tablet.motion = read.motion;
    tablet.view_height = view.height();
    if let Some(controls) = controls {
        tablet.gestures.draw(&ui.painter_at(view), &controls);
    }
}

fn draw_bar(
    ui: &mut egui::Ui,
    world: &mut World,
    ui_state: &mut EditorUiState,
    camera: &CameraView,
    cmd: &mut UiCommand,
) {
    ui.horizontal_centered(|ui| {
        #[cfg(not(target_arch = "wasm32"))]
        let news = ui_state.github.waiting() > 0;
        #[cfg(target_arch = "wasm32")]
        let news = false;
        crate::ui::lasting_menu(ui, if news { "☰ •" } else { "☰" }, false, |ui| draw_menu(ui, ui_state, cmd));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui_state.alone.is_some() {
                if ui.button("✔ Done").on_hover_text("Back to the scene").clicked() {
                    *cmd = UiCommand::CloseActor;
                }
            } else {
                let play = egui::Button::new(egui::RichText::new("▶ Play").strong().color(Color32::WHITE));
                if ui.add(play.fill(Color32::from_rgb(36, 122, 62))).clicked() {
                    *cmd = if ui_state.project_has_menu { UiCommand::StartGame } else { UiCommand::StartPlay };
                }
            }
            if ui.button("Save").clicked() {
                *cmd = save_command(ui_state);
            }
            ui.separator();
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                egui::ScrollArea::horizontal()
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                    .show(ui, |ui| ui.horizontal_centered(|ui| draw_tools(ui, world, ui_state, camera, cmd)));
            });
        });
    });
}

fn draw_tools(
    ui: &mut egui::Ui,
    world: &mut World,
    ui_state: &mut EditorUiState,
    camera: &CameraView,
    cmd: &mut UiCommand,
) {
    if ui.add_enabled(ui_state.history.can_undo(), egui::Button::new("⟲")).on_hover_text("Undo").clicked() {
        *cmd = UiCommand::Undo;
    }
    if ui.add_enabled(ui_state.history.can_redo(), egui::Button::new("⟳")).on_hover_text("Redo").clicked() {
        *cmd = UiCommand::Redo;
    }
    ui.separator();
    if ui_state.alone.is_none() {
        ui.menu_button("➕ Add", |ui| {
            ui.set_min_width(230.0);
            egui::ScrollArea::vertical().max_height(ui.ctx().content_rect().height() * 0.7).show(ui, |ui| {
                draw_spawn_menu(ui, world, ui_state, camera, cmd);
            });
        });
        ui.separator();
    }
    for (mode, name) in [(GizmoMode::Location, "Move"), (GizmoMode::Rotation, "Rotate"), (GizmoMode::Scale, "Scale")] {
        ui.selectable_value(&mut ui_state.gizmo_mode, mode, name);
    }
    if ui.selectable_label(ui_state.settings.snap, "Snap").on_hover_text("In steps").clicked() {
        ui_state.settings.snap ^= true;
        ui_state.settings.save();
    }
    if let Some(name) = &ui_state.alone {
        ui.separator();
        ui.colored_label(Color32::from_rgb(245, 194, 66), format!("Only {name}"));
    }
}

fn draw_menu(ui: &mut egui::Ui, ui_state: &mut EditorUiState, cmd: &mut UiCommand) {
    ui.set_min_width(260.0);
    ui.strong(&ui_state.active_project_name);
    let mut item = |ui: &mut egui::Ui, label: &str, make: UiCommand| {
        if ui.button(label).clicked() {
            *cmd = make;
            ui.close();
        }
    };
    if ui_state.alone.is_none() {
        item(ui, "Projects", UiCommand::ShowProjectManager);
        crate::ui::github_button(ui, ui_state);
        crate::ui::agent_button(ui, ui_state);
        let scene = std::path::PathBuf::from(&ui_state.world_file_path);
        item(ui, "Load the saved scene again", UiCommand::LoadWorld(scene));
        if ui_state.project_has_menu {
            item(ui, "Play only this level", UiCommand::StartPlay);
        }
        item(ui, "Reload Lua", UiCommand::ReloadLua);
    }
    ui.separator();
    let mut settings = ui_state.settings.clone();
    ui.horizontal(|ui| {
        ui.label("Size");
        for (sign, step) in [("−", -0.1), ("+", 0.1)] {
            if ui.add(egui::Button::new(sign).min_size(Vec2::new(44.0, 38.0))).clicked() {
                let next = ((settings.scale + step) * 10.0).round() / 10.0;
                settings.scale = next.clamp(*SCALES.start(), *SCALES.end());
            }
        }
        ui.label(format!("{:.0}%", settings.scale * 100.0));
    });
    ui.checkbox(&mut settings.keyboard, "Keyboard on the screen");
    ui.checkbox(&mut settings.orbit, "Turn around the selected thing");
    if cfg!(not(target_os = "android")) {
        ui.checkbox(&mut settings.touch, "Touch interface");
    }
    if settings != ui_state.settings {
        ui_state.settings = settings;
        ui_state.settings.save();
    }
    ui.separator();
    ui.checkbox(&mut ui_state.use_gameplay_camera_in_play, "Use CameraActor in Play");
    ui.checkbox(&mut ui_state.show_physics_debug, "Show colliders");
    ui.checkbox(&mut ui_state.show_profiler, "Show statistics");
}

fn draw_rail(ui: &mut egui::Ui, ui_state: &mut EditorUiState, narrow: bool) {
    let tablet = &mut ui_state.tablet;
    let entry = |ui: &mut egui::Ui, icon: &str, name: &str, on: bool| {
        let mut text = egui::text::LayoutJob { halign: egui::Align::Center, ..Default::default() };
        let color = if on { Color32::WHITE } else { ui.visuals().text_color() };
        text.append(&format!("{icon}\n"), 0.0, egui::TextFormat::simple(egui::FontId::proportional(19.0), color));
        text.append(name, 0.0, egui::TextFormat::simple(egui::FontId::proportional(11.0), color));
        ui.spacing_mut().button_padding.x = 2.0;
        let button = egui::Button::selectable(on, text).min_size(Vec2::new(RAIL - 14.0, 46.0));
        ui.add(button).clicked()
    };
    for (side, icon, name) in [(Side::Scene, "🌍", "Scene"), (Side::Files, "📁", "Files"), (Side::Log, "📋", "Log")] {
        let on = tablet.left == Some(side);
        if entry(ui, icon, name, on) {
            tablet.left = Some(side).filter(|_| !on);
            tablet.right &= !narrow || on;
        }
    }
    for (tab, icon, name) in
        [(InspectorTab::Details, "🔧", "Details"), (InspectorTab::WorldEnvironment, "☀", "World")]
    {
        let on = tablet.right && ui_state.inspector_tab == tab;
        if entry(ui, icon, name, on) {
            ui_state.inspector_tab = tab;
            if on {
                tablet.right = false;
            } else {
                tablet.open_right(narrow);
            }
        }
    }
}

fn draw_side(
    ui: &mut egui::Ui,
    side: Side,
    world: &mut World,
    ui_state: &mut EditorUiState,
    log: &mut EngineLog,
    cmd: &mut UiCommand,
) {
    ui.add_space(4.0);
    match side {
        Side::Scene => draw_outliner(ui, world, ui_state, cmd),
        Side::Files => draw_content_browser(ui, ui_state, ui.available_height(), cmd),
        Side::Log => draw_log(ui, log),
    }
}

fn draw_inspector_tabs(ui: &mut egui::Ui, world: &mut World, ui_state: &mut EditorUiState) {
    ui.add_space(4.0);
    draw_inspector(ui, world, ui_state);
}

/// The 3D view with its gestures and the buttons over it.
fn draw_view(
    ui: &mut egui::Ui,
    view: Rect,
    world: &mut World,
    ui_state: &mut EditorUiState,
    camera: &CameraView,
    narrow: bool,
    cmd: &mut UiCommand,
) {
    let ctx = ui.ctx().clone();
    let controls = Controls::of(view);
    let covers = std::mem::take(&mut ui_state.tablet.covers);
    // Closing a menu by a touch beside it is no touch of the view.
    let menu = egui::Popup::is_any_open(&ctx);
    let free = |at: Pos2| {
        let on_top = ctx.layer_id_at(at).is_some_and(|layer| layer.order != egui::Order::Background);
        view.contains(at) && !menu && !on_top && !covers.iter().any(|cover| cover.contains(at))
    };
    let mut read = ui_state.tablet.gestures.read(ui, controls.as_ref(), free);
    ui_state.tablet.view_height = view.height();

    let selected = ui_state.selected_actor.filter(|id| world.find_actor(*id).is_some());
    let land = selected.and_then(|id| world.find_actor(id)).is_some_and(|actor| {
        actor.components.iter().any(|comp| matches!(comp.kind, ad_world::ComponentKind::Terrain(_)))
    });
    ui_state.terrain_edit_mode &= land;
    if ui_state.terrain_edit_mode {
        let applies = read.hand.drags || read.tap.is_some();
        let brush = Brush { pointer: read.hand.at.or(read.tap), applies, invert: ui_state.tablet.dig };
        draw_terrain_tools(ui, world, ui_state, camera, view, brush, cmd);
        read.motion.turn = Vec2::ZERO;
    } else {
        ui_state.terrain_flatten_height = None;
        draw_marks(ui, world, camera, view);
        if draw_gizmo(ui, world, ui_state, camera, view, read.hand) {
            read.motion.turn = Vec2::ZERO;
        }
        if let Some(dir) = read.tap.and_then(|at| viewport_ray(at, view, camera)) {
            *cmd = UiCommand::Pick { from: camera.position, dir };
        }
    }
    ui_state.tablet.motion = read.motion;
    if let Some(controls) = &controls {
        ui_state.tablet.gestures.draw(&ui.painter_at(view), controls);
    }

    if ui_state.terrain_edit_mode {
        cover(ui, ui_state, "brush_bar", egui::Align2::CENTER_TOP, view, |ui, ui_state| draw_brush_bar(ui, ui_state));
    } else if let Some(id) = selected {
        cover(ui, ui_state, "selection_bar", egui::Align2::CENTER_BOTTOM, view, |ui, ui_state| {
            draw_selection_bar(ui, world, ui_state, id, narrow, cmd);
        });
    }
    if ui_state.show_profiler {
        let text = format!(
            "{:.0} FPS  {:.1} ms  {} actors  {} drawn",
            ui_state.fps,
            ui_state.frame_ms,
            world.actors.len(),
            ui_state.drawn_instances
        );
        let at = view.right_top() + Vec2::new(-10.0, 8.0);
        ui.painter().text(at, egui::Align2::RIGHT_TOP, text, egui::FontId::proportional(13.0), Color32::WHITE);
    }
}

/// Buttons over the view: whoever touches them does not touch it.
fn cover(
    ui: &egui::Ui,
    ui_state: &mut EditorUiState,
    name: &str,
    corner: egui::Align2,
    view: Rect,
    add: impl FnOnce(&mut egui::Ui, &mut EditorUiState),
) {
    let place = corner.pos_in_rect(&view.shrink(10.0));
    let area = egui::Area::new(egui::Id::unique(name)).order(egui::Order::Middle).pivot(corner).fixed_pos(place);
    let shown = area.constrain_to(view).show(ui.ctx(), |ui| {
        let frame = egui::Frame::new().fill(Color32::from_rgba_unmultiplied(24, 26, 31, 225)).corner_radius(10).inner_margin(6);
        frame.show(ui, |ui| add(ui, ui_state));
    });
    ui_state.tablet.covers.push(shown.response.rect);
}

fn draw_selection_bar(
    ui: &mut egui::Ui,
    world: &mut World,
    ui_state: &mut EditorUiState,
    id: ActorId,
    narrow: bool,
    cmd: &mut UiCommand,
) {
    ui.horizontal(|ui| {
        if let Some(actor) = world.find_actor(id) {
            let short: String = actor.name.chars().take(16).collect();
            ui.strong(short);
        }
        if ui.button("🔍").on_hover_text("Bring the camera there").clicked() {
            *cmd = UiCommand::Focus;
        }
        if ui_state.alone.is_none() && ui.button("Copy").clicked() {
            *cmd = UiCommand::Duplicate(id);
        }
        if ui_state.alone.is_none() && ui.button("🗑").on_hover_text("Delete").clicked() {
            delete_actor(world, ui_state, id);
        }
        if !ui_state.tablet.right && ui.button("Details").clicked() {
            ui_state.inspector_tab = InspectorTab::Details;
            ui_state.tablet.open_right(narrow);
        }
    });
}

fn draw_brush_bar(ui: &mut egui::Ui, ui_state: &mut EditorUiState) {
    ui.set_max_width(ui.available_width().min(640.0));
    ui.horizontal_wrapped(|ui| {
        for kind in TerrainBrushKind::ALL {
            ui.selectable_value(&mut ui_state.terrain_brush_kind, kind, kind.label());
        }
        ui.toggle_value(&mut ui_state.tablet.dig, "Lower");
        if ui.button("✔ Done").clicked() {
            ui_state.terrain_edit_mode = false;
        }
    });
    ui.horizontal(|ui| {
        ui.add(egui::Slider::new(&mut ui_state.terrain_brush_radius, 1.0..=32.0).text("Radius"));
        ui.add(egui::Slider::new(&mut ui_state.terrain_brush_strength, 0.05..=2.5).text("Strength"));
    });
    ui.small("One finger works, two fingers move the camera.");
}
