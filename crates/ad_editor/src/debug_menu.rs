//! The menu of a build for testers (`--features debug_tools`): a round button over the running
//! game, and behind it views of the scene, overlays, a free camera, the clock, the picture's
//! settings, measurements and what the game itself offers. Players never get any of it.

use std::collections::VecDeque;

use ad_core::{EngineLog, EulerRot, LogLevel, Quat, Vec3};
use ad_lua::screen::{Tool, ToolKind};
use ad_render::debug::{Filter, Hidden, Options, Seen, View, Wire};
use ad_render::CameraView;
use ad_world::{TonemapMode, World, WorldEnvironment};
use egui::{vec2, Align2, Color32, FontId, Pos2, Rect, RichText, Stroke, Vec2};

use crate::perf;

const BUTTON: f32 = 25.0;
const KEPT_FRAMES: usize = 600;
/// How long a measurement takes, in seconds.
const MEASURE: f32 = 10.0;
const FAR: f32 = 60.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Views,
    Overlays,
    Scene,
    Picture,
    Light,
    Camera,
    Time,
    Speed,
    Game,
    Log,
}

const TABS: [(Tab, &str); 10] = [
    (Tab::Views, "Podgląd"),
    (Tab::Overlays, "Nakładki"),
    (Tab::Scene, "Scena"),
    (Tab::Picture, "Obraz"),
    (Tab::Light, "Światło"),
    (Tab::Camera, "Kamera"),
    (Tab::Time, "Czas"),
    (Tab::Speed, "Wydajność"),
    (Tab::Game, "Gra"),
    (Tab::Log, "Dziennik"),
];

#[derive(Clone, Copy, Default)]
struct Overlays {
    line: bool,
    graph: bool,
    gpu: bool,
    bones: bool,
    bounds: bool,
    names: bool,
    colliders: bool,
    lamps: bool,
    grid: bool,
    axes: bool,
    cross: bool,
    thirds: bool,
    touches: bool,
    place: bool,
}

/// What the tester set in place of the level's own values.
#[derive(Clone, Default)]
struct Look {
    fog: Option<bool>,
    bloom: Option<bool>,
    ssao: Option<bool>,
    ssr: Option<bool>,
    taa: Option<bool>,
    edges: Option<bool>,
    contact: Option<bool>,
    volumetrics: Option<bool>,
    probes: Option<bool>,
    tonemap: Option<TonemapMode>,
    exposure: Option<f32>,
    contrast: Option<f32>,
    saturation: Option<f32>,
    bloom_power: Option<f32>,
    bloom_from: Option<f32>,
    vignette: Option<f32>,
    aberration: Option<f32>,
    grain: Option<f32>,
    lens: Option<f32>,
    pixels: Option<f32>,
    colors: Option<f32>,
    fog_power: Option<f32>,
    sky: Option<f32>,
    ambient: Option<f32>,
    snow: Option<f32>,
}

impl Look {
    fn apply(&self, env: &mut WorldEnvironment) {
        fn put<T: Copy>(place: &mut T, value: Option<T>) {
            if let Some(value) = value {
                *place = value;
            }
        }
        let post = &mut env.post_process;
        put(&mut post.bloom_enabled, self.bloom);
        put(&mut post.ssao_enabled, self.ssao);
        put(&mut post.ssr_enabled, self.ssr);
        put(&mut post.taa_enabled, self.taa);
        put(&mut post.smooth_edges, self.edges);
        put(&mut post.contact_shadows, self.contact);
        put(&mut post.volumetrics, self.volumetrics);
        put(&mut post.probes, self.probes);
        put(&mut post.tonemap, self.tonemap);
        put(&mut post.exposure_ev, self.exposure);
        put(&mut post.contrast, self.contrast);
        put(&mut post.saturation, self.saturation);
        put(&mut post.bloom_intensity, self.bloom_power);
        put(&mut post.bloom_threshold, self.bloom_from);
        put(&mut post.vignette_intensity, self.vignette);
        put(&mut post.chromatic_aberration, self.aberration);
        put(&mut post.film_grain, self.grain);
        put(&mut post.lens_distortion, self.lens);
        put(&mut post.pixel_rows, self.pixels.map(|v| v as u32));
        put(&mut post.color_levels, self.colors.map(|v| v as u32));
        put(&mut env.height_fog.enabled, self.fog);
        let thick = self.fog_power.unwrap_or(1.0) * if self.fog == Some(false) { 0.0 } else { 1.0 };
        env.height_fog.density *= thick;
        env.atmosphere.sky_intensity *= self.sky.unwrap_or(1.0);
        if let Some(classic) = &mut env.classic {
            classic.haze_density *= thick;
            classic.mist_density *= thick;
            classic.ambient *= self.ambient.unwrap_or(1.0);
            put(&mut classic.snow, self.snow);
        }
    }
}

#[derive(Clone, Copy)]
struct Flight {
    position: Vec3,
    yaw: f32,
    pitch: f32,
}

impl Flight {
    fn rotation(&self) -> Quat {
        Quat::from_euler(EulerRot::YXZ, self.yaw, self.pitch, 0.0)
    }
}

#[derive(Default)]
struct Measurement {
    seconds: f32,
    frames: Vec<f32>,
    parts: [f32; 4],
}

/// What the frame loop knows and the menu shows.
#[derive(Default)]
pub struct Facts {
    pub gpu: String,
    pub picture: [u32; 2],
    pub window: [u32; 2],
    pub parts: [f32; 4],
    pub actors: usize,
    pub lua_mb: [f32; 2],
    pub mobile: bool,
    pub wire: bool,
}

