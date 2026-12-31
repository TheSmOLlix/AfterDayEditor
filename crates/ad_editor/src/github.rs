//! The editor's window for GitHub: signing in, choosing a repository and the project in it,
//! updates from there and sending changes. What it does takes time and runs beside the editor.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ad_github::{
    Change, Client, Code, Commit, Keep, Kind, Link, Prepared, Problem, Progress, Repo, Tree, FOLDER,
};
use ad_lua::net::open_in_browser;
use egui::{Color32, RichText};
use serde::{Deserialize, Serialize};

use crate::settings;
use crate::ui::{ask, line};

const SITE: &str = "https://github.com";
/// A sign-in for the contents of chosen repositories only.
const NEW_TOKEN: &str = "https://github.com/settings/personal-access-tokens/new?name=AfterDayEditor&description=Games%20made%20with%20AfterDay%20Editor&contents=write";
/// The older kind, for all repositories.
const OLD_TOKEN: &str = "https://github.com/settings/tokens/new?scopes=repo&description=AfterDayEditor";
const NEW_APP: &str = "https://github.com/settings/applications/new";
/// How often GitHub is asked for something new.
const LOOK_EVERY: Duration = Duration::from_secs(5 * 60);
const GOOD: Color32 = Color32::from_rgb(120, 200, 130);
const CAREFUL: Color32 = Color32::from_rgb(245, 194, 66);
const BAD: Color32 = Color32::from_rgb(240, 120, 110);

/// Kept on this device only, away from the projects.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Account {
    token: String,
    name: String,
    /// Of an OAuth app, for signing in with a code. Not a secret.
    client_id: String,
}

impl Account {
    fn file() -> Option<PathBuf> {
        Some(settings::folder()?.join("github.json"))
    }

    fn load() -> Self {
        let read = || fs::read_to_string(Self::file()?).ok();
        let mut found: Self = read().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default();
        if found.client_id.is_empty() {
            found.client_id = option_env!("AFTERDAY_GITHUB_CLIENT_ID").unwrap_or_default().into();
        }
        found
    }

    fn save(&self) -> std::io::Result<()> {
        let Some(file) = Self::file() else { return Ok(()) };
        fs::create_dir_all(file.parent().unwrap_or(Path::new(".")))?;
        let mut options = fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            // Nobody else on this device may read it.
            options.mode(0o600);
        }
        use std::io::Write;
        options.open(file)?.write_all(serde_json::to_string(self)?.as_bytes())
    }
}

/// What a job brings when it is done.
enum Done {
    SignedIn { token: String, name: String },
    Repos(Vec<Repo>),
    Chosen(Box<Chosen>),
    /// A project that is on this device now.
    Fetched(PathBuf),
    Tied(PathBuf, Link),
    Looked(Box<Look>),
    /// The update lies beside the project.
    Ready,
    Sent(Link),
    Restored(Link),
}

enum News {
    Code(Code),
    End(Result<Done, Problem>),
}

struct Job {
    what: &'static str,
    progress: Arc<Progress>,
    news: Receiver<News>,
    /// Nobody asked for it, so it does not complain.
    quiet: bool,
}

struct Chosen {
    repo: Repo,
    branches: Vec<String>,
    branch: String,
    tree: Tree,
    projects: Vec<String>,
}

struct Look {
    changes: Vec<Change>,
    new: Option<Prepared>,
    history: Vec<Commit>,
}

/// The open project, if it is tied to GitHub.
struct Tied {
    root: PathBuf,
    link: Link,
    look: Option<Look>,
    /// Changes that are not to be sent.
    left: BTreeSet<String>,
    message: String,
    keep: Keep,
    /// The update is here and waits for the editor.
    ready: bool,
    by_itself: bool,
}

/// What the editor has to do.
#[derive(Debug, PartialEq)]
pub enum Act {
    Open(PathBuf),
    Update,
}

pub struct GitHub {
    open: bool,
    account: Account,
    typed: String,
    pastes: bool,
    /// Whether the token is typed into a window of Android. No longer if it shows none.
    system_keyboard: bool,
    code: Option<Code>,
    repos: Option<Vec<Repo>>,
    filter: String,
    chosen: Option<Chosen>,
    /// Where a new project goes in the repository.
    place: String,
    /// The project that `tied` was looked up for.
    root: Option<PathBuf>,
    tied: Option<Tied>,
    looked: Option<Instant>,
    job: Option<Job>,
    message: Option<(Color32, String)>,
    /// Signing in for the project that is tied already.
    signs_in: bool,
    asks_to_part: bool,
    asks_to_restore: Option<String>,
}

