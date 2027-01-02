//! The "Build" window: makes a game out of the open project with the scripts in `tools/`.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, Receiver, Sender};

use serde::{Deserialize, Serialize};

/// Lines of the log that are kept.
const LINES: usize = 2000;

#[derive(Clone, Copy, Default, PartialEq, Debug, Serialize, Deserialize)]
enum Platform {
    #[default]
    Windows,
    Linux,
    Web,
    Android,
}

impl Platform {
    const ALL: [Self; 4] = [Self::Windows, Self::Linux, Self::Web, Self::Android];

    fn name(self) -> &'static str {
        match self {
            Self::Windows => "Windows",
            Self::Linux => "Linux",
            Self::Web => "Web",
            Self::Android => "Android",
        }
    }

    fn about(self) -> &'static str {
        match self {
            Self::Windows => "A folder and a ZIP with the game's .exe",
            Self::Linux => "A folder and a ZIP with the game's program",
            Self::Web => "A page that runs in a browser with WebGPU",
            Self::Android => "An APK for 64-bit phones with Android 8 or newer",
        }
    }

    /// A program for Linux is only made on Linux.
    fn possible(self) -> bool {
        self != Self::Linux || cfg!(target_os = "linux")
    }
}

/// How long the compiler takes for how good a program.
#[derive(Clone, Copy, Default, PartialEq, Debug, Serialize, Deserialize)]
enum Optimise {
    #[default]
    Usual,
    Faster,
    Smaller,
}

impl Optimise {
    fn name(self) -> &'static str {
        match self {
            Self::Usual => "Usual",
            Self::Faster => "Faster game",
            Self::Smaller => "Smaller program",
        }
    }

    /// What cargo is told. The two others take much longer to build.
    fn settings(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Self::Usual => &[],
            Self::Faster => &[("CARGO_PROFILE_RELEASE_LTO", "fat"), ("CARGO_PROFILE_RELEASE_CODEGEN_UNITS", "1")],
            Self::Smaller => &[
                ("CARGO_PROFILE_RELEASE_LTO", "fat"),
                ("CARGO_PROFILE_RELEASE_CODEGEN_UNITS", "1"),
                ("CARGO_PROFILE_RELEASE_OPT_LEVEL", "s"),
            ],
        }
    }
}

/// What is kept for the project, in `.build.json`, which no game gets.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Options {
    platforms: Vec<Platform>,
    /// With statistics and the tools of testers.
    debug: bool,
    /// Empty for the usual place next to the project. Each platform gets a folder in it.
    out: String,
    /// Empty for the name of the project's folder.
    name: String,
    version: String,
    optimise: Optimise,
    zip: bool,
    /// Start the game for Linux when it is built.
    run: bool,
    server: String,
    locked: bool,
    keystore: String,
    /// Never written down.
    #[serde(skip)]
    password: String,
}

impl Default for Options {
    fn default() -> Self {
        let platforms = vec![if cfg!(target_os = "linux") { Platform::Linux } else { Platform::Windows }];
        let empty = String::new;
        Self {
            platforms,
            debug: false,
            out: empty(),
            name: empty(),
            version: empty(),
            optimise: Optimise::Usual,
            zip: true,
            run: false,
            server: empty(),
            locked: false,
            keystore: empty(),
            password: empty(),
        }
    }
}

