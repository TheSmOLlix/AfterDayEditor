//! What is different between the project on this device and on GitHub, and how to even it out.
//!
//! The project remembers in `.adgit/link.json` where it came from and what its files were then.
//! From that it knows who changed a file: whoever has something else than was there.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, UNIX_EPOCH};

use ignore::gitignore::{Gitignore, GitignoreBuilder};
use ignore::Match;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha1::{Digest, Sha1};

use crate::api::{Client, Entry, Problem, Result, Tree, LARGEST_FILE};

/// Inside the project; never sent.
pub const FOLDER: &str = ".adgit";
pub const LINK_FILE: &str = ".adgit/link.json";
const NEVER: [&str; 5] = [FOLDER, ".git", ".adcache", ".DS_Store", "Thumbs.db"];
/// So many files are fetched at once.
const AT_ONCE: usize = 6;

/// A file as GitHub has it, and by what one sees that the one here is still the same.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Known {
    pub sha: String,
    pub mode: String,
    pub size: u64,
    pub time: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Link {
    /// Owner and name.
    pub repo: String,
    pub branch: String,
    /// The folder of the project in the repository; "" is all of it.
    pub folder: String,
    /// What was fetched last.
    pub commit: String,
    pub files: BTreeMap<String, Known>,
    /// Updates come by themselves.
    #[serde(default)]
    pub auto: bool,
    /// What `.gitignore` says in the folders around the project.
    #[serde(default)]
    pub rules: Vec<(String, String)>,
}

impl Link {
    /// Ties a project that is on this device already to a folder of a repository. Whatever is
    /// different there counts as changed here.
    pub fn to(repo: &str, branch: &str, folder: &str, tree: &Tree) -> Self {
        let mut link = Self { repo: repo.into(), branch: branch.into(), folder: folder.into(), ..Self::default() };
        link.commit.clone_from(&tree.commit);
        let known = |entry: &Entry| Known { sha: entry.sha.clone(), mode: entry.mode.clone(), ..Known::default() };
        link.files = part_of(&link, tree).iter().map(|(path, entry)| (path.clone(), known(entry))).collect();
        link
    }

    pub fn load(root: &Path) -> Option<Self> {
        serde_json::from_str(&fs::read_to_string(root.join(LINK_FILE)).ok()?).ok()
    }

    pub fn save(&self, root: &Path) -> Result<()> {
        let text = serde_json::to_string(self).map_err(|error| Problem::Other(error.to_string()))?;
        // So that git itself does not take it for a part of the project.
        write(&root.join(FOLDER).join(".gitignore"), b"*\n")?;
        write(&root.join(LINK_FILE), text.as_bytes())
    }

    /// The project stays as it is and is not tied to GitHub any more.
    pub fn forget(root: &Path) -> Result<()> {
        Ok(fs::remove_file(root.join(LINK_FILE))?)
    }

    fn in_repo(&self, path: &str) -> String {
        if self.folder.is_empty() { path.to_string() } else { format!("{}/{path}", self.folder) }
    }

    fn in_project<'a>(&self, path: &'a str) -> Option<&'a str> {
        if self.folder.is_empty() { Some(path) } else { path.strip_prefix(&self.folder)?.strip_prefix('/') }
    }
}

#[derive(Default)]
pub struct Progress {
    pub done: AtomicUsize,
    pub total: AtomicUsize,
    pub stop: AtomicBool,
}

impl Progress {
    fn check(&self) -> Result<()> {
        if self.stop.load(Ordering::Relaxed) { Err(Problem::Stopped) } else { Ok(()) }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Added,
    Changed,
    Deleted,
}

/// Something that is different here.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub path: String,
    pub kind: Kind,
    pub size: u64,
    /// It looks like a key or a password, which nobody else should get.
    pub secret: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    pub path: String,
    /// None: it is not there any more.
    pub entry: Option<Entry>,
    /// It was changed here as well.
    pub conflict: bool,
}

/// What an update will do.
#[derive(Clone, Debug, PartialEq)]
pub struct Prepared {
    pub commit: String,
    pub steps: Vec<Step>,
    files: BTreeMap<String, Entry>,
    rules: Vec<(String, String)>,
}

impl Prepared {
    pub fn conflicts(&self) -> Vec<String> {
        self.steps.iter().filter(|step| step.conflict).map(|step| step.path.clone()).collect()
    }
}

/// What becomes of files that both sides changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Keep {
    /// Nothing is touched when there are any.
    Ask,
    Mine,
    /// Mine goes to `.adgit/backup`.
    Theirs,
}