pub struct DebugMenu {
    open: bool,
    tab: Tab,
    at: Option<Pos2>,
    /// Where the menu lay in the last frame: touches there are not for the game.
    places: Vec<Rect>,
    /// The mouse went down on the menu and is still held.
    holds: bool,
    pub render: Options,
    overlays: Overlays,
    look: Look,
    sun: Option<[f32; 2]>,
    sun_power: f32,
    flight: Option<Flight>,
    flight_speed: f32,
    fov: Option<f32>,
    paused: bool,
    steps: u32,
    speed: f32,
    clock: Option<f32>,
    rows: Option<f32>,
    limit: Option<f32>,
    mute: bool,
    /// Whether the sound already knows.
    muted: bool,
    load: f32,
    frames: VecDeque<f32>,
    last_frame: Option<web_time::Instant>,
    pub facts: Facts,
    pub seen: Seen,
    pub gpu_times: Vec<(&'static str, f32)>,
    pub colliders: Vec<(Vec3, Vec3, bool)>,
    measured: Option<Measurement>,
    result: String,
    tour: Option<f32>,
    tools: Vec<Tool>,
    tools_age: f32,
    used: Vec<(usize, f32)>,
    looked_from: Option<CameraView>,
}

impl Default for DebugMenu {
    fn default() -> Self {
        Self {
            open: false,
            tab: Tab::Views,
            at: None,
            places: Vec::new(),
            holds: false,
            render: Options::default(),
            overlays: Overlays { line: true, ..Default::default() },
            look: Look::default(),
            sun: None,
            sun_power: 1.0,
            flight: None,
            flight_speed: 8.0,
            fov: None,
            paused: false,
            steps: 0,
            speed: 1.0,
            clock: None,
            rows: None,
            limit: None,
            mute: false,
            muted: false,
            load: 0.0,
            frames: VecDeque::new(),
            last_frame: None,
            facts: Facts::default(),
            seen: Seen::default(),
            gpu_times: Vec::new(),
            colliders: Vec::new(),
            measured: None,
            result: String::new(),
            tour: None,
            tools: Vec::new(),
            tools_age: 9.0,
            used: Vec::new(),
            looked_from: None,
        }
    }
}

impl DebugMenu {
    pub fn toggle(&mut self) {
        self.open = !self.open;
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Whether the finger or the mouse belongs to the menu and not to the game.
    pub fn takes(&mut self, ctx: &egui::Context) -> bool {
        let (at, pressed, down) =
            ctx.input(|i| (i.pointer.latest_pos(), i.pointer.any_pressed(), i.pointer.any_down()));
        let over = at.is_some_and(|at| self.places.iter().any(|place| place.contains(at)));
        if pressed {
            self.holds = over;
        }
        let takes = if down { self.holds } else { over || self.holds };
        // The frame of letting go still belongs to whoever was pressed.
        if !down {
            self.holds = false;
        }
        takes
    }

    /// How far the view was pulled in the last frame.
    pub fn turn(&self, ctx: &egui::Context) -> Vec2 {
        // A finger that comes down somewhere else pulled nothing.
        ctx.input(|i| match i.pointer.any_down() && !i.pointer.any_pressed() && !self.holds {
            true => i.pointer.delta(),
            false => Vec2::ZERO,
        })
    }

    /// The sound is to be switched off or on again.
    pub fn take_mute(&mut self) -> Option<bool> {
        (self.mute != self.muted).then(|| {
            self.muted = self.mute;
            self.mute
        })
    }

    pub fn places(&self) -> &[Rect] {
        &self.places
    }

    pub fn flies(&self) -> bool {
        self.flight.is_some()
    }

    pub fn wants_colliders(&self) -> bool {
        self.overlays.colliders
    }

    pub fn wants_gpu_times(&self) -> bool {
        self.overlays.gpu || self.measured.is_some() || (self.open && self.tab == Tab::Speed)
    }

    /// Lines over the scene only fit the picture they were made with.
    pub fn draws_on_the_scene(&self) -> bool {
        let o = &self.overlays;
        o.bones || o.bounds || o.names || o.colliders || o.lamps || o.grid || o.axes
    }

    /// How long this frame is for the game: nothing while it stands.
    pub fn game_time(&mut self, dt: f32) -> f32 {
        if self.load > 0.0 {
            let start = web_time::Instant::now();
            while start.elapsed().as_secs_f32() * 1000.0 < self.load {
                std::hint::spin_loop();
            }
        }
        let dt = if !self.paused {
            (dt * self.speed).min(0.1)
        } else if self.steps > 0 {
            self.steps -= 1;
            1.0 / 60.0
        } else {
            0.0
        };
        if let Some(clock) = &mut self.clock {
            *clock += dt;
        }
        dt
    }

    /// How fast the screens' scripts go.
    pub fn pace(&self) -> f32 {
        if self.paused { 0.0 } else { self.speed }
    }

    /// The time that waves and clouds follow. It goes its own way once the game's was touched.
    pub fn scene_time(&mut self, time: f32) -> f32 {
        if self.clock.is_none() && (self.paused || self.speed != 1.0) {
            self.clock = Some(time);
        }
        self.clock.unwrap_or(time)
    }

    pub fn rows(&self) -> Option<u32> {
        self.rows.map(|r| r as u32)
    }

    pub fn fps_limit(&self) -> Option<u32> {
        self.limit.map(|l| l as u32)
    }

    /// Puts the tester's values onto the level for one picture. Gives back what was there.
    pub fn dress(&self, world: &mut World) -> WorldEnvironment {
        let before = world.environment.clone();
        self.look.apply(&mut world.environment);
        before
    }

    /// Where the picture is taken from. `push` is a stick, `held` tells about keys.
    pub fn camera(&mut self, game: CameraView, push: Option<Vec2>, look: Vec2, held: impl Fn(&str) -> bool, dt: f32) -> CameraView {
        let mut camera = game;
        if let Some(fov) = self.fov {
            camera.fov_deg = fov;
        }
        if let Some(flight) = &mut self.flight {
            flight.yaw -= look.x * 0.005;
            flight.pitch = (flight.pitch - look.y * 0.005).clamp(-1.55, 1.55);
            let mut way = push.map_or(Vec3::ZERO, |p| Vec3::new(p.x, 0.0, p.y));
            for (key, step) in [
                ("W", Vec3::NEG_Z),
                ("S", Vec3::Z),
                ("A", Vec3::NEG_X),
                ("D", Vec3::X),
                ("E", Vec3::Y),
                ("Q", Vec3::NEG_Y),
            ] {
                if held(key) {
                    way += step;
                }
            }
            let fast = if held("SHIFT") { 4.0 } else { 1.0 };
            flight.position += flight.rotation() * way * self.flight_speed * fast * dt;
            camera.position = flight.position;
            camera.rotation = flight.rotation();
        }
        self.looked_from = Some(camera);
        camera
    }

    pub fn options(&self) -> Options {
        Options {
            watch: self.draws_on_the_scene() || self.wants_gpu_times() || (self.open && self.tab == Tab::Scene),
            sun: self.sun.map(|[around, up]| {
                let (around, up) = (around.to_radians(), up.to_radians());
                Vec3::new(up.cos() * around.sin(), up.sin(), up.cos() * around.cos())
            }),
            sun_power: self.sun_power.max(0.001),
            ..self.render
        }
    }

    /// Seconds since the last call, however many: the game itself never takes more than a tenth.
    pub fn since_last_frame(&mut self) -> f32 {
        let now = web_time::Instant::now();
        self.last_frame.replace(now).map_or(0.0, |last| (now - last).as_secs_f32())
    }

    /// A frame took `dt` seconds.
    pub fn frame(&mut self, dt: f32, parts: [f32; 4]) {
        self.frames.push_back(dt * 1000.0);
        while self.frames.len() > KEPT_FRAMES {
            self.frames.pop_front();
        }
        for (mean, now) in self.facts.parts.iter_mut().zip(parts) {
            *mean += (now - *mean) * 0.05;
        }
        self.tools_age += dt;
        if let Some(measured) = &mut self.measured {
            measured.seconds += dt;
            measured.frames.push(dt * 1000.0);
            for (sum, now) in measured.parts.iter_mut().zip(parts) {
                *sum += now;
            }
            if measured.seconds >= MEASURE {
                self.result = self.report();
                self.measured = None;
            }
        }
        if let Some(left) = &mut self.tour {
            *left -= dt;
            if *left <= 0.0 {
                *left = 2.0;
                let next = self.render.view as usize + 1;
                match View::ALL.get(next).filter(|v| **v != View::Ink) {
                    Some(view) => self.render.view = *view,
                    None => {
                        self.render.view = View::Lit;
                        self.tour = None;
                    }
                }
            }
        }
    }

    fn report(&self) -> String {
        let Some(m) = &self.measured else { return String::new() };
        let count = m.frames.len().max(1) as f32;
        let (mean, slow, worst) = summary(&m.frames);
        let mut text = format!(
            "Silnik {}, {}\nObraz {}x{}, okno {}x{}, renderer {}\n{:.1} FPS średnio, {:.1} FPS w najgorszym 1%, najdłuższa klatka {:.0} ms\nProcesor:",
            ad_core::engine_version(),
            self.facts.gpu,
            self.facts.picture[0],
            self.facts.picture[1],
            self.facts.window[0],
            self.facts.window[1],
            if self.facts.mobile { "mobilny" } else { "pełny" },
            1000.0 / mean.max(0.01),
            1000.0 / slow.max(0.01),
            worst
        );
        for (name, sum) in perf::PARTS.iter().zip(m.parts) {
            text += &format!(" {name} {:.1} ms;", sum / count);
        }
        text += "\nGPU:";
        for (name, ms) in &self.gpu_times {
            text += &format!(" {name} {ms:.2} ms;");
        }
        for pass in &self.seen.passes {
            text += &format!("\n{}: {} poleceń, {} obiektów, {} trójkątów", pass.name, pass.calls, pass.objects, pass.triangles);
        }
        text
    }

    /// What the tester pressed in the game's own part, once.
    pub fn take_used(&mut self) -> Vec<(usize, f32)> {
        std::mem::take(&mut self.used)
    }

    /// Whether it is time to ask the game again what it offers.
    pub fn wants_tools(&mut self) -> bool {
        let due = self.open && self.tab == Tab::Game && self.tools_age > 0.25;
        if due {
            self.tools_age = 0.0;
        }
        due
    }

    pub fn set_tools(&mut self, tools: Vec<Tool>) {
        self.tools = tools;
    }

    pub fn draw(&mut self, ctx: &egui::Context, log: &EngineLog, perf_line: &str) {
        let screen = ctx.content_rect();
        self.over_the_scene(ctx, screen);
        self.over_the_screen(ctx, screen, perf_line);
        self.places.clear();
        if self.open {
            self.window(ctx, screen, log);
        }
        self.round_button(ctx, screen);
    }

    fn round_button(&mut self, ctx: &egui::Context, screen: Rect) {
        let inner = screen.shrink(BUTTON + 2.0);
        let at = self.at.unwrap_or(screen.left_top() + vec2(BUTTON + 6.0, screen.height() * 0.42));
        let at = at.clamp(inner.min, inner.max.max(inner.min));
        let shown = egui::Area::new(egui::Id::unique("debug_button"))
            .order(egui::Order::Tooltip)
            .fixed_pos(at - Vec2::splat(BUTTON))
            .constrain(false)
            .show(ctx, |ui| {
                let (rect, response) = ui.allocate_exact_size(Vec2::splat(BUTTON * 2.0), egui::Sense::click_and_drag());
                let fill = if self.open { Color32::from_rgb(20, 120, 150) } else { Color32::from_black_alpha(170) };
                ui.painter().circle(rect.center(), BUTTON - 1.0, fill, Stroke::new(2.0, Color32::from_rgb(70, 220, 240)));
                let fps = 1000.0 / summary(self.frames.iter().rev().take(30).copied().collect::<Vec<_>>().as_slice()).0.max(0.01);
                let text = |y: f32, size: f32, text: String| {
                    ui.painter().text(rect.center() + vec2(0.0, y), Align2::CENTER_CENTER, text, FontId::proportional(size), Color32::WHITE);
                };
                text(-6.0, 11.0, "DEBUG".into());
                text(8.0, 14.0, format!("{fps:.0}"));
                response
            });
        let response = shown.inner;
        if response.dragged() {
            self.at = Some(at + response.drag_delta());
        } else {
            self.at = Some(at);
        }
        if response.clicked() {
            self.open = !self.open;
        }
        self.places.push(response.rect.expand(4.0));
    }

    fn window(&mut self, ctx: &egui::Context, screen: Rect, log: &EngineLog) {
        let size = vec2((screen.width() * 0.42).clamp(300.0, 460.0), (screen.height() * 0.78).max(220.0));
        let start = Pos2::new(screen.right() - size.x - 24.0, screen.top() + screen.height() * 0.1);
        let title = format!("Debug - silnik {}", ad_core::engine_version());
        let mut open = self.open;
        let shown = egui::Window::new(title)
            .id(egui::Id::unique("debug_menu"))
            .order(egui::Order::Foreground)
            .default_pos(start)
            .fixed_size(size)
            .open(&mut open)
            .show(ctx, |ui| {
                // Made for fingers.
                let spacing = ui.spacing_mut();
                spacing.interact_size = vec2(44.0, 30.0);
                spacing.button_padding = vec2(9.0, 6.0);
                spacing.item_spacing = vec2(7.0, 6.0);
                spacing.slider_width = (size.x * 0.4).max(100.0);
                spacing.icon_width = 20.0;
                ui.horizontal_wrapped(|ui| {
                    for (tab, name) in TABS {
                        ui.selectable_value(&mut self.tab, tab, name);
                    }
                });
                ui.separator();
                egui::ScrollArea::vertical().auto_shrink(false).id_salt(self.tab as usize).show(ui, |ui| match self.tab {
                    Tab::Views => self.views(ui),
                    Tab::Overlays => self.overlay_choice(ui),
                    Tab::Scene => self.scene(ui),
                    Tab::Picture => self.picture(ui),
                    Tab::Light => self.light(ui),
                    Tab::Camera => self.camera_choice(ui),
                    Tab::Time => self.time(ui),
                    Tab::Speed => self.speed(ui),
                    Tab::Game => self.game(ui),
                    Tab::Log => log_lines(ui, log),
                });
            });
        self.open = open;
        if let Some(shown) = shown {
            self.places.push(shown.response.rect);
        }
    }

    fn views(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            if ui.button("Wszystko od nowa").on_hover_text("Cofa wszystkie zmiany z tego menu").clicked() {
                *self = Self {
                    open: true,
                    at: self.at,
                    frames: std::mem::take(&mut self.frames),
                    facts: std::mem::take(&mut self.facts),
                    muted: self.muted,
                    ..Default::default()
                };
            }
            let on = self.tour.is_some();
            if ui.selectable_label(on, "Pokaz po kolei").clicked() {
                self.tour = (!on).then_some(2.0);
            }
        });
        ui.label(RichText::new(self.render.view.hint()).weak());
        ui.horizontal_wrapped(|ui| {
            for view in View::ALL.iter().filter(|v| **v != View::Ink) {
                ui.selectable_value(&mut self.render.view, *view, view.label()).on_hover_text(view.hint());
            }
        });
        title(ui, "Siatka trójkątów");
        ui.add_enabled_ui(self.facts.wire, |ui| {
            ui.horizontal_wrapped(|ui| {
                for (wire, name) in [(Wire::Off, "Wyłączona"), (Wire::Over, "Na obrazie"), (Wire::Only, "Sama siatka")] {
                    ui.selectable_value(&mut self.render.wire, wire, name);
                }
            });
        });
        if !self.facts.wire {
            ui.label(RichText::new("Ta karta graficzna albo przeglądarka nie rysuje siatek. Podobnie działa podgląd „Trójkąty”.").weak());
        }
        title(ui, "Filtr gotowego obrazu");
        ui.horizontal_wrapped(|ui| {
            for filter in Filter::ALL.iter().filter(|f| !matches!(f, Filter::Raw | Filter::Heat)) {
                ui.selectable_value(&mut self.render.filter, *filter, filter.label()).on_hover_text(filter.hint());
            }
        });
        if self.render.filter != Filter::None && self.render.view.is_raw() {
            ui.label(RichText::new("Filtr działa tylko z podglądami, które pokazują światło.").weak());
        }
        title(ui, "Lupa na środku");
        ui.horizontal_wrapped(|ui| {
            for zoom in [1.0, 2.0, 4.0, 8.0, 16.0] {
                let on = self.render.zoom.max(1.0) == zoom;
                if ui.selectable_label(on, format!("{zoom:.0}x")).clicked() {
                    self.render.zoom = zoom;
                }
            }
        });
    }

