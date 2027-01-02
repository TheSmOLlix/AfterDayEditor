"""Makes an APK of a game, for 64-bit ARM phones with Android 8 or newer.

    python tools/android/build.py ../MyGame ../MyGame.apk [--debug] [--aot <lua-aot-5.4>]

The editor itself becomes an APK too, for tablets:

    python tools/android/build.py --editor ../AfterDayEditor.apk

With --debug it is the build for testers, with statistics and the round button that opens a menu
of tools (crates/ad_editor/src/debug_menu.rs). It is an app of its own beside the players' game.

With --aot the game's Lua scripts are compiled to machine code (see tools/aot/generate.py),
by a built copy of https://github.com/hugomg/lua-aot-5.4 (`make linux` in it), whose Lua 5.4.3
then takes the place of the newer one.

Needs the Android SDK (ANDROID_HOME) with "platforms;android-35", "build-tools;35.0.0" and an NDK,
a JDK, Python with Pillow and `rustup target add aarch64-linux-android`. The APK is signed with a
test key that is made once in target/android; Android updates an installed game only if the key
is the same. For another key set ANDROID_KEYSTORE and ANDROID_KEYSTORE_PASSWORD. GAME_VERSION is the
version that Android shows, such as 1.2.3; it never installs a lower one over a higher one.
"""
import glob, os, shutil, subprocess, sys, zipfile
from xml.sax.saxutils import quoteattr

from PIL import Image

ENGINE = os.path.abspath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", ".."))
sys.path.insert(0, os.path.join(ENGINE, "tools"))
from package import features, files_of, host_env, licenses, no_paths, title  # the same files as in the game for computers

TARGET = "aarch64-linux-android"
BUILD = os.path.join(ENGINE, "target", "android")
SDK = os.environ["ANDROID_HOME"]
TOOLS = os.path.join(SDK, "build-tools", "35.0.0")
PLATFORM = os.path.join(SDK, "platforms", "android-35", "android.jar")

MANIFEST = """<?xml version="1.0" encoding="utf-8"?>
<manifest xmlns:android="http://schemas.android.com/apk/res/android" package="{package}"
    android:versionCode="{code}" android:versionName="{version}">
  <uses-sdk android:minSdkVersion="26" android:targetSdkVersion="34" />
  <uses-permission android:name="android.permission.INTERNET" />{more}
  <application android:label={name} android:icon="@mipmap/icon" android:hasCode="false"
      {kind} android:extractNativeLibs="true">
    <activity android:name="android.app.NativeActivity" android:exported="true"
        android:screenOrientation="{orientation}" android:launchMode="singleTask"
        android:theme="@android:style/Theme.DeviceDefault.NoActionBar.Fullscreen"
        android:configChanges="orientation|screenSize|smallestScreenSize|screenLayout|density|keyboard|keyboardHidden|navigation|uiMode">
      <meta-data android:name="android.app.lib_name" android:value="ad_editor" />
      <intent-filter>
        <action android:name="android.intent.action.MAIN" />
        <category android:name="android.intent.category.LAUNCHER" />
      </intent-filter>
    </activity>
  </application>
</manifest>
"""

GAME = dict(kind='android:isGame="true"', orientation="sensorLandscape", more="")
# Projects lie in a folder of the tablet that other programs see too, so the editor asks for its files.
EDITOR = dict(kind='android:requestLegacyExternalStorage="true" android:resizeableActivity="true"', orientation="fullUser", more="""
  <uses-permission android:name="android.permission.MANAGE_EXTERNAL_STORAGE" />
  <uses-permission android:name="android.permission.READ_EXTERNAL_STORAGE" android:maxSdkVersion="29" />
  <uses-permission android:name="android.permission.WRITE_EXTERNAL_STORAGE" android:maxSdkVersion="29" />
  <uses-feature android:name="android.hardware.touchscreen" android:required="false" />""")


def run(*command, **more):
    subprocess.run(command, check=True, **more)


def library(project, aot, debug):
    ndk = os.environ.get("ANDROID_NDK_HOME") or sorted(glob.glob(os.path.join(SDK, "ndk", "*")))[-1]
    tools = glob.glob(os.path.join(ndk, "toolchains", "llvm", "prebuilt", "*", "bin"))[0]
    clang = os.path.join(tools, "aarch64-linux-android26-clang")
    env = dict(os.environ, CC_aarch64_linux_android=clang, CXX_aarch64_linux_android=clang + "++",
               AR_aarch64_linux_android=os.path.join(tools, "llvm-ar"), CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER=clang,
               # Newer phones have memory pages of 16 KB.
               CARGO_TARGET_AARCH64_LINUX_ANDROID_RUSTFLAGS=" ".join(["-Clink-arg=-Wl,-z,max-page-size=16384"] + no_paths()))
    wanted = features(debug)
    if aot:
        env.update(compiled_scripts(project, aot, clang, os.path.join(tools, "llvm-ar")))
        wanted += ["--no-default-features", "--features", "aot"]
    run("cargo", "rustc", "--release", "-p", "ad_editor", "--lib", "--crate-type", "cdylib",
        *wanted, "--target", TARGET, "--target-dir", BUILD, cwd=ENGINE, env=env)
    return os.path.join(BUILD, TARGET, "release", "libad_editor.so")


