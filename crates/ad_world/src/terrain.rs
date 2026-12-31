use ad_core::{Color, Vec3};
use serde::{Deserialize, Serialize};

use crate::component::SceneComponent;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TerrainLayer {
    pub name: String,
    pub color: Color,
    pub roughness: f32,
    pub metallic: f32,
    pub uv_scale: f32,
    pub base_color_texture: Option<String>,
    pub normal_texture: Option<String>,
}

impl TerrainLayer {
    fn preset_layers() -> [Self; 4] {
        [
            Self {
                name: "Lush Grass".into(),
                color: Color::rgb(0.24, 0.39, 0.17),
                roughness: 0.88,
                metallic: 0.0,
                uv_scale: 0.18,
                base_color_texture: None,
                normal_texture: None,
            },
            Self {
                name: "Cliff Rock".into(),
                color: Color::rgb(0.36, 0.34, 0.31),
                roughness: 0.92,
                metallic: 0.0,
                uv_scale: 0.12,
                base_color_texture: None,
                normal_texture: None,
            },
            Self {
                name: "Dirt Path".into(),
                color: Color::rgb(0.42, 0.31, 0.21),
                roughness: 0.94,
                metallic: 0.0,
                uv_scale: 0.24,
                base_color_texture: None,
                normal_texture: None,
            },
            Self {
                name: "Alpine Snow".into(),
                color: Color::rgb(0.86, 0.89, 0.94),
                roughness: 0.62,
                metallic: 0.0,
                uv_scale: 0.16,
                base_color_texture: None,
                normal_texture: None,
            },
        ]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TerrainPreset {
    RollingHills,
    AlpineMountains,
    CanyonMesa,
    Flat,
}

impl TerrainPreset {
    pub const ALL: [Self; 4] = [
        Self::RollingHills,
        Self::AlpineMountains,
        Self::CanyonMesa,
        Self::Flat,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::RollingHills => "Rolling Hills",
            Self::AlpineMountains => "Alpine Mountains",
            Self::CanyonMesa => "Canyon / Mesa",
            Self::Flat => "Flat",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TerrainBrushKind {
    Sculpt,
    Smooth,
    Flatten,
    Noise,
    Paint,
}

impl TerrainBrushKind {
    pub const ALL: [Self; 5] = [
        Self::Sculpt,
        Self::Smooth,
        Self::Flatten,
        Self::Noise,
        Self::Paint,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Sculpt => "Sculpt",
            Self::Smooth => "Smooth",
            Self::Flatten => "Flatten",
            Self::Noise => "Noise",
            Self::Paint => "Paint",
        }
    }
}

fn default_revision() -> u64 {
    1
}

/// UE5-inspired continuous heightfield Landscape component with chunked LOD & 4-layer splatmap.
/// Packs one grid point: the layer that lies there, a second layer over it,
/// how much of the second shows (0-255) and the turn of the picture in
/// sixteenths of a circle.
pub fn ground_point(base: u32, over: u32, blend: u32, turn: u32) -> u32 {
    (base & 15) | (over & 15) << 4 | (blend & 255) << 8 | (turn & 15) << 16
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TerrainComponent {
    pub scene: SceneComponent,
    pub resolution: u32,
    pub size_xz: f32,
    pub chunk_grid: u32,
    pub cast_shadow: bool,
    pub auto_slope_rock: bool,
    pub slope_rock_start: f32,
    pub slope_rock_end: f32,
    pub layers: [TerrainLayer; 4],
    pub heights: Vec<f32>,
    pub splat_weights: Vec<[f32; 4]>,
    /// Layers past the first four; only `ground_points` can name them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub more_layers: Vec<TerrainLayer>,
    /// What lies at each grid point, as `ground_point` packs it. When it is
    /// given, the ground is drawn from it and not from `splat_weights`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ground_points: Vec<u32>,
    #[serde(skip, default = "default_revision")]
    pub revision: u64,
}

impl Default for TerrainComponent {
    fn default() -> Self {
        let mut terrain = Self::new(129, 128.0);
        terrain.generate_preset(TerrainPreset::RollingHills, 42, 14.0, 0.022);
        terrain
    }
}

impl TerrainComponent {
    pub fn new(resolution: u32, size_xz: f32) -> Self {
        let res = resolution.clamp(17, 257);
        let count = (res * res) as usize;
        let chunk_grid = if res >= 257 { 8 } else { 4 };
        Self {
            scene: SceneComponent::default(),
            resolution: res,
            size_xz: size_xz.max(4.0),
            chunk_grid,
            cast_shadow: true,
            auto_slope_rock: true,
            slope_rock_start: 0.28,
            slope_rock_end: 0.58,
            layers: TerrainLayer::preset_layers(),
            heights: vec![0.0; count],
            splat_weights: vec![[1.0, 0.0, 0.0, 0.0]; count],
            more_layers: Vec::new(),
            ground_points: Vec::new(),
            revision: 1,
        }
    }

    pub fn bump_revision(&mut self) {
        self.revision = self.revision.wrapping_add(1).max(1);
    }

    pub fn ensure_valid(&mut self) {
        self.resolution = self.resolution.clamp(17, 257);
        self.size_xz = self.size_xz.max(4.0);
        self.chunk_grid = self.chunk_grid.clamp(1, 8);
        let expected = (self.resolution * self.resolution) as usize;
        if self.heights.len() != expected {
            self.heights.resize(expected, 0.0);
        }
        if self.splat_weights.len() != expected {
            self.splat_weights.resize(expected, [1.0, 0.0, 0.0, 0.0]);
        }
        if !self.ground_points.is_empty() && self.ground_points.len() != expected {
            self.ground_points.clear();
        }
        self.revision = self.revision.max(1);
    }

    pub fn cell_size(&self) -> f32 {
        let quads = (self.resolution.max(2) - 1) as f32;
        self.size_xz.max(1.0) / quads
    }

    #[inline]
    pub fn grid_index(&self, x: u32, z: u32) -> usize {
        let max_i = self.resolution.saturating_sub(1);
        let cx = x.min(max_i) as usize;
        let cz = z.min(max_i) as usize;
        cz * self.resolution as usize + cx
    }

    pub fn grid_to_local_xz(&self, x: u32, z: u32) -> (f32, f32) {
        let half = self.size_xz * 0.5;
        let step = self.cell_size();
        (-half + x as f32 * step, -half + z as f32 * step)
    }

    pub fn height_at_grid(&self, x: u32, z: u32) -> f32 {
        let idx = self.grid_index(x, z);
        self.heights.get(idx).copied().unwrap_or(0.0)
    }

    pub fn splat_at_grid(&self, x: u32, z: u32) -> [f32; 4] {
        let idx = self.grid_index(x, z);
        self.splat_weights
            .get(idx)
            .copied()
            .unwrap_or([1.0, 0.0, 0.0, 0.0])
    }

    pub fn sample_height_local(&self, local_x: f32, local_z: f32) -> Option<f32> {
        let half = self.size_xz * 0.5;
        if local_x < -half || local_x > half || local_z < -half || local_z > half {
            return None;
        }
        let max_idx = (self.resolution.saturating_sub(1)) as f32;
        let gx = ((local_x + half) / self.size_xz * max_idx).clamp(0.0, max_idx);
        let gz = ((local_z + half) / self.size_xz * max_idx).clamp(0.0, max_idx);
        let x0 = (gx.floor() as u32).min(self.resolution - 1);
        let z0 = (gz.floor() as u32).min(self.resolution - 1);
        let x1 = (x0 + 1).min(self.resolution - 1);
        let z1 = (z0 + 1).min(self.resolution - 1);
        let tx = gx - x0 as f32;
        let tz = gz - z0 as f32;

        let h00 = self.height_at_grid(x0, z0);
        let h10 = self.height_at_grid(x1, z0);
        let h01 = self.height_at_grid(x0, z1);
        let h11 = self.height_at_grid(x1, z1);

        let hx0 = h00 + (h10 - h00) * tx;
        let hx1 = h01 + (h11 - h01) * tx;
        Some(hx0 + (hx1 - hx0) * tz)
    }

    pub fn sample_normal_local(&self, x: u32, z: u32) -> Vec3 {
        let max_i = self.resolution.saturating_sub(1);
        // Ground given by points keeps the light Terrain3D gives it: the slope
        // of a point is that of the cell after it.
        let ahead = !self.ground_points.is_empty() && x < max_i && z < max_i;
        let xm = if ahead { x } else { x.saturating_sub(1) };
        let xp = (x + 1).min(max_i);
        let zm = if ahead { z } else { z.saturating_sub(1) };
        let zp = (z + 1).min(max_i);

        let step = self.cell_size();
        let dx = ((xp - xm).max(1) as f32) * step;
        let dz = ((zp - zm).max(1) as f32) * step;

        let dh_dx = (self.height_at_grid(xp, z) - self.height_at_grid(xm, z)) / dx;
        let dh_dz = (self.height_at_grid(x, zp) - self.height_at_grid(x, zm)) / dz;
        Vec3::new(-dh_dx, 1.0, -dh_dz).normalize_or(Vec3::Y)
    }

    /// Raycasts against the heightfield in actor-local space using stepped marching + binary refinement.
    pub fn raycast_local(&self, origin: Vec3, dir: Vec3, max_dist: f32) -> Option<Vec3> {
        let dir = dir.normalize_or_zero();
        if dir.length_squared() < 1e-6 || self.heights.is_empty() {
            return None;
        }
        let (mut min_h, mut max_h) = (f32::INFINITY, f32::NEG_INFINITY);
        for &h in &self.heights {
            min_h = min_h.min(h);
            max_h = max_h.max(h);
        }
        let half = self.size_xz * 0.5;
        let box_min = Vec3::new(-half, min_h - 1.0, -half);
        let box_max = Vec3::new(half, max_h + 1.0, half);

        let (t_start, t_end) = intersect_aabb(origin, dir, box_min, box_max, max_dist)?;
        let step = (self.cell_size() * 0.5).clamp(0.15, 1.0);
        let mut t = t_start;
        let mut prev_t = t_start;
        let mut prev_above = None;

        while t <= t_end + step * 0.5 {
            let clamped_t = t.min(t_end);
            let p = origin + dir * clamped_t;
            if let Some(h) = self.sample_height_local(p.x, p.z) {
                let diff = p.y - h;
                if diff <= 0.0 {
                    if prev_above == Some(true) {
                        let mut lo = prev_t;
                        let mut hi = clamped_t;
                        for _ in 0..8 {
                            let mid = 0.5 * (lo + hi);
                            let mp = origin + dir * mid;
                            if let Some(mh) = self.sample_height_local(mp.x, mp.z) {
                                if mp.y - mh > 0.0 {
                                    lo = mid;
                                } else {
                                    hi = mid;
                                }
                            } else {
                                break;
                            }
                        }
                        let hit_t = 0.5 * (lo + hi);
                        let mut hp = origin + dir * hit_t;
                        if let Some(exact_h) = self.sample_height_local(hp.x, hp.z) {
                            hp.y = exact_h;
                        }
                        return Some(hp);
                    } else {
                        let mut hp = p;
                        hp.y = h;
                        return Some(hp);
                    }
                }
                prev_above = Some(true);
            }
            prev_t = clamped_t;
            t += step;
        }
        None
    }

    pub fn generate_preset(
        &mut self,
        preset: TerrainPreset,
        seed: u32,
        amplitude: f32,
        frequency: f32,
    ) {
        self.ensure_valid();
        let res = self.resolution;
        let amp = amplitude.max(0.1);
        let freq = frequency.clamp(0.002, 0.25);

        let mut max_h = f32::NEG_INFINITY;
        let mut min_h = f32::INFINITY;

        for z in 0..res {
            for x in 0..res {
                let (lx, lz) = self.grid_to_local_xz(x, z);
                let h = match preset {
                    TerrainPreset::Flat => 0.0,
                    TerrainPreset::RollingHills => {
                        let base = fbm_2d(lx * freq, lz * freq, 5, seed);
                        let detail = fbm_2d(lx * freq * 3.1, lz * freq * 3.1, 3, seed + 17) * 0.22;
                        (base + detail - 0.15) * amp
                    }
                    TerrainPreset::AlpineMountains => {
                        let ridge = ridged_fbm_2d(lx * freq * 0.85, lz * freq * 0.85, 5, seed);
                        let valley = fbm_2d(lx * freq * 0.4, lz * freq * 0.4, 3, seed + 31);
                        (ridge.powf(1.45) * 1.35 + valley * 0.35 - 0.15) * amp
                    }
                    TerrainPreset::CanyonMesa => {
                        let raw = fbm_2d(lx * freq * 0.9, lz * freq * 0.9, 4, seed);
                        let steps = 5.0;
                        let terraced = (raw * steps).floor() / steps
                            + smoothstep(0.35, 0.9, (raw * steps).fract()) / steps;
                        let crag = fbm_2d(lx * freq * 4.0, lz * freq * 4.0, 2, seed + 53) * 0.1;
                        (terraced + crag - 0.2) * amp
                    }
                };
                let idx = self.grid_index(x, z);
                self.heights[idx] = h;
                max_h = max_h.max(h);
                min_h = min_h.min(h);
            }
        }

        let span = (max_h - min_h).max(0.01);
        for z in 0..res {
            for x in 0..res {
                let idx = self.grid_index(x, z);
                let h_norm = (self.heights[idx] - min_h) / span;
                let slope = 1.0 - self.sample_normal_local(x, z).y.clamp(0.0, 1.0);
                let rock = smoothstep(0.18, 0.42, slope);
                let snow = if preset == TerrainPreset::AlpineMountains {
                    smoothstep(0.62, 0.84, h_norm) * (1.0 - rock * 0.6)
                } else {
                    0.0
                };
                let dirt = if preset == TerrainPreset::CanyonMesa {
                    0.55 * (1.0 - rock)
                } else {
                    smoothstep(0.02, 0.2, slope) * 0.35
                };
                let grass = (1.0 - rock - snow - dirt).max(0.05);
                self.splat_weights[idx] = normalize_weights([grass, rock, dirt, snow]);
            }
        }

        self.bump_revision();
    }

    pub fn resize(&mut self, new_resolution: u32) {
        self.ensure_valid();
        let new_res = new_resolution.clamp(17, 257);
        if new_res == self.resolution {
            return;
        }
        let old_res = self.resolution;
        let mut new_heights = Vec::with_capacity((new_res * new_res) as usize);
        let mut new_splats = Vec::with_capacity((new_res * new_res) as usize);
        let half = self.size_xz * 0.5;
        let new_step = self.size_xz / (new_res - 1) as f32;
        let max_old = (old_res - 1) as f32;

        for z in 0..new_res {
            let lz = -half + z as f32 * new_step;
            let gz = ((lz + half) / self.size_xz * max_old).clamp(0.0, max_old);
            let z0 = (gz.floor() as u32).min(old_res - 1);
            let z1 = (z0 + 1).min(old_res - 1);
            let tz = gz - z0 as f32;
            for x in 0..new_res {
                let lx = -half + x as f32 * new_step;
                let gx = ((lx + half) / self.size_xz * max_old).clamp(0.0, max_old);
                let x0 = (gx.floor() as u32).min(old_res - 1);
                let x1 = (x0 + 1).min(old_res - 1);
                let tx = gx - x0 as f32;

                let h = bilerp(
                    self.height_at_grid(x0, z0),
                    self.height_at_grid(x1, z0),
                    self.height_at_grid(x0, z1),
                    self.height_at_grid(x1, z1),
                    tx,
                    tz,
                );
                new_heights.push(h);

                let s00 = self.splat_at_grid(x0, z0);
                let s10 = self.splat_at_grid(x1, z0);
                let s01 = self.splat_at_grid(x0, z1);
                let s11 = self.splat_at_grid(x1, z1);
                let mut blended = [0.0; 4];
                for c in 0..4 {
                    blended[c] = bilerp(s00[c], s10[c], s01[c], s11[c], tx, tz);
                }
                new_splats.push(normalize_weights(blended));
            }
        }

        self.resolution = new_res;
        self.chunk_grid = if new_res >= 257 { 8 } else { 4 };
        self.heights = new_heights;
        self.splat_weights = new_splats;
        self.ground_points.clear();
        self.bump_revision();
    }

    #[allow(clippy::too_many_arguments)]
    pub fn apply_brush(
        &mut self,
        local_pos: Vec3,
        kind: TerrainBrushKind,
        radius: f32,
        strength: f32,
        falloff: f32,
        invert: bool,
        target_height: f32,
        paint_layer: usize,
    ) -> usize {
        self.ensure_valid();
        let radius = radius.max(0.5);
        let step = self.cell_size();
        let half = self.size_xz * 0.5;
        let max_i = self.resolution - 1;

        let min_x = (((local_pos.x - radius + half) / step).floor() as isize).clamp(0, max_i as isize) as u32;
        let max_x = (((local_pos.x + radius + half) / step).ceil() as isize).clamp(0, max_i as isize) as u32;
        let min_z = (((local_pos.z - radius + half) / step).floor() as isize).clamp(0, max_i as isize) as u32;
        let max_z = (((local_pos.z + radius + half) / step).ceil() as isize).clamp(0, max_i as isize) as u32;

        let falloff_exp = 0.6 + falloff.clamp(0.0, 1.0) * 2.2;
        let sign = if invert { -1.0 } else { 1.0 };
        let paint_layer = paint_layer.min(3);
        let snapshot = if kind == TerrainBrushKind::Smooth {
            self.heights.clone()
        } else {
            Vec::new()
        };

        let mut touched = 0usize;
        for z in min_z..=max_z {
            for x in min_x..=max_x {
                let (lx, lz) = self.grid_to_local_xz(x, z);
                let dist = ((lx - local_pos.x).powi(2) + (lz - local_pos.z).powi(2)).sqrt();
                if dist > radius {
                    continue;
                }
                let u = 1.0 - (dist / radius).clamp(0.0, 1.0);
                let weight = u.powf(falloff_exp);
                if weight <= 1e-4 {
                    continue;
                }
                let idx = self.grid_index(x, z);
                match kind {
                    TerrainBrushKind::Sculpt => {
                        self.heights[idx] += sign * strength * 0.85 * weight;
                    }
                    TerrainBrushKind::Smooth => {
                        let mut sum = 0.0f32;
                        let mut cnt = 0.0f32;
                        for nz in z.saturating_sub(1)..=(z + 1).min(max_i) {
                            for nx in x.saturating_sub(1)..=(x + 1).min(max_i) {
                                sum += snapshot[self.grid_index(nx, nz)];
                                cnt += 1.0;
                            }
                        }
                        let avg = sum / cnt.max(1.0);
                        let alpha = (strength * 0.55 * weight).clamp(0.0, 1.0);
                        self.heights[idx] = self.heights[idx] + (avg - self.heights[idx]) * alpha;
                    }
                    TerrainBrushKind::Flatten => {
                        let alpha = (strength * 0.6 * weight).clamp(0.0, 1.0);
                        self.heights[idx] =
                            self.heights[idx] + (target_height - self.heights[idx]) * alpha;
                    }
                    TerrainBrushKind::Noise => {
                        let n = fbm_2d(lx * 0.09, lz * 0.09, 3, 991) - 0.5;
                        self.heights[idx] += sign * n * strength * 1.4 * weight;
                    }
                    TerrainBrushKind::Paint => {
                        let mut w = self.splat_weights[idx];
                        let delta = strength.clamp(0.02, 2.0) * 0.45 * weight;
                        w[paint_layer] += delta;
                        self.splat_weights[idx] = normalize_weights(w);
                        if self.splat_weights[idx][paint_layer] > 0.5 {
                            if let Some(point) = self.ground_points.get_mut(idx) {
                                *point = ground_point(paint_layer as u32, 0, 0, 0);
                            }
                        }
                    }
                }
                touched += 1;
            }
        }

        if touched > 0 {
            self.bump_revision();
        }
        touched
    }
}

fn normalize_weights(mut w: [f32; 4]) -> [f32; 4] {
    for c in &mut w {
        *c = c.max(0.0);
    }
    let sum: f32 = w.iter().sum();
    if sum > 1e-5 {
        for c in &mut w {
            *c /= sum;
        }
        w
    } else {
        [1.0, 0.0, 0.0, 0.0]
    }
}

fn bilerp(v00: f32, v10: f32, v01: f32, v11: f32, tx: f32, tz: f32) -> f32 {
    let a = v00 + (v10 - v00) * tx;
    let b = v01 + (v11 - v01) * tx;
    a + (b - a) * tz
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0).max(1e-5)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn intersect_aabb(
    origin: Vec3,
    dir: Vec3,
    min: Vec3,
    max: Vec3,
    max_dist: f32,
) -> Option<(f32, f32)> {
    let mut tmin = 0.0f32;
    let mut tmax = max_dist;
    for axis in 0..3 {
        let o = origin[axis];
        let d = dir[axis];
        if d.abs() < 1e-6 {
            if o < min[axis] || o > max[axis] {
                return None;
            }
        } else {
            let inv = 1.0 / d;
            let mut t1 = (min[axis] - o) * inv;
            let mut t2 = (max[axis] - o) * inv;
            if t1 > t2 {
                std::mem::swap(&mut t1, &mut t2);
            }
            tmin = tmin.max(t1);
            tmax = tmax.min(t2);
            if tmin > tmax {
                return None;
            }
        }
    }
    Some((tmin.max(0.0), tmax))
}

fn hash2d(ix: i32, iz: i32, seed: u32) -> f32 {
    let mut h = (ix as u32).wrapping_mul(374_761_393)
        ^ (iz as u32).wrapping_mul(668_265_263)
        ^ seed.wrapping_mul(2_246_822_519);
    h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    h ^= h >> 16;
    (h & 0x00ff_ffff) as f32 / 16_777_215.0
}

fn value_noise_2d(x: f32, z: f32, seed: u32) -> f32 {
    let ix = x.floor() as i32;
    let iz = z.floor() as i32;
    let fx = x - ix as f32;
    let fz = z - iz as f32;
    let ux = fx * fx * (3.0 - 2.0 * fx);
    let uz = fz * fz * (3.0 - 2.0 * fz);
    let a = hash2d(ix, iz, seed);
    let b = hash2d(ix + 1, iz, seed);
    let c = hash2d(ix, iz + 1, seed);
    let d = hash2d(ix + 1, iz + 1, seed);
    bilerp(a, b, c, d, ux, uz)
}

fn fbm_2d(x: f32, z: f32, octaves: u32, seed: u32) -> f32 {
    let mut total = 0.0;
    let mut amp = 0.5;
    let mut norm = 0.0;
    let mut freq = 1.0;
    for oct in 0..octaves {
        total += value_noise_2d(x * freq, z * freq, seed.wrapping_add(oct * 101)) * amp;
        norm += amp;
        amp *= 0.5;
        freq *= 2.03;
    }
    total / norm.max(1e-5)
}

fn ridged_fbm_2d(x: f32, z: f32, octaves: u32, seed: u32) -> f32 {
    let mut total = 0.0;
    let mut amp = 0.5;
    let mut norm = 0.0;
    let mut freq = 1.0;
    for oct in 0..octaves {
        let n = value_noise_2d(x * freq, z * freq, seed.wrapping_add(oct * 137));
        let ridge = 1.0 - (n * 2.0 - 1.0).abs();
        total += ridge * ridge * amp;
        norm += amp;
        amp *= 0.5;
        freq *= 2.07;
    }
    total / norm.max(1e-5)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terrain_preset_and_raycast_hit_sculpted_surface() {
        let mut terrain = TerrainComponent::new(65, 64.0);
        terrain.generate_preset(TerrainPreset::RollingHills, 7, 10.0, 0.04);
        assert_eq!(terrain.heights.len(), 65 * 65);
        assert!(terrain.heights.iter().any(|&h| h.abs() > 0.5));

        let center_h = terrain.sample_height_local(0.0, 0.0).unwrap();
        let hit = terrain
            .raycast_local(Vec3::new(0.0, 50.0, 0.0), Vec3::NEG_Y, 150.0)
            .expect("vertical raycast should hit terrain");
        assert!((hit.y - center_h).abs() < 0.05);
    }

    #[test]
    fn terrain_sculpt_and_paint_brushes_modify_height_and_weights() {
        let mut terrain = TerrainComponent::new(33, 32.0);
        let rev0 = terrain.revision;
        let touched = terrain.apply_brush(
            Vec3::ZERO,
            TerrainBrushKind::Sculpt,
            4.0,
            2.0,
            0.5,
            false,
            0.0,
            0,
        );
        assert!(touched > 0);
        assert!(terrain.revision > rev0);
        let center_h = terrain.sample_height_local(0.0, 0.0).unwrap();
        assert!(center_h > 1.0);

        terrain.apply_brush(
            Vec3::ZERO,
            TerrainBrushKind::Paint,
            4.0,
            1.5,
            0.4,
            false,
            0.0,
            2,
        );
        let w = terrain.splat_at_grid(16, 16);
        assert!(w[2] > 0.25);
        assert!((w.iter().sum::<f32>() - 1.0).abs() < 1e-4);
    }

    #[test]
    fn terrain_resize_preserves_heightmap_shape() {
        let mut terrain = TerrainComponent::new(33, 64.0);
        terrain.generate_preset(TerrainPreset::RollingHills, 11, 12.0, 0.03);
        let before = terrain.sample_height_local(4.0, -6.0).unwrap();
        terrain.resize(65);
        assert_eq!(terrain.resolution, 65);
        assert_eq!(terrain.heights.len(), 65 * 65);
        let after = terrain.sample_height_local(4.0, -6.0).unwrap();
        assert!((before - after).abs() < 0.35);
    }
}
