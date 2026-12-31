use ad_core::{Color, EntityId, Transform, Vec3};
use serde::{Deserialize, Serialize};

use crate::terrain::TerrainComponent;

pub type ComponentId = EntityId;

/// Built-in procedural geometry primitives for StaticMeshComponent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MeshShape {
    Cube,
    Sphere,
    Plane,
    Cylinder,
    Torus,
}

impl MeshShape {
    pub const ALL: [MeshShape; 5] = [
        MeshShape::Cube,
        MeshShape::Sphere,
        MeshShape::Plane,
        MeshShape::Cylinder,
        MeshShape::Torus,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Cube => "Cube",
            Self::Sphere => "Sphere",
            Self::Plane => "Plane",
            Self::Cylinder => "Cylinder",
            Self::Torus => "Torus",
        }
    }
}

/// Physically based material parameters (Cook-Torrance GGX + ClearCoat + Subsurface).
/// Procedural surface pattern synthesized in the PBR fragment shader.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum SurfacePattern {
    #[default]
    None,
    CheckerTiles,
    BrushedMetal,
    MarbleVeins,
    WoodGrain,
    ConcreteNoise,
    LavaCozy,
    LavaFlow,
    IslandClouds,
    SnowAccumulation,
}

impl SurfacePattern {
    pub const ALL: [Self; 10] = [
        Self::None,
        Self::CheckerTiles,
        Self::BrushedMetal,
        Self::MarbleVeins,
        Self::WoodGrain,
        Self::ConcreteNoise,
        Self::LavaCozy,
        Self::LavaFlow,
        Self::IslandClouds,
        Self::SnowAccumulation,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::CheckerTiles => "Checker Tiles",
            Self::BrushedMetal => "Brushed Metal",
            Self::MarbleVeins => "Marble Veins",
            Self::WoodGrain => "Wood Grain",
            Self::ConcreteNoise => "Concrete Noise",
            Self::LavaCozy => "Lava Cozy",
            Self::LavaFlow => "Lava Flow",
            Self::IslandClouds => "Island Clouds",
            Self::SnowAccumulation => "Snow Accumulation",
        }
    }

    pub fn shader_id(self) -> f32 {
        match self {
            Self::None => 0.0,
            Self::CheckerTiles => 1.0,
            Self::BrushedMetal => 2.0,
            Self::MarbleVeins => 3.0,
            Self::WoodGrain => 4.0,
            Self::ConcreteNoise => 5.0,
            Self::LavaCozy => 6.0,
            Self::LavaFlow => 7.0,
            Self::IslandClouds => 8.0,
            Self::SnowAccumulation => 9.0,
        }
    }
}

/// Curated AAA physically based material presets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaterialPreset {
    DefaultPbr,
    BrushedTitanium,
    AgedGold,
    CarPaintRed,
    PolishedMarble,
    OakWood,
    MatteConcrete,
    VelvetCloth,
    JadeSubsurface,
    WetAsphalt,
    RustyIron,
    NeonCyber,
}

impl MaterialPreset {
    pub const ALL: [Self; 12] = [
        Self::DefaultPbr,
        Self::BrushedTitanium,
        Self::AgedGold,
        Self::CarPaintRed,
        Self::PolishedMarble,
        Self::OakWood,
        Self::MatteConcrete,
        Self::VelvetCloth,
        Self::JadeSubsurface,
        Self::WetAsphalt,
        Self::RustyIron,
        Self::NeonCyber,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::DefaultPbr => "Default PBR",
            Self::BrushedTitanium => "Brushed Titanium",
            Self::AgedGold => "Aged Gold",
            Self::CarPaintRed => "Car Paint Red",
            Self::PolishedMarble => "Polished Marble",
            Self::OakWood => "Oak Wood",
            Self::MatteConcrete => "Matte Concrete",
            Self::VelvetCloth => "Velvet Cloth",
            Self::JadeSubsurface => "Jade Subsurface",
            Self::WetAsphalt => "Wet Asphalt",
            Self::RustyIron => "Rusty Iron",
            Self::NeonCyber => "Neon Cyber",
        }
    }
}

fn default_height_scale() -> f32 {
    0.04
}

