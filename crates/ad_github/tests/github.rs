//! Against a small GitHub of our own, that knows just what the editor asks for.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use ad_github::*;
use base64::Engine;
use serde_json::{json, Value};

type Files = BTreeMap<String, String>;

#[derive(Default)]
struct Hub {
    blobs: HashMap<String, Vec<u8>>,
    trees: HashMap<String, Files>,
    /// Commits with their tree and message.
    commits: HashMap<String, (String, String)>,
    branches: BTreeMap<String, String>,
    count: usize,
    /// What was asked for, as "GET /path".
    asked: Vec<String>,
    /// So often it says that it is asked too much.
    busy: usize,
    no_raw: bool,
    pending: usize,
}

fn sha_of(bytes: &[u8]) -> String {
    use sha1::{Digest, Sha1};
    let mut sum = Sha1::new();
    sum.update(format!("blob {}\0", bytes.len()));
    sum.update(bytes);
    sum.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

impl Hub {
    fn blob(&mut self, bytes: &[u8]) -> String {
        let sha = sha_of(bytes);
        self.blobs.insert(sha.clone(), bytes.to_vec());
        sha
    }

    fn id(&mut self, what: &str) -> String {
        self.count += 1;
        format!("{what}{}", self.count)
    }

    /// Somebody else changes files; None deletes one.
    fn push(&mut self, branch: &str, changes: &[(&str, Option<&[u8]>)]) {
        let old = self.branches.get(branch).map(|c| self.trees[&self.commits[c].0].clone());
        let mut files = old.unwrap_or_default();
        for (path, bytes) in changes {
            match bytes {
                Some(bytes) => drop(files.insert(path.to_string(), self.blob(bytes))),
                None => drop(files.remove(*path)),
            }
        }
        let (tree, commit) = (self.id("tree"), self.id("commit"));
        self.trees.insert(tree.clone(), files);
        self.commits.insert(commit.clone(), (tree, "by somebody else".into()));
        self.branches.insert(branch.into(), commit);
    }

    fn file(&self, branch: &str, path: &str) -> Option<&[u8]> {
        let tree = &self.trees[&self.commits[&self.branches[branch]].0];
        Some(&self.blobs[tree.get(path)?])
    }

    fn answer(&mut self, method: &str, path: &str, signed: bool, body: &[u8]) -> (u16, Vec<u8>) {
        self.asked.push(format!("{method} {path}"));
        let fail = |status, message: &str| (status, json!({ "message": message }).to_string().into_bytes());
        let good = |value: Value| (200, value.to_string().into_bytes());
        if self.busy > 0 {
            self.busy -= 1;
            return fail(429, "rate limit");
        }
        if path == "/login/device/code" {
            assert_eq!(body, b"client_id=my-app&scope=repo");
            return good(json!({ "device_code": "deep", "user_code": "AB-12", "verification_uri": "https://github.com/login/device", "interval": 0, "expires_in": 60 }));
        }
        if path == "/login/oauth/access_token" {
            if self.pending > 0 {
                self.pending -= 1;
                return good(json!({ "error": "authorization_pending" }));
            }
            return good(json!({ "access_token": "good" }));
        }
        if !signed {
            return fail(401, "Bad credentials");
        }
        if let Some(rest) = path.strip_prefix("/raw/me/my%20game/") {
            if self.no_raw {
                return fail(404, "");
            }
            let (commit, file) = rest.split_once('/').unwrap();
            let file = file.replace("%20", " ").replace("%C5%BC", "ż");
            return match self.trees[&self.commits[commit].0].get(&file) {
                Some(sha) => (200, self.blobs[sha].clone()),
                None => fail(404, "Not Found"),
            };
        }
        let sent: Value = serde_json::from_slice(body).unwrap_or_default();
        let about = |name: &str| json!({ "full_name": name, "default_branch": "main", "private": true, "permissions": { "push": true } });
        if path == "/user" {
            return good(json!({ "login": "me" }));
        }
        if path.starts_with("/user/repos") {
            let page: usize = path.rsplit('=').next().unwrap().parse().unwrap();
            let names = (0..150).map(|n| about(&format!("me/{n}"))).skip((page - 1) * 100).take(100);
            return good(names.collect());
        }
        let Some(rest) = path.strip_prefix("/repos/me/my%20game") else { return fail(404, "Not Found") };
        if rest.is_empty() {
            return good(about("me/my game"));
        }
        if let Some(branch) = rest.strip_prefix("/git/ref/heads/") {
            return match self.branches.get(branch) {
                Some(commit) => good(json!({ "object": { "sha": commit } })),
                None => fail(409, "Git Repository is empty."),
            };
        }
        if let Some(sha) = rest.strip_prefix("/git/commits/") {
            return good(json!({ "tree": { "sha": self.commits[sha].0 } }));
        }
        if let Some(sha) = rest.strip_prefix("/git/trees/") {
            let files = &self.trees[sha.strip_suffix("?recursive=1").unwrap()];
            let mut all: Vec<Value> = files
                .iter()
                .map(|(path, sha)| json!({ "path": path, "mode": "100644", "type": "blob", "sha": sha, "size": self.blobs[sha].len() }))
                .collect();
            all.push(json!({ "path": "link", "mode": "120000", "type": "blob", "sha": "0" }));
            all.push(json!({ "path": "folder", "mode": "040000", "type": "tree", "sha": "0" }));
            return good(json!({ "tree": all, "truncated": false }));
        }
        if let Some(sha) = rest.strip_prefix("/git/blobs/") {
            return (200, self.blobs[sha].clone());
        }
        match (method, rest) {
            ("POST", "/git/blobs") => {
                let bytes = base64::engine::general_purpose::STANDARD.decode(sent["content"].as_str().unwrap()).unwrap();
                good(json!({ "sha": self.blob(&bytes) }))
            }
            ("POST", "/git/trees") => {
                let mut files = self.trees[sent["base_tree"].as_str().unwrap()].clone();
                for entry in sent["tree"].as_array().unwrap() {
                    let path = entry["path"].as_str().unwrap().to_string();
                    if let Some(text) = entry["content"].as_str() {
                        assert!(!text.is_empty());
                        let sha = self.blob(text.as_bytes());
                        files.insert(path, sha);
                    } else if let Some(sha) = entry["sha"].as_str() {
                        assert!(self.blobs.contains_key(sha));
                        files.insert(path, sha.into());
                    } else {
                        assert!(files.remove(&path).is_some());
                    }
                }
                let tree = self.id("tree");
                self.trees.insert(tree.clone(), files);
                good(json!({ "sha": tree }))
            }
            ("POST", "/git/commits") => {
                let commit = self.id("commit");
                let (tree, message) = (sent["tree"].as_str().unwrap(), sent["message"].as_str().unwrap());
                assert_eq!(sent["parents"][0], self.branches["main"].as_str());
                self.commits.insert(commit.clone(), (tree.into(), message.into()));
                good(json!({ "sha": commit }))
            }
            ("PATCH", "/git/refs/heads/main") => {
                assert_eq!(sent["force"], false);
                self.branches.insert("main".into(), sent["sha"].as_str().unwrap().into());
                good(json!({}))
            }
            _ => fail(404, "Not Found"),
        }
    }
}

fn serve(stream: TcpStream, hub: &Mutex<Hub>) {
    let mut reader = BufReader::new(stream);
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            return;
        }
        let mut parts = line.split_whitespace();
        let (method, path) = (parts.next().unwrap().to_string(), parts.next().unwrap().to_string());
        let (mut length, mut signed) = (0, false);
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let line = line.trim();
            if line.is_empty() {
                break;
            }
            let (name, value) = line.split_once(':').unwrap();
            match name.to_ascii_lowercase().as_str() {
                "content-length" => length = value.trim().parse().unwrap(),
                "authorization" => signed = value.trim() == "Bearer good",
                _ => {}
            }
        }
        let mut body = vec![0; length];
        reader.read_exact(&mut body).unwrap();
        let (status, answer) = hub.lock().unwrap().answer(&method, &path, signed, &body);
        let later = if status == 429 { "Retry-After: 1\r\n" } else { "" };
        let head = format!("HTTP/1.1 {status} X\r\n{later}Content-Length: {}\r\n\r\n", answer.len());
        let out = reader.get_mut();
        if out.write_all(head.as_bytes()).and_then(|()| out.write_all(&answer)).is_err() {
            return;
        }
    }
}

