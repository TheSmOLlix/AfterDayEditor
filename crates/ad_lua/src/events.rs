//! What saves scripts from counting and comparing in every `Tick`: timers, smooth movement,
//! messages, and functions that are called when something happens.

use std::collections::HashMap;

use ad_core::{FastSet, Vec3};
use ad_world::{Actor, ActorId, ComponentId, ComponentKind, RigidBodyMode, World};
use mlua::{Function, Lua, Table, UserDataMethods, Value};

use crate::{bridge_of, player_mut, HostBridge, HostState, LuaActorHandle};

/// How far a player seen from behind reaches with `E`.
const REACH: f32 = 3.0;

/// The script something belongs to. It ends together with that script.
pub(crate) type Owner = (ActorId, ComponentId);

#[derive(Default)]
pub(crate) struct Events {
    /// The script that is running.
    pub current: Option<Owner>,
    last_id: u64,
    timers: Vec<Timer>,
    motions: Vec<Motion>,
    messages: Vec<Message>,
    /// Who is in whose trigger volume, both ways.
    inside: FastSet<(ActorId, ActorId)>,
    /// Players that held `E` in the last step.
    holding: FastSet<ActorId>,
    /// Templates that were spawned already.
    prefabs: HashMap<String, Actor>,
}

struct Timer {
    id: u64,
    owner: Owner,
    left: f32,
    every: Option<f32>,
    run: Function,
}

#[derive(Clone, Copy, PartialEq)]
enum Part {
    Place,
    Turn,
    Size,
}

struct Motion {
    actor: ActorId,
    owner: Owner,
    part: Part,
    from: Vec3,
    way: Vec3,
    gone: f32,
    time: f32,
    ease: fn(f32) -> f32,
    done: Option<Function>,
}

struct Message {
    /// Nobody in particular is everybody.
    to: Option<ActorId>,
    from: ActorId,
    name: String,
    value: Value,
}

/// A function of a script that is to be called now.
pub(crate) enum Call {
    /// Belongs to this very script.
    Own(Owner, Function),
    /// Every script of the actor that has a function of this name.
    Named(ActorId, &'static str, Option<ActorId>),
    Message { to: ActorId, from: ActorId, name: String, value: Value },
}

fn ease(name: Option<&str>) -> mlua::Result<fn(f32) -> f32> {
    fn bounce(t: f32) -> f32 {
        const N: f32 = 7.5625;
        const D: f32 = 2.75;
        let (t, up) = if t < 1.0 / D {
            (t, 0.0)
        } else if t < 2.0 / D {
            (t - 1.5 / D, 0.75)
        } else if t < 2.5 / D {
            (t - 2.25 / D, 0.9375)
        } else {
            (t - 2.625 / D, 0.984375)
        };
        N * t * t + up
    }
    Ok(match name.unwrap_or("smooth") {
        "linear" => |t| t,
        "smooth" => |t| t * t * (3.0 - 2.0 * t),
        "in" => |t| t * t * t,
        "out" => |t| 1.0 - (1.0 - t).powi(3),
        "back" => |t| 1.0 + 2.70158 * (t - 1.0).powi(3) + 1.70158 * (t - 1.0).powi(2),
        "bounce" => bounce,
        "elastic" => |t| {
            if t <= 0.0 || t >= 1.0 {
                return t;
            }
            1.0 + (2.0f32).powf(-10.0 * t) * ((t * 10.0 - 0.75) * std::f32::consts::TAU / 3.0).sin()
        },
        other => {
            return Err(mlua::Error::runtime(format!(
                "no movement is called \"{other}\", only linear, smooth, in, out, back, bounce and elastic"
            )))
        }
    })
}

impl Events {
    /// For another level, which may also have other templates.
    pub fn clear(&mut self) {
        let last_id = self.last_id;
        *self = Self { last_id, ..Default::default() };
    }

    /// A script starts anew or is gone.
    pub fn forget(&mut self, owner: Owner) {
        self.timers.retain(|t| t.owner != owner);
        self.motions.retain(|m| m.owner != owner);
    }

