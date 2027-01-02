//! The game's own flat screens: menu, waiting room, settings, text over the level.
//!
//! One Lua script draws all of them. The engine calls its `Draw(dt)` every frame. The table
//! `Screen` draws and tells about mouse and keyboard, `Game` tells what is going on in the game
//! and carries out what the player chose.

use crate::sweep::Sweeper;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::SystemTime;

use ad_core::{files, EngineLog};
use mlua::{Function, Lua, Table};

/// Scripts draw on a field of this size. All of it is always visible; wider or higher windows
/// also show what the script draws around it.
pub const WIDTH: f32 = 1600.0;
pub const HEIGHT: f32 = 900.0;

pub type Rgba = [u8; 4];

#[derive(Debug, Clone, PartialEq)]
pub enum Draw {
    Rect {
        position: [f32; 2],
        size: [f32; 2],
        color: Rgba,
    },
    Circle {
        center: [f32; 2],
        radius: f32,
        color: Rgba,
    },
    RoundRect {
        position: [f32; 2],
        size: [f32; 2],
        radius: f32,
        color: Rgba,
    },
    Image {
        path: String,
        position: [f32; 2],
        size: [f32; 2],
        color: Rgba,
        angle: f32,
        /// Cut to the disc that fits in it.
        round: bool,
        /// The part of the picture that is shown: left, top, right, bottom from 0 to 1.
        part: [f32; 4],
    },
    ClipStart {
        position: [f32; 2],
        size: [f32; 2],
    },
    ClipEnd,
    Line {
        from: [f32; 2],
        to: [f32; 2],
        width: f32,
        color: Rgba,
    },
    Polygon {
        points: Vec<[f32; 2]>,
        color: Rgba,
    },
    Shape(Shape),
    Text(Text),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Shape {
    pub outline: Outline,
    pub color: Rgba,
    /// Line width in the path's own units. `None` fills the shape instead.
    pub stroke: Option<f32>,
    /// Only what lies inside this outline is drawn.
    pub clip: Option<Outline>,
    /// Degrees by which everything is turned around `pivot`.
    pub angle: f32,
    pub pivot: [f32; 2],
}

/// SVG path data and where it goes on the screen.
#[derive(Debug, Clone, PartialEq)]
pub struct Outline {
    pub path: Arc<str>,
    pub position: [f32; 2],
    pub scale: [f32; 2],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Text {
    pub text: String,
    /// Point on the baseline where the text starts, has its middle or ends.
    pub position: [f32; 2],
    pub size: f32,
    pub color: Rgba,
    /// File name of a project font without its ending. Empty for the engine's font.
    pub font: String,
    pub align: Align,
    /// Extra space between letters.
    pub spacing: f32,
    /// Rotation around `position` in degrees.
    pub angle: f32,
    /// Optional hard drop shadow offset and color.
    pub shadow: Option<([f32; 2], Rgba)>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ScreenInput {
    /// Left, top, right and bottom edge of the window in script units.
    pub edges: [f32; 4],
    pub mouse: [f32; 2],
    pub mouse_down: bool,
    /// The mouse button went down in this frame.
    pub clicked: bool,
    pub mouse_right: bool,
    pub right_clicked: bool,
    pub scroll_y: f32,
    /// How far the mouse went since the last frame, in script units, while `Screen.grab_mouse` holds it.
    pub motion: [f32; 2],
    /// Keys that went down in this frame, such as `ENTER`, `ESCAPE` or `UP`.
    pub pressed: Vec<String>,
    pub typed: String,
    /// All keys that are down.
    pub held: Vec<String>,
    /// While a thumb holds the stick: how far it is pushed (at most 1, down is positive), and where
    /// its middle lies.
    pub stick: Option<([f32; 2], [f32; 2])>,
}

/// What a game shows on a phone in place of a keyboard, in script units.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum TouchControls {
    #[default]
    None,
    /// The stick and the buttons of the engine.
    Plain,
    /// The script draws its own.
    Own {
        /// Key, middle and radius.
        buttons: Vec<(String, [f32; 2], f32)>,
        /// Left, top, right and bottom of where a thumb may put the stick, and its radius.
        stick: Option<([f32; 4], f32)>,
    },
}

/// A game the player can go on with.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SaveInfo {
    pub id: String,
    pub name: String,
    /// When it was last played, in seconds since 1970.
    pub changed: u64,
    /// What the level's scripts kept with `Save`, without long texts.
    pub values: BTreeMap<String, ad_world::SharedValue>,
}

/// What the script can know about the game.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GameInfo {
    /// `menu`, `joining`, `room` or `playing`.
    pub state: &'static str,
    /// Why the last room could not be entered or was closed.
    pub problem: Option<&'static str>,
    pub paused: bool,
    /// False if rooms can only be opened on this computer.
    pub online: bool,
    pub code: Option<String>,
    pub is_host: bool,
    /// Seat and name of everybody in the room.
    pub players: Vec<(usize, String)>,
    pub seats: usize,
    pub seat: usize,
    /// Text the level's scripts show to this player.
    pub hud: Vec<String>,
    /// Values from `Engine.show` in the level's scripts.
    pub shown: std::collections::BTreeMap<String, ad_world::SharedValue>,
    /// 0 to 1.
    pub volume: f32,
    /// Kept games, the one played last first.
    pub saves: Arc<Vec<SaveInfo>>,
    /// The id of the one that is played, for the host.
    pub save: Option<String>,
    /// 1 is the speed the level was made with.
    pub mouse_speed: f32,
    /// Whether the microphone may be used, for the voice chat and for the level.
    pub microphone: bool,
    /// Loudness of the other players' voices, 1 is as they come.
    pub voice_volume: f32,
    pub fullscreen: bool,
    /// Frames per second of the last picture, smoothed.
    pub fps: f32,
    pub frame_ms: f32,
    pub vsync: bool,
    /// 0 means as fast as the screen or the computer allows.
    pub fps_limit: u32,
    /// `low`, `medium`, `high` or `ultra`.
    pub quality: String,
    pub bloom: bool,
    pub ssao: bool,
    pub taa: bool,
}

