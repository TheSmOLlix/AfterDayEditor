//! What the editor remembers on this device, and where projects lie on it.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const SCALES: std::ops::RangeInclusive<f32> = 0.6..=2.0;
/// How fast the editor camera can fly, set with the wheel over the viewport.
pub const CAMERA_SPEEDS: std::ops::RangeInclusive<f32> = 1.0..=8.0;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// The interface for fingers instead of the one for a mouse.
    pub touch: bool,
    /// How big that interface is.
    pub scale: f32,
    /// The editor's own keyboard on the screen.
    pub keyboard: bool,
    /// Things move, turn and grow in steps.
    pub snap: bool,
    /// One finger turns the camera around the selected thing instead of looking around.
    pub orbit: bool,
    /// The panels that were pulled out into windows.
    pub floating: std::collections::BTreeSet<String>,
    /// Of the editor camera, within `CAMERA_SPEEDS`.
    pub camera_speed: f32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            touch: cfg!(target_os = "android"),
            scale: 1.0,
            keyboard: true,
            snap: false,
            orbit: false,
            floating: Default::default(),
            camera_speed: *CAMERA_SPEEDS.end(),
        }
    }
}

/// The engine's folder for what belongs to this user of this device.
pub fn folder() -> Option<PathBuf> {
    if cfg!(target_arch = "wasm32") {
        return None;
    }
    let data = std::env::var_os("APPDATA")
        .or_else(|| std::env::var_os("XDG_DATA_HOME"))
        .map(PathBuf::from)
        .filter(|folder| folder.is_absolute())
        .or_else(|| home().map(|home| home.join(".local/share")))?;
    Some(data.join("AfterDayEngine"))
}

fn home() -> Option<PathBuf> {
    let home = std::env::var_os("USERPROFILE").filter(|_| cfg!(windows));
    home.or_else(|| std::env::var_os("HOME")).map(PathBuf::from)
}

impl Settings {
    pub fn load() -> Self {
        let read = || fs::read_to_string(folder()?.join("editor.json")).ok();
        let mut found: Self = read().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default();
        found.scale = found.scale.clamp(*SCALES.start(), *SCALES.end());
        found
    }

    pub fn save(&self) {
        let Some(folder) = folder() else { return };
        let written = fs::create_dir_all(&folder)
            .and_then(|()| fs::write(folder.join("editor.json"), serde_json::to_string_pretty(self)?));
        if let Err(error) = written {
            log::warn!("The settings were not saved: {error}");
        }
    }
}

/// Where new projects go. On a tablet it is a folder that other programs see too, as soon as the
/// editor may use the tablet's files.
pub fn projects() -> PathBuf {
    #[cfg(target_os = "android")]
    return crate::android::projects();
    #[cfg(not(target_os = "android"))]
    home().unwrap_or_default().join("AfterDayEditor")
}

/// Folders to begin with when a file is looked for.
pub fn places() -> Vec<(&'static str, PathBuf)> {
    let mut places = vec![("Projects", projects())];
    #[cfg(target_os = "android")]
    let home = Some(PathBuf::from(crate::android::SHARED));
    #[cfg(not(target_os = "android"))]
    let home = home();
    if let Some(home) = home {
        for (name, folder) in [("Downloads", "Download"), ("Downloads", "Downloads"), ("Documents", "Documents"), ("Pictures", "Pictures")] {
            places.push((name, home.join(folder)));
        }
        places.push((if cfg!(target_os = "android") { "Tablet" } else { "Home" }, home));
    }
    if cfg!(windows) {
        places.extend(["C:\\", "D:\\", "E:\\"].map(|disk| (disk, PathBuf::from(disk))));
    }
    places.retain(|(_, folder)| folder.is_dir());
    places
}

/// Android asks its user before a program sees the files of others.
pub fn may_read_files() -> bool {
    #[cfg(target_os = "android")]
    return crate::android::may_read_files();
    #[cfg(not(target_os = "android"))]
    true
}

pub fn ask_for_files() {
    #[cfg(target_os = "android")]
    crate::android::ask_for_files();
}

pub fn is_project(folder: &Path) -> bool {
    folder.join("afterday.project").is_file()
}

/// The projects in the usual folder and those opened before, without doubles.
pub fn known_projects(recent: &[PathBuf]) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = recent.iter().filter(|path| is_project(path)).cloned().collect();
    let mut others: Vec<PathBuf> = fs::read_dir(projects())
        .map(|entries| entries.filter_map(Result::ok).map(|entry| entry.path()).collect())
        .unwrap_or_default();
    others.sort();
    for path in others.into_iter().filter(|path| is_project(path)) {
        let path = path.canonicalize().unwrap_or(path);
        if !found.contains(&path) {
            found.push(path);
        }
    }
    found
}

/// A folder's name made from what somebody typed; none if nothing is left.
pub fn folder_name(typed: &str) -> Option<String> {
    let safe: String = typed
        .trim()
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '_' | '-'))
        .collect();
    let safe = safe.trim().to_string();
    (!safe.is_empty()).then_some(safe)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_folders_hold_no_signs_that_mean_something() {
        assert_eq!(folder_name("  My game 2 ").as_deref(), Some("My game 2"));
        assert_eq!(folder_name("../../Żółw").as_deref(), Some("Żółw"));
        assert_eq!(folder_name(" ./ "), None);
    }

    #[test]
    fn settings_of_an_older_editor_still_work() {
        let old: Settings = serde_json::from_str(r#"{ "scale": 1.2 }"#).unwrap();
        assert_eq!(old, Settings { scale: 1.2, ..Default::default() });
    }
}
