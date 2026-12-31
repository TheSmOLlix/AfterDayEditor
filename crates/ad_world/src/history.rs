use crate::world::World;

/// Undo/redo history that stores compact JSON snapshots instead of live `World` clones.
///
/// Runtime particle buffers and other `#[serde(skip)]` fields are left out, so a large
/// level no longer keeps dozens of full simulation copies in memory.
#[derive(Debug, Clone)]
pub struct WorldHistory {
    committed: Option<Vec<u8>>,
    undo_stack: Vec<Vec<u8>>,
    redo_stack: Vec<Vec<u8>>,
    limit: usize,
}

impl Default for WorldHistory {
    fn default() -> Self {
        Self::new(64)
    }
}

impl WorldHistory {
    pub fn new(limit: usize) -> Self {
        Self {
            committed: None,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            limit: limit.max(1),
        }
    }

    /// Forget all history and use `world` as the new baseline (e.g. after loading a scene).
    pub fn reset(&mut self, world: &World) {
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.committed = pack(world);
    }

    /// Records `world` as a new undo step if it differs from the last committed state.
    /// Returns `true` when a step was recorded.
    pub fn observe(&mut self, world: &World) -> bool {
        let Some(now) = pack(world) else {
            return false;
        };
        match &self.committed {
            None => {
                self.committed = Some(now);
                false
            }
            Some(prev) if prev == &now => false,
            Some(_) => {
                let prev = self.committed.replace(now).unwrap();
                self.undo_stack.push(prev);
                if self.undo_stack.len() > self.limit {
                    self.undo_stack.remove(0);
                }
                self.redo_stack.clear();
                true
            }
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    /// Steps back; returns the world state that should replace the current one.
    pub fn undo(&mut self) -> Option<World> {
        let target = self.undo_stack.pop()?;
        if let Some(current) = self.committed.replace(target.clone()) {
            self.redo_stack.push(current);
        }
        unpack(&target)
    }

    /// Steps forward; returns the world state that should replace the current one.
    pub fn redo(&mut self) -> Option<World> {
        let target = self.redo_stack.pop()?;
        if let Some(current) = self.committed.replace(target.clone()) {
            self.undo_stack.push(current);
        }
        unpack(&target)
    }
}

fn pack(world: &World) -> Option<Vec<u8>> {
    serde_json::to_vec(world).ok()
}

fn unpack(bytes: &[u8]) -> Option<World> {
    serde_json::from_slice(bytes).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::component::MeshShape;
    use ad_core::Vec3;

    #[test]
    fn undo_redo_roundtrip() {
        let mut world = World::new("T");
        let mut history = WorldHistory::default();
        assert!(!history.observe(&world)); // baseline
        assert!(!history.observe(&world)); // unchanged

        world.spawn_primitive_actor("A", MeshShape::Cube, Vec3::ZERO);
        assert!(history.observe(&world));
        world.spawn_primitive_actor("B", MeshShape::Sphere, Vec3::ONE);
        assert!(history.observe(&world));
        assert!(history.can_undo() && !history.can_redo());

        world = history.undo().unwrap();
        assert_eq!(world.actors.len(), 1);
        world = history.undo().unwrap();
        assert_eq!(world.actors.len(), 0);
        assert!(history.undo().is_none());

        world = history.redo().unwrap();
        assert_eq!(world.actors.len(), 1);

        // New edit after undo clears redo.
        world.spawn_primitive_actor("C", MeshShape::Cube, Vec3::ZERO);
        assert!(history.observe(&world));
        assert!(!history.can_redo());
    }

    #[test]
    fn limit_is_respected_and_reset_clears() {
        let mut world = World::new("T");
        let mut history = WorldHistory::new(2);
        history.observe(&world);
        for i in 0..5 {
            world.spawn_primitive_actor(format!("A{i}"), MeshShape::Cube, Vec3::ZERO);
            history.observe(&world);
        }
        let mut steps = 0;
        while history.undo().is_some() {
            steps += 1;
        }
        assert_eq!(steps, 2);
        history.reset(&world);
        assert!(!history.can_undo() && !history.can_redo());
    }
}