    /// Moves what is on its way.
    pub fn move_things(&mut self, world: &mut World, dt: f32, calls: &mut Vec<Call>) {
        self.motions.retain_mut(|motion| {
            let Some(actor) = world.find_actor_mut(motion.actor) else {
                return false;
            };
            motion.gone += dt;
            // Sixty steps of a sixtieth are not quite one.
            let done = motion.gone >= motion.time - 1e-4;
            let part = if done { 1.0 } else { (motion.ease)(motion.gone / motion.time) };
            let now = motion.from + motion.way * part;
            let place = &mut actor.root_transform;
            match motion.part {
                Part::Place => place.position = now,
                Part::Turn => place.rotation_deg = now,
                Part::Size => place.scale = now,
            }
            if done {
                if let Some(run) = motion.done.take() {
                    calls.push(Call::Own(motion.owner, run));
                }
            }
            !done
        });
    }

    /// Timers that ran out.
    pub fn count(&mut self, dt: f32, calls: &mut Vec<Call>) {
        self.timers.retain_mut(|timer| {
            timer.left -= dt;
            if timer.left > 0.0 {
                return true;
            }
            calls.push(Call::Own(timer.owner, timer.run.clone()));
            let Some(every) = timer.every else {
                return false;
            };
            // Keeps the beat, but does not make up for a long pause.
            timer.left = (timer.left + every).max(0.0);
            true
        });
    }

    /// Who came into a trigger volume or left one, as of the last physics step.
    pub fn find_visitors(&mut self, world: &World, calls: &mut Vec<Call>) {
        if world.trigger_overlaps.is_empty() && self.inside.is_empty() {
            return;
        }
        let mut now = FastSet::default();
        for &(a, b) in &world.trigger_overlaps {
            for pair in [(a, b), (b, a)] {
                if now.insert(pair) && !self.inside.contains(&pair) {
                    calls.push(Call::Named(pair.0, "OnEnter", Some(pair.1)));
                }
            }
        }
        for pair in self.inside.difference(&now) {
            calls.push(Call::Named(pair.0, "OnExit", Some(pair.1)));
        }
        self.inside = now;
    }

