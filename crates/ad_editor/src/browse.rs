//! Looks for files and folders. The same on every system, for a tablet has no such window.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use ad_assets::AssetKind;

use crate::settings;
use crate::ui::UiCommand;

#[derive(Clone, PartialEq)]
pub enum Purpose {
    OpenProject,
    /// Copies files into this folder of the project.
    Import(PathBuf),
}

struct Entry {
    path: PathBuf,
    name: String,
    is_dir: bool,
    is_project: bool,
}

pub struct Browser {
    purpose: Purpose,
    folder: PathBuf,
    entries: Vec<Entry>,
    problem: Option<String>,
    chosen: BTreeSet<PathBuf>,
}

fn is_useful(path: &Path) -> bool {
    // The data beside a .gltf file.
    AssetKind::from_path(path) != AssetKind::Other || path.extension().is_some_and(|e| e.eq_ignore_ascii_case("bin"))
}

impl Browser {
    pub fn new(purpose: Purpose) -> Self {
        let places = settings::places();
        let wanted = if purpose == Purpose::OpenProject { "Projects" } else { "Downloads" };
        let start = places.iter().find(|(name, _)| *name == wanted).or(places.first());
        let folder = start.map(|(_, folder)| folder.clone()).unwrap_or_default();
        let mut browser = Self { purpose, folder: PathBuf::new(), entries: Vec::new(), problem: None, chosen: BTreeSet::new() };
        browser.go(folder);
        browser
    }

    fn go(&mut self, folder: PathBuf) {
        self.problem = None;
        self.entries.clear();
        self.chosen.clear();
        match fs::read_dir(&folder) {
            Ok(entries) => {
                for path in entries.filter_map(Result::ok).map(|entry| entry.path()) {
                    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                    let is_dir = path.is_dir();
                    let wanted = is_dir || self.purpose != Purpose::OpenProject && is_useful(&path);
                    if wanted && !name.starts_with('.') {
                        self.entries.push(Entry { is_project: is_dir && settings::is_project(&path), path, name, is_dir });
                    }
                }
                self.entries.sort_by_key(|entry| (!entry.is_dir, entry.name.to_lowercase()));
            }
            Err(error) => self.problem = Some(error.to_string()),
        }
        self.folder = folder;
    }

    /// False as soon as it is done.
    pub fn draw(&mut self, ctx: &egui::Context, cmd: &mut UiCommand) -> bool {
        let screen = ctx.content_rect();
        let size = egui::vec2((screen.width() - 40.0).min(720.0), (screen.height() - 90.0).min(620.0));
        let title = match self.purpose {
            Purpose::OpenProject => "Open a project",
            Purpose::Import(_) => "Import files",
        };
        let mut open = true;
        let mut done = false;
        let mut next = None;
        egui::Window::new(title)
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .fixed_size(size)
            .pivot(egui::Align2::CENTER_CENTER)
            .fixed_pos(screen.center())
            .show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    let up = self.folder.parent().map(Path::to_path_buf);
                    if ui.add_enabled(up.is_some(), egui::Button::new("⬆ Up")).clicked() {
                        next = up;
                    }
                    for (name, place) in settings::places() {
                        if ui.selectable_label(self.folder == place, name).clicked() {
                            next = Some(place);
                        }
                    }
                });
                ui.weak(self.folder.display().to_string());
                if !settings::may_read_files() {
                    ui.horizontal_wrapped(|ui| {
                        ui.label("To see all files of this tablet the editor needs your permission.");
                        if ui.button("Allow access").clicked() {
                            settings::ask_for_files();
                        }
                    });
                }
                ui.separator();
                let list_height = ui.available_height() - 60.0;
                egui::ScrollArea::vertical().max_height(list_height).auto_shrink(false).show(ui, |ui| {
                    if let Some(problem) = &self.problem {
                        ui.colored_label(egui::Color32::LIGHT_RED, problem);
                    } else if self.entries.is_empty() {
                        ui.weak("Nothing here that the editor can use.");
                    }
                    for entry in &self.entries {
                        let icon = match (entry.is_project, entry.is_dir) {
                            (true, _) => "🎮",
                            (_, true) => "📁",
                            _ => kind_icon(&entry.path),
                        };
                        let chosen = self.chosen.contains(&entry.path);
                        let row = egui::Button::selectable(chosen, format!("{icon}  {}", entry.name));
                        let row = row.min_size(egui::vec2(ui.available_width(), 0.0)).truncate();
                        if ui.add(row).clicked() {
                            if entry.is_project && self.purpose == Purpose::OpenProject {
                                self.chosen = BTreeSet::from([entry.path.clone()]);
                            } else if entry.is_dir {
                                next = Some(entry.path.clone());
                            } else if !self.chosen.remove(&entry.path) {
                                self.chosen.insert(entry.path.clone());
                            }
                        }
                    }
                });
                ui.separator();
                ui.horizontal(|ui| match &self.purpose {
                    Purpose::OpenProject => {
                        // Also the folder that is shown may be one.
                        let here = settings::is_project(&self.folder).then(|| self.folder.clone());
                        let project = self.chosen.first().cloned().or(here);
                        let button = egui::Button::new("Open project");
                        if ui.add_enabled(project.is_some(), button).clicked() {
                            *cmd = UiCommand::OpenProject(project.unwrap_or_default());
                            done = true;
                        }
                    }
                    Purpose::Import(folder) => {
                        let count = self.chosen.len();
                        let button = egui::Button::new(format!("Import {count} file{}", if count == 1 { "" } else { "s" }));
                        if ui.add_enabled(count > 0, button).clicked() {
                            let sources = std::mem::take(&mut self.chosen).into_iter().collect();
                            *cmd = UiCommand::ImportAssets { sources, folder: folder.clone() };
                            done = true;
                        }
                        ui.weak("Models, pictures, sounds, scripts");
                    }
                });
            });
        if let Some(folder) = next {
            self.go(folder);
        }
        open && !done
    }
}

pub fn kind_icon(path: &Path) -> &'static str {
    match AssetKind::from_path(path) {
        AssetKind::Scene => "🌍",
        AssetKind::Actor => "📦",
        AssetKind::Material => "🎨",
        AssetKind::Texture => "🖼",
        AssetKind::Model => "🗿",
        AssetKind::Script => "📜",
        AssetKind::Shader => "✨",
        AssetKind::Audio => "🔊",
        AssetKind::Other => "📄",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_lists_folders_first_and_only_files_of_use() {
        let root = std::env::temp_dir().join(format!("ad_browse_{}", std::process::id()));
        fs::create_dir_all(root.join("zoo")).unwrap();
        fs::create_dir_all(root.join("game")).unwrap();
        fs::write(root.join("game/afterday.project"), "Game").unwrap();
        for file in ["tree.glb", "tree.bin", "letter.docx", ".hidden.png"] {
            fs::write(root.join(file), "").unwrap();
        }
        let mut browser = Browser::new(Purpose::Import(PathBuf::from("Content")));
        browser.go(root.clone());
        let names: Vec<_> = browser.entries.iter().map(|entry| entry.name.as_str()).collect();
        assert_eq!(names, ["game", "zoo", "tree.bin", "tree.glb"]);
        browser.purpose = Purpose::OpenProject;
        browser.go(root.clone());
        let projects: Vec<_> = browser.entries.iter().map(|entry| entry.is_project).collect();
        assert_eq!(projects, [true, false]);
        browser.go(root.join("missing"));
        assert!(browser.problem.is_some());
        fs::remove_dir_all(root).unwrap();
    }
}
