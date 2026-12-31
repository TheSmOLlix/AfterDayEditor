//! What the window needs in Wine.

pub use ad_core::wine::here;

/// Lets the mouse and the keyboard through. Wine only looks at them when a program has nothing else
/// to do or after 200 messages, and a game that draws all the time always has: without this, a click
/// would arrive seconds late. Asking for the queue's state makes Wine look.
pub fn let_input_in() {
    #[link(name = "user32")]
    extern "system" {
        fn GetQueueStatus(flags: u32) -> u32;
    }
    const ALL_INPUT: u32 = 0x04FF;
    if here() {
        // SAFETY: takes a plain number and only looks at the queue of this thread.
        unsafe { GetQueueStatus(ALL_INPUT) };
    }
}
