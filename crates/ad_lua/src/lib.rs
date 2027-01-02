mod aot;
mod events;
mod fuel;
pub mod net;
pub mod screen;
mod sweep;

pub use net::NetHub;

use events::Call;

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

use ad_core::{Color, EngineLog, FastMap, InputState, Vec3};
use ad_world::{
    ActorId, Audience, BoneMove, ComponentId, ComponentKind, Hearing, HudLine, MeshShape, PaintLayerComponent,
    PlayerComponent, RigidBodyMode, SharedValue, World,
};
use mlua::{AnyUserData, Function, Lua, Table, UserData, UserDataMethods};

#[derive(Default)]
struct HostState {
    world: World,
    input: InputState,
    log: EngineLog,
    /// Lines scripts asked to show on screen during the last tick.
    hud: Vec<HudLine>,
    /// Values for the game's own screens on this computer, shown during the last tick.
    shown: BTreeMap<String, SharedValue>,
    /// A script wants to know how loud the players speak.
    listening: bool,
    physics: ad_physics::PhysicsRuntime,
    fps: f32,
    frame_ms: f32,
    project_root: Option<std::path::PathBuf>,
    time_sec: f32,
    cursor_norm: Option<[f32; 2]>,
    aspect: f32,
    mesh_ids: HashMap<String, uuid::Uuid>,
    ui_events: Vec<(String, String)>,
    events: events::Events,
    /// How fast the game goes, 1 as usual.
    speed: f32,
}

#[derive(Clone)]
struct HostBridge(Arc<Mutex<HostState>>);

impl HostBridge {
    fn with_world<R>(&self, f: impl FnOnce(&mut World) -> R) -> R {
        let mut guard = self.0.lock().expect("HostState mutex poisoned");
        f(&mut guard.world)
    }

    fn with_state<R>(&self, f: impl FnOnce(&mut HostState) -> R) -> R {
        let mut guard = self.0.lock().expect("HostState mutex poisoned");
        f(&mut guard)
    }
}

impl HostBridge {
    fn actor_name(&self, id: ActorId) -> String {
        self.with_world(|w| w.find_actor(id).map(|a| a.name.clone()).unwrap_or_default())
    }
}

fn bridge_of(lua: &Lua) -> mlua::Result<HostBridge> {
    lua.app_data_ref::<HostBridge>()
        .map(|bridge| bridge.clone())
        .ok_or_else(|| mlua::Error::RuntimeError("HostBridge unavailable".into()))
}

pub(crate) fn to_lua(lua: &Lua, value: &SharedValue) -> mlua::Result<mlua::Value> {
    Ok(match value {
        SharedValue::Number(number) => mlua::Value::Number(*number),
        SharedValue::Text(text) => mlua::Value::String(lua.create_string(text)?),
        SharedValue::Flag(flag) => mlua::Value::Boolean(*flag),
    })
}

/// `None` for nil.
/// Longest text `Engine.show` passes to the game's own screen. It does not travel to other
/// computers, so the much shorter limit of shared values does not apply.
const MAX_SHOWN_TEXT: usize = 64 * 1024;

fn from_lua(value: &mlua::Value) -> mlua::Result<Option<SharedValue>> {
    Ok(Some(match value {
        mlua::Value::Nil => return Ok(None),
        mlua::Value::Boolean(flag) => SharedValue::Flag(*flag),
        mlua::Value::Integer(number) => SharedValue::Number(*number as f64),
        mlua::Value::Number(number) if number.is_finite() => SharedValue::Number(*number),
        mlua::Value::String(text) => {
            let text = text.to_string_lossy();
            SharedValue::Text(text.chars().take(ad_world::shared::MAX_SHARED_TEXT / 2).collect())
        }
        other => {
            let kind = other.type_name();
            let reason = format!("a number, text or true/false is needed, not {kind}");
            return Err(mlua::Error::RuntimeError(reason));
        }
    }))
}

fn resolve_mesh_id(
    mesh_ids: &HashMap<String, uuid::Uuid>,
    key: &str,
) -> Option<ad_core::EntityId> {
    if let Ok(uuid) = uuid::Uuid::parse_str(key) {
        return Some(ad_core::EntityId(uuid));
    }
    // See `ad_world::made_mesh`.
    if key.starts_with("shape:") {
        return Some(ad_core::EntityId(ad_world::made_mesh(key)));
    }
    if let Some((model, dress)) = key.split_once('#') {
        let id = resolve_mesh_id(mesh_ids, model)?;
        let dress = dress
            .split(';')
            .map(|part| {
                let worn = part.strip_prefix("wear=").and_then(|w| w.split_once('@'));
                match worn.and_then(|(m, at)| Some((resolve_mesh_id(mesh_ids, m)?, at))) {
                    Some((worn, at)) => format!("wear={}@{at}", worn.0),
                    None => part.to_string(),
                }
            })
            .collect::<Vec<_>>()
            .join(";");
        return Some(ad_core::EntityId(ad_world::made_mesh(&format!("{}#{dress}", id.0))));
    }
    let norm = key.replace('\\', "/").to_ascii_lowercase();
    let trimmed = norm.strip_prefix("content/").unwrap_or(&norm);
    if let Some(&id) = mesh_ids.get(trimmed).or_else(|| mesh_ids.get(&norm)) {
        return Some(ad_core::EntityId(id));
    }
    let fname = trimmed.rsplit('/').next().unwrap_or(trimmed);
    mesh_ids.get(fname).map(|&id| ad_core::EntityId(id))
}

fn player_mut(world: &mut World, actor: ActorId) -> Option<&mut PlayerComponent> {
    let actor = world.find_actor_mut(actor)?;
    actor.components.iter_mut().find_map(|c| match &mut c.kind {
        ComponentKind::Player(player) => Some(player),
        _ => None,
    })
}

/// The first paint layer of the level and the position of its corner.
fn paint_layer(world: &mut World) -> Option<(&mut PaintLayerComponent, Vec3)> {
    world.actors.iter_mut().filter(|a| a.enabled).find_map(|a| {
        let corner = a.root_transform.position;
        a.components.iter_mut().find_map(|c| match &mut c.kind {
            ComponentKind::PaintLayer(layer) if c.active => Some((layer, corner)),
            _ => None,
        })
    })
}

/// Handle passed as `self` into Lua callbacks (`BeginPlay(self)`, `Tick(self, dt)`, `EndPlay(self)`).
#[derive(Clone, Copy)]
struct LuaActorHandle {
    actor_id: ActorId,
}

impl UserData for LuaActorHandle {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("get_name", |lua, this, ()| {
            let bridge = lua
                .app_data_ref::<HostBridge>()
                .ok_or_else(|| mlua::Error::RuntimeError("HostBridge unavailable".into()))?;
            let name = bridge.with_world(|w| {
                w.find_actor(this.actor_id)
                    .map(|a| a.name.clone())
                    .unwrap_or_default()
            });
            Ok(name)
        });

        // Works for every player, also those on other computers. Names: `ad_world::PLAYER_KEYS`.
        methods.add_method("is_key_down", |lua, this, key: String| {
            Ok(bridge_of(lua)?.with_world(|w| {
                player_mut(w, this.actor_id).is_some_and(|player| player.is_key_down(&key))
            }))
        });

        // How loud this player is speaking, 0 to 1. Needs `Engine.listen()`.
        methods.add_method("get_voice", |lua, this, ()| {
            Ok(bridge_of(lua)?.with_world(|w| {
                player_mut(w, this.actor_id).map_or(0.0, |player| player.voice)
            }))
        });

        // player:set_hearing(volume, muffled = 0, from_place = true): how the voice of this
        // player sounds on this computer. nil as volume leaves it to the distance.
        methods.add_method(
            "set_hearing",
            |lua, this, (volume, muffled, from_place): (Option<f32>, Option<f32>, Option<bool>)| {
                bridge_of(lua)?.with_world(|w| {
                    if let Some(player) = player_mut(w, this.actor_id) {
                        player.hearing = Hearing {
                            volume: volume.map(|v| v.clamp(0.0, 1.0)),
                            muffled: muffled.unwrap_or(0.0).clamp(0.0, 1.0),
                            from_place: from_place.unwrap_or(true),
                        };
                    }
                });
                Ok(())
            },
        );

        // The name of the person playing this actor, or the actor's own.
        methods.add_method("get_nick", |lua, this, ()| {
            Ok(bridge_of(lua)?.with_world(|w| {
                let nick = player_mut(w, this.actor_id).map(|player| player.nick.clone());
                nick.filter(|nick| !nick.is_empty())
                    .or_else(|| w.find_actor(this.actor_id).map(|a| a.name.clone()))
            }))
        });

        methods.add_method("is_local", |lua, this, ()| {
            Ok(bridge_of(lua)?.with_world(|w| w.local_player().is_some_and(|p| p.id == this.actor_id)))
        });

        // A frozen player neither walks nor looks around. Only for the player on this computer.
        methods.add_method("set_frozen", |lua, this, frozen: bool| {
            bridge_of(lua)?.with_world(|w| {
                if let Some(player) = player_mut(w, this.actor_id) {
                    player.frozen = frozen;
                }
            });
            Ok(())
        });

        // self:get_feet_gap() is how much lower than the body its picture has to be for the feet
        // to stand on the ground.
        methods.add_method("get_feet_gap", |lua, this, ()| {
            let gap = |w: &mut World| player_mut(w, this.actor_id).map_or(0.0, |p| p.feet_gap);
            Ok(bridge_of(lua)?.with_world(gap))
        });

        // self:look(yaw, pitch, roll = 0) turns the player's eyes and lights, in degrees.
        methods.add_method("look", |lua, this, (yaw, pitch, roll): (f32, f32, Option<f32>)| {
            bridge_of(lua)?.with_world(|w| {
                let Some(actor) = w.find_actor_mut(this.actor_id) else {
                    return;
                };
                actor.root_transform.rotation_deg.y = yaw;
                for comp in &mut actor.components {
                    let scene = match &mut comp.kind {
                        ComponentKind::Camera(camera) => {
                            camera.scene.relative_transform.rotation_deg.z = roll.unwrap_or(0.0);
                            &mut camera.scene
                        }
                        ComponentKind::PointLight(light) => &mut light.scene,
                        ComponentKind::SpotLight(light) => &mut light.scene,
                        _ => continue,
                    };
                    scene.relative_transform.rotation_deg.x = pitch;
                }
            });
            Ok(())
        });

        // self:get_look() -> yaw, pitch
        methods.add_method("get_look", |lua, this, ()| {
            Ok(bridge_of(lua)?.with_world(|w| {
                let Some(actor) = w.find_actor(this.actor_id) else {
                    return (0.0, 0.0);
                };
                let pitch = actor.primary_camera().map_or(0.0, |(_, camera)| {
                    camera.scene.relative_transform.rotation_deg.x
                });
                (actor.root_transform.rotation_deg.y, pitch)
            }))
        });

        // self:set_speed(walking, running) in metres per second
        methods.add_method("set_speed", |lua, this, (walk, sprint): (f32, f32)| {
            bridge_of(lua)?.with_world(|w| {
                let actor = w.find_actor_mut(this.actor_id);
                for comp in actor.into_iter().flat_map(|a| &mut a.components) {
                    if let ComponentKind::Player(player) = &mut comp.kind {
                        player.walk_speed = walk.clamp(0.0, 50.0);
                        player.sprint_speed = sprint.clamp(0.0, 50.0);
                    }
                }
            });
            Ok(())
        });
        methods.add_method("set_fov", |lua, this, degrees: f32| {
            bridge_of(lua)?.with_world(|w| {
                if let Some(p) = player_mut(w, this.actor_id) {
                    p.camera_fov = degrees.clamp(5.0, 150.0);
                }
                let actor = w.find_actor_mut(this.actor_id);
                for comp in actor.into_iter().flat_map(|a| &mut a.components) {
                    if let ComponentKind::Camera(camera) = &mut comp.kind {
                        camera.fov_deg = degrees.clamp(5.0, 150.0);
                    }
                }
            });
            Ok(())
        });

        methods.add_method(
            "set_camera_mode",
            |lua,
             this,
             (third_person, distance, yaw, pitch, fov): (
                bool,
                Option<f32>,
                Option<f32>,
                Option<f32>,
                Option<f32>,
            )| {
                bridge_of(lua)?.with_world(|w| {
                    if let Some(p) = player_mut(w, this.actor_id) {
                        p.third_person = third_person;
                        if let Some(d) = distance {
                            p.camera_distance = d.clamp(2.0, 60.0);
                        }
                        if let Some(y) = yaw {
                            p.camera_yaw_deg = y;
                        }
                        if let Some(pi) = pitch {
                            p.camera_pitch_deg = pi.clamp(5.0, 85.0);
                        }
                        if let Some(f) = fov {
                            p.camera_fov = f.clamp(20.0, 110.0);
                        }
                    }
                });
                Ok(())
            },
        );

        // `set_camera_view(x, y, z, to_x, to_y, to_z, fov, follow)` shows the world from there. With
        // `follow` = 1 the places count from the player. Without arguments the player's own camera
        // is back.
        methods.add_method(
            "set_camera_view",
            |lua, this, view: mlua::Variadic<f32>| {
                bridge_of(lua)?.with_world(|w| {
                    if let Some(p) = player_mut(w, this.actor_id) {
                        p.camera_view_follows = view.get(7).is_some_and(|follow| *follow > 0.5);
                        p.camera_view = match view[..] {
                            [x, y, z, tx, ty, tz, fov, ..] => Some((
                                Vec3::new(x, y, z),
                                Vec3::new(tx, ty, tz),
                                fov.clamp(5.0, 150.0),
                            )),
                            _ => None,
                        };
                    }
                });
                Ok(())
            },
        );

        methods.add_method("get_camera_mode", |lua, this, ()| {
            let data = bridge_of(lua)?.with_world(|w| {
                let actor = w.find_actor(this.actor_id)?;
                actor.components.iter().find_map(|c| match &c.kind {
                    ComponentKind::Player(p) => Some((
                        p.third_person,
                        p.camera_distance,
                        p.camera_yaw_deg,
                        p.camera_pitch_deg,
                        p.camera_fov,
                        p.free_cursor,
                    )),
                    _ => None,
                })
            });
            match data {
                Some((tp, d, y, pi, f, fc)) => Ok(Some(lua.create_table_from([
                    ("third_person", mlua::Value::Boolean(tp)),
                    ("distance", mlua::Value::Number(d as f64)),
                    ("yaw", mlua::Value::Number(y as f64)),
                    ("pitch", mlua::Value::Number(pi as f64)),
                    ("fov", mlua::Value::Number(f as f64)),
                    ("free_cursor", mlua::Value::Boolean(fc)),
                ])?)),
                None => Ok(None),
            }
        });

