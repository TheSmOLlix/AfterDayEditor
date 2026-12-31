use ad_core::{EntityId, Mat4, Transform, Vec3};
use serde::{Deserialize, Serialize};

use crate::component::{
    ActorComponent, CameraComponent, ComponentKind, DirectionalLightComponent, LuaScriptComponent,
    PointLightComponent, StaticMeshComponent,
};

pub type ActorId = EntityId;

/// UE5-inspired Actor placed in a World.
/// Instead of Godot's nested Node tree, an Actor owns a Root Transform and a list of Components.
/// Actors with this tag never get a collider from their model.
pub const NO_COLLISION: &str = "nocollide";
/// Snow lies on such an actor although it was made while playing.
pub const SNOWY: &str = "snowy";
/// Tag of a see-through actor that is drawn over the water even when it is farther than the player.
pub const OVER_WATER: &str = "over_water";
/// The text of a `WorldLabel` on such an actor is drawn over the game too.
pub const NAME_TAG: &str = "nametag";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Actor {
    pub id: ActorId,
    pub name: String,
    pub class_name: String,
    pub tags: Vec<String>,
    pub root_transform: Transform,
    pub enabled: bool,
    pub components: Vec<ActorComponent>,
    /// Template this actor was spawned from, if any.
    #[serde(default)]
    pub prefab_path: Option<String>,
    #[serde(skip)]
    pub has_begun_play: bool,
    #[serde(skip)]
    pub pending_destroy: bool,
    /// Simulated by another computer: its scripts and player input do not run here.
    #[serde(skip)]
    pub remote: bool,
}

impl Actor {
    pub fn new(name: impl Into<String>, class_name: impl Into<String>) -> Self {
        Self {
            id: EntityId::new(),
            name: name.into(),
            class_name: class_name.into(),
            tags: Vec::new(),
            root_transform: Transform::IDENTITY,
            enabled: true,
            components: Vec::new(),
            prefab_path: None,
            has_begun_play: false,
            pending_destroy: false,
            remote: false,
        }
    }

    pub fn with_transform(mut self, transform: Transform) -> Self {
        self.root_transform = transform;
        self
    }

    pub fn with_tag(mut self, tag: impl Into<String>) -> Self {
        self.tags.push(tag.into());
        self
    }

    pub fn add_component(&mut self, name: impl Into<String>, kind: ComponentKind) -> usize {
        self.components.push(ActorComponent::new(name, kind));
        self.components.len() - 1
    }

    pub fn component_world_matrix(&self, comp: &ActorComponent) -> Mat4 {
        let root = self.root_transform.to_matrix();
        match comp.kind.scene_component().map(|sc| &sc.relative_transform) {
            Some(local) if *local != Transform::IDENTITY => root * local.to_matrix(),
            _ => root,
        }
    }

    pub fn primary_mesh(&self) -> Option<&StaticMeshComponent> {
        self.components.iter().find_map(|c| match &c.kind {
            ComponentKind::StaticMesh(m) if c.active => Some(m),
            _ => None,
        })
    }

    pub fn primary_mesh_mut(&mut self) -> Option<&mut StaticMeshComponent> {
        self.components.iter_mut().find_map(|c| match &mut c.kind {
            ComponentKind::StaticMesh(m) if c.active => Some(m),
            _ => None,
        })
    }

    pub fn primary_point_light_mut(&mut self) -> Option<&mut PointLightComponent> {
        self.components.iter_mut().find_map(|c| match &mut c.kind {
            ComponentKind::PointLight(l) if c.active => Some(l),
            _ => None,
        })
    }

    pub fn primary_directional_light_mut(&mut self) -> Option<&mut DirectionalLightComponent> {
        self.components.iter_mut().find_map(|c| match &mut c.kind {
            ComponentKind::DirectionalLight(l) if c.active => Some(l),
            _ => None,
        })
    }

    pub fn primary_camera(&self) -> Option<(&ActorComponent, &CameraComponent)> {
        self.components.iter().find_map(|c| match &c.kind {
            ComponentKind::Camera(cam) if c.active && cam.is_primary => Some((c, cam)),
            _ => None,
        })
    }

    pub fn is_player(&self) -> bool {
        self.components
            .iter()
            .any(|c| c.active && matches!(c.kind, ComponentKind::Player(_)))
    }

    pub fn lua_scripts(&self) -> impl Iterator<Item = &LuaScriptComponent> {
        self.components.iter().filter_map(|c| match &c.kind {
            ComponentKind::LuaScript(s) if c.active && s.enabled => Some(s),
            _ => None,
        })
    }

    pub fn has_tag(&self, tag: &str) -> bool {
        self.tags.iter().any(|t| t == tag)
    }

    pub fn world_forward(&self) -> Vec3 {
        self.root_transform.forward()
    }
}
