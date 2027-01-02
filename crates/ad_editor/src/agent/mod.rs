//! The AI agent: a chat beside the editor. The user names the AI service, the model asks for tools,
//! and the editor does what it asks, one thing in a frame at most.

mod antigravity;
mod api;
mod claude;
mod grok;
mod markdown;
mod models;
mod providers;
mod remote;
mod scene;
mod team;
mod tools;

use std::collections::VecDeque;
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::time::Instant;

use egui::accesskit::{NodeId, TreeUpdate};
use serde_json::Value;

use self::api::{Call, Output, Reply, Service};
use self::providers::Providers;
use self::remote::Remote;
use self::tools::Next;
use crate::dock;
use crate::settings::{self, Settings};
use crate::GpuApp;

/// After so many answers of the model to one message it has to be told to go on.
const MOST_TURNS: u32 = 80;
/// Frames the editor gets after input before its result is looked at.
const SETTLE: u8 = 3;

enum Line {
    User(String),
    Ai(String),
    Tool(String),
    Problem(String),
}

enum Wait {
    Input(u8),
    Until(Instant),
    Picture(u8),
}

enum Job {
    Asking(Receiver<Result<Reply, String>>),
    Working(Work),
}

/// The tools of one answer, used one after another.
struct Work {
    calls: VecDeque<Call>,
    outputs: Vec<Output>,
    waits: Option<(String, Wait)>,
    /// Sub-agents of this answer that are still at work.
    team: Option<team::Team>,
}

/// What the tools work with.
struct Hands<'a> {
    app: &'a mut GpuApp,
    remote: &'a mut Remote,
    tree: Option<&'a TreeUpdate>,
    panel: Option<(NodeId, egui::Rect)>,
}

impl Work {
    fn new(calls: VecDeque<Call>) -> Self {
        Self {
            calls,
            outputs: Vec::new(),
            waits: None,
            team: None,
        }
    }

    /// Uses the next tool, or waits for the one in use. True when all have given their result.
    fn advance(&mut self, hands: &mut Hands, lines: &mut Vec<Line>) -> bool {
        if let Some((id, wait)) = &mut self.waits {
            let output = match wait {
                Wait::Input(_) if hands.remote.is_busy() => return false,
                Wait::Input(0) => Ok(("Done".to_string(), None)),
                Wait::Input(frames) | Wait::Picture(frames @ 1..) => {
                    *frames -= 1;
                    return false;
                }
                Wait::Picture(0) => {
                    tools::picture(hands.app).map(|png| ("The 3D view:".to_string(), Some(png)))
                }
                Wait::Until(then) if Instant::now() < *then => return false,
                Wait::Until(_) => Ok(("The time has passed".to_string(), None)),
            };
            let id = std::mem::take(id);
            self.outputs.push(match output {
                Ok((text, picture)) => Output {
                    id,
                    text,
                    failed: false,
                    picture,
                },
                Err(why) => failed(id, &why),
            });
            self.waits = None;
        } else if let Some(call) = self.calls.pop_front() {
            lines.push(Line::Tool(told(&call)));
            let done = call.input.and_then(|input| {
                tools::run(
                    hands.app,
                    hands.remote,
                    hands.tree,
                    hands.panel,
                    &call.name,
                    &input,
                )
            });
            match done {
                Ok(Next::Now(text)) => self.outputs.push(Output {
                    id: call.id,
                    text,
                    failed: false,
                    picture: None,
                }),
                Ok(Next::AfterInput) => self.waits = Some((call.id, Wait::Input(SETTLE))),
                Ok(Next::After(time)) => {
                    self.waits = Some((call.id, Wait::Until(Instant::now() + time)))
                }
                Ok(Next::Picture) => self.waits = Some((call.id, Wait::Picture(2))),
                Err(why) => self.outputs.push(failed(call.id, &why)),
            }
        } else {
            return true;
        }
        false
    }
}

#[derive(Default)]
pub struct Agent {
    pub open: bool,
    /// As it stands in the settings, and as the file has it.
    providers: Providers,
    saved: Providers,
    setup: bool,
    /// The conversation, in the words of the service. Only ever appended to.
    history: Vec<Value>,
    /// Whom the conversation was held with.
    talks_to: Option<Service>,
    lines: Vec<Line>,
    typed: String,
    job: Option<Job>,
    turns: u32,
    remote: Remote,
    /// The limits of the account of Claude Code.
    usage: claude::Usage,
    /// Signing in to Antigravity.
    login: antigravity::Login,
    /// Signing in to Grok.
    grok_login: grok::Login,
    /// The lists of models of the services.
    models: models::Models,
    /// What was on the screen in the last frame.
    tree: Option<TreeUpdate>,
    panel: Option<(NodeId, egui::Rect)>,
    pastes: bool,
    note: String,
}