    fn overlay_choice(&mut self, ui: &mut egui::Ui) {
        let o = &mut self.overlays;
        title(ui, "Statystyki");
        ui.checkbox(&mut o.line, "Pasek z FPS i czasami");
        ui.checkbox(&mut o.graph, "Wykres długości klatek");
        ui.checkbox(&mut o.gpu, "Czasy GPU dla każdego przebiegu");
        title(ui, "Na scenie");
        ui.checkbox(&mut o.bones, "Kości postaci");
        ui.checkbox(&mut o.bounds, "Kule widoczności modeli (kolor to LOD)");
        ui.checkbox(&mut o.names, "Nazwy obiektów i odległość");
        ui.checkbox(&mut o.colliders, "Bryły fizyki (niebieskie to wyzwalacze)");
        ui.checkbox(&mut o.lamps, "Lampy i ich zasięg");
        ui.checkbox(&mut o.grid, "Kratka co metr na poziomie zera");
        ui.checkbox(&mut o.axes, "Osie świata (X czerwona, Y zielona, Z niebieska)");
        title(ui, "Na ekranie");
        ui.checkbox(&mut o.cross, "Celownik na środku");
        ui.checkbox(&mut o.thirds, "Linie kadru");
        ui.checkbox(&mut o.touches, "Miejsce dotyku");
        ui.checkbox(&mut o.place, "Położenie kamery");
        if ui.button("Wyłącz wszystkie nakładki").clicked() {
            *o = Overlays::default();
        }
    }

