//! Timers, smooth movement, messages and the functions that the engine calls.

use ad_core::{EngineLog, InputState, LogLevel, Transform, Vec3};
use ad_lua::LuaRuntime;
use ad_world::{Actor, ActorId, ComponentKind, LuaScriptComponent, RigidBodyComponent, RigidBodyMode, World};

const DT: f32 = 1.0 / 60.0;

struct Stage {
    world: World,
    lua: LuaRuntime,
    log: EngineLog,
    input: InputState,
}

impl Stage {
    fn new() -> Self {
        let world = World::new("Stage");
        Self { world, lua: LuaRuntime::new().unwrap(), log: EngineLog::default(), input: InputState::default() }
    }

    fn body(&mut self, name: &str, at: Vec3, half_extents: Vec3, mode: RigidBodyMode, is_trigger: bool, source: &str) -> ActorId {
        let mut actor = Actor::new(name, "AActor").with_transform(Transform::from_position(at));
        let body = RigidBodyComponent { mode, half_extents, is_trigger, ..Default::default() };
        actor.add_component("Body", ComponentKind::RigidBody(body));
        actor.add_component("Script", script(source));
        self.world.spawn_actor(actor)
    }

    fn script(&mut self, name: &str, source: &str) -> ActorId {
        let mut actor = Actor::new(name, "AActor");
        actor.add_component("Script", script(source));
        self.world.spawn_actor(actor)
    }

    fn run(&mut self, seconds: f32) {
        for _ in 0..(seconds / DT).round() as u32 {
            self.lua.step_world(&mut self.world, &self.input, &mut self.log, DT);
        }
    }

    /// What the scripts said since the last time.
    fn said(&mut self) -> Vec<String> {
        self.log.entries.drain(..).map(|entry| entry.message).collect()
    }

    fn mistakes(&self) -> Vec<&str> {
        self.log.entries.iter().filter(|e| e.level == LogLevel::Error).map(|e| e.message.as_str()).collect()
    }

    fn place(&self, id: ActorId) -> Vec3 {
        self.world.find_actor(id).unwrap().root_transform.position
    }
}

fn script(source: &str) -> ComponentKind {
    ComponentKind::LuaScript(LuaScriptComponent { source: source.into(), ..Default::default() })
}

#[test]
fn timers_run_once_or_again_and_end_with_their_script() {
    let mut stage = Stage::new();
    let id = stage.script(
        "Clock",
        r#"function BeginPlay(self)
            Engine.after(0.5, function(me) print("once " .. me:get_name()) end)
            local beat = Engine.every(0.2, function() print("beat") end)
            Engine.after(0.9, function() Engine.cancel(beat) end)
            Engine.after(1.5, function() print("late") end)
            Engine.cancel(nil)
        end"#,
    );
    stage.run(0.45);
    assert_eq!(stage.said(), ["beat", "beat"]);
    stage.run(0.95);
    assert_eq!(stage.said(), ["once Clock", "beat", "beat"]);
    stage.world.mark_destroy(id);
    stage.run(1.0);
    assert_eq!(stage.said(), [""; 0]);
}

#[test]
fn a_mistake_in_a_timer_stops_the_script_and_is_said_once() {
    let mut stage = Stage::new();
    stage.script("Bad", "function BeginPlay(self) Engine.every(0.1, function() nothing.at_all = 1 end) end");
    stage.script("Worse", "function BeginPlay(");
    stage.run(1.0);
    assert_eq!(stage.mistakes().len(), 2, "{:?}", stage.mistakes());
    assert!(stage.mistakes().iter().any(|m| m.contains("[Bad] a timer")), "{:?}", stage.mistakes());
}

#[test]
fn things_move_turn_and_grow_smoothly() {
    let mut stage = Stage::new();
    let id = stage.script(
        "Lift",
        r#"function BeginPlay(self)
            self:set_rotation_deg(0, 350, 0)
            self:move_to(0, 4, 0, 1, "linear", function(me) print("there " .. tostring(me:is_moving())) end)
            self:turn_to(0, 10, 0, 1)
            self:scale_to(2, 2, 2, 0.5, "bounce")
        end"#,
    );
    stage.run(0.5 + DT);
    assert!((stage.place(id).y - 2.0).abs() < 0.1, "{}", stage.place(id));
    let turned = stage.world.find_actor(id).unwrap().root_transform.rotation_deg.y;
    assert!((turned - 360.0).abs() < 1.0, "the short way, not {turned}");
    stage.run(0.6);
    let end = stage.world.find_actor(id).unwrap().root_transform;
    assert_eq!((end.position.y, end.rotation_deg.y, end.scale), (4.0, 370.0, Vec3::splat(2.0)));
    assert_eq!(stage.said(), ["there false"]);

    // Every way there ends where it should, and none leaps.
    for how in ["linear", "smooth", "in", "out", "back", "bounce", "elastic"] {
        let mut stage = Stage::new();
        let id = stage.script("It", &format!("function BeginPlay(self) self:move_to(1, 0, 0, 1, '{how}') end"));
        let mut before = 0.0;
        for _ in 0..61 {
            stage.run(DT);
            let now = stage.place(id).x;
            assert!((now - before).abs() < 0.3 && (-0.5..1.5).contains(&now), "{how}: {before} to {now}");
            before = now;
        }
        assert_eq!(before, 1.0, "{how}");
    }
}

