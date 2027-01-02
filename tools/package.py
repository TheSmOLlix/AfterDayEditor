"""Makes a game folder and a ZIP that players can unpack and start: the program, one encrypted
file with all content (see crates/ad_core/src/files.rs) and the libraries of the project.

    python tools/package.py ../MyGame ../MyGame_package [--debug] [--linux]

With --debug it is the build for testers, MyGame-Debug, with statistics and the round button that
opens a menu of tools (crates/ad_editor/src/debug_menu.rs). Players get the one without.

Needs Python with Pillow. The program is named after the project folder and gets its icon.png.
On Linux it is made with MinGW (g++-mingw-w64-x86-64 and `rustup target add x86_64-pc-windows-gnu`).
With --linux, which works on Linux only, the game is made for Linux instead.

A folder `playden` in the project, with `recipe.json` and `background.png`, goes along for Playden,
which runs games for Windows on a PS5.
"""
import json, os, secrets, shutil, subprocess, sys, zipfile

ENGINE = os.path.abspath(os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
ON_WINDOWS = os.name == "nt"
TARGET = "x86_64-pc-windows-msvc" if ON_WINDOWS else "x86_64-pc-windows-gnu"
BUILD = os.path.join(ENGINE, "target", "game")
LINUX = "x86_64-unknown-linux-gnu"
LIBRARY = "EOSSDK-Win64-Shipping.dll"


def title(usual):
    """The game's name: the usual one, unless BUILD_NAME says another."""
    return os.environ.get("BUILD_NAME") or usual


def host_env(**more):
    """For the program of this computer that packs: how the game is optimised is not its business."""
    return dict({k: v for k, v in os.environ.items() if not k.startswith("CARGO_PROFILE_")}, **more)


def features(debug):
    return ["--features", "debug_tools"] if debug else []


def icon_of(project):
    from PIL import Image
    source, icon = os.path.join(project, "icon.png"), os.path.join(BUILD, "game.ico")
    if not os.path.isfile(source):
        return None
    os.makedirs(BUILD, exist_ok=True)
    Image.open(source).convert("RGBA").save(icon, sizes=[(s, s) for s in (16, 24, 32, 48, 64, 128, 256)])
    return icon


def key():
    """The key of the content. It goes into the program and stays the same on this computer."""
    path = os.path.join(BUILD, "key.txt")
    if not os.path.isfile(path):
        os.makedirs(BUILD, exist_ok=True)
        with open(path, "w") as file: file.write(secrets.token_hex(32))
    return open(path).read().strip()


def no_paths():
    """Keeps paths of this computer, with the name of its user, out of the program."""
    home = os.path.expanduser("~")
    # The last rule that fits wins, so the widest one comes first.
    places = [(home, "home"), (os.path.join(home, ".cargo"), "cargo"), (ENGINE, "engine")]
    return [f"--remap-path-prefix={path}={short}" for path, short in places]


def build(name, icon, debug, linux=False):
    # The C library goes into the program, so that players need no "Visual C++ Redistributable".
    flags = ([] if linux else ["-Ctarget-feature=+crt-static"]) + no_paths()
    target = LINUX if linux else TARGET
    env = dict(os.environ, GAME_NAME=name, GAME_KEY=key(), CARGO_ENCODED_RUSTFLAGS="\x1f".join(flags))
    if icon:
        env["GAME_ICON"] = icon
    if not ON_WINDOWS and not linux:
        for name_, tool in (("CC_x86_64_pc_windows_gnu", "gcc"), ("CXX_x86_64_pc_windows_gnu", "g++"), ("CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER", "gcc")):
            # Debian names the one with threads "-posix", other systems have only the plain name.
            program = f"x86_64-w64-mingw32-{tool}"
            env.setdefault(name_, program + "-posix" if shutil.which(program + "-posix") else program)
    # The libraries of this system may not be here yet. Without a network the build says what lacks.
    subprocess.run(["cargo", "fetch", "--target", target], cwd=ENGINE)
    subprocess.run(["cargo", "build", "--offline", "--release", "-p", "ad_editor", *features(debug), "--target", target, "--target-dir", BUILD], cwd=ENGINE, env=env, check=True)
    return os.path.join(BUILD, target, "release", "afterday_editor" + ("" if linux else ".exe"))


def pack(program, project, content, debug, linux=False):
    """All that the game reads, in one encrypted file."""
    names, command, env = "\n".join(files_of(project, debug)).encode(), [program], None
    if not ON_WINDOWS and not linux:
        # A program of this system does it, and is told the key of the one for Windows.
        command, env = ["cargo", "run", "--offline", "--release", "-p", "ad_editor", "--"], host_env(PACK_KEY=key())
    subprocess.run(command + ["--pack", project, content], input=names, cwd=ENGINE, env=env, check=True)


def for_playden(project, folder):
    source, target = os.path.join(project, "playden"), os.path.join(folder, "playden")
    if not os.path.isdir(source):
        return
    os.makedirs(target)
    for file in ("recipe.json", "background.png"):
        if os.path.isfile(os.path.join(source, file)): shutil.copy2(os.path.join(source, file), target)
    if os.path.isfile(os.path.join(project, "icon.png")): shutil.copy2(os.path.join(project, "icon.png"), target)


def files_of(project, debug=False):
    """Everything the game reads: no notes, no generators, no caches, no libraries, and the
    testers' debug_menu.lua only for them."""
    for folder, folders, files in os.walk(project):
        folders[:] = sorted(f for f in folders if not f.startswith(".") and f != "__pycache__" and os.path.join(folder, f) != os.path.join(project, "playden"))
        for file in sorted(files):
            kind = file.removesuffix(".meta").lower()
            if kind == "debug_menu.lua" and not debug: continue
            if not file.startswith((".", "preview.")) and not kind.endswith((".md", ".py", ".svg", ".txt", ".dll")):
                yield os.path.relpath(os.path.join(folder, file), project)


def texts_of(project):
    """License texts of the project's own content, such as fonts."""
    for folder, folders, files in os.walk(os.path.join(project, "Content")):
        folders[:] = sorted(f for f in folders if not f.startswith("."))
        for file in sorted(files):
            if file.lower().endswith(".txt"):
                yield file + ":\n\n" + open(os.path.join(folder, file), encoding="utf-8", errors="replace").read().strip()


def licenses(project, target=TARGET):
    """The license texts of all libraries in the program, each text once, and of the content."""
    out = subprocess.run(["cargo", "metadata", "--offline", "--format-version", "1", "--filter-platform", target], cwd=ENGINE, capture_output=True, check=True)
    data = json.loads(out.stdout); nodes = {n["id"]: n for n in data["resolve"]["nodes"]}; packages = {p["id"]: p for p in data["packages"]}
    start = next(i for i, p in packages.items() if p["name"] == "ad_editor"); seen, open_ = {start}, [start]
    while open_:
        for dep in nodes[open_.pop()]["deps"]:
            if dep["pkg"] not in seen and any(k["kind"] is None for k in dep["dep_kinds"]): seen.add(dep["pkg"]); open_.append(dep["pkg"])
    texts, list_ = {}, []
    for package in sorted((packages[i] for i in seen if packages[i]["source"]), key=lambda p: p["name"]):
        title = f'{package["name"]} {package["version"]}'; list_.append(f'{title} - {package["license"] or "see text"}'); folder = os.path.dirname(package["manifest_path"])
        for file in sorted(os.listdir(folder)):
            if file.upper().startswith(("LICENSE", "LICENCE", "COPYING", "NOTICE", "UNLICENSE")) and os.path.isfile(os.path.join(folder, file)):
                text = open(os.path.join(folder, file), encoding="utf-8", errors="replace").read().strip(); texts.setdefault(text, []).append(title)
    parts = ["This program uses these libraries:", "\n".join(list_)] + [", ".join(names) + ":\n\n" + text for text, names in texts.items()] + list(texts_of(project))
    return ("\n\n" + "=" * 90 + "\n\n").join(parts)


def main():
    debug, linux = "--debug" in sys.argv, "--linux" in sys.argv
    assert not linux or sys.platform.startswith("linux"), "a game for Linux is made on Linux"
    suffix = "" if linux else ".exe"
    project, out = (os.path.abspath(a) for a in sys.argv[1:] if a not in ("--debug", "--linux"))
    assert os.path.isfile(os.path.join(project, "afterday.project")), f"no project in {project}"
    name = title(os.path.basename(project)) + ("-Debug" if debug else ""); folder = os.path.join(out, name)
    if os.path.exists(folder):
        # Only a folder that this script made is replaced.
        assert os.path.isfile(os.path.join(folder, name + suffix)), f"{folder} is something else"
        shutil.rmtree(folder)
    program = build(name, None if linux else icon_of(project), debug, linux)
    os.makedirs(folder)
    shutil.copy2(program, os.path.join(folder, name + suffix))
    content = os.path.join(folder, name + ".pak")
    pack(program, project, content, debug, linux)
    if not linux:
        for_playden(project, folder)
    for file in os.listdir(project):
        if file.lower().endswith(".so" if linux else ".dll"): shutil.copy2(os.path.join(project, file), folder)
        # Notes for players lie next to the game's folder, not among its files.
        if file.lower().endswith(".txt"): shutil.copy2(os.path.join(project, file), out)
    with open(os.path.join(out, "LICENSES.txt"), "w", encoding="utf-8") as file: file.write(licenses(project, LINUX if linux else TARGET))
    if not linux and not os.path.isfile(os.path.join(folder, LIBRARY)): print("warning: without", LIBRARY, "there is no online play")
    notes = ["LICENSES.txt"] + [f for f in os.listdir(project) if f.lower().endswith(".txt")]
    version = os.environ.get("GAME_VERSION")
    archive = folder + (f"-{version}" if version else "") + ".zip"
    zipped = not os.environ.get("BUILD_NO_ZIP")
    with zipfile.ZipFile(archive if zipped else os.devnull, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as z:
        for inside, _, files in os.walk(folder):
            for file in sorted(files): z.write(os.path.join(inside, file), os.path.relpath(os.path.join(inside, file), out))
        for file in notes: z.write(os.path.join(out, file), file)
    user = os.path.basename(os.path.expanduser("~")).lower(); data = open(program, "rb").read()
    if user.encode() in data.lower() or user.encode("utf-16le") in data.lower(): print("warning: the program still contains the name", user)
    if key().encode() in data or bytes.fromhex(key()) in data: print("warning: the program contains its key in plain sight")
    for file in sorted(f for f in os.listdir(folder) if os.path.isfile(os.path.join(folder, f))): print(f"{file}: {os.path.getsize(os.path.join(folder, file)) / 1e6:.0f} MB")
    if zipped:
        print(f"{archive}: {os.path.getsize(archive) / 1e6:.0f} MB")


if __name__ == "__main__":
    main()