/// What the player chose.
#[derive(Debug, Clone, PartialEq)]
pub enum Wish {
    /// The id of the kept game to go on with.
    PlayAlone(Option<String>),
    /// `save` is the id of the kept game to go on with.
    Host { name: String, save: Option<String> },
    CreateSave { id: String, name: String },
    DeleteSave(String),
    Join { code: String, name: String },
    Start,
    Leave,
    Pause(bool),
    Quit,
    Copy(String),
    Volume(f32),
    MouseSpeed(f32),
    Microphone(bool),
    VoiceVolume(f32),
    Fullscreen(bool),
    Vsync(bool),
    FpsLimit(u32),
    Quality(String),
    Bloom(bool),
    Ssao(bool),
    Taa(bool),
    SmoothEdges(bool),
    Exposure(f32),
    SfxVolume(f32),
    MusicVolume(f32),
    Save { key: String, value: String },
    Event { name: String, value: String },
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Frame {
    pub draws: Vec<Draw>,
    pub wishes: Vec<Wish>,
    /// Sound files to play once, how loud and how fast.
    pub sounds: Vec<(String, f32, f32)>,
    /// Files that loop as long as frames name them: path, volume, pitch.
    pub loops: Vec<(String, f32, f32)>,
    /// The file to loop in the background. It fades out when a frame does not name it.
    pub music: Option<(String, f32)>,
    /// The mouse is over something that can be clicked.
    pub hand: bool,
    /// No mouse pointer in this frame.
    pub hide_cursor: bool,
    /// The mouse stays where it is and only tells how it was moved.
    pub grab_mouse: bool,
    /// The player is being moved, so a phone shows its stick and buttons.
    pub touch_controls: TouchControls,
}

/// Width of a text: text, size and font as in [`Text`].
pub type Measure = Box<dyn Fn(&str, f32, &str) -> f32 + Send>;

struct State {
    frame: Frame,
    input: ScreenInput,
    saved: BTreeMap<String, String>,
    measure: Measure,
    log: EngineLog,
    project_root: PathBuf,
}

#[derive(Clone)]
struct Shared(Arc<Mutex<State>>);

impl Shared {
    fn lock(&self) -> mlua::Result<MutexGuard<'_, State>> {
        self.0
            .lock()
            .map_err(|_| mlua::Error::runtime("the screen state is broken"))
    }

    fn draw(&self, draw: Draw) -> mlua::Result<()> {
        self.lock()?.frame.draws.push(draw);
        Ok(())
    }

    fn wish(&self, wish: Wish) -> mlua::Result<()> {
        self.lock()?.frame.wishes.push(wish);
        Ok(())
    }
}

/// What a script drew before and wants to see again.
struct Kept(Vec<Draw>);
impl mlua::UserData for Kept {}

pub struct GameScreen {
    lua: Lua,
    sweeper: Sweeper,
    shared: Shared,
    file: PathBuf,
    /// The file's time when it was last read.
    read: Option<SystemTime>,
    script: Option<Table>,
    error: Option<String>,
    /// Draw crossed the instruction limit. Quiet until the file changes.
    halted: bool,
    time: f32,
    /// The last answer of `DebugTools`.
    #[cfg(feature = "debug_tools")]
    tools: Option<Table>,
    /// What a tester did with them, for the next frame.
    #[cfg(feature = "debug_tools")]
    used: Vec<(usize, f32)>,
}

/// Something the game lets its testers do. `DebugTools()` of the script gives a list of
/// `{ section, label, run = function(value) }`: a button, or with `on` a switch, with `value`,
/// `from` and `to` a slider, and with `text` only something to read.
#[cfg(feature = "debug_tools")]
#[derive(Clone, Debug, PartialEq)]
pub struct Tool {
    pub section: String,
    pub label: String,
    pub kind: ToolKind,
}

#[cfg(feature = "debug_tools")]
#[derive(Clone, Debug, PartialEq)]
pub enum ToolKind {
    Button,
    Text(String),
    Switch(bool),
    Slider { value: f32, from: f32, to: f32 },
}

#[cfg(feature = "debug_tools")]
impl GameScreen {
    /// Asks the script what it offers now.
    pub fn tools(&mut self, log: &mut EngineLog) -> Vec<Tool> {
        self.read_tools().unwrap_or_else(|error| {
            log.error("Debug", error.to_string());
            Vec::new()
        })
    }

    fn read_tools(&mut self) -> mlua::Result<Vec<Tool>> {
        self.tools = None;
        if self.halted {
            return Err(mlua::Error::runtime(crate::fuel::STOPPED));
        }
        let ask = {
            let Some(script) = &self.script else { return Ok(Vec::new()) };
            script.get::<Option<Function>>("DebugTools")?
        };
        let Some(ask) = ask else { return Ok(Vec::new()) };
        crate::fuel::refill(&self.lua);
        let list: Table = self.leave(ask.call(()))?;
        let mut tools = Vec::new();
        for entry in list.sequence_values::<Table>() {
            let entry = entry?;
            let kind = if let Some(text) = entry.get::<Option<String>>("text")? {
                ToolKind::Text(text)
            } else if let Some(on) = entry.get::<Option<bool>>("on")? {
                ToolKind::Switch(on)
            } else if let Some(value) = entry.get::<Option<f32>>("value")? {
                ToolKind::Slider { value, from: entry.get("from")?, to: entry.get("to")? }
            } else {
                ToolKind::Button
            };
            tools.push(Tool { section: entry.get("section")?, label: entry.get("label")?, kind });
        }
        self.tools = Some(list);
        Ok(tools)
    }

    /// The tester pressed the tool with this place in the last list, or moved it to `value`.
    pub fn use_tool(&mut self, index: usize, value: f32) {
        self.used.push((index, value));
    }

    /// Part of a frame, so that the tools may do all that a script may.
    fn run_used(&mut self, log: &mut EngineLog) {
        if self.halted {
            self.used.clear();
            return;
        }
        let Some(list) = self.tools.clone() else { return };
        for (index, value) in std::mem::take(&mut self.used) {
            crate::fuel::refill(&self.lua);
            let outcome = list.get::<Table>(index + 1).and_then(|entry| {
                let run: Function = entry.get("run")?;
                match entry.get::<Option<bool>>("on")? {
                    Some(_) => run.call::<()>(value > 0.5),
                    None => run.call::<()>(value),
                }
            });
            if let Err(error) = self.leave(outcome) {
                log.error("Debug", error.to_string());
            }
            if self.halted {
                break;
            }
        }
    }

    /// Bytes that the scripts of the screens hold.
    pub fn memory(&self) -> usize {
        self.lua.used_memory()
    }
}

impl GameScreen {
    /// `saved` is what the script kept with `Game.save` in earlier runs of the game.
    pub fn new(
        file: &Path,
        saved: BTreeMap<String, String>,
        measure: Measure,
    ) -> anyhow::Result<Self> {
        let project_root = file.parent().unwrap_or(Path::new(".")).to_path_buf();
        let shared = Shared(Arc::new(Mutex::new(State {
            frame: Frame::default(),
            input: ScreenInput::default(),
            saved,
            measure,
            log: EngineLog::default(),
            project_root,
        })));
        let lua = Lua::new();
        crate::fuel::install(&lua)?;
        register(&lua, &shared)?;
        crate::net::install(&lua, &crate::NetHub::default())?;
        Ok(Self {
            sweeper: Sweeper::new(&lua),
            lua,
            shared,
            file: file.to_path_buf(),
            read: None,
            script: None,
            error: None,
            halted: false,
            time: 0.0,
            #[cfg(feature = "debug_tools")]
            tools: None,
            #[cfg(feature = "debug_tools")]
            used: Vec::new(),
        })
    }

