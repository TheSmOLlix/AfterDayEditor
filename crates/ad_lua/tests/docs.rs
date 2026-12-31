//! Keeps `docs/` true: every function of the engine is described there, nothing else is, and
//! every example runs.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use ad_core::{EngineLog, InputState, LogLevel, Transform, Vec3};
use ad_lua::screen::{GameInfo, GameScreen, ScreenInput};
use ad_lua::{LuaRuntime, NetHub};
use ad_world::{Actor, ComponentKind, LuaScriptComponent, RigidBodyComponent, RigidBodyMode, World};

const PAGES: [(&str, &str); 6] = [
    ("pierwsza-gra.md", include_str!("../../../docs/pierwsza-gra.md")),
    ("komponenty.md", include_str!("../../../docs/komponenty.md")),
    ("skrypty.md", include_str!("../../../docs/skrypty.md")),
    ("ekrany.md", include_str!("../../../docs/ekrany.md")),
    ("wieloosobowa.md", include_str!("../../../docs/wieloosobowa.md")),
    ("SILNIK.md", include_str!("../../../docs/SILNIK.md")),
];
const LEVEL_TABLES: [&str; 4] = ["Engine", "World", "Input", "Net"];
const SCREEN_TABLES: [&str; 2] = ["Screen", "Game"];

/// Runs a script of an actor for a second, in a level with a player who holds E.
fn play(source: &str) -> EngineLog {
    let mut world = World::new("Docs");
    // As in a game that runs, for whoever hosts it.
    world.save = Some(Default::default());
    let body = |mode, half_extents| {
        ComponentKind::RigidBody(RigidBodyComponent { mode, half_extents, ..Default::default() })
    };
    let mut ground = Actor::new("Ground", "AActor").with_transform(Transform::from_position(Vec3::new(0.0, -0.5, 0.0)));
    ground.add_component("Body", body(RigidBodyMode::Fixed, Vec3::new(20.0, 0.5, 20.0)));
    world.spawn_actor(ground);
    world.spawn_player_actor("Player", Vec3::new(0.0, 1.0, 6.0));
    // In front of the player's eyes, with something of everything.
    let mut actor = Actor::new("Actor", "AActor").with_transform(Transform::from_position(Vec3::new(0.0, 1.5, 4.0)));
    actor.add_component("Mesh", ComponentKind::StaticMesh(Default::default()));
    actor.add_component("Body", body(RigidBodyMode::Kinematic, Vec3::splat(0.5)));
    let script = LuaScriptComponent { source: source.into(), ..Default::default() };
    actor.add_component("Script", ComponentKind::LuaScript(script));
    world.spawn_actor(actor);

    let mut input = InputState::default();
    input.set_key("E", true);
    let mut log = EngineLog::default();
    let mut lua = LuaRuntime::new().unwrap();
    for _ in 0..60 {
        lua.step_world(&mut world, &input, &mut log, 1.0 / 60.0);
    }
    lua.reset(&mut world, &mut log);
    log
}

