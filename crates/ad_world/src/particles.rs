use ad_core::{Color, Vec3};
use serde::{Deserialize, Serialize};

use crate::component::SceneComponent;

/// One live particle. Runtime only.
#[derive(Debug, Clone, PartialEq)]
pub struct Particle {
    pub position: Vec3,
    pub velocity: Vec3,
    pub age: f32,
    pub lifetime: f32,
    pub size: f32,
}

/// CPU particle emitter: fire, dust, sparks, rain.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ParticleComponent {
    pub scene: SceneComponent,
    pub rate: f32,
    pub lifetime: f32,
    pub speed: f32,
    pub spread: f32,
    pub gravity: f32,
    pub size: f32,
    pub color: Color,
    pub color_end: Color,
    pub max_particles: u32,
    pub looping: bool,
    /// Particles fly this way, up to `cone_deg` beside it. Zero is a fountain with `spread`.
    #[serde(default)]
    pub direction: Vec3,
    #[serde(default)]
    pub cone_deg: f32,
    /// With a direction: the slowest and the smallest ones. `speed` and `size` are the most.
    #[serde(default)]
    pub speed_min: f32,
    #[serde(default)]
    pub size_min: f32,
    /// Half the size of the box in which particles begin.
    #[serde(default)]
    pub area: Vec3,
    /// A constant force, besides `gravity`.
    #[serde(default)]
    pub pull: Vec3,
    /// How fast the air slows particles down: the part of its speed one loses in a second, when
    /// it is small. 0 is none.
    #[serde(default)]
    pub drag: f32,
    /// A card is drawn as long as the way it flew in this many seconds: sparks leave a streak.
    #[serde(default)]
    pub streak: f32,
    /// What a particle looks like: 0 a glowing cube, 1 a square card, 2 a round soft flake,
    /// 3 a soft puff, 4 a lit ball. Cards face the camera; their colours are linear.
    #[serde(default)]
    pub card: u8,
    /// Cards that add their light to what is behind them.
    #[serde(default)]
    pub additive: bool,
    /// Colours over the life of a card: when (0..1), r, g, b, a. Without it `color` to `color_end`.
    #[serde(default)]
    pub ramp: Vec<[f32; 5]>,
    /// Size over the life: when (0..1), how many times `size`.
    #[serde(default)]
    pub swell: Vec<[f32; 2]>,
    #[serde(skip)]
    pub emitting: bool,
    #[serde(skip)]
    pub carry: f32,
    #[serde(skip)]
    pub particles: Vec<Particle>,
    #[serde(skip)]
    pub rng: u32,
}

impl Default for ParticleComponent {
    fn default() -> Self {
        Self {
            scene: SceneComponent::default(),
            rate: 24.0,
            lifetime: 1.2,
            speed: 1.6,
            spread: 0.45,
            gravity: -1.8,
            size: 0.12,
            color: Color::rgb(1.0, 0.55, 0.15),
            color_end: Color::rgba(0.2, 0.05, 0.02, 0.0),
            max_particles: 256,
            looping: true,
            direction: Vec3::ZERO,
            cone_deg: 0.0,
            speed_min: 0.0,
            size_min: 0.0,
            area: Vec3::ZERO,
            pull: Vec3::ZERO,
            drag: 0.0,
            streak: 0.0,
            card: 0,
            additive: false,
            ramp: Vec::new(),
            swell: Vec::new(),
            emitting: true,
            carry: 0.0,
            particles: Vec::new(),
            rng: 1,
        }
    }
}

impl ParticleComponent {
    /// The colour at this part (0..1) of the life.
    pub fn color_at(&self, t: f32) -> [f32; 4] {
        if self.ramp.is_empty() {
            let (a, b) = (self.color, self.color_end);
            let mix = |a: f32, b: f32| a + (b - a) * t;
            return [mix(a.r, b.r), mix(a.g, b.g), mix(a.b, b.b), mix(a.a, b.a)];
        }
        let at = along(&self.ramp, t);
        [at[1], at[2], at[3], at[4]]
    }

    /// How many times bigger a particle is at this part of its life.
    pub fn swell_at(&self, t: f32) -> f32 {
        if self.swell.is_empty() {
            return 1.0;
        }
        along(&self.swell, t)[1]
    }

    pub fn burst(&mut self, count: u32) {
        for _ in 0..count {
            self.spawn_one();
        }
    }

    pub fn step(&mut self, origin: Vec3, dt: f32) {
        if self.emitting && self.looping {
            self.carry += self.rate.max(0.0) * dt;
            while self.carry >= 1.0 {
                self.carry -= 1.0;
                self.spawn_one_at(origin);
            }
        }
        let slower = (-self.drag.max(0.0) * dt).exp();
        for particle in &mut self.particles {
            particle.age += dt;
            particle.velocity *= slower;
            particle.velocity.y += self.gravity * dt;
            particle.velocity += self.pull * dt;
            particle.position += particle.velocity * dt;
        }
        self.particles.retain(|p| p.age < p.lifetime);
        let max = self.max_particles.max(1) as usize;
        if self.particles.len() > max {
            let extra = self.particles.len() - max;
            self.particles.drain(0..extra);
        }
    }

