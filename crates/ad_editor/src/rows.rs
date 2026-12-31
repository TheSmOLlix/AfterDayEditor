//! How many rows the 3D picture gets: while the game makes at least [`GOAL`] frames a second it
//! grows, up to all rows of the screen, and below that it shrinks.
//! The interface is always drawn with all of the screen's pixels.

/// Frames a second.
const GOAL: f32 = 59.0;
/// The picture never gets coarser than this.
const LEAST: f32 = 432.0;
/// Seconds of enough frames before a sharper picture is tried.
const PATIENCE: u32 = 3;
/// Seconds until a size that was too much is tried again; twice as long every time it fails.
const REST: (u32, u32) = (20, 320);
/// A step to a sharper picture.
const STEP: f32 = 1.08;

pub struct Rows {
    rows: Option<f32>,
    /// Milliseconds of the frames of this second.
    frames: Vec<f32>,
    time: f32,
    busy: f32,
    /// Seconds to skip: a new size, or the start of the game, says nothing about the speed yet.
    skip: u32,
    enough: u32,
    short: u32,
    /// A size that was too much, for so many seconds.
    too_much: f32,
    rest: u32,
    next_rest: u32,
    /// The size and the milliseconds of a frame before the picture began to shrink.
    before: Option<(f32, f32)>,
    /// Seconds in which shrinking is not tried, for it did not help.
    useless: u32,
    next_useless: u32,
}

impl Default for Rows {
    fn default() -> Self {
        Self {
            rows: None,
            frames: Vec::new(),
            time: 0.0,
            busy: 0.0,
            skip: 3,
            enough: 0,
            short: 0,
            too_much: f32::MAX,
            rest: 0,
            next_rest: REST.0,
            before: None,
            useless: 0,
            next_useless: 60,
        }
    }
}

impl Rows {
    /// For a screen of `screen` rows; `first` is where a new game starts, `u32::MAX` for all.
    pub fn get(&mut self, screen: u32, first: u32) -> u32 {
        let rows = *self.rows.get_or_insert(first as f32);
        // Whole blocks of four, but all of the screen's rows if there are that many.
        if rows >= screen as f32 { screen } else { (rows / 4.0).round() as u32 * 4 }
    }

    /// A frame took `dt` seconds, `busy` milliseconds of them work of the processor. The player
    /// wants at most `limit` frames a second, or as many as possible with 0.
    pub fn frame(&mut self, screen: u32, dt: f32, busy: f32, limit: u32) {
        self.time += dt;
        self.busy += busy;
        self.frames.push(dt * 1000.0);
        if self.time < 1.0 {
            return;
        }
        let count = self.frames.len();
        let wait = (self.time * 1000.0 - self.busy) / count as f32;
        // One or two late frames, when something is loaded, are not the picture's fault.
        self.frames.sort_by(f32::total_cmp);
        let counted = &self.frames[..count - (count / 20).min(2)];
        let whole = counted.iter().sum::<f32>() / counted.len() as f32;
        (self.time, self.busy) = (0.0, 0.0);
        self.frames.clear();

        self.useless = self.useless.saturating_sub(1);
        self.rest = self.rest.saturating_sub(1);
        if self.rest == 0 {
            self.too_much = f32::MAX;
        }
        let Some(rows) = self.rows else { return };
        if self.skip > 0 {
            self.skip -= 1;
            return;
        }
        let goal = 1000.0 / if limit > 0 { GOAL.min(limit as f32 * 0.97) } else { GOAL };
        let (most, least) = (screen as f32, LEAST.min(screen as f32));
        // The window may have become smaller since.
        let rows = rows.min(most);
        if whole <= goal {
            self.enough += 1;
            (self.short, self.before) = (0, None);
            // Far more frames than wanted, as on a screen that shows 120: no need to wait.
            let spare = goal / whole;
            let step = if spare > 1.3 { (spare * 0.85).sqrt().clamp(STEP, 1.25) } else { STEP };
            let next = (rows * step).min(most);
            if self.enough >= if spare > 1.3 { 1 } else { PATIENCE } && next < self.too_much && rows < most {
                // All of them, however large the window becomes.
                self.set(if next < most { next } else { f32::MAX });
            }
            // It lasts, so the next try need not wait so long.
            if self.enough > REST.1 {
                self.next_rest = REST.0;
            }
            return;
        }
        self.enough = 0;
        self.short += 1;
        // A processor that is late does not get faster with a smaller picture.
        if wait < 2.5 || self.useless > 0 || (whole < goal * 1.08 && self.short < 2) {
            return;
        }
        let (size, time) = *self.before.get_or_insert((rows, whole));
        if rows > least {
            self.too_much = rows;
            self.rest = self.next_rest;
            self.next_rest = (self.next_rest * 2).min(REST.1);
            let pixels = (goal / whole * 0.97).clamp(0.55, 1.0 / (STEP * STEP));
            self.set((rows * pixels.sqrt()).max(least));
        } else if whole > time * 0.93 && size > rows {
            // As slow as before, so it is something else, like a phone that saves its battery.
            self.useless = self.next_useless;
            self.next_useless = (self.next_useless * 2).min(960);
            self.before = None;
            self.set(size);
        }
    }