struct Stage {
    hub: Arc<Mutex<Hub>>,
    site: String,
    client: Client,
    root: PathBuf,
}

const REPO: &str = "me/my game";

impl Stage {
    fn new(name: &str) -> Self {
        let hub = Arc::new(Mutex::new(Hub::default()));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let site = format!("http://{}", listener.local_addr().unwrap());
        let shared = hub.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let hub = shared.clone();
                std::thread::spawn(move || serve(stream.unwrap(), &hub));
            }
        });
        let client = Client::at(&site, &format!("{site}/raw"), "good");
        let root = std::env::temp_dir().join(format!("ad_github_{name}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        Self { hub, site, client, root }
    }

    fn push(&self, changes: &[(&str, Option<&[u8]>)]) {
        self.hub.lock().unwrap().push("main", changes);
    }

    fn on_hub(&self, path: &str) -> Option<String> {
        self.hub.lock().unwrap().file("main", path).map(|b| String::from_utf8_lossy(b).into_owned())
    }

    fn tree(&self) -> Tree {
        self.client.tree(REPO, &self.client.head(REPO, "main").unwrap()).unwrap()
    }

    fn update(&self, link: &mut Link, keep: Keep) -> Result<Vec<String>, Problem> {
        let prepared = plan(&self.client, &self.root, link, &self.tree())?;
        download(&self.client, &self.root, link, &prepared, &Progress::default())?;
        apply(&self.root, link, &prepared, keep)
    }

    fn get(&self, folder: &str) -> Link {
        let mut link = Link { repo: REPO.into(), branch: "main".into(), folder: folder.into(), ..Default::default() };
        self.update(&mut link, Keep::Ask).unwrap();
        link
    }

    fn write(&self, path: &str, text: &str) {
        let file = self.root.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    }

    fn read(&self, path: &str) -> Option<String> {
        fs::read_to_string(self.root.join(path)).ok()
    }

    fn changed(&self, link: &Link) -> Vec<(String, Kind)> {
        changes(&self.root, link).unwrap().into_iter().map(|c| (c.path, c.kind)).collect()
    }

    fn send(&self, link: &mut Link, paths: &[&str]) -> Result<(), Problem> {
        let paths: Vec<String> = paths.iter().map(|p| p.to_string()).collect();
        send(&self.client, &self.root, link, &paths, "Mine", &Progress::default())
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

const GAME: &[(&str, Option<&[u8]>)] = &[
    ("README.md", Some(b"about")),
    (".gitignore", Some(b"/games/fish/build\n*.log\n")),
    ("games/fish/afterday.project", Some(b"Fish")),
    ("games/fish/Content/a.lua", Some(b"return 1")),
    ("games/fish/Content/b.lua", Some(b"return 2")),
    ("games/fish/Content/żaba 1.png", Some(&[0, 159, 146, 150])),
    ("other/afterday.project", Some(b"Other")),
];

#[test]
fn it_signs_in_with_a_code_and_with_a_token() {
    let stage = Stage::new("sign_in");
    stage.hub.lock().unwrap().pending = 2;
    let code = begin(&stage.site, "my-app").unwrap();
    assert_eq!((code.code.as_str(), code.page.as_str()), ("AB-12", "https://github.com/login/device"));
    assert_eq!(wait(&stage.site, "my-app", &code, &AtomicBool::new(false)).unwrap(), "good");
    assert_eq!(stage.client.who().unwrap(), "me");
    let raw = format!("{}/raw", stage.site);
    assert_eq!(Client::at(&stage.site, &raw, "bad").who(), Err(Problem::SignIn));
    assert!(matches!(Client::at("http://127.0.0.1:9", &raw, "good").who(), Err(Problem::NoConnection(_))));
    assert_eq!(stage.client.repos().unwrap().len(), 150);
    assert!(stage.client.repo(REPO).unwrap().permissions.push);
    assert_eq!(stage.client.repo("me/none"), Err(Problem::NotFound));
    // Nothing was ever put into it.
    assert!(stage.client.head(REPO, "main").unwrap_err().to_string().contains("README"));
}

#[test]
fn a_project_is_found_and_fetched_from_its_folder() {
    let stage = Stage::new("fetch");
    stage.push(GAME);
    assert_eq!(stage.tree().projects(), ["other", "games/fish"]);
    let link = stage.get("games/fish");
    assert_eq!(stage.read("afterday.project").as_deref(), Some("Fish"));
    assert_eq!(fs::read(stage.root.join("Content/żaba 1.png")).unwrap(), [0, 159, 146, 150]);
    assert_eq!(stage.read("README.md"), None);
    assert_eq!(Link::load(&stage.root).as_ref(), Some(&link));
    assert_eq!(stage.changed(&link), []);
    assert_eq!(compare(&link, &stage.tree()), 0);
    assert!(!stage.root.join(".adgit/new").exists());
}

#[test]
fn an_update_brings_only_what_is_new() {
    let stage = Stage::new("update");
    stage.push(GAME);
    let mut link = stage.get("games/fish");
    let new: &[(&str, Option<&[u8]>)] = &[
        ("games/fish/Content/a.lua", Some(b"return 10")),
        ("games/fish/Content/new/c.lua", Some(b"return 3")),
        ("games/fish/Content/b.lua", None),
        ("README.md", Some(b"longer")),
    ];
    stage.push(new);
    assert_eq!(compare(&link, &stage.tree()), 3);
    stage.hub.lock().unwrap().asked.clear();
    stage.hub.lock().unwrap().no_raw = true;
    let touched = stage.update(&mut link, Keep::Ask).unwrap();
    assert_eq!(touched, ["Content/a.lua", "Content/b.lua", "Content/new/c.lua"]);
    let asked = stage.hub.lock().unwrap().asked.clone();
    // Two files and the .gitignore.
    assert_eq!(asked.iter().filter(|a| a.contains("/git/blobs/")).count(), 3, "{asked:?}");
    assert_eq!(stage.read("Content/a.lua").as_deref(), Some("return 10"));
    assert_eq!(stage.read("Content/b.lua"), None);
    assert_eq!(stage.changed(&link), []);
    // A folder with nothing in it any more goes as well.
    stage.push(&[("games/fish/Content/new/c.lua", None)]);
    stage.update(&mut link, Keep::Ask).unwrap();
    assert!(!stage.root.join("Content/new").exists());
}

#[test]
fn nobodys_work_is_lost_when_both_changed_a_file() {
    let stage = Stage::new("conflict");
    stage.push(GAME);
    let mut link = stage.get("games/fish");
    stage.write("Content/a.lua", "mine");
    stage.write("Content/own.lua", "own");
    stage.push(&[("games/fish/Content/a.lua", Some(b"theirs")), ("games/fish/Content/b.lua", Some(b"new"))]);
    let before = link.clone();
    let problem = stage.update(&mut link, Keep::Ask).unwrap_err();
    assert_eq!(problem, Problem::Conflict(vec!["Content/a.lua".into()]));
    // Nothing at all was touched.
    assert_eq!((stage.read("Content/a.lua").unwrap(), stage.read("Content/b.lua").unwrap()), ("mine".into(), "return 2".into()));
    assert_eq!(link, before);
    // Mine stays and can be sent over theirs.
    let mut kept = link.clone();
    stage.update(&mut kept, Keep::Mine).unwrap();
    assert_eq!(stage.read("Content/a.lua").unwrap(), "mine");
    assert_eq!(stage.read("Content/b.lua").unwrap(), "new");
    assert_eq!(stage.changed(&kept), [("Content/a.lua".into(), Kind::Changed), ("Content/own.lua".into(), Kind::Added)]);
    // Or theirs comes and mine is put aside.
    stage.update(&mut link, Keep::Theirs).unwrap();
    assert_eq!(stage.read("Content/a.lua").unwrap(), "theirs");
    let commit: String = link.commit.chars().take(10).collect();
    assert_eq!(stage.read(&format!(".adgit/backup/{commit}/Content/a.lua")).unwrap(), "mine");
    assert_eq!(stage.changed(&link), [("Content/own.lua".into(), Kind::Added)]);
}

#[test]
fn the_same_change_on_both_sides_is_none() {
    let stage = Stage::new("same");
    stage.push(GAME);
    let mut link = stage.get("games/fish");
    stage.write("Content/a.lua", "both");
    fs::remove_file(stage.root.join("Content/b.lua")).unwrap();
    stage.push(&[("games/fish/Content/a.lua", Some(b"both")), ("games/fish/Content/b.lua", None)]);
    assert_eq!(stage.update(&mut link, Keep::Ask).unwrap(), Vec::<String>::new());
    assert_eq!(stage.changed(&link), []);
}

#[test]
fn notes_that_the_editor_made_by_itself_are_no_conflict() {
    let stage = Stage::new("meta");
    stage.push(GAME);
    let mut link = stage.get("games/fish");
    stage.write("Content/a.lua.meta", "one");
    stage.push(&[("games/fish/Content/a.lua.meta", Some(b"another"))]);
    stage.update(&mut link, Keep::Ask).unwrap();
    assert_eq!(stage.read("Content/a.lua.meta").as_deref(), Some("another"));
    // From now on it is known, and a change of it counts.
    stage.write("Content/a.lua.meta", "mine");
    stage.push(&[("games/fish/Content/a.lua.meta", Some(b"theirs"))]);
    assert!(matches!(stage.update(&mut link, Keep::Ask), Err(Problem::Conflict(_))));
}

#[test]
fn changes_are_sent_as_one_commit() {
    let stage = Stage::new("send");
    stage.push(GAME);
    let mut link = stage.get("games/fish");
    stage.write("Content/a.lua", "żółw");
    stage.write("Content/empty.txt", "");
    fs::write(stage.root.join("Content/big.bin"), vec![7; 200_000]).unwrap();
    fs::remove_file(stage.root.join("Content/b.lua")).unwrap();
    // These are named in the .gitignore of the repository or are the editor's own.
    for path in ["build/game.exe", "run.log", "run.log.meta", ".adcache/x", "Content/.adcache/y", ".git/config"] {
        stage.write(path, "no");
    }
    let expected = [("Content/a.lua", Kind::Changed), ("Content/b.lua", Kind::Deleted), ("Content/big.bin", Kind::Added), ("Content/empty.txt", Kind::Added)];
    assert_eq!(stage.changed(&link), expected.map(|(path, kind)| (path.to_string(), kind)));
    // Something else in the repository moved on; that does not matter.
    stage.push(&[("README.md", Some(b"changed"))]);
    stage.send(&mut link, &expected.map(|(path, _)| path)).unwrap();
    assert_eq!(stage.on_hub("games/fish/Content/a.lua").as_deref(), Some("żółw"));
    assert_eq!(stage.on_hub("games/fish/Content/empty.txt").as_deref(), Some(""));
    assert_eq!(stage.on_hub("games/fish/Content/big.bin").unwrap().len(), 200_000);
    assert_eq!(stage.on_hub("games/fish/Content/b.lua"), None);
    assert_eq!(stage.on_hub("README.md").as_deref(), Some("changed"));
    assert_eq!(stage.changed(&link), []);
    assert_eq!(compare(&link, &stage.tree()), 0);
    assert_eq!(Link::load(&stage.root).as_ref(), Some(&link));
    // With something new in the project itself one has to update first.
    stage.push(&[("games/fish/Content/other.lua", Some(b"x"))]);
    stage.write("Content/a.lua", "again");
    assert_eq!(stage.send(&mut link, &["Content/a.lua"]), Err(Problem::Behind));
    stage.update(&mut link, Keep::Ask).unwrap();
    stage.send(&mut link, &["Content/a.lua"]).unwrap();
    assert!(stage.send(&mut link, &[]).is_err());
}

#[test]
fn a_project_from_this_device_is_put_into_a_repository() {
    let stage = Stage::new("attach");
    stage.push(&[("README.md", Some(b"about")), ("Content/a.lua", Some(b"old"))]);
    stage.write("afterday.project", "Mine");
    stage.write("Content/a.lua", "new");
    let mut link = Link::to(REPO, "main", "", &stage.tree());
    let expected = [("Content/a.lua", Kind::Changed), ("README.md", Kind::Deleted), ("afterday.project", Kind::Added)];
    assert_eq!(stage.changed(&link), expected.map(|(path, kind)| (path.to_string(), kind)));
    stage.send(&mut link, &["afterday.project", "Content/a.lua"]).unwrap();
    assert_eq!(stage.tree().projects(), [""]);
    assert_eq!(stage.on_hub("README.md").as_deref(), Some("about"));
    // One change is taken back.
    restore(&stage.client, &stage.root, &mut link, "README.md").unwrap();
    stage.write("Content/a.lua", "worse");
    restore(&stage.client, &stage.root, &mut link, "Content/a.lua").unwrap();
    assert_eq!(stage.read("Content/a.lua").as_deref(), Some("new"));
    assert_eq!(stage.read(".adgit/backup/mine/Content/a.lua").as_deref(), Some("worse"));
    assert_eq!(stage.changed(&link), []);
}

#[test]
fn keys_and_passwords_are_noticed() {
    let stage = Stage::new("secret");
    stage.push(GAME);
    let link = stage.get("games/fish");
    let token = format!("local t = 'ghp_{}'", "a1".repeat(18));
    for (path, text) in [("my.keystore", "x"), ("t.lua", token.as_str()), ("ok.lua", "-- ghp_ is how tokens begin"), ("k", "-----BEGIN PRIVATE KEY-----")] {
        stage.write(path, text);
    }
    let found = changes(&stage.root, &link).unwrap();
    let secret: Vec<_> = found.iter().filter(|c| c.secret).map(|c| c.path.as_str()).collect();
    assert_eq!(secret, ["k", "my.keystore", "t.lua"]);
}

#[test]
fn a_repository_cannot_write_outside_of_the_project() {
    let stage = Stage::new("safe");
    stage.push(GAME);
    let bad: Vec<_> = ["../out.txt", "a/../../out.txt", ".git/hooks/x", ".GIT/config", ".adgit/link.json", "C:/x", "a\\b"]
        .map(|path| (format!("games/fish/{path}"), Some(&b"bad"[..]))).into();
    let bad: Vec<_> = bad.iter().map(|(path, bytes)| (path.as_str(), *bytes)).collect();
    stage.push(&bad);
    let link = stage.get("games/fish");
    assert_eq!(link.files.len(), 4);
    assert!(!stage.root.join("../out.txt").exists() && !stage.root.join(".git").exists());
}

#[test]
fn it_waits_when_github_is_busy_and_stops_when_told() {
    let stage = Stage::new("busy");
    stage.push(GAME);
    let mut link = Link { repo: REPO.into(), branch: "main".into(), folder: "games/fish".into(), ..Default::default() };
    let prepared = plan(&stage.client, &stage.root, &link, &stage.tree()).unwrap();
    let progress = Progress::default();
    progress.stop.store(true, Ordering::Relaxed);
    let stopped = download(&stage.client, &stage.root, &link, &prepared, &progress);
    assert_eq!(stopped, Err(Problem::Stopped));
    assert!(apply(&stage.root, &mut link, &prepared, Keep::Ask).is_err());
    assert_eq!(stage.read("afterday.project"), None);
    // One file is refused twice, by the quick server and the other one.
    stage.hub.lock().unwrap().busy = 2;
    let progress = Progress::default();
    download(&stage.client, &stage.root, &link, &prepared, &progress).unwrap();
    assert_eq!((progress.done.load(Ordering::Relaxed), progress.total.load(Ordering::Relaxed)), (4, 4));
    apply(&stage.root, &mut link, &prepared, Keep::Ask).unwrap();
    assert_eq!(stage.changed(&link), []);
}
