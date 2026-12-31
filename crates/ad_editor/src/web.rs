//! Starts the game on a web page, see `tools/web`. The page has fetched the game's content, one
//! packed file, and shows a canvas for the picture.

use std::path::Path;

use ad_core::files;
use wasm_bindgen::prelude::*;
use web_sys::HtmlCanvasElement;
use winit::event_loop::{ControlFlow, EventLoop};
use winit::platform::web::{EventLoopExtWebSys, WindowAttributesExtWebSys};
use winit::window::WindowAttributes;

use crate::{AppRunner, Gpu, Options};

/// The packed game stands for this folder.
const PROJECT: &str = "/game";

#[wasm_bindgen]
extern "C" {
    /// The page shows what went wrong: a tablet has no console to look into.
    #[wasm_bindgen(js_name = gameFailed)]
    fn failed(what: &str);
}

/// Called by the page. It gets the key of a locked game from the server, for players who have
/// bought it.
#[wasm_bindgen]
pub async fn play(archive: Vec<u8>, key: Option<String>) -> Result<(), JsValue> {
    let _ = console_log::init_with_level(log::Level::Info);
    std::panic::set_hook(Box::new(|panic| {
        console_error_panic_hook::hook(panic);
        failed(&panic.to_string());
    }));
    start(archive, key)
        .await
        .map_err(|error| JsValue::from_str(&format!("{error:#}")))
}

async fn start(archive: Vec<u8>, key: Option<String>) -> anyhow::Result<()> {
    let project = Path::new(PROJECT);
    let key = key.as_deref().map(files::key_from_text).transpose()?;
    files::mount_bytes(archive, project, key)?;
    let gpu = Gpu::new(Gpu::instance(), None).await?;
    let event_loop = EventLoop::new()?;
    event_loop.set_control_flow(ControlFlow::Wait);
    event_loop.spawn_app(AppRunner {
        app: None,
        gpu: Some(gpu),
        options: Options {
            project: Some(project.to_path_buf()),
            play: true,
            ..Default::default()
        },
    });
    Ok(())
}

pub fn on_page(window: WindowAttributes) -> WindowAttributes {
    let canvas = web_sys::window()
        .and_then(|window| window.document())
        .and_then(|page| page.get_element_by_id("game"))
        .and_then(|element| element.dyn_into::<HtmlCanvasElement>().ok());
    window.with_canvas(canvas)
}

/// The game is over: back to the page as it was before.
pub fn start_again() {
    if let Some(window) = web_sys::window() {
        let _ = window.location().reload();
    }
}