fn file() -> Option<std::path::PathBuf> {
    Some(settings::folder()?.join("agent.json"))
}

/// One line about a call, for the chat.
fn told(call: &Call) -> String {
    let Ok(input) = &call.input else {
        return call.name.clone();
    };
    let about = [
        "path", "name", "actor", "action", "topic", "key", "text", "id", "task",
    ]
    .iter()
    .find_map(|key| match &input[*key] {
        Value::String(text) => Some(text.chars().take(50).collect::<String>()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    });
    match about {
        Some(about) => format!("{} {about}", call.name),
        None => call.name.clone(),
    }
}

fn failed(id: String, why: &str) -> Output {
    Output {
        id,
        text: why.into(),
        failed: true,
        picture: None,
    }
}

impl Agent {
    pub fn load(&mut self) {
        let read = || ad_core::notes::read(&file()?).ok();
        let stored = read().and_then(|text| Providers::read(&text));
        self.setup = stored.is_none();
        self.providers = stored.unwrap_or_default();
        self.saved = self.providers.clone();
    }

    /// Whatever was changed is written down at once: nothing has to be remembered to be saved.
    fn keep(&mut self) {
        if let Some(folder) = crate::settings::folder() {
            self.providers
                .separate_accounts(&folder.join("agy_accounts"), &folder.join("grok_accounts"));
        }
        if self.providers == self.saved {
            return;
        }
        self.saved = self.providers.clone();
        let Some(file) = file() else { return };
        let text = serde_json::to_string_pretty(&self.providers).unwrap_or_default();
        self.note = match ad_core::notes::write(&file, &text) {
            Ok(()) => "Saved on this device".into(),
            Err(error) => format!("Not saved: {error}"),
        };
    }

    pub fn is_busy(&self) -> bool {
        self.job.is_some()
    }

    /// The input that the AI gives in this frame.
    pub fn take_input(&mut self, input: &mut egui::RawInput) {
        if let Some(step) = self.remote.next_step() {
            input.events.extend(step);
        }
    }

    pub fn saw(&mut self, tree: Option<TreeUpdate>) {
        if tree.is_some() {
            self.tree = tree;
        }
    }

    pub fn wants_to_paste(&self) -> bool {
        self.pastes
    }

    pub fn paste(&mut self, copied: Option<String>) {
        self.pastes = false;
        match copied {
            Some(text) => {
                self.providers.provider().key = text.trim().to_string();
                self.keep();
            }
            None => self.note = "Nothing was copied".into(),
        }
    }

    fn send(&mut self) {
        let text = self.typed.trim().to_string();
        if text.is_empty() || self.job.is_some() {
            return;
        }
        let service = self.providers.service();
        if service.url.trim().is_empty() || service.model.trim().is_empty() {
            self.setup = true;
            self.note = "Give the address and the model first".into();
            return;
        }
        if self.talks_to.as_ref() != Some(&service) {
            let goes_on = self
                .talks_to
                .as_ref()
                .is_some_and(|before| api::can_go_on(before, &service));
            if goes_on {
                api::hand_over(&mut self.history, &service);
            } else if !self.history.is_empty() {
                self.lines
                    .push(Line::Problem("Another service: a new chat begins.".into()));
                self.history.clear();
            }
            self.talks_to = Some(service);
        }
        self.typed.clear();
        self.lines.push(Line::User(text.clone()));
        self.history.push(api::user(&text));
        self.turns = 0;
        self.ask();
    }

    fn ask(&mut self) {
        let Some(service) = self.talks_to.clone() else {
            return;
        };
        if self.turns == MOST_TURNS {
            self.lines.push(Line::Problem(format!(
                "Paused after {MOST_TURNS} steps. Write \"go on\" to continue."
            )));
            self.job = None;
            return;
        }
        self.turns += 1;
        let history = self.history.clone();
        let may_delegate = self.providers.sub_agents.on;
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let mut tools = tools::all(service.sees);
            if may_delegate {
                tools.push(tools::sub_agent());
            }
            let _ = tx.send(api::send(&service, tools::SYSTEM, &tools, &history));
        });
        self.job = Some(Job::Asking(rx));
    }

    fn results(&mut self, outputs: Vec<Output>) {
        if let Some(service) = &self.talks_to {
            self.history
                .extend(api::results(service.protocol, &outputs));
        }
    }

    fn stop(&mut self) {
        self.remote.stop();
        if let Some(Job::Working(Work {
            calls,
            mut outputs,
            waits,
            team,
        })) = self.job.take()
        {
            outputs.extend(
                team.into_iter()
                    .flat_map(|team| team.reports("The user stopped you")),
            );
            // Every call has to be answered, or the conversation cannot go on.
            let open = waits
                .map(|(id, _)| id)
                .into_iter()
                .chain(calls.into_iter().map(|call| call.id));
            outputs.extend(open.map(|id| failed(id, "The user stopped you")));
            self.results(outputs);
        }
        self.lines.push(Line::Problem("Stopped".into()));
    }

    fn answered(&mut self, reply: Result<Reply, String>) {
        self.job = None;
        self.usage.outdated();
        let reply = match reply {
            Ok(reply) => reply,
            Err(problem) => return self.lines.push(Line::Problem(problem)),
        };
        if !reply.text.is_empty() {
            self.lines.push(Line::Ai(reply.text));
        }
        if let Some(problem) = reply.problem {
            self.lines.push(Line::Problem(problem));
        }
        let Some(message) = reply.message else { return };
        self.history.push(message);
        if !reply.calls.is_empty() {
            self.job = Some(Job::Working(Work::new(reply.calls.into())));
        }
    }

    /// One step of the work, after a frame was drawn.
    pub fn step(&mut self, app: &mut GpuApp) {
        match &mut self.job {
            None => {}
            Some(Job::Asking(answer)) => match answer.try_recv() {
                Ok(reply) => self.answered(reply),
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    self.answered(Err("Asking the AI failed".into()))
                }
            },
            Some(Job::Working(work)) => {
                let mut hands = Hands {
                    app,
                    remote: &mut self.remote,
                    tree: self.tree.as_ref(),
                    panel: self.panel,
                };
                if let Some(team) = &mut work.team {
                    if team.step(&mut self.lines, |sub, lines| sub.advance(&mut hands, lines)) {
                        let team = work.team.take().expect("it was just stepped");
                        work.outputs.extend(team.reports("It did not finish"));
                    }
                } else if work.waits.is_none()
                    && work
                        .calls
                        .front()
                        .is_some_and(|c| c.name == tools::SUB_AGENT)
                {
                    // All asked for in this answer start together.
                    let (theirs, others): (Vec<Call>, Vec<Call>) = std::mem::take(&mut work.calls)
                        .into_iter()
                        .partition(|c| c.name == tools::SUB_AGENT);
                    work.calls = others.into();
                    match self
                        .talks_to
                        .as_ref()
                        .filter(|_| self.providers.sub_agents.on)
                    {
                        Some(main) => {
                            let service = self.providers.sub_service(main);
                            work.team = Some(team::Team::start(
                                theirs,
                                service,
                                &mut self.lines,
                                &mut work.outputs,
                            ));
                        }
                        None => work.outputs.extend(
                            theirs
                                .into_iter()
                                .map(|c| failed(c.id, "Sub-agents are switched off")),
                        ),
                    }
                } else if work.advance(&mut hands, &mut self.lines) {
                    let outputs = std::mem::take(&mut work.outputs);
                    self.results(outputs);
                    self.ask();
                }
            }
        }
    }

    /// The panel takes its place before the other panels of the editor.
    pub fn draw(&mut self, ui: &mut egui::Ui, layout: &mut Settings) {
        // The tree of widgets is made only while somebody reads it.
        if self.is_busy() {
            ui.ctx().enable_accesskit();
        } else {
            ui.ctx().disable_accesskit();
            self.tree = None;
        }
        self.panel = None;
        if !self.open {
            return;
        }
        if layout.floating.contains(dock::AGENT) {
            let ctx = ui.ctx().clone();
            let mut id = None;
            let shown = dock::window(
                &ctx,
                layout,
                dock::AGENT,
                "AI agent",
                [640.0, 90.0, 360.0, 520.0],
                |ui| {
                    id = Some(ui.unique_id().accesskit_id());
                    self.content(ui, None);
                },
            );
            self.panel = id.zip(shown).map(|(id, response)| (id, response.rect));
            return;
        }
        let screen = ui.ctx().content_rect();
        let panel = if screen.width() < screen.height() || screen.width() < 700.0 {
            egui::Panel::bottom("agent_bottom")
                .resizable(true)
                .default_size(screen.height() * 0.45)
        } else {
            egui::Panel::right("agent_panel")
                .resizable(true)
                .default_size(340.0)
                .size_range(240.0..=screen.width() * 0.5)
        };
        let shown = panel.show(ui, |ui| {
            let id = ui.unique_id().accesskit_id();
            self.content(ui, Some(layout));
            ui.take_available_height();
            id
        });
        self.panel = Some((shown.inner, shown.response.rect));
    }

    /// `docked` is the layout while the chat is a panel: a window has its title and its own cross.
    fn content(&mut self, ui: &mut egui::Ui, docked: Option<&mut Settings>) {
        ui.horizontal(|ui| {
            if docked.is_some() {
                ui.heading("AI agent");
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Close").clicked() {
                    self.open = false;
                }
                if let Some(layout) = docked {
                    // The AI's own clicks must not take the chat apart.
                    if self.job.is_none() && dock::pull_button(ui) {
                        layout.floating.insert(dock::AGENT.to_string());
                        layout.save();
                    }
                }
                ui.toggle_value(&mut self.setup, "Settings");
                if ui
                    .add_enabled(self.job.is_none(), egui::Button::new("New chat"))
                    .clicked()
                {
                    self.history.clear();
                    self.lines.clear();
                }
            });
        });
        // Who answers cannot change in the middle of the work.
        ui.add_enabled_ui(self.job.is_none(), |ui| {
            // While the settings are typed into, the address or the key is not whole yet.
            let typing = self.setup && ui.ctx().egui_wants_keyboard_input();
            // Before anyone is asked: a Grok profile with no folder would use the account of the terminal.
            if let Some(folder) = crate::settings::folder() {
                self.providers
                    .separate_accounts(&folder.join("agy_accounts"), &folder.join("grok_accounts"));
            }
            let told = self
                .models
                .follow(&mut self.providers, typing)
                .map(String::from);
            providers::pick(ui, &mut self.providers);
            providers::pick_sub_agents(ui, &mut self.providers);
            let service = self.providers.service();
            if matches!(
                service.protocol,
                api::Protocol::ClaudeCode | api::Protocol::Antigravity | api::Protocol::Grok
            ) {
                self.usage.show(ui, &service);
            }
            if self.setup {
                let room = ui.available_height() * 0.65;
                egui::ScrollArea::vertical()
                    .id_salt("agent_settings")
                    .max_height(room)
                    .show(ui, |ui| {
                        self.pastes |= providers::edit(ui, &mut self.providers);
                        ui.horizontal_wrapped(|ui| {
                            if ui.button("Fetch models").clicked() {
                                self.models.forget();
                            }
                            ui.weak(told.as_deref().unwrap_or_default());
                        });
                        let service = self.providers.service();
                        let signed_in = match service.protocol {
                            api::Protocol::Antigravity => self.login.show(ui, &service),
                            api::Protocol::Grok => self.grok_login.show(ui, &service),
                            _ => false,
                        };
                        if signed_in {
                            self.usage.outdated();
                            self.models.forget();
                        }
                        ui.weak(&self.note);
                    });
            }
        });
        self.keep();
        ui.separator();
        egui::Panel::bottom("agent_input").show(ui, |ui| self.input(ui));
        egui::ScrollArea::vertical().auto_shrink(false).stick_to_bottom(true).show(ui, |ui| {
            if self.lines.is_empty() {
                ui.weak("It can build scenes, write scripts and click in the editor. Scene changes can be undone.");
            }
            for (number, line) in self.lines.iter().enumerate() {
                match line {
                    Line::User(text) => {
                        ui.add_space(8.0);
                        ui.strong(format!("You: {text}"));
                    }
                    Line::Ai(text) => {
                        ui.add_space(4.0);
                        ui.push_id(number, |ui| markdown::show(ui, text));
                    }
                    Line::Tool(text) => {
                        ui.weak(format!("• {text}"));
                    }
                    Line::Problem(text) => {
                        ui.colored_label(egui::Color32::from_rgb(245, 194, 66), text);
                    }
                }
            }
        });
    }

    /// The field for the next message, at the bottom of the panel.
    fn input(&mut self, ui: &mut egui::Ui) {
        let enter = egui::KeyboardShortcut::new(egui::Modifiers::SHIFT, egui::Key::Enter);
        let field = egui::TextEdit::multiline(&mut self.typed)
            .hint_text("What should the AI do? Enter sends")
            .desired_rows(3)
            .desired_width(f32::INFINITY)
            .return_key(enter);
        let field = ui.add(field);
        if field.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter) && !i.modifiers.shift)
        {
            self.send();
        }
        ui.horizontal(|ui| {
            if self.job.is_some() {
                if ui.button("Stop").clicked() {
                    self.stop();
                }
                ui.spinner();
                ui.weak("working");
            } else {
                if ui.button("Send").clicked() {
                    self.send();
                }
                let waits = matches!(self.lines.last(), Some(Line::Problem(_)))
                    && self
                        .history
                        .last()
                        .is_some_and(|m| m["role"] != "assistant");
                if waits && ui.button("Try again").clicked() {
                    self.turns = 0;
                    self.ask();
                }
            }
        });
    }
}
