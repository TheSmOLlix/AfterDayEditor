//! The panels of the editor that can be pulled out into windows of their own, and put back.

use std::collections::BTreeSet;

use crate::settings::Settings;

pub const OUTLINER: &str = "outliner";
pub const CONTENT: &str = "content";
pub const DETAILS: &str = "details";
pub const LOG: &str = "log";
pub const AGENT: &str = "agent";

const PULL: &str = "🗗";

/// The button that pulls a panel out.
pub fn pull_button(ui: &mut egui::Ui) -> bool {
    ui.small_button(PULL).on_hover_text("Pull out into a window").clicked()
}

/// A docked panel with that button in its upper right corner. It fills the room it was given, so
/// that the panel around it keeps the size it was dragged to.
pub fn docked(ui: &mut egui::Ui, name: &str, floating: &mut BTreeSet<String>, add: impl FnOnce(&mut egui::Ui)) {
    let room = ui.available_rect_before_wrap();
    add(ui);
    ui.take_available_height();
    let corner = egui::Rect::from_min_size(egui::pos2(room.right() - 24.0, room.top()), egui::vec2(24.0, 18.0));
    let button = egui::Button::new(PULL).small();
    if ui.place(corner, button).on_hover_text("Pull out into a window").clicked() {
        floating.insert(name.to_string());
    }
}

/// A pulled out panel. It is moved by its title and sized by its edges; closing it puts it back.
pub fn window(
    ctx: &egui::Context,
    settings: &mut Settings,
    name: &str,
    title: &str,
    place: [f32; 4],
    add: impl FnOnce(&mut egui::Ui),
) -> Option<egui::Response> {
    let [x, y, width, height] = place;
    let mut open = true;
    let shown = egui::Window::new(title)
        .id(egui::Id::unique(("floating", name)))
        .open(&mut open)
        .default_pos([x, y])
        .default_size([width, height])
        .min_size([200.0, 100.0])
        .resizable(true)
        .show(ctx, |ui| {
            add(ui);
            ui.take_available_space();
        });
    if !open {
        settings.floating.remove(name);
        settings.save();
    }
    shown.map(|shown| shown.response)
}
