mod fast_map;
pub mod files;
pub mod notes;
pub mod tasks;
pub mod wine;

pub use fast_map::{FastMap, FastSet};
pub use glam::{EulerRot, Mat3, Mat4, Quat, Vec2, Vec3, Vec4};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// The number of this engine, counted in hexadecimal: one more with every change that is sent
/// out. (Cargo, Android and the games on it want decimal versions and keep their own.)
pub const ENGINE_VERSION: u32 = 0x22;

/// As it is shown: "0x1B".
pub fn engine_version() -> String {
    format!("0x{ENGINE_VERSION:02X}")
}

/// Unique identifier for Actors, Components, and Worlds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct EntityId(pub Uuid);

impl EntityId {
    pub fn new() -> Self {
        Self(Uuid::new_v4())
    }
}

impl Default for EntityId {
    fn default() -> Self {
        Self::new()
    }
}

/// Linear RGBA color representation.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Color {
    pub const WHITE: Self = Self::rgb(1.0, 1.0, 1.0);
    pub const BLACK: Self = Self::rgb(0.0, 0.0, 0.0);

    /// The same colour for calculations with light, from the numbers seen on a screen (sRGB).
    pub fn to_linear(self) -> Self {
        let f = |c: f32| {
            if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
        };
        Self { r: f(self.r), g: f(self.g), b: f(self.b), a: self.a }
    }

    pub const fn rgb(r: f32, g: f32, b: f32) -> Self {
        Self { r, g, b, a: 1.0 }
    }

    pub const fn rgba(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }

    pub fn to_array(self) -> [f32; 4] {
        [self.r, self.g, self.b, self.a]
    }

    pub fn to_rgb_array(self) -> [f32; 3] {
        [self.r, self.g, self.b]
    }
}

impl Default for Color {
    fn default() -> Self {
        Self::WHITE
    }
}

/// 3D spatial transform with Euler degree convenience helpers (UE5-style Pitch/Yaw/Roll).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Transform {
    pub position: Vec3,
    /// Euler angles in degrees: X = Pitch, Y = Yaw, Z = Roll.
    pub rotation_deg: Vec3,
    pub scale: Vec3,
}

impl Transform {
    pub const IDENTITY: Self = Self {
        position: Vec3::ZERO,
        rotation_deg: Vec3::ZERO,
        scale: Vec3::ONE,
    };

    pub fn from_position(position: Vec3) -> Self {
        Self {
            position,
            ..Self::IDENTITY
        }
    }

    pub fn from_pos_rot_scale(position: Vec3, rotation_deg: Vec3, scale: Vec3) -> Self {
        Self {
            position,
            rotation_deg,
            scale,
        }
    }

    pub fn rotation_quat(&self) -> Quat {
        // Most things are not turned at all.
        if self.rotation_deg == Vec3::ZERO {
            return Quat::IDENTITY;
        }
        Quat::from_euler(
            glam::EulerRot::YXZ,
            self.rotation_deg.y.to_radians(),
            self.rotation_deg.x.to_radians(),
            self.rotation_deg.z.to_radians(),
        )
    }

    pub fn to_matrix(&self) -> Mat4 {
        Mat4::from_scale_rotation_translation(self.scale, self.rotation_quat(), self.position)
    }

    pub fn forward(&self) -> Vec3 {
        self.rotation_quat() * Vec3::NEG_Z
    }

    pub fn right(&self) -> Vec3 {
        self.rotation_quat() * Vec3::X
    }

    pub fn up(&self) -> Vec3 {
        self.rotation_quat() * Vec3::Y
    }
}

impl Default for Transform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

/// Snapshot of keyboard/mouse input state readable by both Editor camera and Lua scripts.
#[derive(Debug, Clone, Default)]
pub struct InputState {
    pub pressed_keys: std::collections::HashSet<String>,
    pub mouse_delta: Vec2,
    pub scroll_delta: f32,
    /// How far a thumb pushes the stick on the screen: x to the right, y away from the player.
    /// Never longer than 1.
    pub stick: Vec2,
}

