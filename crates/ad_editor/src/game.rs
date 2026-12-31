//! What happens between "Play" and "Stop": the game's own screens, rooms with friends and the
//! settings of the person playing.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use ad_audio::microphone::Microphone;
use ad_audio::voice::{VoicePacket, VoiceSender};
use ad_core::{EngineLog, InputState};
use ad_lua::screen::{Frame, GameInfo, GameScreen, Wish};
use ad_lua::net::encode_ulaw;
use ad_lua::{LuaRuntime, NetHub};
use ad_net::eos::{find_library, Online, OnlineKeys};
use ad_net::local::{LocalTransport, LOCAL_CODE};
use ad_net::protocol::Refusal;
use ad_net::transport::{Failure, Transport};
use ad_net::{End, Session, Status};
use ad_world::{ComponentKind, SharedValue, World};
use serde::{Deserialize, Serialize};

use crate::console::Console;
use crate::saves::Saves;
use crate::screen::{self, ScreenPainter};
use crate::touch;

/// The script with the game's own screens, next to the project's `afterday.project` file.
const MENU_FILE: &str = "menu.lua";
/// Quieter sounds are taken for the noise of the room and not sent.
const TALKING: f32 = 0.03;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    /// Not playing.
    Off,
    Menu,
    /// Entering a room or waiting in it.
    Room,
    Level,
}

/// What a player set and wrote, kept on this computer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Preferences {
    volume: f32,
    mouse_speed: f32,
    microphone: bool,
    voice_volume: f32,
    fullscreen: bool,
    vsync: bool,
    fps_limit: u32,
    quality: String,
    bloom: bool,
    ssao: bool,
    taa: bool,
    smooth_edges: bool,
    exposure_ev: f32,
    /// When false, the level keeps the exposure it was authored with.
    exposure_set: bool,
    sfx_volume: f32,
    music_volume: f32,
    saved: BTreeMap<String, String>,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            volume: 1.0,
            mouse_speed: 1.0,
            microphone: true,
            voice_volume: 1.0,
            fullscreen: true,
            vsync: true,
            fps_limit: 0,
            quality: "high".into(),
            bloom: true,
            ssao: true,
            taa: true,
            smooth_edges: true,
            exposure_ev: 0.08,
            exposure_set: false,
            sfx_volume: 1.0,
            music_volume: 1.0,
            saved: BTreeMap::new(),
        }
    }
}

/// The mobile way of drawing has none of what the best quality adds.
fn drawable(quality: ad_world::GraphicsQuality) -> ad_world::GraphicsQuality {
    use ad_world::GraphicsQuality::{High, Medium, Ultra};
    match quality {
        High | Ultra if crate::IN_HAND => Medium,
        other => other,
    }
}

/// What the window has to do for the game.
#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    Quit,
    Copy(String),
    Volume(f32),
    Fullscreen(bool),
    Sound(String, f32, f32),
    Vsync(bool),
    SfxVolume(f32),
    MusicVolume(f32),
}

/// What is not for the game at the moment, because somebody uses a menu that lies over it.
#[derive(Clone, Copy)]
pub struct Hold {
    /// The mouse, or the finger that stands for it.
    pub mouse: bool,
    /// Everything: keys, stick and mouse.
    pub all: bool,
    /// The cursor must be free to move.
    pub cursor: bool,
    /// How fast the time of the screens goes.
    pub pace: f32,
}

impl Default for Hold {
    fn default() -> Self {
        Self { mouse: false, all: false, cursor: false, pace: 1.0 }
    }
}

pub struct Game {
    project: PathBuf,
    name: String,
    stage: Stage,
    paused: bool,
    screen: Option<GameScreen>,
    painter: ScreenPainter,
    last_cursor_norm: Option<[f32; 2]>,
    touch_layout: touch::Layout,
    /// What a thumb does with the stick, for the script that draws it.
    pub stick: Option<(egui::Vec2, egui::Pos2)>,
    last_aspect: f32,
    /// What the testers' menu keeps from the game.
    pub hold: Hold,
    /// How far the mouse went since the last picture.
    pub mouse_motion: [f32; 2],
    preferences: Preferences,
    /// Where they are kept.
    preferences_file: Option<PathBuf>,
    saves: Saves,
    session: Option<Session>,
    online: Option<Online>,
    problem: Option<&'static str>,
    /// The level as it was when "Play" was pressed.
    level: World,
    /// The scene file the scripts went on to, and how it looks at the start.
    scene: Option<(String, World)>,
    frame: Frame,
    /// What the level's scripts show on the game's screens.
    shown: BTreeMap<String, SharedValue>,
    /// Open rooms only on this computer, whatever the project says.
    pub local_only: bool,
    pub console: Console,
    /// Off in tests, so that they never open a real microphone.
    pub may_listen: bool,
    fps: f32,
    frame_ms: f32,
    /// The outer `None` means that nobody has tried to open it yet.
    microphone: Option<Option<(Microphone, VoiceSender)>>,
    /// Shared by the screens and the level's scripts.
    net: NetHub,
    raw_voice: RawVoice,
}

/// Cuts the microphone into the μ-law pieces that `Net.voice_take` hands to scripts.
#[derive(Default)]
struct RawVoice {
    waiting: Vec<u8>,
    /// How many of the 48 kHz samples went into the next 16 kHz one, and their sum.
    gathered: (u32, f32),
    hangover: f32,
}

impl RawVoice {
    const PIECE: usize = 512;
    /// Root mean square above which somebody is talking.
    const THRESHOLD: f32 = 0.014;
    const HANGOVER: f32 = 0.24;

    fn speak(&mut self, samples: &[f32], dt: f32) -> (f32, Vec<Vec<u8>>) {
        let power = samples.iter().map(|s| s * s).sum::<f32>() / samples.len().max(1) as f32;
        let loudness = power.sqrt();
        if !samples.is_empty() && loudness >= Self::THRESHOLD {
            self.hangover = Self::HANGOVER;
        } else {
            self.hangover = (self.hangover - dt).max(0.0);
        }
        if self.hangover <= 0.0 {
            self.waiting.clear();
            self.gathered = (0, 0.0);
            return (0.0, Vec::new());
        }
        for sample in samples {
            self.gathered.0 += 1;
            self.gathered.1 += sample;
            if self.gathered.0 == 3 {
                let mean = (self.gathered.1 / 3.0 * 1.45).clamp(-1.0, 1.0);
                self.waiting.push(encode_ulaw(mean));
                self.gathered = (0, 0.0);
            }
        }
        let mut pieces = Vec::new();
        while self.waiting.len() >= Self::PIECE {
            pieces.push(self.waiting.drain(..Self::PIECE).collect());
        }
        (loudness.max(Self::THRESHOLD), pieces)
    }
}