fn default_one() -> f32 {
    1.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PbrMaterial {
    pub base_color: Color,
    #[serde(default)]
    pub base_color_texture: Option<String>,
    #[serde(default)]
    pub normal_texture: Option<String>,
    #[serde(default)]
    pub metallic_roughness_texture: Option<String>,
    #[serde(default)]
    pub ao_texture: Option<String>,
    #[serde(default)]
    pub height_texture: Option<String>,
    #[serde(default)]
    pub emissive_texture: Option<String>,
    #[serde(default)]
    pub roughness_texture: Option<String>,
    #[serde(default = "default_height_scale")]
    pub height_scale: f32,
    pub metallic: f32,
    pub roughness: f32,
    pub reflectance: f32,
    pub clearcoat: f32,
    pub clearcoat_roughness: f32,
    pub subsurface: f32,
    pub subsurface_color: Color,
    pub emissive_color: Color,
    pub emissive_strength: f32,
    pub ao: f32,
    /// Optional procedural micro-normal / surface pattern intensity for rich surface detail.
    pub detail_scale: f32,
    pub detail_strength: f32,
    #[serde(default = "default_one")]
    pub uv_scale: f32,
    #[serde(default = "default_one")]
    pub normal_strength: f32,
    #[serde(default)]
    pub sheen: f32,
    #[serde(default)]
    pub surface_pattern: SurfacePattern,
    /// Nearest-neighbour sampling so pixel-art maps stay sharp. Auto when the file is small.
    #[serde(default)]
    pub pixel_filter: bool,
}

impl Default for PbrMaterial {
    fn default() -> Self {
        Self {
            base_color: Color::rgb(0.78, 0.80, 0.84),
            base_color_texture: None,
            normal_texture: None,
            metallic_roughness_texture: None,
            ao_texture: None,
            height_texture: None,
            emissive_texture: None,
            roughness_texture: None,
            height_scale: 0.04,
            metallic: 0.0,
            roughness: 0.42,
            reflectance: 0.5,
            clearcoat: 0.0,
            clearcoat_roughness: 0.12,
            subsurface: 0.0,
            subsurface_color: Color::rgb(0.95, 0.35, 0.25),
            emissive_color: Color::BLACK,
            emissive_strength: 0.0,
            ao: 1.0,
            detail_scale: 4.0,
            detail_strength: 0.0,
            uv_scale: 1.0,
            normal_strength: 1.0,
            sheen: 0.0,
            surface_pattern: SurfacePattern::None,
            pixel_filter: false,
        }
    }
}

impl PbrMaterial {
    pub fn from_preset(preset: MaterialPreset) -> Self {
        let mut m = Self::default();
        match preset {
            MaterialPreset::DefaultPbr => {}
            MaterialPreset::BrushedTitanium => {
                m.base_color = Color::rgb(0.76, 0.78, 0.81);
                m.metallic = 0.96;
                m.roughness = 0.28;
                m.surface_pattern = SurfacePattern::BrushedMetal;
                m.detail_scale = 8.0;
                m.detail_strength = 0.65;
            }
            MaterialPreset::AgedGold => {
                m.base_color = Color::rgb(0.92, 0.72, 0.31);
                m.metallic = 1.0;
                m.roughness = 0.22;
                m.surface_pattern = SurfacePattern::BrushedMetal;
                m.detail_scale = 5.0;
                m.detail_strength = 0.35;
            }
            MaterialPreset::CarPaintRed => {
                m.base_color = Color::rgb(0.68, 0.05, 0.06);
                m.metallic = 0.35;
                m.roughness = 0.28;
                m.reflectance = 0.8;
                m.clearcoat = 1.0;
                m.clearcoat_roughness = 0.06;
            }
            MaterialPreset::PolishedMarble => {
                m.base_color = Color::rgb(0.89, 0.88, 0.85);
                m.roughness = 0.14;
                m.reflectance = 0.7;
                m.clearcoat = 0.45;
                m.clearcoat_roughness = 0.08;
                m.surface_pattern = SurfacePattern::MarbleVeins;
                m.detail_scale = 2.5;
                m.detail_strength = 0.85;
            }
            MaterialPreset::OakWood => {
                m.base_color = Color::rgb(0.46, 0.29, 0.16);
                m.roughness = 0.56;
                m.surface_pattern = SurfacePattern::WoodGrain;
                m.detail_scale = 3.5;
                m.detail_strength = 0.85;
            }
            MaterialPreset::MatteConcrete => {
                m.base_color = Color::rgb(0.55, 0.56, 0.54);
                m.roughness = 0.88;
                m.reflectance = 0.35;
                m.surface_pattern = SurfacePattern::ConcreteNoise;
                m.detail_scale = 5.0;
                m.detail_strength = 0.75;
            }
            MaterialPreset::VelvetCloth => {
                m.base_color = Color::rgb(0.24, 0.08, 0.34);
                m.roughness = 0.78;
                m.reflectance = 0.25;
                m.sheen = 0.92;
                m.surface_pattern = SurfacePattern::ConcreteNoise;
                m.detail_scale = 12.0;
                m.detail_strength = 0.25;
            }
            MaterialPreset::JadeSubsurface => {
                m.base_color = Color::rgb(0.14, 0.54, 0.38);
                m.roughness = 0.18;
                m.clearcoat = 0.5;
                m.clearcoat_roughness = 0.1;
                m.subsurface = 0.85;
                m.subsurface_color = Color::rgb(0.32, 0.85, 0.52);
            }
            MaterialPreset::WetAsphalt => {
                m.base_color = Color::rgb(0.11, 0.12, 0.13);
                m.roughness = 0.24;
                m.reflectance = 0.75;
                m.clearcoat = 0.72;
                m.clearcoat_roughness = 0.08;
                m.surface_pattern = SurfacePattern::ConcreteNoise;
                m.detail_scale = 9.0;
                m.detail_strength = 0.65;
            }
            MaterialPreset::RustyIron => {
                m.base_color = Color::rgb(0.38, 0.19, 0.12);
                m.metallic = 0.45;
                m.roughness = 0.76;
                m.surface_pattern = SurfacePattern::ConcreteNoise;
                m.detail_scale = 7.0;
                m.detail_strength = 0.90;
            }
            MaterialPreset::NeonCyber => {
                m.base_color = Color::rgb(0.08, 0.10, 0.14);
                m.metallic = 0.85;
                m.roughness = 0.18;
                m.emissive_color = Color::rgb(0.08, 0.78, 1.0);
                m.emissive_strength = 4.5;
                m.surface_pattern = SurfacePattern::CheckerTiles;
                m.detail_scale = 6.0;
                m.detail_strength = 0.45;
            }
        }
        m
    }
}

#[cfg(test)]
mod material_tests {
    use super::*;

    #[test]
    fn material_presets_produce_valid_pbr_ranges() {
        for preset in MaterialPreset::ALL {
            let m = PbrMaterial::from_preset(preset);
            assert!((0.0..=1.0).contains(&m.metallic));
            assert!((0.04..=1.0).contains(&m.roughness));
            assert!((0.0..=1.0).contains(&m.sheen));
            assert!(m.uv_scale > 0.0);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ShaderParameterValue {
    Texture2D(String),
    Integer(i32),
    String(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShaderParameter {
    pub name: String,
    pub value: ShaderParameterValue,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MaterialInput {
    BaseColor,
    Metallic,
    Roughness,
    Clearcoat,
}

impl MaterialInput {
    pub fn label(self) -> &'static str {
        match self {
            Self::BaseColor => "Base Color",
            Self::Metallic => "Metallic",
            Self::Roughness => "Roughness",
            Self::Clearcoat => "Clearcoat",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MaterialNodeKind {
    Color,
    Scalar,
    Output,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MaterialNode {
    pub id: u64,
    pub kind: MaterialNodeKind,
    pub target: Option<MaterialInput>,
    pub color: Color,
    pub value: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MaterialGraph {
    pub nodes: Vec<MaterialNode>,
    pub next_node_id: u64,
}

impl Default for MaterialGraph {
    fn default() -> Self {
        Self {
            nodes: vec![
                MaterialNode {
                    id: 1,
                    kind: MaterialNodeKind::Color,
                    target: Some(MaterialInput::BaseColor),
                    color: Color::rgb(0.38, 0.62, 0.28),
                    value: 0.0,
                },
                MaterialNode {
                    id: 2,
                    kind: MaterialNodeKind::Scalar,
                    target: Some(MaterialInput::Roughness),
                    color: Color::WHITE,
                    value: 0.72,
                },
                MaterialNode {
                    id: 3,
                    kind: MaterialNodeKind::Output,
                    target: None,
                    color: Color::WHITE,
                    value: 0.0,
                },
            ],
            next_node_id: 4,
        }
    }
}

impl MaterialGraph {
    pub fn from_material(material: &PbrMaterial) -> Self {
        let mut graph = Self::default();
        if let Some(node) = graph
            .nodes
            .iter_mut()
            .find(|node| node.target == Some(MaterialInput::BaseColor))
        {
            node.color = material.base_color;
        }
        for (target, value) in [
            (MaterialInput::Metallic, material.metallic),
            (MaterialInput::Roughness, material.roughness),
            (MaterialInput::Clearcoat, material.clearcoat),
        ] {
            graph.add_scalar(target, value);
        }
        graph
    }

    pub fn add_color(&mut self, target: MaterialInput, color: Color) {
        self.nodes.push(MaterialNode {
            id: self.next_node_id,
            kind: MaterialNodeKind::Color,
            target: Some(target),
            color,
            value: 0.0,
        });
        self.next_node_id += 1;
    }

    pub fn add_scalar(&mut self, target: MaterialInput, value: f32) {
        self.nodes.push(MaterialNode {
            id: self.next_node_id,
            kind: MaterialNodeKind::Scalar,
            target: Some(target),
            color: Color::WHITE,
            value,
        });
        self.next_node_id += 1;
    }

    pub fn compile(&self) -> PbrMaterial {
        self.compile_with(PbrMaterial::default())
    }

    pub fn compile_with(&self, mut material: PbrMaterial) -> PbrMaterial {
        for node in &self.nodes {
            match (node.kind, node.target) {
                (MaterialNodeKind::Color, Some(MaterialInput::BaseColor)) => {
                    material.base_color = node.color
                }
                (MaterialNodeKind::Scalar, Some(MaterialInput::Metallic)) => {
                    material.metallic = node.value.clamp(0.0, 1.0)
                }
                (MaterialNodeKind::Scalar, Some(MaterialInput::Roughness)) => {
                    material.roughness = node.value.clamp(0.02, 1.0)
                }
                (MaterialNodeKind::Scalar, Some(MaterialInput::Clearcoat)) => {
                    material.clearcoat = node.value.clamp(0.0, 1.0)
                }
                _ => {}
            }
        }
        material
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MaterialAsset {
    pub name: String,
    #[serde(default = "default_material_shader")]
    pub shader: String,
    pub graph: MaterialGraph,
    #[serde(default)]
    pub base_material: PbrMaterial,
    #[serde(default)]
    pub parameters: Vec<ShaderParameter>,
}

impl MaterialAsset {
    pub fn compiled_material(&self) -> PbrMaterial {
        let mut material = self.graph.compile_with(self.base_material.clone());
        // The built-in PBR shader has one albedo slot. Prefer its conventional
        // parameter name, while allowing a user-added texture variable to fill
        // the slot if BaseColorTexture is still empty.
        let texture_parameter = self
            .parameters
            .iter()
            .find(|parameter| {
                parameter.name == "BaseColorTexture"
                    && matches!(&parameter.value, ShaderParameterValue::Texture2D(path) if !path.trim().is_empty())
            })
            .or_else(|| {
                self.parameters.iter().find(|parameter| {
                    matches!(&parameter.value, ShaderParameterValue::Texture2D(path) if !path.trim().is_empty())
                })
            });
        if let Some(ShaderParameter {
            value: ShaderParameterValue::Texture2D(path),
            ..
        }) = texture_parameter
        {
            material.base_color_texture = Some(path.clone());
        }
        material
    }
}

fn default_material_shader() -> String {
    "PBR".to_string()
}

impl Default for MaterialAsset {
    fn default() -> Self {
        Self {
            name: "NewMaterial".to_string(),
            shader: default_material_shader(),
            graph: MaterialGraph::default(),
            base_material: PbrMaterial::default(),
            parameters: vec![ShaderParameter {
                name: "BaseColorTexture".to_string(),
                value: ShaderParameterValue::Texture2D(String::new()),
            }],
        }
    }
}

/// Spatial base transform properties shared by SceneComponent-derived components (UE5 USceneComponent).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SceneComponent {
    pub relative_transform: Transform,
    pub visible: bool,
}

impl Default for SceneComponent {
    fn default() -> Self {
        Self {
            relative_transform: Transform::IDENTITY,
            visible: true,
        }
    }
}

/// Renders a 3D mesh with a PBR material relative to its parent Actor transform.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StaticMeshComponent {
    pub scene: SceneComponent,
    pub shape: MeshShape,
    /// Imported mesh asset (GUID of a .glb/.gltf in the project). Overrides `shape` when loaded.
    #[serde(default)]
    pub mesh_asset: Option<EntityId>,
    /// When true and `mesh_asset` is set, draw using each glTF primitive's own material & texture.
    #[serde(default)]
    pub use_gltf_materials: bool,
    pub material: PbrMaterial,
    pub cast_shadow: bool,
    /// For the body of a player: left out of that player's own view, but not of its shadows.
    #[serde(default)]
    pub hide_from_owner: bool,
    /// Looks like water up to a line: direction x, z, how far that way, and 1 while it does.
    #[serde(skip)]
    pub veil: [f32; 4],
}

impl Default for StaticMeshComponent {
    fn default() -> Self {
        Self {
            scene: SceneComponent::default(),
            shape: MeshShape::Cube,
            mesh_asset: None,
            use_gltf_materials: false,
            material: PbrMaterial::default(),
            cast_shadow: true,
            hide_from_owner: false,
            veil: [0.0; 4],
        }
    }
}

/// Directional sun light component (UE5 UDirectionalLightComponent).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DirectionalLightComponent {
    pub scene: SceneComponent,
    pub color: Color,
    pub intensity: f32,
    pub cast_shadows: bool,
    pub shadow_bias: f32,
}

impl Default for DirectionalLightComponent {
    fn default() -> Self {
        Self {
            scene: SceneComponent {
                relative_transform: Transform::from_pos_rot_scale(
                    Vec3::ZERO,
                    Vec3::new(-42.0, -35.0, 0.0),
                    Vec3::ONE,
                ),
                visible: true,
            },
            color: Color::rgb(1.0, 0.94, 0.84),
            intensity: 4.5,
            cast_shadows: true,
            shadow_bias: 0.0018,
        }
    }
}

/// Local omnidirectional point light component (UE5 UPointLightComponent).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PointLightComponent {
    pub scene: SceneComponent,
    pub color: Color,
    pub intensity: f32,
    pub radius: f32,
    #[serde(default = "default_true_light")]
    pub cast_shadows: bool,
}

fn default_true_light() -> bool {
    true
}

impl Default for PointLightComponent {
    fn default() -> Self {
        Self {
            scene: SceneComponent::default(),
            color: Color::rgb(1.0, 0.82, 0.62),
            intensity: 18.0,
            radius: 14.0,
            cast_shadows: true,
        }
    }
}

/// Cone-shaped light such as a flashlight or a ceiling lamp (UE5 USpotLightComponent).
/// Shines along the component's forward axis (-Z).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpotLightComponent {
    pub scene: SceneComponent,
    pub color: Color,
    /// Brightness right in front of the light.
    pub intensity: f32,
    /// Distance at which the light ends.
    pub radius: f32,
    /// Distance at which the brightness drops to half. Larger values give a beam that
    /// reaches far without burning out nearby surfaces.
    #[serde(default = "default_one")]
    pub half_distance: f32,
    /// Full brightness up to this angle from the axis.
    pub inner_angle_deg: f32,
    /// No light beyond this angle from the axis.
    pub outer_angle_deg: f32,
    pub cast_shadows: bool,
}

impl Default for SpotLightComponent {
    fn default() -> Self {
        Self {
            scene: SceneComponent::default(),
            color: Color::rgb(1.0, 0.93, 0.8),
            intensity: 30.0,
            radius: 16.0,
            half_distance: 1.0,
            inner_angle_deg: 14.0,
            outer_angle_deg: 32.0,
            cast_shadows: true,
        }
    }
}

/// Gameplay/cinematic camera component (UE5 UCameraComponent).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CameraComponent {
    pub scene: SceneComponent,
    pub fov_deg: f32,
    pub near_plane: f32,
    pub far_plane: f32,
    pub is_primary: bool,
}

impl Default for CameraComponent {
    fn default() -> Self {
        Self {
            scene: SceneComponent::default(),
            fov_deg: 60.0,
            near_plane: 0.1,
            far_plane: 400.0,
            is_primary: true,
        }
    }
}

/// Lua behavior component executing BeginPlay / Tick / EndPlay on its owning Actor.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LuaScriptComponent {
    pub enabled: bool,
    /// Optional path to a `.lua` file under `assets/scripts/`.
    pub script_path: String,
    /// Inline Lua source editable directly in the Details panel.
    pub source: String,
}

impl Default for LuaScriptComponent {
    fn default() -> Self {
        Self {
            enabled: true,
            script_path: String::new(),
            source: DEFAULT_LUA_ACTOR_TEMPLATE.to_string(),
        }
    }
}

pub const DEFAULT_LUA_ACTOR_TEMPLATE: &str = r#"-- AfterDay Engine Actor Script (Lua 5.4)
function BeginPlay(self)
    Engine.log("BeginPlay on " .. self:get_name())
end

function Tick(self, dt)
    -- self:rotate_euler_deg(0, 45.0 * dt, 0)
end

function EndPlay(self)
    Engine.log("EndPlay on " .. self:get_name())
end
"#;

/// Physics rigid-body simulation mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RigidBodyMode {
    Fixed,
    Dynamic,
    Kinematic,
}

impl RigidBodyMode {
    pub const ALL: [RigidBodyMode; 3] = [
        RigidBodyMode::Fixed,
        RigidBodyMode::Dynamic,
        RigidBodyMode::Kinematic,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Fixed => "Fixed",
            Self::Dynamic => "Dynamic",
            Self::Kinematic => "Kinematic",
        }
    }
}

/// Physics collider primitive shape (scaled by Actor scale).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ColliderShape {
    Cuboid,
    Sphere,
    Capsule,
    /// Convex hull of the actor's imported mesh.
    ConvexHull,
    /// Triangle mesh of the actor's imported mesh. Static bodies only.
    Trimesh,
}

impl ColliderShape {
    pub const ALL: [ColliderShape; 5] = [
        ColliderShape::Cuboid,
        ColliderShape::Sphere,
        ColliderShape::Capsule,
        ColliderShape::ConvexHull,
        ColliderShape::Trimesh,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Cuboid => "Cuboid",
            Self::Sphere => "Sphere",
            Self::Capsule => "Capsule",
            Self::ConvexHull => "Convex Hull",
            Self::Trimesh => "Triangle Mesh",
        }
    }
}

/// 3D rigid body + collider component simulated by Rapier3D during Play.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RigidBodyComponent {
    pub mode: RigidBodyMode,
    pub shape: ColliderShape,
    pub half_extents: Vec3,
    pub mass: f32,
    pub friction: f32,
    pub restitution: f32,
    pub linear_damping: f32,
    pub lock_rotation: bool,
    /// Overlap volume: other bodies pass through, scripts still hear the touch.
    #[serde(default)]
    pub is_trigger: bool,
    /// glTF used by ConvexHull / Trimesh. Empty uses the actor's imported mesh.
    #[serde(default)]
    pub mesh_path: String,
    #[serde(skip)]
    pub pending_impulse: Vec3,
    #[serde(skip)]
    pub pending_linear_velocity: Option<Vec3>,
}

impl Default for RigidBodyComponent {
    fn default() -> Self {
        Self {
            mode: RigidBodyMode::Dynamic,
            shape: ColliderShape::Cuboid,
            half_extents: Vec3::splat(0.5),
            mass: 1.0,
            friction: 0.6,
            restitution: 0.1,
            linear_damping: 0.05,
            lock_rotation: false,
            is_trigger: false,
            mesh_path: String::new(),
            pending_impulse: Vec3::ZERO,
            pending_linear_velocity: None,
        }
    }
}

/// 3D / 2D spatial audio emitter component driven by Kira during Play.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioSourceComponent {
    pub clip_path: String,
    pub volume: f32,
    pub pitch: f32,
    pub looping: bool,
    pub play_on_start: bool,
    pub spatial: bool,
    pub min_distance: f32,
    pub max_distance: f32,
    #[serde(skip)]
    pub pending_play: bool,
    #[serde(skip)]
    pub pending_stop: bool,
    /// Seconds the pending start fades in or the pending stop fades out.
    #[serde(skip)]
    pub pending_fade: f32,
}