    fn scene(&mut self, ui: &mut egui::Ui) {
        title(ui, "Ukryj");
        let hidden = &mut self.render.hidden;
        ui.horizontal_wrapped(|ui| {
            ui.toggle_value(&mut hidden.ground, "Ziemia");
            ui.toggle_value(&mut hidden.water, "Woda");
            ui.toggle_value(&mut hidden.sky, "Niebo");
            ui.toggle_value(&mut hidden.models, "Modele");
            ui.toggle_value(&mut hidden.animated, "Animowane");
            ui.toggle_value(&mut hidden.glass, "Przezroczyste");
            ui.toggle_value(&mut hidden.lines, "Linie i cząsteczki");
            if ui.button("Pokaż wszystko").clicked() {
                *hidden = Hidden::default();
            }
        });
        title(ui, "Wycinanie niewidocznych (culling)");
        ui.checkbox(&mut self.render.no_culling, "Rysuj także to, czego nie widać");
        let mut frozen = self.render.frozen.is_some();
        if ui.checkbox(&mut frozen, "Zamroź wycinanie w tym miejscu").on_hover_text("Potem włącz swobodną kamerę i zobacz z boku, co jest rysowane").changed() {
            self.render.frozen = self.looked_from.filter(|_| frozen);
        }
        title(ui, "Szczegóły modeli (LOD)");
        ui.horizontal_wrapped(|ui| {
            for (lod, name) in [(None, "Same"), (Some(0), "Pełne"), (Some(1), "Średnie"), (Some(2), "Uproszczone")] {
                ui.selectable_value(&mut self.render.lod, lod, name);
            }
        });
        title(ui, "Rysowane teraz");
        self.drawn(ui);
        title(ui, "Najbliższe obiekty");
        let from = self.looked_from.map_or(Vec3::ZERO, |c| c.position);
        let mut near: Vec<_> = self.seen.models.iter().filter(|m| m.in_view).map(|m| (m.center.distance(from), m)).collect();
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        egui::Grid::new("near").num_columns(3).striped(true).show(ui, |ui| {
            for (far, model) in near.iter().take(25) {
                ui.label(&model.name);
                ui.label(format!("{far:.0} m"));
                ui.label(format!("LOD {}", model.lod));
                ui.end_row();
            }
        });
    }

    fn drawn(&self, ui: &mut egui::Ui) {
        egui::Grid::new("drawn").num_columns(4).striped(true).show(ui, |ui| {
            for head in ["", "polecenia", "obiekty", "trójkąty"] {
                ui.label(RichText::new(head).weak());
            }
            ui.end_row();
            for pass in &self.seen.passes {
                ui.label(pass.name);
                ui.label(pass.calls.to_string());
                ui.label(pass.objects.to_string());
                ui.label(thousands(pass.triangles));
                ui.end_row();
            }
        });
    }

