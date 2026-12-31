//! How long a step of a big scene takes, without any drawing.
//!
//!     cargo run --release -p ad_lua --example measure

use std::time::Instant;

use ad_core::{EngineLog, InputState, Transform, Vec3};
use ad_lua::LuaRuntime;
use ad_world::{Actor, ComponentKind, LuaScriptComponent, MeshShape, RigidBodyComponent, RigidBodyMode, StaticMeshComponent, World};

const SCRIPT: &str = "function Tick(self, dt)
    local x, y, z = self:get_position()
    self:set_position(x + math.sin(Engine.time()) * dt, y, z)
    self:rotate_euler_deg(0, 90 * dt, 0)
end";

fn scene(scripts: usize, fixed: usize, falling: usize) -> World {
    let mut world = World::new("Big");
    let mut add = |name: &str, i: usize, count: usize, height: f32, kinds: Vec<ComponentKind>| {
        let side = (count as f32).sqrt().ceil() as usize;
        let place = Vec3::new((i % side) as f32 * 3.0, height, (i / side) as f32 * 3.0);
        let mut actor = Actor::new(format!("{name} {i}"), "AActor").with_transform(Transform::from_pos_rot_scale(place, Vec3::ZERO, Vec3::ONE));
        actor.add_component("Mesh", ComponentKind::StaticMesh(StaticMeshComponent { shape: MeshShape::Cube, ..Default::default() }));
        for kind in kinds {
            actor.add_component("Part", kind);
        }
        world.spawn_actor(actor);
    };
    let body = |mode| ComponentKind::RigidBody(RigidBodyComponent { mode, ..Default::default() });
    for i in 0..fixed {
        add("Wall", i, fixed, 0.0, vec![body(RigidBodyMode::Fixed)]);
    }
    for i in 0..falling {
        add("Box", i, falling, 3.0, vec![body(RigidBodyMode::Dynamic)]);
    }
    // As long as the script of a real game.
    let source = format!("{SCRIPT}\n{}", "-- some more words of a longer script\n".repeat(150));
    for i in 0..scripts {
        add("Thing", i, scripts, 20.0, vec![ComponentKind::LuaScript(LuaScriptComponent { source: source.clone(), ..Default::default() })]);
    }
    world.spawn_player_actor("Player", Vec3::new(0.0, 5.0, -5.0));
    world
}

fn main() {
    for (scripts, fixed, falling) in [(0, 0, 0), (300, 0, 0), (2000, 0, 0), (0, 4000, 0), (0, 400, 400), (500, 2000, 200)] {
        let mut world = scene(scripts, fixed, falling);
        let mut lua = LuaRuntime::new().unwrap();
        let mut log = EngineLog::default();
        let input = InputState::default();
        for _ in 0..30 {
            lua.step_world(&mut world, &input, &mut log, 1.0 / 60.0);
        }
        let mut times: Vec<f64> = (0..90)
            .map(|_| {
                let start = Instant::now();
                lua.step_world(&mut world, &input, &mut log, 1.0 / 60.0);
                start.elapsed().as_secs_f64() * 1e3
            })
            .collect();
        times.sort_by(f64::total_cmp);
        let errors = log.entries.iter().filter(|e| e.level == ad_core::LogLevel::Error).count();
        println!("{scripts:5} scripts {fixed:5} fixed {falling:4} falling: {:7.2} ms (worst {:.2}), {errors} errors", times[45], times[89]);
    }
}
