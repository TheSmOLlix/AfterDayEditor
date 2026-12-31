//! Edits a script or another text of the project, for a tablet may have no program for that.

use std::fs;
use std::path::{Path, PathBuf};

use ad_core::EngineLog;

use crate::ui::{ask, draw_lua_editor};

pub struct ScriptWindow {
    path: PathBuf,
    text: String,
    saved: String,
    problem: Option<String>,
    /// Whether to close although something is not saved.
    asks: bool,
}

impl ScriptWindow {
    pub fn opens(path: &Path) -> bool {
        let kind = path.extension().and_then(|kind| kind.to_str()).unwrap_or_default();
        ["lua", "txt", "md", "json", "wgsl", "csv", "toml", "ini"].contains(&kind.to_ascii_lowercase().as_str())
    }

    pub fn new(path: PathBuf) -> Self {
        let (text, problem) = match fs::read_to_string(&path) {
            Ok(text) => (text, None),
            Err(error) => (String::new(), Some(error.to_string())),
        };
        Self { path, saved: text.clone(), text, problem, asks: false }
    }

    pub fn is_changed(&self) -> bool {
        self.text != self.saved
    }

    fn save(&mut self, log: &mut EngineLog) {
        match fs::write(&self.path, &self.text) {
            Ok(()) => {
                self.saved.clone_from(&self.text);
                self.problem = None;
                log.info("Script", format!("Saved {}", self.path.display()));
            }
            Err(error) => self.problem = Some(format!("Not saved: {error}")),
        }
    }

    /// False as soon as it is closed.
    pub fn draw(&mut self, ctx: &egui::Context, room: egui::Rect, log: &mut EngineLog) -> bool {
        let changed = self.is_changed();
        let name = self.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let room = room.shrink(10.0);
        let mut close = false;
        egui::Window::new("Text")
            .id(egui::Id::unique("script_window"))
            .title_bar(false)
            .resizable(true)
            .default_rect(egui::Rect::from_center_size(room.center(), egui::vec2(820.0, 560.0).min(room.size())))
            .max_size(room.size())
            .constrain_to(room)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.strong(format!("{name}{}", if changed { " *" } else { "" }));
                    if ui.add_enabled(changed, egui::Button::new("Save")).clicked() {
                        self.save(log);
                    }
                    if ui.button("Close").clicked() {
                        close = true;
                    }
                    if let Some(problem) = &self.problem {
                        ui.colored_label(egui::Color32::LIGHT_RED, problem);
                    }
                });
                ui.separator();
                egui::ScrollArea::both().auto_shrink(false).show(ui, |ui| {
                    let row = ui.text_style_height(&egui::TextStyle::Monospace);
                    let rows = ((ui.available_height() - 24.0) / row).max(3.0);
                    draw_lua_editor(ui, &mut self.text, rows as usize);
                });
            });
        if close && changed {
            self.asks = true;
        }
        if self.asks {
            let answer = ask(ctx, &format!("Save {name}?"), "It has changes.", ["Save", "Forget them"]);
            if answer == Some(true) {
                self.save(log);
            }
            if answer.is_some() {
                self.asks = false;
                // Text that could not be saved stays on the screen.
                return answer == Some(true) && self.problem.is_some();
            }
            return true;
        }
        !close
    }
}
