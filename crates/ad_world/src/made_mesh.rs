//! Meshes that are described by a line of text instead of a file.
//!
//! - `shape:sphere:radius:height`
//! - `shape:cylinder:top_radius:bottom_radius:height`
//! - `shape:torus:inner_radius:outer_radius`
//! - `shape:box:x:y:z`
//! - `shape:quad:x:y` stands upright and faces +Z
//! - `shape:triangles:x,y,z,x,y,z,...` has flat faces, seen from both sides
//! - `<mesh id>#hide=Node,Node;show=Node;paint=Node/Material:r,g,b,a,metallic,roughness,er,eg,eb`
//!   is an imported model with other parts and colours.
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use uuid::Uuid;

fn specs() -> &'static Mutex<HashMap<Uuid, String>> {
    static SPECS: OnceLock<Mutex<HashMap<Uuid, String>>> = OnceLock::new();
    SPECS.get_or_init(Default::default)
}

/// The id under which the renderer finds the described mesh. The same text has the same id.
pub fn made_mesh(spec: &str) -> Uuid {
    // FNV-1a
    let hash = spec.bytes().fold(0x6c62272e07bb014262b821756295c58d_u128, |h, b| {
        (h ^ b as u128).wrapping_mul(0x0000000001000000000000000000013b)
    });
    let id = Uuid::from_u128(hash);
    if let Ok(mut specs) = specs().lock() {
        specs.entry(id).or_insert_with(|| spec.to_string());
    }
    id
}

pub fn made_mesh_spec(id: &Uuid) -> Option<String> {
    specs().lock().ok()?.get(id).cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_description_is_found_by_its_id() {
        let id = made_mesh("shape:box:1:2:3");
        assert_eq!(id, made_mesh("shape:box:1:2:3"));
        assert_ne!(id, made_mesh("shape:box:1:2:4"));
        assert_eq!(made_mesh_spec(&id).as_deref(), Some("shape:box:1:2:3"));
    }
}
