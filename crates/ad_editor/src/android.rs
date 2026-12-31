//! Starts the engine on a phone or a tablet. With one packed file `game.pak` among the APK's
//! assets it is that game, and without one it is the editor.

use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use ad_core::files;
use jni::objects::{JObject, JString, JValue};
use jni::refs::Global;
use jni::{jni_sig, jni_str, Env, JavaVM};
use winit::event_loop::{ControlFlow, EventLoop};
use winit::platform::android::activity::AndroidApp;
use winit::platform::android::EventLoopBuilderExtAndroid;

use crate::{console, AppRunner, Options};

/// Where the tablet keeps the user's own files.
pub const SHARED: &str = "/storage/emulated/0";
const READ: &str = "android.permission.READ_EXTERNAL_STORAGE";
const WRITE: &str = "android.permission.WRITE_EXTERNAL_STORAGE";

static APP: OnceLock<AndroidApp> = OnceLock::new();

fn java<T>(job: impl FnOnce(&mut Env, &JObject) -> jni::errors::Result<T>) -> Option<T> {
    let app = APP.get()?;
    // Both belong to Android and live at least as long as the program draws.
    let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) };
    let answer = vm.attach_current_thread(|env| -> jni::errors::Result<T> {
        let activity: jni::sys::jobject = app.activity_as_ptr().cast();
        let activity = unsafe { env.as_cast_raw::<jni::refs::Global<JObject>>(&activity) }?;
        job(env, &activity)
    });
    answer.inspect_err(|error| log::error!("Android: {error}")).ok()
}

/// Since Android 11 there is one switch for all files, and before a question of two parts.
fn has_one_switch() -> bool {
    AndroidApp::sdk_version() >= 30
}

pub fn may_read_files() -> bool {
    let granted = java(|env, activity| {
        if has_one_switch() {
            let class = jni_str!("android/os/Environment");
            return env.call_static_method(class, jni_str!("isExternalStorageManager"), jni_sig!("()Z"), &[])?.z();
        }
        let name = JString::new(env, WRITE)?;
        let how = jni_sig!("(Ljava/lang/String;)I");
        let answer = env.call_method(activity, jni_str!("checkSelfPermission"), how, &[JValue::Object(&name)])?;
        Ok(answer.i()? == 0)
    });
    granted == Some(true)
}

/// Opens the page of Android's settings with that switch, or its question.
pub fn ask_for_files() {
    if !has_one_switch() {
        java(|env, activity| {
            let (read, write) = (JString::new(env, READ)?, JString::new(env, WRITE)?);
            let names = env.new_object_array(2, jni_str!("java/lang/String"), &read)?;
            names.set_element(env, 1, &write)?;
            let how = jni_sig!("([Ljava/lang/String;I)V");
            let values = [JValue::Object(&names), JValue::Int(1)];
            env.call_method(activity, jni_str!("requestPermissions"), how, &values).map(|_| ())
        });
        return;
    }
    let page = |action: &str, own: bool| {
        java(|env, activity| {
            let action = JString::new(env, action)?;
            let class = jni_str!("android/content/Intent");
            let intent = env.new_object(class, jni_sig!("(Ljava/lang/String;)V"), &[JValue::Object(&action)])?;
            if own {
                let how = jni_sig!("()Ljava/lang/String;");
                let name = env.call_method(activity, jni_str!("getPackageName"), how, &[])?.l()?;
                let scheme = JString::new(env, "package")?;
                let nothing = JObject::null();
                let how = jni_sig!("(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)Landroid/net/Uri;");
                let parts = [JValue::Object(&scheme), JValue::Object(&name), JValue::Object(&nothing)];
                let uri = env.call_static_method(jni_str!("android/net/Uri"), jni_str!("fromParts"), how, &parts)?.l()?;
                let how = jni_sig!("(Landroid/net/Uri;)Landroid/content/Intent;");
                env.call_method(&intent, jni_str!("setData"), how, &[JValue::Object(&uri)])?;
            }
            let how = jni_sig!("(Landroid/content/Intent;)V");
            env.call_method(activity, jni_str!("startActivity"), how, &[JValue::Object(&intent)]).map(|_| ())
        })
    };
    // Not every tablet has the page of a single program.
    if page("android.settings.MANAGE_APP_ALL_FILES_ACCESS_PERMISSION", true).is_none() {
        page("android.settings.MANAGE_ALL_FILES_ACCESS_PERMISSION", false);
    }
}

fn clipboard<'a>(env: &mut Env<'a>, activity: &JObject) -> jni::errors::Result<JObject<'a>> {
    let name = JString::new(env, "clipboard")?;
    let how = jni_sig!("(Ljava/lang/String;)Ljava/lang/Object;");
    env.call_method(activity, jni_str!("getSystemService"), how, &[JValue::Object(&name)])?.l()
}