fn folder_name(project: &Path) -> String {
    project.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

impl Options {
    fn file(project: &Path) -> PathBuf {
        project.join(".build.json")
    }

    fn load(project: &Path) -> Self {
        let text = std::fs::read_to_string(Self::file(project)).unwrap_or_default();
        serde_json::from_str(&text).unwrap_or_default()
    }

    fn base(&self, project: &Path) -> PathBuf {
        if !self.out.trim().is_empty() {
            return PathBuf::from(self.out.trim());
        }
        project.with_file_name(format!("{}_build", folder_name(project)))
    }

    fn out(&self, project: &Path, platform: Platform) -> PathBuf {
        self.base(project).join(platform.name().to_lowercase())
    }

    /// The name of the game, as files are called.
    fn title(&self, project: &Path) -> String {
        match self.name.trim() {
            "" => folder_name(project),
            name => name.to_string(),
        }
    }

    /// The script and what it is told.
    fn arguments(&self, project: &Path, platform: Platform) -> Vec<String> {
        let project_text = project.to_string_lossy().into_owned();
        let out = self.out(project, platform);
        let mut arguments = match platform {
            Platform::Windows | Platform::Linux => {
                vec!["tools/package.py".into(), project_text, out.to_string_lossy().into_owned()]
            }
            Platform::Web => vec!["tools/web/build.py".into(), project_text, out.to_string_lossy().into_owned()],
            Platform::Android => {
                let end = if self.debug { "-Debug" } else { "" };
                let apk = out.join(format!("{}{end}.apk", self.title(project))).to_string_lossy().into_owned();
                vec!["tools/android/build.py".into(), project_text, apk]
            }
        };
        if platform == Platform::Linux {
            arguments.push("--linux".into());
        }
        if platform == Platform::Web && !self.server.trim().is_empty() {
            arguments.extend(["--server".into(), self.server.trim().into()]);
            if self.locked {
                arguments.push("--locked".into());
            }
        }
        if self.debug {
            arguments.push("--debug".into());
        }
        arguments
    }

    /// What the scripts are told besides their arguments.
    fn environment(&self, platform: Platform) -> Vec<(&'static str, String)> {
        let mut told: Vec<(&'static str, String)> =
            self.optimise.settings().iter().map(|(name, value)| (*name, value.to_string())).collect();
        let mut tell = |name, value: &str| {
            if !value.trim().is_empty() {
                told.push((name, value.trim().to_string()));
            }
        };
        tell("BUILD_NAME", &self.name);
        tell("GAME_VERSION", &self.version);
        if !self.zip {
            tell("BUILD_NO_ZIP", "1");
        }
        if platform == Platform::Android && !self.keystore.trim().is_empty() {
            tell("ANDROID_KEYSTORE", &self.keystore);
            told.push(("ANDROID_KEYSTORE_PASSWORD", self.password.clone()));
        }
        told
    }

    /// What this computer or the project still needs for the chosen platforms.
    fn missing(&self, project: &Path) -> Vec<String> {
        let mut missing: Vec<String> = Vec::new();
        let mut need = |there: bool, what: &str| {
            if !there && !missing.iter().any(|known| known == what) {
                missing.push(what.to_string());
            }
        };
        need(!self.platforms.is_empty(), "a platform");
        need(project.join("afterday.project").is_file(), "an open project");
        need(found(python()), "Python");
        let title = self.title(project);
        need(!title.starts_with('.') && !title.contains(['/', '\\', ':']), "a name without / \\ : or a dot first");
        need(!self.base(project).starts_with(project), "an output folder outside of the project");
        let version = self.version.trim();
        let numbers = version.split('.').filter(|part| part.parse::<u16>().is_ok()).count();
        need(version.is_empty() || (numbers == 3 && version.split('.').count() == 3), "a version such as 1.0.0");
        let icon = project.join("icon.png").is_file();
        for &platform in &self.platforms {
            match platform {
                Platform::Windows if !cfg!(windows) => {
                    need(found("x86_64-w64-mingw32-gcc") || found("x86_64-w64-mingw32-gcc-posix"), "MinGW (x86_64-w64-mingw32-gcc)");
                }
                Platform::Windows => {}
                Platform::Linux => need(cfg!(target_os = "linux"), "Linux, to build for Linux"),
                Platform::Web => {
                    need(icon, "icon.png in the project");
                    need(found("wasm-bindgen"), "wasm-bindgen (cargo install wasm-bindgen-cli)");
                    need(found(&variable("CLANG", "clang-20")), "clang 20 (or set CLANG)");
                    need(found(&variable("LLVM_AR", "llvm-ar-20")), "llvm-ar 20 (or set LLVM_AR)");
                    need(Path::new(&variable("WASI_INCLUDE", "/usr/include/wasm32-wasi")).is_dir(), "wasi-libc (or set WASI_INCLUDE)");
                }
                Platform::Android => {
                    need(icon, "icon.png in the project");
                    need(std::env::var_os("ANDROID_HOME").is_some(), "the Android SDK (ANDROID_HOME)");
                    need(found("java"), "Java (JDK)");
                    let own = self.keystore.trim();
                    need(own.is_empty() || Path::new(own).is_file(), "the file of the keystore");
                    need(own.is_empty() || !self.password.is_empty(), "the password of the keystore");
                }
            }
        }
        missing
    }
}

/// Makes the picture the project's icon.
fn use_icon(project: &Path, picture: &str) -> Result<(), String> {
    let found = image::open(picture.trim()).map_err(|error| error.to_string())?;
    if found.width() != found.height() {
        return Err(format!("The picture is {} x {}, an icon is square", found.width(), found.height()));
    }
    found.save(project.join("icon.png")).map_err(|error| error.to_string())
}

/// What building leaves in the engine's folder to be quicker the next time. Only folders: the
/// files beside them are keys, which must stay.
fn cache(engine: &Path) -> Vec<PathBuf> {
    ["game", "web", "android"]
        .iter()
        .filter_map(|name| std::fs::read_dir(engine.join("target").join(name)).ok())
        .flatten()
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.path())
        .collect()
}

fn size(folder: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(folder) else { return 0 };
    entries
        .flatten()
        .map(|entry| match entry.metadata() {
            Ok(about) if about.is_dir() => size(&entry.path()),
            Ok(about) => about.len(),
            Err(_) => 0,
        })
        .sum()
}

fn python() -> &'static str {
    if cfg!(windows) { "python" } else { "python3" }
}

