//! Several computers playing the same small level over a slow, lossy pretend network.

use ad_core::{EngineLog, InputState, Transform, Vec3};
use ad_lua::LuaRuntime;
use ad_net::memory::MemoryNetwork;
use ad_net::protocol::Refusal;
use ad_net::{End, Session, Status};
use ad_world::{
    Actor, AnimatorComponent, AudioSourceComponent, ComponentKind, LuaScriptComponent,
    PaintLayerComponent, RigidBodyComponent, RigidBodyMode, SharedValue, World,
};

const DT: f32 = 1.0 / 60.0;

fn script(source: &str) -> ComponentKind {
    ComponentKind::LuaScript(LuaScriptComponent {
        enabled: true,
        script_path: String::new(),
        source: source.to_string(),
    })
}

/// A floor, places for three players and a robot that drives in circles on the host.
fn level(robot: &str) -> World {
    let mut world = World::new("NetTest");
    let mut floor = Actor::new("Floor", "AActor").with_transform(Transform::from_pos_rot_scale(
        Vec3::new(0.0, -0.5, 0.0),
        Vec3::ZERO,
        Vec3::new(60.0, 1.0, 60.0),
    ));
    floor.add_component(
        "Body",
        ComponentKind::RigidBody(RigidBodyComponent {
            mode: RigidBodyMode::Fixed,
            ..Default::default()
        }),
    );
    world.spawn_actor(floor);
    for (i, name) in ["Player", "Player_2", "Player_3"].into_iter().enumerate() {
        world.spawn_player_actor(name, Vec3::new(i as f32 * 3.0, 0.95, 8.0));
    }
    let mut actor = Actor::new("Robot", "AActor");
    actor.add_component(
        "Animator",
        ComponentKind::Animator(AnimatorComponent::default()),
    );
    for name in ["hum", "siren"] {
        actor.add_component(
            name,
            ComponentKind::AudioSource(AudioSourceComponent {
                play_on_start: false,
                ..Default::default()
            }),
        );
    }
    actor.add_component("Script", script(robot));
    world.spawn_actor(actor);
    world
}

struct Computer {
    world: World,
    lua: LuaRuntime,
    input: InputState,
    log: EngineLog,
    session: Session,
    /// Sounds started so far.
    heard: Vec<String>,
}

impl Computer {
    fn new(level: &World, session: Session) -> Self {
        let mut world = level.clone();
        world.is_playing = true;
        world.seat_players(0, &[0], true);
        Self {
            world,
            lua: LuaRuntime::new().unwrap(),
            input: InputState::default(),
            log: EngineLog::default(),
            session,
            heard: Vec::new(),
        }
    }

    /// One frame, the way the editor runs it.
    fn frame(&mut self, now: f64) {
        self.session.before_step(&mut self.world, now);
        if *self.session.status() == Status::Playing {
            self.lua
                .step_world(&mut self.world, &self.input, &mut self.log, DT);
            let hud = self.lua.hud();
            self.session.after_step(&mut self.world, &hud);
        }
        for actor in &mut self.world.actors {
            for comp in &mut actor.components {
                if let ComponentKind::AudioSource(src) = &mut comp.kind {
                    if std::mem::take(&mut src.pending_play) {
                        self.heard.push(comp.name.clone());
                    }
                    src.pending_stop = false;
                }
            }
        }
    }

    fn position(&self, name: &str) -> Vec3 {
        self.world
            .find_actor_by_name(name)
            .unwrap()
            .root_transform
            .position
    }

    fn enabled(&self) -> Vec<&str> {
        self.world
            .actors
            .iter()
            .filter(|a| a.is_player() && a.enabled)
            .map(|a| a.name.as_str())
            .collect()
    }

    fn animator(&self) -> &AnimatorComponent {
        let robot = self.world.find_actor_by_name("Robot").unwrap();
        robot
            .components
            .iter()
            .find_map(|c| match &c.kind {
                ComponentKind::Animator(a) => Some(a),
                _ => None,
            })
            .unwrap()
    }
}

struct Room {
    network: MemoryNetwork,
    computers: Vec<Computer>,
    now: f64,
}

impl Room {
    fn new(level: &World, guests: usize) -> Self {
        let mut room = Self::waiting(level, guests);
        room.computers[0].session.start();
        room.play(0.5);
        room
    }

    /// 60 ms one way, every tenth repeated packet lost. The first computer hosts.
    fn waiting(level: &World, guests: usize) -> Self {
        let network = MemoryNetwork::new(0.06, 10);
        let host = Session::host(Box::new(network.host()), level, "Ania");
        let mut room = Self {
            network,
            computers: vec![Computer::new(level, host)],
            now: 100.0,
        };
        for i in 0..guests {
            room.join(level, &format!("Gość {}", i + 1));
        }
        room.play(0.5);
        room
    }

