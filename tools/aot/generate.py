#!/usr/bin/env python3
"""Turns the Lua scripts of a project into C, to be built into the engine (feature `aot`).

    generate.py <lua-aot-5.4 folder, built> <project folder> <output folder>

The engine still loads a script from its source; when the source is one of these, its
functions run the compiled code instead of being interpreted. A script changed since then
is simply interpreted.
"""
import pathlib
import subprocess
import sys

# In place of lua-aot's own ending, which loads the chunk itself: the engine loads it, with
# the environment and arguments it wants, and only asks for the compiled code to be attached.
FOOTER = r"""
#include "lauxlib.h"

static void bind_magic(Proto *f, int *id)
{
    /* The same order as luaot.c numbers them in. */
    f->aot_implementation = LUAOT_FUNCTIONS[(*id)++];
    for (int i = 0; i < f->sizep; i++) bind_magic(f->p[i], id);
}

static int bind(lua_State *L)
{
    LClosure *cl = (LClosure *) lua_topointer(L, 1);
    int id = 0;
    bind_magic(cl->p, &id);
    return 0;
}

const struct aot_module LUAOT_LUAOPEN_NAME = {
    LUAOT_MODULE_SOURCE_CODE, sizeof(LUAOT_MODULE_SOURCE_CODE) - 1, bind
};
"""


def main():
    luaot, project, out = (pathlib.Path(a).resolve() for a in sys.argv[1:4])
    out.mkdir(parents=True, exist_ok=True)
    for old in out.glob("*.[ch]"):
        old.unlink()
    (out / "luaot_footer.c").write_text(
        '#include "aot_module.h"\n' + FOOTER, encoding="utf-8")
    (out / "aot_module.h").write_text(
        "#include <stddef.h>\n#include \"lua.h\"\n"
        "struct aot_module { const char *source; size_t length; lua_CFunction bind; };\n",
        encoding="utf-8")
    # The testers' menu needs no speed.
    scripts = sorted(s for s in project.rglob("*.lua") if s.name != "debug_menu.lua")
    for number, script in enumerate(scripts):
        subprocess.run([luaot / "src" / "luaot", script, "-o", out / f"m{number}.c",
                        "-m", f"aot_m{number}"], check=True)
    count = len(scripts)
    declare = "".join(f"extern const struct aot_module luaopen_aot_m{n};\n" for n in range(count))
    listed = "".join(f"    &luaopen_aot_m{n},\n" for n in range(count))
    (out / "registry.c").write_text(f"""#include <string.h>
#include "aot_module.h"
{declare}
static const struct aot_module *const MODULES[] = {{
{listed}}};

lua_CFunction aot_find(const char *source, size_t length)
{{
    for (size_t i = 0; i < sizeof(MODULES) / sizeof(MODULES[0]); i++)
        if (MODULES[i]->length == length && memcmp(MODULES[i]->source, source, length) == 0)
            return MODULES[i]->bind;
    return NULL;
}}
""", encoding="utf-8")
    print(f"{count} scripts -> {out}")


if __name__ == "__main__":
    main()