fn variable(name: &str, usual: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| usual.to_string())
}

/// Whether a program can be started by this name or path.
fn found(program: &str) -> bool {
    if program.contains(['/', '\\']) {
        return Path::new(program).is_file();
    }
    let paths = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&paths).any(|folder| folder.join(program).is_file() || folder.join(format!("{program}.exe")).is_file())
}

/// The code of the engine, which the scripts build the game from: a folder above the editor, or
/// above where it was started. It is looked for, not written into the program, whose games would
/// carry the path of this computer with them.
fn engine() -> Option<PathBuf> {
    let starts = [std::env::current_exe().ok(), std::env::current_dir().ok()];
    let mut folders = starts.iter().flatten().flat_map(|start| start.ancestors());
    folders.find(|folder| folder.join("tools/package.py").is_file()).map(Path::to_path_buf)
}

struct Job {
    child: Child,
    lines: Receiver<String>,
    out: PathBuf,
}

impl Job {
    fn start(options: &Options, platform: Platform, engine: &Path, project: &Path) -> std::io::Result<Self> {
        let mut command = Command::new(python());
        command
            .current_dir(engine)
            .arg("-u")
            .args(options.arguments(project, platform))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command.envs(options.environment(platform));
        // A group of its own, so that "Cancel" also stops the compilers below the script.
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        let out = options.out(project, platform);
        std::fs::create_dir_all(&out)?;
        let mut child = command.spawn()?;
        let (tx, lines) = channel();
        follow(child.stdout.take(), tx.clone());
        follow(child.stderr.take(), tx);
        Ok(Self { child, lines, out })
    }

    fn stop(&mut self) {
        let id = self.child.id().to_string();
        let mut kill = if cfg!(windows) {
            let mut kill = Command::new("taskkill");
            kill.args(["/T", "/F", "/PID", &id]);
            kill
        } else {
            let mut kill = Command::new("kill");
            kill.args(["-TERM", "--", &format!("-{id}")]);
            kill
        };
        let _ = kill.status();
        let _ = self.child.wait();
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        if matches!(self.child.try_wait(), Ok(None)) {
            self.stop();
        }
    }
}

fn follow(from: Option<impl Read + Send + 'static>, to: Sender<String>) {
    let Some(from) = from else { return };
    std::thread::spawn(move || {
        for line in BufReader::new(from).split(b'\n').map_while(Result::ok) {
            if to.send(String::from_utf8_lossy(&line).trim_end().to_string()).is_err() {
                break;
            }
        }
    });
}

#[derive(Default)]
pub struct Builder {
    pub open: bool,
    options: Options,
    /// Whose options these are, and how they are on the disk.
    project: PathBuf,
    saved: Options,
    job: Option<(Platform, Job)>,
    /// The platforms still to be built.
    queue: VecDeque<Platform>,
    log: Vec<String>,
    /// How each build ended, and where it is.
    done: Vec<(Platform, bool, PathBuf)>,
    /// Starts at the next look, after the scene was saved.
    waiting: bool,
    picture: String,
    /// What is to be told about the icon.
    icon_note: String,
    measuring: Option<Receiver<u64>>,
    cached: Option<u64>,
}