impl Game {
    pub fn new() -> Self {
        Self {
            project: PathBuf::new(),
            name: String::new(),
            stage: Stage::Off,
            paused: false,
            screen: None,
            painter: ScreenPainter::default(),
            last_cursor_norm: None,
            touch_layout: touch::Layout::None,
            stick: None,
            last_aspect: 16.0 / 9.0,
            hold: Hold::default(),
            mouse_motion: [0.0; 2],
            preferences: Preferences::default(),
            preferences_file: None,
            saves: Saves::default(),
            session: None,
            online: None,
            problem: None,
            level: World::default(),
            scene: None,
            frame: Frame::default(),
            shown: BTreeMap::new(),
            local_only: false,
            console: Console::default(),
            may_listen: false,
            microphone: None,
            net: NetHub::default(),
            raw_voice: RawVoice::default(),
            fps: 0.0,
            frame_ms: 0.0,
        }
    }

    pub fn open_project(
        &mut self,
        ctx: &egui::Context,
        root: &Path,
        name: &str,
        log: &mut EngineLog,
    ) {
        self.stop();
        self.online = None;
        self.project = root.to_path_buf();
        self.name = name.to_string();
        self.painter.load_fonts(ctx, root);
        self.preferences_file = preferences_file(name);
        self.recall();
        let folder = self.preferences_file.as_ref().map(|f| f.with_extension(""));
        self.saves.open_folder(folder, log);
    }

    fn recall(&mut self) {
        self.preferences = self
            .preferences_file
            .as_ref()
            .and_then(|file| ad_core::notes::read(file).ok())
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
    }

    pub fn has_menu(&self) -> bool {
        ad_core::files::is_file(&self.project.join(MENU_FILE))
    }

    /// Opens the menu, or the level at once in games without one.
    pub fn start(
        &mut self,
        ctx: &egui::Context,
        world: &mut World,
        lua: &mut LuaRuntime,
        log: &mut EngineLog,
    ) {
        self.level = world.clone();
        self.problem = None;
        self.screen = None;
        lua.set_project_root(&self.project);
        self.share_net(lua);
        if self.has_menu() {
            let (ctx, fonts) = (ctx.clone(), self.painter.font_names());
            let measure = move |text: &str, size: f32, font: &str| {
                screen::measure(&ctx, &fonts, text, size, font)
            };
            let saved = self.preferences.saved.clone();
            let file = self.project.join(MENU_FILE);
            match GameScreen::new(&file, saved, Box::new(measure)) {
                Ok(mut screen) => {
                    if let Err(error) = screen.use_net(&self.net) {
                        log.error("Menu", error.to_string());
                    }
                    if let Err(error) = screen.use_eyes(lua.eyes()) {
                        log.error("Menu", error.to_string());
                    }
                    self.screen = Some(screen);
                }
                Err(error) => log.error("Menu", error.to_string()),
            }
        }
        if self.screen.is_some() {
            self.stage = Stage::Menu;
            world.is_playing = true;
        } else {
            self.enter_level(world, lua, log);
        }
    }

    /// Skips the menu.
    pub fn start_level(&mut self, world: &mut World, lua: &mut LuaRuntime, log: &mut EngineLog) {
        lua.set_project_root(&self.project);
        self.share_net(lua);
        self.level = world.clone();
        self.screen = None;
        self.enter_level(world, lua, log);
    }

    fn share_net(&mut self, lua: &LuaRuntime) {
        self.net = lua.net();
        // Every .json next to it is a kept game, so this has a folder of its own.
        let games = self.preferences_file.as_ref().map(|f| f.with_extension(""));
        let folder = games.as_ref().map(|f| f.join("online"));
        if let (Some(games), Some(folder)) = (&games, &folder) {
            for name in ["net.json", "backups"] {
                let old = games.join(name);
                if old.exists() && !folder.join(name).exists() {
                    let moved = std::fs::create_dir_all(folder)
                        .and_then(|()| std::fs::rename(&old, folder.join(name)));
                    if let Err(error) = moved {
                        log::warn!("{} stays where it is: {error}", old.display());
                    }
                }
            }
        }
        self.net.set_folder(folder);
    }

    pub fn net(&self) -> &NetHub {
        &self.net
    }

    /// Ends the level, so that its scripts can still keep what they need for the next time.
    pub fn finish(&mut self, world: &mut World, lua: &mut LuaRuntime, log: &mut EngineLog) {
        if let Some(screen) = &mut self.screen {
            screen.closing(log);
        }
        lua.reset(world, log);
        self.keep_save(world);
        self.saves.close(log);
        self.stop();
    }

    /// The player goes to another app, from which the system may end the game without a word.
    pub fn hide(&mut self, world: &mut World, log: &mut EngineLog) {
        if let Some(screen) = &mut self.screen {
            screen.hiding(log);
        }
        self.keep_save(world);
        self.saves.write_now(log);
        self.net.wait_for_writing(std::time::Duration::from_secs(1));
        log::info!("The game is in the background, and what has to be kept is kept");
    }

    fn keep_save(&mut self, world: &mut World) {
        if std::mem::take(&mut world.save_changed) {
            self.saves.keep(world.save.as_ref().unwrap_or(&BTreeMap::new()));
        }
    }

    pub fn stop(&mut self) {
        self.net.leave();
        self.session = None;
        self.microphone = None;
        self.scene = None;
        self.screen = None;
        self.stage = Stage::Off;
        self.paused = false;
        self.frame = Frame::default();
        self.console.close();
    }

    fn enter_level(&mut self, world: &mut World, lua: &mut LuaRuntime, log: &mut EngineLog) {
        world.is_playing = true;
        self.apply_graphics(world);
        if self.session.is_none() {
            world.seat_players(0, &[0], true);
        }
        lua.reset(world, log);
        let host = self.session.as_ref().is_none_or(Session::is_host);
        world.save = host.then(|| self.saves.values());
        world.save_changed = false;
        self.stage = Stage::Level;
        self.paused = false;
        self.problem = None;
    }

