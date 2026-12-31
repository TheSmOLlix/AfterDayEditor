//! Asset pipeline for AfterDay Engine.
//!
//! * Every asset file gets a `<file>.meta` sidecar holding a stable [`AssetId`] (GUID), so
//!   references survive renames/moves as long as the `.meta` travels with the file.
//! * [`AssetRegistry`] scans a project folder and maps GUID <-> path.
//! * [`AssetLoader`] reads asset bytes on background threads (non-blocking for the editor).

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;

use ad_core::files;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub const META_EXTENSION: &str = "meta";
const META_VERSION: u32 = 1;
const SKIPPED_DIRS: &[&str] = &["target", ".git", "node_modules", "Library", "Intermediate"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct AssetId(pub Uuid);

impl AssetId {
    pub fn new() -> Self {
        Self(Uuid::new_v4())
    }
}

impl Default for AssetId {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Display for AssetId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AssetKind {
    Scene,
    Actor,
    Material,
    Texture,
    Model,
    Script,
    Shader,
    Audio,
    Other,
}

impl AssetKind {
    pub fn from_path(path: &Path) -> Self {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if name.ends_with(".adworld.json") {
            return Self::Scene;
        }
        if name.ends_with(".adactor.json") {
            return Self::Actor;
        }
        if name.ends_with(".admat.json") {
            return Self::Material;
        }
        match name.rsplit_once('.').map(|(_, e)| e) {
            Some("png" | "jpg" | "jpeg" | "tga" | "bmp" | "hdr" | "exr") => Self::Texture,
            Some("glb" | "gltf" | "obj" | "fbx") => Self::Model,
            Some("lua") => Self::Script,
            Some("wgsl") => Self::Shader,
            Some("wav" | "ogg" | "mp3" | "flac") => Self::Audio,
            _ => Self::Other,
        }
    }
}

/// Contents of a `.meta` sidecar file.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssetMeta {
    pub version: u32,
    pub guid: AssetId,
    pub kind: AssetKind,
}

#[derive(Debug, Clone)]
pub struct AssetEntry {
    pub id: AssetId,
    pub kind: AssetKind,
    /// Path relative to the registry root, using `/` separators.
    pub path: String,
}

/// Result of a scan, for logging in the editor.
#[derive(Debug, Clone, Default)]
pub struct ScanReport {
    pub total: usize,
    pub new_metas: usize,
    pub regenerated_duplicates: usize,
    pub orphan_metas: Vec<PathBuf>,
}

#[derive(Debug, Clone, Default)]
pub struct AssetRegistry {
    root: PathBuf,
    by_id: HashMap<AssetId, AssetEntry>,
    by_path: HashMap<String, AssetId>,
}

impl AssetRegistry {
    /// Scans `root` recursively, creating missing `.meta` files. Nothing is written for a packed
    /// project.
    pub fn scan(root: &Path) -> anyhow::Result<(Self, ScanReport)> {
        let mut registry = Self {
            root: root.to_path_buf(),
            ..Default::default()
        };
        let mut report = ScanReport::default();
        let mut files = Vec::new();
        match files::packed_below(root) {
            Some(packed) => files.extend(packed.into_iter().filter(|f| !is_manifest(f))),
            None => collect_files(root, &mut files)?,
        }
        let writable = !files::packed();
        files.sort();

        let mut meta_files: Vec<PathBuf> = Vec::new();
        for file in &files {
            if file.extension().is_some_and(|e| e == META_EXTENSION) {
                meta_files.push(file.clone());
            }
        }

        for file in files
            .iter()
            .filter(|f| !f.extension().is_some_and(|e| e == META_EXTENSION))
        {
            let kind = AssetKind::from_path(file);
            let meta_path = meta_path_for(file);
            let mut meta = read_meta(&meta_path);
            let mut write = false;
            match &mut meta {
                None => {
                    meta = Some(AssetMeta {
                        version: META_VERSION,
                        guid: AssetId::new(),
                        kind,
                    });
                    report.new_metas += 1;
                    write = true;
                }
                Some(m) => {
                    // Duplicate GUID (file + meta copied together): give the copy a new id.
                    if registry.by_id.contains_key(&m.guid) {
                        m.guid = AssetId::new();
                        report.regenerated_duplicates += 1;
                        write = true;
                    }
                    if m.kind != kind {
                        m.kind = kind;
                        write = true;
                    }
                }
            }
            let meta = meta.expect("meta is always set");
            if write && writable {
                fs::write(&meta_path, serde_json::to_string_pretty(&meta)?)?;
            }
            let rel = relative_path(root, file);
            registry.by_path.insert(rel.clone(), meta.guid);
            registry.by_id.insert(
                meta.guid,
                AssetEntry {
                    id: meta.guid,
                    kind,
                    path: rel,
                },
            );
        }

        for meta in meta_files {
            let asset_file = meta.with_extension("");
            if !files::is_file(&asset_file) {
                report.orphan_metas.push(meta);
            }
        }
        report.total = registry.by_id.len();
        Ok((registry, report))
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn len(&self) -> usize {
        self.by_id.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by_id.is_empty()
    }

    pub fn get(&self, id: AssetId) -> Option<&AssetEntry> {
        self.by_id.get(&id)
    }

    pub fn id_of(&self, path: &Path) -> Option<AssetId> {
        let rel = if path.is_absolute() {
            relative_path(&self.root, path)
        } else {
            path.to_string_lossy().replace('\\', "/")
        };
        self.by_path.get(&rel).copied()
    }

    /// Absolute path of an asset, if registered.
    pub fn path_of(&self, id: AssetId) -> Option<PathBuf> {
        self.by_id.get(&id).map(|e| self.root.join(&e.path))
    }

    pub fn entries(&self) -> impl Iterator<Item = &AssetEntry> {
        self.by_id.values()
    }

    pub fn of_kind(&self, kind: AssetKind) -> impl Iterator<Item = &AssetEntry> {
        self.by_id.values().filter(move |e| e.kind == kind)
    }

    /// Counts assets per kind (sorted by name for stable logging).
    pub fn kind_counts(&self) -> Vec<(AssetKind, usize)> {
        let mut map: HashMap<AssetKind, usize> = HashMap::new();
        for e in self.by_id.values() {
            *map.entry(e.kind).or_default() += 1;
        }
        let mut v: Vec<_> = map.into_iter().collect();
        v.sort_by_key(|(k, _)| format!("{k:?}"));
        v
    }

    /// Moves/renames an asset together with its `.meta`, keeping the GUID stable.
    pub fn move_asset(&mut self, id: AssetId, new_rel_path: &str) -> anyhow::Result<()> {
        let entry = self
            .by_id
            .get(&id)
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("Unknown asset {id}"))?;
        let from = self.root.join(&entry.path);
        let to = self.root.join(new_rel_path);
        anyhow::ensure!(!to.exists(), "Target already exists: {}", to.display());
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::rename(&from, &to)?;
        let from_meta = meta_path_for(&from);
        if from_meta.exists() {
            fs::rename(from_meta, meta_path_for(&to))?;
        }
        let rel = new_rel_path.replace('\\', "/");
        self.by_path.remove(&entry.path);
        self.by_path.insert(rel.clone(), id);
        if let Some(e) = self.by_id.get_mut(&id) {
            e.path = rel;
            e.kind = AssetKind::from_path(&to);
        }
        Ok(())
    }
}

fn meta_path_for(asset: &Path) -> PathBuf {
    let mut s = asset.as_os_str().to_os_string();
    s.push(".");
    s.push(META_EXTENSION);
    PathBuf::from(s)
}

fn read_meta(path: &Path) -> Option<AssetMeta> {
    serde_json::from_str(&files::read_to_string(path).ok()?).ok()
}

fn relative_path(root: &Path, file: &Path) -> String {
    file.strip_prefix(root)
        .unwrap_or(file)
        .to_string_lossy()
        .replace('\\', "/")
}

fn is_manifest(file: &Path) -> bool {
    file.file_name().is_some_and(|name| name == "afterday.project")
}

fn collect_files(dir: &Path, out: &mut Vec<PathBuf>) -> anyhow::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        if path.is_dir() {
            if SKIPPED_DIRS.contains(&name.as_str()) {
                continue;
            }
            collect_files(&path, out)?;
        } else if !is_manifest(&path) {
            out.push(path);
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Async loading
// ---------------------------------------------------------------------------------------------

#[derive(Debug)]
pub struct LoadedAsset {
    pub id: AssetId,
    pub result: Result<Vec<u8>, String>,
}

struct Job {
    id: AssetId,
    path: PathBuf,
}

/// Reads asset files on a small worker pool. Call [`AssetLoader::poll`] each frame.
pub struct AssetLoader {
    jobs: Sender<Job>,
    done: Receiver<LoadedAsset>,
}

impl AssetLoader {
    pub fn new(workers: usize) -> Self {
        let (job_tx, job_rx) = mpsc::channel::<Job>();
        let (done_tx, done_rx) = mpsc::channel::<LoadedAsset>();
        let job_rx = Arc::new(Mutex::new(job_rx));
        // A web page has no threads. What is asked for there is not read ahead.
        let workers = if cfg!(target_arch = "wasm32") { 0 } else { workers.max(1) };
        for _ in 0..workers {
            let rx = Arc::clone(&job_rx);
            let tx = done_tx.clone();
            thread::spawn(move || loop {
                let job = match rx.lock().ok().and_then(|g| g.recv().ok()) {
                    Some(job) => job,
                    None => break,
                };
                let result = files::read(&job.path).map_err(|e| format!("{}: {e}", job.path.display()));
                if tx.send(LoadedAsset { id: job.id, result }).is_err() {
                    break;
                }
            });
        }
        Self {
            jobs: job_tx,
            done: done_rx,
        }
    }

    /// Queues an asset for loading; returns false if it is not registered.
    pub fn request(&self, registry: &AssetRegistry, id: AssetId) -> bool {
        match registry.path_of(id) {
            Some(path) => self.jobs.send(Job { id, path }).is_ok(),
            None => false,
        }
    }

    /// Returns all assets finished since the last call.
    pub fn poll(&self) -> Vec<LoadedAsset> {
        self.done.try_iter().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ad_assets_{name}_{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn scan_creates_stable_guids_and_kinds() {
        let dir = temp_dir("scan");
        fs::create_dir_all(dir.join("Content")).unwrap();
        fs::write(dir.join("Content/a.png"), b"x").unwrap();
        fs::write(dir.join("Content/m.admat.json"), b"{}").unwrap();
        fs::write(dir.join("afterday.project"), b"P").unwrap();

        let (reg, report) = AssetRegistry::scan(&dir).unwrap();
        assert_eq!(report.total, 2);
        assert_eq!(report.new_metas, 2);
        let id = reg.id_of(Path::new("Content/a.png")).unwrap();
        assert_eq!(reg.get(id).unwrap().kind, AssetKind::Texture);

        let (reg2, report2) = AssetRegistry::scan(&dir).unwrap();
        assert_eq!(report2.new_metas, 0);
        assert_eq!(reg2.id_of(Path::new("Content/a.png")), Some(id));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn duplicate_guid_is_regenerated_and_move_keeps_guid() {
        let dir = temp_dir("dup");
        fs::write(dir.join("a.lua"), b"1").unwrap();
        let (mut reg, _) = AssetRegistry::scan(&dir).unwrap();
        fs::copy(dir.join("a.lua"), dir.join("b.lua")).unwrap();
        fs::copy(dir.join("a.lua.meta"), dir.join("b.lua.meta")).unwrap();
        let (reg2, report) = AssetRegistry::scan(&dir).unwrap();
        assert_eq!(report.regenerated_duplicates, 1);
        assert_eq!(reg2.len(), 2);

        let id = reg.id_of(Path::new("a.lua")).unwrap();
        reg.move_asset(id, "scripts/c.lua").unwrap();
        let (reg3, _) = AssetRegistry::scan(&dir).unwrap();
        assert_eq!(reg3.id_of(Path::new("scripts/c.lua")), Some(id));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn async_loader_reads_bytes() {
        let dir = temp_dir("load");
        fs::write(dir.join("s.wgsl"), b"hello").unwrap();
        let (reg, _) = AssetRegistry::scan(&dir).unwrap();
        let id = reg.id_of(Path::new("s.wgsl")).unwrap();
        let loader = AssetLoader::new(2);
        assert!(loader.request(&reg, id));
        let start = Instant::now();
        let mut got = Vec::new();
        while got.is_empty() && start.elapsed() < Duration::from_secs(5) {
            got = loader.poll();
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(got[0].result.as_deref().unwrap(), b"hello");
        fs::remove_dir_all(dir).unwrap();
    }
}