    /// Lets the screens share connections and stored values with the level's scripts.
    pub fn use_net(&mut self, hub: &crate::NetHub) -> anyhow::Result<()> {
        crate::net::install(&self.lua, hub)?;
        Ok(())
    }

    /// Lets the script look at the level with `Screen.ray`.
    pub fn use_eyes(&mut self, eyes: crate::WorldEyes) -> anyhow::Result<()> {
        // Screen.ray(from x, y, z, to x, y, z, ground) -> hit x, y, z and the normal x, y, z, or nil.
        // With `ground` only the landscape is met.
        let ray = self.lua.create_function(
            move |_, (ax, ay, az, bx, by, bz, ground): (f32, f32, f32, f32, f32, f32, Option<bool>)| {
                let hit = eyes.ray(
                    ad_core::Vec3::new(ax, ay, az),
                    ad_core::Vec3::new(bx, by, bz),
                    ground.unwrap_or(false),
                );
                Ok(mlua::Variadic::from_iter(hit.into_iter().flat_map(|(p, n)| {
                    [p.x, p.y, p.z, n.x, n.y, n.z]
                })))
            },
        )?;
        self.lua.globals().get::<Table>("Screen")?.set("ray", ray)?;
        Ok(())
    }

    /// Calls the script's `Hiding()` when the player goes to another app. The system may end the
    /// game there without a word, so what must not be lost is kept now.
    pub fn hiding(&mut self, log: &mut EngineLog) {
        if let Err(error) = self.call_named("Hiding") {
            log.error("Menu", error.to_string());
        }
    }

    /// Calls the script's `Closing()` before the game ends.
    pub fn closing(&mut self, log: &mut EngineLog) {
        if let Err(error) = self.call_named("Closing") {
            log.error("Menu", error.to_string());
        }
        if let Ok(mut state) = self.shared.lock() {
            state.frame = Frame::default();
        }
    }

    /// Runs the script for one frame. The file is read again whenever it changes.
    pub fn run(
        &mut self,
        input: ScreenInput,
        info: &GameInfo,
        dt: f32,
        log: &mut EngineLog,
    ) -> Frame {
        self.time += dt;
        if let Ok(mut state) = self.shared.lock() {
            state.frame = Frame::default();
            state.input = input;
        }
        self.sweeper.pause(&self.lua);
        #[cfg(feature = "debug_tools")]
        self.run_used(log);
        let outcome = self.reload().and_then(|()| self.draw(info, dt));
        self.sweeper.resume(&self.lua);
        let mut frame = Frame::default();
        if let Ok(mut state) = self.shared.lock() {
            frame = std::mem::take(&mut state.frame);
            for entry in state.log.entries.drain(..) {
                log.push(entry.level, entry.source, entry.message);
            }
        }
        let error = outcome.err().map(|e| e.to_string());
        if let Some(text) = &error {
            if self.error != error {
                log.error("Menu", text.clone());
            }
            // Better a visible reason than an empty screen.
            for (i, line) in text.lines().take(12).enumerate() {
                frame.draws.push(Draw::Text(Text {
                    text: line.to_string(),
                    position: [40.0, 60.0 + 28.0 * i as f32],
                    size: 20.0,
                    color: [255, 120, 100, 255],
                    font: String::new(),
                    align: Align::Left,
                    spacing: 0.0,
                    angle: 0.0,
                    shadow: None,
                }));
            }
        }
        self.error = error;
        frame
    }

    fn reload(&mut self) -> mlua::Result<()> {
        let changed = files::modified(&self.file).map_err(mlua::Error::external)?;
        if self.read == Some(changed) {
            return Ok(());
        }
        let source = files::read_to_string(&self.file).map_err(mlua::Error::external)?;
        self.read = Some(changed);
        self.script = None;
        self.halted = false;
        let script = self.lua.create_table()?;
        let outer = self.lua.create_table()?;
        outer.set("__index", screen_sandbox(&self.lua)?)?;
        script.set_metatable(Some(outer))?;
        let name = self.file.file_name().unwrap_or_default().to_string_lossy();
        let chunk = self
            .lua
            .load(source.as_str())
            .set_name(format!("@{name}"))
            .set_environment(script.clone())
            .into_function()?;
        crate::aot::bind(&self.lua, &source, &chunk)?;
        crate::fuel::refill(&self.lua);
        self.leave(chunk.call::<()>(()))?;
        self.script = Some(script);
        Ok(())
    }

    /// `Hiding` and `Closing`. A halted script is left alone.
    fn call_named(&mut self, name: &str) -> mlua::Result<()> {
        if self.halted {
            return Ok(());
        }
        let fun = {
            let Some(script) = &self.script else { return Ok(()) };
            script.get::<Option<mlua::Function>>(name)?
        };
        let Some(fun) = fun else { return Ok(()) };
        crate::fuel::refill(&self.lua);
        self.leave(fun.call::<()>(()))
    }

    fn leave<T>(&mut self, result: mlua::Result<T>) -> mlua::Result<T> {
        let result = crate::fuel::accounted(&self.lua, result);
        if crate::fuel::too_long(&self.lua) {
            self.halted = true;
        }
        result
    }