    /// Back to the menu, with a fresh level for the next game.
    fn leave_room(&mut self, world: &mut World, lua: &mut LuaRuntime, log: &mut EngineLog) {
        self.session = None;
        self.microphone = None;
        lua.reset(world, log);
        // After the scripts had their last word.
        self.net.leave();
        self.keep_save(world);
        self.saves.close(log);
        self.scene = None;
        *world = self.level.clone();
        world.is_playing = true;
        self.stage = Stage::Menu;
        self.paused = false;
    }

    pub fn level_is_running(&self) -> bool {
        self.stage == Stage::Level
    }

    /// True while mouse and keyboard control the player and not a screen.
    pub fn wants_mouse(&self) -> bool {
        self.stage == Stage::Level && !self.paused && !self.console.is_open() && !self.hold.cursor
    }

    /// True while a phone needs its stick and buttons. Games with screens say so themselves,
    /// as their menus lie over a running level.
    pub fn touch_layout(&self) -> touch::Layout {
        let playing = self.stage == Stage::Level && !self.paused && !self.console.is_open();
        match (playing, self.has_screens()) {
            (false, _) => touch::Layout::None,
            (true, false) => touch::Layout::Plain,
            (true, true) => self.touch_layout.clone(),
        }
    }

    /// True if the game shows its own text over the level and its own pause.
    pub fn has_screens(&self) -> bool {
        self.screen.is_some()
    }

    pub fn pause(&mut self) {
        self.paused = self.stage == Stage::Level && self.screen.is_some();
    }

    /// Simulates one frame of the game, together with the other computers. `now` is a clock in
    /// seconds; `dt` may be shorter than what passed since the last frame.
    pub fn step(
        &mut self,
        world: &mut World,
        lua: &mut LuaRuntime,
        input: &InputState,
        log: &mut EngineLog,
        now: f64,
        dt: f32,
    ) {
        match &mut self.session {
            Some(session) => {
                session.before_step(world, now);
                match session.status().clone() {
                    Status::Ended(end) => {
                        log.warn("Room", format!("The room was closed: {end:?}"));
                        self.leave_room(world, lua, log);
                        self.problem = Some(problem(&end));
                        if self.problem == Some("offline") {
                            // The next try reads the project's keys again.
                            self.online = None;
                        }
                    }
                    Status::Playing if self.stage == Stage::Room => {
                        self.enter_level(world, lua, log);
                    }
                    Status::Playing => {
                        if let Some(level) = session.take_restart() {
                            self.start_over(&level, world, lua, log);
                        }
                    }
                    _ => {}
                }
            }
            // The service still has to be told about rooms we have left.
            None => self.online.iter().for_each(Online::tick),
        }
        // Alone, a pause stops the world. With others it goes on.
        if self.stage != Stage::Level
            || (self.paused && self.session.is_none() && !self.net.is_online())
        {
            return;
        }
        let mut input = input.clone();
        input.mouse_delta *= self.preferences.mouse_speed;
        self.listen(world, lua.wants_microphone(), log, dt);
        lua.set_cursor_info(self.last_cursor_norm, self.last_aspect);
        lua.step_world(world, &input, log, dt);
        self.shown = lua.shown();
        self.keep_save(world);
        self.saves.write_sometimes(now, log);
        if let Some(session) = &mut self.session {
            session.after_step(world, &lua.hud());
        }
        if std::mem::take(&mut world.restart) {
            match &mut self.session {
                // Guests wait for the host's word.
                Some(session) if !session.is_host() => return,
                _ => {}
            }
            let level = world.next_level.take();
            let level = level.unwrap_or_else(|| match &self.scene {
                Some((level, _)) => level.clone(),
                None => String::new(),
            });
            if let Some(session) = &mut self.session {
                session.restart(&level);
            }
            self.start_over(&level, world, lua, log);
        }
    }

    /// Pieces of the other players' voices since the last call, with their slots.
    pub fn take_voices(&mut self) -> Vec<(usize, VoicePacket)> {
        let voices = self.session.as_mut().map_or(Vec::new(), Session::take_voices);
        voices
            .into_iter()
            .map(|(slot, number, data)| (slot, VoicePacket { number, data }))
            .collect()
    }

    pub fn voice_volume(&self) -> f32 {
        self.preferences.voice_volume
    }

    /// Lets the others and the level hear the player on this computer, if the level asked for
    /// it and the player allows it.
    fn listen(&mut self, world: &mut World, wanted: bool, log: &mut EngineLog, dt: f32) {
        let raw = self.net.voice_wanted();
        if !((wanted || raw) && self.may_listen && self.preferences.microphone) {
            self.microphone = None;
        } else if self.microphone.is_none() {
            let opened = Microphone::open().and_then(|m| Ok((m, VoiceSender::new()?)));
            match &opened {
                Ok(_) => log.info(
                    "Microphone",
                    "On. Your voice goes to the players in this room and is not recorded",
                ),
                Err(error) => log.warn("Microphone", format!("Not available: {error}")),
            }
            self.microphone = Some(opened.ok());
        }
        let mut voice = 0.0;
        if let (true, Some(Some((microphone, _)))) = (raw, &mut self.microphone) {
            let (level, pieces) = self.raw_voice.speak(&microphone.take(), dt);
            self.net.speak(level, pieces);
        } else if let Some(Some((microphone, sender))) = &mut self.microphone {
            voice = microphone.level(dt);
            let packets = sender.speak(&microphone.take(), voice > TALKING);
            if let Some(session) = &mut self.session {
                for packet in packets {
                    session.say(packet.number, packet.data);
                }
            }
        }
        let me = world.local_player().map(|player| player.id);
        for comp in me
            .and_then(|id| world.find_actor_mut(id))
            .into_iter()
            .flat_map(|actor| &mut actor.components)
        {
            if let ComponentKind::Player(player) = &mut comp.kind {
                player.voice = voice;
            }
        }
    }

    /// Loads a level as it is at the start: this scene file, or the first level if it is empty.
    fn start_over(
        &mut self,
        level: &str,
        world: &mut World,
        lua: &mut LuaRuntime,
        log: &mut EngineLog,
    ) {
        lua.reset(world, log);
        self.keep_save(world);
        if level.is_empty() {
            self.scene = None;
        } else if self.scene.as_ref().is_none_or(|(loaded, _)| loaded != level) {
            match self.load_scene(level) {
                Ok(scene) => self.scene = Some((level.to_string(), scene)),
                Err(error) => log.error("Level", format!("{level}: {error}")),
            }
        }
        *world = self.scene.as_ref().map_or(&self.level, |(_, scene)| scene).clone();
        if let Some(session) = &mut self.session {
            session.seat(world);
        }
        let paused = self.paused;
        self.enter_level(world, lua, log);
        self.paused = paused;
    }