#[test]
fn zones_and_visitors_hear_of_each_other() {
    let mut stage = Stage::new();
    let both = r#"
        function OnEnter(self, who) print(self:get_name() .. " + " .. who:get_name()) end
        function OnExit(self, who) print(self:get_name() .. " - " .. tostring(who:exists())) end"#;
    stage.body("Zone", Vec3::ZERO, Vec3::splat(1.0), RigidBodyMode::Fixed, true, both);
    let box_ = stage.body("Box", Vec3::new(5.0, 0.0, 0.0), Vec3::splat(0.2), RigidBodyMode::Kinematic, false, both);
    let rock = stage.body("Rock", Vec3::new(0.0, 4.0, 0.0), Vec3::splat(0.2), RigidBodyMode::Dynamic, false, "");
    stage.run(0.1);
    assert_eq!(stage.said(), [""; 0]);
    stage.world.find_actor_mut(box_).unwrap().root_transform.position = Vec3::ZERO;
    stage.run(0.1);
    let mut said = stage.said();
    said.sort();
    assert_eq!(said, ["Box + Zone", "Zone + Box"]);
    stage.world.mark_destroy(box_);
    stage.run(0.1);
    assert_eq!(stage.said(), ["Zone - false"]);
    stage.run(2.0);
    assert_eq!(stage.said(), ["Zone + Rock", "Zone - true"]);
    assert!(stage.place(rock).y < -1.0);
}

#[test]
fn e_uses_what_a_player_looks_at_once_per_press() {
    let mut stage = Stage::new();
    let used = "function OnUse(self, who) print(self:get_name() .. ' by ' .. who:get_name()) end";
    stage.body("Floor", Vec3::new(0.0, -0.5, 0.0), Vec3::new(20.0, 0.5, 20.0), RigidBodyMode::Fixed, false, "");
    stage.body("Door", Vec3::new(0.0, 1.5, -2.0), Vec3::new(0.5, 1.0, 0.1), RigidBodyMode::Kinematic, false, used);
    stage.body("Behind", Vec3::new(0.0, 1.5, 1.5), Vec3::new(0.5, 1.0, 0.1), RigidBodyMode::Kinematic, false, used);
    let player = stage.world.spawn_player_actor("Ola", Vec3::new(0.0, 0.91, 0.0));
    stage.run(0.2);
    for _ in 0..2 {
        stage.input.set_key("E", true);
        stage.run(0.5);
        stage.input.set_key("E", false);
        stage.run(0.1);
        assert_eq!(stage.said(), ["Door by Ola"]);
    }
    // Seen from behind, the nearest thing that can be used counts.
    let actor = stage.world.find_actor_mut(player).unwrap();
    for comp in &mut actor.components {
        if let ComponentKind::Player(role) = &mut comp.kind {
            role.third_person = true;
        }
    }
    stage.input.set_key("E", true);
    stage.run(0.2);
    assert_eq!(stage.said(), ["Behind by Ola"]);
}

#[test]
fn messages_reach_one_or_all_and_can_be_answered() {
    let mut stage = Stage::new();
    stage.script(
        "Asker",
        r#"function BeginPlay(self)
            Engine.after(0.1, function() World.find_actor("Answerer"):send("ask", { n = 20 }) end)
            Engine.after(0.3, function() World.send("all") end)
        end
        function OnMessage(self, name, value, from) print("Asker " .. name .. " " .. tostring(value) .. " " .. from:get_name()) end"#,
    );
    stage.script(
        "Answerer",
        r#"function OnMessage(self, name, value, from)
            if name == "ask" then from:send("answer", value.n + 1) else print("Answerer " .. name) end
        end"#,
    );
    // Two that never stop must not hold up the game.
    let echo = "function OnMessage(self, name, value, from) from:send(name) end";
    stage.script("Echo", &format!("{echo} function BeginPlay(self) Engine.after(1, function() self:send('x') end) end"));
    stage.run(0.2);
    assert_eq!(stage.said(), ["Asker answer 21 Answerer"]);
    stage.run(0.2);
    let said = stage.said();
    assert_eq!(&said[..2], ["Asker all nil Asker", "Answerer all"]);
    stage.run(1.0);
    assert!(stage.mistakes().is_empty(), "{:?}", stage.mistakes());
}