impl Builder {
    /// Draws the window. True when the scene is to be saved, which the build then waits for.
    pub fn draw(&mut self, ctx: &egui::Context, project: &Path) -> bool {
        // Another project is not built with the options of this one, nor while one is built.
        if project != self.project && self.job.is_none() {
            self.project = project.to_path_buf();
            self.options = Options::load(project);
            self.saved = self.options.clone();
            self.done.clear();
        }
        if std::mem::take(&mut self.waiting) {
            self.log.clear();
            self.done.clear();
            self.queue = self.options.platforms.iter().copied().filter(|platform| platform.possible()).collect();
            self.next();
        }
        self.follow();
        if !self.open {
            return false;
        }
        let mut open = true;
        let mut save = false;
        egui::Window::new("Build")
            .open(&mut open)
            .default_pos([280.0, 90.0])
            .default_size([540.0, 620.0])
            .resizable(true)
            .show(ctx, |ui| save = self.content(ui));
        self.open = open;
        self.keep();
        save
    }

    fn keep(&mut self) {
        if self.options != self.saved && self.project.join("afterday.project").is_file() {
            self.saved = self.options.clone();
            let text = serde_json::to_string_pretty(&self.options).unwrap_or_default();
            if let Err(error) = std::fs::write(Options::file(&self.project), text) {
                self.log.push(format!("The build settings were not saved: {error}"));
            }
        }
    }

    fn content(&mut self, ui: &mut egui::Ui) -> bool {
        let building = self.job.is_some() || self.waiting;
        let room = if self.log.is_empty() { ui.available_height() - 60.0 } else { ui.available_height() * 0.55 };
        egui::ScrollArea::vertical().id_salt("build_settings").max_height(room).show(ui, |ui| {
            ui.add_enabled_ui(!building, |ui| self.settings(ui));
        });
        ui.separator();

        let mut save = false;
        let engine = engine();
        let missing = self.options.missing(&self.project);
        if engine.is_none() {
            ui.colored_label(ui.visuals().error_fg_color, "Building needs the code of the engine, which is not here.");
        }
        if !missing.is_empty() {
            ui.colored_label(ui.visuals().warn_fg_color, format!("Missing: {}", missing.join(", ")));
        }
        ui.horizontal_wrapped(|ui| {
            if building {
                ui.spinner();
                let now = self.job.as_ref().map_or("", |(platform, _)| platform.name());
                ui.label(format!("Building {now}… the first time takes several minutes."));
                if ui.button("Cancel").clicked() {
                    self.job = None;
                    self.queue.clear();
                    self.waiting = false;
                    self.log.push("Cancelled.".into());
                }
                return;
            }
            let ready = engine.is_some() && missing.is_empty();
            if ui.add_enabled(ready, egui::Button::new("Build")).on_hover_text("Saves the scene first").clicked() {
                self.waiting = true;
                save = true;
            }
            for (platform, worked, out) in &self.done {
                if *worked {
                    ui.label(format!("{}: done", platform.name()));
                } else {
                    ui.colored_label(ui.visuals().error_fg_color, format!("{}: failed", platform.name()));
                }
                if ui.button("Open folder").clicked() {
                    open_folder(out);
                }
            }
        });
        if !self.log.is_empty() {
            ui.separator();
            let height = ui.text_style_height(&egui::TextStyle::Monospace);
            egui::ScrollArea::both().id_salt("build_log").auto_shrink(false).stick_to_bottom(true).show_rows(ui, height, self.log.len(), |ui, rows| {
                for line in &self.log[rows] {
                    ui.add(egui::Label::new(egui::RichText::new(line).monospace()).extend());
                }
            });
        }
        save
    }