impl Default for AudioSourceComponent {
    fn default() -> Self {
        Self {
            clip_path: String::new(),
            volume: 1.0,
            pitch: 1.0,
            looping: false,
            play_on_start: true,
            spatial: true,
            min_distance: 1.0,
            max_distance: 35.0,
            pending_play: false,
            pending_stop: false,
            pending_fade: 0.0,
        }
    }
}

/// Skeletal / glTF node animation playback component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnimatorComponent {
    pub clip_index: usize,
    pub speed: f32,
    pub playing: bool,
    pub looping: bool,
    pub time: f32,
    /// The clip that was playing before, while the current one fades in.
    #[serde(skip)]
    pub fading_out: Option<FadingClip>,
    /// Bones that scripts move on top of the animation, by name.
    #[serde(skip)]
    pub bones: std::collections::BTreeMap<String, BoneMove>,
    /// Named clips the state machine can switch between.
    #[serde(default)]
    pub states: Vec<AnimState>,
    /// When a parameter crosses a threshold, leave one state for another.
    #[serde(default)]
    pub transitions: Vec<AnimTransition>,
    #[serde(default)]
    pub current_state: String,
    #[serde(skip)]
    pub params: std::collections::BTreeMap<String, f32>,
}

/// One named animation state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnimState {
    pub name: String,
    pub clip_index: usize,
    pub looping: bool,
    pub speed: f32,
    pub fade: f32,
}