def compiled_scripts(project, aot, clang, ar):
    """The C of the scripts and lua-aot's Lua built for the phone, as what cargo needs to know."""
    generated, lua = os.path.join(BUILD, "aot", "scripts"), os.path.join(BUILD, "aot", "lua")
    run(sys.executable, os.path.join(ENGINE, "tools", "aot", "generate.py"), aot, project, generated)
    shutil.rmtree(lua, ignore_errors=True)
    os.makedirs(lua)
    objects = []
    for source in sorted(glob.glob(os.path.join(aot, "src", "*.c"))):
        name = os.path.basename(source)[:-2]
        # The programs, and what luaot writes into the files it makes.
        if name in ("lua", "luac") or name.startswith(("luaot", "trampoline")):
            continue
        objects.append(os.path.join(lua, name + ".o"))
        run(clang, "-O2", "-fPIC", "-DLUA_USE_POSIX", "-DLUA_USE_DLOPEN", "-c", source, "-o", objects[-1])
    run(ar, "rcs", os.path.join(lua, "liblua.a"), *objects)
    return {"LUAOT_GEN": generated, "LUAOT_DIR": aot, "LUA_LIB": lua, "LUA_LIB_NAME": "lua", "LUA_LIB_KIND": "static"}


def pack(project, archive, debug):
    run("cargo", "run", "--release", "-p", "ad_editor", "--", "--pack", project, archive,
        cwd=ENGINE, input="\n".join(files_of(project, debug)).encode(), env=host_env())


def keystore():
    if os.environ.get("ANDROID_KEYSTORE"):
        return os.environ["ANDROID_KEYSTORE"], os.environ["ANDROID_KEYSTORE_PASSWORD"]
    path = os.path.join(BUILD, "test.keystore")
    if not os.path.isfile(path):
        run("keytool", "-genkeypair", "-keystore", path, "-storepass", "android", "-alias", "test",
            "-keyalg", "RSA", "-keysize", "2048", "-validity", "10000", "-dname", "CN=AfterDay Test")
    return path, "android"


def main():
    debug = "--debug" in sys.argv
    arguments, aot = [a for a in sys.argv[1:] if a != "--debug"], None
    if "--aot" in arguments:
        at = arguments.index("--aot")
        aot = os.path.abspath(arguments[at + 1])
        del arguments[at:at + 2]
    out = os.path.abspath(arguments[1])
    if arguments[0] == "--editor":
        texts = licenses(os.path.join(ENGINE, "assets"), TARGET)
        icon = os.path.join(ENGINE, "assets", "icons", "engine.png")
        assemble(out, library(None, None, debug), "AfterDay Editor", "dev.afterday.editor", icon, EDITOR,
                 lambda assets: open(os.path.join(assets, "LICENSES.txt"), "w", encoding="utf-8").write(texts))
        return
    project = os.path.abspath(arguments[0])
    with open(os.path.join(project, "afterday.project"), encoding="utf-8") as file:
        name = title(file.read().strip())
    package = "dev.afterday." + "".join(c for c in name.lower() if c.isascii() and c.isalnum())
    if debug:
        name, package = name + " Debug", package + ".debug"
    assemble(out, library(project, aot, debug), name, package, os.path.join(project, "icon.png"), GAME,
             lambda assets: pack(project, os.path.join(assets, "game.pak"), debug))


def assemble(out, program, name, package, icon, how, fill):
    """The signed APK of a program. `fill` puts files among its assets."""
    work = os.path.join(BUILD, "apk")
    shutil.rmtree(work, ignore_errors=True)
    resources, assets = os.path.join(work, "res", "mipmap-xxxhdpi"), os.path.join(work, "assets")
    os.makedirs(resources)
    os.makedirs(assets)
    Image.open(icon).convert("RGBA").resize((192, 192), Image.LANCZOS).save(os.path.join(resources, "icon.png"))
    fill(assets)
    manifest = os.path.join(work, "AndroidManifest.xml")
    version = os.environ.get("GAME_VERSION", "0.1.0")
    major, minor, patch = (int(part) for part in version.split("."))
    code = major * 1_000_000 + minor * 1_000 + patch
    with open(manifest, "w", encoding="utf-8") as file:
        file.write(MANIFEST.format(package=package, name=quoteattr(name), code=code, version=version, **how))

    compiled, unsigned, aligned = (os.path.join(work, n) for n in ("res.zip", "unsigned.apk", "aligned.apk"))
    run(os.path.join(TOOLS, "aapt2"), "compile", "--dir", os.path.join(work, "res"), "-o", compiled)
    run(os.path.join(TOOLS, "aapt2"), "link", "-I", PLATFORM, "--manifest", manifest, "-o", unsigned,
        "-A", assets, "-0", ".pak", compiled)
    with zipfile.ZipFile(unsigned, "a", zipfile.ZIP_DEFLATED, compresslevel=9) as apk:
        apk.write(program, "lib/arm64-v8a/libad_editor.so")
    run(os.path.join(TOOLS, "zipalign"), "-f", "-P", "16", "4", unsigned, aligned)
    key, password = keystore()
    run(os.path.join(TOOLS, "apksigner"), "sign", "--ks", key, "--ks-pass", "env:KEY_PASSWORD",
        "--v4-signing-enabled", "false", "--out", out, aligned, env=dict(os.environ, KEY_PASSWORD=password))
    print(f"{out}: {os.path.getsize(out) / 1e6:.0f} MB")


if __name__ == "__main__":
    main()
