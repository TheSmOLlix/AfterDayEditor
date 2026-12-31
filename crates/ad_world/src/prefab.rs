use std::path::Path;

use ad_core::files;

use crate::actor::Actor;
use crate::component::ComponentId;

/// An actor saved as `.adactor.json`, used as a template.
#[derive(Debug, Clone)]
pub struct Prefab {
    pub actor: Actor,
}

impl Prefab {
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        let json = files::read_to_string(path)?;
        Ok(Self {
            actor: serde_json::from_str(&json)?,
        })
    }
}

/// Spawns a copy of `prefab` with new ids, keeping the instance name and transform.
pub fn instantiate(prefab: &Actor, instance: &Actor) -> Actor {
    let mut spawned = prefab.clone();
    spawned.id = instance.id;
    spawned.name = instance.name.clone();
    spawned.root_transform = instance.root_transform;
    spawned.enabled = instance.enabled;
    spawned.tags = instance.tags.clone();
    for component in &mut spawned.components {
        if let Some(src) = instance.components.iter().find(|c| c.name == component.name) {
            component.id = src.id;
        } else {
            component.id = ComponentId::new();
        }
    }
    spawned.prefab_path = instance.prefab_path.clone();
    apply_overrides(&mut spawned, instance);
    spawned
}

/// Fields the instance changed on top of the prefab stay as they are on the instance.
fn apply_overrides(spawned: &mut Actor, instance: &Actor) {
    spawned.root_transform = instance.root_transform;
    spawned.name = instance.name.clone();
    spawned.enabled = instance.enabled;
    spawned.tags = instance.tags.clone();
    for over in &instance.components {
        if let Some(dst) = spawned.components.iter_mut().find(|c| c.name == over.name) {
            dst.active = over.active;
            dst.kind = over.kind.clone();
            dst.id = over.id;
        } else {
            spawned.components.push(over.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::component::{ComponentKind, MeshShape, StaticMeshComponent};
    use ad_core::{Transform, Vec3};

    #[test]
    fn instance_keeps_its_place_and_changed_mesh() {
        let mut prefab = Actor::new("Crate", "AStaticMeshActor");
        prefab.add_component(
            "StaticMesh",
            ComponentKind::StaticMesh(StaticMeshComponent {
                shape: MeshShape::Cube,
                ..Default::default()
            }),
        );
        let mut instance = Actor::new("Crate_2", "AStaticMeshActor")
            .with_transform(Transform::from_position(Vec3::new(3.0, 0.0, 1.0)));
        instance.prefab_path = Some("Content/Crate.adactor.json".into());
        instance.add_component(
            "StaticMesh",
            ComponentKind::StaticMesh(StaticMeshComponent {
                shape: MeshShape::Sphere,
                ..Default::default()
            }),
        );
        let spawned = instantiate(&prefab, &instance);
        assert_eq!(spawned.root_transform.position, Vec3::new(3.0, 0.0, 1.0));
        match &spawned.components[0].kind {
            ComponentKind::StaticMesh(mesh) => assert_eq!(mesh.shape, MeshShape::Sphere),
            _ => panic!("mesh"),
        }
    }
}