    fn join(&mut self, level: &World, name: &str) {
        let session = Session::join(Box::new(self.network.join()), level, name);
        self.computers.push(Computer::new(level, session));
    }

    fn play(&mut self, seconds: f64) {
        for _ in 0..(seconds / f64::from(DT)).round() as usize {
            self.now += f64::from(DT);
            self.network.advance(f64::from(DT));
            // Clocks of different computers never agree.
            for (i, computer) in self.computers.iter_mut().enumerate() {
                computer.frame(self.now + i as f64 * 1234.5);
            }
        }
    }
}

#[test]
fn the_level_starts_for_everybody_at_once() {
    let level = level(CIRCLES);
    let mut room = Room::waiting(&level, 1);
    // Friends may take their time.
    room.play(20.0);
    room.computers[1].session.start();
    room.play(0.5);
    for computer in &room.computers {
        assert_eq!(*computer.session.status(), Status::Waiting);
        let players: Vec<_> = computer.session.players().collect();
        assert_eq!(players, [(0, "Ania"), (1, "Gość 1")]);
    }

    room.computers[0].session.start();
    room.play(0.5);
    room.join(&level, "Spóźniony");
    room.play(0.5);
    for computer in &room.computers {
        assert_eq!(*computer.session.status(), Status::Playing);
        assert_eq!(computer.enabled(), ["Player", "Player_2", "Player_3"]);
    }
}

const CIRCLES: &str = "
    local t = 0
    function Tick(self, dt)
        t = t + dt
        self:set_position(4 * math.sin(t), 0, 4 * math.cos(t))
        self:set_rotation_deg(0, math.deg(t), 0)
    end";

#[test]
fn everybody_sees_everybody_move() {
    let level = level(CIRCLES);
    let mut room = Room::new(&level, 2);
    let names = ["Player", "Player_2", "Player_3"];
    for (i, computer) in room.computers.iter().enumerate() {
        assert_eq!(*computer.session.status(), Status::Playing);
        assert_eq!(computer.enabled(), names);
        assert_eq!(computer.world.local_player().unwrap().name, names[i]);
    }

    // The last guest walks for a second, turned to the left.
    room.computers[2].input.mouse_delta.x = -400.0;
    room.play(f64::from(DT));
    room.computers[2].input.clear_frame_deltas();
    room.computers[2].input.set_key("W", true);
    room.play(1.0);
    let walking = room.computers[2].position("Player_3");
    for other in 0..2 {
        // Late by the delay, but on the way.
        let seen = room.computers[other].position("Player_3");
        assert!(seen.distance(walking) < 1.6, "{seen} is far behind {walking}");
        assert!(seen.distance(Vec3::new(6.0, 0.9, 8.0)) > 1.0, "{seen} did not move");
    }
    room.computers[2].input.set_key("W", false);
    room.play(0.6);
    let stopped = room.computers[2].position("Player_3");
    for other in 0..2 {
        let seen = room.computers[other].position("Player_3");
        assert!(seen.distance(stopped) < 0.01, "{seen} instead of {stopped}");
        let yaw = room.computers[other]
            .world
            .find_actor_by_name("Player_3")
            .unwrap()
            .root_transform
            .rotation_deg
            .y;
        assert!((yaw - 48.0).abs() < 0.5, "turned to {yaw}");
    }
}

#[test]
fn guests_follow_what_the_host_simulates_without_stutter() {
    let mut room = Room::new(&level(CIRCLES), 1);
    room.play(1.0);
    let mut last = room.computers[1].position("Robot");
    let (mut shortest, mut longest) = (f32::MAX, 0.0f32);
    for _ in 0..240 {
        room.play(f64::from(DT));
        let seen = room.computers[1].position("Robot");
        let step = seen.distance(last);
        (shortest, longest) = (shortest.min(step), longest.max(step));
        last = seen;
        // 4 m/s, shown about 0.16 to 0.2 s late.
        let late = seen.distance(room.computers[0].position("Robot"));
        assert!(late < 1.0, "{late} m behind");
    }
    // The robot moves 6.7 cm per frame. Lost packets must not turn that into jerks.
    assert!(shortest > 0.05 && longest < 0.085, "{shortest}..{longest} m per frame");
}