    fn settings(&mut self, ui: &mut egui::Ui) {
        let project = self.project.clone();
        let options = &mut self.options;

        ui.strong("Platforms");
        for platform in Platform::ALL.into_iter().filter(|platform| platform.possible()) {
            let mut chosen = options.platforms.contains(&platform);
            ui.horizontal(|ui| {
                if ui.checkbox(&mut chosen, platform.name()).changed() {
                    options.platforms.retain(|other| *other != platform);
                    if chosen {
                        options.platforms.push(platform);
                    }
                }
                ui.weak(platform.about());
            });
        }

        ui.add_space(6.0);
        ui.strong("Game");
        egui::Grid::new("build_game").num_columns(2).show(ui, |ui| {
            ui.label("Name");
            ui.add(egui::TextEdit::singleline(&mut options.name).hint_text(folder_name(&project)));
            ui.end_row();
            ui.label("Version");
            ui.add(egui::TextEdit::singleline(&mut options.version).hint_text("1.0.0"));
            ui.end_row();
            ui.label("Icon");
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.picture).hint_text("path of a square picture"));
                if ui.add_enabled(!self.picture.trim().is_empty(), egui::Button::new("Use")).clicked() {
                    self.icon_note = match use_icon(&project, &self.picture) {
                        Ok(()) => "The icon is set".into(),
                        Err(why) => why,
                    };
                }
            });
            ui.end_row();
        });
        let has = if project.join("icon.png").is_file() { "The project has icon.png." } else { "The project has no icon.png." };
        ui.weak(if self.icon_note.is_empty() { has } else { &self.icon_note });

        ui.add_space(6.0);
        ui.strong("Program");
        ui.checkbox(&mut options.debug, "Version for testers (statistics and tools)");
        ui.horizontal(|ui| {
            ui.label("Optimise");
            for choice in [Optimise::Usual, Optimise::Faster, Optimise::Smaller] {
                ui.selectable_value(&mut options.optimise, choice, choice.name());
            }
        });
        if options.optimise != Optimise::Usual {
            ui.weak("The build takes much longer and everything is compiled anew.");
        }

        ui.add_space(6.0);
        ui.strong("Output");
        ui.horizontal(|ui| {
            ui.label("Into");
            let usual = Options { name: options.name.clone(), ..Options::default() }.base(&project);
            let hint = usual.to_string_lossy().into_owned();
            ui.add(egui::TextEdit::singleline(&mut options.out).hint_text(hint).desired_width(f32::INFINITY));
        });
        let chosen = |platform| options.platforms.contains(&platform);
        let (desktop, linux) = (chosen(Platform::Windows) || chosen(Platform::Linux), chosen(Platform::Linux));
        let (web, android) = (chosen(Platform::Web), chosen(Platform::Android));
        if desktop {
            ui.checkbox(&mut options.zip, "Also pack into a ZIP (Windows, Linux)");
        }
        if linux {
            ui.checkbox(&mut options.run, "Start the game when it is built (Linux)");
        }

        if web {
            ui.add_space(6.0);
            ui.strong("Web");
            ui.horizontal(|ui| {
                ui.label("Server");
                ui.add(egui::TextEdit::singleline(&mut options.server).hint_text("https://… (not needed)"));
            });
            ui.add_enabled(
                !options.server.trim().is_empty(),
                egui::Checkbox::new(&mut options.locked, "Lock the content, the server gives the key"),
            );
        }
        if android {
            ui.add_space(6.0);
            ui.strong("Android signing");
            egui::Grid::new("build_android").num_columns(2).show(ui, |ui| {
                ui.label("Keystore");
                ui.add(egui::TextEdit::singleline(&mut options.keystore).hint_text("empty: a test key"));
                ui.end_row();
                ui.label("Password");
                ui.add(egui::TextEdit::singleline(&mut options.password).password(true));
                ui.end_row();
            });
            ui.weak("The password is not saved.");
        }

        ui.add_space(6.0);
        self.disk(ui);
    }

    fn disk(&mut self, ui: &mut egui::Ui) {
        let Some(engine) = engine() else { return };
        if let Some(Ok(bytes)) = self.measuring.as_ref().map(Receiver::try_recv) {
            self.cached = Some(bytes);
            self.measuring = None;
        }
        if self.cached.is_none() && self.measuring.is_none() {
            let (tx, rx) = channel();
            let folders = cache(&engine);
            std::thread::spawn(move || tx.send(folders.iter().map(|folder| size(folder)).sum::<u64>()));
            self.measuring = Some(rx);
        }
        ui.horizontal(|ui| {
            let Some(bytes) = self.cached else {
                ui.weak("Measuring what builds have left…");
                return;
            };
            ui.label(format!("Kept from earlier builds: {:.1} GB", bytes as f64 / 1e9));
            let delete = ui.add_enabled(bytes > 0, egui::Button::new("Delete"));
            if delete.on_hover_text("Frees the room; the next build takes longer. Games and keys stay.").clicked() {
                for folder in cache(&engine) {
                    if let Err(error) = std::fs::remove_dir_all(&folder) {
                        self.log.push(format!("{}: {error}", folder.display()));
                    }
                }
                self.cached = None;
            }
        });
    }

    /// Starts the next platform of the queue.
    fn next(&mut self) {
        let Some(engine) = engine() else { return };
        while let Some(platform) = self.queue.pop_front() {
            self.log.push(format!("=== {} ===", platform.name()));
            match Job::start(&self.options, platform, &engine, &self.project) {
                Ok(job) => {
                    self.job = Some((platform, job));
                    return;
                }
                Err(error) => {
                    self.log.push(format!("Could not start: {error}"));
                    self.done.push((platform, false, self.options.out(&self.project, platform)));
                }
            }
        }
    }

    fn follow(&mut self) {
        let Some((platform, job)) = &mut self.job else { return };
        let platform = *platform;
        // Asked before reading, so that no line is left behind.
        let ended = job.child.try_wait();
        self.log.extend(job.lines.try_iter());
        if let Ok(Some(status)) = ended {
            // The last lines may still be on their way.
            while let Ok(line) = job.lines.recv_timeout(std::time::Duration::from_millis(200)) {
                self.log.push(line);
            }
            let out = job.out.clone();
            if status.success() && platform == Platform::Linux && self.options.run {
                self.run(&out);
            }
            self.done.push((platform, status.success(), out));
            self.job = None;
            self.cached = None;
            self.open = true;
            self.next();
        }
        if self.log.len() > LINES {
            self.log.drain(..self.log.len() - LINES);
        }
    }

    fn run(&mut self, out: &Path) {
        let end = if self.options.debug { "-Debug" } else { "" };
        let name = format!("{}{end}", self.options.title(&self.project));
        let folder = out.join(&name);
        match Command::new(folder.join(&name)).current_dir(&folder).stdin(Stdio::null()).spawn() {
            Ok(mut child) => {
                std::thread::spawn(move || child.wait());
            }
            Err(error) => self.log.push(format!("Could not start the game: {error}")),
        }
    }
}

