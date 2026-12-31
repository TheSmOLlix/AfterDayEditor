use std::path::Path;

use ad_core::{Color, Transform, Vec3};
use serde::{Deserialize, Serialize};

use crate::actor::{Actor, ActorId};
use crate::component::{
    CameraComponent, ComponentKind, DirectionalLightComponent, LuaScriptComponent, MeshShape,
    PbrMaterial, PlayerComponent, PointLightComponent, RigidBodyComponent, RigidBodyMode,
    ColliderShape, SceneComponent, StaticMeshComponent,
};
use crate::environment::WorldEnvironment;
use crate::shared::SharedValue;

/// UE5-style World container holding Actors and WorldEnvironment settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct World {
    pub name: String,
    pub environment: WorldEnvironment,
    pub actors: Vec<Actor>,
    #[serde(skip)]
    pub elapsed_play_time: f32,
    #[serde(skip)]
    pub is_playing: bool,
    /// Values the host's scripts share with the scripts on every computer.
    #[serde(skip)]
    pub shared: std::collections::BTreeMap<String, SharedValue>,
    /// What the host's scripts keep for the next time this game is played. `None` if nothing is
    /// kept, as on the computers of guests.
    #[serde(skip)]
    pub save: Option<std::collections::BTreeMap<String, SharedValue>>,
    #[serde(skip)]
    pub save_changed: bool,
    /// The player whose eyes are shown instead of the local player's.
    #[serde(skip)]
    pub view_target: Option<ActorId>,
    /// A script wants the level to start over.
    #[serde(skip)]
    pub restart: bool,
    /// The scene file to go on with when the level starts over. `None` is the same level again.
    #[serde(skip)]
    pub next_level: Option<String>,
    /// Pairs of actors whose trigger volumes overlapped during the last physics step.
    #[serde(skip)]
    pub trigger_overlaps: Vec<(ActorId, ActorId)>,
    /// Actor under the local player's crosshair, if any.
    #[serde(skip)]
    pub look_actor: Option<ActorId>,
    #[serde(skip)]
    pub look_distance: f32,
    #[doc(hidden)]
    #[serde(skip)]
    pub places: crate::places::Places,
}

impl Default for World {
    fn default() -> Self {
        Self::new("UntitledWorld")
    }
}