    /// The name may come from another computer, so only scenes of this project are opened.
    fn load_scene(&self, level: &str) -> anyhow::Result<World> {
        let parts = Path::new(level).components();
        let inside = parts
            .into_iter()
            .all(|part| matches!(part, std::path::Component::Normal(_)));
        anyhow::ensure!(
            inside && !level.contains([':', '\\']) && level.ends_with(".adworld.json"),
            "not a scene of this project"
        );
        World::load_from_file(&self.project.join(level))
    }

    /// Text over the level for the player on this computer.
    pub fn hud_lines(&self, world: &World, lua: &LuaRuntime) -> Vec<String> {
        if self.stage != Stage::Level {
            return Vec::new();
        }
        let mut lines = lua.hud_lines(world);
        if let Some(session) = &self.session {
            lines.extend_from_slice(session.hud());
        }
        lines
    }

    /// Runs and paints the game's screens. Does nothing for games without any.
    pub fn draw(
        &mut self,
        ui: &egui::Ui,
        viewport: egui::Rect,
        world: &World,
        hud: &[String],
        log: &mut EngineLog,
    ) {
        if viewport.height() > 1.0 {
            self.last_aspect = viewport.width() / viewport.height();
        }
        self.last_cursor_norm = ui.input(|i| i.pointer.latest_pos()).and_then(|pt| {
            if viewport.contains(pt) && viewport.width() > 1.0 && viewport.height() > 1.0 {
                Some([
                    (pt.x - viewport.min.x) / viewport.width(),
                    (pt.y - viewport.min.y) / viewport.height(),
                ])
            } else {
                None
            }
        });
        let info = self.info(world, hud);
        let Some(script) = &mut self.screen else {
            return;
        };
        let mut input = screen::input(ui, viewport, self.stick);
        let pixels = viewport.height() * ui.pixels_per_point();
        let unit = (input.edges[3] - input.edges[1]) / pixels.max(1.0);
        input.motion = std::mem::take(&mut self.mouse_motion).map(|v| v * unit);
        if self.console.is_open() || self.hold.all {
            // Mouse and keyboard belong to the console now.
            input = ad_lua::screen::ScreenInput {
                edges: input.edges,
                mouse: [-1e4, -1e4],
                ..Default::default()
            };
        }
        if self.hold.mouse {
            (input.mouse, input.motion, input.scroll_y) = ([-1e4, -1e4], [0.0; 2], 0.0);
            (input.mouse_down, input.clicked, input.mouse_right, input.right_clicked) = (false, false, false, false);
        }
        // egui's steady time is a guessed 1/60 s, but phones draw 30 to 120 frames a second.
        let dt = ui.input(|i| match crate::IN_HAND {
            true => i.unstable_dt,
            false => i.stable_dt,
        });
        let dt = (dt * self.hold.pace).min(0.1);
        self.frame = script.run(input, &info, dt, log);
        self.touch_layout = screen::touch_layout(&self.frame.touch_controls, viewport, ui.pixels_per_point());
        self.painter
            .paint(ui.painter(), viewport, &self.frame.draws);
        if self.frame.hide_cursor {
            ui.ctx().set_cursor_icon(egui::CursorIcon::None);
        } else if self.frame.hand {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
    }

    /// The game's own part of the testers' menu.
    #[cfg(feature = "debug_tools")]
    pub fn debug_screen(&mut self) -> Option<&mut GameScreen> {
        self.screen.as_mut()
    }

    /// Shows the developer console over the game, if it is open.
    pub fn draw_console(&mut self, ctx: &egui::Context, area: egui::Rect, log: &EngineLog) {
        if self.console.is_open() {
            let facts = self.facts();
            self.console.draw(ctx, area, &facts, log);
        }
    }

    /// What a developer wants to know about the room.
    fn facts(&self) -> Vec<(&'static str, String)> {
        let Some(session) = &self.session else {
            return vec![("LobbyId", "none, no room is open".into())];
        };
        let code = session.room_code();
        let id = session.room_id().unwrap_or_else(|| match code.as_deref() {
            Some(LOCAL_CODE) => "none, this room is only on this computer".into(),
            _ => "none yet, the room is still opening".into(),
        });
        let players: Vec<String> = session
            .players()
            .map(|(slot, name)| format!("{} {name}", slot + 1))
            .collect();
        let role = if session.is_host() { "host" } else { "guest" };
        vec![
            ("LobbyId", id),
            ("Room code", code.unwrap_or_else(|| "-".into())),
            ("Room", format!("{:?}, we are the {role}", session.status())),
            ("Players", players.join(", ")),
        ]
    }

    fn info(&self, world: &World, hud: &[String]) -> GameInfo {
        let session = self.session.as_ref();
        GameInfo {
            state: match (self.stage, session.map(Session::status)) {
                (Stage::Level, _) => "playing",
                (Stage::Room, Some(Status::Joining)) => "joining",
                (Stage::Room, _) => "room",
                _ => "menu",
            },
            problem: self.problem,
            paused: self.paused,
            online: session.and_then(Session::room_code).as_deref() != Some(LOCAL_CODE),
            code: session.and_then(Session::room_code),
            is_host: session.is_some_and(Session::is_host),
            players: session.map_or(Vec::new(), |session| {
                session
                    .players()
                    .map(|(seat, name)| (seat, name.to_string()))
                    .collect()
            }),
            seats: world.player_slots().len(),
            seat: session.map_or(0, Session::local_slot),
            hud: hud.to_vec(),
            shown: if self.stage == Stage::Level {
                self.shown.clone()
            } else {
                BTreeMap::new()
            },
            volume: self.preferences.volume,
            saves: self.saves.list(),
            save: self.saves.playing().map(String::from),
            mouse_speed: self.preferences.mouse_speed,
            microphone: self.preferences.microphone,
            voice_volume: self.preferences.voice_volume,
            fullscreen: self.preferences.fullscreen,
            fps: self.fps,
            frame_ms: self.frame_ms,
            vsync: self.preferences.vsync,
            fps_limit: self.preferences.fps_limit,
            quality: self.preferences.quality.clone(),
            bloom: self.preferences.bloom,
            ssao: self.preferences.ssao,
            taa: self.preferences.taa,
        }
    }

    /// Carries out what the player chose on the last screen. Returns what is left for the window.
    pub fn obey(
        &mut self,
        world: &mut World,
        lua: &mut LuaRuntime,
        log: &mut EngineLog,
    ) -> Vec<Request> {
        let mut requests: Vec<Request> = std::mem::take(&mut self.frame.sounds)
            .into_iter()
            .map(|(file, volume, pitch)| Request::Sound(file, volume, pitch))
            .collect();
        for wish in std::mem::take(&mut self.frame.wishes) {
            match wish {
                Wish::PlayAlone(save) if self.stage == Stage::Menu => {
                    self.saves.play(save);
                    self.enter_level(world, lua, log);
                }
                Wish::Host { name, save } if self.stage == Stage::Menu => {
                    let transport = self.open_room(world, log);
                    if transport.is_ok() {
                        self.saves.play(save);
                    }
                    self.enter_room(transport, |t| Session::host(t, world, &name));
                }
                Wish::Join { code, name } if self.stage == Stage::Menu => {
                    let transport = self.find_room(&code, log);
                    self.enter_room(transport, |t| Session::join(t, world, &name));
                }
                Wish::Start => self.session.iter_mut().for_each(Session::start),
                Wish::Leave if matches!(self.stage, Stage::Room | Stage::Level) => {
                    self.problem = None;
                    self.leave_room(world, lua, log);
                }
                Wish::Pause(paused) if self.stage == Stage::Level => self.paused = paused,
                Wish::Quit => requests.push(Request::Quit),
                Wish::Copy(text) => requests.push(Request::Copy(text)),
                Wish::Volume(volume) => {
                    self.preferences.volume = volume.clamp(0.0, 1.0);
                    requests.push(Request::Volume(self.preferences.volume));
                    self.remember(log);
                }
                Wish::MouseSpeed(speed) => {
                    self.preferences.mouse_speed = speed.clamp(0.1, 10.0);
                    self.remember(log);
                }
                Wish::VoiceVolume(volume) => {
                    self.preferences.voice_volume = volume.clamp(0.0, 2.0);
                    self.remember(log);
                }
                Wish::Microphone(on) => {
                    self.preferences.microphone = on;
                    self.remember(log);
                }
                Wish::Fullscreen(on) => {
                    self.preferences.fullscreen = on;
                    requests.push(Request::Fullscreen(on));
                    self.remember(log);
                }
                Wish::Vsync(on) => {
                    self.preferences.vsync = on;
                    requests.push(Request::Vsync(on));
                    self.remember(log);
                }
                Wish::FpsLimit(limit) => {
                    self.preferences.fps_limit = limit.min(360);
                    self.remember(log);
                }
                Wish::Quality(name) => {
                    if let Some(quality) = ad_world::GraphicsQuality::parse(&name) {
                        self.preferences.quality = quality.label().into();
                        world.environment.apply_quality(drawable(quality));
                        let post = &world.environment.post_process;
                        self.preferences.bloom = post.bloom_enabled;
                        self.preferences.ssao = post.ssao_enabled;
                        self.preferences.taa = post.taa_enabled;
                        self.remember(log);
                    }
                }
                Wish::Bloom(on) => {
                    self.preferences.bloom = on;
                    world.environment.post_process.bloom_enabled = on;
                    self.remember(log);
                }
                Wish::Ssao(on) => {
                    self.preferences.ssao = on;
                    world.environment.post_process.ssao_enabled = on;
                    self.remember(log);
                }
                Wish::Taa(on) => {
                    self.preferences.taa = on;
                    world.environment.post_process.taa_enabled = on;
                    self.remember(log);
                }
                Wish::SmoothEdges(on) => {
                    self.preferences.smooth_edges = on;
                    world.environment.post_process.smooth_edges = on;
                    self.remember(log);
                }
                Wish::Exposure(ev) => {
                    self.preferences.exposure_ev = ev.clamp(-4.0, 4.0);
                    self.preferences.exposure_set = true;
                    world.environment.post_process.exposure_ev = self.preferences.exposure_ev;
                    self.remember(log);
                }
                Wish::SfxVolume(volume) => {
                    self.preferences.sfx_volume = volume.clamp(0.0, 1.0);
                    requests.push(Request::SfxVolume(self.preferences.sfx_volume));
                    self.remember(log);
                }
                Wish::MusicVolume(volume) => {
                    self.preferences.music_volume = volume.clamp(0.0, 1.0);
                    requests.push(Request::MusicVolume(self.preferences.music_volume));
                    self.remember(log);
                }
                Wish::CreateSave { id, name } => self.saves.create(id, name, log),
                Wish::DeleteSave(id) => self.saves.delete(&id, log),
                Wish::Save { key, value } => {
                    self.preferences.saved.insert(key, value);
                    self.remember(log);
                }
                Wish::Event { name, value } => {
                    lua.push_ui_event(name, value);
                }
                Wish::PlayAlone(_)
                | Wish::Host { .. }
                | Wish::Join { .. }
                | Wish::Leave
                | Wish::Pause(_) => {}
            }
        }
        requests
    }

    /// What the last screen lets loop beside the music.
    pub fn loops(&self) -> &[(String, f32, f32)] {
        &self.frame.loops
    }

    /// The last screen holds the mouse and only wants to know how it is moved.
    pub fn grabs_mouse(&self) -> bool {
        self.frame.grab_mouse && !self.hold.cursor
    }

    /// The music the last screen asked for.
    pub fn music(&self) -> Option<(&str, f32)> {
        self.frame
            .music
            .as_ref()
            .map(|(file, volume)| (file.as_str(), *volume))
    }

    pub fn volume(&self) -> f32 {
        self.preferences.volume
    }

    pub fn fullscreen(&self) -> bool {
        self.preferences.fullscreen
    }

    pub fn vsync(&self) -> bool {
        self.preferences.vsync
    }

    pub fn fps_limit(&self) -> u32 {
        self.preferences.fps_limit
    }

    pub fn set_frame_stats(&mut self, fps: f32, frame_ms: f32) {
        self.fps = fps;
        self.frame_ms = frame_ms;
    }

    /// False once the player chose the picture without smoothing, the game's lowest quality.
    pub fn smooth_picture(&self) -> bool {
        self.preferences.taa
    }

    /// Puts the player's graphics choices onto the level that is about to run.
    pub fn apply_graphics(&self, world: &mut World) {
        if let Some(quality) = ad_world::GraphicsQuality::parse(&self.preferences.quality) {
            world.environment.apply_quality(drawable(quality));
        }
        world.environment.post_process.bloom_enabled = self.preferences.bloom;
        // A level made without it stays without it.
        world.environment.post_process.ssao_enabled &= self.preferences.ssao;
        world.environment.post_process.taa_enabled = self.preferences.taa;
        world.environment.post_process.smooth_edges &= self.preferences.smooth_edges;
        if self.preferences.exposure_set {
            world.environment.post_process.exposure_ev = self.preferences.exposure_ev;
        }
    }

    fn enter_room(
        &mut self,
        transport: Result<Box<dyn Transport>, &'static str>,
        session: impl FnOnce(Box<dyn Transport>) -> Session,
    ) {
        match transport {
            Ok(transport) => {
                self.problem = None;
                self.session = Some(session(transport));
                self.stage = Stage::Room;
            }
            Err(problem) => self.problem = Some(problem),
        }
    }

    fn open_room(
        &mut self,
        world: &World,
        log: &mut EngineLog,
    ) -> Result<Box<dyn Transport>, &'static str> {
        let seats = world.player_slots().len() as u32;
        if !self.local_only {
            if let Some(online) = self.online(log)? {
                return Ok(Box::new(online.host(seats)));
            }
        }
        match LocalTransport::host() {
            Ok(transport) => {
                log.info("Room", "Opened a room that is only on this computer");
                Ok(Box::new(transport))
            }
            Err(error) => {
                log.warn("Room", format!("No room on this computer: {error}"));
                Err("room_here")
            }
        }
    }