    fn set(&mut self, rows: f32) {
        self.rows = Some(rows);
        (self.skip, self.enough, self.short) = (1, 0, 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: u32 = 1600;

    /// Seconds of play on a GPU that needs `mega` milliseconds for a million pixels, on a screen
    /// that shows `hertz` pictures a second. Returns the frames a second and the changes of size.
    fn play(rows: &mut Rows, seconds: f32, mega: f32, busy: f32, hertz: f32) -> (f32, u32) {
        let (mut time, mut count, mut changes) = (0.0, 0, 0);
        let mut last = rows.get(SCREEN, 720);
        while time < seconds {
            let now = rows.get(SCREEN, 720) as f32;
            let gpu = 2.0 + now * now * 1.6 / 1e6 * mega;
            let dt = gpu.max(busy).max(1000.0 / hertz) / 1000.0;
            rows.frame(SCREEN, dt, busy, 0);
            changes += u32::from(rows.get(SCREEN, 720) != last);
            last = rows.get(SCREEN, 720);
            time += dt;
            count += 1;
        }
        (count as f32 / time, changes)
    }

    #[test]
    fn a_fast_gpu_fills_the_whole_screen() {
        for hertz in [60.0, 120.0] {
            let mut rows = Rows::default();
            play(&mut rows, 60.0, 2.5, 6.0, hertz);
            assert_eq!(rows.get(SCREEN, 720), SCREEN);
        }
    }

    #[test]
    fn the_picture_settles_where_there_are_sixty_frames() {
        for hertz in [60.0, 120.0] {
            let mut rows = Rows::default();
            // 14.9 ms are left for the pixels: 1080 rows take 14.9.
            play(&mut rows, 60.0, 8.0, 6.0, hertz);
            let (fps, changes) = play(&mut rows, 600.0, 8.0, 6.0, hertz);
            let now = rows.get(SCREEN, 720);
            assert!((960..=1100).contains(&now), "{now} rows");
            assert!(fps > 58.9, "{fps} frames a second");
            assert!(changes <= 12, "{changes} changes in ten minutes");
        }
    }

    #[test]
    fn a_slow_gpu_gets_a_smaller_picture_within_seconds() {
        let mut rows = Rows::default();
        play(&mut rows, 3.5, 25.0, 6.0, 60.0);
        play(&mut rows, 5.0, 25.0, 6.0, 60.0);
        let now = rows.get(SCREEN, 720);
        assert!((520..=612).contains(&now), "{now} rows");
        // It cools down or the view gets simpler.
        play(&mut rows, 120.0, 8.0, 6.0, 60.0);
        assert!(rows.get(SCREEN, 720) > 940);
    }

    #[test]
    fn what_is_not_the_pictures_fault_does_not_make_it_worse() {
        let mut slow_processor = Rows::default();
        play(&mut slow_processor, 30.0, 1.0, 25.0, 60.0);
        assert_eq!(slow_processor.get(SCREEN, 720), 720);
        // A browser that saves the battery shows thirty.
        let mut saving = Rows::default();
        play(&mut saving, 30.0, 1.0, 5.0, 30.0);
        assert_eq!(saving.get(SCREEN, 720), 720);
    }

    #[test]
    fn a_late_frame_changes_nothing_and_a_limit_is_obeyed() {
        let mut rows = Rows::default();
        rows.get(720, 720);
        for i in 0..1200 {
            rows.frame(720, if i % 60 == 0 { 0.1 } else { 0.0167 }, 5.0, 0);
        }
        assert_eq!(rows.get(720, 720), 720);
        for _ in 0..900 {
            rows.frame(720, 0.0334, 5.0, 30);
        }
        assert_eq!(rows.get(720, 720), 720);
    }

    #[test]
    fn a_small_window_keeps_its_own_size() {
        let mut rows = Rows::default();
        assert_eq!(rows.get(301, 720), 301);
        assert_eq!(rows.get(1080, 720), 720);
        let mut all = Rows::default();
        assert_eq!((all.get(720, u32::MAX), all.get(1440, u32::MAX)), (720, 1440));
    }
}
