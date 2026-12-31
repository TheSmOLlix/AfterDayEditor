use ad_core::Color;
use serde::{Deserialize, Serialize};

use crate::component::SceneComponent;

/// Text that sits in the level and is drawn over the picture at the actor's position.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorldLabelComponent {
    pub scene: SceneComponent,
    pub text: String,
    pub color: Color,
    pub size: f32,
}

impl Default for WorldLabelComponent {
    fn default() -> Self {
        Self {
            scene: SceneComponent::default(),
            text: "Label".into(),
            color: Color::WHITE,
            size: 18.0,
        }
    }
}