/// The name git gives to a file's content.
pub fn sha_of(bytes: &[u8]) -> String {
    let mut sum = Sha1::new();
    sum.update(format!("blob {}\0", bytes.len()));
    sum.update(bytes);
    sum.finalize().iter().map(|byte| format!("{byte:02x}")).collect()
}

/// All or nothing: a file is never left half written.
fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".adnew");
    let unfinished = path.with_file_name(name);
    fs::write(&unfinished, bytes)?;
    Ok(fs::rename(&unfinished, path)?)
}

/// Whether a path from GitHub stays inside of the project and works on every system.
fn is_safe(path: &str) -> bool {
    !path.contains(['\\', ':', '\0'])
        && path.split('/').all(|part| {
            !part.is_empty() && part != "." && part != ".." && !NEVER.iter().any(|n| part.eq_ignore_ascii_case(n))
        })
}

fn stamp(meta: &fs::Metadata) -> u64 {
    let time = meta.modified().ok().and_then(|time| time.duration_since(UNIX_EPOCH).ok());
    time.unwrap_or_default().as_nanos() as u64
}

/// What the file here is, without reading it when it looks untouched.
fn here(root: &Path, path: &str, known: Option<&Known>) -> Result<Option<String>> {
    let file = root.join(path);
    let Ok(meta) = fs::metadata(&file) else { return Ok(None) };
    if !meta.is_file() {
        return Ok(None);
    }
    if let Some(known) = known.filter(|k| k.time != 0 && k.time == stamp(&meta) && k.size == meta.len()) {
        return Ok(Some(known.sha.clone()));
    }
    Ok(Some(sha_of(&fs::read(&file)?)))
}

/// Whether somebody's work is at stake. The editor writes a `.meta` beside every new file by
/// itself, so one that GitHub does not know yet is nobody's work.
fn is_conflict(path: &str, base: Option<&String>, mine: Option<&String>, new: Option<&String>) -> bool {
    mine != base && mine != new && !(base.is_none() && path.ends_with(".meta"))
}

struct Rules(Vec<Gitignore>);

impl Rules {
    fn new(link: &Link) -> Self {
        let mut rules = Self(Vec::new());
        for (folder, text) in &link.rules {
            rules.add(folder, text);
        }
        rules
    }

    fn add(&mut self, folder: &str, text: &str) {
        let mut builder = GitignoreBuilder::new(Path::new("/").join(folder));
        for line in text.lines() {
            let _ = builder.add_line(None, line);
        }
        self.0.extend(builder.build());
    }

    fn ignores(&self, path: &str, is_dir: bool) -> bool {
        let path = Path::new("/").join(path);
        for rules in self.0.iter().rev() {
            if !path.starts_with(rules.path()) {
                continue;
            }
            match rules.matched(&path, is_dir) {
                Match::Ignore(_) => return true,
                Match::Whitelist(_) => return false,
                Match::None => {}
            }
        }
        false
    }
}

fn walk(root: &Path, folder: &str, link: &Link, rules: &mut Rules, found: &mut BTreeSet<String>) -> Result<()> {
    let own = rules.0.len();
    if let Ok(text) = fs::read_to_string(root.join(folder).join(".gitignore")) {
        rules.add(&link.in_repo(folder), &text);
    }
    for entry in fs::read_dir(root.join(folder))? {
        let entry = entry?;
        // A name that is no text cannot be sent.
        let Ok(name) = entry.file_name().into_string() else { continue };
        let path = if folder.is_empty() { name.clone() } else { format!("{folder}/{name}") };
        let kind = entry.file_type()?;
        // What the editor notes about a file goes with the file.
        let about = path.strip_suffix(".meta").unwrap_or(&path);
        let ignored = |path: &str| rules.ignores(&link.in_repo(path), kind.is_dir());
        if !is_safe(&path) || name.ends_with(".adnew") || ignored(&path) || ignored(about) {
            continue;
        }
        if kind.is_dir() {
            walk(root, &path, link, rules, found)?;
        } else if kind.is_file() {
            found.insert(path);
        }
    }
    rules.0.truncate(own);
    Ok(())
}

fn looks_secret(root: &Path, path: &str, size: u64) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
    let ends = [".pem", ".keystore", ".jks", ".p12", ".pfx", ".key", ".env"];
    if ends.iter().any(|end| name.ends_with(end)) || name.starts_with(".env.") || ["key.txt", "keys.json", "id_rsa"].contains(&name.as_str()) {
        return true;
    }
    let text = if size < 256 * 1024 { fs::read(root.join(path)).unwrap_or_default() } else { Vec::new() };
    let has = |what: &str| text.windows(what.len()).any(|part| part == what.as_bytes());
    has("PRIVATE KEY-----") || has_token(&text, b"ghp_") || has_token(&text, b"github_pat_")
}

