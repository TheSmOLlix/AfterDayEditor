use std::sync::Mutex;

use ad_core::FastMap;

use crate::actor::{Actor, ActorId};

/// Remembers where in the list every actor is, so that scripts do not look through the whole
/// list for every call. The list may change freely: a place that no longer fits is noticed, and
/// all of them are looked up again.
#[derive(Default)]
pub struct Places(Mutex<FastMap<ActorId, u32>>);

impl Clone for Places {
    fn clone(&self) -> Self {
        Self::default()
    }
}

/// Two worlds are the same wherever their actors were looked for.
impl PartialEq for Places {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl std::fmt::Debug for Places {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Places")
    }
}

impl Places {
    /// The first actor of `actors` with this id.
    pub(crate) fn find(&self, actors: &[Actor], id: ActorId) -> Option<usize> {
        // Few are looked through sooner than remembered.
        if actors.len() < 16 {
            return actors.iter().position(|a| a.id == id);
        }
        let mut places = self.0.lock().unwrap_or_else(|broken| broken.into_inner());
        if let Some(&place) = places.get(&id) {
            if actors.get(place as usize).is_some_and(|a| a.id == id) {
                return Some(place as usize);
            }
        }
        // Scripts often ask for something that is gone, which must not cost more than a look.
        let place = actors.iter().position(|a| a.id == id)?;
        places.clear();
        for (index, actor) in actors.iter().enumerate() {
            places.entry(actor.id).or_insert(index as u32);
        }
        Some(place)
    }
}

#[cfg(test)]
mod tests {
    use crate::{Actor, World};

    #[test]
    fn actors_are_found_while_others_come_and_go() {
        let mut world = World::new("Many");
        let mut ids: Vec<_> = (0..100).map(|i| world.spawn_actor(Actor::new(i.to_string(), "AActor"))).collect();
        let all_there = |world: &World, ids: &[crate::ActorId]| {
            ids.iter().all(|id| world.find_actor(*id).is_some_and(|a| a.id == *id))
        };
        assert!(all_there(&world, &ids));
        let gone = ids.remove(20);
        world.mark_destroy(gone);
        assert!(world.find_actor(gone).is_none());
        world.flush_destroyed();
        assert!(world.find_actor(gone).is_none() && all_there(&world, &ids));
        world.actors.swap(0, 70);
        ids.push(world.spawn_actor(Actor::new("new", "AActor")));
        assert!(all_there(&world, &ids) && all_there(&world.clone(), &ids));
        world.actors.truncate(3);
        assert_eq!(ids.iter().filter(|id| world.find_actor(**id).is_some()).count(), 3);
    }
}
