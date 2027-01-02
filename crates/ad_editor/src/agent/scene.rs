//! Changes actors and settings by what the AI writes as JSON, and keeps its file work inside of
//! the project.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use ad_core::files;
use ad_world::{Actor, ActorComponent, ActorId, ComponentKind, World};
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::{json, Value};

/// Every kind of component, as it is when new.
pub fn new_kind(kind: &str) -> Result<ComponentKind, String> {
    macro_rules! kinds {
        ($($name:ident),*) => {
            match kind {
                $(stringify!($name) => Ok(ComponentKind::$name(Default::default())),)*
                _ => Err(format!("There is no component {kind}; there are: {}", [$(stringify!($name)),*].join(", "))),
            }
        };
    }
    kinds!(
        StaticMesh,
        DirectionalLight,
        PointLight,
        SpotLight,
        Camera,
        LuaScript,
        RigidBody,
        AudioSource,
        Animator,
        Terrain,
        Player,
        PaintLayer,
        Strands,
        Particles,
        WorldLabel,
        Ocean,
        Line
    )
}

/// A tag of an enum, as serde writes it: the one key, with a capital letter.
fn tag(value: &Value) -> Option<&str> {
    let object = value.as_object().filter(|object| object.len() == 1)?;
    let key = object.keys().next()?;
    key.starts_with(|c: char| c.is_ascii_uppercase())
        .then_some(key)
}

fn merge(base: &mut Value, patch: &Value) {
    let other_variant = matches!((tag(base), tag(patch)), (Some(a), Some(b)) if a != b);
    match (base, patch) {
        (Value::Object(base), Value::Object(patch)) if !other_variant => {
            for (key, value) in patch {
                merge(base.entry(key.clone()).or_insert(Value::Null), value);
            }
        }
        (base, patch) => base.clone_from(patch),
    }
}

/// A field of the patch that came to nothing, so its name is wrong.
fn lost(patch: &Value, result: &Value) -> Option<String> {
    let Value::Object(patch) = patch else {
        return None;
    };
    for (key, value) in patch {
        match result.get(key) {
            Some(now) => {
                if let Some(deeper) = lost(value, now) {
                    return Some(format!("{key}.{deeper}"));
                }
            }
            // Empty lists and missing values are not written down.
            None if value.is_null() || value.as_array().is_some_and(Vec::is_empty) => {}
            None => {
                let there: Vec<&str> = result
                    .as_object()
                    .into_iter()
                    .flat_map(|o| o.keys())
                    .map(String::as_str)
                    .collect();
                return Some(format!("{key} (there are: {})", there.join(", ")));
            }
        }
    }
    None
}

/// `thing` with the fields of `patch` put over its own.
pub fn patched<T: Serialize + DeserializeOwned>(thing: &T, patch: &Value) -> Result<T, String> {
    let mut value = serde_json::to_value(thing).map_err(|e| e.to_string())?;
    merge(&mut value, patch);
    let new: T = serde_json::from_value(value).map_err(|e| format!("That does not fit: {e}"))?;
    let written = serde_json::to_value(&new).map_err(|e| e.to_string())?;
    match lost(patch, &written) {
        Some(field) => Err(format!("There is no field {field}")),
        None => Ok(new),
    }
}

/// The name of a kind is the one key that it is written with.
fn name_of(kind: &ComponentKind) -> String {
    let value = serde_json::to_value(kind).unwrap_or_default();
    tag(&value).unwrap_or_default().to_string()
}

fn patched_kind(kind: &ComponentKind, set: &Value) -> Result<ComponentKind, String> {
    patched(kind, &json!({ name_of(kind): set }))
}

pub fn find(world: &World, which: &str) -> Result<ActorId, String> {
    let by_id = world.actors.iter().find(|a| a.id.0.to_string() == which);
    if let Some(actor) = by_id {
        return Ok(actor.id);
    }
    let named: Vec<&Actor> = world.actors.iter().filter(|a| a.name == which).collect();
    match named.as_slice() {
        [one] => Ok(one.id),
        [] => Err(format!("There is no actor {which}")),
        many => {
            let ids: Vec<String> = many.iter().map(|a| a.id.0.to_string()).collect();
            Err(format!(
                "{} actors are called {which}; say which by id: {}",
                many.len(),
                ids.join(", ")
            ))
        }
    }
}

