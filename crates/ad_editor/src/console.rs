//! The developer console: what the engine, the scripts and the room are doing, shown over the
//! running game. Players of a released game do not have it.

use std::sync::Mutex;

use ad_core::{EngineLog, LogLevel};

/// Records kept until the next frame. More than that and the game is not drawing at all.
const MOST_CAUGHT: usize = 1000;
const FACT_SIZE: f32 = 17.0;
const LINE_SIZE: f32 = 14.0;

type Caught = (LogLevel, String, String);
static CAUGHT: Mutex<Vec<Caught>> = Mutex::new(Vec::new());

/// Prints like `env_logger` and also keeps the engine's own records for the console.
struct Listener(env_logger::Logger);

fn is_ours(metadata: &log::Metadata) -> bool {
    // The renderer reports every model it loads, which would bury the rest.
    let most = match metadata.target().split("::").next() {
        Some("ad_net") => log::Level::Info,
        _ => log::Level::Warn,
    };
    metadata.target().starts_with("ad_") && metadata.level() <= most
}

impl log::Log for Listener {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        is_ours(metadata) || self.0.enabled(metadata)
    }

    fn log(&self, record: &log::Record) {
        if !is_ours(record.metadata()) {
            self.0.log(record);
            return;
        }
        let level = match record.level() {
            log::Level::Error => LogLevel::Error,
            log::Level::Warn => LogLevel::Warn,
            _ => LogLevel::Info,
        };
        let source = match record.target().split("::").next() {
            Some("ad_net") => "Room",
            _ => record.target(),
        };
        if let Ok(mut caught) = CAUGHT.lock() {
            if caught.len() < MOST_CAUGHT {
                caught.push((level, source.to_string(), record.args().to_string()));
            }
        }
    }

    fn flush(&self) {
        self.0.flush();
    }
}

/// Call once, before anything is logged.
pub fn listen() {
    let printer = env_logger::Builder::from_default_env().build();
    let most = printer.filter().max(log::LevelFilter::Info);
    if log::set_boxed_logger(Box::new(Listener(printer))).is_ok() {
        log::set_max_level(most);
    }
}

/// The log of a released game, which has no terminal: `last_game.log` next to the settings.
/// Starts empty with every start of the program.
fn note_file() -> Option<&'static Mutex<std::fs::File>> {
    static FILE: std::sync::OnceLock<Option<Mutex<std::fs::File>>> = std::sync::OnceLock::new();
    FILE.get_or_init(|| {
        if cfg!(debug_assertions) {
            return None;
        }
        let folder = std::path::PathBuf::from(std::env::var_os("APPDATA")?).join("AfterDayEngine");
        std::fs::create_dir_all(&folder).ok()?;
        let file = std::fs::File::create(folder.join("last_game.log")).ok()?;
        Some(Mutex::new(file))
    })
    .as_ref()
}

pub fn note(line: &str) {
    use std::io::Write;
    if let Some(Ok(mut file)) = note_file().map(Mutex::lock) {
        let _ = writeln!(file, "{line}");
    }
}

/// Shows a message before there is a window that could.
pub fn complain(text: &str) {
    #[cfg(windows)]
    {
        #[link(name = "user32")]
        extern "system" {
            fn MessageBoxW(owner: isize, text: *const u16, title: *const u16, kind: u32) -> i32;
        }
        const ERROR_ICON: u32 = 0x10;
        let program = std::env::current_exe().unwrap_or_default();
        let title = program.file_stem().unwrap_or_default().to_string_lossy();
        let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
        // Both texts live until the box is closed.
        unsafe { MessageBoxW(0, wide(text).as_ptr(), wide(&title).as_ptr(), ERROR_ICON) };
    }
    #[cfg(not(windows))]
    eprintln!("{text}");
}

/// A crash of a released game would otherwise leave nothing behind.
pub fn note_crashes() {
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        note(&format!("CRASH: {info}"));
        usual(info);
    }));
}

/// Moves what was logged since the last call into the engine's log.
pub fn collect(log: &mut EngineLog) {
    let caught = CAUGHT.lock().map(|mut c| std::mem::take(&mut *c));
    for (level, source, message) in caught.unwrap_or_default() {
        log.push(level, source, message);
    }
}

#[derive(Default)]
pub struct Console {
    /// Whether this copy of the game has a console at all.
    pub allowed: bool,
    open: bool,
    filter: String,
    /// Entries of the log that were there when it was cleared are not shown.
    cleared: u64,
}

impl Console {
    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn toggle(&mut self) {
        self.open = self.allowed && !self.open;
    }

    pub fn close(&mut self) {
        self.open = false;
    }