/// Switch from `from` to `to` when `param` is above (`greater`) or below the threshold.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnimTransition {
    pub from: String,
    pub to: String,
    pub param: String,
    pub threshold: f32,
    pub greater: bool,
}

/// How far a bone is moved from where the animation has it, in its own axes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BoneMove {
    pub rotation_deg: Vec3,
    pub scale: Vec3,
    pub offset: Vec3,
}

impl Default for BoneMove {
    fn default() -> Self {
        Self {
            rotation_deg: Vec3::ZERO,
            scale: Vec3::ONE,
            offset: Vec3::ZERO,
        }
    }
}

/// See [`AnimatorComponent::fading_out`].
#[derive(Debug, Clone, PartialEq)]
pub struct FadingClip {
    pub clip_index: usize,
    pub looping: bool,
    pub speed: f32,
    pub time: f32,
    /// How much of the old clip is left: 1 at the start of the fade, 0 at its end.
    pub weight: f32,
    pub duration: f32,
}

impl AnimatorComponent {
    /// Starts a clip from its beginning, blending over from the current pose.
    pub fn play(&mut self, clip_index: usize, looping: bool, speed: f32, fade: f32) {
        self.fading_out = (fade > 0.0 && self.playing).then(|| FadingClip {
            clip_index: self.clip_index,
            looping: self.looping,
            speed: self.speed,
            time: self.time,
            weight: 1.0,
            duration: fade,
        });
        self.clip_index = clip_index;
        self.looping = looping;
        self.speed = speed;
        self.time = 0.0;
        self.playing = true;
    }

