//! Gives the Windows executable the engine's icon and name, as shown by Explorer, the taskbar
//! and the Task Manager.

fn main() {
    // `tools/package.py` builds a game's own program with these.
    let icon = std::env::var("GAME_ICON").unwrap_or("../../assets/icons/engine.ico".into());
    let name = std::env::var("GAME_NAME").unwrap_or("AfterDay Engine".into());
    println!("cargo:rerun-if-env-changed=GAME_ICON");
    println!("cargo:rerun-if-env-changed=GAME_NAME");
    println!("cargo:rerun-if-changed={icon}");
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_none() {
        return;
    }
    let mut resource = winresource::WindowsResource::new();
    resource
        .set_icon(&icon)
        .set("ProductName", &name)
        .set("FileDescription", &name);
    // Needs the Windows SDK. The editor works without it, only with a plain icon.
    if let Err(error) = resource.compile() {
        println!("cargo:warning=The executable gets no icon: {error}");
    }
}
