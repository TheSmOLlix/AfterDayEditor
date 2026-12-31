//! Work that no frame waits for, such as reading a model. Threads do it, except on the web,
//! where a page has none: there every frame does a little of it.

#[cfg(not(target_arch = "wasm32"))]
pub fn later(work: impl FnOnce() + Send + 'static) {
    std::thread::spawn(work);
}

#[cfg(not(target_arch = "wasm32"))]
pub fn do_some() {}

#[cfg(target_arch = "wasm32")]
mod queue {
    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::time::Duration;

    use web_time::Instant;

    /// Time of a frame that may go into it. One piece of work can take longer.
    const SHARE: Duration = Duration::from_millis(6);

    type Work = Box<dyn FnOnce()>;

    thread_local! {
        static WAITING: RefCell<VecDeque<Work>> = RefCell::default();
    }

    pub fn later(work: impl FnOnce() + Send + 'static) {
        WAITING.with_borrow_mut(|waiting| waiting.push_back(Box::new(work)));
    }

    /// Call every frame.
    pub fn do_some() {
        let start = Instant::now();
        while start.elapsed() < SHARE {
            // The work itself may ask for more.
            let Some(work) = WAITING.with_borrow_mut(VecDeque::pop_front) else {
                return;
            };
            work();
        }
    }
}

#[cfg(target_arch = "wasm32")]
pub use queue::{do_some, later};