    pub fn set_param(&mut self, name: impl Into<String>, value: f32) {
        self.params.insert(name.into(), value);
    }

    pub fn set_state(&mut self, name: &str) {
        if self.current_state == name {
            return;
        }
        let Some(state) = self.states.iter().find(|s| s.name == name).cloned() else {
            return;
        };
        self.current_state = state.name;
        self.play(state.clip_index, state.looping, state.speed, state.fade);
    }

    fn apply_transitions(&mut self) {
        if self.states.is_empty() {
            return;
        }
        if self.current_state.is_empty() {
            if let Some(first) = self.states.first() {
                let name = first.name.clone();
                self.set_state(&name);
            }
        }
        let current = self.current_state.clone();
        let next = self.transitions.iter().find_map(|edge| {
            if edge.from != current && edge.from != "*" {
                return None;
            }
            let value = self.params.get(&edge.param).copied().unwrap_or(0.0);
            let pass = if edge.greater {
                value > edge.threshold
            } else {
                value < edge.threshold
            };
            pass.then(|| edge.to.clone())
        });
        if let Some(name) = next {
            self.set_state(&name);
        }
    }

    /// Moves the clocks forward by `dt` seconds of play time.
    pub fn advance(&mut self, dt: f32) {
        self.apply_transitions();
        if self.playing {
            self.time += dt * self.speed;
        }
        if let Some(old) = &mut self.fading_out {
            old.time += dt * old.speed;
            old.weight -= dt / old.duration;
            if old.weight <= 0.0 {
                self.fading_out = None;
            }
        }
    }
}