#[test]
fn saved_actors_can_be_spawned_with_their_scripts() {
    let folder = std::env::temp_dir().join(format!("ad_spawn_{}", std::process::id()));
    std::fs::create_dir_all(folder.join("Content")).unwrap();
    let mut coin = Actor::new("Coin", "AActor");
    coin.tags.push("coin".into());
    let source = r#"
        function BeginPlay(self) print(self:get_name() .. " begins") Engine.after(0.2, function() self:destroy() end) end
        function EndPlay(self) print("ends at " .. self:get_position()) end"#;
    coin.add_component("Script", script(source));
    std::fs::write(folder.join("Content/Coin.adactor.json"), serde_json::to_string(&coin).unwrap()).unwrap();

    let mut stage = Stage::new();
    stage.lua.set_project_root(&folder);
    stage.script(
        "Maker",
        r#"function BeginPlay(self)
            World.spawn("Content/Coin.adactor.json", 3, 0, 0)
            World.spawn("Content/Coin.adactor.json", 1, 0, 0, "Gold")
            World.spawn_cube("Cube", 2, 0, 0):add_tag("coin")
            local names = {}
            for _, c in ipairs(World.find_near(0, 0, 0, 2.5, "coin")) do names[#names + 1] = c:get_name() end
            print(#World.find_by_tag("coin") .. " " .. table.concat(names, ","))
            print(tostring(pcall(World.spawn, "Content/None.adactor.json", 0, 0, 0)):sub(1, 5))
            print(tostring(pcall(World.spawn, "../secret.adactor.json", 0, 0, 0)):sub(1, 5))
        end"#,
    );
    stage.run(DT * 2.0);
    assert_eq!(stage.said(), ["3 Gold,Cube", "false", "false", "Coin begins", "Gold begins"]);
    stage.run(0.5);
    assert_eq!(stage.said(), ["ends at 3.0", "ends at 1.0"]);
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn explosions_throw_loose_things_and_slow_motion_slows_all() {
    let mut stage = Stage::new();
    stage.body("Floor", Vec3::new(0.0, -0.5, 0.0), Vec3::new(20.0, 0.5, 20.0), RigidBodyMode::Fixed, false, "");
    let near = stage.body("Near", Vec3::new(1.0, 0.5, 0.0), Vec3::splat(0.5), RigidBodyMode::Dynamic, false, "");
    let far = stage.body("Far", Vec3::new(9.0, 0.5, 0.0), Vec3::splat(0.5), RigidBodyMode::Dynamic, false, "");
    stage.script("Bomb", "function BeginPlay(self) Engine.after(1, function() print(#World.explode(0, 0.5, 0, 5)) end) end");
    stage.run(1.5);
    assert_eq!(stage.said(), ["1"]);
    assert!(stage.place(near).x > 2.5, "{}", stage.place(near));
    assert!((stage.place(far).x - 9.0).abs() < 0.05, "{}", stage.place(far));

    let distance = |speed: f32| {
        let mut stage = Stage::new();
        stage.script("Slow", &format!("function BeginPlay(self) Engine.set_speed({speed}) end"));
        let id = stage.script("Runner", "function Tick(self, dt) self:translate(dt, 0, 0) end");
        stage.run(1.0);
        stage.place(id).x
    };
    assert!((distance(1.0) - 1.0).abs() < 0.01 && (distance(0.25) - 0.25).abs() < 0.03 && distance(0.0) < 0.02);
}

#[test]
fn the_view_shakes_and_comes_to_rest() {
    let mut stage = Stage::new();
    stage.world.spawn_player_actor("Ola", Vec3::new(0.0, 1.0, 0.0));
    stage.script("Quake", "function BeginPlay(self) World.local_player():shake(2, 0.5) end");
    let turn = |stage: &Stage| stage.world.active_camera_transform().unwrap().1;
    let still = turn(&stage);
    let mut most: f32 = 0.0;
    for _ in 0..20 {
        stage.run(DT);
        most = most.max(turn(&stage).angle_between(still).to_degrees());
    }
    assert!((0.5..4.0).contains(&most), "{most}");
    stage.run(0.3);
    assert!(turn(&stage).angle_between(still) < 1e-4);
}

#[test]
fn a_thing_looks_at_a_place() {
    let mut stage = Stage::new();
    let id = stage.script("Eye", "function BeginPlay(self) self:look_at(3, 3, 0) end");
    stage.run(DT);
    let front = stage.world.find_actor(id).unwrap().root_transform.rotation_quat() * Vec3::NEG_Z;
    assert!(front.distance(Vec3::new(3.0, 3.0, 0.0).normalize()) < 1e-4, "{front}");
}
