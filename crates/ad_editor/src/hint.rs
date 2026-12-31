//! Tells Android how long this thread's work takes each frame. A game that waits for the screen
//! in between looks idle to the phone, which then slows the processor down. With these reports it
//! keeps it fast enough for the target. Android 13 and newer; older ones ignore all of it.

use std::ffi::{c_void, CStr};

type Manager = unsafe extern "C" fn() -> *mut c_void;
type Create = unsafe extern "C" fn(*mut c_void, *const i32, usize, i64) -> *mut c_void;
type Report = unsafe extern "C" fn(*mut c_void, i64) -> i32;

/// A frame of 120 pictures a second.
const TARGET: i64 = 8_333_333;

pub struct Hint {
    session: *mut c_void,
    report: Report,
}

impl Hint {
    /// For the thread that calls this.
    pub fn new() -> Option<Self> {
        unsafe {
            let library = libc::dlopen(c"libandroid.so".as_ptr(), libc::RTLD_NOW);
            if library.is_null() {
                return None;
            }
            let find = |name: &CStr| {
                let symbol = libc::dlsym(library, name.as_ptr());
                (!symbol.is_null()).then_some(symbol)
            };
            let manager: Manager = std::mem::transmute(find(c"APerformanceHint_getManager")?);
            let create: Create = std::mem::transmute(find(c"APerformanceHint_createSession")?);
            let report: Report =
                std::mem::transmute(find(c"APerformanceHint_reportActualWorkDuration")?);
            let manager = manager();
            if manager.is_null() {
                return None;
            }
            let thread = libc::gettid();
            let session = create(manager, &thread, 1, TARGET);
            // The session lasts as long as the program.
            (!session.is_null()).then_some(Self { session, report })
        }
    }

    /// `ms` of work went into the last frame.
    pub fn report(&self, ms: f32) {
        let nanos = (f64::from(ms) * 1e6) as i64;
        if nanos > 0 {
            unsafe { (self.report)(self.session, nanos) };
        }
    }
}