impl Default for AnimatorComponent {
    fn default() -> Self {
        Self {
            clip_index: 0,
            speed: 1.0,
            playing: true,
            looping: true,
            time: 0.0,
            fading_out: None,
            bones: Default::default(),
            states: Vec::new(),
            transitions: Vec::new(),
            current_state: String::new(),
            params: Default::default(),
        }
    }
}

/// First-person character controller: walking and mouse look.
/// The Actor origin is the centre of the body capsule.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlayerComponent {
    pub walk_speed: f32,
    pub sprint_speed: f32,
    /// Degrees of rotation per mouse count.
    pub mouse_sensitivity: f32,
    pub radius: f32,
    /// Total capsule height in metres.
    pub height: f32,
    /// Camera height above the Actor origin.
    pub eye_offset: f32,
    #[serde(skip)]
    pub vertical_velocity: f32,
    /// How far the feet are above the ground under the middle of the body, whose round end
    /// rests on its side where the ground slopes. A visible body goes down by that much.
    #[serde(skip)]
    pub feet_gap: f32,
    /// A script holds this player: no walking and no looking around.
    #[serde(skip)]
    pub frozen: bool,
    /// What the player holds down, one bit per name in [`PLAYER_KEYS`].
    #[serde(skip)]
    pub keys: u32,
    /// How loud the person playing is speaking, 0 to 1.
    #[serde(skip)]
    pub voice: f32,
    /// How this player's voice sounds on this computer.
    #[serde(skip)]
    pub hearing: Hearing,
    /// The name the person playing goes by, if known.
    #[serde(skip)]
    pub nick: String,
    #[serde(default = "default_jump")]
    pub jump_speed: f32,
    #[serde(default = "default_crouch")]
    pub crouch_height: f32,
    #[serde(skip)]
    pub crouching: bool,
    #[serde(skip)]
    pub grounded: bool,
    /// True for one frame when a footstep should be heard.
    #[serde(skip)]
    pub stepped: bool,
    #[serde(skip)]
    pub stride: f32,
    #[serde(skip)]
    pub jump_held: bool,
    /// When true, the camera orbits behind/above the player (Animal Crossing / 3rd person style).
    #[serde(default)]
    pub third_person: bool,
    #[serde(default = "default_cam_dist")]
    pub camera_distance: f32,
    #[serde(default = "default_cam_yaw")]
    pub camera_yaw_deg: f32,
    #[serde(default = "default_cam_pitch")]
    pub camera_pitch_deg: f32,
    #[serde(default = "default_cam_look_offset")]
    pub camera_look_offset: Vec3,
    #[serde(default = "default_cam_fov")]
    pub camera_fov: f32,
    /// When true, the OS cursor stays unlocked & visible during gameplay for clicking water/UI.
    #[serde(default)]
    pub free_cursor: bool,
    #[serde(default = "default_move_rel")]
    pub move_relative_to_camera: bool,
    /// A view a script chose instead of the player's own: from, towards, degrees of view.
    #[serde(skip)]
    pub camera_view: Option<(Vec3, Vec3, f32)>,
    /// That view moves with the player: its places count from where the player is.
    #[serde(skip)]
    pub camera_view_follows: bool,
    #[serde(skip)]
    pub shake: Shake,
}

