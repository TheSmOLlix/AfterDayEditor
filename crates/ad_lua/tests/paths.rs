//! Scripts of a project must not reach files outside of it: a game may come from anybody, and the
//! editor keeps the GitHub sign-in on the same disk.

use std::fs;

use ad_core::{EngineLog, InputState};
use ad_lua::screen::{GameInfo, GameScreen, ScreenInput};
use ad_lua::LuaRuntime;
use ad_world::{Actor, ComponentKind, LuaScriptComponent, World};

#[test]
fn scripts_cannot_read_beside_the_project() {
    // The same places as on Linux: the project and the editor's own folder, both under home.
    let home = std::env::temp_dir().join(format!("ad_paths_{}", std::process::id()));
    let project = home.join("AfterDayEditor/Game");
    let private = home.join(".local/share/AfterDayEngine");
    fs::create_dir_all(&project).unwrap();
    fs::create_dir_all(&private).unwrap();
    fs::write(private.join("github.json"), r#"{ "token": "not-a-real-token" }"#).unwrap();
    fs::write(project.join("own.json"), r#"{ "token": "of the game" }"#).unwrap();

    let source = r#"function BeginPlay(self)
        Engine.log("own " .. Engine.read_json("own.json").token)
        Engine.log("own " .. Engine.read_json("/own.json").token)
        local stolen = Engine.read_json("../../.local/share/AfterDayEngine/github.json")
        Engine.log("stolen " .. (stolen and stolen.token or "nothing"))
    end"#;
    let mut world = World::new("Paths");
    let mut actor = Actor::new("Probe", "AActor");
    let script = LuaScriptComponent { source: source.into(), ..Default::default() };
    actor.add_component("Script", ComponentKind::LuaScript(script));
    world.spawn_actor(actor);
    let mut log = EngineLog::default();
    let mut lua = LuaRuntime::new().unwrap();
    lua.set_project_root(&project);
    lua.step_world(&mut world, &InputState::default(), &mut log, 0.1);
    fs::remove_dir_all(&home).unwrap();

    let said: Vec<&str> = log.entries.iter().map(|e| e.message.as_str()).collect();
    assert_eq!(said, ["own of the game", "own of the game", "stolen nothing"]);
}

#[test]
fn screens_cannot_read_beside_the_project() {
    let home = std::env::temp_dir().join(format!("ad_screen_paths_{}", std::process::id()));
    let project = home.join("Game");
    fs::create_dir_all(&project).unwrap();
    fs::write(home.join("private.json"), r#"{ "token": "not-a-real-token" }"#).unwrap();
    let menu = project.join("menu.lua");
    let source = r#"function Draw(dt)
        print(Screen.read_json("../private.json") == nil, Screen.exists("../private.json"),
            Screen.image_size("../private.json") == nil, pcall(Screen.require, "../private.json"))
    end"#;
    fs::write(&menu, source).unwrap();

    let mut screen = GameScreen::new(&menu, Default::default(), Box::new(|_, _, _| 0.0)).unwrap();
    let mut log = EngineLog::default();
    screen.run(ScreenInput::default(), &GameInfo::default(), 0.1, &mut log);
    fs::remove_dir_all(&home).unwrap();

    let said = &log.entries[0].message;
    assert!(said.starts_with("true  false  true  false  "), "{said}");
    assert!(said.contains("only files of the project can be required"), "{said}");
}
