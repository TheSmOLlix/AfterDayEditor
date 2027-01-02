"""Makes a web page of a game: WebAssembly that draws with WebGPU.

    python tools/web/build.py ../MyGame ../docs [--debug] [--server https://games.example.com] [--locked]

With --debug it is the build for testers, with statistics and the round button that opens a menu
of tools (crates/ad_editor/src/debug_menu.rs). Players get the one without.

--server names the game's server for the page. With --locked the content is encrypted with a new
key that is not in the page: the server gives it to accounts that own the game. The
keys of all versions are collected in target/web/keys.json, which goes to the server and nowhere
else.

The folder can be put on any web server as it is. The page has to be opened over https://, or
from this computer (http://localhost), or browsers give it no WebGPU. An iPad or iPhone needs
Safari of iPadOS or iOS 26.

Needs clang and lld 20 or newer and the C library for WASI (on Debian and Ubuntu: clang-20, lld-20,
llvm-20, wasi-libc), Python with Pillow, `rustup target add wasm32-unknown-unknown` and
`cargo install wasm-bindgen-cli` in the version of Cargo.lock. Other places than Debian's can be
named by CLANG, LLVM_AR, WASI_INCLUDE and WASI_LIB.
"""
import argparse, hashlib, json, os, re, secrets, shutil, subprocess
import sys

from PIL import Image

HERE = os.path.dirname(os.path.abspath(__file__))
ENGINE = os.path.abspath(os.path.join(HERE, "..", ".."))
sys.path.insert(0, os.path.join(ENGINE, "tools"))
from package import features, files_of, host_env, title  # the same files as in the game for computers

TARGET = "wasm32-unknown-unknown"
BUILD = os.path.join(ENGINE, "target", "web")
CLANG = os.environ.get("CLANG", "clang-20")
AR = os.environ.get("LLVM_AR", "llvm-ar-20")
INCLUDE = os.environ.get("WASI_INCLUDE", "/usr/include/wasm32-wasi")
LIBRARIES = os.environ.get("WASI_LIB", "/usr/lib/wasm32-wasi")


def run(*command, **more):
    subprocess.run(command, check=True, **more)


def program(debug):
    """Lua leaves failed scripts by WebAssembly's exceptions; tools/web/lua has what that needs."""
    lua, library = os.path.join(HERE, "lua"), os.path.join(BUILD, "lib")
    os.makedirs(library, exist_ok=True)
    made = os.path.join(library, "setjmp.o")
    exceptions = [part for flag in ("-wasm-enable-eh", "-wasm-use-legacy-eh=false", "-wasm-enable-sjlj") for part in ("-mllvm", flag)]
    run(CLANG, "--target=" + TARGET, "-O2", "-mexception-handling", *exceptions, "-c", os.path.join(lua, "setjmp.c"), "-o", made)
    run(AR, "rcs", os.path.join(library, "libsetjmp.a"), made)
    env = dict(os.environ, CC_wasm32_unknown_unknown=CLANG, AR_wasm32_unknown_unknown=AR,
               CFLAGS_wasm32_unknown_unknown=f"-D__wasi__=1 -I{lua} -isystem {INCLUDE}",
               CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS=
               f"-Ctarget-feature=+simd128 -Lnative={library} -Lnative={LIBRARIES} -Clink-arg=-lc")
    folder = os.path.join(BUILD, "build")
    run("cargo", "rustc", "--release", "-p", "ad_editor", *features(debug), "--lib", "--crate-type", "cdylib",
        "--target", TARGET, "--target-dir", folder, cwd=ENGINE, env=env)
    return os.path.join(folder, TARGET, "release", "ad_editor.wasm")


def main():
    arguments = argparse.ArgumentParser()
    arguments.add_argument("project")
    arguments.add_argument("out")
    arguments.add_argument("--server", default="")
    arguments.add_argument("--locked", action="store_true")
    arguments.add_argument("--debug", action="store_true")
    arguments = arguments.parse_args()
    project, out, server = os.path.abspath(arguments.project), os.path.abspath(arguments.out), arguments.server.rstrip("/")
    if arguments.locked and not server.startswith(("https://", "http://localhost")):
        sys.exit("--locked needs --server https://...: the key must not travel unencrypted")
    with open(os.path.join(project, "afterday.project"), encoding="utf-8") as file:
        name = title(file.read().strip())
    page = os.path.join(BUILD, "page")
    shutil.rmtree(page, ignore_errors=True)
    os.makedirs(page)
    run("wasm-bindgen", program(arguments.debug), "--target", "web", "--no-typescript", "--out-dir", page, "--out-name", "game")
    key = secrets.token_hex(32) if arguments.locked else None
    run("cargo", "run", "--release", "-p", "ad_editor", "--", "--pack", project, os.path.join(page, "game.pak"),
        cwd=ENGINE, input="\n".join(files_of(project, arguments.debug)).encode(), env=host_env(PACK_KEY=key) if key else host_env())

    sizes, digest = {}, hashlib.sha256()
    for file in ("game_bg.wasm", "game.pak"):
        with open(os.path.join(page, file), "rb") as content:
            data = content.read()
        sizes[file] = len(data)
        digest.update(data)
    # A new version is never mixed with an old one that the browser has kept.
    fill = {"name": name, "files": json.dumps(sizes), "total": str(sum(sizes.values())), "version": digest.hexdigest()[:12],
            "server": json.dumps(server), "locked": json.dumps(arguments.locked), "folder": re.sub(r"[^\w]|_", "_", name)}
    with open(os.path.join(HERE, "index.html"), encoding="utf-8") as file:
        text = file.read()
    for key, value in fill.items():
        text = text.replace("{" + key + "}", value)
    with open(os.path.join(page, "index.html"), "w", encoding="utf-8") as file:
        file.write(text)
    shutil.copy(os.path.join(HERE, "wasi.js"), page)
    Image.open(os.path.join(project, "icon.png")).convert("RGBA").resize((512, 512), Image.LANCZOS).save(os.path.join(page, "icon.png"))
    with open(os.path.join(page, "manifest.json"), "w", encoding="utf-8") as file:
        json.dump({"name": name, "short_name": name, "display": "fullscreen", "orientation": "landscape", "start_url": ".",
                   "background_color": "#0d2b45", "icons": [{"src": "icon.png", "sizes": "512x512", "type": "image/png"}]}, file)
    # GitHub Pages would otherwise look for templates in it.
    open(os.path.join(page, ".nojekyll"), "w").close()

    if key:
        keys = os.path.join(BUILD, "keys.json")
        known = {}
        if os.path.isfile(keys):
            with open(keys, encoding="utf-8") as file:
                known = json.load(file)
        known[fill["version"]] = key
        with open(keys, "w", encoding="utf-8") as file:
            json.dump(known, file, indent=1)
        os.chmod(keys, 0o600)
        print(f"The key of version {fill['version']} is in {keys}: put it on the server before the page.")

    os.makedirs(out, exist_ok=True)
    for file in os.listdir(page):
        shutil.copy(os.path.join(page, file), out)
    print(f"{out}: {sum(sizes.values()) / 1e6:.0f} MB")


if __name__ == "__main__":
    main()
