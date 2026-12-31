"""What the release workflow asks about versions.

    python .github/release.py version   the newest version of CHANGELOG.md
    python .github/release.py notes     the description of its release
"""
import os, re, sys

FILES = """
**Pliki**

| Plik | Dla kogo |
|---|---|
| `AfterDayEditor.apk` | tablety z Androidem 8 lub nowszym |
| `AfterDayEditor-Windows.zip` | Windows 10 i 11 |
| `AfterDayEditor-Linux.tar.gz` | Linux (glibc 2.35 lub nowszy, np. Ubuntu 22.04) |
"""
NEW_KEY = """
> **Uwaga:** ten APK ma jednorazowy podpis. Przed instalacją trzeba odinstalować starszą wersję.
> Projekty z folderu `AfterDayEditor` w pamięci tabletu zostają, a z folderu samego edytora znikają.
"""


def newest(text):
    parts = re.split(r"^## +(\d+\.\d+\.\d+)[^\n]*\n", text, flags=re.M)
    if len(parts) < 3:
        sys.exit("CHANGELOG.md has no heading like '## 1.2.3'")
    return parts[1], parts[2].strip()


if __name__ == "__main__":
    with open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "CHANGELOG.md"), encoding="utf-8") as file:
        version, notes = newest(file.read())
    if sys.argv[1] == "version":
        print(version)
    else:
        print(notes + "\n" + FILES + ("" if os.environ.get("OWN_KEY") == "true" else NEW_KEY))
