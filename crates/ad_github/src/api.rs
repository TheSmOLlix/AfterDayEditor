use std::collections::BTreeMap;
use std::fmt;
use std::time::Duration;

use serde::Deserialize;
use serde_json::{json, Value};

pub const API: &str = "https://api.github.com";
/// Gives single files, and unlike the other one not only some thousand an hour.
pub const RAW: &str = "https://raw.githubusercontent.com";

const PATIENCE: Duration = Duration::from_secs(60);
/// GitHub takes no bigger files this way.
pub const LARGEST_FILE: u64 = 100 * 1024 * 1024;

/// What can go wrong, in words for whoever uses the editor.
#[derive(Clone, Debug, PartialEq)]
pub enum Problem {
    NoConnection(String),
    /// The sign-in is not valid (any more).
    SignIn,
    NotFound,
    /// The sign-in is good, but not for this.
    NotAllowed(String),
    /// GitHub asks to wait so many seconds.
    TooMuch(u64),
    /// Somebody else has sent changes in the meantime.
    Behind,
    /// Both sides changed these files.
    Conflict(Vec<String>),
    Stopped,
    Other(String),
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::NoConnection(why) => write!(f, "No connection to GitHub ({why})"),
            Self::SignIn => write!(f, "GitHub does not accept this sign-in. Sign in again."),
            Self::NotFound => write!(f, "GitHub has no such thing, or this sign-in may not see it"),
            Self::NotAllowed(why) => write!(f, "GitHub does not allow it: {why}"),
            Self::TooMuch(seconds) => write!(f, "GitHub asks to wait {} min", seconds.div_ceil(60)),
            Self::Behind => write!(f, "There are newer changes on GitHub. Update first."),
            Self::Conflict(files) => write!(f, "Changed here and on GitHub: {}", files.join(", ")),
            Self::Stopped => write!(f, "Stopped"),
            Self::Other(why) => write!(f, "{why}"),
        }
    }
}

impl std::error::Error for Problem {}

impl From<std::io::Error> for Problem {
    fn from(error: std::io::Error) -> Self {
        Self::Other(error.to_string())
    }
}

