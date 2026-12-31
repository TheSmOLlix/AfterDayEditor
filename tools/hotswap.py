"""Changes the engine's Rust code in a running game, without starting it again:

    python tools/hotswap.py ../MyGame

A saved function is in the game a few seconds later. This is for making the engine only: it does
not make a game faster, and nothing of it goes into a finished one. (Lua scripts need none of it.)

Needs huss, https://github.com/yawn-rs/huss, on Linux or macOS (on Windows inside WSL):

    cargo install --git https://github.com/yawn-rs/huss --rev 234390c huss
"""
import os
import shutil
import subprocess
import sys

ENGINE = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))

if __name__ == "__main__":
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    if os.name == "nt":
        sys.exit("huss cannot swap code on Windows. Run this inside WSL.")
    huss = os.environ.get("HUSS") or shutil.which("huss")
    if not huss:
        sys.exit("huss is missing: cargo install --git https://github.com/yawn-rs/huss --rev 234390c huss")
    # It uses switches of the compiler that are only open in the nightly one otherwise, and the
    # crates here do not come apart the way it would split them.
    env = dict(os.environ, RUSTC_BOOTSTRAP="1", HUSS_SPLIT="0")
    project = os.path.abspath(sys.argv[1])
    sys.exit(subprocess.run([huss, "run", "-p", "ad_editor", "--", project, "--play", *sys.argv[2:]], cwd=ENGINE, env=env).returncode)