    fn find_room(
        &mut self,
        code: &str,
        log: &mut EngineLog,
    ) -> Result<Box<dyn Transport>, &'static str> {
        if code == LOCAL_CODE {
            return match LocalTransport::join() {
                Ok(transport) => Ok(Box::new(transport)),
                Err(_) => Err("no_room"),
            };
        }
        match self.online(log)? {
            Some(online) => Ok(Box::new(online.join(code))),
            None => Err("not_online"),
        }
    }

    /// The connection to the online service. `None` if the project does not use one.
    fn online(&mut self, log: &mut EngineLog) -> Result<Option<&Online>, &'static str> {
        if self.online.is_none() {
            let started = OnlineKeys::of_project(&self.project).and_then(|keys| {
                let Some(keys) = keys else {
                    return Ok(None);
                };
                let library = find_library(&self.project)
                    .ok_or("the library of the online service is missing")?;
                Online::start(&keys, &library, &self.name).map(Some)
            });
            match started {
                Ok(online) => self.online = online,
                Err(error) => {
                    log.error("Room", format!("Online play does not work: {error}"));
                    return Err("offline");
                }
            }
        }
        Ok(self.online.as_ref())
    }

    fn remember(&self, log: &mut EngineLog) {
        let Some(file) = &self.preferences_file else {
            return;
        };
        let written = serde_json::to_string_pretty(&self.preferences)
            .map_err(std::io::Error::from)
            .and_then(|text| ad_core::notes::write(file, &text));
        if let Err(error) = written {
            log.warn("Settings", format!("Not saved: {error}"));
        }
    }
}