#[test]
fn animations_sounds_and_text_reach_the_guests() {
    let source = "
        local t = 0
        function Tick(self, dt)
            t = t + dt
            if t > 1 and t - dt <= 1 then
                self:play_animation(4, true, 1.5)
                self:play_sound('siren', 0.25)
            end
            local second = World.players()[2]
            if second then second:hud('RUN') end
            Engine.hud('bell in 5')
        end";
    let mut room = Room::new(&level(source), 1);
    room.play(2.0);
    let guest = &room.computers[1];
    assert_eq!(guest.heard, ["siren"]);
    assert_eq!(guest.session.hud(), ["RUN", "bell in 5"]);
    assert_eq!(guest.animator().clip_index, 4);
    let ahead = room.computers[0].animator().time - guest.animator().time;
    assert!((0.1..0.45).contains(&ahead), "animation {ahead} s behind");
    // The host's own screen does not show the guest's line.
    let host = &room.computers[0];
    assert_eq!(host.lua.hud_lines(&host.world), ["bell in 5"]);
}

#[test]
fn scripts_can_move_a_guest() {
    let source = "
        local done, t = false, 0
        function Tick(self, dt)
            t = t + dt
            local second = World.players()[2]
            if t > 1.5 and second and not done then
                done = true
                second:set_position(-9, 0.9, -9)
                second:set_rotation_deg(0, 90, 0)
            end
        end";
    let mut room = Room::new(&level(source), 1);
    // The guest keeps walking the whole time, so old positions are on their way.
    room.computers[1].input.set_key("S", true);
    let mut back = 0;
    let mut arrived = false;
    for _ in 0..180 {
        room.play(f64::from(DT));
        let seen = room.computers[0].position("Player_2");
        arrived |= seen.z < -5.0;
        back += usize::from(arrived && seen.z > 0.0);
    }
    assert!(arrived, "never moved");
    assert_eq!(back, 0, "jumped back to the old place");
    let guest = &room.computers[1];
    let place = guest.position("Player_2");
    // Facing 90 degrees and walking backwards leads towards +X.
    assert!(place.x > -9.0 && (place.z + 9.0).abs() < 0.2, "{place}");
}

#[test]
fn everybody_hears_the_others_but_not_themselves() {
    let mut room = Room::new(&level(CIRCLES), 2);
    let mut heard = [[0usize; 3]; 3];
    for step in 0..60u16 {
        for (i, computer) in room.computers.iter_mut().enumerate() {
            computer.session.say(step, vec![i as u8; 60]);
        }
        room.play(f64::from(DT));
        for (i, computer) in room.computers.iter_mut().enumerate() {
            for (slot, _, data) in computer.session.take_voices() {
                assert_eq!(data, vec![slot as u8; 60]);
                heard[i][slot] += 1;
            }
        }
    }
    for (i, row) in heard.iter().enumerate() {
        for (slot, count) in row.iter().enumerate() {
            // A tenth is lost on every way, and the last ones are still travelling.
            let enough = if i == slot { 0..1 } else { 40..61 };
            assert!(enough.contains(count), "{i} heard {slot} {count} times");
        }
    }
}

#[test]
fn rooms_have_limits_and_people_leave() {
    let level = level(CIRCLES);
    let mut room = Room::new(&level, 2);
    room.join(&level, "Za dużo");
    let mut other = level.clone();
    other.spawn_actor(Actor::new("Extra", "AActor"));
    room.join(&other, "Inny poziom");
    room.play(0.5);
    let refused = |r| Status::Ended(End::Refused(r));
    assert_eq!(*room.computers[3].session.status(), refused(Refusal::Full));
    assert_eq!(*room.computers[4].session.status(), refused(Refusal::OtherLevel));
    room.computers.truncate(3);

    // The first guest leaves, and somebody else gets the place.
    room.computers.remove(1);
    room.play(0.5);
    assert_eq!(room.computers[0].enabled(), ["Player", "Player_3"]);
    assert_eq!(room.computers[1].enabled(), ["Player", "Player_3"]);
    room.join(&level, "Nowy");
    room.play(0.5);
    let players: Vec<_> = room.computers[1].session.players().collect();
    assert_eq!(players, [(0, "Ania"), (1, "Nowy"), (2, "Gość 2")]);

    // Without a host there is no game.
    room.computers.remove(0);
    room.play(0.5);
    for guest in &room.computers {
        assert_eq!(*guest.session.status(), Status::Ended(End::HostLeft));
    }
}

/// The host wipes the floor under whoever holds MOUSE1 and counts what everybody holds.
const CLEANING: &str = r#"
    function Tick(self, dt)
        local holding = 0
        for _, player in ipairs(World.players()) do
            Shared["voice_" .. _] = math.floor(player:get_voice() * 10 + 0.5)
            if player:is_key_down("mouse1") then
                holding = holding + 1
                local x, _, z = player:get_position()
                World.paint(x, z, 1.0, -8.0 * dt)
            end
        end
        Shared.holding = holding
        Shared.first = World.players()[1]:get_nick()
        Shared.gone = holding == 0 and "soon" or nil
        if Shared.holding == 2 then Engine.restart_level() end
    end"#;