/// The text that was copied last, in whatever program. egui knows only its own.
pub fn copied_text() -> Option<String> {
    java(|env, activity| {
        let clipboard = clipboard(env, activity)?;
        let how = jni_sig!("()Landroid/content/ClipData;");
        let clip = env.call_method(&clipboard, jni_str!("getPrimaryClip"), how, &[])?.l()?;
        if clip.is_null() || env.call_method(&clip, jni_str!("getItemCount"), jni_sig!("()I"), &[])?.i()? == 0 {
            return Ok(None);
        }
        let how = jni_sig!("(I)Landroid/content/ClipData$Item;");
        let item = env.call_method(&clip, jni_str!("getItemAt"), how, &[JValue::Int(0)])?.l()?;
        // Text with colours, as pages in a browser have it, is made plain by this.
        let how = jni_sig!("(Landroid/content/Context;)Ljava/lang/CharSequence;");
        let text = env.call_method(&item, jni_str!("coerceToText"), how, &[JValue::Object(activity)])?.l()?;
        if text.is_null() {
            return Ok(None);
        }
        let text = env.call_method(&text, jni_str!("toString"), jni_sig!("()Ljava/lang/String;"), &[])?.l()?;
        let text = env.cast_local::<JString>(text)?;
        text.try_to_string(env).map(Some)
    })
    .flatten()
}

pub fn copy_text(text: &str) {
    java(|env, activity| {
        let clipboard = clipboard(env, activity)?;
        let (label, text) = (JString::new(env, "AfterDay")?, JString::new(env, text)?);
        let how = jni_sig!("(Ljava/lang/CharSequence;Ljava/lang/CharSequence;)Landroid/content/ClipData;");
        let parts = [JValue::Object(&label), JValue::Object(&text)];
        let clip = env.call_static_method(jni_str!("android/content/ClipData"), jni_str!("newPlainText"), how, &parts)?.l()?;
        let how = jni_sig!("(Landroid/content/ClipData;)V");
        env.call_method(&clipboard, jni_str!("setPrimaryClip"), how, &[JValue::Object(&clip)]).map(|_| ())
    });
}

/// A small window of Android with a field: only such a one gets the tablet's own keyboard, with
/// its clipboard, its languages and the passwords that it keeps.
enum Question {
    Opening,
    Open { window: Global<JObject<'static>>, field: Global<JObject<'static>> },
    Failed,
}

static QUESTION: Mutex<Option<Question>> = Mutex::new(None);

#[derive(Debug, PartialEq)]
pub enum Answer {
    Text(String),
    /// Android did not show the window.
    None,
}

fn open_question(env: &mut Env, activity: &JObject, title: &str, text: &str) -> jni::errors::Result<Question> {
    let (title, text, done) = (JString::new(env, title)?, JString::new(env, text)?, JString::new(env, "OK")?);
    let context = [JValue::Object(activity)];
    let how = jni_sig!("(Landroid/content/Context;)V");
    let field = env.new_object(jni_str!("android/widget/EditText"), how, &context)?;
    env.call_method(&field, jni_str!("setSingleLine"), jni_sig!("(Z)V"), &[JValue::Bool(true)])?;
    // One can see what was typed, but the keyboard neither corrects nor learns it.
    let (visible_password, no_suggestions, no_learning, done_key) = (0x91, 0x8_0000, 0x100_0000, 6);
    let kind = [JValue::Int(visible_password | no_suggestions)];
    env.call_method(&field, jni_str!("setInputType"), jni_sig!("(I)V"), &kind)?;
    let options = [JValue::Int(no_learning | done_key)];
    env.call_method(&field, jni_str!("setImeOptions"), jni_sig!("(I)V"), &options)?;
    env.call_method(&field, jni_str!("setText"), jni_sig!("(Ljava/lang/CharSequence;)V"), &[JValue::Object(&text)])?;

    let how = jni_sig!("(Landroid/content/Context;)V");
    let plan = env.new_object(jni_str!("android/app/AlertDialog$Builder"), how, &context)?;
    let how = jni_sig!("(Ljava/lang/CharSequence;)Landroid/app/AlertDialog$Builder;");
    env.call_method(&plan, jni_str!("setTitle"), how, &[JValue::Object(&title)])?;
    let how = jni_sig!("(Landroid/view/View;)Landroid/app/AlertDialog$Builder;");
    env.call_method(&plan, jni_str!("setView"), how, &[JValue::Object(&field)])?;
    // Any button closes the window, also one that nobody listens to.
    let how = jni_sig!(
        "(Ljava/lang/CharSequence;Landroid/content/DialogInterface$OnClickListener;)Landroid/app/AlertDialog$Builder;"
    );
    let button = [JValue::Object(&done), JValue::Object(&JObject::null())];
    env.call_method(&plan, jni_str!("setPositiveButton"), how, &button)?;
    let window = env.call_method(&plan, jni_str!("create"), jni_sig!("()Landroid/app/AlertDialog;"), &[])?.l()?;

    let frame = env.call_method(&window, jni_str!("getWindow"), jni_sig!("()Landroid/view/Window;"), &[])?.l()?;
    let (always_visible, resize) = (0x5, 0x10);
    let mode = [JValue::Int(always_visible | resize)];
    env.call_method(&frame, jni_str!("setSoftInputMode"), jni_sig!("(I)V"), &mode)?;
    env.call_method(&window, jni_str!("show"), jni_sig!("()V"), &[])?;
    env.call_method(&field, jni_str!("requestFocus"), jni_sig!("()Z"), &[])?;
    Ok(Question::Open { window: env.new_global_ref(&window)?, field: env.new_global_ref(&field)? })
}