/// Draws a script of the game's screens in all its states, with a click and keys.
fn draw(name: &str, source: &str) -> EngineLog {
    let folder: PathBuf = std::env::temp_dir().join(format!("ad_docs_{}_{name}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("menu.lua");
    std::fs::write(&file, source).unwrap();
    let measure = |text: &str, size: f32, _: &str| text.chars().count() as f32 * size * 0.5;
    let mut screen = GameScreen::new(&file, BTreeMap::new(), Box::new(measure)).unwrap();
    screen.use_net(&NetHub::default()).unwrap();
    screen.use_eyes(LuaRuntime::new().unwrap().eyes()).unwrap();
    let mut log = EngineLog::default();
    for state in ["menu", "joining", "room", "playing"] {
        for paused in [false, true] {
            let info = GameInfo {
                state,
                paused,
                is_host: true,
                problem: Some("no_room"),
                players: vec![(0, "Ola".into()), (1, "Ania".into())],
                hud: vec!["Text".into()],
                ..Default::default()
            };
            let input = ScreenInput {
                edges: [0.0, 0.0, 1600.0, 900.0],
                mouse: [800.0, 450.0],
                mouse_down: true,
                clicked: true,
                pressed: ["ENTER", "BACKSPACE", "F1", "H"].map(String::from).to_vec(),
                typed: "k".into(),
                ..Default::default()
            };
            screen.run(input, &info, 0.1, &mut log);
        }
    }
    let _ = std::fs::remove_dir_all(folder);
    log
}

fn mistakes(log: &EngineLog) -> Vec<&str> {
    log.entries.iter().filter(|e| e.level == LogLevel::Error).map(|e| e.message.as_str()).collect()
}

fn word(text: &str) -> &str {
    let end = text.find(|c: char| !c.is_ascii_alphanumeric() && c != '_').unwrap_or(text.len());
    &text[..end]
}

/// `Table.name` everywhere on the pages.
fn described(table: &str) -> BTreeSet<String> {
    let start = format!("{table}.");
    let mut names = BTreeSet::new();
    for (_, page) in PAGES {
        for (at, _) in page.match_indices(&start) {
            let inside_a_word = page[..at].ends_with(|c: char| c.is_ascii_alphanumeric() || c == '_');
            let name = word(&page[at + start.len()..]);
            if !inside_a_word && !name.is_empty() {
                names.insert(name.to_string());
            }
        }
    }
    names
}

fn listed(log: &EngineLog) -> BTreeMap<String, BTreeSet<String>> {
    let mut found: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for entry in &log.entries {
        if let Some((table, name)) = entry.message.strip_prefix("has ").and_then(|m| m.split_once('.')) {
            found.entry(table.into()).or_default().insert(name.into());
        }
    }
    found
}

#[test]
fn every_function_is_described_and_nothing_else() {
    let list = |tables: &[&str], print: &str| -> String {
        let of = |t: &&str| format!("for name in pairs({t}) do {print}('has {t}.' .. name) end ");
        tables.iter().map(of).collect()
    };
    let level = play(&format!("function BeginPlay() {} end", list(&LEVEL_TABLES, "Engine.log")));
    let screens = draw("list", &format!("function Draw() {} end", list(&SCREEN_TABLES, "print")));
    let mut has = listed(&level);
    has.extend(listed(&screens));
    assert_eq!(has.len(), 6, "{level:?}");
    for (table, names) in has {
        let described = described(&table);
        let missing: Vec<_> = names.difference(&described).collect();
        assert!(missing.is_empty(), "not described: {table} {missing:?}");
        // Fields that are nil at the time are not in the table.
        let sometimes = ["code", "current_save", "stick", "problem"];
        let invented: Vec<_> =
            described.difference(&names).filter(|name| !sometimes.contains(&name.as_str())).collect();
        assert!(invented.is_empty(), "described, but not there: {table} {invented:?}");
    }
}

#[test]
fn every_function_of_actors_is_described_and_nothing_else() {
    let source = concat!(include_str!("../src/lib.rs"), include_str!("../src/events.rs"));
    let methods: BTreeSet<&str> = source
        .match_indices("methods.add_method(")
        .map(|(at, found)| word(source[at + found.len()..].trim_start().trim_start_matches('"')))
        .collect();
    assert!(methods.len() > 50);
    let mut described = BTreeSet::new();
    for (_, page) in PAGES {
        for (at, _) in page.match_indices(':') {
            let name = word(&page[at + 1..]);
            let called = page[at + 1 + name.len()..].starts_with(['(', '{']);
            if called && !name.is_empty() && page[..at].ends_with(|c: char| c.is_ascii_alphanumeric() || c == ']') {
                described.insert(name);
            }
        }
        // Two that are only named here.
        described.extend(["get_voice", "set_hearing"].iter().filter(|name| page.contains(*name)));
    }
    let missing: Vec<_> = methods.difference(&described).collect();
    assert!(missing.is_empty(), "not described: {missing:?}");
    let of_texts = ["upper", "sub"];
    let invented: Vec<_> = described.difference(&methods).filter(|name| !of_texts.contains(name)).collect();
    assert!(invented.is_empty(), "described, but not there: {invented:?}");
}

#[test]
fn every_example_runs() {
    let mut count = 0;
    for (page, text) in PAGES {
        for (i, example) in text.split("```lua\n").skip(1).enumerate() {
            // Nobody is called from here.
            let source = &example.split("```").next().unwrap().replace("https://example.com", "http://127.0.0.1:9");
            let log = if source.contains("function Draw(") {
                draw(&format!("{i}_{page}"), source)
            } else if source.contains("function Tick(") || source.contains("function BeginPlay(") {
                play(source)
            } else {
                // A part of a script: it has to be right Lua.
                play(&format!("local function part() {source} end"))
            };
            assert_eq!(mistakes(&log), [""; 0], "{page}, example {}:\n{source}", i + 1);
            count += 1;
        }
    }
    assert!(count > 15, "only {count} examples were found");
}

#[test]
fn the_first_game_can_be_won() {
    let page = PAGES[0].1;
    let source = page.split("```lua\n").nth(1).unwrap().split("```").next().unwrap();
    let mut world = World::new("Stars");
    let player = world.spawn_player_actor("Player", Vec3::new(0.0, 1.0, 0.0));
    let mut game = Actor::new("Gra", "AActor");
    let script = LuaScriptComponent { source: source.into(), ..Default::default() };
    game.add_component("Script", ComponentKind::LuaScript(script));
    world.spawn_actor(game);
    let mut log = EngineLog::default();
    let mut lua = LuaRuntime::new().unwrap();
    lua.step_world(&mut world, &InputState::default(), &mut log, 0.01);
    assert_eq!(lua.hud_lines(&world), ["Gwiazdki: 0 / 8"]);
    for i in 1..=8 {
        let angle = i as f32 / 8.0 * std::f32::consts::TAU;
        let there = Vec3::new(angle.cos() * 8.0, 1.0, angle.sin() * 8.0);
        world.find_actor_mut(player).unwrap().root_transform.position = there;
        lua.step_world(&mut world, &InputState::default(), &mut log, 0.01);
    }
    assert_eq!(lua.hud_lines(&world), ["Wygrana!"]);
    assert_eq!(mistakes(&log), [""; 0]);
}
