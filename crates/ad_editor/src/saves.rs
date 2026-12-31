//! Games a player can go on with later: one file for each, next to the player's settings.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ad_core::{notes, EngineLog};
use ad_lua::screen::SaveInfo;
use ad_world::SharedValue;
use serde::{Deserialize, Serialize};
use web_time::{SystemTime, UNIX_EPOCH};

/// Longer texts are for the level's scripts only and are not passed to the menu.
const MENU_TEXT: usize = 200;
/// Seconds between two writes while the game runs.
const PAUSE: f64 = 2.0;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Save {
    #[serde(skip)]
    id: String,
    name: String,
    /// Seconds since 1970.
    changed: u64,
    values: BTreeMap<String, SharedValue>,
}

#[derive(Default)]
pub struct Saves {
    folder: Option<PathBuf>,
    /// The one played last comes first.
    all: Vec<Save>,
    /// What the menu knows about them.
    list: Arc<Vec<SaveInfo>>,
    playing: Option<String>,
    /// What scripts keep while no save is played. Forgotten at the end of the game.
    loose: BTreeMap<String, SharedValue>,
    unwritten: bool,
    written: f64,
}

impl Saves {
    pub fn open_folder(&mut self, folder: Option<PathBuf>, log: &mut EngineLog) {
        *self = Self {
            folder,
            ..Default::default()
        };
        let files = self.folder.iter().flat_map(|f| notes::list(f));
        for file in files.filter(|f| f.extension().is_some_and(|e| e == "json")) {
            match read(&file) {
                Ok(save) => self.all.push(save),
                // It stays on the disk: maybe somebody can repair it.
                Err(error) => log.warn("Saves", format!("{}: {error}", file.display())),
            }
        }
        self.list_again();
    }

    pub fn list(&self) -> Arc<Vec<SaveInfo>> {
        self.list.clone()
    }

    pub fn create(&mut self, id: String, name: String, log: &mut EngineLog) {
        // The id becomes a file name.
        let fits = !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric());
        if !fits || self.all.iter().any(|save| save.id == id) {
            log.error("Saves", format!("'{id}' cannot be the id of a new save"));
            return;
        }
        self.all.push(Save {
            id: id.clone(),
            name,
            changed: now(),
            values: BTreeMap::new(),
        });
        self.write(&id, log);
        self.list_again();
    }

    pub fn delete(&mut self, id: &str, log: &mut EngineLog) {
        if !self.all.iter().any(|save| save.id == id) || self.playing.as_deref() == Some(id) {
            return;
        }
        if let Some(Err(error)) = self.file(id).map(|file| notes::remove(&file)) {
            log.warn("Saves", format!("Not deleted: {error}"));
            return;
        }
        self.all.retain(|save| save.id != id);
        self.list_again();
    }

    /// From now on the level goes on with this save.
    pub fn play(&mut self, id: Option<String>) {
        self.playing = id.filter(|id| self.all.iter().any(|save| save.id == *id));
    }

    pub fn playing(&self) -> Option<&str> {
        self.playing.as_deref()
    }

    /// What the scripts of the level have kept so far.
    pub fn values(&self) -> BTreeMap<String, SharedValue> {
        let id = self.playing.as_ref();
        let save = self.all.iter().find(|save| Some(&save.id) == id);
        save.map_or(&self.loose, |save| &save.values).clone()
    }

    pub fn keep(&mut self, values: &BTreeMap<String, SharedValue>) {
        let save = self
            .all
            .iter_mut()
            .find(|save| Some(&save.id) == self.playing.as_ref());
        if let Some(save) = save {
            save.values.clone_from(values);
            save.changed = now();
            self.unwritten = true;
        } else {
            self.loose.clone_from(values);
        }
    }

    /// Call every frame. `time` is a clock in seconds.
    pub fn write_sometimes(&mut self, time: f64, log: &mut EngineLog) {
        if self.unwritten && (time - self.written).abs() >= PAUSE {
            self.written = time;
            self.write_now(log);
        }
    }

    pub fn close(&mut self, log: &mut EngineLog) {
        self.write_now(log);
        self.playing = None;
        self.loose.clear();
    }

    pub fn write_now(&mut self, log: &mut EngineLog) {
        if std::mem::take(&mut self.unwritten) {
            if let Some(id) = self.playing.clone() {
                self.write(&id, log);
            }
            self.list_again();
        }
    }

    fn write(&self, id: &str, log: &mut EngineLog) {
        let (Some(file), Some(save)) = (self.file(id), self.all.iter().find(|s| s.id == id)) else {
            return;
        };
        if let Err(error) = write(&file, save) {
            log.error("Saves", format!("Not saved: {error}"));
        }
    }

    fn file(&self, id: &str) -> Option<PathBuf> {
        Some(self.folder.as_ref()?.join(format!("{id}.json")))
    }

    fn list_again(&mut self) {
        self.all.sort_by(|a, b| (b.changed, &b.id).cmp(&(a.changed, &a.id)));
        let short = |value: &SharedValue| match value {
            SharedValue::Text(text) => text.len() <= MENU_TEXT,
            _ => true,
        };
        let info = |save: &Save| SaveInfo {
            id: save.id.clone(),
            name: save.name.clone(),
            changed: save.changed,
            values: save
                .values
                .iter()
                .filter(|(_, value)| short(value))
                .map(|(name, value)| (name.clone(), value.clone()))
                .collect(),
        };
        self.list = Arc::new(self.all.iter().map(info).collect());
    }
}