/// A token after this beginning, not only the word.
fn has_token(text: &[u8], begin: &[u8]) -> bool {
    text.windows(begin.len() + 20)
        .any(|part| part.starts_with(begin) && part[begin.len()..].iter().all(|b| b.is_ascii_alphanumeric() || *b == b'_'))
}

/// What was changed here since the last update.
pub fn changes(root: &Path, link: &Link) -> Result<Vec<Change>> {
    let mut found = BTreeSet::new();
    walk(root, "", link, &mut Rules::new(link), &mut found)?;
    // What GitHub has counts, even if `.gitignore` names it.
    found.extend(link.files.keys().filter(|path| root.join(path).is_file()).cloned());
    let mut all = Vec::new();
    for path in &found {
        let known = link.files.get(path);
        let kind = match known {
            None => Kind::Added,
            Some(known) if here(root, path, Some(known))?.as_ref() != Some(&known.sha) => Kind::Changed,
            Some(_) => continue,
        };
        let size = fs::metadata(root.join(path)).map(|meta| meta.len()).unwrap_or(0);
        all.push(Change { secret: looks_secret(root, path, size), path: path.clone(), kind, size });
    }
    for path in link.files.keys().filter(|path| !found.contains(*path)) {
        all.push(Change { path: path.clone(), kind: Kind::Deleted, size: 0, secret: false });
    }
    all.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(all)
}

/// The files of the project in this tree, by their place in the project.
fn part_of(link: &Link, tree: &Tree) -> BTreeMap<String, Entry> {
    let own = |(path, entry): (&String, &Entry)| Some((link.in_project(path)?.to_string(), entry.clone()));
    tree.files.iter().filter_map(own).filter(|(path, _)| is_safe(path)).collect()
}

/// Whether GitHub has something new for the project.
pub fn compare(link: &Link, tree: &Tree) -> usize {
    let files = part_of(link, tree);
    let gone = link.files.keys().filter(|path| !files.contains_key(*path)).count();
    let other = |(path, entry): &(&String, &Entry)| link.files.get(*path).is_none_or(|known| known.sha != entry.sha);
    files.iter().filter(other).count() + gone
}

pub fn plan(client: &Client, root: &Path, link: &Link, tree: &Tree) -> Result<Prepared> {
    let files = part_of(link, tree);
    if link.files.contains_key("afterday.project") && !files.contains_key("afterday.project") {
        let place = if link.folder.is_empty() { &link.repo } else { &link.folder };
        return Err(Problem::Other(format!("The project is not in {place} on GitHub any more")));
    }
    let mut steps = Vec::new();
    for path in files.keys().chain(link.files.keys().filter(|path| !files.contains_key(*path))) {
        let (known, entry) = (link.files.get(path), files.get(path));
        let (base, new) = (known.map(|k| &k.sha), entry.map(|e| &e.sha));
        if base == new {
            continue;
        }
        let mine = here(root, path, known)?;
        if mine.as_ref() != new {
            let conflict = is_conflict(path, base, mine.as_ref(), new);
            steps.push(Step { path: path.clone(), entry: entry.cloned(), conflict });
        }
    }
    // Those around the project; the ones inside are among its files.
    let mut rules = Vec::new();
    let mut around: Vec<&str> = vec![""];
    around.extend(link.folder.match_indices('/').map(|(at, _)| &link.folder[..at]));
    for folder in around.into_iter().filter(|folder| *folder != link.folder) {
        let path = if folder.is_empty() { ".gitignore".to_string() } else { format!("{folder}/.gitignore") };
        if let Some(entry) = tree.files.get(&path) {
            let text = client.file(&link.repo, &tree.commit, &path, &entry.sha)?;
            rules.push((folder.to_string(), String::from_utf8_lossy(&text).into_owned()));
        }
    }
    Ok(Prepared { commit: tree.commit.clone(), steps, files, rules })
}

fn staged(root: &Path, sha: &str) -> PathBuf {
    root.join(FOLDER).join("new").join(sha)
}