        methods.add_method("set_cursor_free", |lua, this, free: bool| {
            bridge_of(lua)?.with_world(|w| {
                if let Some(p) = player_mut(w, this.actor_id) {
                    p.free_cursor = free;
                }
            });
            Ok(())
        });

        methods.add_method("set_mesh", |lua, this, mesh_asset: String| {
            bridge_of(lua)?.with_state(|st| {
                let id = resolve_mesh_id(&st.mesh_ids, &mesh_asset);
                if let Some(actor) = st.world.find_actor_mut(this.actor_id) {
                    if let Some(mesh) = actor.components.iter_mut().find_map(|c| match &mut c.kind {
                        ComponentKind::StaticMesh(m) => Some(m),
                        _ => None,
                    }) {
                        mesh.mesh_asset = id;
                    }
                }
            });
            Ok(())
        });

        methods.add_method(
            "set_line",
            |lua,
             this,
             (x1, y1, z1, x2, y2, z2, sag, width, r, g, b, a): (
                f32,
                f32,
                f32,
                f32,
                f32,
                f32,
                Option<f32>,
                Option<f32>,
                Option<f32>,
                Option<f32>,
                Option<f32>,
                Option<f32>,
            )| {
                bridge_of(lua)?.with_world(|w| {
                    if let Some(actor) = w.find_actor_mut(this.actor_id) {
                        if let Some(line) =
                            actor.components.iter_mut().find_map(|c| match &mut c.kind {
                                ComponentKind::Line(l) => Some(l),
                                _ => None,
                            })
                        {
                            line.start = Vec3::new(x1, y1, z1);
                            line.end = Vec3::new(x2, y2, z2);
                            if let Some(s) = sag {
                                line.sag = s;
                            }
                            if let Some(wd) = width {
                                line.width = wd.max(0.005);
                            }
                            if let (Some(r), Some(g), Some(b)) = (r, g, b) {
                                line.color = Color::rgba(r, g, b, a.unwrap_or(0.95));
                            }
                        }
                    }
                });
                Ok(())
            },
        );

        methods.add_method("set_ocean", |lua, this, params: Table| {
            bridge_of(lua)?.with_world(|w| {
                if let Some(actor) = w.find_actor_mut(this.actor_id) {
                    if let Some(ocean) =
                        actor.components.iter_mut().find_map(|c| match &mut c.kind {
                            ComponentKind::Ocean(o) => Some(o),
                            _ => None,
                        })
                    {
                        if let Ok(Some(v)) = params.get::<Option<f32>>("wave_speed") {
                            ocean.wave_speed = v;
                        }
                        if let Ok(Some(v)) = params.get::<Option<f32>>("wave_scale") {
                            ocean.wave_scale = v;
                        }
                        if let Ok(Some(v)) = params.get::<Option<f32>>("wave_amp") {
                            ocean.wave_amp = v;
                        }
                        if let Ok(Some(v)) = params.get::<Option<f32>>("opacity") {
                            ocean.opacity = v;
                        }
                        if let Ok(Some(v)) = params.get::<Option<f32>>("shore_radius") {
                            ocean.shore_radius = v;
                        }
                        if let Ok(Some(v)) = params.get::<Option<f32>>("lava_radius") {
                            ocean.lava_radius = v;
                        }
                        if let Ok(Some(lx)) = params.get::<Option<f32>>("lava_x") {
                            ocean.lava_center[0] = lx;
                        }
                        if let Ok(Some(lz)) = params.get::<Option<f32>>("lava_z") {
                            ocean.lava_center[1] = lz;
                        }
                    }
                }
            });
            Ok(())
        });

        // self:set_visible(visible, component_name = all) for meshes, strands and lights
        methods.add_method("set_visible", |lua, this, (visible, name): (bool, Option<String>)| {
            bridge_of(lua)?.with_world(|w| {
                let actor = w.find_actor_mut(this.actor_id);
                for comp in actor
                    .into_iter()
                    .flat_map(|a| &mut a.components)
                    .filter(|c| name.as_ref().is_none_or(|n| *n == c.name))
                {
                    if !matches!(comp.kind, ComponentKind::Camera(_)) {
                        if let Some(scene) = comp.kind.scene_component_mut() {
                            scene.visible = visible;
                        }
                    }
                }
            });
            Ok(())
        });

        // self:set_body_mode("Fixed" | "Kinematic" | "Dynamic")
        methods.add_method("set_body_mode", |lua, this, mode: String| {
            let mode = match mode.as_str() {
                "Fixed" => RigidBodyMode::Fixed,
                "Kinematic" => RigidBodyMode::Kinematic,
                "Dynamic" => RigidBodyMode::Dynamic,
                other => {
                    let reason = format!("unknown body mode {other}");
                    return Err(mlua::Error::RuntimeError(reason));
                }
            };
            bridge_of(lua)?.with_world(|w| {
                let actor = w.find_actor_mut(this.actor_id);
                for comp in actor.into_iter().flat_map(|a| &mut a.components) {
                    if let ComponentKind::RigidBody(body) = &mut comp.kind {
                        body.mode = mode;
                    }
                }
            });
            Ok(())
        });

        methods.add_method("burst_particles", |lua, this, count: Option<u32>| {
            bridge_of(lua)?.with_world(|w| {
                if let Some(actor) = w.find_actor_mut(this.actor_id) {
                    for comp in &mut actor.components {
                        if let ComponentKind::Particles(particles) = &mut comp.kind {
                            particles.burst(count.unwrap_or(16));
                        }
                    }
                }
            });
            Ok(())
        });

        // self:set_emitting(on, rate, direction x, y, z)
        type Emitting = (bool, Option<f32>, Option<f32>, Option<f32>, Option<f32>);
        methods.add_method("set_emitting", |lua, this, (emitting, rate, x, y, z): Emitting| {
            bridge_of(lua)?.with_world(|w| {
                if let Some(actor) = w.find_actor_mut(this.actor_id) {
                    for comp in &mut actor.components {
                        if let ComponentKind::Particles(particles) = &mut comp.kind {
                            particles.emitting = emitting;
                            particles.rate = rate.unwrap_or(particles.rate);
                            if let (Some(x), Some(y), Some(z)) = (x, y, z) {
                                particles.direction = Vec3::new(x, y, z);
                            }
                        }
                    }
                }
            });
            Ok(())
        });

        methods.add_method("set_anim_param", |lua, this, (name, value): (String, f32)| {
            bridge_of(lua)?.with_world(|w| {
                for anim in animators(w, this.actor_id) {
                    anim.set_param(name.clone(), value);
                }
            });
            Ok(())
        });

        methods.add_method("set_anim_state", |lua, this, name: String| {
            bridge_of(lua)?.with_world(|w| {
                for anim in animators(w, this.actor_id) {
                    anim.set_state(&name);
                }
            });
            Ok(())
        });

        methods.add_method("set_label", |lua, this, text: String| {
            bridge_of(lua)?.with_world(|w| {
                if let Some(actor) = w.find_actor_mut(this.actor_id) {
                    for comp in &mut actor.components {
                        if let ComponentKind::WorldLabel(label) = &mut comp.kind {
                            label.text = text.clone();
                        }
                    }
                }
            });
            Ok(())
        });

        methods.add_method("use_target", |lua, this, ()| {
            Ok(bridge_of(lua)?.with_world(|w| {
                let looking = w.look_actor;
                looking
                    .filter(|_| w.local_player().is_some_and(|p| p.id == this.actor_id))
                    .map(|actor_id| LuaActorHandle { actor_id })
            }))
        });

        methods.add_method("overlaps", |lua, this, ()| {
            Ok(bridge_of(lua)?.with_world(|w| {
                w.trigger_overlaps
                    .iter()
                    .any(|(a, b)| *a == this.actor_id || *b == this.actor_id)
            }))
        });

        methods.add_method("get_position", |lua, this, ()| {
            let bridge = lua
                .app_data_ref::<HostBridge>()
                .ok_or_else(|| mlua::Error::RuntimeError("HostBridge unavailable".into()))?;
            let pos = bridge.with_world(|w| {
                w.find_actor(this.actor_id)
                    .map(|a| a.root_transform.position)
                    .unwrap_or(Vec3::ZERO)
            });
            Ok((pos.x, pos.y, pos.z))
        });

        methods.add_method("set_position", |lua, this, (x, y, z): (f32, f32, f32)| {
            let bridge = lua
                .app_data_ref::<HostBridge>()
                .ok_or_else(|| mlua::Error::RuntimeError("HostBridge unavailable".into()))?;
            bridge.with_world(|w| {
                if let Some(a) = w.find_actor_mut(this.actor_id) {
                    a.root_transform.position = Vec3::new(x, y, z);
                }
            });
            Ok(())
        });

        methods.add_method("translate", |lua, this, (dx, dy, dz): (f32, f32, f32)| {
            let bridge = lua
                .app_data_ref::<HostBridge>()
                .ok_or_else(|| mlua::Error::RuntimeError("HostBridge unavailable".into()))?;
            bridge.with_world(|w| {
                if let Some(a) = w.find_actor_mut(this.actor_id) {
                    a.root_transform.position += Vec3::new(dx, dy, dz);
                }
            });
            Ok(())
        });

        methods.add_method("get_rotation_deg", |lua, this, ()| {
            let bridge = lua
                .app_data_ref::<HostBridge>()
                .ok_or_else(|| mlua::Error::RuntimeError("HostBridge unavailable".into()))?;
            let rot = bridge.with_world(|w| {
                w.find_actor(this.actor_id)
                    .map(|a| a.root_transform.rotation_deg)
                    .unwrap_or(Vec3::ZERO)
            });
            Ok((rot.x, rot.y, rot.z))
        });

        methods.add_method(
            "set_rotation_deg",
            |lua, this, (pitch, yaw, roll): (f32, f32, f32)| {
                let bridge = lua
                    .app_data_ref::<HostBridge>()
                    .ok_or_else(|| mlua::Error::RuntimeError("HostBridge unavailable".into()))?;
                bridge.with_world(|w| {
                    if let Some(a) = w.find_actor_mut(this.actor_id) {
                        a.root_transform.rotation_deg = Vec3::new(pitch, yaw, roll);
                    }
                });
                Ok(())
            },
        );

        methods.add_method(
            "rotate_euler_deg",
            |lua, this, (dp, dy, dr): (f32, f32, f32)| {
                let bridge = lua
                    .app_data_ref::<HostBridge>()
                    .ok_or_else(|| mlua::Error::RuntimeError("HostBridge unavailable".into()))?;
                bridge.with_world(|w| {
                    if let Some(a) = w.find_actor_mut(this.actor_id) {
                        a.root_transform.rotation_deg += Vec3::new(dp, dy, dr);
                    }
                });
                Ok(())
            },
        );

        methods.add_method("get_scale", |lua, this, ()| {
            let bridge = lua
                .app_data_ref::<HostBridge>()
                .ok_or_else(|| mlua::Error::RuntimeError("HostBridge unavailable".into()))?;
            let s = bridge.with_world(|w| {
                w.find_actor(this.actor_id)
                    .map(|a| a.root_transform.scale)
                    .unwrap_or(Vec3::ONE)
            });
            Ok((s.x, s.y, s.z))
        });

        methods.add_method("set_scale", |lua, this, (x, y, z): (f32, f32, f32)| {
            let bridge = lua
                .app_data_ref::<HostBridge>()
                .ok_or_else(|| mlua::Error::RuntimeError("HostBridge unavailable".into()))?;
            bridge.with_world(|w| {
                if let Some(a) = w.find_actor_mut(this.actor_id) {
                    a.root_transform.scale = Vec3::new(x, y, z);
                }
            });
            Ok(())
        });

        methods.add_method(
            "set_material_color",
            |lua, this, (r, g, b, a): (f32, f32, f32, f32)| {
                let bridge = lua
                    .app_data_ref::<HostBridge>()
                    .ok_or_else(|| mlua::Error::RuntimeError("HostBridge unavailable".into()))?;
                bridge.with_world(|w| {
                    if let Some(actor) = w.find_actor_mut(this.actor_id) {
                        if let Some(mesh) = actor.primary_mesh_mut() {
                            mesh.material.base_color = Color::rgba(r, g, b, a);
                        }
                    }
                });
                Ok(())
            },
        );

        // self:set_material{ r=, g=, b=, a=, metallic=, roughness=, er=, eg=, eb=, glow=, shadow= }
        // What is not named stays as it is.
        methods.add_method("set_material", |lua, this, t: Table| {
            let get = |name: &str| t.get::<Option<f32>>(name);
            let (r, g, b, a) = (get("r")?, get("g")?, get("b")?, get("a")?);
            let (er, eg, eb, glow) = (get("er")?, get("eg")?, get("eb")?, get("glow")?);
            let (metallic, roughness) = (get("metallic")?, get("roughness")?);
            let shadow: Option<bool> = t.get("shadow")?;
            bridge_of(lua)?.with_world(|w| {
                let mesh = w
                    .find_actor_mut(this.actor_id)
                    .and_then(|actor| actor.primary_mesh_mut());
                let Some(mesh) = mesh else { return };
                let was = mesh.material.base_color;
                let m = &mut mesh.material;
                m.base_color = Color::rgba(
                    r.unwrap_or(was.r),
                    g.unwrap_or(was.g),
                    b.unwrap_or(was.b),
                    a.unwrap_or(was.a),
                );
                if let (Some(r), Some(g), Some(b)) = (er, eg, eb) {
                    m.emissive_color = Color::rgb(r, g, b);
                }
                m.emissive_strength = glow.unwrap_or(m.emissive_strength);
                m.metallic = metallic.unwrap_or(m.metallic);
                m.roughness = roughness.unwrap_or(m.roughness);
                mesh.cast_shadow = shadow.unwrap_or(mesh.cast_shadow);
            });
            Ok(())
        });