fn open_folder(folder: &Path) {
    let program = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    if let Ok(mut child) = Command::new(program).arg(folder).spawn() {
        std::thread::spawn(move || child.wait());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_options_become_the_arguments_of_the_scripts() {
        let project = Path::new("/games/Fox");
        let mut options = Options { debug: true, ..Options::default() };
        assert_eq!(options.arguments(project, Platform::Linux), ["tools/package.py", "/games/Fox", "/games/Fox_build/linux", "--linux", "--debug"]);
        options = Options { out: "/out".into(), name: "Lis".into(), ..Options::default() };
        assert_eq!(options.arguments(project, Platform::Android), ["tools/android/build.py", "/games/Fox", "/out/android/Lis.apk"]);
        options = Options { server: "https://a.b".into(), locked: true, ..Options::default() };
        assert_eq!(options.arguments(project, Platform::Web)[3..], ["--server", "https://a.b", "--locked"]);
    }

    #[test]
    fn the_rest_is_told_by_variables() {
        let options = Options { zip: false, optimise: Optimise::Faster, keystore: "/k".into(), password: "p".into(), ..Options::default() };
        let told = options.environment(Platform::Linux);
        assert!(told.contains(&("BUILD_NO_ZIP", "1".into())) && told.contains(&("CARGO_PROFILE_RELEASE_LTO", "fat".into())));
        assert!(told.iter().all(|(name, _)| !name.starts_with("ANDROID")));
        assert!(options.environment(Platform::Android).contains(&("ANDROID_KEYSTORE_PASSWORD", "p".into())));
        assert!(!serde_json::to_string(&options).unwrap().contains("password"));
    }

    #[test]
    fn what_would_go_wrong_is_said_before() {
        let options = Options { out: "/games/Fox/out".into(), name: "../x".into(), version: "1.0".into(), ..Options::default() };
        let missing = options.missing(Path::new("/games/Fox")).join(", ");
        assert!(missing.contains("outside") && missing.contains("a name") && missing.contains("a version"));
    }
}