fn dirt(computer: &Computer) -> (f32, Vec<u8>) {
    let floor = computer.world.find_actor_by_name("Dirt").unwrap();
    let ComponentKind::PaintLayer(layer) = &floor.components[0].kind else {
        panic!("no paint");
    };
    (layer.area([-99.0; 2], [99.0; 2]), layer.runtime.paint.clone())
}

#[test]
fn guests_share_the_floor_the_values_and_a_fresh_start() {
    let mut level = level(CLEANING);
    let mut floor = Actor::new("Dirt", "AActor");
    floor.root_transform.position = Vec3::new(-20.0, 0.0, -20.0);
    floor.add_component(
        "Paint",
        ComponentKind::PaintLayer(PaintLayerComponent {
            cells_x: 80,
            cells_z: 80,
            cell: 0.5,
            start: "6400x255".into(),
            ..Default::default()
        }),
    );
    level.spawn_actor(floor);
    let mut room = Room::new(&level, 1);
    let number = |c: &Computer| c.world.shared.get("holding").cloned();
    assert_eq!(number(&room.computers[1]), Some(SharedValue::Number(0.0)));
    assert!(room.computers[1].world.shared.contains_key("gone"));
    let first = Some(SharedValue::Text("Ania".into()));
    assert_eq!(room.computers[1].world.shared.get("first").cloned(), first);

    // The host hears that the guest cleans, and the guest sees it.
    room.computers[1].input.set_key("MOUSE1", true);
    let speaker = room.computers[1].world.find_actor_by_name_mut("Player_2").unwrap();
    for comp in &mut speaker.components {
        if let ComponentKind::Player(player) = &mut comp.kind {
            player.voice = 0.8;
        }
    }
    room.play(1.0);
    let voice = room.computers[1].world.shared.get("voice_2").cloned();
    assert_eq!(voice, Some(SharedValue::Number(8.0)), "the host hears how loud the guest is");
    assert_eq!(number(&room.computers[1]), Some(SharedValue::Number(1.0)));
    assert!(!room.computers[1].world.shared.contains_key("gone"));
    room.computers[1].input.set_key("MOUSE1", false);
    room.play(0.5);
    let clean = dirt(&room.computers[0]);
    assert!(clean.0 < 1598.5, "{} m2 of dirt", clean.0);
    assert_eq!(dirt(&room.computers[1]).1, clean.1);

    // Somebody who comes later finds the floor as it is.
    room.join(&level, "Nowy");
    room.play(0.8);
    assert_eq!(dirt(&room.computers[2]).1, clean.1);

    // A script starts the level over, for everybody.
    assert!(room.computers[2].session.take_restart().is_none());
    room.computers[1].input.set_key("MOUSE1", true);
    room.computers[2].input.set_key("MOUSE1", true);
    room.play(0.5);
    assert!(std::mem::take(&mut room.computers[0].world.restart));
    for computer in &mut room.computers {
        computer.input.set_key("MOUSE1", false);
    }
    room.play(0.3);
    let host = &mut room.computers[0];
    host.session.restart("Scenes/Shop.adworld.json");
    host.world = level.clone();
    host.world.is_playing = true;
    host.session.seat(&mut host.world);
    room.play(0.3);
    for guest in &mut room.computers[1..] {
        assert_eq!(
            guest.session.take_restart().as_deref(),
            Some("Scenes/Shop.adworld.json")
        );
        guest.world = level.clone();
        guest.world.is_playing = true;
        guest.session.seat(&mut guest.world);
    }
    room.play(0.5);
    for computer in &room.computers {
        assert_eq!(dirt(computer).0, 1600.0);
        assert_eq!(computer.enabled(), ["Player", "Player_2", "Player_3"]);
        assert_eq!(number(computer), Some(SharedValue::Number(0.0)));
    }
}

#[test]
fn the_host_hears_of_every_short_tap() {
    let level = level(
        r#"
        local held, taps = false, 0
        function Tick(self, dt)
            local down = World.players()[2]:is_key_down("E")
            if down and not held then taps = taps + 1 end
            held = down
            Shared.taps = taps
        end"#,
    );
    let mut room = Room::new(&level, 1);
    // Taps at every moment between two packets, and in step with the packets that get lost.
    for i in 0..60 {
        room.computers[1].input.set_key("E", true);
        room.play(1.0 / 60.0);
        room.computers[1].input.set_key("E", false);
        room.play(f64::from(17 + i % 4) / 60.0);
    }
    room.play(0.5);
    let taps = room.computers[0].world.shared.get("taps").cloned();
    assert_eq!(taps, Some(SharedValue::Number(60.0)));
}