    fn spawn_one(&mut self) {
        self.spawn_one_at(Vec3::ZERO);
    }

    fn spawn_one_at(&mut self, origin: Vec3) {
        if self.particles.len() >= self.max_particles.max(1) as usize {
            return;
        }
        let part = Vec3::new(self.rand(), self.rand(), self.rand()) * 2.0 - Vec3::ONE;
        let origin = origin + part * self.area;
        if self.direction != Vec3::ZERO {
            let way = self.direction.normalize();
            let side = way.any_orthonormal_vector();
            let turn = self.rand() * std::f32::consts::TAU;
            // All around, as many go to every side; in a cone most go along its middle.
            let tilt = if self.cone_deg >= 180.0 {
                (1.0 - 2.0 * self.rand()).clamp(-1.0, 1.0).acos()
            } else {
                (self.rand() * self.cone_deg).to_radians()
            };
            let around = side * turn.cos() + way.cross(side) * turn.sin();
            let dir = way * tilt.cos() + around * tilt.sin();
            let speed = self.speed_min + (self.speed - self.speed_min) * self.rand();
            let size = self.size_min + (self.size - self.size_min) * self.rand();
            self.particles.push(Particle {
                position: origin,
                velocity: dir * speed,
                age: 0.0,
                lifetime: self.lifetime.max(0.05),
                size,
            });
            return;
        }
        let yaw = self.rand() * std::f32::consts::TAU;
        let pitch = (self.rand() - 0.5) * self.spread * std::f32::consts::PI;
        let speed = self.speed.max(0.0) * (0.65 + self.rand() * 0.7);
        let lifetime = self.lifetime.max(0.05) * (0.75 + self.rand() * 0.5);
        let size = self.size.max(0.01) * (0.7 + self.rand() * 0.6);
        let dir = Vec3::new(yaw.cos() * pitch.cos(), pitch.sin().abs() + 0.35, yaw.sin() * pitch.cos())
            .normalize_or_zero();
        self.particles.push(Particle {
            position: origin,
            velocity: dir * speed,
            age: 0.0,
            lifetime,
            size,
        });
    }

    fn rand(&mut self) -> f32 {
        self.rng = self.rng.wrapping_mul(1664525).wrapping_add(1013904223);
        (self.rng >> 8) as f32 / 16_777_215.0
    }
}

/// Between the two keys around `t`; the first number of a key is its place.
fn along<const N: usize>(keys: &[[f32; N]], t: f32) -> [f32; N] {
    let next = keys.iter().position(|k| k[0] >= t).unwrap_or(keys.len() - 1);
    let (a, b) = (keys[next.saturating_sub(1)], keys[next]);
    let part = if b[0] > a[0] { ((t - a[0]) / (b[0] - a[0])).clamp(0.0, 1.0) } else { 1.0 };
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * part)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colour_and_size_follow_their_keys() {
        let emitter = ParticleComponent {
            ramp: vec![[0.0, 1.0, 0.0, 0.0, 1.0], [0.5, 0.0, 1.0, 0.0, 1.0], [1.0, 0.0, 0.0, 0.0, 0.0]],
            swell: vec![[0.0, 0.0], [1.0, 2.0]],
            ..Default::default()
        };
        assert_eq!(emitter.color_at(0.25), [0.5, 0.5, 0.0, 1.0]);
        assert_eq!(emitter.color_at(1.0)[3], 0.0);
        assert_eq!(emitter.swell_at(0.5), 1.0);
    }

    #[test]
    fn a_burst_goes_evenly_to_all_sides_and_the_air_stops_it() {
        let mut emitter = ParticleComponent {
            rate: 1.0e5,
            max_particles: 2000,
            lifetime: 10.0,
            direction: Vec3::Y,
            cone_deg: 180.0,
            speed: 10.0,
            speed_min: 10.0,
            gravity: 0.0,
            drag: 2.0,
            ..Default::default()
        };
        emitter.step(Vec3::ZERO, 0.02);
        assert_eq!(emitter.particles.len(), 2000);
        // On a ball, each slice of the same height holds the same number.
        let low = emitter.particles.iter().filter(|p| p.velocity.normalize().y.abs() < 0.5).count();
        assert!((900..1100).contains(&low), "{low} of 2000 in the middle half");
        emitter.emitting = false;
        for _ in 0..300 {
            emitter.step(Vec3::ZERO, 0.02);
        }
        // 10 m/s that lose twice their value a second come 5 m far.
        for p in &emitter.particles {
            assert!((4.7..5.1).contains(&p.position.length()), "{}", p.position.length());
        }
    }

    #[test]
    fn emitter_spawns_and_retires_particles() {
        let mut emitter = ParticleComponent {
            rate: 60.0,
            lifetime: 0.2,
            ..Default::default()
        };
        emitter.step(Vec3::ZERO, 0.1);
        assert!(!emitter.particles.is_empty());
        emitter.emitting = false;
        emitter.step(Vec3::ZERO, 1.0);
        assert!(emitter.particles.is_empty());
    }
}