    /// Draws the console over the upper half of `area`. `facts` stay visible above the log.
    pub fn draw(
        &mut self,
        ctx: &egui::Context,
        area: egui::Rect,
        facts: &[(&str, String)],
        log: &EngineLog,
    ) {
        if !self.open {
            return;
        }
        let frame = egui::Frame::new()
            .fill(egui::Color32::from_rgba_unmultiplied(12, 13, 20, 248))
            .inner_margin(12);
        let size =
            egui::vec2(area.width(), (area.height() * 0.55).max(200.0)) - egui::vec2(24.0, 24.0);
        egui::Area::new(egui::Id::unique("developer_console"))
            .order(egui::Order::Foreground)
            .fixed_pos(area.min)
            .constrain(false)
            .show(ctx, |ui| {
                frame.show(ui, |ui| {
                    ui.set_min_size(size);
                    ui.set_max_size(size);
                    self.contents(ui, facts, log);
                });
            });
    }

    fn contents(&mut self, ui: &mut egui::Ui, facts: &[(&str, String)], log: &EngineLog) {
        let old =
            log.entries.len() as u64 - (log.pushed - self.cleared).min(log.entries.len() as u64);
        let filter = self.filter.to_lowercase();
        let lines: Vec<(LogLevel, String)> = log.entries[old as usize..]
            .iter()
            .map(|e| {
                let text = format!("{:7.1}  [{}] {}", e.seconds, e.source, e.message);
                (e.level, text)
            })
            .filter(|(_, text)| filter.is_empty() || text.to_lowercase().contains(&filter))
            .collect();

        ui.horizontal(|ui| {
            ui.strong("Developer console");
            ui.weak("F1 or ` closes it");
            ui.separator();
            ui.label("Filter");
            ui.add(egui::TextEdit::singleline(&mut self.filter).desired_width(180.0));
            if ui.button("Copy log").clicked() {
                let texts: Vec<&str> = lines.iter().map(|(_, text)| text.as_str()).collect();
                ui.ctx().copy_text(texts.join("\n"));
            }
            if ui.button("Clear").clicked() {
                self.cleared = log.pushed;
            }
        });
        ui.separator();
        egui::Grid::new("console_facts")
            .num_columns(3)
            .show(ui, |ui| {
                for (name, value) in facts {
                    ui.label(egui::RichText::new(*name).size(FACT_SIZE).weak());
                    let value_text = egui::RichText::new(value).monospace().size(FACT_SIZE);
                    ui.label(value_text.color(egui::Color32::WHITE));
                    if ui.small_button("Copy").clicked() {
                        ui.ctx().copy_text(value.clone());
                    }
                    ui.end_row();
                }
            });
        ui.separator();
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .stick_to_bottom(true)
            .show(ui, |ui| {
                for (level, text) in &lines {
                    let color = match level {
                        LogLevel::Info => egui::Color32::from_rgb(205, 214, 224),
                        LogLevel::Warn => egui::Color32::from_rgb(245, 194, 66),
                        LogLevel::Error => egui::Color32::from_rgb(242, 95, 92),
                    };
                    let text = egui::RichText::new(text).monospace().size(LINE_SIZE).color(color);
                    ui.add(egui::Label::new(text).wrap());
                }
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Everything the console writes on the screen.
    fn shown(console: &mut Console, log: &EngineLog) -> String {
        let ctx = egui::Context::default();
        let area = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 700.0));
        let raw = || egui::RawInput {
            screen_rect: Some(area),
            ..Default::default()
        };
        let facts = [("LobbyId", "abcd1234K7M3Q".to_string())];
        let mut text = String::new();
        // The first frame only measures.
        for _ in 0..2 {
            let mut output = ctx.run_ui(raw(), |ui| console.draw(ui.ctx(), area, &facts, log));
            output.textures_delta.clear();
            text = output
                .shapes
                .iter()
                .filter_map(|clipped| match &clipped.shape {
                    egui::Shape::Text(text) => Some(text.galley.text().to_string()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("\n");
        }
        text
    }

    #[test]
    fn shows_facts_and_the_log_through_a_filter() {
        let mut log = EngineLog::default();
        log.info("Room", "The room is open");
        log.warn("Lua", "Klucz upadł");
        let mut console = Console {
            allowed: true,
            ..Default::default()
        };
        assert_eq!(shown(&mut console, &log), "");
        console.toggle();
        let text = shown(&mut console, &log);
        for part in [
            "LobbyId",
            "abcd1234K7M3Q",
            "The room is open",
            "Klucz upadł",
        ] {
            assert!(text.contains(part), "{part} is missing in {text}");
        }
        console.filter = "KLUCZ".into();
        let text = shown(&mut console, &log);
        assert!(text.contains("Klucz upadł") && !text.contains("The room is open"));

        console.filter.clear();
        console.cleared = log.pushed;
        log.info("Room", "Ola came in");
        let text = shown(&mut console, &log);
        assert!(text.contains("Ola came in") && !text.contains("Klucz upadł"));
        // The log forgets its oldest entries.
        for i in 0..1200 {
            log.info("Lua", format!("line {i}"));
        }
        assert!(shown(&mut console, &log).contains("line 1199"));
    }
}