impl Default for GitHub {
    fn default() -> Self {
        Self {
            open: false,
            account: Account::load(),
            typed: String::new(),
            pastes: false,
            system_keyboard: cfg!(target_os = "android"),
            code: None,
            repos: None,
            filter: String::new(),
            chosen: None,
            place: String::new(),
            root: None,
            tied: None,
            looked: None,
            job: None,
            message: None,
            signs_in: false,
            asks_to_part: false,
            asks_to_restore: None,
        }
    }
}

fn many(count: usize, what: &str) -> String {
    format!("{count} {what}{}", if count == 1 { "" } else { "s" })
}

/// A folder for a project that comes from GitHub; one that was begun and stopped is gone on with.
fn new_folder(projects: &Path, name: &str) -> PathBuf {
    let name = settings::folder_name(name).unwrap_or("Game".into());
    let is_free = |folder: &Path| match fs::read_dir(folder) {
        Ok(entries) => entries.filter_map(Result::ok).all(|entry| entry.file_name() == FOLDER) && Link::load(folder).is_none(),
        Err(_) => !folder.exists(),
    };
    let numbered = (2..).map(|number| projects.join(format!("{name} {number}")));
    std::iter::once(projects.join(&name)).chain(numbered).find(|folder| is_free(folder)).unwrap_or_default()
}

/// The same project of the same branch, if it is on this device already.
fn found_here(projects: &[PathBuf], repo: &str, branch: &str, folder: &str) -> Option<PathBuf> {
    let same = |link: Link| link.repo == repo && link.branch == branch && link.folder == folder;
    projects.iter().find(|root| Link::load(root).is_some_and(same)).cloned()
}

fn look(client: &Client, root: &Path, link: &Link) -> Result<Look, Problem> {
    let changes = ad_github::changes(root, link)?;
    let head = client.head(&link.repo, &link.branch)?;
    let mut new = None;
    if head != link.commit {
        let prepared = ad_github::plan(client, root, link, &client.tree(&link.repo, &head)?)?;
        new = Some(prepared).filter(|prepared| !prepared.steps.is_empty());
    }
    let history = client.history(&link.repo, &link.branch, &link.folder, 5)?;
    Ok(Look { changes, new, history })
}

fn choose(client: &Client, repo: Repo, branch: Option<String>) -> Result<Chosen, Problem> {
    let branches = client.branches(&repo.full_name)?.into_iter().map(|branch| branch.name).collect();
    let branch = branch.unwrap_or(repo.default_branch.clone());
    let tree = client.tree(&repo.full_name, &client.head(&repo.full_name, &branch)?)?;
    Ok(Chosen { projects: tree.projects(), repo, branches, branch, tree })
}

/// "owner/name" from that or from the address of a repository.
fn repo_name(typed: &str) -> Option<String> {
    let typed = typed.trim().trim_end_matches('/').trim_end_matches(".git");
    let path = typed.split_once("github.com/").map_or(typed, |(_, path)| path);
    let mut parts = path.split('/');
    let (owner, name) = (parts.next()?, parts.next()?);
    let good = |part: &str| !part.is_empty() && part.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    (good(owner) && good(name)).then(|| format!("{owner}/{name}"))
}

impl GitHub {
    fn client(&self) -> Client {
        Client::new(&self.account.token)
    }

    fn start(
        &mut self,
        what: &'static str,
        quiet: bool,
        work: impl FnOnce(&Progress, &Sender<News>) -> Result<Done, Problem> + Send + 'static,
    ) {
        if self.job.is_some() {
            return;
        }
        if !quiet {
            self.message = None;
        }
        let progress = Arc::new(Progress::default());
        let (tx, news) = channel();
        let shared = progress.clone();
        std::thread::spawn(move || {
            let end = work(&shared, &tx);
            let _ = tx.send(News::End(end));
        });
        self.job = Some(Job { what, progress, news, quiet });
    }

    fn look(&mut self, quiet: bool) {
        let Some(tied) = &self.tied else { return };
        self.looked = Some(Instant::now());
        let (client, root, link) = (self.client(), tied.root.clone(), tied.link.clone());
        self.start("Looking for changes", quiet, move |_, _| look(&client, &root, &link).map(Box::new).map(Done::Looked));
    }

    fn list_repos(&mut self) {
        let client = self.client();
        self.start("Asking for your repositories", false, move |_, _| client.repos().map(Done::Repos));
    }

    fn choose(&mut self, repo: Repo, branch: Option<String>) {
        let client = self.client();
        self.start("Looking into the repository", false, move |_, _| {
            choose(&client, repo, branch).map(Box::new).map(Done::Chosen)
        });
    }

    fn sign_in(&mut self, token: String) {
        self.start("Signing in", false, move |_, _| {
            let name = Client::new(&token).who()?;
            Ok(Done::SignedIn { token, name })
        });
    }