pub type Result<T> = std::result::Result<T, Problem>;

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Repo {
    /// Owner and name with a slash between them.
    pub full_name: String,
    #[serde(default)]
    pub private: bool,
    pub default_branch: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub permissions: Permissions,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct Permissions {
    /// Whether one may send changes.
    #[serde(default)]
    pub push: bool,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Branch {
    pub name: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub sha: String,
    pub mode: String,
    pub size: u64,
}

/// All files of a commit, by their path.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tree {
    pub commit: String,
    pub sha: String,
    pub files: BTreeMap<String, Entry>,
}

impl Tree {
    /// Folders with a project in them; "" is the repository itself.
    pub fn projects(&self) -> Vec<String> {
        let mut found: Vec<String> = self
            .files
            .keys()
            .filter_map(|path| path.strip_suffix("afterday.project"))
            .filter(|folder| folder.is_empty() || folder.ends_with('/'))
            .map(|folder| folder.trim_end_matches('/').to_string())
            .collect();
        found.sort_by_key(|folder| (folder.matches('/').count(), folder.to_lowercase()));
        found
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Commit {
    pub sha: String,
    pub title: String,
    pub author: String,
    /// The day, as 2026-12-31.
    pub day: String,
}

#[derive(Clone)]
pub struct Client {
    api: String,
    raw: String,
    token: String,
    agent: ureq::Agent,
}

/// A path in an address: everything but letters, digits and a few signs as %XX.
pub fn escape(path: &str) -> String {
    path.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

pub fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(PATIENCE))
        .timeout_recv_body(Some(PATIENCE * 10))
        .http_status_as_error(false)
        .max_idle_connections_per_host(8)
        // The sign-in is for GitHub alone, wherever it may send us.
        .redirect_auth_headers(ureq::config::RedirectAuthHeaders::SameHost)
        .user_agent("AfterDayEditor")
        .build()
        .into()
}

impl Client {
    /// Without a token only what everybody may see. A company's own GitHub is named by
    /// `GITHUB_API_URL`, as other programs do it.
    pub fn new(token: &str) -> Self {
        match std::env::var("GITHUB_API_URL") {
            Ok(own) if own.trim_end_matches('/') != API && !own.is_empty() => Self::at(own.trim_end_matches('/'), "", token),
            _ => Self::at(API, RAW, token),
        }
    }

    /// `raw` may be empty.
    pub fn at(api: &str, raw: &str, token: &str) -> Self {
        Self { api: api.into(), raw: raw.into(), token: token.trim().into(), agent: agent() }
    }

    fn call(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value> {
        let bytes = self.fetch(method, &format!("{}{path}", self.api), "application/vnd.github+json", body)?;
        if bytes.is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_slice(&bytes).map_err(|_| Problem::Other("GitHub's answer makes no sense".into()))
    }

    fn fetch(&self, method: &str, url: &str, accept: &str, body: Option<&Value>) -> Result<Vec<u8>> {
        let mut request = ureq::http::Request::builder()
            .method(method)
            .uri(url)
            .header("Accept", accept)
            .header("X-GitHub-Api-Version", "2022-11-28");
        if !self.token.is_empty() {
            request = request.header("Authorization", format!("Bearer {}", self.token));
        }
        let wrong = |error: ureq::http::Error| Problem::Other(error.to_string());
        let sent = match body {
            Some(body) => {
                let request = request.header("Content-Type", "application/json").body(body.to_string());
                self.agent.run(request.map_err(wrong)?)
            }
            None => self.agent.run(request.body(()).map_err(wrong)?),
        };
        let mut answer = sent.map_err(|error| Problem::NoConnection(error.to_string()))?;
        let status = answer.status().as_u16();
        let number = |name: &str| -> Option<u64> { answer.headers().get(name)?.to_str().ok()?.parse().ok() };
        let (later, left, reset) = (number("retry-after"), number("x-ratelimit-remaining"), number("x-ratelimit-reset"));
        let bytes = answer
            .body_mut()
            .with_config()
            .limit(LARGEST_FILE * 2)
            .read_to_vec()
            .map_err(|error| Problem::NoConnection(error.to_string()))?;
        if (200..300).contains(&status) {
            return Ok(bytes);
        }
        let said: Value = serde_json::from_slice(&bytes).unwrap_or_default();
        let said = said["message"].as_str().unwrap_or_default().to_string();
        Err(match status {
            401 => Problem::SignIn,
            403 | 429 if later.is_some() || left == Some(0) || said.contains("rate limit") => {
                let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
                Problem::TooMuch(later.or(reset.map(|at| at.saturating_sub(now.as_secs()))).unwrap_or(60).max(1))
            }
            403 => Problem::NotAllowed(said),
            404 => Problem::NotFound,
            409 if said.contains("empty") => {
                Problem::Other("This repository is empty. Add any file to it on GitHub first, for example a README.".into())
            }
            _ if said.is_empty() => Problem::Other(format!("GitHub answered {status}")),
            _ => Problem::Other(format!("GitHub answered: {said}")),
        })
    }

    fn list<T: for<'a> Deserialize<'a>>(&self, path: &str, pages: usize) -> Result<Vec<T>> {
        let mut all = Vec::new();
        for page in 1..=pages {
            let mark = if path.contains('?') { '&' } else { '?' };
            let answer = self.call("GET", &format!("{path}{mark}per_page=100&page={page}"), None)?;
            let found: Vec<T> = serde_json::from_value(answer).map_err(|error| Problem::Other(error.to_string()))?;
            let last = found.len() < 100;
            all.extend(found);
            if last {
                break;
            }
        }
        Ok(all)
    }

    /// Who is signed in.
    pub fn who(&self) -> Result<String> {
        let answer = self.call("GET", "/user", None)?;
        answer["login"].as_str().map(str::to_string).ok_or(Problem::SignIn)
    }

    /// The repositories of whoever is signed in, the last changed first.
    pub fn repos(&self) -> Result<Vec<Repo>> {
        self.list("/user/repos?sort=pushed", 10)
    }

    pub fn repo(&self, full_name: &str) -> Result<Repo> {
        let answer = self.call("GET", &format!("/repos/{}", escape(full_name)), None)?;
        serde_json::from_value(answer).map_err(|error| Problem::Other(error.to_string()))
    }

    pub fn branches(&self, repo: &str) -> Result<Vec<Branch>> {
        self.list(&format!("/repos/{}/branches", escape(repo)), 5)
    }

    /// The newest commit of a branch.
    pub fn head(&self, repo: &str, branch: &str) -> Result<String> {
        let answer = self.call("GET", &format!("/repos/{}/git/ref/heads/{}", escape(repo), escape(branch)), None)?;
        text(&answer["object"]["sha"])
    }

    pub fn tree(&self, repo: &str, commit: &str) -> Result<Tree> {
        let repo = escape(repo);
        let answer = self.call("GET", &format!("/repos/{repo}/git/commits/{commit}"), None)?;
        let sha = text(&answer["tree"]["sha"])?;
        let answer = self.call("GET", &format!("/repos/{repo}/git/trees/{sha}?recursive=1"), None)?;
        if answer["truncated"].as_bool() == Some(true) {
            return Err(Problem::Other("This repository has too many files for the editor".into()));
        }
        let mut files = BTreeMap::new();
        for entry in answer["tree"].as_array().into_iter().flatten() {
            // Links and other repositories inside this one are left alone.
            let mode = text(&entry["mode"])?;
            if entry["type"] != "blob" || mode == "120000" {
                continue;
            }
            let size = entry["size"].as_u64().unwrap_or(0);
            files.insert(text(&entry["path"])?, Entry { sha: text(&entry["sha"])?, mode, size });
        }
        Ok(Tree { commit: commit.to_string(), sha, files })
    }

    /// One file as it is in this commit.
    pub fn file(&self, repo: &str, commit: &str, path: &str, sha: &str) -> Result<Vec<u8>> {
        let repo = escape(repo);
        if !self.raw.is_empty() {
            let quick = format!("{}/{repo}/{commit}/{}", self.raw, escape(path));
            if let Ok(bytes) = self.fetch("GET", &quick, "*/*", None) {
                if crate::sync::sha_of(&bytes) == sha {
                    return Ok(bytes);
                }
            }
        }
        let url = format!("{}/repos/{repo}/git/blobs/{sha}", self.api);
        let bytes = self.fetch("GET", &url, "application/vnd.github.raw+json", None)?;
        if crate::sync::sha_of(&bytes) != sha {
            return Err(Problem::Other(format!("{path} came damaged")));
        }
        Ok(bytes)
    }

    /// What happened last in a folder of the repository.
    pub fn history(&self, repo: &str, branch: &str, folder: &str, count: usize) -> Result<Vec<Commit>> {
        let place = if folder.is_empty() { String::new() } else { format!("&path={}", escape(folder)) };
        let path = format!("/repos/{}/commits?sha={}{place}&per_page={count}", escape(repo), escape(branch));
        let answer = self.call("GET", &path, None)?;
        let commit = |c: &Value| Commit {
            sha: c["sha"].as_str().unwrap_or_default().into(),
            title: c["commit"]["message"].as_str().unwrap_or_default().lines().next().unwrap_or_default().into(),
            author: c["commit"]["author"]["name"].as_str().unwrap_or_default().into(),
            day: c["commit"]["author"]["date"].as_str().unwrap_or_default().chars().take(10).collect(),
        };
        Ok(answer.as_array().into_iter().flatten().map(commit).collect())
    }

    pub fn add_blob(&self, repo: &str, bytes: &[u8]) -> Result<String> {
        use base64::Engine;
        let content = base64::engine::general_purpose::STANDARD.encode(bytes);
        let body = json!({ "content": content, "encoding": "base64" });
        let answer = self.call("POST", &format!("/repos/{}/git/blobs", escape(repo)), Some(&body))?;
        text(&answer["sha"])
    }

    /// Puts entries over those of the tree `base` and makes a commit of it on top of `parent`.
    pub fn commit(&self, repo: &str, parent: &str, base: &str, entries: Vec<Value>, message: &str) -> Result<String> {
        let repo = escape(repo);
        let body = json!({ "base_tree": base, "tree": entries });
        let tree = text(&self.call("POST", &format!("/repos/{repo}/git/trees"), Some(&body))?["sha"])?;
        let body = json!({ "message": message, "tree": tree, "parents": [parent] });
        text(&self.call("POST", &format!("/repos/{repo}/git/commits"), Some(&body))?["sha"])
    }

    /// The branch goes on to this commit, unless it has gone somewhere else meanwhile.
    pub fn advance(&self, repo: &str, branch: &str, commit: &str) -> Result<()> {
        let path = format!("/repos/{}/git/refs/heads/{}", escape(repo), escape(branch));
        match self.call("PATCH", &path, Some(&json!({ "sha": commit, "force": false }))) {
            Err(Problem::Other(why)) if why.contains("fast forward") => Err(Problem::Behind),
            other => other.map(|_| ()),
        }
    }
}

fn text(value: &Value) -> Result<String> {
    value.as_str().map(str::to_string).ok_or_else(|| Problem::Other("GitHub's answer makes no sense".into()))
}
