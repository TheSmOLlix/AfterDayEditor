use ad_core::{Color, Vec3};
use serde::{Deserialize, Serialize};

/// Supported tone mapping operators in AfterDay's HDR pipeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TonemapMode {
    AcesFilmic,
    AgX,
    Neutral,
    /// The filmic curve of John Hable, as Godot has it.
    Filmic,
}

impl TonemapMode {
    pub const ALL: [TonemapMode; 4] = [
        TonemapMode::AcesFilmic,
        TonemapMode::AgX,
        TonemapMode::Neutral,
        TonemapMode::Filmic,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::AcesFilmic => "ACES Filmic",
            Self::AgX => "AgX",
            Self::Neutral => "Neutral",
            Self::Filmic => "Filmic",
        }
    }

    pub fn as_u32(self) -> u32 {
        match self {
            Self::AcesFilmic => 0,
            Self::AgX => 1,
            Self::Neutral => 2,
            Self::Filmic => 3,
        }
    }
}

/// Light, sky and fog by the formulas of Godot's procedural sky, for worlds that come from there.
/// The tints of the atmosphere are then plain sRGB colours: `zenith_tint`, `horizon_tint` and
/// `ground_albedo` are the top, the horizon and the bottom of the sky.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ClassicLight {
    /// How much of the sky's light falls on everything.
    pub ambient: f32,
    /// How much of the sky's colour the distant fog takes.
    pub aerial_perspective: f32,
    /// Haze that the sun lights up.
    pub haze_density: f32,
    pub haze_color: Color,
    pub haze_anisotropy: f32,
    pub haze_ambient: f32,
    /// How much of the sun gets into haze and mist: less under thick clouds.
    pub haze_sun: f32,
    /// A box of mist.
    pub mist_center: Vec3,
    pub mist_half: Vec3,
    pub mist_density: f32,
    pub mist_falloff: f32,
    pub mist_edge: f32,
    pub mist_color: Color,
    pub mist_glow: Color,
    /// Snow on the landscape around a place, from 0 to 1.
    pub snow_center: Vec3,
    pub snow: f32,
    /// Boot prints in the snow: x, y, z, heading in radians and how clear each is.
    #[serde(skip)]
    pub prints: Vec<[f32; 5]>,
    /// Width and length of a print.
    #[serde(skip)]
    pub print_size: [f32; 2],
}

impl Default for ClassicLight {
    fn default() -> Self {
        Self {
            ambient: 1.0,
            aerial_perspective: 0.0,
            haze_density: 0.0,
            haze_color: Color::WHITE,
            haze_anisotropy: 0.2,
            haze_ambient: 0.0,
            haze_sun: 1.0,
            mist_center: Vec3::ZERO,
            mist_half: Vec3::ONE,
            mist_density: 0.0,
            mist_falloff: 0.0,
            mist_edge: 0.1,
            mist_color: Color::WHITE,
            mist_glow: Color::rgb(0.0, 0.0, 0.0),
            snow_center: Vec3::ZERO,
            snow: 0.0,
            prints: Vec::new(),
            print_size: [0.4, 0.58],
        }
    }
}

/// Procedural Rayleigh + Mie sky atmosphere settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AtmosphereSettings {
    pub sun_elevation_deg: f32,
    pub sun_azimuth_deg: f32,
    pub rayleigh_scale: f32,
    pub mie_scale: f32,
    pub mie_anisotropy: f32,
    pub sky_intensity: f32,
    pub zenith_tint: Color,
    pub horizon_tint: Color,
    pub ground_albedo: Color,
}

impl Default for AtmosphereSettings {
    fn default() -> Self {
        Self {
            sun_elevation_deg: 28.0,
            sun_azimuth_deg: 38.0,
            rayleigh_scale: 1.0,
            mie_scale: 0.85,
            mie_anisotropy: 0.78,
            sky_intensity: 1.35,
            zenith_tint: Color::rgb(0.14, 0.36, 0.78),
            horizon_tint: Color::rgb(0.62, 0.78, 0.96),
            ground_albedo: Color::rgb(0.16, 0.15, 0.14),
        }
    }
}