    fn sign_in_with_code(&mut self) {
        let id = self.account.client_id.trim().to_string();
        self.start("Waiting for you on GitHub's page", false, move |progress, news| {
            let code = ad_github::begin(SITE, &id)?;
            let _ = news.send(News::Code(code.clone()));
            let token = ad_github::wait(SITE, &id, &code, &progress.stop)?;
            let name = Client::new(&token).who()?;
            Ok(Done::SignedIn { token, name })
        });
    }

    fn fetch(&mut self, folder: String) {
        let Some(chosen) = &self.chosen else { return };
        let (client, tree) = (self.client(), chosen.tree.clone());
        let mut link =
            Link { repo: chosen.repo.full_name.clone(), branch: chosen.branch.clone(), folder, ..Default::default() };
        let name = link.folder.rsplit('/').next().filter(|name| !name.is_empty());
        let name = name.or(link.repo.rsplit('/').next()).unwrap_or_default().to_string();
        self.start("Downloading the project", false, move |progress, _| {
            let root = new_folder(&settings::projects(), &name);
            fs::create_dir_all(&root)?;
            let prepared = ad_github::plan(&client, &root, &link, &tree)?;
            ad_github::download(&client, &root, &link, &prepared, progress)?;
            ad_github::apply(&root, &mut link, &prepared, Keep::Ask)?;
            Ok(Done::Fetched(root))
        });
    }

    /// Fetches the update; the editor puts it into the project when it is ready for it.
    fn get_update(&mut self, keep: Keep, by_itself: bool) {
        let client = self.client();
        let Some(tied) = &mut self.tied else { return };
        let Some(prepared) = tied.look.as_ref().and_then(|look| look.new.clone()) else { return };
        (tied.keep, tied.by_itself) = (keep, by_itself);
        let (root, link) = (tied.root.clone(), tied.link.clone());
        self.start("Downloading the update", by_itself, move |progress, _| {
            ad_github::download(&client, &root, &link, &prepared, progress).map(|()| Done::Ready)
        });
    }

    fn send(&mut self) {
        let client = self.client();
        let Some(tied) = &self.tied else { return };
        let chosen = |change: &&Change| !tied.left.contains(&change.path);
        let paths: Vec<String> =
            tied.look.iter().flat_map(|look| &look.changes).filter(chosen).map(|change| change.path.clone()).collect();
        let (root, mut link, message) = (tied.root.clone(), tied.link.clone(), tied.message.trim().to_string());
        self.start("Sending your changes", false, move |progress, _| {
            ad_github::send(&client, &root, &mut link, &paths, &message, progress).map(|()| Done::Sent(link))
        });
    }

    pub fn show(&mut self) {
        self.open = true;
        self.looked = None;
    }

    /// Only once after the button was pressed.
    pub fn wants_to_paste(&mut self) -> bool {
        std::mem::take(&mut self.pastes)
    }