    fn picture(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Bez zmian obowiązuje to, co ustawiła gra.").weak());
        let look = &mut self.look;
        for (name, value) in [
            ("Poświata (bloom)", &mut look.bloom),
            ("Zacienienie kątów (SSAO)", &mut look.ssao),
            ("Odbicia z ekranu (SSR)", &mut look.ssr),
            ("Wygładzanie z klatek (TAA)", &mut look.taa),
            ("Wygładzanie krawędzi", &mut look.edges),
            ("Cienie stykowe", &mut look.contact),
            ("Smugi światła", &mut look.volumetrics),
            ("Sonda odbić", &mut look.probes),
        ] {
            switch(ui, name, value);
        }
        if self.facts.mobile {
            ui.label(RichText::new("Renderer mobilny pomija SSAO i TAA.").weak());
        }
        title(ui, "Kolory");
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut look.tonemap, None, "Z gry");
            for mode in TonemapMode::ALL {
                ui.selectable_value(&mut look.tonemap, Some(mode), mode.label());
            }
        });
        let look = &mut self.look;
        slider(ui, "Ekspozycja", &mut look.exposure, 0.0, -5.0..=5.0);
        slider(ui, "Kontrast", &mut look.contrast, 1.0, 0.0..=2.0);
        slider(ui, "Nasycenie", &mut look.saturation, 1.0, 0.0..=3.0);
        slider(ui, "Moc poświaty", &mut look.bloom_power, 0.3, 0.0..=3.0);
        slider(ui, "Próg poświaty", &mut look.bloom_from, 1.0, 0.0..=5.0);
        title(ui, "Obiektyw i styl");
        slider(ui, "Winieta", &mut look.vignette, 0.3, 0.0..=1.0);
        slider(ui, "Rozszczepienie barw", &mut look.aberration, 0.003, 0.0..=0.02);
        slider(ui, "Ziarno", &mut look.grain, 0.03, 0.0..=0.3);
        slider(ui, "Beczka", &mut look.lens, 0.2, 0.0..=1.0);
        slider(ui, "Duże piksele (rzędy)", &mut look.pixels, 240.0, 0.0..=480.0);
        slider(ui, "Liczba odcieni", &mut look.colors, 16.0, 0.0..=64.0);
        title(ui, "Rozdzielczość obrazu 3D");
        slider(ui, "Rzędy pikseli", &mut self.rows, 720.0, 180.0..=1440.0);
    }

    fn light(&mut self, ui: &mut egui::Ui) {
        title(ui, "Słońce");
        let mut own = self.sun.is_some();
        if ui.checkbox(&mut own, "Ustaw słońce ręcznie").changed() {
            self.sun = own.then_some([40.0, 45.0]);
        }
        if let Some([around, up]) = &mut self.sun {
            ui.add(egui::Slider::new(around, -180.0..=180.0).text("Kierunek"));
            ui.add(egui::Slider::new(up, -5.0..=90.0).text("Wysokość"));
        }
        ui.add(egui::Slider::new(&mut self.sun_power, 0.0..=5.0).text("Moc słońca"));
        title(ui, "Cienie");
        ui.checkbox(&mut self.render.no_shadows, "Bez cieni słońca");
        ui.checkbox(&mut self.render.all_shadow_maps, "Wszystkie mapy cieni w każdej klatce");
        title(ui, "Niebo i pogoda");
        slider(ui, "Jasność nieba", &mut self.look.sky, 1.0, 0.0..=4.0);
        slider(ui, "Światło otoczenia", &mut self.look.ambient, 1.0, 0.0..=4.0);
        slider(ui, "Śnieg na ziemi", &mut self.look.snow, 1.0, 0.0..=1.0);
        switch(ui, "Mgła", &mut self.look.fog);
        slider(ui, "Gęstość mgły", &mut self.look.fog_power, 1.0, 0.0..=10.0);
    }

    fn camera_choice(&mut self, ui: &mut egui::Ui) {
        let mut free = self.flight.is_some();
        if ui.checkbox(&mut free, "Swobodna kamera").changed() {
            self.flight = self.looked_from.filter(|_| free).map(|c| {
                let ahead = c.rotation * Vec3::NEG_Z;
                Flight { position: c.position, yaw: (-ahead.x).atan2(-ahead.z), pitch: ahead.y.clamp(-1.0, 1.0).asin() }
            });
        }
        ui.label(RichText::new("Lewa połowa ekranu to gałka ruchu, prawa obraca. Na klawiaturze: W S A D, E w górę, Q w dół, Shift szybciej. Gracz wtedy stoi.").weak());
        ui.add(egui::Slider::new(&mut self.flight_speed, 1.0..=200.0).logarithmic(true).text("Szybkość, m/s"));
        if let Some(flight) = &mut self.flight {
            ui.horizontal_wrapped(|ui| {
                for (name, step) in [("Wyżej", 1.0), ("Niżej", -1.0), ("Wyżej 20 m", 20.0), ("Niżej 20 m", -20.0)] {
                    if ui.button(name).clicked() {
                        flight.position.y += step;
                    }
                }
                if ui.button("Widok z góry").clicked() {
                    flight.position.y += 40.0;
                    flight.pitch = -1.5;
                }
                if ui.button("Poziomo").clicked() {
                    flight.pitch = 0.0;
                }
            });
        }
        title(ui, "Obiektyw");
        slider(ui, "Kąt widzenia", &mut self.fov, 60.0, 10.0..=130.0);
        if let Some(camera) = &self.looked_from {
            let p = camera.position;
            ui.label(format!("Kamera: x {:.1}, y {:.1}, z {:.1}, kąt {:.0}°, od {} do {:.0} m", p.x, p.y, p.z, camera.fov_deg, camera.near_plane, camera.far_plane));
        }
        ui.checkbox(&mut self.overlays.place, "Pokaż położenie na ekranie");
    }

    fn time(&mut self, ui: &mut egui::Ui) {
        ui.checkbox(&mut self.paused, "Zatrzymaj grę");
        ui.add_enabled_ui(self.paused, |ui| {
            ui.horizontal_wrapped(|ui| {
                for count in [1, 10, 60] {
                    if ui.button(format!("+{count} kl.")).clicked() {
                        self.steps += count;
                    }
                }
            });
        });
        ui.add(egui::Slider::new(&mut self.speed, 0.05..=5.0).logarithmic(true).text("Szybkość gry"));
        ui.horizontal_wrapped(|ui| {
            for speed in [0.1, 0.25, 0.5, 1.0, 2.0, 4.0] {
                if ui.selectable_label(self.speed == speed, format!("{speed}x")).clicked() {
                    self.speed = speed;
                }
            }
        });
        ui.label(RichText::new("W grze przez internet inni gracze nie zwalniają razem z Tobą.").weak());
        title(ui, "Próby obciążenia");
        let limit = &mut self.limit;
        slider(ui, "Limit FPS", limit, 30.0, 5.0..=240.0);
        ui.add(egui::Slider::new(&mut self.load, 0.0..=60.0).text("Dodatkowa praca procesora, ms"));
        ui.checkbox(&mut self.mute, "Wycisz dźwięk");
    }

    fn speed(&mut self, ui: &mut egui::Ui) {
        let all: Vec<f32> = self.frames.iter().copied().collect();
        let (mean, slow, worst) = summary(&all);
        ui.label(RichText::new(format!("{:.0} FPS", 1000.0 / mean.max(0.01))).size(26.0));
        ui.label(format!("Klatka {mean:.1} ms, najgorszy 1% {slow:.1} ms, najdłuższa {worst:.0} ms"));
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 70.0), egui::Sense::hover());
        graph(ui.painter(), rect, &self.frames);
        ui.horizontal_wrapped(|ui| {
            let running = self.measured.as_ref().map(|m| MEASURE - m.seconds);
            let name = running.map_or("Pomiar 10 s".to_string(), |left| format!("Jeszcze {left:.0} s"));
            if ui.add_enabled(running.is_none(), egui::Button::new(name)).clicked() {
                self.measured = Some(Measurement::default());
                self.result.clear();
            }
            if !self.result.is_empty() && ui.button("Kopiuj wynik").clicked() {
                ui.ctx().copy_text(self.result.clone());
            }
        });
        if !self.result.is_empty() {
            ui.label(RichText::new(&self.result).monospace().size(11.0));
        }
        title(ui, "Procesor");
        egui::Grid::new("cpu").num_columns(2).striped(true).show(ui, |ui| {
            for (name, ms) in perf::PARTS.iter().zip(self.facts.parts) {
                ui.label(*name);
                ui.label(format!("{ms:.2} ms"));
                ui.end_row();
            }
        });
        title(ui, "Karta graficzna");
        if self.gpu_times.is_empty() {
            ui.label(RichText::new("Ta karta albo przeglądarka nie mierzy czasu.").weak());
        }
        self.gpu_table(ui);
        title(ui, "Rysowane teraz");
        self.drawn(ui);
        title(ui, "Reszta");
        let f = &self.facts;
        for line in [
            format!("Karta: {}", f.gpu),
            format!("Obraz 3D {}x{}, okno {}x{}", f.picture[0], f.picture[1], f.window[0], f.window[1]),
            format!("Renderer {}", if f.mobile { "mobilny" } else { "pełny" }),
            format!("Obiektów w świecie: {}, modeli: {}, kości: {}, lamp: {}", f.actors, self.seen.models.len(), self.seen.bones.len(), self.seen.lamps.len()),
            format!("Pamięć Lua: ekrany {:.1} MB, świat {:.1} MB", f.lua_mb[0], f.lua_mb[1]),
        ] {
            ui.label(line);
        }
    }

    fn gpu_table(&self, ui: &mut egui::Ui) {
        egui::Grid::new("gpu").num_columns(2).striped(true).show(ui, |ui| {
            for (name, ms) in &self.gpu_times {
                ui.label(*name);
                ui.label(format!("{ms:.2} ms"));
                ui.end_row();
            }
            if !self.gpu_times.is_empty() {
                ui.strong("Razem");
                ui.strong(format!("{:.2} ms", self.gpu_times.iter().map(|t| t.1).sum::<f32>()));
                ui.end_row();
            }
        });
    }

    fn game(&mut self, ui: &mut egui::Ui) {
        if self.tools.is_empty() {
            ui.label("Ta gra nie ma własnych narzędzi. Dodaje je funkcja DebugTools w menu.lua.");
        }
        let mut last = String::new();
        let mut tools = std::mem::take(&mut self.tools);
        let mut i = 0;
        while i < tools.len() {
            if tools[i].section != last {
                last = tools[i].section.clone();
                title(ui, &last);
            }
            // Buttons that follow each other share a line.
            if matches!(tools[i].kind, ToolKind::Button) {
                ui.horizontal_wrapped(|ui| {
                    while i < tools.len() && matches!(tools[i].kind, ToolKind::Button) && tools[i].section == last {
                        if ui.button(&tools[i].label).clicked() {
                            self.used.push((i, 1.0));
                        }
                        i += 1;
                    }
                });
                continue;
            }
            let tool = &mut tools[i];
            let before = self.used.len();
            match &mut tool.kind {
                ToolKind::Button => {}
                ToolKind::Text(text) => {
                    ui.label(format!("{}: {text}", tool.label));
                }
                ToolKind::Switch(on) => {
                    if ui.checkbox(on, &tool.label).changed() {
                        self.used.push((i, f32::from(*on)));
                    }
                }
                ToolKind::Slider { value, from, to } => {
                    if ui.add(egui::Slider::new(value, *from..=*to).text(&tool.label)).changed() {
                        self.used.push((i, *value));
                    }
                }
            }
            if self.used.len() > before {
                // Not what the game still said a moment ago.
                self.tools_age = 0.0;
            }
            i += 1;
        }
        self.tools = tools;
    }

    /// Drawn with the camera of the picture beneath.
    fn over_the_scene(&self, ctx: &egui::Context, screen: Rect) {
        let (Some(camera), true) = (&self.looked_from, self.draws_on_the_scene()) else { return };
        let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Middle, egui::Id::unique("debug_scene")));
        let eye = Eye::new(camera, screen);
        let line = |a: Vec3, b: Vec3, stroke: Stroke| {
            if let Some(ends) = eye.line(a, b) {
                painter.line_segment(ends, stroke);
            }
        };
        let o = &self.overlays;
        if o.grid {
            let middle = (camera.position / 10.0).round() * 10.0;
            for i in -20..=20 {
                let stroke = Stroke::new(if i % 5 == 0 { 1.2 } else { 0.5 }, Color32::from_white_alpha(if i % 5 == 0 { 130 } else { 60 }));
                let i = i as f32;
                line(Vec3::new(middle.x + i, 0.0, middle.z - 20.0), Vec3::new(middle.x + i, 0.0, middle.z + 20.0), stroke);
                line(Vec3::new(middle.x - 20.0, 0.0, middle.z + i), Vec3::new(middle.x + 20.0, 0.0, middle.z + i), stroke);
            }
        }
        if o.axes {
            let at = camera.position + camera.rotation * Vec3::new(0.0, -0.3, -4.0);
            for (axis, color, name) in [(Vec3::X, Color32::from_rgb(255, 80, 70), "X"), (Vec3::Y, Color32::from_rgb(90, 230, 90), "Y"), (Vec3::Z, Color32::from_rgb(80, 140, 255), "Z")] {
                line(at, at + axis * 0.7, Stroke::new(2.5, color));
                if let Some(end) = eye.point(at + axis * 0.78) {
                    painter.text(end, Align2::CENTER_CENTER, name, FontId::proportional(14.0), color);
                }
            }
        }
        if o.colliders {
            for (center, half, trigger) in &self.colliders {
                if (center.distance(camera.position) - half.length()) > FAR {
                    continue;
                }
                let color = if *trigger { Color32::from_rgb(80, 190, 255) } else { Color32::from_rgb(90, 240, 110) };
                for [a, b] in box_edges(*center, *half) {
                    line(a, b, Stroke::new(1.0, color));
                }
            }
        }
        if o.bounds || o.names {
            for model in self.seen.models.iter().filter(|m| m.in_view) {
                let far = model.center.distance(camera.position);
                let Some(middle) = eye.point(model.center) else { continue };
                if far > FAR * 2.0 {
                    continue;
                }
                if o.bounds && far > model.radius {
                    let color = [Color32::from_rgb(80, 230, 100), Color32::from_rgb(240, 215, 70), Color32::from_rgb(245, 90, 70)][model.lod.min(2)];
                    painter.circle_stroke(middle, model.radius * eye.scale / far, Stroke::new(1.0, color));
                }
                if o.names && far < FAR {
                    outlined(&painter, middle, &format!("{} {far:.0} m", model.name), 11.0, Color32::WHITE);
                }
            }
        }
        if o.lamps {
            for (at, reach, spot) in &self.seen.lamps {
                let Some(middle) = eye.point(*at) else { continue };
                let color = if *spot { Color32::from_rgb(255, 160, 60) } else { Color32::from_rgb(255, 230, 90) };
                painter.circle_filled(middle, 5.0, color);
                let far = at.distance(camera.position);
                if far > *reach {
                    painter.circle_stroke(middle, reach * eye.scale / far, Stroke::new(1.0, color));
                }
                outlined(&painter, middle + vec2(0.0, 13.0), &format!("{reach:.0} m"), 11.0, color);
            }
        }
        if o.bones {
            for [a, b] in &self.seen.bones {
                line(*a, *b, Stroke::new(3.0, Color32::from_black_alpha(150)));
                line(*a, *b, Stroke::new(1.5, Color32::from_rgb(255, 220, 70)));
                // From afar the joints would hide the bones.
                if let Some((start, joint)) = eye.point(*a).zip(eye.point(*b)).filter(|(a, b)| a.distance(*b) > 5.0) {
                    painter.circle_filled(joint, (start.distance(joint) * 0.1).clamp(1.0, 3.0), Color32::from_rgb(255, 90, 60));
                }
            }
        }
    }

    fn over_the_screen(&self, ctx: &egui::Context, screen: Rect, perf_line: &str) {
        let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Middle, egui::Id::unique("debug_screen")));
        let o = &self.overlays;
        let thin = Stroke::new(1.0, Color32::from_white_alpha(130));
        if o.thirds {
            for i in 1..3 {
                let (x, y) = (screen.left() + screen.width() * i as f32 / 3.0, screen.top() + screen.height() * i as f32 / 3.0);
                painter.vline(x, screen.y_range(), thin);
                painter.hline(screen.x_range(), y, thin);
            }
            painter.rect_stroke(Rect::from_center_size(screen.center(), screen.size() * 0.9), 0.0, thin, egui::StrokeKind::Middle);
        }
        if o.cross {
            for way in [vec2(1.0, 0.0), vec2(0.0, 1.0)] {
                painter.line_segment([screen.center() - way * 12.0, screen.center() + way * 12.0], Stroke::new(1.5, Color32::from_rgb(90, 255, 160)));
            }
        }
        if o.touches {
            if let Some(at) = ctx.input(|i| i.pointer.latest_pos().filter(|_| i.pointer.any_down())) {
                painter.circle_stroke(at, 26.0, Stroke::new(2.0, Color32::from_rgb(90, 220, 255)));
                outlined(&painter, at - vec2(0.0, 38.0), &format!("{:.0}, {:.0}", at.x, at.y), 12.0, Color32::WHITE);
            }
        }
        if o.line {
            perf::draw(ctx, perf_line);
        }
        let mut at = screen.left_bottom() + vec2(8.0, -8.0);
        if o.graph {
            let rect = Rect::from_min_size(at - vec2(0.0, 70.0), vec2(240.0, 70.0));
            graph(&painter, rect, &self.frames);
            at.y -= 78.0;
        }
        if o.gpu && !self.gpu_times.is_empty() {
            let mut text = format!("GPU razem {:.2} ms", self.gpu_times.iter().map(|t| t.1).sum::<f32>());
            for (name, ms) in &self.gpu_times {
                text += &format!("\n{name} {ms:.2}");
            }
            at.y = boxed(&painter, at, &text).top() - 8.0;
        }
        if let (Some(camera), true) = (&self.looked_from, o.place) {
            let p = camera.position;
            boxed(&painter, at, &format!("x {:.1}  y {:.1}  z {:.1}", p.x, p.y, p.z));
        }
        if self.render.view != View::Lit {
            outlined(&painter, screen.center_bottom() - vec2(0.0, 24.0), self.render.view.label(), 16.0, Color32::from_rgb(120, 235, 250));
        }
        if self.flight.is_some() || self.paused {
            let text = match (self.flight.is_some(), self.paused) {
                (true, true) => "SWOBODNA KAMERA, GRA STOI",
                (true, false) => "SWOBODNA KAMERA",
                _ => "GRA STOI",
            };
            outlined(&painter, screen.center_top() + vec2(0.0, 16.0), text, 14.0, Color32::from_rgb(255, 210, 90));
        }
    }
}