/// Asks again when GitHub wants a short pause.
fn patiently<T>(progress: &Progress, mut ask: impl FnMut() -> Result<T>) -> Result<T> {
    let mut lost = 0;
    loop {
        progress.check()?;
        let wait = match ask() {
            Err(Problem::TooMuch(seconds)) if seconds <= 120 => seconds,
            Err(Problem::NoConnection(_)) if lost < 3 => {
                lost += 1;
                lost
            }
            other => return other,
        };
        for _ in 0..wait * 10 {
            progress.check()?;
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

/// Fetches what the update needs, beside the project. What came before a stop is not fetched again.
pub fn download(client: &Client, root: &Path, link: &Link, prepared: &Prepared, progress: &Progress) -> Result<()> {
    let wanted: BTreeMap<&str, &str> =
        prepared.steps.iter().filter_map(|step| Some((step.entry.as_ref()?.sha.as_str(), step.path.as_str()))).collect();
    let wanted: Vec<(&str, &str)> = wanted.into_iter().filter(|(sha, _)| !staged(root, sha).is_file()).collect();
    progress.done.store(0, Ordering::Relaxed);
    progress.total.store(wanted.len(), Ordering::Relaxed);
    let next = AtomicUsize::new(0);
    let failed = Mutex::new(None);
    std::thread::scope(|scope| {
        for _ in 0..AT_ONCE.min(wanted.len()) {
            scope.spawn(|| {
                while let Some((sha, path)) = wanted.get(next.fetch_add(1, Ordering::Relaxed)) {
                    if failed.lock().unwrap().is_some() {
                        return;
                    }
                    let path = link.in_repo(path);
                    let got = patiently(progress, || client.file(&link.repo, &prepared.commit, &path, sha));
                    if let Err(problem) = got.and_then(|bytes| write(&staged(root, sha), &bytes)) {
                        failed.lock().unwrap().get_or_insert(problem);
                        return;
                    }
                    progress.done.fetch_add(1, Ordering::Relaxed);
                }
            });
        }
    });
    failed.into_inner().unwrap().map_or(Ok(()), Err)
}

/// Puts a file aside before it is lost.
fn back_up(root: &Path, path: &str, commit: &str) -> Result<()> {
    let from = root.join(path);
    if from.is_file() {
        let name: String = commit.chars().take(10).collect();
        let mut to = root.join(FOLDER).join("backup").join(name).join(path);
        let mut number = 1;
        while to.exists() {
            number += 1;
            to = to.with_file_name(format!("{number}-{}", path.rsplit('/').next().unwrap_or(path)));
        }
        fs::create_dir_all(to.parent().unwrap_or(root))?;
        fs::rename(from, to)?;
    }
    Ok(())
}

fn known(root: &Path, path: &str, sha: &str, mode: &str) -> Known {
    let meta = fs::metadata(root.join(path)).ok();
    Known {
        sha: sha.into(),
        mode: mode.into(),
        size: meta.as_ref().map_or(0, fs::Metadata::len),
        time: meta.as_ref().map_or(0, stamp),
    }
}

/// Does what was planned; everything has to be here already. Gives the files that are different now.
pub fn apply(root: &Path, link: &mut Link, prepared: &Prepared, keep: Keep) -> Result<Vec<String>> {
    // Somebody may have worked on in the meantime.
    let mut conflicts = BTreeSet::new();
    for step in &prepared.steps {
        let known = link.files.get(&step.path);
        let mine = here(root, &step.path, known)?;
        let (base, new) = (known.map(|k| &k.sha), step.entry.as_ref().map(|e| &e.sha));
        if is_conflict(&step.path, base, mine.as_ref(), new) {
            conflicts.insert(step.path.clone());
        }
        let missing = step.entry.as_ref().is_some_and(|entry| !staged(root, &entry.sha).is_file());
        if missing {
            return Err(Problem::Other(format!("{} was not downloaded", step.path)));
        }
    }
    if keep == Keep::Ask && !conflicts.is_empty() {
        return Err(Problem::Conflict(conflicts.into_iter().collect()));
    }
    let mut touched = BTreeSet::new();
    let steps = || prepared.steps.iter().filter(|step| keep == Keep::Theirs || !conflicts.contains(&step.path));
    // First what goes: a folder may take the place of a file.
    for step in steps() {
        if conflicts.contains(&step.path) {
            back_up(root, &step.path, &prepared.commit)?;
        }
        if step.entry.is_none() {
            let file = root.join(&step.path);
            if file.is_file() {
                fs::remove_file(&file)?;
            }
            for folder in file.ancestors().skip(1).take_while(|folder| *folder != root) {
                if fs::remove_dir(folder).is_err() {
                    break;
                }
            }
            touched.insert(step.path.clone());
        }
    }
    for step in steps() {
        if let Some(entry) = &step.entry {
            write(&root.join(&step.path), &fs::read(staged(root, &entry.sha))?)?;
            touched.insert(step.path.clone());
        }
    }
    let mut files = BTreeMap::new();
    for (path, entry) in &prepared.files {
        let mut now = known(root, path, &entry.sha, &entry.mode);
        if let Some(old) = link.files.get(path).filter(|old| old.sha == entry.sha) {
            now = old.clone();
        } else if !touched.contains(path.as_str()) {
            // It was not written now, so it may be something else and is looked at again.
            now.time = 0;
        }
        files.insert(path.clone(), now);
    }
    link.files = files;
    link.commit.clone_from(&prepared.commit);
    link.rules.clone_from(&prepared.rules);
    link.save(root)?;
    let _ = fs::remove_dir_all(root.join(FOLDER).join("new"));
    Ok(touched.into_iter().collect())
}

/// Sends these files, given by their place in the project, as one commit.
pub fn send(client: &Client, root: &Path, link: &mut Link, paths: &[String], message: &str, progress: &Progress) -> Result<()> {
    let head = patiently(progress, || client.head(&link.repo, &link.branch))?;
    let tree = patiently(progress, || client.tree(&link.repo, &head))?;
    if head != link.commit {
        // Something else of the repository may have changed; that is no reason to stop.
        let prepared = plan(client, root, link, &tree)?;
        if !prepared.steps.is_empty() {
            return Err(Problem::Behind);
        }
        apply(root, link, &prepared, Keep::Ask)?;
    }
    progress.done.store(0, Ordering::Relaxed);
    progress.total.store(paths.len(), Ordering::Relaxed);
    let (mut entries, mut sent, mut inline) = (Vec::new(), Vec::new(), 0);
    for path in paths {
        progress.check()?;
        let place = link.in_repo(path);
        let mode = link.files.get(path).map_or("100644", |known| known.mode.as_str()).to_string();
        let file = root.join(path);
        if !file.is_file() {
            if link.files.contains_key(path) {
                entries.push(json!({ "path": place, "mode": mode, "type": "blob", "sha": null }));
                sent.push((path.clone(), None));
            }
        } else {
            let now = known(root, path, "", &mode);
            if now.size > LARGEST_FILE {
                return Err(Problem::Other(format!("{path} is too big for GitHub (100 MB at most)")));
            }
            let bytes = fs::read(&file)?;
            let sha = sha_of(&bytes);
            // Small texts go along with the list; GitHub counts every file that is sent alone.
            match std::str::from_utf8(&bytes) {
                Ok(text) if !text.is_empty() && bytes.len() < 64 * 1024 && inline + bytes.len() < 4 * 1024 * 1024 && !text.contains('\0') => {
                    inline += bytes.len();
                    entries.push(json!({ "path": place, "mode": mode, "type": "blob", "content": text }));
                }
                _ => {
                    let got = patiently(progress, || client.add_blob(&link.repo, &bytes))?;
                    if got != sha {
                        return Err(Problem::Other(format!("{path} arrived damaged")));
                    }
                    entries.push(json!({ "path": place, "mode": mode, "type": "blob", "sha": sha }));
                }
            }
            sent.push((path.clone(), Some(Known { sha, ..now })));
        }
        progress.done.fetch_add(1, Ordering::Relaxed);
    }
    if entries.is_empty() {
        return Err(Problem::Other("There is nothing to send".into()));
    }
    let commit = patiently(progress, || client.commit(&link.repo, &head, &tree.sha, entries.clone(), message))?;
    client.advance(&link.repo, &link.branch, &commit)?;
    link.commit = commit;
    for (path, known) in sent {
        match known {
            Some(known) => link.files.insert(path, known),
            None => link.files.remove(&path),
        };
    }
    link.save(root)
}

/// Takes back what was changed here in one file. What it was goes to `.adgit/backup`.
pub fn restore(client: &Client, root: &Path, link: &mut Link, path: &str) -> Result<()> {
    let bytes = match link.files.get(path) {
        Some(known) => Some(client.file(&link.repo, &link.commit, &link.in_repo(path), &known.sha)?),
        None => None,
    };
    back_up(root, path, "mine")?;
    if let Some(bytes) = bytes {
        write(&root.join(path), &bytes)?;
        let (sha, mode) = (link.files[path].sha.clone(), link.files[path].mode.clone());
        link.files.insert(path.to_string(), known(root, path, &sha, &mode));
        link.save(root)?;
    }
    Ok(())
}