/// The view trembles for a while, less and less.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Shake {
    /// Degrees at the start.
    pub strength: f32,
    /// Seconds until it is over.
    pub left: f32,
    /// Seconds it takes altogether.
    pub time: f32,
}

impl Shake {
    /// How the view is turned now.
    pub fn turn(&self) -> ad_core::Quat {
        if self.left <= 0.0 || self.strength <= 0.0 {
            return ad_core::Quat::IDENTITY;
        }
        // Waves that never meet again look like chance.
        let wave = |a: f32, b: f32| ((self.left * a).sin() + (self.left * b).sin()) * 0.5;
        let now = self.strength.to_radians() * (self.left / self.time.max(1e-3)).min(1.0);
        ad_core::Quat::from_euler(
            ad_core::EulerRot::YXZ,
            wave(61.0, 97.0) * now,
            wave(73.0, 113.0) * now,
            wave(53.0, 89.0) * now * 0.6,
        )
    }
}

fn default_jump() -> f32 {
    6.2
}
fn default_crouch() -> f32 {
    1.15
}
fn default_cam_dist() -> f32 {
    12.75
}
fn default_cam_yaw() -> f32 {
    150.0
}
fn default_cam_pitch() -> f32 {
    38.0
}
fn default_cam_look_offset() -> Vec3 {
    Vec3::new(0.0, 0.9, 0.0)
}
fn default_cam_fov() -> f32 {
    48.0
}
fn default_move_rel() -> bool {
    true
}

/// How a player's voice arrives at the listener of this computer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hearing {
    /// 0 to 1. `None` leaves it to the distance alone.
    pub volume: Option<f32>,
    /// 0 is clear, 1 is through a thick wall.
    pub muffled: f32,
    /// Whether it comes from where the player is, or is equally loud in both ears.
    pub from_place: bool,
}

impl Default for Hearing {
    fn default() -> Self {
        Self {
            volume: None,
            muffled: 0.0,
            from_place: true,
        }
    }
}

/// Keys that the host hears about from every player.
pub const PLAYER_KEYS: [&str; 15] = [
    "W", "A", "S", "D", "SHIFT", "SPACE", "E", "F", "G", "Q", "R", "MOUSE1", "MOUSE2", "TAB",
    "CTRL",
];

impl PlayerComponent {
    pub fn is_key_down(&self, name: &str) -> bool {
        PLAYER_KEYS
            .iter()
            .position(|key| key.eq_ignore_ascii_case(name))
            .is_some_and(|bit| self.keys >> bit & 1 == 1)
    }

    /// Place and rotation of a camera at `from` that looks towards `to`.
    fn look(from: Vec3, to: Vec3) -> (Vec3, ad_core::Quat) {
        let dir = (to - from).normalize_or(Vec3::NEG_Z);
        // Straight down, north is at the top.
        let up_hint = if dir.y.abs() > 0.9999 { Vec3::NEG_Z } else { Vec3::Y };
        let right = dir.cross(up_hint).normalize_or(Vec3::X);
        let up = right.cross(dir);
        (from, ad_core::Quat::from_mat3(&ad_core::Mat3::from_cols(right, up, -dir)))
    }

    /// Computes the world-space third-person camera transform for a player at `player_pos`.
    pub fn third_person_camera(&self, player_pos: Vec3) -> (Vec3, ad_core::Quat) {
        if let Some((from, to, _)) = self.camera_view {
            let start = if self.camera_view_follows { player_pos } else { Vec3::ZERO };
            return Self::look(start + from, start + to);
        }
        let target = player_pos + self.camera_look_offset;
        let yaw = self.camera_yaw_deg.to_radians();
        let pitch = self.camera_pitch_deg.clamp(5.0, 85.0).to_radians();
        let dist = self.camera_distance.clamp(2.0, 60.0);
        let horiz = dist * pitch.cos();
        let offset = Vec3::new(yaw.sin() * horiz, dist * pitch.sin(), yaw.cos() * horiz);
        let cam_pos = target + offset;
        Self::look(cam_pos, target)
    }
}

impl Default for PlayerComponent {
    fn default() -> Self {
        Self {
            walk_speed: 3.2,
            sprint_speed: 5.5,
            mouse_sensitivity: 0.12,
            radius: 0.35,
            height: 1.8,
            eye_offset: 0.7,
            vertical_velocity: 0.0,
            feet_gap: 0.0,
            frozen: false,
            keys: 0,
            voice: 0.0,
            hearing: Hearing::default(),
            nick: String::new(),
            jump_speed: 6.2,
            crouch_height: 1.15,
            crouching: false,
            grounded: false,
            stepped: false,
            stride: 0.0,
            jump_held: false,
            third_person: false,
            camera_distance: default_cam_dist(),
            camera_yaw_deg: default_cam_yaw(),
            camera_pitch_deg: default_cam_pitch(),
            camera_look_offset: default_cam_look_offset(),
            camera_fov: default_cam_fov(),
            free_cursor: false,
            move_relative_to_camera: true,
            camera_view: None,
            camera_view_follows: false,
            shake: Default::default(),
        }
    }
}