/// While the camera flies the left half of a phone's screen is its stick.
pub fn flight_layout(screen: Rect) -> crate::touch::Layout {
    let half = Rect::from_min_max(screen.min, Pos2::new(screen.center().x, screen.bottom()));
    crate::touch::Layout::Own { buttons: Vec::new(), stick: Some((half, screen.height() * 0.15)) }
}

/// Mean, the mean of the slowest hundredth and the longest.
fn summary(frames: &[f32]) -> (f32, f32, f32) {
    if frames.is_empty() {
        return (0.0, 0.0, 0.0);
    }
    let mut sorted = frames.to_vec();
    sorted.sort_by(|a, b| b.total_cmp(a));
    let slow = &sorted[..(sorted.len() / 100).max(1)];
    let mean = |list: &[f32]| list.iter().sum::<f32>() / list.len() as f32;
    (mean(&sorted), mean(slow), sorted[0])
}

fn thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut text = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            text.push(' ');
        }
        text.push(digit);
    }
    text
}

fn title(ui: &mut egui::Ui, text: &str) {
    ui.add_space(6.0);
    ui.label(RichText::new(text).strong().color(Color32::from_rgb(110, 225, 240)));
}

/// As the game wants it, on or off.
fn switch(ui: &mut egui::Ui, name: &str, value: &mut Option<bool>) {
    ui.horizontal(|ui| {
        for (choice, label) in [(None, "Z gry"), (Some(true), "Tak"), (Some(false), "Nie")] {
            ui.selectable_value(value, choice, label);
        }
        ui.label(name);
    });
}

