use ad_core::{Color, Vec3};
use serde::{Deserialize, Serialize};

use crate::component::SceneComponent;

/// Camera-facing 3D catenary ribbon line (ideal for fishing lines, cables, and ropes).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LineComponent {
    pub scene: SceneComponent,
    pub start: Vec3,
    pub end: Vec3,
    pub sag: f32,
    pub width: f32,
    pub color: Color,
    pub segments: u32,
}

impl Default for LineComponent {
    fn default() -> Self {
        Self {
            scene: SceneComponent::default(),
            start: Vec3::ZERO,
            end: Vec3::new(0.0, 0.0, -5.0),
            sag: 0.35,
            width: 0.032,
            color: Color::rgba(0.96, 0.98, 1.0, 0.95),
            segments: 18,
        }
    }
}

impl LineComponent {
    /// Evaluates a point along the catenary curve at normalized `t` in `[0, 1]`.
    pub fn sample(&self, t: f32) -> Vec3 {
        let t = t.clamp(0.0, 1.0);
        let mut p = self.start.lerp(self.end, t);
        p.y -= (t * std::f32::consts::PI).sin() * self.sag;
        p
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_sample_hits_endpoints_and_sags_in_middle() {
        let line = LineComponent {
            start: Vec3::new(0.0, 2.0, 0.0),
            end: Vec3::new(10.0, 2.0, 0.0),
            sag: 1.5,
            ..Default::default()
        };
        assert!((line.sample(0.0) - line.start).length() < 1e-5);
        assert!((line.sample(1.0) - line.end).length() < 1e-5);
        let mid = line.sample(0.5);
        assert!((mid.x - 5.0).abs() < 1e-5);
        assert!((mid.y - 0.5).abs() < 1e-5);
    }
}