        // Sets the Actor's first mesh, or the one whose component has the given name.
        methods.add_method(
            "set_emissive",
            |lua, this, (r, g, b, strength, name): (f32, f32, f32, f32, Option<String>)| {
                let bridge = lua
                    .app_data_ref::<HostBridge>()
                    .ok_or_else(|| mlua::Error::RuntimeError("HostBridge unavailable".into()))?;
                bridge.with_world(|w| {
                    let mesh = w.find_actor_mut(this.actor_id).and_then(|a| match &name {
                        None => a.primary_mesh_mut(),
                        Some(name) => a
                            .components
                            .iter_mut()
                            .filter(|c| c.active && c.name == *name)
                            .find_map(|c| match &mut c.kind {
                                ComponentKind::StaticMesh(mesh) => Some(mesh),
                                _ => None,
                            }),
                    });
                    if let Some(mesh) = mesh {
                        mesh.material.emissive_color = Color::rgb(r, g, b);
                        mesh.material.emissive_strength = strength;
                    }
                });
                Ok(())
            },
        );

        // self:set_veil(direction x, z, reach): the mesh looks like water up to there; without
        // numbers it looks like itself again.
        methods.add_method(
            "set_veil",
            |lua, this, (x, z, reach): (Option<f32>, Option<f32>, Option<f32>)| {
                let bridge = lua
                    .app_data_ref::<HostBridge>()
                    .ok_or_else(|| mlua::Error::RuntimeError("HostBridge unavailable".into()))?;
                let veil = match (x, z, reach) {
                    (Some(x), Some(z), Some(reach)) => [x, z, reach, 1.0],
                    _ => [0.0; 4],
                };
                bridge.with_world(|w| {
                    if let Some(actor) = w.find_actor_mut(this.actor_id) {
                        for comp in &mut actor.components {
                            if let ComponentKind::StaticMesh(mesh) = &mut comp.kind {
                                mesh.veil = veil;
                            }
                        }
                    }
                });
                Ok(())
            },
        );

        methods.add_method(
            "set_detail_strength",
            |lua, this, (strength, name): (f32, Option<String>)| {
                let bridge = lua
                    .app_data_ref::<HostBridge>()
                    .ok_or_else(|| mlua::Error::RuntimeError("HostBridge unavailable".into()))?;
                bridge.with_world(|w| {
                    if let Some(actor) = w.find_actor_mut(this.actor_id) {
                        for comp in &mut actor.components {
                            if let Some(ref target) = name {
                                if comp.name != *target {
                                    continue;
                                }
                            }
                            if let ComponentKind::StaticMesh(mesh) = &mut comp.kind {
                                mesh.material.detail_strength = strength;
                            }
                        }
                    }
                });
                Ok(())
            },
        );

        // self:get_light(name = first) -> intensity, or nil without such a light
        methods.add_method("get_light", |lua, this, name: Option<String>| {
            let bridge = lua
                .app_data_ref::<HostBridge>()
                .ok_or_else(|| mlua::Error::RuntimeError("HostBridge unavailable".into()))?;
            Ok(bridge.with_world(|w| {
                w.find_actor(this.actor_id).and_then(|actor| {
                    actor
                        .components
                        .iter()
                        .filter(|c| c.active && name.as_ref().is_none_or(|n| *n == c.name))
                        .find_map(|c| match &c.kind {
                            ComponentKind::PointLight(l) => Some(l.intensity),
                            ComponentKind::SpotLight(l) => Some(l.intensity),
                            ComponentKind::DirectionalLight(l) => Some(l.intensity),
                            _ => None,
                        })
                })
            }))
        });

        // Sets the Actor's first light, or the one whose component has the given name.
        methods.add_method(
            "set_light",
            |lua, this, (r, g, b, intensity, name): (f32, f32, f32, f32, Option<String>)| {
                let bridge = lua
                    .app_data_ref::<HostBridge>()
                    .ok_or_else(|| mlua::Error::RuntimeError("HostBridge unavailable".into()))?;
                bridge.with_world(|w| {
                    let light = w.find_actor_mut(this.actor_id).and_then(|actor| {
                        actor
                            .components
                            .iter_mut()
                            .filter(|c| c.active && name.as_ref().map_or(true, |n| *n == c.name))
                            .find_map(|c| match &mut c.kind {
                                ComponentKind::PointLight(l) => {
                                    Some((&mut l.color, &mut l.intensity))
                                }
                                ComponentKind::SpotLight(l) => {
                                    Some((&mut l.color, &mut l.intensity))
                                }
                                ComponentKind::DirectionalLight(l) => {
                                    Some((&mut l.color, &mut l.intensity))
                                }
                                _ => None,
                            })
                    });
                    if let Some((light_color, light_intensity)) = light {
                        *light_color = Color::rgb(r, g, b);
                        *light_intensity = intensity;
                    }
                });
                Ok(())
            },
        );

        methods.add_method(
            "apply_impulse",
            |lua, this, (ix, iy, iz): (f32, f32, f32)| {
                let bridge = lua
                    .app_data_ref::<HostBridge>()
                    .ok_or_else(|| mlua::Error::RuntimeError("HostBridge unavailable".into()))?;
                bridge.with_world(|w| {
                    if let Some(actor) = w.find_actor_mut(this.actor_id) {
                        for comp in &mut actor.components {
                            if let ComponentKind::RigidBody(rb) = &mut comp.kind {
                                if comp.active {
                                    rb.pending_impulse += Vec3::new(ix, iy, iz);
                                }
                            }
                        }
                    }
                });
                Ok(())
            },
        );

        methods.add_method(
            "set_velocity",
            |lua, this, (vx, vy, vz): (f32, f32, f32)| {
                let bridge = lua
                    .app_data_ref::<HostBridge>()
                    .ok_or_else(|| mlua::Error::RuntimeError("HostBridge unavailable".into()))?;
                bridge.with_world(|w| {
                    if let Some(actor) = w.find_actor_mut(this.actor_id) {
                        for comp in &mut actor.components {
                            if let ComponentKind::RigidBody(rb) = &mut comp.kind {
                                if comp.active {
                                    rb.pending_linear_velocity = Some(Vec3::new(vx, vy, vz));
                                }
                            }
                        }
                    }
                });
                Ok(())
            },
        );

        // player:hud(text) shows a line only to the person playing this actor.
        methods.add_method("hud", |lua, this, text: String| {
            let bridge = lua
                .app_data_ref::<HostBridge>()
                .ok_or_else(|| mlua::Error::RuntimeError("HostBridge unavailable".into()))?;
            bridge.with_state(|st| {
                st.hud.push(HudLine {
                    text,
                    audience: Audience::Player(this.actor_id),
                });
            });
            Ok(())
        });

        // self:play_animation(clip, looping = true, speed = 1, fade_seconds = 0.2)
        methods.add_method(
            "play_animation",
            |lua,
             this,
             (clip, looping, speed, fade): (usize, Option<bool>, Option<f32>, Option<f32>)| {
                let bridge = lua
                    .app_data_ref::<HostBridge>()
                    .ok_or_else(|| mlua::Error::RuntimeError("HostBridge unavailable".into()))?;
                bridge.with_world(|w| {
                    for anim in animators(w, this.actor_id) {
                        anim.play(
                            clip,
                            looping.unwrap_or(true),
                            speed.unwrap_or(1.0),
                            fade.unwrap_or(0.2),
                        );
                    }
                });
                Ok(())
            },
        );

        // self:move_bone(name, turn x, y, z, scale x = 1, y = 1, z = 1, offset x = 0, y = 0, z = 0)
        // moves one bone on top of the animation, in its own axes, until it is changed again.
        // self:move_bone(name) puts it back.
        methods.add_method(
            "move_bone",
            |lua, this, (name, values): (String, mlua::Variadic<f32>)| {
                let value = |i: usize, usual: f32| {
                    values.get(i).copied().filter(|v| v.is_finite()).unwrap_or(usual)
                };
                let bone = BoneMove {
                    rotation_deg: Vec3::new(value(0, 0.0), value(1, 0.0), value(2, 0.0)),
                    scale: Vec3::new(value(3, 1.0), value(4, 1.0), value(5, 1.0)),
                    offset: Vec3::new(value(6, 0.0), value(7, 0.0), value(8, 0.0)),
                };
                bridge_of(lua)?.with_world(|w| {
                    for anim in animators(w, this.actor_id) {
                        if bone == BoneMove::default() {
                            anim.bones.remove(&name);
                        } else {
                            anim.bones.insert(name.clone(), bone);
                        }
                    }
                });
                Ok(())
            },
        );

        // Changes the tempo of the current clip without restarting it.
        methods.add_method("set_animation_speed", |lua, this, speed: f32| {
            let bridge = lua
                .app_data_ref::<HostBridge>()
                .ok_or_else(|| mlua::Error::RuntimeError("HostBridge unavailable".into()))?;
            bridge.with_world(|w| {
                for anim in animators(w, this.actor_id) {
                    anim.speed = speed;
                }
            });
            Ok(())
        });

        // self:play_sound(component_name = all, fade_in_seconds = 0)
        methods.add_method(
            "play_sound",
            |lua, this, (name, fade): (Option<String>, Option<f32>)| {
                let bridge = lua
                    .app_data_ref::<HostBridge>()
                    .ok_or_else(|| mlua::Error::RuntimeError("HostBridge unavailable".into()))?;
                bridge.with_world(|w| {
                    for src in sounds(w, this.actor_id, name) {
                        src.pending_play = true;
                        src.pending_stop = false;
                        src.pending_fade = fade.unwrap_or(0.0);
                    }
                });
                Ok(())
            },
        );

        // self:stop_sound(component_name = all, fade_out_seconds = 0)
        methods.add_method(
            "stop_sound",
            |lua, this, (name, fade): (Option<String>, Option<f32>)| {
                let bridge = lua
                    .app_data_ref::<HostBridge>()
                    .ok_or_else(|| mlua::Error::RuntimeError("HostBridge unavailable".into()))?;
                bridge.with_world(|w| {
                    for src in sounds(w, this.actor_id, name) {
                        src.pending_stop = true;
                        src.pending_play = false;
                        src.pending_fade = fade.unwrap_or(0.0);
                    }
                });
                Ok(())
            },
        );

        // Changes the pitch (and tempo) of a sound while it plays: 1 = as recorded.
        methods.add_method(
            "set_sound_pitch",
            |lua, this, (name, pitch): (String, f32)| {
                let bridge = lua
                    .app_data_ref::<HostBridge>()
                    .ok_or_else(|| mlua::Error::RuntimeError("HostBridge unavailable".into()))?;
                bridge.with_world(|w| {
                    for src in sounds(w, this.actor_id, Some(name)) {
                        src.pitch = pitch;
                    }
                });
                Ok(())
            },
        );

        methods.add_method("destroy", |lua, this, ()| {
            let bridge = lua
                .app_data_ref::<HostBridge>()
                .ok_or_else(|| mlua::Error::RuntimeError("HostBridge unavailable".into()))?;
            bridge.with_world(|w| w.mark_destroy(this.actor_id));
            Ok(())
        });

        events::add_methods(methods);
    }
}

/// The Actor's active sounds, or only those of the component called `name`.
fn sounds(
    world: &mut World,
    actor_id: ActorId,
    name: Option<String>,
) -> impl Iterator<Item = &mut ad_world::AudioSourceComponent> {
    world
        .find_actor_mut(actor_id)
        .into_iter()
        .flat_map(|actor| &mut actor.components)
        .filter(move |comp| comp.active && name.as_ref().is_none_or(|n| *n == comp.name))
        .filter_map(|comp| match &mut comp.kind {
            ComponentKind::AudioSource(src) => Some(src),
            _ => None,
        })
}

fn animators(
    world: &mut World,
    actor_id: ActorId,
) -> impl Iterator<Item = &mut ad_world::AnimatorComponent> {
    world
        .find_actor_mut(actor_id)
        .into_iter()
        .flat_map(|actor| &mut actor.components)
        .filter_map(|comp| match &mut comp.kind {
            ComponentKind::Animator(anim) => Some(anim),
            _ => None,
        })
}

struct CompiledScript {
    env: Table,
    /// What its functions get as `self`.
    me: AnyUserData,
    source: Arc<str>,
    begun_play: bool,
    broken: bool,
}

/// What the game's own screens can find out about the level between two ticks.
#[derive(Clone)]
pub struct WorldEyes(HostBridge);

impl WorldEyes {
    /// Where the way between two places meets something that does not move, and the direction
    /// that surface faces. `ground` looks at nothing but the landscape.
    pub(crate) fn ray(&self, from: Vec3, to: Vec3, ground: bool) -> Option<(Vec3, Vec3)> {
        let way = to - from;
        self.0.with_state(|st| {
            let hit = if ground {
                st.physics.raycast_ground(from, way, way.length())?
            } else {
                st.physics.raycast_solid(from, way, way.length())?
            };
            Some((hit.point, hit.normal))
        })
    }
}

/// Manages Lua 5.4 VM and isolated script environments for all Actors in a World.
pub struct LuaRuntime {
    lua: Lua,
    bridge: HostBridge,
    scripts: FastMap<(ActorId, ComponentId), CompiledScript>,
    /// The files of the scripts, and when each was read.
    files: HashMap<String, (web_time::Instant, Option<Arc<str>>)>,
    net: NetHub,
}

impl LuaRuntime {
    /// Bytes that the scripts of the level hold.
    pub fn memory(&self) -> usize {
        self.lua.used_memory()
    }

    pub fn new() -> anyhow::Result<Self> {
        let lua = Lua::new();
        fuel::install(&lua)?;
        let bridge = HostBridge(Arc::new(Mutex::new(HostState::default())));
        bridge.with_state(|st| st.speed = 1.0);
        lua.set_app_data(bridge.clone());
        Self::register_globals(&lua, &bridge)?;
        let net = NetHub::default();
        net::install(&lua, &net)?;
        let runtime = Self {
            lua,
            bridge,
            scripts: Default::default(),
            files: HashMap::new(),
            net,
        };
        runtime.install_sandbox()?;
        Ok(runtime)
    }

    /// Lets the screens look at the solid things of the level.
    pub fn eyes(&self) -> WorldEyes {
        WorldEyes(self.bridge.clone())
    }

    /// The connections of the level's scripts. Hand it to the screens too.
    pub fn net(&self) -> NetHub {
        self.net.clone()
    }

    fn install_sandbox(&self) -> anyhow::Result<()> {
        let sandbox = sandbox_table(&self.lua)?;
        self.lua.set_app_data(sandbox);
        Ok(())
    }