/// Off, the game's own value counts.
fn slider(ui: &mut egui::Ui, name: &str, value: &mut Option<f32>, start: f32, range: std::ops::RangeInclusive<f32>) {
    ui.horizontal(|ui| {
        let mut on = value.is_some();
        if ui.checkbox(&mut on, "").changed() {
            *value = on.then_some(start);
        }
        let mut shown = value.unwrap_or(start);
        let moved = ui.add_enabled(on, egui::Slider::new(&mut shown, range)).changed();
        if moved && on {
            *value = Some(shown);
        }
        ui.label(name);
    });
}

fn log_lines(ui: &mut egui::Ui, log: &EngineLog) {
    ui.horizontal(|ui| {
        let count = |level| log.entries.iter().filter(|e| e.level == level).count();
        ui.label(format!("Błędy: {}, ostrzeżenia: {}", count(LogLevel::Error), count(LogLevel::Warn)));
        if ui.button("Kopiuj").clicked() {
            let lines: Vec<String> = log.entries.iter().map(|e| format!("{:.1} [{}] {}", e.seconds, e.source, e.message)).collect();
            ui.ctx().copy_text(lines.join("\n"));
        }
    });
    for entry in log.entries.iter().rev().take(80) {
        let color = match entry.level {
            LogLevel::Info => Color32::from_rgb(205, 214, 224),
            LogLevel::Warn => Color32::from_rgb(245, 194, 66),
            LogLevel::Error => Color32::from_rgb(242, 95, 92),
        };
        let text = format!("{:.1} [{}] {}", entry.seconds, entry.source, entry.message);
        ui.add(egui::Label::new(RichText::new(text).size(12.0).color(color)).wrap());
    }
}

fn graph(painter: &egui::Painter, rect: Rect, frames: &VecDeque<f32>) {
    painter.rect_filled(rect, 3.0, Color32::from_black_alpha(170));
    const TOP: f32 = 50.0;
    for (ms, name) in [(16.7, "60"), (33.3, "30")] {
        let y = rect.bottom() - rect.height() * ms / TOP;
        painter.hline(rect.x_range(), y, Stroke::new(1.0, Color32::from_white_alpha(60)));
        painter.text(Pos2::new(rect.right() - 2.0, y), Align2::RIGHT_BOTTOM, name, FontId::proportional(10.0), Color32::from_white_alpha(150));
    }
    let bars = (rect.width() / 2.0) as usize;
    for (i, ms) in frames.iter().rev().take(bars).enumerate() {
        let color = match *ms {
            ms if ms < 17.5 => Color32::from_rgb(90, 220, 110),
            ms if ms < 34.0 => Color32::from_rgb(240, 205, 70),
            _ => Color32::from_rgb(240, 90, 70),
        };
        let x = rect.right() - 1.0 - i as f32 * 2.0;
        painter.vline(x, rect.bottom() - rect.height() * (ms / TOP).min(1.0)..=rect.bottom(), Stroke::new(1.5, color));
    }
}

/// Text on a dark ground, standing on `at`.
fn boxed(painter: &egui::Painter, at: Pos2, text: &str) -> Rect {
    let galley = painter.layout_no_wrap(text.to_string(), FontId::proportional(12.0), Color32::WHITE);
    let rect = Align2::LEFT_BOTTOM.anchor_size(at + vec2(4.0, -4.0), galley.size());
    painter.rect_filled(rect.expand(4.0), 3.0, Color32::from_black_alpha(170));
    painter.galley(rect.min, galley, Color32::WHITE);
    rect.expand(4.0)
}

fn outlined(painter: &egui::Painter, at: Pos2, text: &str, size: f32, color: Color32) {
    painter.text(at + vec2(1.0, 1.0), Align2::CENTER_CENTER, text, FontId::proportional(size), Color32::BLACK);
    painter.text(at, Align2::CENTER_CENTER, text, FontId::proportional(size), color);
}