    pub fn paste(&mut self, copied: Option<String>) {
        match copied.map(|text| text.trim().to_string()).filter(|text| !text.is_empty()) {
            // A token is one word; anything else was copied by mistake.
            Some(text) if !text.contains(char::is_whitespace) => {
                self.typed = text;
                self.message = None;
            }
            Some(_) => self.message = Some((CAREFUL, "What you copied is no token. Copy it on GitHub's page first.".into())),
            None => self.message = Some((CAREFUL, "Nothing was copied yet. Copy the token on GitHub's page first.".into())),
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// How many files wait on GitHub.
    pub fn waiting(&self) -> usize {
        let new = self.tied.as_ref().and_then(|tied| tied.look.as_ref()?.new.as_ref());
        new.map_or(0, |new| new.steps.len())
    }

    /// Looks after the jobs, once in every frame. `project` is the one that is open.
    pub fn follow(&mut self, project: Option<&Path>) -> Option<Act> {
        if self.root.as_deref() != project {
            self.root = project.map(Path::to_path_buf);
            self.tie(None);
            if let (Some(root), Some(link)) = (project, project.and_then(Link::load)) {
                self.tie(Some((root.to_path_buf(), link)));
            }
        }
        let mut act = None;
        while let Some(job) = &self.job {
            match job.news.try_recv() {
                Ok(News::Code(code)) => self.code = Some(code),
                Ok(News::End(end)) => {
                    let quiet = job.quiet;
                    self.job = None;
                    self.code = None;
                    match end {
                        Ok(done) => act = self.take(done),
                        Err(Problem::Stopped) => {}
                        Err(_) if quiet => {}
                        Err(problem) => {
                            self.message = Some((BAD, problem.to_string()));
                            if problem == Problem::Behind {
                                self.look(true);
                            }
                        }
                    }
                    break;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.job = None;
                    self.message = Some((BAD, "That did not work".into()));
                }
            }
        }
        if act.is_some() || self.job.is_some() {
            return act;
        }
        let tied = self.tied.as_ref()?;
        if tied.ready {
            return Some(Act::Update);
        }
        if self.looked.is_none_or(|then| then.elapsed() > LOOK_EVERY) {
            self.look(true);
        } else if tied.link.auto && !tied.by_itself {
            let new = tied.look.as_ref().and_then(|look| look.new.as_ref());
            if new.is_some_and(|new| new.conflicts().is_empty()) {
                self.get_update(Keep::Ask, true);
            }
        }
        None
    }

    fn tie(&mut self, project: Option<(PathBuf, Link)>) {
        // What still runs was for another project.
        if self.tied.is_some() {
            if let Some(job) = self.job.take() {
                job.progress.stop.store(true, Ordering::Relaxed);
            }
        }
        self.looked = None;
        self.tied = project.map(|(root, link)| Tied {
            root,
            link,
            look: None,
            left: BTreeSet::new(),
            message: String::new(),
            keep: Keep::Ask,
            ready: false,
            by_itself: false,
        });
    }

    fn take(&mut self, done: Done) -> Option<Act> {
        match done {
            Done::SignedIn { token, name } => {
                (self.account.token, self.account.name) = (token, name);
                self.typed.clear();
                self.signs_in = false;
                if let Err(error) = self.account.save() {
                    self.message = Some((CAREFUL, format!("The sign-in is only for now, it could not be kept: {error}")));
                }
                if self.tied.is_none() {
                    self.list_repos();
                } else {
                    self.look(false);
                }
            }
            Done::Repos(repos) => self.repos = Some(repos),
            Done::Chosen(chosen) => {
                if self.place.is_empty() && !chosen.projects.is_empty() {
                    let name = self.root.as_ref().and_then(|root| root.file_name());
                    self.place = name.unwrap_or_default().to_string_lossy().into_owned();
                }
                self.chosen = Some(*chosen);
            }
            Done::Fetched(root) => {
                self.chosen = None;
                self.open = false;
                return Some(Act::Open(root));
            }
            Done::Tied(root, link) => {
                self.chosen = None;
                // Another project may have been opened meanwhile.
                if self.root.as_ref() != Some(&root) {
                    return None;
                }
                self.tie(Some((root, link)));
                self.look(false);
            }
            Done::Looked(look) => {
                let tied = self.tied.as_mut()?;
                // Keys only go along if somebody says so.
                let known: BTreeSet<&str> =
                    tied.look.iter().flat_map(|look| &look.changes).map(|change| change.path.as_str()).collect();
                for change in look.changes.iter().filter(|c| c.secret && !known.contains(c.path.as_str())) {
                    tied.left.insert(change.path.clone());
                }
                tied.by_itself = false;
                tied.look = Some(*look);
            }
            Done::Ready => self.tied.as_mut()?.ready = true,
            Done::Sent(link) => {
                let tied = self.tied.as_mut()?;
                // The switch may have been turned meanwhile.
                tied.link = Link { auto: tied.link.auto, ..link };
                tied.message.clear();
                self.look(false);
                self.message = Some((GOOD, "Sent to GitHub".into()));
            }
            Done::Restored(link) => {
                self.tied.as_mut()?.link = link;
                self.look(false);
            }
        }
        None
    }

    /// Whether the update that waits was not asked for just now.
    pub fn updates_by_itself(&self) -> bool {
        self.tied.as_ref().is_some_and(|tied| tied.by_itself)
    }

    /// The editor cannot take the update now.
    pub fn put_off(&mut self, why: &str) {
        if let Some(tied) = &mut self.tied {
            tied.ready = false;
        }
        self.message = Some((CAREFUL, why.into()));
    }

    /// Puts the update into the project. Gives the files that are different now.
    pub fn update(&mut self) -> Option<Vec<String>> {
        let tied = self.tied.as_mut()?;
        tied.ready = false;
        let prepared = tied.look.as_ref()?.new.clone()?;
        let done = ad_github::apply(&tied.root, &mut tied.link, &prepared, tied.keep);
        self.message = Some(match &done {
            Ok(files) => (GOOD, format!("Updated: {}", many(files.len(), "file"))),
            Err(problem) => (BAD, problem.to_string()),
        });
        if let Some(look) = tied.look.as_mut().filter(|_| done.is_ok()) {
            look.new = None;
        }
        self.look(true);
        done.ok()
    }

    pub fn draw(&mut self, ctx: &egui::Context, room: egui::Rect, known: &[PathBuf]) -> Option<Act> {
        let room = room.shrink(8.0);
        let size = egui::vec2(640.0, 620.0).min(room.size() - egui::vec2(16.0, 16.0));
        let mut act = None;
        egui::Window::new("GitHub")
            .id(egui::Id::unique("github_window"))
            .title_bar(false)
            .resizable(false)
            .fixed_size(size)
            .pivot(egui::Align2::CENTER_CENTER)
            .fixed_pos(room.center())
            .show(ctx, |ui| {
                self.draw_head(ui);
                ui.separator();
                egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                    if self.signs_in {
                        if ui.button("⬅ Back").clicked() {
                            self.signs_in = false;
                        }
                        self.draw_sign_in(ui);
                    } else if self.tied.is_some() {
                        self.draw_tied(ui);
                    } else if self.account.token.is_empty() && self.chosen.is_none() {
                        self.draw_sign_in(ui);
                    } else if self.chosen.is_some() {
                        act = self.draw_chosen(ui, known);
                    } else {
                        self.draw_repos(ui);
                    }
                });
            });
        if act.is_some() {
            self.open = false;
        }
        self.draw_questions(ctx);
        act
    }