fn read(file: &Path) -> anyhow::Result<Save> {
    let mut save: Save = serde_json::from_str(&notes::read(file)?)?;
    save.id = file
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    Ok(save)
}

fn write(file: &Path, save: &Save) -> anyhow::Result<()> {
    Ok(notes::write(file, &serde_json::to_string(save)?)?)
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_are_kept_listed_and_deleted() {
        let folder = std::env::temp_dir().join(format!("ad_saves_{}", std::process::id()));
        let mut log = EngineLog::default();
        let open = |log: &mut EngineLog| {
            let mut saves = Saves::default();
            saves.open_folder(Some(folder.clone()), log);
            saves
        };
        let mut saves = open(&mut log);
        assert!(saves.list().is_empty() && saves.values().is_empty());
        saves.create("a1".into(), "Szkoła".into(), &mut log);
        saves.create("a2".into(), "Druga".into(), &mut log);
        assert_eq!((saves.list().len(), log.entries.len()), (2, 0));
        for bad in ["a1", "", "../a", "C:x"] {
            saves.create(bad.into(), "x".into(), &mut log);
        }
        assert_eq!((saves.list().len(), log.entries.len()), (2, 4));

        saves.play(Some("nothing".into()));
        assert!(saves.playing().is_none());
        saves.play(Some("a1".into()));
        assert!(saves.values().is_empty());
        let values = BTreeMap::from([
            ("day".to_string(), SharedValue::Number(3.0)),
            ("open".to_string(), SharedValue::Flag(true)),
            ("floor".to_string(), SharedValue::Text("8x255 ".repeat(200))),
        ]);
        saves.keep(&values);
        saves.delete("a1", &mut log);
        assert_eq!(saves.list().len(), 2, "the one being played stays");
        saves.close(&mut log);

        std::fs::write(folder.join("broken.json"), "{").unwrap();
        let mut saves = open(&mut log);
        assert_eq!((saves.list().len(), log.entries.len()), (2, 5));
        let first = saves.list().iter().find(|s| s.id == "a1").cloned().unwrap();
        assert_eq!(first.name, "Szkoła");
        assert_eq!(first.values.len(), 2, "the menu gets no long texts");
        saves.play(Some("a1".into()));
        assert_eq!(saves.values(), values);
        saves.close(&mut log);
        saves.keep(&values);
        assert_eq!(saves.values(), values, "levels hand it on without a save too");
        saves.close(&mut log);
        assert!(saves.values().is_empty());
        saves.delete("a1", &mut log);
        assert_eq!(open(&mut log).list().len(), 1);
        std::fs::remove_dir_all(folder).unwrap();
    }
}