/// Applies what `add_actor` and `edit_actor` were given. All of it or nothing.
pub fn edit(actor: &mut Actor, input: &Value) -> Result<(), String> {
    let mut new = actor.clone();
    for (field, value) in input.as_object().ok_or("The input has to be an object")? {
        let wrong = |what: &str| format!("{field} has to be {what}");
        let text = || {
            value
                .as_str()
                .map(str::to_string)
                .ok_or_else(|| wrong("a text"))
        };
        let three = || serde_json::from_value(value.clone()).map_err(|_| wrong("[x, y, z]"));
        match field.as_str() {
            "actor" | "components" | "remove_components" => {}
            "name" => new.name = text()?,
            "class_name" => new.class_name = text()?,
            "tags" => {
                new.tags =
                    serde_json::from_value(value.clone()).map_err(|_| wrong("a list of texts"))?
            }
            "enabled" => new.enabled = value.as_bool().ok_or_else(|| wrong("true or false"))?,
            "position" => new.root_transform.position = three()?,
            "rotation_deg" => new.root_transform.rotation_deg = three()?,
            "scale" => new.root_transform.scale = three()?,
            _ => return Err(format!("An actor has no field {field}")),
        }
    }
    for name in input["remove_components"].as_array().into_iter().flatten() {
        let name = name
            .as_str()
            .ok_or("remove_components has to be a list of names")?;
        let before = new.components.len();
        new.components.retain(|c| c.name != name);
        if new.components.len() == before {
            return Err(format!("There is no component {name}"));
        }
    }
    for wanted in input["components"].as_array().into_iter().flatten() {
        let (name, kind) = (wanted["name"].as_str(), wanted["type"].as_str());
        let label = name.or(kind).ok_or("A component needs a name or a type")?;
        let at = new.components.iter().position(|c| match name {
            Some(name) => c.name == name,
            None => kind.is_some_and(|kind| name_of(&c.kind) == kind),
        });
        let at = match at {
            Some(at) => {
                if kind.is_some_and(|kind| name_of(&new.components[at].kind) != kind) {
                    return Err(format!(
                        "{label} is a {}; remove it first",
                        name_of(&new.components[at].kind)
                    ));
                }
                at
            }
            None => {
                let kind = kind.ok_or_else(|| {
                    format!("There is no component {label}; give its type to add it")
                })?;
                new.components
                    .push(ActorComponent::new(label, new_kind(kind)?));
                new.components.len() - 1
            }
        };
        let component = &mut new.components[at];
        if let Some(set) = wanted.get("set") {
            component.kind =
                patched_kind(&component.kind, set).map_err(|why| format!("{label}: {why}"))?;
        }
        if let Some(active) = wanted["active"].as_bool() {
            component.active = active;
        }
    }
    *actor = new;
    Ok(())
}

/// Where a file of the project lies. What the editor and GitHub note for themselves is left alone.
pub fn place(root: &Path, name: &str) -> Result<PathBuf, String> {
    let own = |part: &str| {
        [".adgit", ".git"]
            .iter()
            .any(|n| part.trim_end_matches(['.', ' ']).eq_ignore_ascii_case(n))
    };
    files::within(root, name)
        .filter(|_| !name.split(['/', '\\']).any(own))
        .ok_or_else(|| format!("{name} is not a file of the project"))
}

/// A copy of what is about to be lost, below `.adcache/agent_backup`.
pub fn back_up(root: &Path, file: &Path) -> std::io::Result<()> {
    if !file.is_file() {
        return Ok(());
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let inside = file.strip_prefix(root).unwrap_or(Path::new("file"));
    let copy = root
        .join(".adcache/agent_backup")
        .join(now.to_string())
        .join(inside);
    std::fs::create_dir_all(copy.parent().unwrap_or(root))?;
    std::fs::copy(file, copy).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_actor_is_built_and_changed_by_json() {
        let mut actor = Actor::new("Box", "AActor");
        let input = json!({ "position": [1.0, 2.0, 3.0], "components": [
            { "type": "StaticMesh", "name": "Mesh", "set": { "shape": "Sphere", "material": { "roughness": 0.25 } } },
            { "type": "LuaScript", "set": { "source": "function Tick() end" } },
        ] });
        edit(&mut actor, &input).unwrap();
        assert_eq!(actor.root_transform.position.to_array(), [1.0, 2.0, 3.0]);
        let ComponentKind::StaticMesh(mesh) = &actor.components[0].kind else {
            panic!()
        };
        assert_eq!(mesh.material.roughness, 0.25);
        assert_eq!(actor.components[1].name, "LuaScript");

        // The rest stays when one field changes.
        edit(&mut actor, &json!({ "components": [{ "name": "Mesh", "set": { "material": { "metallic": 1.0 } } }] })).unwrap();
        let ComponentKind::StaticMesh(mesh) = &actor.components[0].kind else {
            panic!()
        };
        assert_eq!(
            (mesh.material.roughness, mesh.material.metallic),
            (0.25, 1.0)
        );
    }

    #[test]
    fn a_wrong_name_is_told_and_nothing_changes() {
        let mut actor = Actor::new("Box", "AActor");
        let before = actor.clone();
        let wrong = json!({ "name": "New", "components": [{ "type": "PointLight", "set": { "brightnes": 5 } }] });
        let why = edit(&mut actor, &wrong).unwrap_err();
        assert!(
            why.contains("brightnes") && why.contains("intensity"),
            "{why}"
        );
        assert_eq!(actor, before);
        assert!(edit(&mut actor, &json!({ "positon": [0, 0, 0] })).is_err());
    }

    #[test]
    fn every_kind_can_be_made_and_written_down() {
        let names = "StaticMesh DirectionalLight PointLight SpotLight Camera LuaScript RigidBody AudioSource \
                     Animator Terrain Player PaintLayer Strands Particles WorldLabel Ocean Line";
        for name in names.split_whitespace() {
            assert_eq!(name_of(&new_kind(name).unwrap()), name);
        }
    }

    #[test]
    fn files_stay_inside_of_the_project() {
        let root = Path::new("/p");
        assert!(place(root, "Content/a.lua").is_ok());
        for bad in ["../a", "a/../../b", ".adgit/link.json", ".GIT./config"] {
            assert!(place(root, bad).is_err(), "{bad}");
        }
    }
}
