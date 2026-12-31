// A released game opens no black console window next to its own.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() -> anyhow::Result<()> {
    ad_editor::desktop_main()
}