/// Asks for a line of text with the tablet's own keyboard. `asked_text` gives it later.
pub fn ask_text(title: &str, text: &str) {
    let Some(app) = APP.get() else { return };
    let mut question = QUESTION.lock().unwrap();
    if question.is_some() {
        return;
    }
    *question = Some(Question::Opening);
    let (title, text) = (title.to_string(), text.to_string());
    // Android lets only its own thread open windows.
    app.run_on_java_main_thread(Box::new(move || {
        let opened = java(|env, activity| open_question(env, activity, &title, &text));
        *QUESTION.lock().unwrap() = Some(opened.unwrap_or(Question::Failed));
    }));
}

/// What was typed, once after the window was closed.
pub fn asked_text() -> Option<Answer> {
    let mut question = QUESTION.lock().unwrap();
    let answer = match question.as_ref()? {
        Question::Opening => return None,
        Question::Failed => Answer::None,
        Question::Open { window, field } => {
            let text = java(|env, _| {
                if env.call_method(window, jni_str!("isShowing"), jni_sig!("()Z"), &[])?.z()? {
                    return Ok(None);
                }
                let how = jni_sig!("()Landroid/text/Editable;");
                let text = env.call_method(field, jni_str!("getText"), how, &[])?.l()?;
                let text = env.call_method(&text, jni_str!("toString"), jni_sig!("()Ljava/lang/String;"), &[])?.l()?;
                let text = env.cast_local::<JString>(text)?;
                text.try_to_string(env).map(Some)
            });
            match text {
                Some(None) => return None,
                Some(Some(text)) => Answer::Text(text),
                None => Answer::None,
            }
        }
    };
    *question = None;
    Some(answer)
}

/// Where new projects go.
pub fn projects() -> PathBuf {
    if may_read_files() {
        return Path::new(SHARED).join("AfterDayEditor");
    }
    let own = APP.get().and_then(|app| app.external_data_path().or(app.internal_data_path()));
    own.unwrap_or_default().join("Projects")
}

fn data_folder(app: &AndroidApp) -> anyhow::Result<PathBuf> {
    let data = app.internal_data_path().ok_or_else(|| anyhow::anyhow!("no folder for the program's data"))?;
    // Saves and settings go below the home folder.
    std::env::set_var("HOME", &data);
    std::env::set_var("TMPDIR", &data);
    Ok(data)
}

fn edit(app: &AndroidApp) -> anyhow::Result<Options> {
    std::env::set_current_dir(data_folder(app)?)?;
    Ok(Options { touch: true, ..Default::default() })
}

/// Puts the archive on the disk and lets it stand for the project folder.
fn unpack(app: &AndroidApp) -> anyhow::Result<Options> {
    let data = data_folder(app)?;
    let project = data.join("game");
    fs::create_dir_all(&project)?;
    let archive = data.join("game.pak");
    let mut packed = app
        .asset_manager()
        .open(c"game.pak")
        .ok_or_else(|| anyhow::anyhow!("the APK has no game.pak"))?;
    // Again at every start, so that an update of the APK is never missed.
    let unfinished = data.join("game.new");
    io::copy(&mut packed, &mut File::create(&unfinished)?)?;
    fs::rename(&unfinished, &archive)?;
    files::mount(&archive, Path::new(&project))?;
    Ok(Options {
        project: Some(project.canonicalize()?),
        play: true,
        ..Default::default()
    })
}

#[no_mangle]
fn android_main(app: AndroidApp) {
    android_logger::init_once(
        android_logger::Config::default()
            .with_max_level(log::LevelFilter::Info)
            .with_tag("AfterDay"),
    );
    std::panic::set_hook(Box::new(|panic| log::error!("{panic}")));
    let run = || -> anyhow::Result<()> {
        let _ = APP.set(app.clone());
        let is_game = app.asset_manager().open(c"game.pak").is_some();
        let options = if is_game { unpack(&app)? } else { edit(&app)? };
        let event_loop = EventLoop::builder().with_android_app(app.clone()).build()?;
        event_loop.set_control_flow(ControlFlow::Poll);
        let mut runner = AppRunner { app: None, gpu: None, options };
        event_loop.run_app(&mut runner)?;
        runner.finish();
        console::note("Ended.");
        Ok(())
    };
    let result = run();
    if let Err(error) = &result {
        log::error!("{error:#}");
    }
    // A second activity in the same process could not start the engine again.
    std::process::exit(i32::from(result.is_err()));
}
