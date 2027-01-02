"""Runs the packed editor on a real Windows for a moment, resizes its window and takes pictures.

    python try_windows.py AfterDayEditor.exe pictures [arguments of the editor]

Windows on GitHub has no graphics card, so DirectX 12 draws in software there, about once a second."""
import ctypes
import ctypes.wintypes as win
import os
import pathlib
import subprocess
import sys
import time

from PIL import ImageGrab

user = ctypes.windll.user32
user.SetProcessDPIAware()


def window_of(process):
    found = []

    @ctypes.WINFUNCTYPE(win.BOOL, win.HWND, win.LPARAM)
    def look(window, _):
        owner = win.DWORD()
        user.GetWindowThreadProcessId(window, ctypes.byref(owner))
        if owner.value == process.pid and user.IsWindowVisible(window):
            found.append(window)
        return True

    user.EnumWindows(look, 0)
    return found[0] if found else None


def main():
    program, folder = pathlib.Path(sys.argv[1]).resolve(), pathlib.Path(sys.argv[2]).resolve()
    folder.mkdir(parents=True, exist_ok=True)
    says = open(folder / "says.txt", "w")
    noisy = os.environ | {"RUST_LOG": "warn", "RUST_BACKTRACE": "1"}
    editor = subprocess.Popen([program, *sys.argv[3:]], stdout=says, stderr=says, env=noisy)
    window, until = None, time.time() + 60
    while not window and editor.poll() is None and time.time() < until:
        time.sleep(1)
        window = window_of(editor)
    for number, (width, height) in enumerate([(960, 540), (720, 480), (1000, 600)]):
        time.sleep(25)
        ImageGrab.grab(all_screens=True).save(folder / f"{number + 1}.png")
        print(number + 1, "runs" if editor.poll() is None else f"ended with {editor.poll()}", flush=True)
        if window:
            user.ShowWindow(window, 9)
            user.MoveWindow(window, 0, 0, width, height, True)
            user.SetForegroundWindow(window)
    time.sleep(25)
    ImageGrab.grab(all_screens=True).save(folder / "4.png")
    ended = editor.poll()
    editor.kill()
    says.close()
    print((folder / "says.txt").read_text(errors="replace")[-9000:])
    if not window:
        sys.exit("No window was shown.")
    if ended is not None:
        sys.exit(f"The editor ended by itself with {ended}.")


main()
