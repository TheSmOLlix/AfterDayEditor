use ad_core::Color;
use serde::{Deserialize, Serialize};

use crate::component::SceneComponent;

/// Maximum number of Water/Lava/Obsidian color volumes passed to the ocean shader.
pub const MAX_WATER_VOLUMES: usize = 32;

/// 1:1 port of Godot's `water_color_volume.gd` region (box or ellipsoid tint / lava / obsidian).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WaterColorVolume {
    /// World-space center `(x, y, z)`.
    pub center: [f32; 3],
    /// `0.0` = box, `1.0` = ellipsoid/sphere.
    #[serde(default)]
    pub shape: f32,
    /// World-space half extents `(hx, hy, hz)`.
    pub half_extents: [f32; 3],
    /// Edge blend distance in meters.
    #[serde(default = "default_edge_fade")]
    pub edge_fade: f32,
    /// Inverse rotation quaternion `(x, y, z, w)` (world -> local).
    #[serde(default = "default_quat")]
    pub inv_rot: [f32; 4],
    /// Shallow water color `(r, g, b)` and color blend strength `(a)`.
    #[serde(default = "default_vol_shallow")]
    pub shallow_color: [f32; 4],
    /// Deep water color `(r, g, b)` and foam blend strength `(a)`.
    #[serde(default = "default_vol_deep")]
    pub deep_color: [f32; 4],
    /// Foam color `(r, g, b, a)`.
    #[serde(default = "default_vol_foam")]
    pub foam_color: [f32; 4],
    /// `x` = lava amount (0..1), `yz` = flow direction XZ, `w` = flow speed.
    #[serde(default)]
    pub lava: [f32; 4],
    /// `x` = obsidian amount (0..1).
    #[serde(default)]
    pub obsidian: [f32; 4],
}

fn default_edge_fade() -> f32 {
    3.5
}
fn default_quat() -> [f32; 4] {
    [0.0, 0.0, 0.0, 1.0]
}
fn default_vol_shallow() -> [f32; 4] {
    [0.18, 0.85, 0.48, 1.0]
}
fn default_vol_deep() -> [f32; 4] {
    [0.04, 0.34, 0.24, 0.85]
}
fn default_vol_foam() -> [f32; 4] {
    [0.82, 1.0, 0.88, 1.0]
}

/// 1:1 port of Godot's `Ocan.gdshader` + `OceanWaves.gd` surface component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OceanComponent {
    pub scene: SceneComponent,
    pub size: f32,
    pub shallow_color: Color,
    pub deep_color: Color,
    pub foam_color: Color,
    pub wave_speed: f32,
    pub wave_scale: f32,
    pub wave_amp: f32,
    pub opacity: f32,
    pub caustic_strength: f32,
    pub foam_strength: f32,
    #[serde(default = "default_max_depth")]
    pub max_depth: f32,
    #[serde(default = "default_foam_width")]
    pub foam_width: f32,
    /// Optional island center (XZ) and radius used as fallback when no depth buffer is bound.
    #[serde(default = "default_shore_center")]
    pub shore_center: [f32; 2],
    #[serde(default = "default_shore_radius")]
    pub shore_radius: f32,
    /// Optional single lava zone center (XZ) and radius (legacy fallback).
    #[serde(default)]
    pub lava_center: [f32; 2],
    #[serde(default)]
    pub lava_radius: f32,
    /// Lava & obsidian material parameters matching `Main.scn`'s `ShaderMaterial_57qmd`.
    #[serde(default = "default_lava_glow")]
    pub lava_glow: f32,
    #[serde(default = "default_lava_noise_scale")]
    pub lava_noise_scale: f32,
    #[serde(default = "default_obsidian_scale")]
    pub obsidian_scale: f32,
    /// All water/swamp/lava/obsidian volumes active in this ocean.
    #[serde(default)]
    pub volumes: Vec<WaterColorVolume>,
    /// Boats whose inside is dry: x, z, and the cosine and sine of their heading.
    #[serde(skip)]
    pub hulls: Vec<[f32; 4]>,
}

/// How many dry hulls the ocean shader takes.
pub const MAX_HULLS: usize = 8;

/// The waves as they were drawn last, so that what floats can follow them.
#[derive(Debug, Clone, Default)]
pub struct Sea {
    pub time: f32,
    pub amp: f32,
    pub center: [f32; 2],
    /// Half the size of the square with waves; its mask covers the same size.
    pub half: f32,
    pub mask_center: [f32; 2],
    /// 255 is open water, 0 land. As many rows as columns.
    pub mask: Vec<u8>,
}

static SEA: std::sync::RwLock<Option<Sea>> = std::sync::RwLock::new(None);

impl Sea {
    pub fn update(change: impl FnOnce(&mut Sea)) {
        if let Ok(mut sea) = SEA.write() {
            change(sea.get_or_insert_with(Sea::default));
        }
    }

    /// How high the water stands above its level at a place, 0 before anything was drawn.
    pub fn height_now(x: f32, z: f32) -> f32 {
        SEA.read()
            .ok()
            .and_then(|sea| sea.as_ref().map(|sea| sea.height_at(x, z)))
            .unwrap_or(0.0)
    }