impl World {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            environment: WorldEnvironment::default(),
            actors: Vec::new(),
            elapsed_play_time: 0.0,
            is_playing: false,
            shared: Default::default(),
            save: None,
            save_changed: false,
            view_target: None,
            restart: false,
            next_level: None,
            trigger_overlaps: Vec::new(),
            look_actor: None,
            look_distance: 0.0,
            places: Default::default(),
        }
    }

    /// Creates a rich showcase level demonstrating PBR materials, ClearCoat, Subsurface,
    /// Atmosphere, Height Fog, Dynamic Lights, and Lua Actor behaviors.
    pub fn create_default_showcase() -> Self {
        let mut world = Self::new("AfterDayShowcaseLevel");

        // 1. Directional Sun Actor
        let mut sun = Actor::new("SunLight", "ADirectionalLight").with_tag("Sun");
        sun.add_component(
            "DirectionalLight",
            ComponentKind::DirectionalLight(DirectionalLightComponent::default()),
        );
        world.spawn_actor(sun);

        // 2. Ground Plane Actor
        let mut ground = Actor::new("ArenaFloor", "AStaticMeshActor")
            .with_transform(Transform::from_pos_rot_scale(
                Vec3::new(0.0, -0.5, 0.0),
                Vec3::ZERO,
                Vec3::new(36.0, 1.0, 36.0),
            ))
            .with_tag("Environment");
        ground.add_component(
            "FloorMesh",
            ComponentKind::StaticMesh(StaticMeshComponent {
                shape: MeshShape::Plane,
                material: PbrMaterial {
                    base_color: Color::rgb(0.24, 0.26, 0.30),
                    metallic: 0.05,
                    roughness: 0.58,
                    detail_scale: 24.0,
                    detail_strength: 0.18,
                    ..Default::default()
                },
                ..Default::default()
            }),
        );
        world.spawn_actor(ground);

        // 3. Hero Chrome/ClearCoat Rotating Sphere (Lua driven)
        let mut hero_orb = Actor::new("ClearCoatOrb", "AActor")
            .with_transform(Transform::from_pos_rot_scale(
                Vec3::new(0.0, 1.4, 0.0),
                Vec3::ZERO,
                Vec3::splat(1.15),
            ))
            .with_tag("Hero");
        hero_orb.add_component(
            "OrbMesh",
            ComponentKind::StaticMesh(StaticMeshComponent {
                shape: MeshShape::Sphere,
                material: PbrMaterial {
                    base_color: Color::rgb(0.14, 0.45, 0.92),
                    metallic: 0.85,
                    roughness: 0.16,
                    clearcoat: 1.0,
                    clearcoat_roughness: 0.06,
                    ..Default::default()
                },
                ..Default::default()
            }),
        );
        hero_orb.add_component(
            "HoverBehavior",
            ComponentKind::LuaScript(LuaScriptComponent {
                enabled: true,
                script_path: "assets/scripts/rotating_actor.lua".to_string(),
                source: include_str!("../../../assets/scripts/rotating_actor.lua").to_string(),
            }),
        );
        world.spawn_actor(hero_orb);

        // 4. Emissive Energy Ring (Torus)
        let mut torus = Actor::new("EnergyRing", "AActor")
            .with_transform(Transform::from_pos_rot_scale(
                Vec3::new(-3.2, 1.25, -1.2),
                Vec3::new(28.0, 18.0, 0.0),
                Vec3::splat(1.0),
            ))
            .with_tag("Props");
        torus.add_component(
            "TorusMesh",
            ComponentKind::StaticMesh(StaticMeshComponent {
                shape: MeshShape::Torus,
                material: PbrMaterial {
                    base_color: Color::rgb(0.95, 0.55, 0.20),
                    metallic: 0.92,
                    roughness: 0.22,
                    emissive_color: Color::rgb(1.0, 0.42, 0.12),
                    emissive_strength: 2.8,
                    ..Default::default()
                },
                ..Default::default()
            }),
        );
        torus.add_component(
            "SpinScript",
            ComponentKind::LuaScript(LuaScriptComponent {
                enabled: true,
                script_path: String::new(),
                source: r#"function BeginPlay(self)
    Engine.log("EnergyRing ignited!")
end

function Tick(self, dt)
    self:rotate_euler_deg(32.0 * dt, 58.0 * dt, 0.0)
end

function EndPlay(self)
end
"#
                .to_string(),
            }),
        );
        world.spawn_actor(torus);

        // 5. Subsurface / Jade Cylinder Pillar
        let mut pillar = Actor::new("SubsurfacePillar", "AStaticMeshActor")
            .with_transform(Transform::from_pos_rot_scale(
                Vec3::new(3.2, 0.85, -1.0),
                Vec3::ZERO,
                Vec3::new(0.9, 1.7, 0.9),
            ))
            .with_tag("Props");
        pillar.add_component(
            "PillarMesh",
            ComponentKind::StaticMesh(StaticMeshComponent {
                shape: MeshShape::Cylinder,
                material: PbrMaterial {
                    base_color: Color::rgb(0.18, 0.72, 0.52),
                    metallic: 0.0,
                    roughness: 0.34,
                    clearcoat: 0.45,
                    clearcoat_roughness: 0.14,
                    subsurface: 0.85,
                    subsurface_color: Color::rgb(0.25, 0.95, 0.55),
                    ..Default::default()
                },
                ..Default::default()
            }),
        );
        world.spawn_actor(pillar);

        // 6. Architectural Monolith Cubes
        for (idx, pos) in [
            Vec3::new(-5.8, 1.1, -5.0),
            Vec3::new(5.8, 1.6, -5.4),
            Vec3::new(0.0, 0.9, -7.2),
        ]
        .into_iter()
        .enumerate()
        {
            let mut block = Actor::new(format!("Monolith_{}", idx + 1), "AStaticMeshActor")
                .with_transform(Transform::from_pos_rot_scale(
                    pos,
                    Vec3::new(0.0, (idx as f32) * 22.0, 0.0),
                    Vec3::new(1.8, 2.2 + (idx as f32) * 0.6, 1.8),
                ));
            block.add_component(
                "BlockMesh",
                ComponentKind::StaticMesh(StaticMeshComponent {
                    shape: MeshShape::Cube,
                    material: PbrMaterial {
                        base_color: Color::rgb(0.68, 0.66, 0.62),
                        metallic: 0.15,
                        roughness: 0.64,
                        detail_scale: 6.0,
                        detail_strength: 0.14,
                        ..Default::default()
                    },
                    ..Default::default()
                }),
            );
            world.spawn_actor(block);
        }

        // 7. Warm & Cool Point Lights
        let mut warm_light = Actor::new("WarmAccentLight", "APointLight")
            .with_transform(Transform::from_position(Vec3::new(-3.2, 2.4, -0.4)));
        warm_light.add_component(
            "PointLight",
            ComponentKind::PointLight(PointLightComponent {
                color: Color::rgb(1.0, 0.52, 0.18),
                intensity: 26.0,
                radius: 14.0,
                ..Default::default()
            }),
        );
        world.spawn_actor(warm_light);

        let mut cool_light = Actor::new("CoolAccentLight", "APointLight")
            .with_transform(Transform::from_position(Vec3::new(3.4, 2.6, 1.2)));
        cool_light.add_component(
            "PointLight",
            ComponentKind::PointLight(PointLightComponent {
                color: Color::rgb(0.28, 0.62, 1.0),
                intensity: 22.0,
                radius: 14.0,
                ..Default::default()
            }),
        );
        world.spawn_actor(cool_light);

        // 8. Primary Player/Cinematic Camera Actor
        let mut cam = Actor::new("MainCameraActor", "ACameraActor").with_transform(
            Transform::from_pos_rot_scale(
                Vec3::new(0.0, 3.2, 8.8),
                Vec3::new(-14.0, 0.0, 0.0),
                Vec3::ONE,
            ),
        );
        cam.add_component(
            "Camera",
            ComponentKind::Camera(CameraComponent {
                scene: SceneComponent::default(),
                fov_deg: 58.0,
                near_plane: 0.1,
                far_plane: 450.0,
                is_primary: true,
            }),
        );
        world.spawn_actor(cam);

        world
    }

    pub fn spawn_actor(&mut self, actor: Actor) -> ActorId {
        let id = actor.id;
        self.actors.push(actor);
        id
    }

    pub fn spawn_primitive_actor(
        &mut self,
        name: impl Into<String>,
        shape: MeshShape,
        position: Vec3,
    ) -> ActorId {
        let mut actor =
            Actor::new(name, "AStaticMeshActor").with_transform(Transform::from_position(position));
        actor.add_component(
            "StaticMesh",
            ComponentKind::StaticMesh(StaticMeshComponent {
                shape,
                ..Default::default()
            }),
        );
        self.spawn_actor(actor)
    }

    pub fn spawn_point_light_actor(
        &mut self,
        name: impl Into<String>,
        position: Vec3,
        color: Color,
        intensity: f32,
    ) -> ActorId {
        let mut actor =
            Actor::new(name, "APointLight").with_transform(Transform::from_position(position));
        actor.add_component(
            "PointLight",
            ComponentKind::PointLight(PointLightComponent {
                color,
                intensity,
                ..Default::default()
            }),
        );
        self.spawn_actor(actor)
    }

    /// The player controlled on this computer.
    pub fn local_player(&self) -> Option<&Actor> {
        self.actors
            .iter()
            .find(|a| a.enabled && !a.pending_destroy && !a.remote && a.is_player())
    }

    /// True where everything that is not a player is simulated.
    pub fn is_host(&self) -> bool {
        !self.actors.iter().any(|a| a.remote && !a.is_player())
    }

    /// The player whose eyes are shown: somebody being watched, or the local player.
    pub fn viewed_player(&self) -> Option<&Actor> {
        self.view_target
            .and_then(|id| self.find_actor(id))
            .filter(|actor| actor.enabled && actor.is_player())
            .or_else(|| self.local_player())
    }

    /// All player actors of the level in order, one per player slot, present or not.
    pub fn player_slots(&self) -> Vec<ActorId> {
        self.actors
            .iter()
            .filter(|a| a.is_player())
            .map(|a| a.id)
            .collect()
    }

    /// Puts players into their slots: `local` plays on this computer, the other `present`
    /// ones elsewhere, and empty slots disappear. `host` tells whether everything that is
    /// not a player is simulated here.
    pub fn seat_players(&mut self, local: usize, present: &[usize], host: bool) {
        let mut slot = 0;
        for actor in &mut self.actors {
            if actor.is_player() {
                actor.enabled = present.contains(&slot);
                actor.remote = slot != local;
                slot += 1;
            } else {
                actor.remote = !host;
            }
        }
    }

    /// Spawns a first-person player: capsule body and eye camera.
    pub fn spawn_player_actor(&mut self, name: impl Into<String>, position: Vec3) -> ActorId {
        let player = PlayerComponent::default();
        let eye = SceneComponent {
            relative_transform: Transform::from_position(Vec3::new(0.0, player.eye_offset, 0.0)),
            visible: true,
        };
        let mut actor =
            Actor::new(name, "APlayerCharacter").with_transform(Transform::from_position(position));
        actor.add_component(
            "Camera",
            ComponentKind::Camera(CameraComponent {
                scene: eye,
                fov_deg: 72.0,
                near_plane: 0.05,
                ..Default::default()
            }),
        );
        actor.add_component(
            "Body",
            ComponentKind::RigidBody(RigidBodyComponent {
                mode: RigidBodyMode::Kinematic,
                shape: ColliderShape::Capsule,
                half_extents: Vec3::new(
                    player.radius,
                    (player.height * 0.5 - player.radius).max(0.05),
                    player.radius,
                ),
                lock_rotation: true,
                ..Default::default()
            }),
        );
        actor.add_component("Player", ComponentKind::Player(player));
        self.spawn_actor(actor)
    }

    pub fn find_actor(&self, id: ActorId) -> Option<&Actor> {
        let place = self.places.find(&self.actors, id)?;
        Some(&self.actors[place]).filter(|a| !a.pending_destroy)
    }

    pub fn find_actor_mut(&mut self, id: ActorId) -> Option<&mut Actor> {
        let place = self.places.find(&self.actors, id)?;
        Some(&mut self.actors[place]).filter(|a| !a.pending_destroy)
    }

    pub fn find_actor_by_name(&self, name: &str) -> Option<&Actor> {
        self.actors
            .iter()
            .find(|a| a.name == name && !a.pending_destroy)
    }

    pub fn find_actor_by_name_mut(&mut self, name: &str) -> Option<&mut Actor> {
        self.actors
            .iter_mut()
            .find(|a| a.name == name && !a.pending_destroy)
    }

    pub fn mark_destroy(&mut self, id: ActorId) {
        if let Some(place) = self.places.find(&self.actors, id) {
            self.actors[place].pending_destroy = true;
        }
    }

    pub fn flush_destroyed(&mut self) {
        self.actors.retain(|a| !a.pending_destroy);
    }

    pub fn active_directional_light(&self) -> (Vec3, Color, f32, bool, f32) {
        for actor in &self.actors {
            if !actor.enabled || actor.pending_destroy {
                continue;
            }
            for comp in &actor.components {
                if !comp.active {
                    continue;
                }
                if let ComponentKind::DirectionalLight(dl) = &comp.kind {
                    if !dl.scene.visible {
                        continue;
                    }
                    // Sun direction syncs with AtmosphereSettings if the actor uses default Sun tag,
                    // otherwise follows actor + component rotation.
                    let dir = if actor.has_tag("Sun") {
                        self.environment.atmosphere.sun_direction()
                    } else {
                        let mat = actor.component_world_matrix(comp);
                        (-mat.transform_vector3(Vec3::NEG_Z)).normalize_or(Vec3::Y)
                    };
                    return (dir, dl.color, dl.intensity, dl.cast_shadows, dl.shadow_bias);
                }
            }
        }
        (
            self.environment.atmosphere.sun_direction(),
            Color::rgb(1.0, 0.95, 0.85),
            3.5,
            true,
            0.0018,
        )
    }

    pub fn active_camera_transform(&self) -> Option<(Vec3, ad_core::Quat, f32, f32, f32)> {
        // A player's camera wins over scene cameras.
        let player = self.viewed_player().into_iter();
        let others = self.actors.iter().filter(|a| !a.is_player());
        for actor in player.chain(others) {
            if !actor.enabled || actor.pending_destroy {
                continue;
            }
            let shake = actor
                .components
                .iter()
                .find_map(|c| match &c.kind {
                    ComponentKind::Player(p) if c.active => Some(p.shake.turn()),
                    _ => None,
                })
                .unwrap_or(ad_core::Quat::IDENTITY);
            if let Some(p) = actor.components.iter().find_map(|c| match &c.kind {
                ComponentKind::Player(p) if c.active && p.third_person => Some(p),
                _ => None,
            }) {
                let (pos, rot) = p.third_person_camera(actor.root_transform.position);
                let near = 0.25;
                // A chosen view may look at the whole world from above.
                let (fov, far) = p.camera_view.map_or((p.camera_fov, 1200.0), |(_, _, fov)| (fov, 2600.0));
                return Some((pos, rot * shake, fov, near, far));
            }
            if let Some((comp, cam)) = actor.primary_camera() {
                if !cam.scene.visible {
                    continue;
                }
                let mat = actor.component_world_matrix(comp);
                let (_scale, rot, pos) = mat.to_scale_rotation_translation();
                return Some((pos, rot * shake, cam.fov_deg, cam.near_plane, cam.far_plane));
            }
        }
        None
    }

    /// True if the currently viewed local player has unlocked/free cursor mode enabled.
    pub fn player_wants_free_cursor(&self) -> bool {
        self.viewed_player()
            .and_then(|actor| {
                actor.components.iter().find_map(|c| match &c.kind {
                    ComponentKind::Player(p) if c.active => Some(p.free_cursor),
                    _ => None,
                })
            })
            .unwrap_or(false)
    }

    /// Samples the first visible TerrainComponent's world-space height at `(x, z)`.
    pub fn terrain_height_at(&self, x: f32, z: f32) -> Option<f32> {
        for actor in &self.actors {
            if !actor.enabled || actor.pending_destroy {
                continue;
            }
            for comp in &actor.components {
                if !comp.active {
                    continue;
                }
                if let ComponentKind::Terrain(t) = &comp.kind {
                    let mat = actor.component_world_matrix(comp);
                    let local = mat.inverse().transform_point3(Vec3::new(x, 0.0, z));
                    if let Some(h) = t.sample_height_local(local.x, local.z) {
                        return Some(mat.transform_point3(Vec3::new(local.x, h, local.z)).y);
                    }
                }
            }
        }
        None
    }

    /// Samples the first visible OceanComponent's world-space water surface height at `(x, z)`.
    pub fn water_height_at(&self, x: f32, z: f32, time_sec: f32) -> Option<f32> {
        for actor in &self.actors {
            if !actor.enabled || actor.pending_destroy {
                continue;
            }
            for comp in &actor.components {
                if !comp.active {
                    continue;
                }
                if let ComponentKind::Ocean(ocean) = &comp.kind {
                    let base_y = actor.component_world_matrix(comp).transform_point3(Vec3::ZERO).y;
                    return Some(base_y + ocean.wave_offset(x, z, time_sec));
                }
            }
        }
        None
    }

    pub fn save_to_file(&self, path: &Path) -> anyhow::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut json = serde_json::to_string_pretty(self)?;
        if let Some(content) = content_folder(path) {
            json = json.replace(&content, "\"Content/");
        }
        std::fs::write(path, json)?;
        Ok(())
    }

    pub fn load_from_file(path: &Path) -> anyhow::Result<Self> {
        let mut json = ad_core::files::read_to_string(path)?;
        if let Some(content) = content_folder(path) {
            for field in ["_texture\":", "_path\":"] {
                for gap in ["", " "] {
                    json = json.replace(&format!("{field}{gap}\"Content/"), &format!("{field}{gap}{content}"));
                }
            }
        }
        let world: Self = serde_json::from_str(&json)?;
        Ok(world)
    }
}