    pub fn take_messages(&mut self, world: &World, calls: &mut Vec<Call>) {
        for message in self.messages.drain(..) {
            let mut call = |to| {
                calls.push(Call::Message {
                    to,
                    from: message.from,
                    name: message.name.clone(),
                    value: message.value.clone(),
                })
            };
            match message.to {
                Some(to) => call(to),
                None => {
                    let listening = world.actors.iter().filter(|a| a.lua_scripts().next().is_some());
                    listening.for_each(|a| call(a.id));
                }
            }
        }
    }
}

/// What each player who just pressed `E` points at. Whoever is seen from behind points at
/// everything near by, the nearest first.
pub(crate) fn find_uses(st: &mut HostState) -> Vec<(ActorId, Vec<ActorId>)> {
    let mut uses = Vec::new();
    let mut holding = FastSet::default();
    for player in st.world.actors.iter().filter(|a| a.enabled && !a.pending_destroy) {
        let Some(role) = player.components.iter().find_map(|c| match &c.kind {
            ComponentKind::Player(p) if c.active => Some(p),
            _ => None,
        }) else {
            continue;
        };
        if !role.is_key_down("E") {
            continue;
        }
        holding.insert(player.id);
        if st.events.holding.contains(&player.id) {
            continue;
        }
        let place = player.root_transform.position;
        let targets = if role.third_person {
            let mut near = near(&st.world, place, REACH, None);
            near.retain(|(_, id)| *id != player.id);
            near.into_iter().map(|(_, id)| id).collect()
        } else {
            let Some((eyes, _)) = player.primary_camera() else {
                continue;
            };
            let (_, turn, from) = player.component_world_matrix(eyes).to_scale_rotation_translation();
            let hit = st.physics.look(from, turn * Vec3::NEG_Z, Some(player.id));
            hit.map(|hit| hit.actor_id).into_iter().collect()
        };
        uses.push((player.id, targets));
    }
    st.events.holding = holding;
    uses
}

/// Actors within a distance, the nearest first.
fn near(world: &World, place: Vec3, reach: f32, tag: Option<&str>) -> Vec<(f32, ActorId)> {
    let mut found: Vec<(f32, ActorId)> = world
        .actors
        .iter()
        .filter(|a| a.enabled && !a.pending_destroy)
        .map(|a| (a.root_transform.position.distance(place), a))
        .filter(|(away, a)| *away <= reach && tag.is_none_or(|tag| a.tags.iter().any(|t| t == tag)))
        .map(|(away, a)| (away, a.id))
        .collect();
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    found
}

fn handles(lua: &Lua, ids: impl IntoIterator<Item = ActorId>) -> mlua::Result<Table> {
    lua.create_sequence_from(ids.into_iter().map(|actor_id| LuaActorHandle { actor_id }))
}

/// The script that calls. Without one there is nobody to belong to.
fn owner(st: &HostState) -> mlua::Result<Owner> {
    st.events.current.ok_or_else(|| mlua::Error::runtime("only a running script can do this"))
}

fn start_timer(bridge: &HostBridge, after: f32, every: Option<f32>, run: Function) -> mlua::Result<u64> {
    if !after.is_finite() || every.is_some_and(|every| every <= 0.0) {
        return Err(mlua::Error::runtime("the time has to be more than 0 seconds"));
    }
    bridge.with_state(|st| {
        let owner = owner(st)?;
        st.events.last_id += 1;
        let id = st.events.last_id;
        st.events.timers.push(Timer { id, owner, left: after, every, run });
        Ok(id)
    })
}

/// self:move_to(x, y, z, seconds, how = "smooth", done = nil) and its sisters.
type Way = (f32, f32, f32, Option<f32>, Option<String>, Option<Function>);

fn start_motion(lua: &Lua, actor: ActorId, part: Part, way: Way) -> mlua::Result<()> {
    let (x, y, z, time, how, done) = way;
    let ease = ease(how.as_deref())?;
    bridge_of(lua)?.with_state(|st| {
        let owner = owner(st)?;
        let Some(at) = st.world.find_actor(actor).map(|a| a.root_transform) else {
            return Ok(());
        };
        let to = Vec3::new(x, y, z);
        let (from, way) = match part {
            Part::Place => (at.position, to - at.position),
            // The shorter way round.
            Part::Turn => (at.rotation_deg, (to - at.rotation_deg).map(|a| (a + 180.0).rem_euclid(360.0) - 180.0)),
            Part::Size => (at.scale, to - at.scale),
        };
        st.events.motions.retain(|m| m.actor != actor || m.part != part);
        let time = time.unwrap_or(1.0).max(1e-4);
        st.events.motions.push(Motion { actor, owner, part, from, way, gone: 0.0, time, ease, done });
        Ok(())
    })
}

pub(crate) fn add_methods<M: UserDataMethods<LuaActorHandle>>(methods: &mut M) {
    methods.add_method("move_to", |lua, this, way: Way| start_motion(lua, this.actor_id, Part::Place, way));
    methods.add_method("turn_to", |lua, this, way: Way| start_motion(lua, this.actor_id, Part::Turn, way));
    methods.add_method("scale_to", |lua, this, way: Way| start_motion(lua, this.actor_id, Part::Size, way));

    methods.add_method("stop_moving", |lua, this, ()| {
        bridge_of(lua)?.with_state(|st| st.events.motions.retain(|m| m.actor != this.actor_id));
        Ok(())
    });

    methods.add_method("is_moving", |lua, this, ()| {
        Ok(bridge_of(lua)?.with_state(|st| st.events.motions.iter().any(|m| m.actor == this.actor_id)))
    });

    // Its front is where a camera would look: along -Z.
    methods.add_method("look_at", |lua, this, (x, y, z): (f32, f32, f32)| {
        bridge_of(lua)?.with_world(|w| {
            if let Some(actor) = w.find_actor_mut(this.actor_id) {
                let place = &mut actor.root_transform;
                let way = Vec3::new(x, y, z) - place.position;
                let flat = way.x.hypot(way.z);
                if flat > 1e-4 {
                    place.rotation_deg.y = (-way.x).atan2(-way.z).to_degrees();
                }
                place.rotation_deg.x = way.y.atan2(flat).to_degrees();
            }
        });
        Ok(())
    });

    // self:distance_to(actor) in metres. Nothing is near what is gone.
    methods.add_method("distance_to", |lua, this, other: mlua::UserDataRef<LuaActorHandle>| {
        let other = other.actor_id;
        Ok(bridge_of(lua)?.with_world(|w| {
            let place = |id| w.find_actor(id).map(|a| a.root_transform.position);
            place(this.actor_id).zip(place(other)).map_or(f32::INFINITY, |(a, b)| a.distance(b))
        }))
    });

    methods.add_method("exists", |lua, this, ()| {
        Ok(bridge_of(lua)?.with_world(|w| w.find_actor(this.actor_id).is_some()))
    });

    methods.add_method("has_tag", |lua, this, tag: String| {
        Ok(bridge_of(lua)?.with_world(|w| w.find_actor(this.actor_id).is_some_and(|a| a.tags.contains(&tag))))
    });

    methods.add_method("add_tag", |lua, this, tag: String| {
        bridge_of(lua)?.with_world(|w| {
            if let Some(actor) = w.find_actor_mut(this.actor_id).filter(|a| !a.tags.contains(&tag)) {
                actor.tags.push(tag);
            }
        });
        Ok(())
    });

    methods.add_method("remove_tag", |lua, this, tag: String| {
        bridge_of(lua)?.with_world(|w| {
            if let Some(actor) = w.find_actor_mut(this.actor_id) {
                actor.tags.retain(|t| *t != tag);
            }
        });
        Ok(())
    });

    // actor:send(name, value) calls OnMessage(self, name, value, from) of its scripts.
    methods.add_method("send", |lua, this, (name, value): (String, Value)| {
        bridge_of(lua)?.with_state(|st| {
            let (from, _) = owner(st)?;
            st.events.messages.push(Message { to: Some(this.actor_id), from, name, value });
            Ok(())
        })
    });

    // player:shake(strength = 0.5, seconds = 0.4) shakes the view of this player.
    methods.add_method("shake", |lua, this, (strength, time): (Option<f32>, Option<f32>)| {
        bridge_of(lua)?.with_world(|w| {
            if let Some(player) = player_mut(w, this.actor_id) {
                let time = time.unwrap_or(0.4).clamp(0.01, 30.0);
                player.shake = ad_world::component::Shake {
                    strength: strength.unwrap_or(0.5).clamp(0.0, 10.0),
                    left: time,
                    time,
                };
            }
        });
        Ok(())
    });
}

pub(crate) fn add_engine(lua: &Lua, engine: &Table, bridge: &HostBridge) -> mlua::Result<()> {
    // Engine.after(seconds, function) calls it once, Engine.every(seconds, function) again and
    // again. Both return a number for Engine.cancel.
    let b = bridge.clone();
    engine.set("after", lua.create_function(move |_, (after, run)| start_timer(&b, after, None, run))?)?;
    let b = bridge.clone();
    engine.set("every", lua.create_function(move |_, (every, run)| start_timer(&b, every, Some(every), run))?)?;
    let b = bridge.clone();
    let cancel = move |_: &Lua, id: Option<u64>| {
        b.with_state(|st| st.events.timers.retain(|t| Some(t.id) != id));
        Ok(())
    };
    engine.set("cancel", lua.create_function(cancel)?)?;

    // Engine.set_speed(0.3) is slow motion, 1 is as usual. Only on this computer.
    let b = bridge.clone();
    let set_speed = move |_: &Lua, speed: f32| {
        b.with_state(|st| st.speed = if speed.is_finite() { speed.clamp(0.0, 4.0) } else { 1.0 });
        Ok(())
    };
    engine.set("set_speed", lua.create_function(set_speed)?)
}

pub(crate) fn add_world(lua: &Lua, world: &Table, bridge: &HostBridge) -> mlua::Result<()> {
    // World.spawn("Content/Crate.adactor.json", x, y, z, name = its own) makes a copy of an
    // actor saved in the project, with all its components and scripts.
    let b = bridge.clone();
    let spawn = move |_: &Lua, (file, x, y, z, name): (String, f32, f32, f32, Option<String>)| {
        b.with_state(|st| {
            if !st.events.prefabs.contains_key(&file) {
                let path = file.trim_start_matches(['/', '\\']);
                if path.contains("..") {
                    return Err(mlua::Error::runtime("only actors of the project can be spawned"));
                }
                let root = st.project_root.as_ref().ok_or_else(|| mlua::Error::runtime("no project is open"))?;
                let prefab = ad_world::prefab::Prefab::load(&root.join(path))
                    .map_err(|why| mlua::Error::runtime(format!("cannot spawn {file}: {why}")))?;
                st.events.prefabs.insert(file.clone(), prefab.actor);
            }
            let mut actor = st.events.prefabs[&file].clone();
            actor.id = ActorId::new();
            for component in &mut actor.components {
                component.id = ComponentId::new();
            }
            actor.root_transform.position = Vec3::new(x, y, z);
            actor.name = name.unwrap_or(actor.name);
            actor.enabled = true;
            Ok(LuaActorHandle { actor_id: st.world.spawn_actor(actor) })
        })
    };
    world.set("spawn", lua.create_function(spawn)?)?;

    let b = bridge.clone();
    let find_by_tag = move |lua: &Lua, tag: String| {
        let ids: Vec<ActorId> = b.with_world(|w| {
            let live = w.actors.iter().filter(|a| a.enabled && !a.pending_destroy);
            live.filter(|a| a.tags.contains(&tag)).map(|a| a.id).collect()
        });
        handles(lua, ids)
    };
    world.set("find_by_tag", lua.create_function(find_by_tag)?)?;

    let b = bridge.clone();
    let find_near = move |lua: &Lua, (x, y, z, reach, tag): (f32, f32, f32, f32, Option<String>)| {
        let found = b.with_world(|w| near(w, Vec3::new(x, y, z), reach, tag.as_deref()));
        handles(lua, found.into_iter().map(|(_, id)| id))
    };
    world.set("find_near", lua.create_function(find_near)?)?;

    // World.explode(x, y, z, reach, strength = 10) throws about everything loose and returns it.
    // The strength is the speed in the middle, in metres per second.
    let b = bridge.clone();
    let explode = move |lua: &Lua, (x, y, z, reach, strength): (f32, f32, f32, f32, Option<f32>)| {
        let middle = Vec3::new(x, y, z);
        let thrown = b.with_world(|w| {
            let mut thrown = Vec::new();
            for (away, id) in near(w, middle, reach, None) {
                let Some(actor) = w.find_actor_mut(id).filter(|a| !a.remote) else {
                    continue;
                };
                let way = (actor.root_transform.position - middle).normalize_or(Vec3::Y);
                let body = actor.components.iter_mut().find_map(|c| match &mut c.kind {
                    ComponentKind::RigidBody(body) if c.active && body.mode == RigidBodyMode::Dynamic => Some(body),
                    _ => None,
                });
                if let Some(body) = body {
                    // A little upwards, or things only slide along the ground.
                    let way = (way + Vec3::Y * 0.5).normalize();
                    let speed = strength.unwrap_or(10.0) * (1.0 - away / reach.max(1e-3));
                    body.pending_impulse += way * speed * body.mass.max(0.01);
                    thrown.push(id);
                }
            }
            thrown
        });
        handles(lua, thrown)
    };
    world.set("explode", lua.create_function(explode)?)?;

    // World.send(name, value) is actor:send(name, value) for everybody.
    let b = bridge.clone();
    let send = move |_: &Lua, (name, value): (String, Value)| {
        b.with_state(|st| {
            let (from, _) = owner(st)?;
            st.events.messages.push(Message { to: None, from, name, value });
            Ok(())
        })
    };
    world.set("send", lua.create_function(send)?)
}