impl InputState {
    pub fn set_key(&mut self, key: &str, down: bool) {
        let normalized = key.to_ascii_uppercase();
        if down {
            self.pressed_keys.insert(normalized);
        } else {
            self.pressed_keys.remove(&normalized);
        }
    }

    pub fn is_key_down(&self, key: &str) -> bool {
        self.pressed_keys.contains(&key.to_ascii_uppercase())
    }

    pub fn clear_frame_deltas(&mut self) {
        self.mouse_delta = Vec2::ZERO;
        self.scroll_delta = 0.0;
    }
}

/// Engine log severity and entry stored for the Editor Output Log panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogLevel {
    Info,
    Warn,
    Error,
}

#[derive(Debug, Clone)]
pub struct LogEntry {
    /// When it happened, in seconds since the first entry of this program.
    pub seconds: f32,
    pub level: LogLevel,
    pub source: String,
    pub message: String,
}

/// The game is played with fingers on a screen.
pub fn by_touch() -> bool {
    #[cfg(target_arch = "wasm32")]
    {
        static COARSE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *COARSE.get_or_init(|| {
            web_sys::window()
                .and_then(|window| window.match_media("(pointer: coarse)").ok().flatten())
                .is_some_and(|query| query.matches())
        })
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        cfg!(target_os = "android") || TOUCHED.load(std::sync::atomic::Ordering::Relaxed)
    }
}

#[cfg(not(target_arch = "wasm32"))]
static TOUCHED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// A computer has fingers on its screen, or somebody took up the mouse again.
#[cfg(not(target_arch = "wasm32"))]
pub fn set_by_touch(on: bool) {
    TOUCHED.store(on, std::sync::atomic::Ordering::Relaxed);
}

#[derive(Debug, Default, Clone)]
pub struct EngineLog {
    pub entries: Vec<LogEntry>,
    /// How many entries were ever written, with those that are gone.
    pub pushed: u64,
}

impl EngineLog {
    pub fn push(&mut self, level: LogLevel, source: impl Into<String>, message: impl Into<String>) {
        if self.entries.len() >= 500 {
            self.entries.drain(..100);
        }
        static START: std::sync::OnceLock<web_time::Instant> = std::sync::OnceLock::new();
        let start = START.get_or_init(web_time::Instant::now);
        self.pushed += 1;
        self.entries.push(LogEntry {
            seconds: start.elapsed().as_secs_f32(),
            level,
            source: source.into(),
            message: message.into(),
        });
    }

    pub fn info(&mut self, source: impl Into<String>, message: impl Into<String>) {
        self.push(LogLevel::Info, source, message);
    }

    pub fn warn(&mut self, source: impl Into<String>, message: impl Into<String>) {
        self.push(LogLevel::Warn, source, message);
    }

    pub fn error(&mut self, source: impl Into<String>, message: impl Into<String>) {
        self.push(LogLevel::Error, source, message);
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_engine_is_counted_in_hexadecimal() {
        let shown = engine_version();
        assert_eq!(u32::from_str_radix(shown.strip_prefix("0x").unwrap(), 16), Ok(ENGINE_VERSION));
        assert_eq!(shown, shown.to_uppercase().replace("0X", "0x"));
    }

    #[test]
    fn transform_matrix_preserves_translation_and_scale() {
        let t = Transform::from_pos_rot_scale(
            Vec3::new(3.0, 4.0, -5.0),
            Vec3::new(0.0, 90.0, 0.0),
            Vec3::new(2.0, 2.0, 2.0),
        );
        let m = t.to_matrix();
        let origin = m.transform_point3(Vec3::ZERO);
        assert!((origin - Vec3::new(3.0, 4.0, -5.0)).length() < 1e-5);
        assert!((t.forward() - Vec3::NEG_X).length() < 1e-4);
    }

    #[test]
    fn input_state_tracks_case_insensitive_keys() {
        let mut input = InputState::default();
        input.set_key("w", true);
        assert!(input.is_key_down("W"));
        input.set_key("W", false);
        assert!(!input.is_key_down("w"));
    }
}
