//! How long one entry into a script may run.
//!
//! The count is shared by `pcall` and by coroutines that script starts, and
//! filled again only when the engine calls in from outside.
//! Machine code produced by `tools/aot` does not pass this hook.

use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::Arc;

use mlua::{HookTriggers, Lua, MultiValue, Table, VmState};

/// Instructions one engine call may spend. A tight loop reaches this in a fraction of a second.
const BUDGET: i64 = 4_000_000;

/// How often the VM asks. A smaller step shortens the gap after `pcall` catches the stop.
const STEP: u32 = 512;

pub(crate) const STOPPED: &str = "the script ran for too long";

struct Fuel {
    left: AtomicI64,
    tripped: AtomicBool,
}

pub(crate) fn install(lua: &Lua) -> mlua::Result<()> {
    let fuel = Arc::new(Fuel {
        left: AtomicI64::new(BUDGET),
        tripped: AtomicBool::new(false),
    });
    lua.set_app_data(Arc::clone(&fuel));
    lua.set_global_hook(HookTriggers::new().every_nth_instruction(STEP), move |_lua, _debug| {
        let over = fuel.tripped.load(Ordering::Relaxed)
            || fuel.left.fetch_sub(STEP as i64, Ordering::Relaxed) <= STEP as i64;
        if over {
            fuel.tripped.store(true, Ordering::Relaxed);
            Err(mlua::Error::runtime(STOPPED))
        } else {
            Ok(VmState::Continue)
        }
    })?;
    // Lua's `coroutine.create` starts a thread with no hook. `Lua::create_thread` copies the global one.
    let routines: Table = lua.globals().get("coroutine")?;
    let create = lua.create_function(|lua, func: mlua::Function| lua.create_thread(func))?;
    routines.set("create", create)?;
    let wrap = lua.create_function(|lua, func: mlua::Function| {
        let thread = lua.create_thread(func)?;
        lua.create_function(move |_, args: MultiValue| thread.resume::<MultiValue>(args))
    })?;
    routines.set("wrap", wrap)?;
    Ok(())
}

pub(crate) fn refill(lua: &Lua) {
    let Some(fuel) = lua.app_data_ref::<Arc<Fuel>>() else { return };
    fuel.left.store(BUDGET, Ordering::Relaxed);
    fuel.tripped.store(false, Ordering::Relaxed);
}

pub(crate) fn too_long(lua: &Lua) -> bool {
    lua.app_data_ref::<Arc<Fuel>>().is_some_and(|fuel| fuel.tripped.load(Ordering::Relaxed))
}

/// Keeps a real Lua error. An `Ok` that only happened because `pcall` ate the stop becomes an error.
pub(crate) fn accounted<T>(lua: &Lua, result: mlua::Result<T>) -> mlua::Result<T> {
    if too_long(lua) {
        result.and_then(|_| Err(mlua::Error::runtime(STOPPED)))
    } else {
        result
    }
}