    fn draw(&mut self, info: &GameInfo, dt: f32) -> mlua::Result<()> {
        let function = {
            let Some(script) = &self.script else {
                // The error was reported when the file was read.
                return match &self.error {
                    Some(error) => Err(mlua::Error::runtime(error)),
                    None => Ok(()),
                };
            };
            script.get::<Function>("Draw")?
        };
        if self.halted {
            return Err(mlua::Error::runtime(crate::fuel::STOPPED));
        }
        let globals = self.lua.globals();
        let screen: Table = globals.get("Screen")?;
        {
            let state = self.shared.lock()?;
            let [left, top, right, bottom] = state.input.edges;
            screen.set("left", left)?;
            screen.set("top", top)?;
            screen.set("right", right)?;
            screen.set("bottom", bottom)?;
            screen.set("mouse_x", state.input.mouse[0])?;
            screen.set("mouse_y", state.input.mouse[1])?;
            screen.set("mouse_down", state.input.mouse_down)?;
            screen.set("clicked", state.input.clicked)?;
            screen.set("mouse_right", state.input.mouse_right)?;
            screen.set("right_clicked", state.input.right_clicked)?;
            screen.set("scroll_y", state.input.scroll_y)?;
            screen.set("motion_x", state.input.motion[0])?;
            screen.set("motion_y", state.input.motion[1])?;
            screen.set("typed", state.input.typed.as_str())?;
            // The names of all keys that went down in this frame.
            screen.set("keys", state.input.pressed.clone())?;
            screen.set("held", state.input.held.clone())?;
            let stick = state.input.stick.map(|([x, y], [mx, my])| self.lua.create_sequence_from([x, y, mx, my]));
            screen.set("stick", stick.transpose()?)?;
        }
        screen.set("time", self.time)?;

        let game: Table = globals.get("Game")?;
        game.set("state", info.state)?;
        game.set("problem", info.problem)?;
        game.set("paused", info.paused)?;
        game.set("online", info.online)?;
        game.set("code", info.code.as_deref())?;
        game.set("is_host", info.is_host)?;
        game.set("seats", info.seats)?;
        game.set("seat", info.seat + 1)?;
        game.set("volume", info.volume)?;
        game.set("mouse_speed", info.mouse_speed)?;
        game.set("microphone", info.microphone)?;
        game.set("voice_volume", info.voice_volume)?;
        game.set("fullscreen", info.fullscreen)?;
        game.set("fps", info.fps)?;
        game.set("frame_ms", info.frame_ms)?;
        game.set("vsync", info.vsync)?;
        game.set("fps_limit", info.fps_limit)?;
        game.set("quality", info.quality.as_str())?;
        game.set("bloom", info.bloom)?;
        game.set("ssao", info.ssao)?;
        game.set("taa", info.taa)?;
        game.set(
            "hud",
            self.lua
                .create_sequence_from(info.hud.iter().map(String::as_str))?,
        )?;
        // Names by seat, counted from 1 like everything in Lua.
        let players = self.lua.create_table()?;
        let shown = self.lua.create_table()?;
        for (name, value) in &info.shown {
            shown.set(name.as_str(), crate::to_lua(&self.lua, value)?)?;
        }
        game.set("shown", shown)?;
        // Game.saves[i] = { id, name, changed, values = { ... } }; Game.current_save is one of them.
        let saves = self.lua.create_table()?;
        game.set("current_save", mlua::Value::Nil)?;
        for save in info.saves.iter() {
            let values = self.lua.create_table()?;
            for (name, value) in &save.values {
                values.set(name.as_str(), crate::to_lua(&self.lua, value)?)?;
            }
            let entry = self.lua.create_table()?;
            entry.set("id", save.id.as_str())?;
            entry.set("name", save.name.as_str())?;
            entry.set("changed", save.changed)?;
            entry.set("values", values)?;
            if info.save.as_ref() == Some(&save.id) {
                game.set("current_save", &entry)?;
            }
            saves.push(entry)?;
        }
        game.set("saves", saves)?;
        for (seat, name) in &info.players {
            players.set(seat + 1, name.as_str())?;
        }
        game.set("players", players)?;

        crate::fuel::refill(&self.lua);
        self.leave(function.call::<()>(dt))
    }
}

fn color(text: &str) -> mlua::Result<Rgba> {
    let digits = text.strip_prefix('#').unwrap_or(text);
    let number = u32::from_str_radix(digits, 16).ok();
    match (number, digits.len()) {
        (Some(rgb), 6) => Ok((rgb << 8 | 0xFF).to_be_bytes()),
        (Some(rgba), 8) => Ok(rgba.to_be_bytes()),
        _ => Err(mlua::Error::runtime(format!(
            "'{text}' is not a color such as '#FF402B'"
        ))),
    }
}

fn screen_sandbox(lua: &Lua) -> mlua::Result<Table> {
    let sandbox = lua.create_table()?;
    let globals = lua.globals();
    for name in [
        "Screen", "Game", "Net", "print", "assert", "error", "ipairs", "pairs", "next", "tostring",
        "tonumber", "type", "select", "pcall", "xpcall", "table", "string", "math", "utf8",
        "coroutine", "setmetatable", "getmetatable", "rawget", "rawset", "rawlen", "rawequal",
    ] {
        if let Ok(value) = globals.get::<mlua::Value>(name) {
            sandbox.set(name, value)?;
        }
    }
    Ok(sandbox)
}

