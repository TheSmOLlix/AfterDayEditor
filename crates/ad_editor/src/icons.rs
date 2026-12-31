//! Icons of the engine and of projects, for windows and for the editor UI.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use image::imageops::{resize, FilterType};
use image::RgbaImage;
use winit::window::{Icon, Window};

/// A project's own icon, next to its `afterday.project` file.
const PROJECT_ICON: &str = "icon.png";

pub fn engine() -> RgbaImage {
    image::load_from_memory(include_bytes!("../../../assets/icons/engine.png"))
        .expect("the built-in icon is a valid PNG")
        .into_rgba8()
}

pub fn of_project(root: &Path) -> Option<RgbaImage> {
    let bytes = ad_core::files::read(&root.join(PROJECT_ICON)).ok()?;
    Some(image::load_from_memory(&bytes).ok()?.into_rgba8())
}

/// Sets the small icon of the title bar and the big one of the taskbar.
pub fn set_window_icon(window: &Window, image: &RgbaImage) {
    let icon = |size: u32| {
        let scaled = resize(image, size, size, FilterType::Lanczos3);
        Icon::from_rgba(scaled.into_raw(), size, size).ok()
    };
    window.set_window_icon(icon(32));
    #[cfg(windows)]
    {
        use winit::platform::windows::WindowExtWindows;
        window.set_taskbar_icon(icon(256));
    }
}

/// Icon textures for the editor UI, loaded when they are first shown.
#[derive(Default)]
pub struct IconTextures {
    engine: Option<egui::TextureHandle>,
    projects: HashMap<PathBuf, Option<egui::TextureHandle>>,
}

impl IconTextures {
    pub fn engine(&mut self, ctx: &egui::Context) -> egui::TextureId {
        self.engine
            .get_or_insert_with(|| upload(ctx, "engine_icon", &engine()))
            .id()
    }

    /// `None` if the project has no icon.
    pub fn project(&mut self, ctx: &egui::Context, root: &Path) -> Option<egui::TextureId> {
        self.projects
            .entry(root.to_path_buf())
            .or_insert_with(|| of_project(root).map(|image| upload(ctx, "project_icon", &image)))
            .as_ref()
            .map(|texture| texture.id())
    }

    /// Reads project icons again, in case they changed.
    pub fn forget_projects(&mut self) {
        self.projects.clear();
    }
}

fn upload(ctx: &egui::Context, name: &str, image: &RgbaImage) -> egui::TextureHandle {
    const SIZE: u32 = 128;
    let scaled = resize(image, SIZE, SIZE, FilterType::Lanczos3);
    let pixels = egui::ColorImage::from_rgba_unmultiplied([SIZE as usize; 2], scaled.as_raw());
    ctx.load_texture(name, pixels, egui::TextureOptions::LINEAR)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projects_can_bring_their_own_icon() {
        let root = std::env::temp_dir().join(format!("ad_icons_{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        assert!(of_project(&root).is_none());

        RgbaImage::from_pixel(64, 64, image::Rgba([10, 20, 30, 255]))
            .save(root.join(PROJECT_ICON))
            .unwrap();
        let icon = of_project(&root).unwrap();
        assert_eq!(icon.dimensions(), (64, 64));

        let ctx = egui::Context::default();
        let mut textures = IconTextures::default();
        assert!(textures.project(&ctx, &root).is_some());
        assert!(textures
            .project(&ctx, Path::new("no/such/project"))
            .is_none());
        assert_ne!(Some(textures.engine(&ctx)), textures.project(&ctx, &root));
        let _ = std::fs::remove_dir_all(root);
    }
}