#[cfg(test)]
mod animator_tests {
    use super::*;

    #[test]
    fn new_clip_fades_in_while_the_old_one_keeps_playing() {
        let mut anim = AnimatorComponent {
            clip_index: 3,
            time: 1.0,
            speed: 2.0,
            ..Default::default()
        };
        anim.play(1, false, 1.0, 0.2);
        assert_eq!((anim.clip_index, anim.time, anim.looping), (1, 0.0, false));
        anim.advance(0.1);
        let old = anim.fading_out.as_ref().unwrap();
        assert_eq!((old.clip_index, old.looping), (3, true));
        assert!((old.time - 1.2).abs() < 1e-5 && (old.weight - 0.5).abs() < 1e-5);
        anim.advance(0.11);
        assert!(anim.fading_out.is_none());
        assert!((anim.time - 0.21).abs() < 1e-5);
    }
}

/// Discriminated component payload held inside an Actor.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ComponentKind {
    StaticMesh(StaticMeshComponent),
    DirectionalLight(DirectionalLightComponent),
    PointLight(PointLightComponent),
    SpotLight(SpotLightComponent),
    Camera(CameraComponent),
    LuaScript(LuaScriptComponent),
    RigidBody(RigidBodyComponent),
    AudioSource(AudioSourceComponent),
    Animator(AnimatorComponent),
    Terrain(TerrainComponent),
    Player(PlayerComponent),
    PaintLayer(crate::paint::PaintLayerComponent),
    Strands(crate::strands::StrandsComponent),
    Particles(crate::particles::ParticleComponent),
    WorldLabel(crate::world_ui::WorldLabelComponent),
    Ocean(crate::ocean::OceanComponent),
    Line(crate::line::LineComponent),
}

impl ComponentKind {
    pub fn type_name(&self) -> &'static str {
        match self {
            Self::StaticMesh(_) => "StaticMeshComponent",
            Self::DirectionalLight(_) => "DirectionalLightComponent",
            Self::PointLight(_) => "PointLightComponent",
            Self::SpotLight(_) => "SpotLightComponent",
            Self::Camera(_) => "CameraComponent",
            Self::LuaScript(_) => "LuaScriptComponent",
            Self::RigidBody(_) => "RigidBodyComponent",
            Self::AudioSource(_) => "AudioSourceComponent",
            Self::Animator(_) => "AnimatorComponent",
            Self::Terrain(_) => "TerrainComponent",
            Self::Player(_) => "PlayerComponent",
            Self::PaintLayer(_) => "PaintLayerComponent",
            Self::Strands(_) => "StrandsComponent",
            Self::Particles(_) => "ParticleComponent",
            Self::WorldLabel(_) => "WorldLabelComponent",
            Self::Ocean(_) => "OceanComponent",
            Self::Line(_) => "LineComponent",
        }
    }

    pub fn scene_component(&self) -> Option<&SceneComponent> {
        match self {
            Self::StaticMesh(c) => Some(&c.scene),
            Self::DirectionalLight(c) => Some(&c.scene),
            Self::PointLight(c) => Some(&c.scene),
            Self::SpotLight(c) => Some(&c.scene),
            Self::Camera(c) => Some(&c.scene),
            Self::Terrain(c) => Some(&c.scene),
            Self::Strands(c) => Some(&c.scene),
            Self::Particles(c) => Some(&c.scene),
            Self::WorldLabel(c) => Some(&c.scene),
            Self::Ocean(c) => Some(&c.scene),
            Self::Line(c) => Some(&c.scene),
            Self::LuaScript(_)
            | Self::RigidBody(_)
            | Self::AudioSource(_)
            | Self::Animator(_)
            | Self::Player(_)
            | Self::PaintLayer(_) => None,
        }
    }

    pub fn scene_component_mut(&mut self) -> Option<&mut SceneComponent> {
        match self {
            Self::StaticMesh(c) => Some(&mut c.scene),
            Self::DirectionalLight(c) => Some(&mut c.scene),
            Self::PointLight(c) => Some(&mut c.scene),
            Self::SpotLight(c) => Some(&mut c.scene),
            Self::Camera(c) => Some(&mut c.scene),
            Self::Terrain(c) => Some(&mut c.scene),
            Self::Strands(c) => Some(&mut c.scene),
            Self::Particles(c) => Some(&mut c.scene),
            Self::WorldLabel(c) => Some(&mut c.scene),
            Self::Ocean(c) => Some(&mut c.scene),
            Self::Line(c) => Some(&mut c.scene),
            Self::LuaScript(_)
            | Self::RigidBody(_)
            | Self::AudioSource(_)
            | Self::Animator(_)
            | Self::Player(_)
            | Self::PaintLayer(_) => None,
        }
    }
}

/// Component wrapper inside an Actor (UE5 UActorComponent).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActorComponent {
    pub id: ComponentId,
    pub name: String,
    pub active: bool,
    pub kind: ComponentKind,
}

impl ActorComponent {
    pub fn new(name: impl Into<String>, kind: ComponentKind) -> Self {
        Self {
            id: EntityId::new(),
            name: name.into(),
            active: true,
            kind,
        }
    }
}