    fn draw_head(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.heading("GitHub");
            if !self.account.token.is_empty() {
                ui.weak(&self.account.name);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Close").clicked() {
                    self.open = false;
                }
                if !self.account.token.is_empty() && self.job.is_none() && ui.button("Sign out").clicked() {
                    (self.account.token, self.account.name) = Default::default();
                    (self.repos, self.chosen) = (None, None);
                    if let Err(error) = self.account.save() {
                        self.message = Some((BAD, error.to_string()));
                    }
                }
            });
        });
        if let Some(job) = &self.job {
            let done = job.progress.done.load(Ordering::Relaxed);
            let total = job.progress.total.load(Ordering::Relaxed);
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(job.what);
                if total > 0 {
                    ui.weak(format!("{done} of {total}"));
                }
                if !job.quiet && ui.button("Stop").clicked() {
                    job.progress.stop.store(true, Ordering::Relaxed);
                }
            });
            if total > 0 {
                ui.add(egui::ProgressBar::new(done as f32 / total as f32).desired_height(6.0));
            }
        }
        if let Some((color, text)) = &self.message {
            ui.colored_label(*color, text);
        }
    }

    fn draw_sign_in(&mut self, ui: &mut egui::Ui) {
        let free = self.job.is_none();
        if let Some(code) = &self.code {
            ui.label("Type this code in on GitHub's page:");
            ui.label(RichText::new(&code.code).monospace().size(34.0).strong());
            ui.horizontal_wrapped(|ui| {
                if ui.button("Copy the code and open the page").clicked() {
                    ui.ctx().copy_text(code.code.clone());
                    open_in_browser(&code.page);
                }
                ui.weak(&code.page);
            });
            return;
        }
        ui.label("Your game can live in a repository on GitHub. The editor fetches it from there, keeps it up to date and sends your changes back.");
        ui.add_space(8.0);
        ui.strong("Sign in with a token");
        ui.label("1. Let GitHub make a token. Under \"Repository access\" choose the repository of your game, then press \"Generate token\" and copy it.");
        ui.horizontal_wrapped(|ui| {
            if ui.button("Make a token").clicked() {
                open_in_browser(NEW_TOKEN);
            }
            if ui.button("One for all repositories").on_hover_text("The older kind of token").clicked() {
                open_in_browser(OLD_TOKEN);
            }
        });
        ui.label("2. Copy it there and paste it here. It stays on this device.");
        ui.horizontal(|ui| {
            let width = (ui.available_width() - 160.0).max(120.0);
            let field = line(&mut self.typed).password(true).hint_text("github_pat_...").desired_width(width);
            let field = ui.add(field.interactive(!self.system_keyboard));
            #[cfg(target_os = "android")]
            if self.system_keyboard {
                if ui.interact(field.rect, field.id.with("system"), egui::Sense::click()).clicked() {
                    crate::android::ask_text("GitHub token", &self.typed);
                }
                match crate::android::asked_text() {
                    Some(crate::android::Answer::Text(text)) => self.typed = text.trim().to_string(),
                    Some(crate::android::Answer::None) => self.system_keyboard = false,
                    None => {}
                }
            }
            let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            self.pastes |= ui.button("Paste").clicked();
            let filled = free && !self.typed.trim().is_empty();
            if ui.add_enabled(filled, egui::Button::new("Sign in")).clicked() || enter && filled {
                self.sign_in(self.typed.trim().to_string());
            }
        });
        ui.add_space(8.0);
        ui.strong("Sign in with a code");
        ui.label("For this GitHub has to know the editor: make an OAuth app there, tick \"Enable Device Flow\" and copy its Client ID to here. It is needed only once and is no secret.");
        ui.horizontal(|ui| {
            if ui.button("Make an app").clicked() {
                open_in_browser(NEW_APP);
            }
            let width = (ui.available_width() - 100.0).max(100.0);
            let field = ui.add(line(&mut self.account.client_id).hint_text("Client ID").desired_width(width));
            if field.lost_focus() {
                let _ = self.account.save();
            }
            let filled = free && !self.account.client_id.trim().is_empty();
            if ui.add_enabled(filled, egui::Button::new("Get a code")).clicked() {
                let _ = self.account.save();
                self.sign_in_with_code();
            }
        });
        if self.signs_in {
            return;
        }
        ui.add_space(8.0);
        ui.strong("Without signing in");
        ui.label("Only for a public repository, and without sending changes.");
        self.draw_address(ui);
    }

    fn draw_address(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let width = (ui.available_width() - 80.0).max(120.0);
            let field = ui.add(line(&mut self.filter).hint_text("owner/repository").desired_width(width));
            let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let name = repo_name(&self.filter).filter(|_| self.job.is_none());
            let clicked = ui.add_enabled(name.is_some(), egui::Button::new("Open")).clicked();
            if let Some(name) = name.filter(|_| clicked || enter) {
                let client = self.client();
                self.start("Looking into the repository", false, move |_, _| {
                    choose(&client, client.repo(&name)?, None).map(Box::new).map(Done::Chosen)
                });
            }
        });
    }

    fn draw_repos(&mut self, ui: &mut egui::Ui) {
        if self.repos.is_none() && self.job.is_none() && self.message.is_none() {
            self.list_repos();
        }
        ui.horizontal(|ui| {
            ui.strong("Which repository?");
            if ui.add_enabled(self.job.is_none(), egui::Button::new("Look again")).clicked() {
                self.list_repos();
            }
            if ui.button("Make a new one").clicked() {
                open_in_browser("https://github.com/new");
            }
        });
        self.draw_address(ui);
        let filter = self.filter.trim().to_lowercase();
        let found = |repo: &&Repo| repo.full_name.to_lowercase().contains(&filter);
        let mut wanted = None;
        let repos = self.repos.iter().flatten();
        for repo in repos.filter(found).take(100) {
            let text = format!("{}  {}", if repo.private { "🔒" } else { "🌍" }, repo.full_name);
            let mut row = egui::Button::new(text).min_size(egui::vec2(ui.available_width(), 0.0)).truncate();
            if let Some(about) = repo.description.as_ref().filter(|about| !about.is_empty()) {
                let short: String = about.chars().take(40).collect();
                row = row.shortcut_text(RichText::new(short).small());
            }
            if ui.add_enabled(self.job.is_none(), row).clicked() {
                wanted = Some(repo.clone());
            }
        }
        if self.repos.as_ref().is_some_and(Vec::is_empty) {
            ui.weak("This sign-in sees no repositories.");
        }
        if let Some(repo) = wanted {
            self.choose(repo, None);
        }
    }

    fn draw_chosen(&mut self, ui: &mut egui::Ui, known: &[PathBuf]) -> Option<Act> {
        let chosen = self.chosen.as_ref()?;
        let free = self.job.is_none();
        let (mut back, mut other, mut fetch, mut act, mut attach) = (false, None, None, None, false);
        ui.horizontal_wrapped(|ui| {
            back = ui.button("⬅ Back").clicked();
            ui.strong(&chosen.repo.full_name);
            let mut branch = chosen.branch.clone();
            ui.add_enabled_ui(free, |ui| {
                egui::ComboBox::from_id_salt("branch").selected_text(format!("Branch {branch}")).show_ui(ui, |ui| {
                    for name in &chosen.branches {
                        ui.selectable_value(&mut branch, name.clone(), name);
                    }
                });
            });
            other = (branch != chosen.branch).then_some(branch);
        });
        ui.add_space(6.0);
        ui.strong("Which project?");
        if chosen.projects.is_empty() {
            ui.label("There is no file afterday.project in this branch, so no project of the editor.");
        }
        for folder in &chosen.projects {
            let file = if folder.is_empty() { "afterday.project".into() } else { format!("{folder}/afterday.project") };
            let here = found_here(known, &chosen.repo.full_name, &chosen.branch, folder);
            let does = if here.is_some() { "Open" } else { "Download" };
            let row = egui::Button::new(format!("🎮  {file}")).shortcut_text(does);
            let row = row.min_size(egui::vec2(ui.available_width(), 0.0)).truncate();
            if ui.add_enabled(free, row).clicked() {
                match here {
                    Some(root) => act = Some(Act::Open(root)),
                    None => fetch = Some(folder.clone()),
                }
            }
        }
        if let Some(root) = &self.root {
            ui.add_space(12.0);
            let name = root.file_name().unwrap_or_default().to_string_lossy().into_owned();
            ui.strong(format!("Or put {name} into this repository"));
            ui.label("The project that is open belongs to this folder then. Nothing is sent before you press Send.");
            ui.horizontal(|ui| {
                let width = (ui.available_width() - 100.0).max(120.0);
                ui.add(line(&mut self.place).hint_text("The repository itself").desired_width(width));
                let button = egui::Button::new("Connect");
                attach = ui.add_enabled(free && chosen.repo.permissions.push, button).clicked();
            });
            if !chosen.repo.permissions.push {
                ui.weak("This sign-in may not change the repository.");
            }
        }
        if attach {
            let folder: Vec<&str> = self.place.split('/').map(str::trim).filter(|part| !part.is_empty()).collect();
            if folder.iter().any(|part| part.starts_with('.') || part.contains(['\\', ':'])) {
                self.message = Some((BAD, "That is no name for a folder".into()));
            } else {
                let link = Link::to(&chosen.repo.full_name, &chosen.branch, &folder.join("/"), &chosen.tree);
                let root = self.root.clone()?;
                self.start("Connecting the project", false, move |_, _| link.save(&root).map(|()| Done::Tied(root, link)));
            }
        } else if back {
            self.chosen = None;
        } else if let Some(branch) = other {
            self.choose(chosen.repo.clone(), Some(branch));
        } else if let Some(folder) = fetch {
            self.fetch(folder);
        }
        act
    }

    fn draw_tied(&mut self, ui: &mut egui::Ui) {
        let free = self.job.is_none();
        let signed = !self.account.token.is_empty();
        let Some(tied) = &mut self.tied else { return };
        let (mut look, mut update, mut send, mut sign_in) = (false, None, false, false);
        let link = &mut tied.link;
        ui.horizontal_wrapped(|ui| {
            ui.strong(&link.repo);
            ui.weak(format!("Branch {}", link.branch));
            if !link.folder.is_empty() {
                ui.weak(format!("Folder {}", link.folder));
            }
        });
        ui.horizontal_wrapped(|ui| {
            look = ui.add_enabled(free, egui::Button::new("Look for changes")).clicked();
            if ui.button("Show on GitHub").clicked() {
                let place = link.folder.split('/').map(|part| part.replace(' ', "%20")).collect::<Vec<_>>().join("/");
                open_in_browser(&format!("{SITE}/{}/tree/{}/{place}", link.repo, link.branch));
            }
            if ui.add_enabled(free, egui::Button::new("Disconnect")).clicked() {
                self.asks_to_part = true;
            }
        });
        if ui.checkbox(&mut link.auto, "Update by itself").on_hover_text("As soon as something new is on GitHub").changed() {
            if let Err(problem) = link.save(&tied.root) {
                self.message = Some((BAD, problem.to_string()));
            }
        }
        ui.separator();
        ui.strong("From GitHub");
        match &tied.look {
            None => drop(ui.weak("Not looked yet")),
            Some(look) => {
                if let Some(new) = &look.new {
                    let conflicts = new.conflicts();
                    ui.colored_label(CAREFUL, format!("{} to update", many(new.steps.len(), "file")));
                    if conflicts.is_empty() {
                        let button = egui::Button::new(RichText::new("Update").strong().color(Color32::WHITE));
                        if ui.add_enabled(free, button.fill(Color32::from_rgb(36, 122, 62))).clicked() {
                            update = Some(Keep::Ask);
                        }
                    } else {
                        ui.label("These were changed here and on GitHub. Which ones do you want?");
                        for path in conflicts.iter().take(12) {
                            ui.monospace(path);
                        }
                        if conflicts.len() > 12 {
                            ui.weak(format!("and {} more", conflicts.len() - 12));
                        }
                        ui.horizontal_wrapped(|ui| {
                            if ui.add_enabled(free, egui::Button::new("Keep mine")).clicked() {
                                update = Some(Keep::Mine);
                            }
                            let theirs = egui::Button::new("Take those from GitHub");
                            if ui.add_enabled(free, theirs).on_hover_text("Yours go to .adgit/backup").clicked() {
                                update = Some(Keep::Theirs);
                            }
                        });
                        ui.weak("Everything else is updated in both cases.");
                    }
                } else {
                    ui.colored_label(GOOD, "✔ Up to date");
                }
                for commit in &look.history {
                    ui.horizontal_wrapped(|ui| {
                        ui.weak(&commit.day);
                        ui.label(&commit.title);
                        ui.weak(&commit.author);
                    });
                }
            }
        }
        ui.separator();
        let changes = tied.look.as_ref().map(|look| look.changes.as_slice()).unwrap_or_default();
        ui.strong("Your changes");
        if changes.is_empty() {
            ui.weak("None. Only what is saved counts.");
        } else if signed {
            let count = changes.iter().filter(|change| !tied.left.contains(&change.path)).count();
            ui.horizontal(|ui| {
                let width = (ui.available_width() - 140.0).max(120.0);
                ui.add(line(&mut tied.message).hint_text("What did you change?").desired_width(width));
                let filled = free && count > 0 && !tied.message.trim().is_empty();
                send = ui.add_enabled(filled, egui::Button::new(format!("Send {}", many(count, "file")))).clicked();
            });
            if changes.len() > 1 {
                ui.horizontal(|ui| {
                    if ui.button("All").clicked() {
                        tied.left = changes.iter().filter(|c| c.secret).map(|c| c.path.clone()).collect();
                    }
                    if ui.button("None").clicked() {
                        tied.left = changes.iter().map(|c| c.path.clone()).collect();
                    }
                });
            }
        } else {
            ui.horizontal(|ui| {
                ui.label("To send them, sign in.");
                sign_in = ui.button("Sign in").clicked();
            });
        }
        if changes.iter().any(|change| change.secret) {
            ui.colored_label(CAREFUL, "⚠ Files that look like keys or passwords are left out.");
        }
        for change in changes.iter().take(300) {
            ui.horizontal(|ui| {
                let mut goes = !tied.left.contains(&change.path);
                let (sign, color) = match change.kind {
                    Kind::Added => ("+", GOOD),
                    Kind::Changed => ("•", CAREFUL),
                    Kind::Deleted => ("−", BAD),
                };
                let text = format!("{sign} {}{}", change.path, if change.secret { "  ⚠" } else { "" });
                if ui.checkbox(&mut goes, RichText::new(text).color(color)).changed() {
                    if goes {
                        tied.left.remove(&change.path);
                    } else {
                        tied.left.insert(change.path.clone());
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add_enabled(free, egui::Button::new("⟲")).on_hover_text("Take this change back").clicked() {
                        self.asks_to_restore = Some(change.path.clone());
                    }
                });
            });
        }
        if changes.len() > 300 {
            ui.weak(format!("and {} more", changes.len() - 300));
        }
        if look {
            self.look(false);
        } else if send {
            self.send();
        } else if let Some(keep) = update {
            self.get_update(keep, false);
        } else if sign_in {
            self.signs_in = true;
        }
    }

    fn draw_questions(&mut self, ctx: &egui::Context) {
        if self.asks_to_part {
            let text = "The project stays on this device and on GitHub, but the two go separate ways.";
            if let Some(yes) = ask(ctx, "Disconnect from GitHub?", text, ["Disconnect", "Keep"]) {
                self.asks_to_part = false;
                if let (true, Some(root)) = (yes, self.root.clone()) {
                    match Link::forget(&root) {
                        Ok(()) => self.tie(None),
                        Err(problem) => self.message = Some((BAD, problem.to_string())),
                    }
                }
            }
        }
        if let Some(path) = &self.asks_to_restore {
            let text = "The file becomes what it was after the last update. Yours goes to .adgit/backup.";
            if let Some(yes) = ask(ctx, &format!("Take back {path}?"), text, ["Take back", "Keep"]) {
                let path = path.clone();
                self.asks_to_restore = None;
                if let (true, Some(tied)) = (yes, &self.tied) {
                    let (client, root, mut link) = (self.client(), tied.root.clone(), tied.link.clone());
                    self.start("Taking back a change", false, move |_, _| {
                        ad_github::restore(&client, &root, &mut link, &path).map(|()| Done::Restored(link))
                    });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copied_token_is_pasted_and_a_copied_text_is_not() {
        let mut github = GitHub::default();
        github.paste(Some(" github_pat_abc\n".into()));
        assert_eq!((github.typed.as_str(), github.message.is_none()), ("github_pat_abc", true));
        github.paste(Some("Generate a new token".into()));
        assert!(github.message.take().is_some());
        github.paste(None);
        assert_eq!((github.typed.as_str(), github.message.is_some()), ("github_pat_abc", true));
    }

    #[test]
    fn a_repository_is_known_by_its_name_and_its_address() {
        for typed in ["me/game", " https://github.com/me/game/ ", "https://github.com/me/game.git", "github.com/me/game/tree/main"] {
            assert_eq!(repo_name(typed).as_deref(), Some("me/game"), "{typed}");
        }
        assert_eq!(repo_name("game"), None);
        assert_eq!(repo_name("me/"), None);
    }

    #[test]
    fn a_new_project_never_goes_over_another() {
        let projects = std::env::temp_dir().join(format!("ad_github_folder_{}", std::process::id()));
        assert_eq!(new_folder(&projects, "Fish"), projects.join("Fish"));
        // One that was not fetched to its end.
        fs::create_dir_all(projects.join("Fish/.adgit/new")).unwrap();
        assert_eq!(new_folder(&projects, "Fish"), projects.join("Fish"));
        fs::write(projects.join("Fish/afterday.project"), "Fish").unwrap();
        assert_eq!(new_folder(&projects, "Fish"), projects.join("Fish 2"));
        let link = Link { repo: "me/game".into(), branch: "main".into(), folder: "Fish".into(), ..Default::default() };
        link.save(&projects.join("Fish")).unwrap();
        let known = [projects.join("Fish")];
        assert_eq!(found_here(&known, "me/game", "main", "Fish").as_ref(), known.first());
        assert_eq!(found_here(&known, "me/game", "other", "Fish"), None);
        fs::remove_dir_all(projects).unwrap();
    }
}