fn box_edges(center: Vec3, half: Vec3) -> impl Iterator<Item = [Vec3; 2]> {
    let corner = move |i: u32| {
        let side = |bit: u32| if i & bit != 0 { 1.0 } else { -1.0 };
        center + half * Vec3::new(side(1), side(2), side(4))
    };
    (0..8u32).flat_map(move |i| [1, 2, 4].into_iter().filter(move |bit| i & bit == 0).map(move |bit| [corner(i), corner(i | bit)]))
}

/// Where a place of the world lies on the screen.
struct Eye {
    at: Vec3,
    turn: Quat,
    near: f32,
    /// Points of the screen for something a metre big and a metre away.
    scale: f32,
    middle: Pos2,
}

impl Eye {
    fn new(camera: &CameraView, screen: Rect) -> Self {
        Self {
            at: camera.position,
            turn: camera.rotation.inverse(),
            near: camera.near_plane.max(0.05),
            scale: 0.5 * screen.height() / (camera.fov_deg.to_radians() * 0.5).tan(),
            middle: screen.center(),
        }
    }

    fn on_screen(&self, seen: Vec3) -> Pos2 {
        self.middle + vec2(seen.x, -seen.y) * self.scale / -seen.z
    }

    fn point(&self, p: Vec3) -> Option<Pos2> {
        let seen = self.turn * (p - self.at);
        (seen.z < -self.near).then(|| self.on_screen(seen))
    }

    /// The part of a line that lies in front of the camera.
    fn line(&self, a: Vec3, b: Vec3) -> Option<[Pos2; 2]> {
        let (mut a, mut b) = (self.turn * (a - self.at), self.turn * (b - self.at));
        if a.z > b.z {
            std::mem::swap(&mut a, &mut b);
        }
        if a.z > -self.near {
            return None;
        }
        if b.z > -self.near {
            b = a.lerp(b, (-self.near - a.z) / (b.z - a.z));
        }
        Some([self.on_screen(a), self.on_screen(b)])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(menu: &mut DebugMenu, ctx: &egui::Context, events: Vec<egui::Event>) -> (bool, String) {
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 620.0));
        let raw = egui::RawInput { screen_rect: Some(screen), events, ..Default::default() };
        let mut takes = false;
        let mut output = ctx.run_ui(raw, |ui| {
            takes = menu.takes(ui.ctx());
            menu.draw(ui.ctx(), &EngineLog::default(), "60 FPS");
        });
        output.textures_delta.clear();
        let text: Vec<String> = output
            .shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Text(text) => Some(text.galley.text().to_string()),
                _ => None,
            })
            .collect();
        (takes, text.join("\n"))
    }

    fn click(at: Pos2, pressed: bool) -> Vec<egui::Event> {
        let button = egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        vec![egui::Event::PointerMoved(at), button]
    }

    #[test]
    fn the_button_opens_every_page_and_keeps_its_taps_from_the_game() {
        let ctx = egui::Context::default();
        let mut menu = DebugMenu::default();
        menu.facts.wire = true;
        for _ in 0..2 {
            frame(&mut menu, &ctx, vec![]);
        }
        let button = menu.at.unwrap();
        assert!(frame(&mut menu, &ctx, click(button, true)).0);
        assert!(frame(&mut menu, &ctx, click(button, false)).0, "letting go is the menu's too");
        assert!(menu.is_open());
        assert!(!frame(&mut menu, &ctx, click(Pos2::new(300.0, 600.0), true)).0, "beside it the game goes on");
        frame(&mut menu, &ctx, click(Pos2::new(300.0, 600.0), false));
        menu.set_tools(vec![Tool { section: "Pogoda".into(), label: "Śnieg".into(), kind: ToolKind::Switch(false) }]);
        for ((tab, name), expected) in TABS.into_iter().zip([
            "Bez światła (unlit)", "Kości postaci", "Ukryj", "Poświata (bloom)", "Moc słońca", "Swobodna kamera",
            "Zatrzymaj grę", "Pomiar 10 s", "Śnieg", "Błędy: 0",
        ]) {
            menu.tab = tab;
            frame(&mut menu, &ctx, vec![]);
            let text = frame(&mut menu, &ctx, vec![]).1;
            assert!(text.contains(name) && text.contains(expected), "{name}: {expected} is missing in {text}");
        }
    }

    #[test]
    fn the_game_stands_goes_on_by_a_frame_and_goes_faster() {
        let mut menu = DebugMenu::default();
        assert_eq!(menu.game_time(0.02), 0.02);
        assert_eq!(menu.scene_time(7.0), 7.0);
        menu.paused = true;
        assert_eq!(menu.scene_time(8.0), 8.0);
        assert_eq!(menu.game_time(0.02), 0.0);
        assert_eq!(menu.scene_time(9.0), 8.0, "the waves stand too");
        menu.steps = 1;
        assert!(menu.game_time(0.02) > 0.0 && menu.game_time(0.02) == 0.0);
        (menu.paused, menu.speed) = (false, 3.0);
        assert!((menu.game_time(0.01) - 0.03).abs() < 1e-6);
    }

    #[test]
    fn a_measurement_ends_with_a_report() {
        let mut menu = DebugMenu { measured: Some(Measurement::default()), ..Default::default() };
        for i in 0..1100 {
            menu.frame(if i % 100 == 0 { 0.05 } else { 0.01 }, [1.0, 2.0, 0.5, 3.0]);
        }
        assert!(menu.measured.is_none());
        assert!(menu.result.contains("20.0 FPS w najgorszym 1%"), "{}", menu.result);
        assert!(menu.result.contains("logika 1.0 ms"), "{}", menu.result);
        assert_eq!(thousands(1234567), "1 234 567");
    }

    #[test]
    fn overlays_lie_where_the_scene_is() {
        let camera = CameraView { position: Vec3::new(0.0, 0.0, 10.0), rotation: Quat::IDENTITY, fov_deg: 90.0, near_plane: 0.1, far_plane: 100.0 };
        let eye = Eye::new(&camera, Rect::from_min_size(Pos2::ZERO, vec2(200.0, 100.0)));
        assert_eq!(eye.point(Vec3::ZERO), Some(Pos2::new(100.0, 50.0)));
        // The upper edge at 45 degrees.
        assert!(eye.point(Vec3::new(0.0, 10.0, 0.0)).unwrap().y.abs() < 0.01);
        assert_eq!(eye.point(Vec3::new(0.0, 0.0, 20.0)), None);
        assert!(eye.line(Vec3::ZERO, Vec3::new(0.0, 1.0, 20.0)).is_some());
        assert_eq!(box_edges(Vec3::ZERO, Vec3::ONE).count(), 12);
    }

    #[test]
    fn the_tester_changes_the_picture_only_for_a_moment() {
        let mut world = World::new("Look");
        let mut menu = DebugMenu::default();
        menu.look = Look { fog: Some(false), exposure: Some(2.0), ..Default::default() };
        let before = menu.dress(&mut world);
        assert_eq!((world.environment.post_process.exposure_ev, world.environment.height_fog.density), (2.0, 0.0));
        world.environment = before;
        assert_ne!(world.environment.post_process.exposure_ev, 2.0);
    }
}