    /// The same waves as `wave_h` in ocean.wgsl.
    pub fn height_at(&self, x: f32, z: f32) -> f32 {
        let far = (x - self.center[0]).abs().max((z - self.center[1]).abs());
        let k = ((far - self.half * 0.6) / (self.half * 0.4).max(0.001)).clamp(0.0, 1.0);
        let edge = 1.0 - k * k * (3.0 - 2.0 * k);
        if edge <= 0.0 {
            return 0.0;
        }
        let t = self.time;
        let wave = (x * 0.35 + z * 0.2 + t * 0.9).sin()
            + 0.6 * (z * 0.5 - x * 0.3 + t * 1.1).sin()
            + 0.25 * ((x + z) * 0.9 + t * 1.6).sin()
            + 0.1 * (x * 1.7 - z * 1.3 + t * 2.3).sin();
        self.amp * edge * self.open_water(x, z) * (1.0 + wave / 1.95)
    }

    fn open_water(&self, x: f32, z: f32) -> f32 {
        let n = self.mask.len().isqrt();
        if n < 2 {
            return 1.0;
        }
        let last = (n - 1) as f32;
        let at = |p: f32, c: f32| {
            ((p - c + self.half) / (2.0 * self.half) * n as f32 - 0.5).clamp(0.0, last)
        };
        let (fx, fz) = (at(x, self.mask_center[0]), at(z, self.mask_center[1]));
        let (i, j) = (fx as usize, fz as usize);
        let value = |i: usize, j: usize| {
            f32::from(self.mask[j.min(n - 1) * n + i.min(n - 1)]) / 255.0
        };
        let (tx, tz) = (fx - i as f32, fz - j as f32);
        let near = value(i, j) * (1.0 - tx) + value(i + 1, j) * tx;
        let next = value(i, j + 1) * (1.0 - tx) + value(i + 1, j + 1) * tx;
        near * (1.0 - tz) + next * tz
    }
}

fn default_max_depth() -> f32 {
    3.0
}
fn default_foam_width() -> f32 {
    0.25
}
fn default_shore_center() -> [f32; 2] {
    [0.0, 0.0]
}
fn default_shore_radius() -> f32 {
    28.0
}
fn default_lava_glow() -> f32 {
    3.0
}
fn default_lava_noise_scale() -> f32 {
    0.22
}
fn default_obsidian_scale() -> f32 {
    0.32
}

impl Default for OceanComponent {
    fn default() -> Self {
        Self {
            scene: SceneComponent::default(),
            size: 2048.0,
            shallow_color: Color::rgb(0.083563, 0.459852, 0.442345),
            deep_color: Color::rgb(0.106419, 0.449624, 0.770516),
            foam_color: Color::rgb(1.0, 1.0, 1.0),
            wave_speed: 1.0,
            wave_scale: 1.0,
            wave_amp: 0.28,
            opacity: 0.88,
            caustic_strength: 0.35,
            foam_strength: 0.85,
            max_depth: 3.0,
            foam_width: 0.25,
            shore_center: [0.0, 0.0],
            shore_radius: 28.0,
            lava_center: [0.0, 0.0],
            lava_radius: 0.0,
            lava_glow: 3.0,
            lava_noise_scale: 0.22,
            obsidian_scale: 0.32,
            volumes: Vec::new(),
            hulls: Vec::new(),
        }
    }
}

impl OceanComponent {
    /// Exact CPU mirror of `OceanWaves.wave_h` (`ocean_waves.gd`) and `Ocan.gdshader`.
    #[inline]
    pub fn wave_h(x: f32, z: f32, t: f32) -> f32 {
        let h = (x * 0.35 + z * 0.2 + t * 0.9).sin()
            + 0.6 * (z * 0.5 - x * 0.3 + t * 1.1).sin()
            + 0.25 * ((x + z) * 0.9 + t * 1.6).sin()
            + 0.1 * (x * 1.7 - z * 1.3 + t * 2.3).sin();
        h / 1.95
    }

    /// World-space Y offset relative to the ocean actor's base Y position (`wave_amp * (1 + wave_h)`).
    pub fn wave_offset(&self, x: f32, z: f32, time_sec: f32) -> f32 {
        let amp = self.wave_amp.max(0.0);
        if amp <= 1e-5 {
            return 0.0;
        }
        let t = time_sec * self.wave_speed;
        amp * (1.0 + Self::wave_h(x, z, t))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wave_offset_is_bounded_and_animates() {
        let ocean = OceanComponent::default();
        let a = ocean.wave_offset(10.0, -5.0, 0.0);
        let b = ocean.wave_offset(10.0, -5.0, 1.25);
        assert!(a >= 0.0 && a <= ocean.wave_amp * 2.0 + 1e-5);
        assert!(b >= 0.0 && b <= ocean.wave_amp * 2.0 + 1e-5);
        assert!((a - b).abs() > 1e-3, "wave should move over time");

        let flat = OceanComponent {
            wave_amp: 0.0,
            ..Default::default()
        };
        assert_eq!(flat.wave_offset(3.0, 4.0, 2.0), 0.0);
    }

    #[test]
    fn waves_stop_at_the_shore_and_at_the_edge() {
        let mut sea = super::Sea {
            time: 3.0,
            amp: 0.28,
            half: 120.0,
            mask: vec![255; 96 * 96],
            ..Default::default()
        };
        let open = sea.height_at(10.0, -5.0);
        assert!((0.0..=0.56).contains(&open) && open > 0.0, "{open}");
        assert_eq!(sea.height_at(130.0, 0.0), 0.0);
        sea.mask.fill(0);
        assert_eq!(sea.height_at(10.0, -5.0), 0.0);
    }
}