    fn register_globals(lua: &Lua, bridge: &HostBridge) -> anyhow::Result<()> {
        let globals = lua.globals();

        // Engine table + print override routed to Editor Output Log.
        let engine_tbl = lua.create_table()?;
        let log_bridge = bridge.clone();
        engine_tbl.set(
            "log",
            lua.create_function(move |_, msg: String| {
                log_bridge.with_state(|st| st.log.info("Lua", msg));
                Ok(())
            })?,
        )?;
        let warn_bridge = bridge.clone();
        engine_tbl.set(
            "warn",
            lua.create_function(move |_, msg: String| {
                warn_bridge.with_state(|st| st.log.warn("Lua", msg));
                Ok(())
            })?,
        )?;
        let hud_bridge = bridge.clone();
        engine_tbl.set(
            "hud",
            lua.create_function(move |_, text: String| {
                hud_bridge.with_state(|st| {
                    // A player's own script writes for that player, others for everybody.
                    let audience = st
                        .events
                        .current
                        .map(|(actor, _)| actor)
                        .filter(|id| st.world.find_actor(*id).is_some_and(|a| a.is_player()))
                        .map_or(Audience::Everyone, Audience::Player);
                    st.hud.push(HudLine { text, audience });
                });
                Ok(())
            })?,
        )?;
        // Engine.show(name, value) is read by the game's own screens as `Game.shown[name]`.
        // It lasts one tick and only on this computer.
        let show_bridge = bridge.clone();
        engine_tbl.set(
            "show",
            lua.create_function(move |_, (name, value): (String, mlua::Value)| {
                let value = match &value {
                    mlua::Value::String(text) => Some(SharedValue::Text(
                        text.to_string_lossy().chars().take(MAX_SHOWN_TEXT).collect(),
                    )),
                    other => from_lua(other)?,
                };
                if let Some(value) = value {
                    show_bridge.with_state(|st| st.shown.insert(name, value));
                }
                Ok(())
            })?,
        )?;

        // Engine.listen() switches the voice chat on: the microphone of the player on this
        // computer. Scripts get its loudness from `get_voice` and say who hears whom with
        // `set_hearing`.
        let listen_bridge = bridge.clone();
        engine_tbl.set(
            "listen",
            lua.create_function(move |_, ()| {
                listen_bridge.with_state(|st| st.listening = true);
                Ok(())
            })?,
        )?;

        // Engine.restart_level() loads the level again for everybody. Only for the host.
        let restart_bridge = bridge.clone();
        engine_tbl.set(
            "restart_level",
            lua.create_function(move |_, ()| {
                restart_bridge.with_world(|w| w.restart = true);
                Ok(())
            })?,
        )?;

        // Engine.load_level("Scenes/Shop.adworld.json") takes everybody to another level of the
        // project. What is in Save comes along, Shared starts empty. Only for the host.
        let level_bridge = bridge.clone();
        engine_tbl.set(
            "load_level",
            lua.create_function(move |_, file: String| {
                level_bridge.with_world(|w| {
                    w.restart = true;
                    w.next_level = Some(file);
                });
                Ok(())
            })?,
        )?;
        let fps_bridge = bridge.clone();
        engine_tbl.set(
            "fps",
            lua.create_function(move |_, ()| Ok(fps_bridge.with_state(|st| st.fps)))?,
        )?;
        let ms_bridge = bridge.clone();
        engine_tbl.set(
            "frame_ms",
            lua.create_function(move |_, ()| Ok(ms_bridge.with_state(|st| st.frame_ms)))?,
        )?;
        let quality_bridge = bridge.clone();
        engine_tbl.set(
            "set_quality",
            lua.create_function(move |_, name: String| {
                if let Some(quality) = ad_world::GraphicsQuality::parse(&name) {
                    quality_bridge.with_world(|w| w.environment.apply_quality(quality));
                    Ok(true)
                } else {
                    Ok(false)
                }
            })?,
        )?;
        let bloom_bridge = bridge.clone();
        engine_tbl.set(
            "set_bloom",
            lua.create_function(move |_, on: bool| {
                bloom_bridge.with_world(|w| w.environment.post_process.bloom_enabled = on);
                Ok(())
            })?,
        )?;
        let ssao_bridge = bridge.clone();
        engine_tbl.set(
            "set_ssao",
            lua.create_function(move |_, on: bool| {
                ssao_bridge.with_world(|w| w.environment.post_process.ssao_enabled = on);
                Ok(())
            })?,
        )?;
        let taa_bridge = bridge.clone();
        engine_tbl.set(
            "set_taa",
            lua.create_function(move |_, on: bool| {
                taa_bridge.with_world(|w| w.environment.post_process.taa_enabled = on);
                Ok(())
            })?,
        )?;
        let exposure_bridge = bridge.clone();
        engine_tbl.set(
            "set_exposure",
            lua.create_function(move |_, ev: f32| {
                exposure_bridge
                    .with_world(|w| w.environment.post_process.exposure_ev = ev.clamp(-4.0, 4.0));
                Ok(())
            })?,
        )?;
        let gfx_bridge = bridge.clone();
        engine_tbl.set(
            "graphics",
            lua.create_function(move |lua, ()| {
                gfx_bridge.with_world(|w| {
                    let post = &w.environment.post_process;
                    lua.create_table_from([
                        ("bloom", mlua::Value::Boolean(post.bloom_enabled)),
                        ("ssao", mlua::Value::Boolean(post.ssao_enabled)),
                        ("taa", mlua::Value::Boolean(post.taa_enabled)),
                        ("exposure", mlua::Value::Number(post.exposure_ev as f64)),
                    ])
                })
            })?,
        )?;
        let read_json_bridge = bridge.clone();
        engine_tbl.set(
            "read_json",
            lua.create_function(move |lua, rel: String| {
                let root = read_json_bridge.with_state(|st| st.project_root.clone());
                let Some(root) = root else {
                    return Ok(mlua::Value::Nil);
                };
                let text = match ad_core::files::within(&root, &rel).map(|path| ad_core::files::read_to_string(&path)) {
                    Some(Ok(s)) => s,
                    _ => return Ok(mlua::Value::Nil),
                };
                let val: serde_json::Value = serde_json::from_str(&text)
                    .map_err(|e| mlua::Error::runtime(format!("invalid JSON: {e}")))?;
                screen::json_to_lua(lua, &val)
            })?,
        )?;
        // local mp = Engine.require("Scripts/multiplayer.lua") runs a file of the project in the
        // environment of the scripts and returns what it returns.
        let require_bridge = bridge.clone();
        engine_tbl.set(
            "require",
            lua.create_function(move |lua, (rel, args): (String, mlua::Variadic<mlua::Value>)| {
                let root = require_bridge.with_state(|st| st.project_root.clone());
                let root = root.ok_or_else(|| mlua::Error::runtime("no project is open"))?;
                let path = ad_core::files::within(&root, &rel)
                    .ok_or_else(|| mlua::Error::runtime("only files of the project can be required"))?;
                let source = ad_core::files::read_to_string(&path)
                    .map_err(|e| mlua::Error::runtime(format!("{rel}: {e}")))?;
                let env = lua.create_table()?;
                let meta = lua.create_table()?;
                let sandbox = lua.app_data_ref::<Table>().map(|t| t.clone());
                meta.set("__index", sandbox.unwrap_or_else(|| lua.globals()))?;
                env.set_metatable(Some(meta))?;
                lua.load(source)
                    .set_name(rel)
                    .set_environment(env)
                    .call::<mlua::Value>(args)
            })?,
        )?;
        let time_bridge = bridge.clone();
        engine_tbl.set(
            "time",
            lua.create_function(move |_, ()| Ok(time_bridge.with_state(|st| st.time_sec)))?,
        )?;
        let ev_bridge = bridge.clone();
        engine_tbl.set(
            "pop_events",
            lua.create_function(move |lua, ()| {
                let events = ev_bridge.with_state(|st| std::mem::take(&mut st.ui_events));
                let tbl = lua.create_table()?;
                for (i, (name, value)) in events.into_iter().enumerate() {
                    let row = lua.create_table()?;
                    row.set("name", name)?;
                    row.set("value", value)?;
                    tbl.set(i + 1, row)?;
                }
                Ok(tbl)
            })?,
        )?;
        events::add_engine(lua, &engine_tbl, bridge)?;
        globals.set("Engine", engine_tbl)?;

        // Shared.name = value on the host; Shared.name everywhere. nil takes it away.
        let shared_tbl = lua.create_table()?;
        let shared_meta = lua.create_table()?;
        let read_bridge = bridge.clone();
        shared_meta.set(
            "__index",
            lua.create_function(move |lua, (_, name): (Table, String)| {
                match read_bridge.with_world(|w| w.shared.get(&name).cloned()) {
                    Some(value) => to_lua(lua, &value),
                    None => Ok(mlua::Value::Nil),
                }
            })?,
        )?;
        let write_bridge = bridge.clone();
        shared_meta.set(
            "__newindex",
            lua.create_function(move |_, (_, name, value): (Table, String, mlua::Value)| {
                let value = from_lua(&value)?;
                write_bridge.with_world(|w| {
                    if !w.is_host() {
                        let reason = "only scripts of the host can change Shared";
                        return Err(mlua::Error::RuntimeError(reason.into()));
                    }
                    match value {
                        Some(value) => w.shared.insert(name, value),
                        None => w.shared.remove(&name),
                    };
                    Ok(())
                })
            })?,
        )?;
        shared_tbl.set_metatable(Some(shared_meta))?;
        globals.set("Shared", shared_tbl)?;

        // Save.name = value keeps something for the next time this game is played; Save.name
        // reads it. Without a save, writing does nothing and everything is nil.
        let save_tbl = lua.create_table()?;
        let save_meta = lua.create_table()?;
        let read_bridge = bridge.clone();
        save_meta.set(
            "__index",
            lua.create_function(move |lua, (_, name): (Table, String)| {
                let value = |w: &mut World| w.save.as_ref()?.get(&name).cloned();
                match read_bridge.with_world(value) {
                    Some(value) => to_lua(lua, &value),
                    None => Ok(mlua::Value::Nil),
                }
            })?,
        )?;
        let write_bridge = bridge.clone();
        save_meta.set(
            "__newindex",
            lua.create_function(move |_, (_, name, value): (Table, String, mlua::Value)| {
                let value = match &value {
                    // Texts of any length, unlike in Shared.
                    mlua::Value::String(text) => Some(SharedValue::Text(text.to_string_lossy())),
                    other => from_lua(other)?,
                };
                write_bridge.with_world(|w| {
                    let Some(save) = &mut w.save else { return };
                    if save.get(&name) != value.as_ref() {
                        match value {
                            Some(value) => save.insert(name, value),
                            None => save.remove(&name),
                        };
                        w.save_changed = true;
                    }
                });
                Ok(())
            })?,
        )?;
        save_tbl.set_metatable(Some(save_meta))?;
        globals.set("Save", save_tbl)?;

        let print_bridge = bridge.clone();
        globals.set(
            "print",
            lua.create_function(move |_, args: mlua::Variadic<mlua::Value>| {
                let joined = args
                    .into_iter()
                    .map(|v| v.to_string())
                    .collect::<mlua::Result<Vec<_>>>()?
                    .join("\t");
                print_bridge.with_state(|st| st.log.info("Lua", joined));
                Ok(())
            })?,
        )?;

        // Input table
        let input_tbl = lua.create_table()?;
        let input_bridge = bridge.clone();
        input_tbl.set(
            "is_key_down",
            lua.create_function(move |_, key: String| {
                Ok(input_bridge.with_state(|st| st.input.is_key_down(&key)))
            })?,
        )?;
        let mouse_bridge = bridge.clone();
        input_tbl.set(
            "mouse_delta",
            lua.create_function(move |_, ()| {
                Ok(mouse_bridge.with_state(|st| (st.input.mouse_delta.x, st.input.mouse_delta.y)))
            })?,
        )?;
        globals.set("Input", input_tbl)?;

        // World table (UE5-style actor spawning/lookup & environment control)
        let world_tbl = lua.create_table()?;

        let wb_cube = bridge.clone();
        world_tbl.set(
            "spawn_cube",
            lua.create_function(move |_, (name, x, y, z): (String, f32, f32, f32)| {
                let id = wb_cube.with_world(|w| {
                    w.spawn_primitive_actor(name, MeshShape::Cube, Vec3::new(x, y, z))
                });
                Ok(LuaActorHandle { actor_id: id })
            })?,
        )?;

        let wb_sphere = bridge.clone();
        world_tbl.set(
            "spawn_sphere",
            lua.create_function(move |_, (name, x, y, z): (String, f32, f32, f32)| {
                let id = wb_sphere.with_world(|w| {
                    w.spawn_primitive_actor(name, MeshShape::Sphere, Vec3::new(x, y, z))
                });
                Ok(LuaActorHandle { actor_id: id })
            })?,
        )?;

        let wb_light = bridge.clone();
        world_tbl.set(
            "spawn_point_light",
            lua.create_function(
                move |_,
                      (name, x, y, z, r, g, b, intensity, radius, shadows): (
                    String,
                    f32,
                    f32,
                    f32,
                    f32,
                    f32,
                    f32,
                    f32,
                    Option<f32>,
                    Option<bool>,
                )| {
                    let id = wb_light.with_world(|w| {
                        let id = w.spawn_point_light_actor(
                            name,
                            Vec3::new(x, y, z),
                            Color::rgb(r, g, b),
                            intensity,
                        );
                        let actor = w.find_actor_mut(id);
                        for comp in actor.into_iter().flat_map(|a| &mut a.components) {
                            if let ComponentKind::PointLight(light) = &mut comp.kind {
                                light.radius = radius.unwrap_or(light.radius);
                                light.cast_shadows = shadows.unwrap_or(light.cast_shadows);
                            }
                        }
                        id
                    });
                    Ok(LuaActorHandle { actor_id: id })
                },
            )?,
        )?;

        // World.spawn_particles{ name=, x=, y=, z=, rate=, lifetime=, max=, dx=, dy=, dz=, cone=,
        //   speed=, speed_min=, size=, size_min=, ax=, ay=, az= (half the box they start in),
        //   px=, py=, pz= (force), drag= (how fast the air stops them),
        //   streak= (cards as long as the way of so many seconds), r=, g=, b=, a=, r2=, g2=, b2=, a2= (colour at the end),
        //   card= (0 cube, 1 square, 2 flake, 3 puff, 4 ball), add= (cards that glow),
        //   ramp={ {when,r,g,b,a}, ... }, swell={ {when, times}, ... } }
        let wb_particles = bridge.clone();
        world_tbl.set(
            "spawn_particles",
            lua.create_function(move |_, t: Table| {
                let n = |key: &str, usual: f32| {
                    t.get::<Option<f32>>(key).map(|v| v.unwrap_or(usual))
                };
                let v = |a: &str, b: &str, c: &str| -> mlua::Result<Vec3> {
                    Ok(Vec3::new(n(a, 0.0)?, n(b, 0.0)?, n(c, 0.0)?))
                };
                let (speed, size) = (n("speed", 1.0)?, n("size", 0.1)?);
                let color = Color::rgba(n("r", 1.0)?, n("g", 1.0)?, n("b", 1.0)?, n("a", 1.0)?);
                let color_end = Color::rgba(
                    n("r2", color.r)?,
                    n("g2", color.g)?,
                    n("b2", color.b)?,
                    n("a2", 0.0)?,
                );
                let particles = ad_world::ParticleComponent {
                    rate: n("rate", 10.0)?,
                    lifetime: n("lifetime", 1.0)?,
                    max_particles: n("max", 256.0)? as u32,
                    direction: v("dx", "dy", "dz")?,
                    cone_deg: n("cone", 0.0)?,
                    speed,
                    speed_min: n("speed_min", speed)?,
                    size,
                    size_min: n("size_min", size)?,
                    area: v("ax", "ay", "az")?,
                    pull: v("px", "py", "pz")?,
                    drag: n("drag", 0.0)?,
                    streak: n("streak", 0.0)?,
                    gravity: 0.0,
                    color,
                    color_end,
                    card: n("card", 0.0)? as u8,
                    additive: t.get::<Option<bool>>("add")?.unwrap_or(false),
                    ramp: t.get::<Option<Vec<[f32; 5]>>>("ramp")?.unwrap_or_default(),
                    swell: t.get::<Option<Vec<[f32; 2]>>>("swell")?.unwrap_or_default(),
                    ..Default::default()
                };
                let mut actor = ad_world::Actor::new(t.get::<String>("name")?, "AParticles")
                    .with_transform(ad_core::Transform::from_position(v("x", "y", "z")?));
                actor.add_component("Particles", ComponentKind::Particles(particles));
                let id = wb_particles.with_world(|w| w.spawn_actor(actor));
                Ok(LuaActorHandle { actor_id: id })
            })?,
        )?;

        let wb_find = bridge.clone();
        world_tbl.set(
            "find_actor",
            lua.create_function(move |_, name: String| {
                let found = wb_find
                    .with_world(|w| w.find_actor_by_name(&name).map(|a| a.id))
                    .map(|actor_id| LuaActorHandle { actor_id });
                Ok(found)
            })?,
        )?;

        // Everybody who is playing, on this computer or elsewhere.
        let wb_players = bridge.clone();
        world_tbl.set(
            "players",
            lua.create_function(move |lua, ()| {
                let players = wb_players.with_world(|w| {
                    w.actors
                        .iter()
                        .filter(|a| a.enabled && !a.pending_destroy && a.is_player())
                        .map(|a| LuaActorHandle { actor_id: a.id })
                        .collect::<Vec<_>>()
                });
                lua.create_sequence_from(players)
            })?,
        )?;

        let wb_local = bridge.clone();
        world_tbl.set(
            "local_player",
            lua.create_function(move |_, ()| {
                Ok(wb_local
                    .with_world(|w| w.local_player().map(|p| p.id))
                    .map(|actor_id| LuaActorHandle { actor_id }))
            })?,
        )?;

        let wb_host = bridge.clone();
        world_tbl.set(
            "is_host",
            lua.create_function(move |_, ()| Ok(wb_host.with_world(|w| w.is_host())))?,
        )?;

        // World.set_view(player) looks through another player's eyes, World.set_view() stops.
        let wb_view = bridge.clone();
        world_tbl.set(
            "set_view",
            lua.create_function(move |_, player: Option<mlua::UserDataRef<LuaActorHandle>>| {
                wb_view.with_world(|w| w.view_target = player.map(|p| p.actor_id));
                Ok(())
            })?,
        )?;

        // World.paint(x, z, radius, amount) covers (1 = fully) or wipes (negative) the paint
        // layer. Returns how many square metres changed.
        let wb_paint = bridge.clone();
        world_tbl.set(
            "paint",
            lua.create_function(move |_, (x, z, radius, amount): (f32, f32, f32, f32)| {
                Ok(wb_paint.with_world(|w| {
                    paint_layer(w).map_or(0.0, |(layer, corner)| {
                        layer.brush(x - corner.x, z - corner.z, radius, amount)
                    })
                }))
            })?,
        )?;

        // World.painted(x0, z0, x1, z1) -> square metres still covered there, or everywhere
        let wb_painted = bridge.clone();
        world_tbl.set(
            "painted",
            lua.create_function(
                move |_, (x0, z0, x1, z1): (Option<f32>, Option<f32>, Option<f32>, Option<f32>)| {
                    Ok(wb_painted.with_world(|w| {
                        paint_layer(w).map_or(0.0, |(layer, corner)| {
                            let at = |v: Option<f32>, corner: f32, all: f32| {
                                v.map_or(all, |v| v - corner)
                            };
                            layer.area(
                                [at(x0, corner.x, f32::MIN), at(z0, corner.z, f32::MIN)],
                                [at(x1, corner.x, f32::MAX), at(z1, corner.z, f32::MAX)],
                            )
                        })
                    }))
                },
            )?,
        )?;

        // World.get_paint() -> the whole paint layer as a text, World.set_paint(text) puts it back.
        // False if the text is from a layer of another size.
        let wb_get_paint = bridge.clone();
        world_tbl.set(
            "get_paint",
            lua.create_function(move |_, ()| {
                Ok(wb_get_paint.with_world(|w| paint_layer(w).map(|(layer, _)| layer.to_text())))
            })?,
        )?;
        let wb_set_paint = bridge.clone();
        world_tbl.set(
            "set_paint",
            lua.create_function(move |_, text: String| {
                Ok(wb_set_paint
                    .with_world(|w| paint_layer(w).is_some_and(|(layer, _)| layer.set_text(&text))))
            })?,
        )?;

        let wb_count = bridge.clone();
        world_tbl.set(
            "actor_count",
            lua.create_function(move |_, ()| Ok(wb_count.with_world(|w| w.actors.len())))?,
        )?;

        let wb_sun = bridge.clone();
        world_tbl.set(
            "set_sun_angles",
            lua.create_function(move |_, (elevation_deg, azimuth_deg): (f32, f32)| {
                wb_sun.with_world(|w| {
                    w.environment.atmosphere.sun_elevation_deg = elevation_deg.clamp(-10.0, 89.0);
                    w.environment.atmosphere.sun_azimuth_deg = azimuth_deg;
                });
                Ok(())
            })?,
        )?;

        let wb_fog = bridge.clone();
        world_tbl.set(
            "set_fog_density",
            lua.create_function(move |_, density: f32| {
                wb_fog.with_world(|w| {
                    w.environment.height_fog.density = density.max(0.0);
                });
                Ok(())
            })?,
        )?;

        let wb_ray = bridge.clone();
        world_tbl.set(
            "raycast",
            lua.create_function(
                move |lua, (ox, oy, oz, dx, dy, dz, max_dist): (f32, f32, f32, f32, f32, f32, f32)| {
                    let hit = wb_ray.with_state(|st| {
                        st.physics.raycast(
                            Vec3::new(ox, oy, oz),
                            Vec3::new(dx, dy, dz),
                            max_dist,
                        )
                    });
                    match hit {
                        Some(h) => {
                            let tbl = lua.create_table()?;
                            tbl.set("actor", LuaActorHandle { actor_id: h.actor_id })?;
                            tbl.set("distance", h.distance)?;
                            tbl.set("x", h.point.x)?;
                            tbl.set("y", h.point.y)?;
                            tbl.set("z", h.point.z)?;
                            tbl.set("nx", h.normal.x)?;
                            tbl.set("ny", h.normal.y)?;
                            tbl.set("nz", h.normal.z)?;
                            Ok(Some(tbl))
                        }
                        None => Ok(None),
                    }
                },
            )?,
        )?;

        // World.find_path(from x, y, z, to x, y, z, radius, height) -> list of {x, y, z} or nil
        let wb_path = bridge.clone();
        world_tbl.set(
            "find_path",
            lua.create_function(
                move |lua,
                      (ax, ay, az, bx, by, bz, radius, height): (
                    f32,
                    f32,
                    f32,
                    f32,
                    f32,
                    f32,
                    f32,
                    f32,
                )| {
                    let path = wb_path.with_state(|st| {
                        st.physics.find_path(
                            Vec3::new(ax, ay, az),
                            Vec3::new(bx, by, bz),
                            radius,
                            height,
                        )
                    });
                    path.map(|points| {
                        lua.create_sequence_from(
                            points
                                .into_iter()
                                .map(|p| {
                                    lua.create_table_from([("x", p.x), ("y", p.y), ("z", p.z)])
                                })
                                .collect::<mlua::Result<Vec<_>>>()?,
                        )
                    })
                    .transpose()
                },
            )?,
        )?;

        let overlap_bridge = bridge.clone();
        world_tbl.set(
            "overlaps",
            lua.create_function(move |lua, name: String| {
                let ids = overlap_bridge.with_world(|w| {
                    let Some(actor) = w.find_actor_by_name(&name) else {
                        return Vec::new();
                    };
                    w.trigger_overlaps
                        .iter()
                        .filter_map(|(a, b)| {
                            if *a == actor.id {
                                Some(*b)
                            } else if *b == actor.id {
                                Some(*a)
                            } else {
                                None
                            }
                        })
                        .collect::<Vec<_>>()
                });
                let list = lua.create_table()?;
                for (i, id) in ids.into_iter().enumerate() {
                    list.set(i + 1, LuaActorHandle { actor_id: id })?;
                }
                Ok(list)
            })?,
        )?;

        let look_bridge = bridge.clone();
        world_tbl.set(
            "look_at",
            lua.create_function(move |_, ()| {
                Ok(look_bridge
                    .with_world(|w| w.look_actor)
                    .map(|actor_id| LuaActorHandle { actor_id }))
            })?,
        )?;
        let dist_bridge = bridge.clone();
        world_tbl.set(
            "look_distance",
            lua.create_function(move |_, ()| Ok(dist_bridge.with_world(|w| w.look_distance)))?,
        )?;

        let mesh_bridge = bridge.clone();
        world_tbl.set(
            "spawn_mesh",
            lua.create_function(
                move |_, (name, mesh_asset, x, y, z): (String, String, f32, f32, f32)| {
                    let id = mesh_bridge.with_state(|st| {
                        let resolved = resolve_mesh_id(&st.mesh_ids, &mesh_asset);
                        let mut actor = ad_world::Actor::new(name, "AStaticMeshActor")
                            .with_transform(ad_core::Transform::from_pos_rot_scale(
                                Vec3::new(x, y, z),
                                Vec3::ZERO,
                                Vec3::ONE,
                            ));
                        let mesh = ad_world::StaticMeshComponent {
                            mesh_asset: resolved,
                            ..Default::default()
                        };
                        actor.add_component("Mesh", ComponentKind::StaticMesh(mesh));
                        st.world.spawn_actor(actor)
                    });
                    Ok(LuaActorHandle { actor_id: id })
                },
            )?,
        )?;

        // World.spawn_mesh{ name=, mesh=, x=, y=, z=, label=, label_height=, animated=, snow=, over_water= } makes an
        // actor that shows a model of the project. It does not collide with anything.
        let mesh_bridge = bridge.clone();
        world_tbl.set(
            "spawn_mesh",
            lua.create_function(move |_, spec: Table| {
                let name: String = spec.get("name")?;
                let mesh: Option<String> = spec.get("mesh")?;
                let label: Option<String> = spec.get("label")?;
                let label_height: Option<f32> = spec.get("label_height")?;
                let animated: Option<bool> = spec.get("animated")?;
                let snow = spec.get::<Option<bool>>("snow")?.unwrap_or(false);
                let over_water = spec.get::<Option<bool>>("over_water")?.unwrap_or(false);
                let at = Vec3::new(
                    spec.get::<Option<f32>>("x")?.unwrap_or(0.0),
                    spec.get::<Option<f32>>("y")?.unwrap_or(0.0),
                    spec.get::<Option<f32>>("z")?.unwrap_or(0.0),
                );
                let id = mesh_bridge.with_state(|st| {
                    let mut actor = ad_world::Actor::new(name, "AStaticMeshActor")
                        .with_transform(ad_core::Transform::from_position(at));
                    actor.tags.push(ad_world::actor::NO_COLLISION.into());
                    if snow {
                        actor.tags.push(ad_world::actor::SNOWY.into());
                    }
                    if over_water {
                        actor.tags.push(ad_world::actor::OVER_WATER.into());
                    }
                    if let Some(mesh) = &mesh {
                        actor.add_component(
                            "Mesh",
                            ComponentKind::StaticMesh(ad_world::StaticMeshComponent {
                                mesh_asset: resolve_mesh_id(&st.mesh_ids, mesh),
                                use_gltf_materials: true,
                                ..Default::default()
                            }),
                        );
                    }
                    if animated == Some(true) {
                        actor.add_component(
                            "Animator",
                            ComponentKind::Animator(Default::default()),
                        );
                    }
                    if let Some(text) = label {
                        actor.tags.push(ad_world::actor::NAME_TAG.into());
                        let mut tag = ad_world::WorldLabelComponent {
                            text,
                            ..Default::default()
                        };
                        tag.scene.relative_transform.position.y = label_height.unwrap_or(2.0);
                        actor.add_component("Label", ComponentKind::WorldLabel(tag));
                    }
                    st.world.spawn_actor(actor)
                });
                Ok(LuaActorHandle { actor_id: id })
            })?,
        )?;

        let ocean_bridge = bridge.clone();
        world_tbl.set(
            "spawn_ocean",
            lua.create_function(move |_, (name, size, y): (String, Option<f32>, Option<f32>)| {
                let id = ocean_bridge.with_world(|w| {
                    let mut actor = ad_world::Actor::new(name, "AOceanActor").with_transform(
                        ad_core::Transform::from_pos_rot_scale(
                            Vec3::new(0.0, y.unwrap_or(0.0), 0.0),
                            Vec3::ZERO,
                            Vec3::ONE,
                        ),
                    );
                    let ocean = ad_world::OceanComponent {
                        size: size.unwrap_or(640.0),
                        ..Default::default()
                    };
                    actor.add_component("Ocean", ComponentKind::Ocean(ocean));
                    w.spawn_actor(actor)
                });
                Ok(LuaActorHandle { actor_id: id })
            })?,
        )?;

        let line_bridge = bridge.clone();
        world_tbl.set(
            "spawn_line",
            lua.create_function(move |_, name: String| {
                let id = line_bridge.with_world(|w| {
                    let mut actor = ad_world::Actor::new(name, "ALineActor");
                    actor.add_component(
                        "Line",
                        ComponentKind::Line(ad_world::LineComponent::default()),
                    );
                    w.spawn_actor(actor)
                });
                Ok(LuaActorHandle { actor_id: id })
            })?,
        )?;

        let th_bridge = bridge.clone();
        world_tbl.set(
            "get_terrain_height",
            lua.create_function(move |_, (x, z): (f32, f32)| {
                Ok(th_bridge.with_world(|w| w.terrain_height_at(x, z)))
            })?,
        )?;

        let wh_bridge = bridge.clone();
        world_tbl.set(
            "get_water_height",
            lua.create_function(move |_, (x, z): (f32, f32)| {
                Ok(wh_bridge.with_state(|st| st.world.water_height_at(x, z, st.time_sec)))
            })?,
        )?;

        let sun_col_bridge = bridge.clone();
        world_tbl.set(
            "set_sun_color",
            lua.create_function(move |_, (r, g, b, intensity): (f32, f32, f32, f32)| {
                sun_col_bridge.with_world(|w| {
                    for actor in &mut w.actors {
                        for comp in &mut actor.components {
                            if let ComponentKind::DirectionalLight(dl) = &mut comp.kind {
                                dl.color = Color::rgb(r, g, b);
                                dl.intensity = intensity;
                            }
                        }
                    }
                });
                Ok(())
            })?,
        )?;

        let sky_tint_bridge = bridge.clone();
        world_tbl.set(
            "set_sky_tints",
            lua.create_function(
                move |_,
                      (zr, zg, zb, hr, hg, hb, intensity): (
                    f32,
                    f32,
                    f32,
                    f32,
                    f32,
                    f32,
                    f32,
                )| {
                    sky_tint_bridge.with_world(|w| {
                        w.environment.atmosphere.zenith_tint = Color::rgb(zr, zg, zb);
                        w.environment.atmosphere.horizon_tint = Color::rgb(hr, hg, hb);
                        w.environment.atmosphere.sky_intensity = intensity;
                    });
                    Ok(())
                },
            )?,
        )?;

        // World.set_classic_sky(top r, g, b, horizon r, g, b, bottom r, g, b, ambient) for worlds with
        // Godot's light, in screen colours.
        let classic_bridge = bridge.clone();
        world_tbl.set(
            "set_classic_sky",
            lua.create_function(move |_, v: mlua::Variadic<f32>| {
                if v.len() < 10 {
                    return Err(mlua::Error::runtime("set_classic_sky needs 10 numbers"));
                }
                classic_bridge.with_world(|w| {
                    let sky = &mut w.environment.atmosphere;
                    sky.zenith_tint = Color::rgb(v[0], v[1], v[2]);
                    sky.horizon_tint = Color::rgb(v[3], v[4], v[5]);
                    sky.ground_albedo = Color::rgb(v[6], v[7], v[8]);
                    w.environment.classic.get_or_insert_with(Default::default).ambient = v[9];
                });
                Ok(())
            })?,
        )?;
        // World.set_fog(density, r, g, b), in screen colours; no density is no fog.
        let fog_bridge = bridge.clone();
        world_tbl.set(
            "set_fog",
            lua.create_function(move |_, (density, r, g, b): (f32, f32, f32, f32)| {
                fog_bridge.with_world(|w| {
                    let fog = &mut w.environment.height_fog;
                    fog.enabled = density > 0.0;
                    fog.density = density.max(0.0);
                    fog.inscattering_color = Color::rgb(r, g, b);
                });
                Ok(())
            })?,
        )?;
        // World.set_hulls({ x, z, heading in degrees, ... }): boats without water inside.
        // World.set_sun_shadows(on): whether the sun casts shadows.
        let sun_bridge = bridge.clone();
        world_tbl.set(
            "set_sun_shadows",
            lua.create_function(move |_, on: bool| {
                sun_bridge.with_world(|w| {
                    for comp in w.actors.iter_mut().flat_map(|a| &mut a.components) {
                        if let ComponentKind::DirectionalLight(light) = &mut comp.kind {
                            light.cast_shadows = on;
                        }
                    }
                });
                Ok(())
            })?,
        )?;
        let hull_bridge = bridge.clone();
        world_tbl.set(
            "set_hulls",
            lua.create_function(move |_, v: Vec<f32>| {
                hull_bridge.with_world(|w| {
                    for actor in &mut w.actors {
                        for comp in &mut actor.components {
                            if let ad_world::ComponentKind::Ocean(ocean) = &mut comp.kind {
                                ocean.hulls = v
                                    .chunks_exact(3)
                                    .take(ad_world::MAX_HULLS)
                                    .map(|h| {
                                        let (sin, cos) = h[2].to_radians().sin_cos();
                                        [h[0], h[1], cos, sin]
                                    })
                                    .collect();
                            }
                        }
                    }
                });
                Ok(())
            })?,
        )?;
        // World.set_mist(x, y, z, half x, y, z, density, falloff, edge, colour r, g, b, glow r, g, b, sun):
        // the box of mist of a world with Godot's light.
        let mist_bridge = bridge.clone();
        world_tbl.set(
            "set_mist",
            lua.create_function(move |_, v: mlua::Variadic<f32>| {
                if v.len() < 15 {
                    return Err(mlua::Error::runtime("set_mist needs 15 numbers"));
                }
                mist_bridge.with_world(|w| {
                    if let Some(classic) = &mut w.environment.classic {
                        classic.mist_center = Vec3::new(v[0], v[1], v[2]);
                        classic.mist_half = Vec3::new(v[3], v[4], v[5]);
                        classic.mist_density = v[6];
                        classic.mist_falloff = v[7];
                        classic.mist_edge = v[8];
                        classic.mist_color = Color::rgb(v[9], v[10], v[11]);
                        classic.mist_glow = Color::rgb(v[12], v[13], v[14]);
                        classic.haze_sun = v.get(15).copied().unwrap_or(1.0);
                    }
                });
                Ok(())
            })?,
        )?;
        // World.set_ground_snow(x, y, z, amount) covers the landscape around a place.
        let snow_bridge = bridge.clone();
        world_tbl.set(
            "set_ground_snow",
            lua.create_function(move |_, (x, y, z, amount): (f32, f32, f32, f32)| {
                snow_bridge.with_world(|w| {
                    if let Some(classic) = &mut w.environment.classic {
                        classic.snow_center = Vec3::new(x, y, z);
                        classic.snow = amount.clamp(0.0, 1.0);
                    }
                });
                Ok(())
            })?,
        )?;

        // World.set_boot_prints(width, length, { x, y, z, heading in radians, how clear, ... })
        let print_bridge = bridge.clone();
        world_tbl.set(
            "set_boot_prints",
            lua.create_function(move |_, (width, length, list): (f32, f32, Vec<f32>)| {
                print_bridge.with_world(|w| {
                    if let Some(classic) = &mut w.environment.classic {
                        classic.print_size = [width.max(0.01), length.max(0.01)];
                        classic.prints = list.chunks_exact(5).map(|p| [p[0], p[1], p[2], p[3], p[4]]).collect();
                    }
                });
                Ok(())
            })?,
        )?;

        let rc_bridge = bridge.clone();
        world_tbl.set(
            "raycast_cursor",
            lua.create_function(move |lua, (nx, ny): (Option<f32>, Option<f32>)| {
                let hit = rc_bridge.with_state(|st| {
                    let norm = match (nx, ny) {
                        (Some(x), Some(y)) => [x, y],
                        _ => st.cursor_norm?,
                    };
                    let (cam_pos, cam_rot, fov_deg, _near, _far) =
                        st.world.active_camera_transform()?;
                    let aspect = if st.aspect > 0.1 { st.aspect } else { 16.0 / 9.0 };
                    let ndc_x = norm[0] * 2.0 - 1.0;
                    let ndc_y = 1.0 - norm[1] * 2.0;
                    let tan_half_fov = (fov_deg.to_radians() * 0.5).tan();
                    let dir_local =
                        Vec3::new(ndc_x * aspect * tan_half_fov, ndc_y * tan_half_fov, -1.0)
                            .normalize();
                    let dir = (cam_rot * dir_local).normalize();

                    // Intersect water plane first (find water Y if an ocean exists)
                    let water_y = st.world.actors.iter().find_map(|a| {
                        a.components.iter().find_map(|c| match &c.kind {
                            ComponentKind::Ocean(_) if c.active => {
                                Some(a.component_world_matrix(c).transform_point3(Vec3::ZERO).y)
                            }
                            _ => None,
                        })
                    });
                    let mut best: Option<(f32, Vec3, &'static str, Option<ActorId>)> = None;
                    if let Some(wy) = water_y {
                        if dir.y.abs() > 1e-4 {
                            let t = (wy - cam_pos.y) / dir.y;
                            if t > 0.2 && t < 300.0 {
                                best = Some((t, cam_pos + dir * t, "water", None));
                            }
                        }
                    }
                    // Step-march terrain to detect land occlusion ahead of the water hit
                    let max_t = best.map_or(200.0, |(t, _, _, _)| t);
                    let mut prev_above = true;
                    let mut t = 0.5f32;
                    while t < max_t {
                        let p = cam_pos + dir * t;
                        if let Some(th) = st.world.terrain_height_at(p.x, p.z) {
                            let above = p.y > th;
                            if !above && prev_above {
                                best = Some((t, Vec3::new(p.x, th, p.z), "terrain", None));
                                break;
                            }
                            prev_above = above;
                        }
                        t += 0.5 + t * 0.02;
                    }
                    best.map(|(dist, pt, kind, actor)| (dist, pt, kind, actor))
                });
                match hit {
                    Some((dist, pt, kind, actor)) => {
                        let tbl = lua.create_table()?;
                        tbl.set("hit", true)?;
                        tbl.set("kind", kind)?;
                        tbl.set("distance", dist)?;
                        tbl.set("x", pt.x)?;
                        tbl.set("y", pt.y)?;
                        tbl.set("z", pt.z)?;
                        if let Some(id) = actor {
                            tbl.set("actor", LuaActorHandle { actor_id: id })?;
                        }
                        Ok(Some(tbl))
                    }
                    None => Ok(None),
                }
            })?,
        )?;

        events::add_world(lua, &world_tbl, bridge)?;
        globals.set("World", world_tbl)?;
        Ok(())
    }

    pub fn set_mesh_paths(&self, paths: std::collections::HashMap<uuid::Uuid, std::path::PathBuf>) {
        self.bridge.with_state(|st| {
            st.mesh_ids.clear();
            for (id, path) in &paths {
                let norm = path.to_string_lossy().replace('\\', "/").to_ascii_lowercase();
                if let Some(pos) = norm.find("/content/") {
                    st.mesh_ids.insert(norm[pos + 9..].to_string(), *id);
                }
                if let Some(file) = path.file_name().and_then(|n| n.to_str()) {
                    st.mesh_ids.insert(file.to_ascii_lowercase(), *id);
                }
                st.mesh_ids.insert(norm, *id);
            }
            st.physics.set_mesh_paths(paths);
        });
    }

    pub fn set_project_root(&self, root: &std::path::Path) {
        self.bridge
            .with_state(|st| st.project_root = Some(root.to_path_buf()));
    }

    pub fn set_cursor_info(&self, norm: Option<[f32; 2]>, aspect: f32) {
        self.bridge.with_state(|st| {
            st.cursor_norm = norm;
            st.aspect = aspect;
        });
    }

    pub fn debug_colliders(&self) -> Vec<ad_physics::DebugCollider> {
        self.bridge.with_state(|st| st.physics.debug_colliders())
    }

    pub fn set_frame_stats(&self, fps: f32, frame_ms: f32) {
        self.bridge.with_state(|st| {
            st.fps = fps;
            st.frame_ms = frame_ms;
        });
    }

    /// On-screen text that scripts wrote during the last tick, for everybody.
    pub fn hud(&self) -> Vec<HudLine> {
        self.bridge.with_state(|st| st.hud.clone())
    }

    /// True after a script called `Engine.listen()`.
    pub fn wants_microphone(&self) -> bool {
        self.bridge.with_state(|st| st.listening)
    }

    /// What scripts showed to the game's own screens during the last tick.
    pub fn shown(&self) -> BTreeMap<String, SharedValue> {
        self.bridge.with_state(|st| st.shown.clone())
    }

    /// The part of [`Self::hud`] meant for the player on this computer.
    pub fn hud_lines(&self, world: &World) -> Vec<String> {
        let me = world.local_player().map(|p| p.id);
        self.hud()
            .into_iter()
            .filter(|line| match me {
                Some(id) => line.is_for(id),
                None => line.audience == Audience::Everyone,
            })
            .map(|line| line.text)
            .collect()
    }

    /// Queues a UI event sent by `menu.lua` via `Game.send(name, value)`.
    pub fn push_ui_event(&self, name: String, value: String) {
        self.bridge.with_state(|st| st.ui_events.push((name, value)));
    }

    pub fn reset(&mut self, world: &mut World, log: &mut EngineLog) {
        self.call_end_play_all(world, log);
        self.scripts.clear();
        self.files.clear();
        self.bridge.with_state(|st| {
            st.physics.reset();
            st.hud.clear();
            st.shown.clear();
            st.ui_events.clear();
            st.events.clear();
            st.speed = 1.0;
            st.listening = false;
            st.time_sec = 0.0;
        });
        for actor in &mut world.actors {
            actor.has_begun_play = false;
        }
        world.elapsed_play_time = 0.0;
    }

    /// Executes one gameplay tick for all active Actors and their LuaScriptComponents.
    pub fn step_world(
        &mut self,
        world: &mut World,
        input: &InputState,
        log: &mut EngineLog,
        dt: f32,
    ) {
        let dt = self.bridge.with_state(|st| {
            let dt = dt * st.speed;
            st.time_sec += dt;
            dt
        });
        // With the text of those that are new or changed.
        let mut active_scripts: Vec<(ActorId, ComponentId, Option<Arc<str>>)> = Vec::new();
        let now = web_time::Instant::now();
        let project_root = self.bridge.with_state(|st| st.project_root.clone());
        for actor in &world.actors {
            if !actor.enabled || actor.pending_destroy || actor.remote {
                continue;
            }
            for comp in &actor.components {
                if !comp.active {
                    continue;
                }
                if let ComponentKind::LuaScript(script) = &comp.kind {
                    if script.enabled {
                        let known = self.scripts.get(&(actor.id, comp.id)).map(|known| &known.source);
                        let file = script_file(&mut self.files, &script.script_path, project_root.as_deref(), now);
                        let changed = match file {
                            Some(text) if known.is_some_and(|known| Arc::ptr_eq(known, &text) || **known == *text) => None,
                            Some(text) => Some(text),
                            None if known.is_some_and(|known| **known == *script.source) => None,
                            None => Some(script.source.as_str().into()),
                        };
                        active_scripts.push((actor.id, comp.id, changed));
                    }
                }
            }
        }

        // Animation clocks run before scripts, so a clip started this tick begins at zero.
        for actor in world.actors.iter_mut().filter(|a| a.enabled) {
            for comp in actor.components.iter_mut().filter(|c| c.active) {
                if let ComponentKind::Animator(anim) = &mut comp.kind {
                    anim.advance(dt);
                }
            }
        }

        // Swap world/input/log into the HostBridge in O(1) without cloning the World.
        {
            let mut st = self.bridge.0.lock().expect("HostState mutex poisoned");
            std::mem::swap(&mut st.world, world);
            st.input = input.clone();
            st.hud.clear();
            st.shown.clear();
            std::mem::swap(&mut st.log, log);
            let mut world_tmp = std::mem::take(&mut st.world);
            st.physics.sync_from_world(&mut world_tmp);
            st.physics.update_players(&mut world_tmp, input, dt);
            st.physics.update_look(&mut world_tmp);
            st.world = world_tmp;
        }

        let mut calls = Vec::new();
        self.bridge.with_state(|st| st.events.move_things(&mut st.world, dt, &mut calls));

        for (actor_id, comp_id, changed) in active_scripts {
            let key = (actor_id, comp_id);
            // Another script may have destroyed it by now.
            let there = self.bridge.with_state(|st| {
                st.events.current = Some(key);
                st.world.find_actor(actor_id).is_some()
            });
            if !there {
                continue;
            }
            if let Some(source) = changed {
                self.scripts.remove(&key);
                self.bridge.with_state(|st| st.events.forget(key));
                let actor_name = self.bridge.actor_name(actor_id);
                let env = self.compile_script_env(&actor_name, &source);
                if let Err(err) = &env {
                    self.push_error(&script_error(&actor_name, "Compile", err));
                }
                // One with a mistake is kept too, or it would be tried again in every step.
                let broken = env.is_err();
                let parts = env.or_else(|_| self.lua.create_table()).and_then(|env| {
                    Ok((env, self.lua.create_userdata(LuaActorHandle { actor_id })?))
                });
                if let Ok((env, me)) = parts {
                    self.scripts.insert(key, CompiledScript { env, me, source, begun_play: broken, broken });
                }
            }
            if self.scripts.get_mut(&key).is_some_and(|script| !std::mem::replace(&mut script.begun_play, true)) {
                self.call(key, "BeginPlay", ());
            }
            self.call(key, "Tick", dt);
        }
        self.run_events(dt, calls);
        self.end_destroyed();

        // Restore world and logs back to caller, and flush destroyed actors.
        {
            let mut st = self.bridge.0.lock().expect("HostState mutex poisoned");
            st.world.flush_destroyed();
            let mut world_tmp = std::mem::take(&mut st.world);
            st.physics.step_world(&mut world_tmp, dt);
            st.world = world_tmp;
            st.world.elapsed_play_time += dt;
            std::mem::swap(&mut st.world, world);
            std::mem::swap(&mut st.log, log);
        }
    }

    /// What happened during this step, once every script has had its turn.
    fn run_events(&mut self, dt: f32, mut calls: Vec<Call>) {
        let uses = self.bridge.with_state(|st| {
            st.events.count(dt, &mut calls);
            st.events.find_visitors(&st.world, &mut calls);
            events::find_uses(st)
        });
        for (player, targets) in uses {
            // Only one thing is used at a time.
            let usable = |id: &ActorId| {
                let mut scripts = self.scripts_of(*id).into_iter().filter_map(|key| self.scripts.get(&key));
                scripts.any(|script| !script.broken && script.env.contains_key("OnUse").unwrap_or(false))
            };
            if let Some(target) = targets.into_iter().find(usable) {
                calls.push(Call::Named(target, "OnUse", Some(player)));
            }
        }
        // An answer to a message is delivered at once, but two that never stop talking wait.
        for _ in 0..8 {
            self.bridge.with_state(|st| st.events.take_messages(&st.world, &mut calls));
            if calls.is_empty() {
                break;
            }
            for call in calls.drain(..) {
                match call {
                    Call::Own(key, run) => {
                        let Some(script) = self.scripts.get(&key).filter(|script| !script.broken) else {
                            continue;
                        };
                        let me = script.me.clone();
                        if self.enter(key) {
                            fuel::refill(&self.lua);
                            let result = fuel::accounted(&self.lua, run.call::<()>(me));
                            self.finish(key, "a timer or movement", result);
                        }
                    }
                    Call::Named(actor, name, other) => {
                        for key in self.scripts_of(actor) {
                            self.call(key, name, other.map(|actor_id| LuaActorHandle { actor_id }));
                        }
                    }
                    Call::Message { to, from, name, value } => {
                        for key in self.scripts_of(to) {
                            let from = LuaActorHandle { actor_id: from };
                            self.call(key, "OnMessage", (name.as_str(), value.clone(), from));
                        }
                    }
                }
            }
        }
        self.bridge.with_state(|st| st.events.current = None);
    }

    /// The scripts of an actor that have begun.
    fn scripts_of(&self, actor: ActorId) -> Vec<events::Owner> {
        let keys = self.bridge.with_world(|w| {
            let components = w.find_actor(actor).map(|a| a.components.as_slice()).unwrap_or_default();
            let scripts = components.iter().filter(|c| c.active && matches!(c.kind, ComponentKind::LuaScript(_)));
            scripts.map(|c| (actor, c.id)).collect::<Vec<_>>()
        });
        keys.into_iter().filter(|key| self.scripts.contains_key(key)).collect()
    }

    /// Says that this script runs now, if its actor is still there.
    fn enter(&self, key: events::Owner) -> bool {
        self.bridge.with_state(|st| {
            st.events.current = Some(key);
            st.world.find_actor(key.0).is_some()
        })
    }

    /// Calls a function of a script with `self` and `args`, if it has one of that name.
    fn call(&mut self, key: events::Owner, name: &str, args: impl mlua::IntoLuaMulti) {
        let Some(script) = self.scripts.get(&key).filter(|script| !script.broken) else {
            return;
        };
        let Ok(function) = script.env.get::<Function>(name) else {
            return;
        };
        let me = script.me.clone();
        if self.enter(key) {
            fuel::refill(&self.lua);
            let result = args.into_lua_multi(&self.lua).and_then(|mut args| {
                args.push_front(mlua::Value::UserData(me));
                function.call::<()>(args)
            });
            self.finish(key, name, fuel::accounted(&self.lua, result));
        }
    }

    /// A script that made a mistake stops.
    fn finish(&mut self, key: events::Owner, stage: &str, result: mlua::Result<()>) {
        if let Err(err) = result {
            if let Some(script) = self.scripts.get_mut(&key) {
                script.broken = true;
            }
            self.push_error(&script_error(&self.bridge.actor_name(key.0), stage, &err));
        }
    }

    /// Scripts of actors that are about to go get their `EndPlay`, with `self` still there.
    fn end_destroyed(&mut self) {
        let going: Vec<ActorId> = self.bridge.with_world(|w| {
            let going = w.actors.iter().filter(|a| a.pending_destroy);
            going.filter(|a| a.components.iter().any(|c| matches!(c.kind, ComponentKind::LuaScript(_)))).map(|a| a.id).collect()
        });
        if going.is_empty() {
            return;
        }
        let gone = |world: &mut World, gone: bool| {
            for actor in world.actors.iter_mut().filter(|a| going.contains(&a.id)) {
                actor.pending_destroy = gone;
            }
        };
        self.bridge.with_world(|w| gone(w, false));
        for key in going.iter().flat_map(|id| self.scripts_of(*id)).collect::<Vec<_>>() {
            self.call(key, "EndPlay", ());
            self.scripts.remove(&key);
            self.bridge.with_state(|st| st.events.forget(key));
        }
        self.bridge.with_world(|w| gone(w, true));
    }

    pub fn call_end_play_all(&mut self, world: &mut World, log: &mut EngineLog) {
        if self.scripts.is_empty() {
            return;
        }
        let swap = |bridge: &HostBridge, world: &mut World, log: &mut EngineLog| {
            bridge.with_state(|st| {
                std::mem::swap(&mut st.world, world);
                std::mem::swap(&mut st.log, log);
            });
        };
        swap(&self.bridge, world, log);
        for key in self.scripts.keys().copied().collect::<Vec<_>>() {
            self.call(key, "EndPlay", ());
        }
        self.bridge.with_state(|st| st.events.current = None);
        swap(&self.bridge, world, log);
    }

    fn compile_script_env(&self, label: &str, source: &str) -> mlua::Result<Table> {
        let env = self.lua.create_table()?;
        let meta = self.lua.create_table()?;
        let sandbox = self
            .lua
            .app_data_ref::<Table>()
            .map(|t| t.clone())
            .unwrap_or_else(|| self.lua.globals());
        meta.set("__index", sandbox)?;
        env.set_metatable(Some(meta))?;

        fuel::refill(&self.lua);
        let ran = self.lua.load(source).set_name(label).set_environment(env.clone()).exec();
        fuel::accounted(&self.lua, ran)?;

        Ok(env)
    }

    fn push_error(&self, message: &str) {
        self.bridge.with_state(|st| st.log.error("Lua", message));
    }
}

/// The file of a script (relative to the project folder), which wins over the text in the actor.
/// It is looked at again a few times a second, for whoever is just changing it; those of a
/// packed game stay as they are.
fn script_file(
    files: &mut HashMap<String, (web_time::Instant, Option<Arc<str>>)>,
    path: &str,
    project_root: Option<&std::path::Path>,
    now: web_time::Instant,
) -> Option<Arc<str>> {
    const AGAIN: std::time::Duration = std::time::Duration::from_millis(250);
    if path.is_empty() {
        return None;
    }
    if let Some((read, text)) = files.get(path) {
        if ad_core::files::packed() || now.duration_since(*read) < AGAIN {
            return text.clone();
        }
    }
    let full = project_root.map(|root| root.join(path.trim_start_matches(['/', '\\'])));
    let text: Option<Arc<str>> = full
        .and_then(|full| ad_core::files::read_to_string(&full).ok())
        .or_else(|| ad_core::files::read_to_string(path.as_ref()).ok())
        .map(Arc::from);
    files.insert(path.to_string(), (now, text.clone()));
    text
}

fn sandbox_table(lua: &Lua) -> anyhow::Result<Table> {
    let sandbox = lua.create_table()?;
    let globals = lua.globals();
    for name in [
        "Engine",
        "World",
        "Net",
        "Input",
        "Shared",
        "Save",
        "print",
        "assert",
        "error",
        "ipairs",
        "pairs",
        "next",
        "tostring",
        "tonumber",
        "type",
        "select",
        "pcall",
        "xpcall",
        "unpack",
        "table",
        "string",
        "math",
        "utf8",
        "rawequal",
        "rawget",
        "rawset",
        "rawlen",
        "setmetatable",
        "getmetatable",
        "coroutine",
    ] {
        if let Ok(value) = globals.get::<mlua::Value>(name) {
            sandbox.set(name, value)?;
        }
    }
    Ok(sandbox)
}

fn script_error(actor: &str, stage: &str, err: &mlua::Error) -> String {
    let text = err.to_string();
    let line = text
        .split(':')
        .nth(1)
        .and_then(|part| part.trim().parse::<u32>().ok())
        .map(|n| format!(" line {n}"))
        .unwrap_or_default();
    format!("[{actor}] {stage}{line}: {text} (this script is stopped until it is reloaded)")
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_world::{Actor, LuaScriptComponent};

    #[test]
    fn scripts_can_read_fps_and_change_quality() {
        let mut world = World::new("Gfx");
        let mut actor = Actor::new("Probe", "AActor");
        actor.add_component(
            "Script",
            ComponentKind::LuaScript(LuaScriptComponent {
                source: r#"function BeginPlay(self)
                    Engine.set_quality("low")
                    Engine.set_exposure(1.5)
                    Engine.log(tostring(Engine.graphics().bloom) .. " " .. Engine.fps())
                end"#
                    .into(),
                ..Default::default()
            }),
        );
        world.spawn_actor(actor);
        let mut log = EngineLog::default();
        let mut lua = LuaRuntime::new().unwrap();
        lua.set_frame_stats(72.0, 13.8);
        lua.step_world(&mut world, &InputState::default(), &mut log, 0.1);
        assert!(!world.environment.post_process.bloom_enabled);
        assert!((world.environment.post_process.exposure_ev - 1.5).abs() < 1e-5);
        assert!(
            log.entries.iter().any(|e| e.message.contains("false 72")),
            "{:?}",
            log.entries.iter().map(|e| &e.message).collect::<Vec<_>>()
        );
    }

    #[test]
    fn scripts_cannot_open_files_or_run_os_commands() {
        let mut world = World::new("Sandbox");
        let mut actor = Actor::new("Probe", "AActor");
        actor.add_component(
            "Script",
            ComponentKind::LuaScript(LuaScriptComponent {
                source: r#"function BeginPlay(self)
                    assert(io == nil)
                    assert(os == nil)
                    assert(debug == nil)
                    Engine.log("sandboxed")
                end"#
                    .into(),
                ..Default::default()
            }),
        );
        world.spawn_actor(actor);
        let mut log = EngineLog::default();
        let mut lua = LuaRuntime::new().unwrap();
        lua.step_world(&mut world, &InputState::default(), &mut log, 0.1);
        assert!(
            log.entries.iter().any(|e| e.message.contains("sandboxed")),
            "{:?}",
            log.entries.iter().map(|e| &e.message).collect::<Vec<_>>()
        );
    }

    #[test]
    fn scripts_can_read_a_light_and_colour_a_named_mesh() {
        let mut world = World::new("Lamp");
        let mut actor = Actor::new("Lamp", "AActor");
        for name in ["Shade", "Bulb"] {
            actor.add_component(name, ComponentKind::StaticMesh(Default::default()));
        }
        actor.add_component("Light", ComponentKind::SpotLight(Default::default()));
        actor.add_component(
            "Script",
            ComponentKind::LuaScript(LuaScriptComponent {
                source: r#"function Tick(self, dt)
                    self:set_light(1, 1, 1, 7.0, "Light")
                    assert(self:get_light("Light") == 7.0 and self:get_light("Other") == nil)
                    self:set_emissive(1, 0, 0, self:get_light(), "Bulb")
                end"#
                    .into(),
                ..Default::default()
            }),
        );
        let id = world.spawn_actor(actor);
        let mut log = EngineLog::default();
        let mut lua = LuaRuntime::new().unwrap();
        lua.step_world(&mut world, &InputState::default(), &mut log, 0.1);
        let glow: Vec<f32> = world
            .find_actor(id)
            .unwrap()
            .components
            .iter()
            .filter_map(|c| match &c.kind {
                ComponentKind::StaticMesh(m) => Some(m.material.emissive_strength),
                _ => None,
            })
            .collect();
        assert!(
            log.entries
                .iter()
                .all(|e| e.level == ad_core::LogLevel::Info),
            "{:?}",
            log.entries
        );
        assert_eq!(glow, [0.0, 7.0]);
    }

    #[test]
    fn animator_clock_advances_and_restarts_on_new_clip() {
        let mut world = World::new("AnimTest");
        let mut actor = Actor::new("Robot", "AActor");
        actor.add_component("Animator", ComponentKind::Animator(Default::default()));
        actor.add_component(
            "Script",
            ComponentKind::LuaScript(LuaScriptComponent {
                enabled: true,
                script_path: String::new(),
                source: "local n = 0 function Tick(self, dt) n = n + 1 \
                         if n == 3 then self:play_animation(2, false) end end"
                    .to_string(),
            }),
        );
        let id = world.spawn_actor(actor);
        let clock = |w: &World| match &w.find_actor(id).unwrap().components[0].kind {
            ComponentKind::Animator(a) => (a.clip_index, a.time),
            _ => unreachable!(),
        };
        let mut runtime = LuaRuntime::new().unwrap();
        let (input, mut log) = (InputState::default(), EngineLog::default());
        for _ in 0..2 {
            runtime.step_world(&mut world, &input, &mut log, 0.5);
        }
        assert_eq!(clock(&world), (0, 1.0));
        runtime.step_world(&mut world, &input, &mut log, 0.5);
        assert_eq!(clock(&world), (2, 0.0));
        runtime.step_world(&mut world, &input, &mut log, 0.5);
        assert_eq!(clock(&world), (2, 0.5));
    }

    #[test]
    fn scripts_see_all_players_but_run_only_where_they_belong() {
        let script = |source: &str| {
            ComponentKind::LuaScript(LuaScriptComponent {
                enabled: true,
                script_path: String::new(),
                source: source.to_string(),
            })
        };
        let mut world = World::new("PlayersTest");
        for name in ["Player", "Player_2", "Player_3"] {
            let id = world.spawn_player_actor(name, Vec3::ZERO);
            let own = script("function Tick(self) Engine.hud('own ' .. self:get_name()) end");
            world
                .find_actor_mut(id)
                .unwrap()
                .add_component("Script", own);
        }
        let mut referee = Actor::new("Referee", "AActor");
        referee.add_component(
            "Script",
            script(
                "function Tick(self)
                    local names = {}
                    for i, p in ipairs(World.players()) do names[i] = p:get_name() end
                    Engine.hud(table.concat(names, ','))
                    World.players()[2]:hud('only you')
                end",
            ),
        );
        world.spawn_actor(referee);
        world.seat_players(0, &[0, 1], true);

        let mut runtime = LuaRuntime::new().unwrap();
        let mut log = EngineLog::default();
        runtime.step_world(&mut world, &InputState::default(), &mut log, 0.1);
        assert_eq!(runtime.hud_lines(&world), ["own Player", "Player,Player_2"]);
        let second = world.find_actor_by_name("Player_2").unwrap().id;
        let for_second: Vec<_> = runtime
            .hud()
            .into_iter()
            .filter(|l| l.is_for(second))
            .collect();
        assert_eq!(for_second.len(), 2);
        assert_eq!(for_second[1].text, "only you");
        assert!(log.entries.is_empty(), "{:?}", log.entries);
    }

    #[test]
    fn scripts_pick_sounds_by_name() {
        let mut world = World::new("SoundTest");
        let mut robot = Actor::new("Robot", "AActor");
        for name in ["wheels", "scream"] {
            robot.add_component(name, ComponentKind::AudioSource(Default::default()));
        }
        robot.add_component(
            "Script",
            ComponentKind::LuaScript(LuaScriptComponent {
                enabled: true,
                script_path: String::new(),
                source: "function Tick(self, dt)
                    self:stop_sound()
                    self:play_sound('scream', 0.5)
                    self:set_sound_pitch('wheels', 0.8)
                end"
                .to_string(),
            }),
        );
        let id = world.spawn_actor(robot);
        let mut runtime = LuaRuntime::new().unwrap();
        runtime.step_world(
            &mut world,
            &InputState::default(),
            &mut EngineLog::default(),
            0.1,
        );
        let state: Vec<_> = world.find_actor(id).unwrap().components[..2]
            .iter()
            .map(|c| match &c.kind {
                ComponentKind::AudioSource(s) => {
                    (s.pending_play, s.pending_stop, s.pending_fade, s.pitch)
                }
                _ => unreachable!(),
            })
            .collect();
        assert_eq!(state, [(false, true, 0.0, 0.8), (true, false, 0.5, 1.0)]);
    }

    #[test]
    fn scripts_can_find_a_way_and_change_tempo() {
        let mut world = World::new("WayTest");
        let mut floor =
            Actor::new("Floor", "AActor").with_transform(ad_core::Transform::from_pos_rot_scale(
                Vec3::new(0.0, -0.5, 0.0),
                Vec3::ZERO,
                Vec3::new(10.0, 1.0, 10.0),
            ));
        floor.add_component(
            "Body",
            ComponentKind::RigidBody(ad_world::RigidBodyComponent {
                mode: ad_world::RigidBodyMode::Fixed,
                ..Default::default()
            }),
        );
        world.spawn_actor(floor);
        let mut robot = Actor::new("Robot", "AActor");
        robot.add_component("Animator", ComponentKind::Animator(Default::default()));
        robot.add_component(
            "Script",
            ComponentKind::LuaScript(LuaScriptComponent {
                enabled: true,
                script_path: String::new(),
                source: "function Tick(self, dt)
                    local way = World.find_path(0, 0, 0, 3, 0, 4, 0.3, 1.8)
                    Engine.log(string.format('%d %.1f %.1f', #way, way[1].x, way[1].z))
                    Engine.log(tostring(World.find_path(0, 0, 0, 90, 0, 0, 0.3, 1.8)))
                    self:set_animation_speed(2.5)
                end"
                .to_string(),
            }),
        );
        let id = world.spawn_actor(robot);
        let mut runtime = LuaRuntime::new().unwrap();
        let mut log = EngineLog::default();
        runtime.step_world(&mut world, &InputState::default(), &mut log, 0.1);
        let lines: Vec<&str> = log.entries.iter().map(|e| e.message.as_str()).collect();
        assert_eq!(lines, ["1 3.0 4.0", "nil"]);
        let ComponentKind::Animator(anim) = &world.find_actor(id).unwrap().components[0].kind
        else {
            unreachable!()
        };
        assert_eq!(anim.speed, 2.5);
    }

    #[test]
    fn set_light_controls_the_first_or_the_named_light() {
        let mut world = World::new("SpotTest");
        let mut actor = Actor::new("Lamp", "ASpotLight");
        actor.add_component("Beam", ComponentKind::SpotLight(Default::default()));
        actor.add_component("Glow", ComponentKind::PointLight(Default::default()));
        actor.add_component(
            "Script",
            ComponentKind::LuaScript(LuaScriptComponent {
                enabled: true,
                script_path: String::new(),
                source: "function Tick(self, dt) self:set_light(1, 0.5, 0.25, 7) \
                         self:set_light(0, 1, 0, 2, 'Glow') end"
                    .to_string(),
            }),
        );
        let id = world.spawn_actor(actor);
        let mut runtime = LuaRuntime::new().unwrap();
        runtime.step_world(
            &mut world,
            &InputState::default(),
            &mut EngineLog::default(),
            0.1,
        );
        let lamp = world.find_actor(id).unwrap();
        let ComponentKind::SpotLight(beam) = &lamp.components[0].kind else {
            unreachable!()
        };
        let ComponentKind::PointLight(glow) = &lamp.components[1].kind else {
            unreachable!()
        };
        assert_eq!(
            (beam.intensity, beam.color),
            (7.0, Color::rgb(1.0, 0.5, 0.25))
        );
        assert_eq!(
            (glow.intensity, glow.color),
            (2.0, Color::rgb(0.0, 1.0, 0.0))
        );
    }

    #[test]
    fn script_file_wins_and_can_write_hud() {
        let path = std::env::temp_dir().join(format!("ad_lua_{}.lua", std::process::id()));
        std::fs::write(&path, "function Tick(self, dt) Engine.hud('from file') end").unwrap();
        let mut world = World::new("HudTest");
        let mut actor = Actor::new("Hud", "AActor");
        actor.add_component(
            "Script",
            ComponentKind::LuaScript(LuaScriptComponent {
                enabled: true,
                script_path: path.display().to_string(),
                source: "function Tick(self, dt) Engine.hud('inline') end".to_string(),
            }),
        );
        world.spawn_actor(actor);
        let mut runtime = LuaRuntime::new().unwrap();
        let mut log = EngineLog::default();
        runtime.step_world(&mut world, &InputState::default(), &mut log, 0.1);
        runtime.step_world(&mut world, &InputState::default(), &mut log, 0.1);
        assert_eq!(runtime.hud_lines(&world), vec!["from file".to_string()]);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn lua_scripts_run_isolated_begin_play_tick_and_spawn() {
        let mut world = World::new("LuaTestWorld");
        let mut a1 = Actor::new("MoverA", "AActor");
        a1.add_component(
            "Script",
            ComponentKind::LuaScript(LuaScriptComponent {
                enabled: true,
                script_path: String::new(),
                source: r#"
                    local count = 0
                    function BeginPlay(self)
                        self:set_position(10, 0, 0)
                        World.spawn_cube("SpawnedByLua", 0, 2, 0)
                    end
                    function Tick(self, dt)
                        count = count + 1
                        self:translate(dt * 2.0, 0, 0)
                        Engine.log("count=" .. count)
                    end
                    function EndPlay(self)
                        Engine.log("bye")
                    end
                "#
                .to_string(),
            }),
        );
        let a1_id = world.spawn_actor(a1);

        let mut runtime = LuaRuntime::new().unwrap();
        let input = InputState::default();
        let mut log = EngineLog::default();

        runtime.step_world(&mut world, &input, &mut log, 0.5);
        let mover = world.find_actor(a1_id).unwrap();
        assert!((mover.root_transform.position.x - 11.0).abs() < 1e-4);
        assert!(world.find_actor_by_name("SpawnedByLua").is_some());
        assert!(log.entries.iter().any(|e| e.message == "count=1"));

        runtime.reset(&mut world, &mut log);
        assert!(log.entries.iter().any(|e| e.message == "bye"));
    }

    fn actor_with(name: &str, source: &str) -> Actor {
        let mut actor = Actor::new(name, "AActor");
        actor.add_component(
            "Script",
            ComponentKind::LuaScript(LuaScriptComponent {
                source: source.into(),
                ..Default::default()
            }),
        );
        actor
    }

    #[test]
    fn a_long_loop_and_a_coroutine_still_finish() {
        let mut world = World::new("FuelOk");
        world.spawn_actor(actor_with(
            "Loop",
            r#"function Tick(self)
                local n = 0
                for i = 1, 200000 do n = n + 1 end
                Engine.log(tostring(n))
            end"#,
        ));
        world.spawn_actor(actor_with(
            "Wrap",
            r#"function Tick(self)
                local co = coroutine.wrap(function()
                    coroutine.yield("y")
                    return "z"
                end)
                Engine.log(co() .. co())
            end"#,
        ));
        let mut runtime = LuaRuntime::new().unwrap();
        let mut log = EngineLog::default();
        runtime.step_world(&mut world, &InputState::default(), &mut log, 0.1);
        let messages: Vec<_> = log.entries.iter().map(|e| e.message.as_str()).collect();
        assert!(messages.contains(&"200000"), "{messages:?}");
        assert!(messages.contains(&"yz"), "{messages:?}");
    }

    #[test]
    fn a_script_that_never_returns_is_stopped() {
        let mut world = World::new("FuelStop");
        world.spawn_actor(actor_with("Loop", "function Tick(self) while true do end end"));
        world.spawn_actor(actor_with(
            "Caught",
            "function Tick(self) pcall(function() while true do end end) end",
        ));
        world.spawn_actor(actor_with(
            "Thread",
            "function Tick(self) pcall(function() coroutine.wrap(function() while true do end end)() end) end",
        ));
        world.spawn_actor(actor_with("Fine", "function Tick(self) Engine.log('alive') end"));
        let mut runtime = LuaRuntime::new().unwrap();
        let mut log = EngineLog::default();
        let input = InputState::default();
        runtime.step_world(&mut world, &input, &mut log, 0.1);
        let stopped = log.entries.iter().filter(|e| e.message.contains("ran for too long")).count();
        assert_eq!(stopped, 3, "{:?}", log.entries.iter().map(|e| &e.message).collect::<Vec<_>>());
        assert!(log.entries.iter().any(|e| e.message.contains("alive")));
        let marks = log.entries.len();
        let started = std::time::Instant::now();
        runtime.step_world(&mut world, &input, &mut log, 0.1);
        assert!(started.elapsed() < std::time::Duration::from_millis(100), "{:?}", started.elapsed());
        let again: Vec<_> = log.entries[marks..].iter().map(|e| e.message.as_str()).collect();
        assert_eq!(again, ["alive"]);
    }
}