impl AtmosphereSettings {
    /// Unit vector pointing from scene toward the sun.
    pub fn sun_direction(&self) -> Vec3 {
        let elev = self.sun_elevation_deg.to_radians();
        let azim = self.sun_azimuth_deg.to_radians();
        Vec3::new(elev.cos() * azim.sin(), elev.sin(), elev.cos() * azim.cos()).normalize()
    }
}

/// Exponential height fog parameters inspired by UE5 ExponentialHeightFog.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HeightFogSettings {
    pub enabled: bool,
    pub density: f32,
    pub height_falloff: f32,
    pub base_height: f32,
    pub max_opacity: f32,
    pub inscattering_color: Color,
    pub directional_inscattering_exponent: f32,
    pub directional_inscattering_color: Color,
}

impl Default for HeightFogSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            density: 0.012,
            height_falloff: 0.14,
            base_height: 0.0,
            max_opacity: 0.92,
            inscattering_color: Color::rgb(0.55, 0.68, 0.86),
            directional_inscattering_exponent: 6.0,
            directional_inscattering_color: Color::rgb(1.0, 0.86, 0.68),
        }
    }
}

fn default_true() -> bool {
    true
}

/// Post-processing stack settings (SSAO, Bloom, ACES/AgX Tonemap, Vignette, Grain, TAA).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PostProcessSettings {
    pub tonemap: TonemapMode,
    pub exposure_ev: f32,
    pub contrast: f32,
    pub saturation: f32,
    pub bloom_enabled: bool,
    pub bloom_threshold: f32,
    pub bloom_intensity: f32,
    pub ssao_enabled: bool,
    pub ssao_radius: f32,
    pub ssao_intensity: f32,
    pub vignette_intensity: f32,
    pub chromatic_aberration: f32,
    pub film_grain: f32,
    #[serde(default = "default_true")]
    pub taa_enabled: bool,
    /// No stairs along edges: by averaging frames where `taa_enabled` allows it, else within the
    /// picture. Off, neither happens.
    #[serde(default = "default_true")]
    pub smooth_edges: bool,
    /// Draws the picture in about this many rows of big square pixels. 0 keeps full resolution.
    #[serde(default)]
    pub pixel_rows: u32,
    /// Shades per colour channel, like on an old screen. 0 or 1 keeps all of them.
    #[serde(default)]
    pub color_levels: u32,
    /// Hides the steps between those shades with a dot pattern (0 = hard steps, 1 = smooth).
    #[serde(default)]
    pub dithering: f32,
    /// Bulges the picture like a wide lens (0 = flat).
    #[serde(default)]
    pub lens_distortion: f32,
    #[serde(default = "default_true")]
    pub ssr_enabled: bool,
    #[serde(default = "default_true")]
    pub contact_shadows: bool,
    #[serde(default = "default_true")]
    pub volumetrics: bool,
    #[serde(default = "default_true")]
    pub probes: bool,
}

impl Default for PostProcessSettings {
    fn default() -> Self {
        Self {
            tonemap: TonemapMode::AcesFilmic,
            exposure_ev: 0.15,
            contrast: 1.04,
            saturation: 1.06,
            bloom_enabled: true,
            bloom_threshold: 1.15,
            bloom_intensity: 0.32,
            ssao_enabled: true,
            ssao_radius: 0.85,
            ssao_intensity: 1.15,
            vignette_intensity: 0.22,
            chromatic_aberration: 0.0012,
            film_grain: 0.015,
            taa_enabled: true,
            smooth_edges: true,
            pixel_rows: 0,
            color_levels: 0,
            dithering: 0.0,
            lens_distortion: 0.0,
            ssr_enabled: true,
            contact_shadows: true,
            volumetrics: true,
            probes: true,
        }
    }
}

/// How hard the picture is allowed to work on this computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum GraphicsQuality {
    Low,
    Medium,
    High,
    Ultra,
}