fn problem(end: &End) -> &'static str {
    match end {
        End::Refused(Refusal::Full) | End::Failed(Failure::RoomFull) => "full",
        End::Refused(Refusal::OtherVersion) => "other_version",
        End::Refused(Refusal::OtherLevel) => "other_level",
        End::HostLeft => "host_left",
        End::Failed(Failure::NoSuchRoom) => "no_room",
        End::Failed(Failure::SameComputer) => "same_computer",
        End::Failed(Failure::Unreachable(_)) => "offline",
    }
}

/// On the web it is the name of an entry in the browser's storage.
fn preferences_file(game: &str) -> Option<PathBuf> {
    let name: String = game
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '_' })
        .collect();
    if cfg!(target_arch = "wasm32") {
        return Some(PathBuf::from(format!("AfterDayEngine/{name}.json")));
    }
    let home = || std::env::var_os("HOME").map(PathBuf::from);
    let data = std::env::var_os("APPDATA")
        .or_else(|| std::env::var_os("XDG_DATA_HOME"))
        .map(PathBuf::from)
        .filter(|folder| folder.is_absolute())
        .or_else(|| home().map(|home| home.join(".local/share")))?;
    let folder = data.join("AfterDayEngine/games");
    Some(folder.join(format!("{name}.json")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_core::Vec3;

    /// A menu that does what is typed into it, and a level for two.
    const MENU: &str = r##"
        function Draw(dt)
            local typed = Screen.typed
            if typed == "alone" then Game.play_alone() end
            if typed == "gfx" then
                Game.set_quality("low")
                Game.set_fps_limit(60)
                Game.set_vsync(false)
            end
            if typed == "host" then Game.host("Ania") end
            if typed == "new" then Game.host("Ania", Game.create_save("Szkoła")) end
            if typed == "go on" then Game.host("Ania", Game.saves[1].id) end
            if typed == "join" then Game.join("LOCAL", "Kuba") end
            if typed == "wrong" then Game.join("K7M3Q", "Kuba") end
            if typed == "start" then Game.start() end
            if typed == "leave" then Game.leave() end
            if typed == "resume" then Game.resume() end
            if typed == "slow" then Game.set_mouse_speed(0.5) Game.save("nick", "Ola") end
            if typed == "quit" then Game.quit() end
            Screen.text(Game.state .. " " .. (Game.problem or "-") .. " " .. #Game.players, 0, 0, 10, "#FFFFFF")
        end"##;

    struct Computer {
        ctx: egui::Context,
        game: Game,
        world: World,
        lua: LuaRuntime,
        log: EngineLog,
        now: f64,
    }

    impl Computer {
        fn new(folder: &Path, name: &str) -> Self {
            let mut world = World::new("GameTest");
            for (i, name) in ["Player", "Player_2"].into_iter().enumerate() {
                world.spawn_player_actor(name, Vec3::new(i as f32 * 3.0, 0.9, 0.0));
            }
            // The same level on every computer, as if read from one file.
            for (i, actor) in world.actors.iter_mut().enumerate() {
                actor.id = ad_core::EntityId(uuid(i as u8 + 1));
            }
            let ctx = egui::Context::default();
            let mut game = Game::new();
            let mut log = EngineLog::default();
            game.open_project(&ctx, folder, "GameTest", &mut log);
            game.saves.open_folder(Some(folder.join(name)), &mut log);
            game.preferences_file = Some(folder.join(format!("{name}.json")));
            game.recall();
            let mut computer = Self {
                ctx,
                game,
                world,
                lua: LuaRuntime::new().unwrap(),
                log: EngineLog::default(),
                now: 0.0,
            };
            computer.game.start(
                &computer.ctx,
                &mut computer.world,
                &mut computer.lua,
                &mut computer.log,
            );
            computer
        }

        /// One frame, the way the window runs it. Returns what the screen shows.
        fn frame(&mut self, typed: &str) -> (String, Vec<Request>) {
            let dt = 1.0 / 60.0;
            self.now += f64::from(dt);
            let mut input = InputState::default();
            input.set_key("W", true);
            self.game.step(
                &mut self.world,
                &mut self.lua,
                &input,
                &mut self.log,
                self.now,
                dt,
            );
            let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 450.0));
            let events = match typed {
                "" => Vec::new(),
                typed => vec![egui::Event::Text(typed.to_string())],
            };
            let raw = egui::RawInput {
                screen_rect: Some(viewport),
                events,
                ..Default::default()
            };
            let (game, world, log) = (&mut self.game, &self.world, &mut self.log);
            let mut output = self
                .ctx
                .run_ui(raw, |ui| game.draw(ui, viewport, world, &[], log));
            output.textures_delta.clear();
            let shown = match self.game.frame.draws.last() {
                Some(ad_lua::screen::Draw::Text(text)) => text.text.clone(),
                _ => String::new(),
            };
            let requests = self
                .game
                .obey(&mut self.world, &mut self.lua, &mut self.log);
            (shown, requests)
        }

        fn walked(&self, player: &str) -> f32 {
            let actor = self.world.find_actor_by_name(player).unwrap();
            -actor.root_transform.position.z
        }
    }

    /// There is only one room on a computer, so tests that open it take turns.
    static ROOM: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn uuid(number: u8) -> uuid::Uuid {
        uuid::Uuid::from_bytes([number; 16])
    }

    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("ad_game_{name}_{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join(MENU_FILE), MENU).unwrap();
        folder
    }

    #[test]
    fn friends_meet_in_a_room_and_play() {
        let _turn = ROOM.lock();
        let folder = folder("room");
        let mut host = Computer::new(&folder, "host");
        let mut guest = Computer::new(&folder, "guest");
        assert_eq!(guest.frame("join").0, "menu - 0");
        assert_eq!(guest.frame("").0, "menu no_room 0", "nobody hosts yet");
        host.frame("host");
        guest.frame("join");
        for _ in 0..50 {
            host.frame("");
            guest.frame("");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert_eq!(host.frame("").0, "room - 2");
        assert_eq!(guest.frame("").0, "room - 2");
        assert_eq!(
            guest.walked("Player_2"),
            0.0,
            "the level waits for the host"
        );
        assert!(!host.game.wants_mouse());

        host.frame("start");
        for _ in 0..60 {
            host.frame("");
            guest.frame("");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert_eq!(guest.frame("").0, "playing - 2");
        assert!(guest.game.wants_mouse() && host.game.wants_mouse());
        assert!(host.walked("Player") > 1.0 && guest.walked("Player_2") > 1.0);
        assert!(
            host.walked("Player_2") > 0.5,
            "the host sees the guest walk"
        );

        // A pause of one player does not stop the others.
        let before = guest.walked("Player_2");
        guest.game.pause();
        guest.frame("");
        assert!(!guest.game.wants_mouse());
        assert!(guest.walked("Player_2") > before);
        guest.frame("resume");
        assert!(guest.game.wants_mouse());

        host.frame("leave");
        assert_eq!(host.frame("").0, "menu - 0");
        assert_eq!(
            host.walked("Player"),
            0.0,
            "a fresh level for the next game"
        );
        for _ in 0..50 {
            guest.frame("");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert_eq!(guest.frame("").0, "menu host_left 0");
        assert!(!guest.game.wants_mouse());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn the_console_takes_the_keyboard_and_knows_the_room() {
        let folder = folder("console");
        let mut player = Computer::new(&folder, "player");
        player.game.console.toggle();
        assert!(!player.game.console.is_open(), "players have no console");
        player.game.console.allowed = true;
        player.frame("alone");
        player.frame("");
        assert!(player.game.wants_mouse());

        player.game.console.toggle();
        assert!(!player.game.wants_mouse());
        player.frame("quit");
        assert_eq!(
            player.frame("quit").1,
            [],
            "typed into the console, not the game"
        );
        let (name, id) = &player.game.facts()[0];
        assert_eq!((*name, id.as_str()), ("LobbyId", "none, no room is open"));

        player.game.console.toggle();
        assert!(player.game.wants_mouse());
        assert_eq!(player.frame("quit").1, [Request::Quit]);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_script_can_start_the_level_over_and_talk_to_the_screen() {
        let folder = folder("restart");
        let mut player = Computer::new(&folder, "player");
        let source = r#"
            local time = 0
            function BeginPlay(self) begun = (begun or 0) + 1 end
            function Tick(self, dt)
                time = time + dt
                Engine.show("time", time)
                Shared.time = time
                if time > 0.5 then Engine.restart_level() end
            end"#;
        let mut clock = ad_world::Actor::new("Clock", "AActor");
        clock.add_component(
            "Script",
            ad_world::ComponentKind::LuaScript(ad_world::LuaScriptComponent {
                source: source.into(),
                ..Default::default()
            }),
        );
        player.game.level.spawn_actor(clock.clone());
        player.world.spawn_actor(clock);
        player.frame("alone");
        let time = |p: &Computer| match p.game.shown.get("time") {
            Some(SharedValue::Number(time)) => *time,
            _ => -1.0,
        };
        for _ in 0..25 {
            player.frame("");
        }
        assert!(time(&player) > 0.3 && player.walked("Player") > 0.5);
        for _ in 0..10 {
            player.frame("");
        }
        assert!(time(&player) < 0.2, "started over: {}", time(&player));
        assert!(player.walked("Player") < 0.6 && player.game.level_is_running());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_script_takes_everybody_to_another_level() {
        let _turn = ROOM.lock();
        let folder = folder("levels");
        let script = |source: &str| {
            let mut actor = ad_world::Actor::new("Script", "AActor");
            actor.add_component(
                "Script",
                ad_world::ComponentKind::LuaScript(ad_world::LuaScriptComponent {
                    source: source.into(),
                    ..Default::default()
                }),
            );
            actor
        };
        let mut shop = World::new("Shop");
        for (i, name) in ["Player", "Player_2"].into_iter().enumerate() {
            shop.spawn_player_actor(name, Vec3::new(i as f32 * 3.0, 0.9, 50.0));
        }
        let source = "function BeginPlay() Shared.bought = Save.money end";
        shop.spawn_actor(script(source));
        for (i, actor) in shop.actors.iter_mut().enumerate() {
            actor.id = ad_core::EntityId(uuid(i as u8 + 100));
        }
        shop.save_to_file(&folder.join("Scenes/Shop.adworld.json")).unwrap();

        let source = r#"
            function Tick(self, dt)
                Save.money = 70
                if Input.is_key_down("F") then Engine.load_level("Scenes/Shop.adworld.json") end
            end"#;
        let open = |name: &str| {
            let mut player = Computer::new(&folder, name);
            player.game.local_only = true;
            for world in [&mut player.game.level, &mut player.world] {
                let mut actor = script(source);
                actor.id = ad_core::EntityId(uuid(9));
                world.actors.push(actor);
            }
            player
        };
        let mut host = open("host");
        let mut guest = open("guest");
        fn run(host: &mut Computer, guest: &mut Computer, frames: usize) {
            for _ in 0..frames {
                host.frame("");
                guest.frame("");
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        }
        host.frame("host");
        guest.frame("join");
        run(&mut host, &mut guest, 40);
        host.frame("start");
        run(&mut host, &mut guest, 40);
        assert_eq!((host.world.name.as_str(), guest.world.name.as_str()), ("GameTest", "GameTest"));
        host.world.restart = true;
        host.world.next_level = Some("Scenes/Shop.adworld.json".into());
        run(&mut host, &mut guest, 60);
        for player in [&host, &guest] {
            assert_eq!(player.world.name, "Shop");
            assert_eq!(player.world.shared.get("bought"), Some(&SharedValue::Number(70.0)));
            let z = player.world.local_player().unwrap().root_transform.position.z;
            assert!((40.0..50.0).contains(&z), "{z}");
        }
        assert!(guest.world.save.is_none() && host.world.save.is_some());

        // Somebody who comes later lands in the same level, and starting over stays there.
        guest.frame("leave");
        run(&mut host, &mut guest, 20);
        guest.frame("join");
        run(&mut host, &mut guest, 80);
        assert_eq!(guest.world.name, "Shop");
        host.world.restart = true;
        run(&mut host, &mut guest, 40);
        assert_eq!((host.world.name.as_str(), guest.world.name.as_str()), ("Shop", "Shop"));

        for bad in ["../a.adworld.json", "C:/a.adworld.json", "Scenes/a.json", "/a.adworld.json"] {
            assert!(host.game.load_scene(bad).unwrap_err().to_string().contains("not a scene"));
        }
        host.frame("leave");
        host.frame("");
        assert_eq!(host.world.name, "GameTest");
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_host_goes_on_with_a_kept_game() {
        let _turn = ROOM.lock();
        let folder = folder("saves");
        let source = r#"
            function BeginPlay(self) Shared.read = Save.count end
            function Tick(self, dt) Save.count = (Save.count or 0) + 1 end
            function EndPlay(self) Save.ended = true end"#;
        let open = || {
            let mut player = Computer::new(&folder, "player");
            player.game.local_only = true;
            let mut counter = ad_world::Actor::new("Counter", "AActor");
            counter.add_component(
                "Script",
                ad_world::ComponentKind::LuaScript(ad_world::LuaScriptComponent {
                    source: source.into(),
                    ..Default::default()
                }),
            );
            player.game.level.spawn_actor(counter.clone());
            player.world.spawn_actor(counter);
            player
        };
        let host = |player: &mut Computer, how: &str| {
            player.frame(how);
            for typed in ["", "", "start", "", ""] {
                player.frame(typed);
            }
            assert!(player.game.level_is_running());
        };
        let count = |p: &Computer| match p.game.saves.list().first()?.values.get("count") {
            Some(SharedValue::Number(count)) => Some(*count),
            _ => None,
        };

        let mut player = open();
        host(&mut player, "new");
        assert_eq!(player.world.shared.get("read"), None, "a new game is empty");
        player.frame("leave");
        let kept = count(&player).expect("leaving keeps the game");
        assert!(kept >= 1.0);
        assert!(player.game.saves.list()[0].values.contains_key("ended"));
        assert!(player.game.saves.playing().is_none());

        // The program is closed while the level runs.
        host(&mut player, "go on");
        assert_eq!(player.world.shared.get("read"), Some(&SharedValue::Number(kept)));
        player.game.finish(&mut player.world, &mut player.lua, &mut player.log);
        drop(player);

        let mut player = open();
        assert!(count(&player).unwrap() > kept);
        let kept = count(&player);
        player.frame("alone");
        player.frame("");
        player.frame("leave");
        assert_eq!(count(&player), kept, "playing alone uses no save");
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn alone_a_pause_stops_the_world_and_settings_are_kept() {
        let folder = folder("alone");
        let mut player = Computer::new(&folder, "player");
        player.frame("wrong");
        assert_eq!(player.frame("").0, "menu not_online 0");
        player.frame("slow");
        player.frame("alone");
        for _ in 0..30 {
            player.frame("");
        }
        assert_eq!(player.frame("").0, "playing - 0");
        assert!(player.walked("Player") > 0.5);
        assert!(!player.world.find_actor_by_name("Player_2").unwrap().enabled);

        player.game.pause();
        let before = player.walked("Player");
        player.frame("");
        assert_eq!(player.walked("Player"), before);
        assert_eq!(player.frame("quit").1, [Request::Quit]);

        let again = Computer::new(&folder, "player");
        assert_eq!(again.game.preferences.mouse_speed, 0.5);
        assert_eq!(again.game.preferences.saved["nick"], "Ola");
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn graphics_and_fps_settings_are_kept() {
        let folder = folder("graphics");
        let mut player = Computer::new(&folder, "player");
        player.frame("gfx");
        assert_eq!(player.game.preferences.quality, "low");
        assert!(!player.world.environment.post_process.bloom_enabled);
        assert!(!player.world.environment.post_process.ssao_enabled);
        assert_eq!(player.game.fps_limit(), 60);
        assert!(!player.game.vsync());
        let again = Computer::new(&folder, "player");
        assert_eq!(again.game.preferences.quality, "low");
        assert_eq!(again.game.fps_limit(), 60);
        std::fs::remove_dir_all(folder).unwrap();
    }
}
