//! Scripts compiled ahead of time (feature `aot`), see `tools/aot/generate.py`.

/// Attaches the compiled code to a chunk just loaded from `source`, when there is some.
pub(crate) fn bind(lua: &mlua::Lua, source: &str, chunk: &mlua::Function) -> mlua::Result<()> {
    #[cfg(feature = "aot")]
    {
        use std::ffi::c_char;
        unsafe extern "C" {
            fn aot_find(source: *const c_char, length: usize) -> Option<mlua::lua_CFunction>;
        }
        // SAFETY: it only reads the text, and what it returns writes into the functions of
        // the chunk it is given, which were compiled from that very text.
        if let Some(found) = unsafe { aot_find(source.as_ptr().cast(), source.len()) } {
            unsafe { lua.create_c_function(found)? }.call::<()>(chunk)?;
        }
    }
    let _ = (lua, source, chunk);
    Ok(())
}
