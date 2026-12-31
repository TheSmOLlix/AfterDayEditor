"""Makes the editor for computers, ready to be unpacked and started:

    python tools/editor.py windows ../AfterDayEditor-Windows.zip
    python tools/editor.py linux ../AfterDayEditor-Linux.tar.gz

The one for tablets with Android is made by `python tools/android/build.py --editor`.

On Linux the one for Windows is made with MinGW (g++-mingw-w64-x86-64 and
`rustup target add x86_64-pc-windows-gnu`). The one for Linux runs on systems as new as this one.
"""
import os, shutil, subprocess, sys, tarfile, tempfile, zipfile

from package import ENGINE, ON_WINDOWS, licenses, no_paths

BUILD = os.path.join(ENGINE, "target", "editor")
TARGETS = {
    "windows": "x86_64-pc-windows-msvc" if ON_WINDOWS else "x86_64-pc-windows-gnu",
    "linux": "x86_64-unknown-linux-gnu",
}
NOTES = """AfterDay Editor

{start}
Projects are made in the folder AfterDayEditor of your home folder.

A computer with a touch screen gets the big interface for fingers by the first touch.
"Touch interface" switches between it and the one for a mouse.
"""
START = {
    "windows": "Start AfterDayEditor.exe.",
    "linux": "Start ./AfterDayEditor. It needs Vulkan or OpenGL, and ALSA (libasound2).",
}


def build(system):
    target = TARGETS[system]
    flags = no_paths() + (["-Ctarget-feature=+crt-static"] if system == "windows" else [])
    env = dict(os.environ, GAME_NAME="AfterDay Editor", CARGO_ENCODED_RUSTFLAGS="\x1f".join(flags))
    # The program of a game knows this key and starts only with its content.
    env.pop("GAME_KEY", None)
    if system == "windows" and not ON_WINDOWS:
        for name, tool in (("CC_x86_64_pc_windows_gnu", "gcc"), ("CXX_x86_64_pc_windows_gnu", "g++"),
                           ("CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER", "gcc")):
            env.setdefault(name, f"x86_64-w64-mingw32-{tool}-posix")
    subprocess.run(["cargo", "build", "--locked", "--release", "-p", "ad_editor", "--bin", "afterday_editor",
                    "--target", target, "--target-dir", BUILD], cwd=ENGINE, env=env, check=True)
    end = ".exe" if system == "windows" else ""
    return os.path.join(BUILD, target, "release", "afterday_editor" + end), "AfterDayEditor" + end


def main():
    system, out = sys.argv[1], os.path.abspath(sys.argv[2])
    program, name = build(system)
    with tempfile.TemporaryDirectory() as work:
        folder = os.path.join(work, "AfterDayEditor")
        os.makedirs(folder)
        shutil.copy2(program, os.path.join(folder, name))
        shutil.copy2(os.path.join(ENGINE, "assets", "icons", "engine.png"), os.path.join(folder, "icon.png"))
        with open(os.path.join(folder, "README.txt"), "w", encoding="utf-8") as file:
            file.write(NOTES.format(start=START[system]))
        with open(os.path.join(folder, "LICENSES.txt"), "w", encoding="utf-8") as file:
            file.write(licenses(os.path.join(ENGINE, "assets"), TARGETS[system]))
        if system == "windows":
            with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as archive:
                for file in sorted(os.listdir(folder)):
                    archive.write(os.path.join(folder, file), "AfterDayEditor/" + file)
        else:
            def nobody(entry):
                entry.uid = entry.gid = 0
                entry.uname = entry.gname = ""
                return entry
            with tarfile.open(out, "w:gz") as archive:
                archive.add(folder, "AfterDayEditor", filter=nobody)
    print(f"{out}: {os.path.getsize(out) / 1e6:.0f} MB")


if __name__ == "__main__":
    main()