fn register(lua: &Lua, shared: &Shared) -> mlua::Result<()> {
    let globals = lua.globals();

    let screen = lua.create_table()?;
    screen.set("width", WIDTH)?;
    screen.set("height", HEIGHT)?;
    // True in a build for testers.
    screen.set("debug", cfg!(feature = "debug_tools"))?;

    // Screen.rect(x, y, width, height, color)
    let to = shared.clone();
    screen.set(
        "rect",
        lua.create_function(move |_, (x, y, w, h, c): (f32, f32, f32, f32, String)| {
            to.draw(Draw::Rect {
                position: [x, y],
                size: [w, h],
                color: color(&c)?,
            })
        })?,
    )?;

    // Screen.circle(x, y, radius, color)
    let to = shared.clone();
    screen.set(
        "circle",
        lua.create_function(move |_, (x, y, radius, c): (f32, f32, f32, String)| {
            to.draw(Draw::Circle {
                center: [x, y],
                radius,
                color: color(&c)?,
            })
        })?,
    )?;

    // Screen.round_rect(x, y, width, height, radius, color)
    let to = shared.clone();
    screen.set(
        "round_rect",
        lua.create_function(
            move |_, (x, y, w, h, radius, c): (f32, f32, f32, f32, f32, String)| {
                to.draw(Draw::RoundRect {
                    position: [x, y],
                    size: [w, h],
                    radius: radius.max(0.0),
                    color: color(&c)?,
                })
            },
        )?,
    )?;

    // Screen.image(path, x, y, width, height, options?)
    // options: color, angle, round = true for a disc, part = { left, top, right, bottom } of the picture, 0..1
    let to = shared.clone();
    screen.set(
        "image",
        lua.create_function(
            move |_, (path, x, y, w, h, options): (String, f32, f32, f32, f32, Option<Table>)| {
                let round = options.as_ref().map_or(Ok(None), |o| o.get::<Option<bool>>("round"))?;
                let part = options.as_ref().map_or(Ok(None), |o| o.get::<Option<[f32; 4]>>("part"))?;
                let (tint, angle) = match options {
                    Some(opts) => {
                        let tint = opts
                            .get::<Option<String>>("color")?
                            .map(|s| color(&s))
                            .transpose()?
                            .unwrap_or([255, 255, 255, 255]);
                        let angle = opts.get::<Option<f32>>("angle")?.unwrap_or(0.0);
                        (tint, angle)
                    }
                    None => ([255, 255, 255, 255], 0.0),
                };
                to.draw(Draw::Image {
                    path,
                    position: [x, y],
                    size: [w, h],
                    color: tint,
                    angle,
                    round: round.unwrap_or(false),
                    part: part.unwrap_or([0.0, 0.0, 1.0, 1.0]),
                })
            },
        )?,
    )?;

    // Screen.clip(x, y, width, height) / Screen.clip_end()
    let to = shared.clone();
    screen.set(
        "clip",
        lua.create_function(move |_, (x, y, w, h): (f32, f32, f32, f32)| {
            to.draw(Draw::ClipStart {
                position: [x, y],
                size: [w, h],
            })
        })?,
    )?;
    let to = shared.clone();
    screen.set(
        "clip_end",
        lua.create_function(move |_, ()| to.draw(Draw::ClipEnd))?,
    )?;

    // Screen.line(x0, y0, x1, y1, width, color)
    let to = shared.clone();
    screen.set(
        "line",
        lua.create_function(
            move |_, (x0, y0, x1, y1, width, c): (f32, f32, f32, f32, f32, String)| {
                to.draw(Draw::Line {
                    from: [x0, y0],
                    to: [x1, y1],
                    width: width.max(0.5),
                    color: color(&c)?,
                })
            },
        )?,
    )?;

    // Screen.polygon(points, color): points is { {x,y}, ... } or flat { x1, y1, x2, y2, ... }
    let to = shared.clone();
    screen.set(
        "polygon",
        lua.create_function(move |_, (tbl, c): (Table, String)| {
            let mut points = Vec::new();
            let first: mlua::Value = tbl.get(1)?;
            if let mlua::Value::Table(_) = first {
                for pair in tbl.sequence_values::<Table>() {
                    let p = pair?;
                    points.push([p.get::<f32>(1)?, p.get::<f32>(2)?]);
                }
            } else {
                let len = tbl.len()? as usize;
                let mut i = 1;
                while i + 1 <= len {
                    points.push([tbl.get::<f32>(i)?, tbl.get::<f32>(i + 1)?]);
                    i += 2;
                }
            }
            if points.len() >= 3 {
                to.draw(Draw::Polygon {
                    points,
                    color: color(&c)?,
                })?;
            }
            Ok(())
        })?,
    )?;

    // Screen.read_json(rel_path) -> table | nil
    let to = shared.clone();
    screen.set(
        "read_json",
        lua.create_function(move |lua, rel: String| {
            let root = to.lock()?.project_root.clone();
            let text = match files::within(&root, &rel).map(|path| files::read_to_string(&path)) {
                Some(Ok(s)) => s,
                _ => return Ok(mlua::Value::Nil),
            };
            let val: serde_json::Value = serde_json::from_str(&text)
                .map_err(|e| mlua::Error::runtime(format!("invalid JSON: {e}")))?;
            json_to_lua(lua, &val)
        })?,
    )?;

    // Screen.require(rel_path, ...) runs a script of the project and gives back what it returns.
    // The script sees `...` and has its own globals.
    let to = shared.clone();
    screen.set(
        "require",
        lua.create_function(move |lua, (rel, args): (String, mlua::Variadic<mlua::Value>)| {
            let root = to.lock()?.project_root.clone();
            let path = files::within(&root, &rel)
                .ok_or_else(|| mlua::Error::runtime("only files of the project can be required"))?;
            let source = files::read_to_string(&path)
                .map_err(|e| mlua::Error::runtime(format!("{rel}: {e}")))?;
            let env = lua.create_table()?;
            let meta = lua.create_table()?;
            meta.set("__index", screen_sandbox(lua)?)?;
            env.set_metatable(Some(meta))?;
            let chunk = lua
                .load(source.as_str())
                .set_name(format!("@{rel}"))
                .set_environment(env)
                .into_function()?;
            crate::aot::bind(lua, &source, &chunk)?;
            chunk.call::<mlua::Value>(args)
        })?,
    )?;

    // Screen.exists(rel_path): is there such a file in the project?
    let to = shared.clone();
    screen.set(
        "exists",
        lua.create_function(move |_, rel: String| {
            let root = to.lock()?.project_root.clone();
            Ok(files::within(&root, &rel).is_some_and(|path| files::modified(&path).is_ok()))
        })?,
    )?;

    // Screen.image_size(rel_path) -> width, height in pixels, or nil without such a picture
    let to = shared.clone();
    screen.set(
        "image_size",
        lua.create_function(move |_, rel: String| {
            let root = to.lock()?.project_root.clone();
            let size = files::within(&root, &rel)
                .and_then(|path| files::read(&path).ok())
                .and_then(|bytes| {
                    image::ImageReader::new(std::io::Cursor::new(bytes))
                        .with_guessed_format()
                        .ok()?
                        .into_dimensions()
                        .ok()
                });
            Ok(size.map_or((None, None), |(w, h)| (Some(w), Some(h))))
        })?,
    )?;

    // Screen.shape(svg_path, x, y, scale, color, options)
    // options: scale_y, stroke, angle, pivot_x, pivot_y, clip = { path, x, y, scale, scale_y }
    let to = shared.clone();
    screen.set(
        "shape",
        lua.create_function(
            move |_, (path, x, y, scale, c, o): (String, f32, f32, f32, String, Option<Table>)| {
                let mut shape = Shape {
                    outline: Outline {
                        path: path.into(),
                        position: [x, y],
                        scale: [scale, scale],
                    },
                    color: color(&c)?,
                    stroke: None,
                    clip: None,
                    angle: 0.0,
                    pivot: [x, y],
                };
                if let Some(o) = o {
                    let or = |name: &str, other: f32| {
                        o.get::<Option<f32>>(name).map(|v| v.unwrap_or(other))
                    };
                    shape.outline.scale[1] = or("scale_y", scale)?;
                    shape.stroke = o.get("stroke")?;
                    shape.angle = or("angle", 0.0)?;
                    shape.pivot = [or("pivot_x", x)?, or("pivot_y", y)?];
                    if let Some(clip) = o.get::<Option<Table>>("clip")? {
                        let scale: f32 = clip.get("scale")?;
                        shape.clip = Some(Outline {
                            path: clip.get::<String>("path")?.into(),
                            position: [clip.get("x")?, clip.get("y")?],
                            scale: [scale, clip.get::<Option<f32>>("scale_y")?.unwrap_or(scale)],
                        });
                    }
                }
                to.draw(Draw::Shape(shape))
            },
        )?,
    )?;

    // Screen.text(text, x, baseline_y, size, color, options)
    // options: font, align = "left" | "center" | "right", spacing, angle, shadow_x, shadow_y, shadow_color
    let to = shared.clone();
    screen.set(
        "text",
        lua.create_function(
            move |_, (text, x, y, size, c, o): (String, f32, f32, f32, String, Option<Table>)| {
                let mut draw = Text {
                    text,
                    position: [x, y],
                    size,
                    color: color(&c)?,
                    font: String::new(),
                    align: Align::Left,
                    spacing: 0.0,
                    angle: 0.0,
                    shadow: None,
                };
                if let Some(o) = o {
                    draw.font = o.get::<Option<String>>("font")?.unwrap_or_default();
                    draw.spacing = o.get::<Option<f32>>("spacing")?.unwrap_or(0.0);
                    draw.angle = o.get::<Option<f32>>("angle")?.unwrap_or(0.0);
                    if let Some(sc) = o.get::<Option<String>>("shadow_color")? {
                        let sx = o.get::<Option<f32>>("shadow_x")?.unwrap_or(2.0);
                        let sy = o.get::<Option<f32>>("shadow_y")?.unwrap_or(2.0);
                        draw.shadow = Some(([sx, sy], color(&sc)?));
                    }
                    draw.align = match o.get::<Option<String>>("align")?.as_deref() {
                        None | Some("left") => Align::Left,
                        Some("center") => Align::Center,
                        Some("right") => Align::Right,
                        Some(other) => {
                            return Err(mlua::Error::runtime(format!("unknown align '{other}'")))
                        }
                    };
                }
                to.draw(Draw::Text(draw))
            },
        )?,
    )?;

    // Screen.letters(text, x, y, size, "#rrggbbaa", font, angle): Screen.text without a table
    let to = shared.clone();
    screen.set(
        "letters",
        lua.create_function(
            move |_, (text, x, y, size, c, font, angle): (String, f32, f32, f32, mlua::LuaString, String, f32)| {
                to.draw(Draw::Text(Text {
                    text,
                    position: [x, y],
                    size,
                    color: color(&c.to_str()?)?,
                    font,
                    align: Align::Left,
                    spacing: 0.0,
                    angle,
                    shadow: None,
                }))
            },
        )?,
    )?;

    // Pictures that stay the same: Screen.mark() before they are drawn, Screen.keep(mark)
    // after it, and Screen.again(kept) in the frames that follow.
    let to = shared.clone();
    screen.set(
        "mark",
        lua.create_function(move |_, ()| Ok(to.lock()?.frame.draws.len()))?,
    )?;
    let to = shared.clone();
    screen.set(
        "keep",
        lua.create_function(move |_, mark: usize| {
            let state = to.lock()?;
            let kept = state.frame.draws.get(mark..).unwrap_or_default().to_vec();
            Ok(Kept(kept))
        })?,
    )?;
    let to = shared.clone();
    screen.set(
        "again",
        lua.create_function(move |_, kept: mlua::UserDataRef<Kept>| {
            to.lock()?.frame.draws.extend_from_slice(&kept.0);
            Ok(())
        })?,
    )?;

    // Screen.text_width(text, size, font)
    let to = shared.clone();
    screen.set(
        "text_width",
        lua.create_function(
            move |_, (text, size, font): (String, f32, Option<String>)| {
                let state = to.lock()?;
                Ok((state.measure)(&text, size, font.as_deref().unwrap_or("")))
            },
        )?,
    )?;

    // Screen.pressed("ENTER"): did the key go down in this frame?
    let to = shared.clone();
    screen.set(
        "pressed",
        lua.create_function(move |_, key: String| {
            Ok(to.lock()?.input.pressed.iter().any(|k| *k == key))
        })?,
    )?;

    // Screen.hand(): show the pointing hand in this frame.
    let to = shared.clone();
    screen.set(
        "hand",
        lua.create_function(move |_, ()| {
            to.lock()?.frame.hand = true;
            Ok(())
        })?,
    )?;

    // Screen.hide_cursor(): no mouse pointer in this frame.
    let to = shared.clone();
    screen.set(
        "hide_cursor",
        lua.create_function(move |_, ()| {
            to.lock()?.frame.hide_cursor = true;
            Ok(())
        })?,
    )?;

    // Screen.grab_mouse(): holds the mouse in this frame; `Screen.motion_x` and `motion_y` tell how
    // it was moved.
    let to = shared.clone();
    screen.set(
        "grab_mouse",
        lua.create_function(move |_, ()| {
            to.lock()?.frame.grab_mouse = true;
            Ok(())
        })?,
    )?;

    // Screen.touch_controls(): on a phone, show the stick and the buttons in this frame.
    // Screen.touch_controls(buttons, stick): the script draws its own. `buttons` is a list of
    // { key, x, y, radius }, `stick` is { left, top, right, bottom, radius }: a thumb that lands in
    // there holds the stick, whose middle is where it landed. It is read from Screen.stick:
    // { x, y, middle_x, middle_y }, or nil while nobody holds it.
    let to = shared.clone();
    screen.set(
        "touch_controls",
        lua.create_function(move |_, (buttons, stick): (Option<Vec<Table>>, Option<Table>)| {
            let controls = match buttons {
                None => TouchControls::Plain,
                Some(buttons) => TouchControls::Own {
                    buttons: buttons
                        .iter()
                        .map(|b| Ok((b.get(1)?, [b.get(2)?, b.get(3)?], b.get(4)?)))
                        .collect::<mlua::Result<_>>()?,
                    stick: match stick {
                        Some(s) => Some(([s.get(1)?, s.get(2)?, s.get(3)?, s.get(4)?], s.get(5)?)),
                        None => None,
                    },
                },
            };
            to.lock()?.frame.touch_controls = controls;
            Ok(())
        })?,
    )?;

    // Screen.is_touch(): the mouse is a finger, so it jumps from place to place.
    screen.set(
        "is_touch",
        lua.create_function(|_, ()| Ok(ad_core::by_touch()))?,
    )?;

    // Screen.wave(x, z): how high the water of the level stands above its level there.
    screen.set(
        "wave",
        lua.create_function(|_, (x, z): (f32, f32)| Ok(ad_world::Sea::height_now(x, z)))?,
    )?;

    // Screen.loop(file, volume = 1, pitch = 1): call it in every frame in which it should be heard.
    let to = shared.clone();
    screen.set(
        "loop",
        lua.create_function(
            move |_, (file, volume, pitch): (String, Option<f32>, Option<f32>)| {
                let sound = (file, volume.unwrap_or(1.0), pitch.unwrap_or(1.0));
                to.lock()?.frame.loops.push(sound);
                Ok(())
            },
        )?,
    )?;

    // Screen.sound(file, volume = 1, pitch = 1)
    let to = shared.clone();
    screen.set(
        "sound",
        lua.create_function(
            move |_, (file, volume, pitch): (String, Option<f32>, Option<f32>)| {
                let sound = (file, volume.unwrap_or(1.0), pitch.unwrap_or(1.0));
                to.lock()?.frame.sounds.push(sound);
                Ok(())
            },
        )?,
    )?;

    // Screen.music(file, volume = 1): call it in every frame in which it should be heard.
    let to = shared.clone();
    screen.set(
        "music",
        lua.create_function(move |_, (file, volume): (String, Option<f32>)| {
            to.lock()?.frame.music = Some((file, volume.unwrap_or(1.0)));
            Ok(())
        })?,
    )?;
    globals.set("Screen", screen)?;

    let game = lua.create_table()?;
    for (name, wish) in [
        ("start", Wish::Start),
        ("leave", Wish::Leave),
        ("pause", Wish::Pause(true)),
        ("resume", Wish::Pause(false)),
        ("quit", Wish::Quit),
    ] {
        let to = shared.clone();
        game.set(
            name,
            lua.create_function(move |_, ()| to.wish(wish.clone()))?,
        )?;
    }
    // Game.play_alone(save?) starts the level, with the kept game of this id
    let to = shared.clone();
    game.set(
        "play_alone",
        lua.create_function(move |_, save: Option<String>| to.wish(Wish::PlayAlone(save)))?,
    )?;
    let to = shared.clone();
    game.set(
        "host",
        // Game.host(name, id of a save or nil)
        lua.create_function(move |_, (name, save): (String, Option<String>)| {
            to.wish(Wish::Host { name, save })
        })?,
    )?;
    // Game.create_save(name) -> id, for Game.host in the same frame
    let to = shared.clone();
    game.set(
        "create_save",
        lua.create_function(move |_, name: String| {
            let time = web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH);
            let id = format!("{:x}", time.unwrap_or_default().as_nanos());
            let made = Wish::CreateSave { id: id.clone(), name };
            to.wish(made).map(|()| id)
        })?,
    )?;
    let to = shared.clone();
    game.set(
        "delete_save",
        lua.create_function(move |_, id: String| to.wish(Wish::DeleteSave(id)))?,
    )?;
    let to = shared.clone();
    game.set(
        "join",
        lua.create_function(move |_, (code, name): (String, String)| {
            to.wish(Wish::Join { code, name })
        })?,
    )?;
    let to = shared.clone();
    game.set(
        "copy",
        lua.create_function(move |_, text: String| to.wish(Wish::Copy(text)))?,
    )?;
    let to = shared.clone();
    game.set(
        "set_volume",
        lua.create_function(move |_, v: f32| to.wish(Wish::Volume(v)))?,
    )?;
    let to = shared.clone();
    game.set(
        "set_mouse_speed",
        lua.create_function(move |_, v: f32| to.wish(Wish::MouseSpeed(v)))?,
    )?;
    let to = shared.clone();
    game.set(
        "set_voice_volume",
        lua.create_function(move |_, v: f32| to.wish(Wish::VoiceVolume(v)))?,
    )?;
    let to = shared.clone();
    game.set(
        "set_microphone",
        lua.create_function(move |_, on: bool| to.wish(Wish::Microphone(on)))?,
    )?;
    let to = shared.clone();
    game.set(
        "set_fullscreen",
        lua.create_function(move |_, on: bool| to.wish(Wish::Fullscreen(on)))?,
    )?;
    let to = shared.clone();
    game.set(
        "set_vsync",
        lua.create_function(move |_, on: bool| to.wish(Wish::Vsync(on)))?,
    )?;
    let to = shared.clone();
    game.set(
        "set_fps_limit",
        lua.create_function(move |_, limit: u32| to.wish(Wish::FpsLimit(limit.min(360))))?,
    )?;
    let to = shared.clone();
    game.set(
        "set_quality",
        lua.create_function(move |_, quality: String| to.wish(Wish::Quality(quality)))?,
    )?;
    let to = shared.clone();
    game.set(
        "set_bloom",
        lua.create_function(move |_, on: bool| to.wish(Wish::Bloom(on)))?,
    )?;
    let to = shared.clone();
    game.set(
        "set_ssao",
        lua.create_function(move |_, on: bool| to.wish(Wish::Ssao(on)))?,
    )?;
    let to = shared.clone();
    game.set(
        "set_taa",
        lua.create_function(move |_, on: bool| to.wish(Wish::Taa(on)))?,
    )?;
    let to = shared.clone();
    game.set(
        "set_smooth_edges",
        lua.create_function(move |_, on: bool| to.wish(Wish::SmoothEdges(on)))?,
    )?;
    let to = shared.clone();
    game.set(
        "set_exposure",
        lua.create_function(move |_, ev: f32| to.wish(Wish::Exposure(ev)))?,
    )?;
    let to = shared.clone();
    game.set(
        "set_sfx_volume",
        lua.create_function(move |_, v: f32| to.wish(Wish::SfxVolume(v)))?,
    )?;
    let to = shared.clone();
    game.set(
        "set_music_volume",
        lua.create_function(move |_, v: f32| to.wish(Wish::MusicVolume(v)))?,
    )?;

    // Game.save(key, text) keeps a text on this computer, Game.load(key) returns it or nil.
    let to = shared.clone();
    game.set(
        "save",
        lua.create_function(move |_, (key, value): (String, String)| {
            to.lock()?.saved.insert(key.clone(), value.clone());
            to.wish(Wish::Save { key, value })
        })?,
    )?;
    let to = shared.clone();
    game.set(
        "load",
        lua.create_function(move |_, key: String| Ok(to.lock()?.saved.get(&key).cloned()))?,
    )?;
    let to = shared.clone();
    game.set(
        "send",
        lua.create_function(move |_, (name, value): (String, Option<mlua::Value>)| {
            let text = match value {
                None | Some(mlua::Value::Nil) => String::new(),
                Some(mlua::Value::String(s)) => s.to_str()?.to_string(),
                Some(mlua::Value::Integer(n)) => n.to_string(),
                Some(mlua::Value::Number(n)) => n.to_string(),
                Some(mlua::Value::Boolean(b)) => b.to_string(),
                Some(_) => String::new(),
            };
            to.wish(Wish::Event { name, value: text })
        })?,
    )?;
    globals.set("Game", game)?;

    let to = shared.clone();
    globals.set(
        "print",
        lua.create_function(move |lua, args: mlua::Variadic<mlua::Value>| {
            let to_text: Function = lua.globals().get("tostring")?;
            let words = args
                .into_iter()
                .map(|value| to_text.call(value))
                .collect::<mlua::Result<Vec<String>>>()?;
            to.lock()?.log.info("Menu", words.join("  "));
            Ok(())
        })?,
    )?;
    Ok(())
}

