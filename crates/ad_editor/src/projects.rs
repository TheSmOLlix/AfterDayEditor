//! The first screen: the projects on this device and a new one.

use std::path::PathBuf;

use ad_core::{Color, Transform, Vec3};
use ad_world::{
    Actor, ComponentKind, DirectionalLightComponent, MeshShape, PbrMaterial, RigidBodyComponent, RigidBodyMode,
    StaticMeshComponent, World,
};

use crate::browse::{Browser, Purpose};
use crate::settings;
use crate::ui::{line, EditorUiState, UiCommand};

/// What a new project begins with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Template {
    /// Ground, light, some boxes and a player: ready to be played.
    Start,
    Showcase,
    Empty,
}

impl Template {
    pub const ALL: [Self; 3] = [Self::Start, Self::Showcase, Self::Empty];

    fn label(self) -> &'static str {
        match self {
            Self::Start => "Ready to play",
            Self::Showcase => "Materials and lights",
            Self::Empty => "Empty",
        }
    }

    pub fn world(self, name: &str) -> World {
        let mut world = match self {
            Self::Start => first_level(),
            Self::Showcase => World::create_default_showcase(),
            Self::Empty => World::new(name),
        };
        world.name = name.to_string();
        world
    }
}

fn first_level() -> World {
    let mut world = World::new("");
    let mut sun = Actor::new("Sun", "ADirectionalLight").with_tag("Sun");
    sun.root_transform.position = Vec3::new(-4.0, 6.0, -4.0);
    let light = DirectionalLightComponent { intensity: 3.0, ..Default::default() };
    sun.add_component("DirectionalLight", ComponentKind::DirectionalLight(light));
    world.spawn_actor(sun);
    let green = Color::rgb(0.30, 0.42, 0.24);
    let orange = Color::rgb(0.85, 0.42, 0.16);
    let blue = Color::rgb(0.18, 0.40, 0.75);
    for (name, place, size, color, mode) in [
        ("Ground", Vec3::new(0.0, -0.5, 0.0), Vec3::new(40.0, 1.0, 40.0), green, RigidBodyMode::Fixed),
        ("Step", Vec3::new(3.0, 0.25, -1.0), Vec3::new(3.0, 0.5, 3.0), blue, RigidBodyMode::Fixed),
        ("Box", Vec3::new(-2.0, 0.5, 0.0), Vec3::ONE, orange, RigidBodyMode::Dynamic),
        ("Box 2", Vec3::new(-2.0, 1.55, 0.0), Vec3::ONE, orange, RigidBodyMode::Dynamic),
    ] {
        let mut actor = Actor::new(name, "AStaticMeshActor")
            .with_transform(Transform::from_pos_rot_scale(place, Vec3::ZERO, size));
        let material = PbrMaterial { base_color: color, roughness: 0.8, metallic: 0.0, ..Default::default() };
        let mesh = StaticMeshComponent { shape: MeshShape::Cube, material, ..Default::default() };
        actor.add_component("Mesh", ComponentKind::StaticMesh(mesh));
        actor.add_component("Body", ComponentKind::RigidBody(RigidBodyComponent { mode, ..Default::default() }));
        world.spawn_actor(actor);
    }
    world.environment.post_process.exposure_ev = -0.6;
    world.spawn_player_actor("Player", Vec3::new(0.0, 1.0, 6.0));
    world
}

pub fn draw(ui: &mut egui::Ui, ui_state: &mut EditorUiState, cmd: &mut UiCommand) {
    egui::CentralPanel::default().show(ui, |ui| {
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            let width = ui.available_width().min(760.0);
            let side = (ui.available_width() - width) * 0.5;
            ui.horizontal_top(|ui| {
                ui.add_space(side);
                ui.vertical(|ui| {
                    ui.set_width(width);
                    draw_content(ui, ui_state, cmd);
                });
            });
        });
    });
}

