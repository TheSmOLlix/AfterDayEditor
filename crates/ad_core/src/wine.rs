//! Programs for Windows also run on other systems, through Wine: on Linux, macOS and consoles.

/// Is this Wine and not Windows?
#[cfg(windows)]
pub fn here() -> bool {
    use std::ffi::{c_char, c_void};

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetModuleHandleA(name: *const c_char) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const c_char) -> *mut c_void;
    }
    // Wine's own way to be recognised.
    unsafe {
        let ntdll = GetModuleHandleA(c"ntdll.dll".as_ptr());
        !ntdll.is_null() && !GetProcAddress(ntdll, c"wine_get_version".as_ptr()).is_null()
    }
}

/// Is this Wine and not Windows?
#[cfg(not(windows))]
pub fn here() -> bool {
    false
}
