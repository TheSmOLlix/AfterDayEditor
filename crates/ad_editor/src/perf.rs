//! Where the time of a frame goes, shown on a phone, where no profiler is at hand.

use web_time::Instant;

/// The parts of a frame, in the order they happen.
pub const PARTS: [&str; 4] = ["logika", "skrypty i scena 3D", "interfejs", "czekanie na grafikę"];
pub const WORLD: usize = 0;
pub const SCREEN: usize = 1;
pub const INTERFACE: usize = 2;
pub const PRESENT: usize = 3;

pub struct Perf {
    mark: Instant,
    since: Instant,
    frames: u32,
    spent: [f32; 4],
    /// The frame before this one, by its parts.
    last: [f32; 4],
    now: [f32; 4],
    /// Work of the current frame, without waiting, in milliseconds.
    busy: f32,
    #[cfg(target_os = "android")]
    hint: Option<crate::hint::Hint>,
    text: String,
}

impl Default for Perf {
    fn default() -> Self {
        Self {
            mark: Instant::now(),
            since: Instant::now(),
            frames: 0,
            spent: [0.0; 4],
            last: [0.0; 4],
            now: [0.0; 4],
            busy: 0.0,
            // The window's thread, which runs the frames, is the one that makes this.
            #[cfg(target_os = "android")]
            hint: crate::hint::Hint::new(),
            text: String::new(),
        }
    }
}

impl Perf {
    /// A frame begins.
    pub fn start(&mut self) {
        self.mark = Instant::now();
    }

    /// The time since the last mark was spent on `part`.
    pub fn end(&mut self, part: usize) {
        let now = Instant::now();
        let ms = (now - self.mark).as_secs_f32() * 1000.0;
        self.spent[part] += ms;
        self.now[part] += ms;
        if part != PRESENT {
            self.busy += ms;
        }
        self.mark = now;
    }

    /// Milliseconds of work in this frame so far, without the waiting.
    pub fn busy(&self) -> f32 {
        self.busy
    }

    /// Milliseconds of every part in the last whole frame.
    #[cfg_attr(not(feature = "debug_tools"), allow(dead_code))]
    pub fn parts(&self) -> [f32; 4] {
        self.last
    }

    /// The averages of the last second.
    #[cfg_attr(not(feature = "debug_tools"), allow(dead_code))]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The frame is done. Once a second the averages are written anew.
    pub fn frame(&mut self, picture: [u32; 2]) {
        #[cfg(target_os = "android")]
        if let Some(hint) = &self.hint {
            hint.report(self.busy);
        }
        self.busy = 0.0;
        self.last = std::mem::take(&mut self.now);
        self.frames += 1;
        let seconds = self.since.elapsed().as_secs_f32();
        if seconds < 1.0 {
            return;
        }
        let frames = self.frames as f32;
        let parts: Vec<String> = PARTS
            .iter()
            .zip(self.spent)
            .map(|(name, ms)| format!("{name} {:.0}", ms / frames))
            .collect();
        self.text = format!(
            "{:.0} FPS, obraz {}x{} | ms: {} | silnik {}",
            frames / seconds,
            picture[0],
            picture[1],
            parts.join(", "),
            ad_core::engine_version()
        );
        log::info!("{}", self.text);
        (self.since, self.frames, self.spent) = (Instant::now(), 0, [0.0; 4]);
    }
}

#[cfg_attr(not(feature = "debug_tools"), allow(dead_code))]
pub fn draw(ctx: &egui::Context, text: &str) {
    let layer = egui::LayerId::new(egui::Order::Middle, egui::Id::unique("perf"));
    let area = ctx.content_rect();
    // Under the clock of the game: below are its buttons and the keys of the chat.
    let at = area.center_top() + egui::vec2(0.0, area.height() * 0.095);
    let painter = ctx.layer_painter(layer);
    let font = egui::FontId::proportional(12.0);
    let text = painter.layout_no_wrap(text.to_string(), font, egui::Color32::WHITE);
    let place = egui::Align2::CENTER_TOP.anchor_size(at, text.size());
    painter.rect_filled(place.expand(3.0), 3.0, egui::Color32::from_black_alpha(160));
    painter.galley(place.min, text, egui::Color32::WHITE);
}