/// How a path into the project's `Content` begins in JSON, quote included. Scenes keep such
/// paths from the project's folder on, so that the project can be moved.
fn content_folder(scene: &Path) -> Option<String> {
    let scene = std::path::absolute(scene).ok()?;
    let root = scene.parent()?.ancestors().find(|a| ad_core::files::is_dir(&a.join("Content")))?;
    let text = serde_json::to_string(&root.join("Content").to_string_lossy()).ok()?;
    Some(format!("{}/", text.strip_suffix('"')?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn showcase_world_contains_actors_and_serializes_roundtrip() {
        let world = World::create_default_showcase();
        assert!(world.actors.len() >= 8);
        assert!(world.find_actor_by_name("ClearCoatOrb").is_some());

        let json = serde_json::to_string(&world).unwrap();
        let restored: World = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.name, world.name);
        assert_eq!(restored.actors.len(), world.actors.len());
    }

    #[test]
    fn a_project_can_be_moved_with_its_scenes() {
        let folder = std::env::temp_dir().join(format!("ad_moved_{}", std::process::id()));
        for name in ["one", "two"] {
            std::fs::create_dir_all(folder.join(name).join("Content")).unwrap();
            std::fs::create_dir_all(folder.join(name).join("Scenes")).unwrap();
        }
        let texture = |world: &World| {
            world.actors[0].components.iter().find_map(|c| match &c.kind {
                ComponentKind::Terrain(t) => t.layers[0].base_color_texture.clone(),
                _ => None,
            })
        };
        let mut world = World::new("Moved");
        let mut actor = Actor::new("Land", "ALandscape");
        let mut terrain = crate::TerrainComponent::default();
        let first = folder.join("one/Content/a.png").to_string_lossy().into_owned();
        terrain.layers[0].base_color_texture = Some(first.clone());
        actor.add_component("Terrain", ComponentKind::Terrain(terrain));
        world.spawn_actor(actor);
        let scene = folder.join("one/Scenes/S.adworld.json");
        world.save_to_file(&scene).unwrap();
        assert!(!std::fs::read_to_string(&scene).unwrap().contains(&first));
        assert_eq!(texture(&World::load_from_file(&scene).unwrap()), Some(first));
        let there = folder.join("two/Scenes/S.adworld.json");
        std::fs::copy(&scene, &there).unwrap();
        let moved = folder.join("two/Content/a.png").to_string_lossy().into_owned();
        assert_eq!(texture(&World::load_from_file(&there).unwrap()), Some(moved));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn destroy_queue_removes_marked_actors_on_flush() {
        let mut world = World::new("TestWorld");
        let id = world.spawn_primitive_actor("TempCube", MeshShape::Cube, Vec3::ZERO);
        assert_eq!(world.actors.len(), 1);
        world.mark_destroy(id);
        assert!(world.find_actor(id).is_none());
        world.flush_destroyed();
        assert!(world.actors.is_empty());
    }
}
