//! Clears away what scripts no longer use, a little at a time and between two frames.
//!
//! Left to itself Lua does nearly all of it at once: every dozen frames one took three times as
//! long as the others. Here the collector never starts by itself. A thread works in small steps
//! after the scripts of a frame are done, while the rest of the frame is drawn and waits for the
//! display, and stops as soon as the next ones want to run. A web page has no threads: there every
//! frame does a little of it.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
#[cfg(not(target_arch = "wasm32"))]
use std::sync::mpsc::{channel, Sender};
use std::sync::Arc;
use std::time::Duration;

use mlua::state::{GcIncParams, GcMode};
use mlua::Lua;
use web_time::Instant;

/// So much more than was left the last time may gather before the next round starts.
const SPARE: usize = 2 << 20;

/// What the thread and the frames both need to know.
#[derive(Default)]
struct Round {
    /// The scripts want to run.
    wanted: AtomicBool,
    /// A round is under way.
    going: AtomicBool,
    /// In use after the last round.
    left: AtomicUsize,
}

impl Round {
    /// Some of the work. False: there is nothing to do for now.
    fn step(&self, lua: &Lua) -> bool {
        let used = lua.used_memory();
        let left = self.left.load(Ordering::Relaxed);
        if !self.going.load(Ordering::Relaxed) && used < left + left / 2 + SPARE {
            return false;
        }
        let done = lua.gc_step().unwrap_or(true);
        self.going.store(!done, Ordering::Relaxed);
        if done {
            self.left.store(lua.used_memory(), Ordering::Relaxed);
        }
        !done
    }
}

pub(crate) struct Sweeper {
    round: Arc<Round>,
    #[cfg(not(target_arch = "wasm32"))]
    wake: Sender<()>,
}

impl Sweeper {
    pub fn new(lua: &Lua) -> Self {
        // Steps of a fraction of a millisecond.
        lua.gc_set_mode(GcMode::Incremental(
            GcIncParams::default().step_multiplier(4).step_size(11),
        ));
        lua.gc_stop();
        let round = Arc::new(Round::default());
        round.left.store(lua.used_memory(), Ordering::Relaxed);
        #[cfg(target_arch = "wasm32")]
        return Self { round };
        #[cfg(not(target_arch = "wasm32"))]
        {
            let (wake, woken) = channel::<()>();
            let (of_thread, weak) = (round.clone(), lua.weak());
            std::thread::spawn(move || {
                // Until the screen, and `wake` with it, is gone.
                while woken.recv().is_ok() {
                    let Some(lua) = weak.try_upgrade() else { return };
                    while !of_thread.wanted.load(Ordering::Acquire) && of_thread.step(&lua) {}
                }
            });
            Self { round, wake }
        }
    }

    /// Before the scripts run: the thread lets go of them.
    pub fn pause(&self, lua: &Lua) {
        self.round.wanted.store(true, Ordering::Release);
        // Where there never is a break between two frames the work has to be done in them.
        let left = self.round.left.load(Ordering::Relaxed);
        if lua.used_memory() > left * 3 + 8 * SPARE {
            self.work(lua, Duration::from_millis(2));
        }
    }

    /// The scripts are done until the next frame.
    pub fn resume(&self, _lua: &Lua) {
        self.round.wanted.store(false, Ordering::Release);
        #[cfg(target_arch = "wasm32")]
        self.work(_lua, Duration::from_micros(700));
        #[cfg(not(target_arch = "wasm32"))]
        let _ = self.wake.send(());
    }

    fn work(&self, lua: &Lua, time: Duration) {
        let start = Instant::now();
        while start.elapsed() < time && self.round.step(lua) {}
    }
}