fn draw_content(ui: &mut egui::Ui, ui_state: &mut EditorUiState, cmd: &mut UiCommand) {
    ui.add_space(18.0);
    ui.horizontal(|ui| {
        let logo = ui_state.icons.engine(ui.ctx());
        ui.image((logo, egui::Vec2::splat(52.0)));
        ui.vertical(|ui| {
            ui.heading("AfterDay Editor");
            ui.weak(format!("AfterDay Engine {}", ad_core::engine_version()));
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if settings::is_project(&ui_state.active_project_path) && ui.button("Back to project").clicked() {
                ui_state.project_manager_open = false;
                ui_state.project_manager_message.clear();
            }
            let choice = cfg!(not(target_os = "android"));
            if choice && ui.checkbox(&mut ui_state.settings.touch, "Touch interface").changed() {
                ui_state.settings.save();
            }
        });
    });
    ui.add_space(12.0);

    if !settings::may_read_files() {
        ui.group(|ui| {
            ui.set_width(ui.available_width());
            ui.strong("Access to your files");
            ui.label(
                "With it your projects lie in the folder AfterDayEditor of this tablet, stay there when the \
                 editor is removed, and you can import models, pictures and sounds. Without it they lie in \
                 the editor's own folder.",
            );
            if ui.button("Allow access").clicked() {
                settings::ask_for_files();
            }
        });
        ui.add_space(8.0);
    }

    ui.group(|ui| {
        ui.set_width(ui.available_width());
        ui.strong("New project");
        ui.horizontal_wrapped(|ui| {
            for template in Template::ALL {
                ui.selectable_value(&mut ui_state.new_project_template, template, template.label());
            }
        });
        ui.horizontal(|ui| {
            let create = "Create";
            let room = (ui.available_width() - 76.0).max(120.0);
            let field = line(&mut ui_state.new_project).hint_text("Name of the project");
            let typed = ui.add(field.desired_width(room));
            let enter = typed.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let name = settings::folder_name(&ui_state.new_project);
            let clicked = ui.add_enabled(name.is_some(), egui::Button::new(create)).clicked();
            if let Some(name) = name.filter(|_| clicked || enter) {
                *cmd = UiCommand::CreateProject(settings::projects().join(name), ui_state.new_project_template);
            }
        });
        ui.weak(format!("In {}", settings::projects().display()));
    });
    if !ui_state.project_manager_message.is_empty() {
        ui.colored_label(egui::Color32::from_rgb(245, 194, 66), &ui_state.project_manager_message);
    }
    ui.add_space(12.0);

    ui.horizontal(|ui| {
        ui.strong("Your projects");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button("Open from a folder...").clicked() {
                ui_state.browser = Some(Browser::new(Purpose::OpenProject));
            }
            #[cfg(not(target_arch = "wasm32"))]
            if ui.button("From GitHub...").clicked() {
                ui_state.github.show();
            }
        });
    });
    let projects = ui_state.known_projects(ui.input(|i| i.time));
    if projects.is_empty() {
        ui.weak("There are none yet. Type a name above and press Create.");
    }
    for path in projects {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let picture = ui_state.icons.project(ui.ctx(), &path).unwrap_or(ui_state.icons.engine(ui.ctx()));
        // The name over the path: side by side, a long path left no room for the name.
        let mut text = egui::text::LayoutJob::default();
        let style = ui.style();
        let line = |font: egui::TextStyle, color| egui::TextFormat::simple(font.resolve(style), color);
        text.append(&name, 0.0, line(egui::TextStyle::Button, style.visuals.strong_text_color()));
        text.append(
            &format!("\n{}", path.display()),
            0.0,
            line(egui::TextStyle::Small, style.visuals.weak_text_color()),
        );
        let row = egui::Button::image_and_text((picture, egui::Vec2::splat(36.0)), text);
        let row = row.min_size(egui::vec2(ui.available_width(), 52.0)).wrap();
        if ui.add(row).clicked() {
            *cmd = UiCommand::OpenProject(path);
        }
    }
    ui.add_space(24.0);
}

/// The list of projects, looked up now and then instead of in every frame.
#[derive(Default)]
pub struct Known {
    projects: Vec<PathBuf>,
    looked: Option<f64>,
}

impl EditorUiState {
    pub fn known_projects(&mut self, now: f64) -> Vec<PathBuf> {
        if self.known.looked.is_none_or(|then| now - then > 2.0 || now < then) {
            self.known = Known { projects: settings::known_projects(&self.recent_projects), looked: Some(now) };
        }
        self.known.projects.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_project_can_be_played_at_once() {
        let world = Template::Start.world("My game");
        assert_eq!(world.name, "My game");
        assert!(world.local_player().is_some());
        let solid = |actor: &&Actor| {
            actor.components.iter().any(|c| matches!(&c.kind, ComponentKind::RigidBody(b) if b.mode == RigidBodyMode::Fixed))
        };
        assert!(world.actors.iter().any(|actor| solid(&actor)));
        assert!(Template::Empty.world("Nothing").actors.is_empty());
    }
    #[test]
    fn the_player_walks_at_every_frame_rate() {
        for start in 0..40 {
            for fps in [240.0, 90.0, 60.0, 59.0, 45.0, 31.0, 24.0, 15.0, 10.0, 4.0] {
                let mut world = Template::Start.world("Walk");
                world.actors.iter_mut().filter(|a| a.is_player()).for_each(|a| a.root_transform.position.z += start as f32 * 0.037);
                let mut lua = ad_lua::LuaRuntime::new().unwrap();
                let mut log = ad_core::EngineLog::default();
                let mut input = ad_core::InputState::default();
                input.set_key("W", true);
                // Frames are never all as long as each other. The slowest ones count as a tenth of a second.
                for i in 0..(7.0 * f32::max(fps, 10.0)) as u32 {
                    let uneven = 1.0 + 0.3 * (i as f32 * 1.7).sin();
                    lua.step_world(&mut world, &input, &mut log, uneven / fps);
                }
                let at = world.local_player().unwrap().root_transform.position;
                assert!(at.z < -8.0, "stopped at {at} with {fps} FPS");
            }
        }
    }
}