impl GraphicsQuality {
    pub const ALL: [Self; 4] = [Self::Low, Self::Medium, Self::High, Self::Ultra];

    pub fn parse(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "low" | "niskie" => Some(Self::Low),
            "medium" | "srednie" | "średnie" => Some(Self::Medium),
            "high" | "wysokie" => Some(Self::High),
            "ultra" => Some(Self::Ultra),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Ultra => "ultra",
        }
    }
}

impl PostProcessSettings {
    /// Turns bloom, SSAO, TAA and the cheap extras on or off for a quality preset.
    pub fn apply_quality(&mut self, quality: GraphicsQuality) {
        match quality {
            GraphicsQuality::Low => {
                self.bloom_enabled = false;
                self.ssao_enabled = false;
                self.taa_enabled = false;
                self.ssr_enabled = false;
                self.contact_shadows = false;
                self.volumetrics = false;
                self.probes = false;
                self.film_grain = 0.0;
                self.chromatic_aberration = 0.0;
                self.vignette_intensity = 0.0;
            }
            GraphicsQuality::Medium => {
                self.bloom_enabled = true;
                self.bloom_intensity = 0.22;
                self.ssao_enabled = false;
                self.taa_enabled = true;
                self.ssr_enabled = false;
                self.contact_shadows = true;
                self.volumetrics = false;
                self.probes = true;
                self.film_grain = 0.008;
                self.chromatic_aberration = 0.0;
            }
            GraphicsQuality::High => {
                *self = Self {
                    pixel_rows: self.pixel_rows,
                    color_levels: self.color_levels,
                    dithering: self.dithering,
                    lens_distortion: self.lens_distortion,
                    exposure_ev: self.exposure_ev,
                    contrast: self.contrast,
                    saturation: self.saturation,
                    tonemap: self.tonemap,
                    smooth_edges: self.smooth_edges,
                    ..Self::default()
                };
            }
            GraphicsQuality::Ultra => {
                self.bloom_enabled = true;
                self.bloom_intensity = 0.4;
                self.ssao_enabled = true;
                self.ssao_radius = 1.05;
                self.ssao_intensity = 1.25;
                self.taa_enabled = true;
                self.film_grain = 0.015;
                self.chromatic_aberration = 0.0012;
                self.vignette_intensity = 0.22;
            }
        }
    }
}

/// Combined world environment configuration attached to a World.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct WorldEnvironment {
    pub atmosphere: AtmosphereSettings,
    pub height_fog: HeightFogSettings,
    pub post_process: PostProcessSettings,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub classic: Option<ClassicLight>,
}

impl WorldEnvironment {
    pub fn apply_quality(&mut self, quality: GraphicsQuality) {
        if self.classic.is_some() {
            // Such a world keeps its own light and colours. What a strong computer adds to them:
            // soft shadows, darker corners, light in the haze, reflections on the water.
            let rich = matches!(quality, GraphicsQuality::High | GraphicsQuality::Ultra);
            let post = &mut self.post_process;
            post.taa_enabled = quality != GraphicsQuality::Low;
            post.ssao_enabled = rich;
            post.contact_shadows = rich;
            post.volumetrics = rich;
            post.ssr_enabled = rich;
            post.bloom_enabled = rich;
            post.bloom_threshold = 1.1;
            post.bloom_intensity = if rich { 0.16 } else { 0.0 };
            post.ssao_radius = 1.1;
            post.ssao_intensity = 1.0;
            post.saturation = if rich { 1.08 } else { 1.0 };
            post.vignette_intensity = if rich { 0.14 } else { 0.0 };
            return;
        }
        self.post_process.apply_quality(quality);
        self.height_fog.enabled = !matches!(quality, GraphicsQuality::Low);
        if matches!(quality, GraphicsQuality::High | GraphicsQuality::Ultra) {
            self.post_process.ssr_enabled = true;
            self.post_process.contact_shadows = true;
            self.post_process.volumetrics = true;
            self.post_process.probes = true;
        }
    }
}