pub(crate) fn json_to_lua(lua: &Lua, value: &serde_json::Value) -> mlua::Result<mlua::Value> {
    Ok(match value {
        serde_json::Value::Null => mlua::Value::Nil,
        serde_json::Value::Bool(b) => mlua::Value::Boolean(*b),
        serde_json::Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                mlua::Value::Integer(i)
            } else {
                mlua::Value::Number(n.as_f64().unwrap_or(0.0))
            }
        }
        serde_json::Value::String(s) => mlua::Value::String(lua.create_string(s)?),
        serde_json::Value::Array(items) => {
            let tbl = lua.create_table()?;
            for (i, item) in items.iter().enumerate() {
                tbl.set(i + 1, json_to_lua(lua, item)?)?;
            }
            mlua::Value::Table(tbl)
        }
        serde_json::Value::Object(map) => {
            let tbl = lua.create_table()?;
            for (k, v) in map {
                tbl.set(k.as_str(), json_to_lua(lua, v)?)?;
            }
            mlua::Value::Table(tbl)
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(name: &str, source: &str) -> GameScreen {
        let file =
            std::env::temp_dir().join(format!("ad_screen_{}_{name}.lua", std::process::id()));
        std::fs::write(&file, source).unwrap();
        let saved = BTreeMap::from([("nick".to_string(), "Ola".to_string())]);
        // Every letter is half as wide as it is high.
        let measure = |text: &str, size: f32, _: &str| text.chars().count() as f32 * size * 0.5;
        GameScreen::new(&file, saved, Box::new(measure)).unwrap()
    }

    #[test]
    fn a_script_draws_and_answers_the_player() {
        let mut screen = screen(
            "draws",
            r##"
            local nick = Game.load("nick")
            function Draw(dt)
                Screen.rect(Screen.left, 0, 10, 20, "#13131D")
                Screen.shape("M0 0H10V10Z", 5, 6, 2, "#FF402B80",
                    { angle = 3, scale_y = 1, clip = { path = "M0 0H5V5Z", x = 1, y = 2, scale = 4 } })
                Screen.text(nick .. #Game.players, 100, 50, 20, "#FFFFFF", { align = "center", font = "Bold" })
                Screen.circle(Screen.text_width("abcd", 10), 0, 1, "#000000")
                if Screen.clicked and Screen.mouse_x > 50 then
                    Screen.hand()
                    Game.join("K7M3Q", nick)
                    Game.save("nick", nick .. "!")
                end
                if Screen.pressed("ENTER") then Screen.sound("bell.wav", 0.5) end
            end"##,
        );
        let info = GameInfo {
            state: "room",
            players: vec![(0, "Ania".into()), (1, "Ola".into())],
            ..Default::default()
        };
        let mut log = EngineLog::default();
        let quiet = ScreenInput {
            edges: [-80.0, 0.0, 1680.0, 900.0],
            ..Default::default()
        };
        let frame = screen.run(quiet.clone(), &info, 0.1, &mut log);
        assert!(log.entries.is_empty(), "{:?}", log.entries);
        assert_eq!(frame.wishes, []);
        let expected = Draw::Rect {
            position: [-80.0, 0.0],
            size: [10.0, 20.0],
            color: [0x13, 0x13, 0x1D, 0xFF],
        };
        assert_eq!(frame.draws[0], expected);
        let Draw::Shape(shape) = &frame.draws[1] else {
            panic!("{:?}", frame.draws[1]);
        };
        assert_eq!((shape.color[3], shape.outline.scale), (0x80, [2.0, 1.0]));
        assert_eq!((shape.angle, shape.pivot), (3.0, [5.0, 6.0]));
        assert_eq!(shape.clip.as_ref().unwrap().scale, [4.0, 4.0]);
        let Draw::Text(text) = &frame.draws[2] else {
            panic!("{:?}", frame.draws[2]);
        };
        assert_eq!((text.text.as_str(), text.align), ("Ola2", Align::Center));
        assert!(matches!(
            frame.draws[3],
            Draw::Circle {
                center: [20.0, 0.0],
                ..
            }
        ));

        let click = ScreenInput {
            mouse: [60.0, 10.0],
            clicked: true,
            pressed: vec!["ENTER".into()],
            ..quiet
        };
        let frame = screen.run(click, &info, 0.1, &mut log);
        assert!(frame.hand);
        assert_eq!(frame.sounds, [("bell.wav".to_string(), 0.5, 1.0)]);
        let join = Wish::Join {
            code: "K7M3Q".into(),
            name: "Ola".into(),
        };
        let save = Wish::Save {
            key: "nick".into(),
            value: "Ola!".into(),
        };
        assert_eq!(frame.wishes, [join, save]);
        let _ = std::fs::remove_file(&screen.file);
    }

    #[test]
    fn mistakes_in_a_script_are_shown_and_can_be_repaired() {
        let mut screen = screen(
            "broken",
            "function Draw(dt) Screen.rect(1, 2, 3, 4, 'red') end",
        );
        let mut log = EngineLog::default();
        let info = GameInfo::default();
        for _ in 0..3 {
            let frame = screen.run(ScreenInput::default(), &info, 0.1, &mut log);
            assert!(matches!(&frame.draws[0], Draw::Text(t) if t.text.contains("'red'")));
        }
        assert_eq!(log.entries.len(), 1, "reported once: {:?}", log.entries);

        std::fs::write(&screen.file, "function Draw(").unwrap();
        screen.read = None;
        for _ in 0..2 {
            let frame = screen.run(ScreenInput::default(), &info, 0.1, &mut log);
            assert!(matches!(&frame.draws[0], Draw::Text(_)));
        }
        std::fs::write(&screen.file, "function Draw(dt) print('ok', dt > 0) end").unwrap();
        screen.read = None;
        let frame = screen.run(ScreenInput::default(), &info, 0.1, &mut log);
        assert_eq!(frame.draws, []);
        assert_eq!(log.entries.last().unwrap().message, "ok  true");
        let _ = std::fs::remove_file(&screen.file);
    }

    #[test]
    fn a_draw_that_never_returns_is_shown_once() {
        let mut screen = screen(
            "spin",
            "function Draw(dt) pcall(function() while true do end end) end",
        );
        let mut log = EngineLog::default();
        let info = GameInfo::default();
        let frame = screen.run(ScreenInput::default(), &info, 0.1, &mut log);
        assert!(log.entries.iter().any(|e| e.message.contains("ran for too long")), "{:?}", log.entries);
        assert!(matches!(&frame.draws[0], Draw::Text(t) if t.text.contains("ran for too long")));
        let started = std::time::Instant::now();
        let again = screen.run(ScreenInput::default(), &info, 0.1, &mut log);
        assert!(started.elapsed() < std::time::Duration::from_millis(50), "{:?}", started.elapsed());
        assert_eq!(log.entries.len(), 1, "{:?}", log.entries);
        assert!(matches!(&again.draws[0], Draw::Text(t) if t.text.contains("ran for too long")));
        let _ = std::fs::remove_file(&screen.file);
    }
}
