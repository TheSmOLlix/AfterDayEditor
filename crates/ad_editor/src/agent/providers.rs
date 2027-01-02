//! The AI services the user has set up, each with its models, and which of them is talked to now.

use std::path::Path;

use serde::{Deserialize, Serialize};

use super::api::{Protocol, Service};

/// What is remembered about one model.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Model {
    pub name: String,
    /// It understands pictures.
    pub sees: bool,
    /// How hard it thinks; empty for what the service does by itself.
    pub effort: String,
}

impl Default for Model {
    fn default() -> Self {
        Self {
            name: String::new(),
            sees: true,
            effort: String::new(),
        }
    }
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Provider {
    pub name: String,
    pub protocol: Protocol,
    pub url: String,
    pub key: String,
    pub models: Vec<Model>,
    /// Which of the models answers.
    pub model: usize,
}

/// Name, way of talking, address and a first model of the services that are offered.
pub const PRESETS: [(&str, Protocol, &str, &str); 9] = [
    (
        "Anthropic",
        Protocol::Anthropic,
        "https://api.anthropic.com",
        "claude-opus-5-6",
    ),
    ("OpenAI", Protocol::OpenAi, "https://api.openai.com/v1", ""),
    (
        "OpenRouter",
        Protocol::OpenAi,
        "https://openrouter.ai/api/v1",
        "",
    ),
    ("Ollama", Protocol::OpenAi, "http://localhost:11434/v1", ""),
    (
        "LM Studio",
        Protocol::OpenAi,
        "http://localhost:1234/v1",
        "",
    ),
    (
        "Claude Code",
        Protocol::ClaudeCode,
        "claude",
        "claude-sonnet-5-6",
    ),
    (
        "Antigravity",
        Protocol::Antigravity,
        "agy",
        "gemini-4-neon-medium",
    ),
    (
        "Grok (xAI API)",
        Protocol::OpenAi,
        "https://api.x.ai/v1",
        "grok-4.7",
    ),
    ("Grok", Protocol::Grok, "grok", "grok-4.7"),
];

impl Provider {
    pub fn preset(which: usize) -> Self {
        let (name, protocol, url, model) = PRESETS[which];
        let sees = !protocol.text_only();
        let named = |name: &str| Model {
            name: name.into(),
            sees,
            ..Model::default()
        };
        let mut models = vec![named(model)];
        if protocol == Protocol::ClaudeCode {
            models.extend(
                CLAUDE_MODELS
                    .iter()
                    .filter(|other| **other != model)
                    .take(5)
                    .map(|other| named(other)),
            );
        }
        if protocol == Protocol::Antigravity {
            let more = [
                "gemini-4-neon-high",
                "gemini-4-carbon-medium",
                "gemini-helium-medium",
                "gemini-4-hydrogen-medium",
            ];
            models.extend(more.into_iter().map(named));
        }
        if protocol == Protocol::Grok {
            let more = ["grok-4.7-build-fast", "grok-4.6", "grok-4.5"];
            models.extend(more.into_iter().map(named));
        }
        Self {
            name: name.into(),
            protocol,
            url: url.into(),
            key: String::new(),
            models,
            model: 0,
        }
    }

    pub fn current(&self) -> Option<&Model> {
        self.models.get(self.model)
    }

    pub fn remove_model(&mut self, which: usize) {
        self.models.remove(which);
        if self.model > which || self.model == self.models.len() {
            self.model = self.model.saturating_sub(1);
        }
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Providers {
    pub providers: Vec<Provider>,
    pub active: usize,
    #[serde(default)]
    pub sub_agents: SubAgents,
}

/// Whether the agent may give work away, and to whom.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SubAgents {
    pub on: bool,
    /// The name of a provider; empty for the one that leads.
    pub provider: String,
    /// Empty for the model chosen there.
    pub model: String,
}

impl Default for Providers {
    fn default() -> Self {
        Self {
            providers: vec![Provider::preset(0)],
            active: 0,
            sub_agents: SubAgents::default(),
        }
    }
}

impl Providers {
    /// The settings file of now, or the one from when there was only one service.
    pub fn read(text: &str) -> Option<Self> {
        if let Ok(mut found) = serde_json::from_str::<Self>(text) {
            if found.providers.is_empty() {
                return Some(Self::default());
            }
            found.active = found.active.min(found.providers.len() - 1);
            for provider in &mut found.providers {
                provider.model = provider.model.min(provider.models.len().saturating_sub(1));
            }
            return Some(found);
        }
        let old: serde_json::Value = serde_json::from_str(text).ok()?;
        old.get("url")?;
        let old: Service = serde_json::from_value(old).ok()?;
        let name = PRESETS
            .iter()
            .find(|preset| preset.2 == old.url)
            .map_or("My service", |preset| preset.0);
        let provider = Provider {
            name: name.into(),
            protocol: old.protocol,
            url: old.url,
            key: old.key,
            models: vec![Model {
                name: old.model,
                sees: old.sees,
                effort: String::new(),
            }],
            model: 0,
        };
        Some(Self {
            providers: vec![provider],
            active: 0,
            sub_agents: SubAgents::default(),
        })
    }

    /// Gives every Antigravity and Grok profile that has none a folder for its account, so that
    /// their sign-ins never mix. A folder that is already there is left alone: it may hold the
    /// sign-in of a profile that was removed.
    pub fn separate_accounts(&mut self, agy: &Path, grok: &Path) {
        self.own_folders(Protocol::Antigravity, agy);
        self.own_folders(Protocol::Grok, grok);
    }

    fn own_folders(&mut self, protocol: Protocol, base: &Path) {
        for number in 0..self.providers.len() {
            let provider = &self.providers[number];
            if provider.protocol != protocol || !provider.key.is_empty() {
                continue;
            }
            let free = (1..)
                .map(|n| base.join(format!("profile{n}")))
                .find(|folder| {
                    !folder.exists() && self.providers.iter().all(|p| Path::new(&p.key) != folder)
                });
            if let Some(folder) = free {
                self.providers[number].key = folder.to_string_lossy().into_owned();
            }
        }
    }

    pub fn provider(&mut self) -> &mut Provider {
        &mut self.providers[self.active]
    }

    pub fn add(&mut self, which: usize) {
        self.providers.push(Provider::preset(which));
        self.active = self.providers.len() - 1;
    }

    /// The last one stays: there is always something to fill in.
    pub fn remove_active(&mut self) {
        if self.providers.len() > 1 {
            self.providers.remove(self.active);
            self.active = self.active.saturating_sub(1);
        }
    }

    /// What is asked now.
    pub fn service(&self) -> Service {
        self.service_of(&self.providers[self.active], "")
    }

    /// Whom the sub-agents of `leader` are asked.
    pub fn sub_service(&self, leader: &Service) -> Service {
        let chosen = &self.sub_agents;
        match self
            .providers
            .iter()
            .find(|provider| provider.name == chosen.provider)
        {
            Some(provider) => self.service_of(provider, &chosen.model),
            None if chosen.model.is_empty() => leader.clone(),
            None => self.service_of(&self.providers[self.active], &chosen.model),
        }
    }

    /// `provider` with the model of that name, or else with its chosen one.
    fn service_of(&self, provider: &Provider, named: &str) -> Service {
        let model = provider
            .models
            .iter()
            .find(|model| model.name == named)
            .or(provider.current());
        let model = model.cloned().unwrap_or_default();
        Service {
            protocol: provider.protocol,
            url: provider.url.clone(),
            model: model.name,
            key: provider.key.clone(),
            sees: model.sees && !provider.protocol.text_only(),
            effort: model.effort,
        }
    }
}

/// The versions of Claude that can be asked for by name.
pub const CLAUDE_MODELS: [&str; 11] = [
    "claude-opus-5-6",
    "claude-sonnet-5-6",
    "claude-haiku-5-5",
    "claude-fable-5-2",
    "claude-opus-5-5",
    "claude-sonnet-5-5",
    "claude-fable-5-1",
    "claude-opus-5",
    "claude-sonnet-5",
    "claude-sonnet-4-6",
    "claude-haiku-4-5",
];

/// Models offered before `grok models` has answered.
const GROK_MODELS: [&str; 4] = ["grok-4.7", "grok-4.7-build-fast", "grok-4.6", "grok-4.5"];

/// The models of Antigravity; how hard they think is the end of the name.
const ANTIGRAVITY_MODELS: [&str; 23] = [
    "gemini-4-neon-low",
    "gemini-4-neon-medium",
    "gemini-4-neon-high",
    "gemini-4-neon-xhigh",
    "gemini-4-carbon-low",
    "gemini-4-carbon-medium",
    "gemini-4-carbon-high",
    "gemini-helium-low",
    "gemini-helium-medium",
    "gemini-helium-high",
    "gemini-helium-xhigh",
    "gemini-4-hydrogen-low",
    "gemini-4-hydrogen-medium",
    "gemini-4-hydrogen-high",
    "gemini-4-hydrogen-xhigh",
    "gemini-pro-orchestrator",
    "gemini-pro-orchestrator-neon",
    "claude-opus-5-5-low",
    "claude-opus-5-5-medium",
    "claude-opus-5-5-high",
    "claude-sonnet-5-5-low",
    "claude-sonnet-5-5-medium",
    "claude-sonnet-5-5-high",
];

/// How hard a model can be told to think, in each way of talking.
fn efforts(protocol: Protocol) -> &'static [&'static str] {
    match protocol {
        Protocol::Anthropic => &["low", "medium", "high", "xhigh", "max"],
        Protocol::OpenAi => &["low", "medium", "high"],
        Protocol::ClaudeCode => &["low", "medium", "high", "xhigh", "max", "ultracode"],
        // The name of the model says it.
        Protocol::Antigravity => &[],
        Protocol::Grok => &["none", "minimal", "low", "medium", "high", "xhigh", "max"],
    }
}

/// The lists for changing who answers and how.
pub fn pick(ui: &mut egui::Ui, all: &mut Providers) {
    ui.horizontal_wrapped(|ui| {
        let name = all.provider().name.clone();
        egui::ComboBox::from_id_salt("agent_provider")
            .selected_text(name)
            .show_ui(ui, |ui| {
                for (number, provider) in all.providers.iter().enumerate() {
                    ui.selectable_value(&mut all.active, number, &provider.name);
                }
            });
        let provider = all.provider();
        let name = provider
            .current()
            .map(|model| model.name.clone())
            .filter(|name| !name.is_empty());
        egui::ComboBox::from_id_salt("agent_model")
            .selected_text(name.unwrap_or_else(|| "no model".into()))
            .show_ui(ui, |ui| {
                for (number, model) in provider.models.iter().enumerate() {
                    if !model.name.is_empty() {
                        ui.selectable_value(&mut provider.model, number, &model.name);
                    }
                }
            });
        let choices = efforts(provider.protocol);
        if let Some(model) = provider
            .models
            .get_mut(provider.model)
            .filter(|_| !choices.is_empty())
        {
            let shown = if model.effort.is_empty() {
                "effort: default"
            } else {
                &model.effort
            };
            egui::ComboBox::from_id_salt("agent_effort")
                .selected_text(shown.to_string())
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut model.effort, String::new(), "default");
                    for choice in choices {
                        ui.selectable_value(&mut model.effort, choice.to_string(), *choice);
                    }
                });
        }
    });
}

/// The switch for sub-agents and, when they are on, who they are.
pub fn pick_sub_agents(ui: &mut egui::Ui, all: &mut Providers) {
    ui.horizontal_wrapped(|ui| {
        let chosen = &mut all.sub_agents;
        ui.checkbox(&mut chosen.on, "Sub-agents").on_hover_text(
            "The agent may give parts of the work to more of the AI. It uses up limits faster.",
        );
        if !chosen.on {
            return;
        }
        let shown = if chosen.provider.is_empty() {
            "same provider"
        } else {
            &chosen.provider
        };
        egui::ComboBox::from_id_salt("sub_provider")
            .selected_text(shown.to_string())
            .show_ui(ui, |ui| {
                let mut changed = ui
                    .selectable_value(&mut chosen.provider, String::new(), "same provider")
                    .changed();
                for provider in &all.providers {
                    changed |= ui
                        .selectable_value(
                            &mut chosen.provider,
                            provider.name.clone(),
                            &provider.name,
                        )
                        .changed();
                }
                // A model of one provider is not known to another.
                if changed {
                    chosen.model.clear();
                }
            });
        let provider = all
            .providers
            .iter()
            .find(|p| p.name == chosen.provider)
            .unwrap_or(&all.providers[all.active]);
        let shown = if chosen.model.is_empty() {
            "same model"
        } else {
            &chosen.model
        };
        egui::ComboBox::from_id_salt("sub_model")
            .selected_text(shown.to_string())
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut chosen.model, String::new(), "same model");
                for model in provider
                    .models
                    .iter()
                    .filter(|model| !model.name.is_empty())
                {
                    ui.selectable_value(&mut chosen.model, model.name.clone(), &model.name);
                }
            });
    });
}

/// The settings of the providers. True if a key is to be pasted.
pub fn edit(ui: &mut egui::Ui, all: &mut Providers) -> bool {
    let mut paste = false;
    ui.horizontal_wrapped(|ui| {
        ui.menu_button("+ Add provider", |ui| {
            let here = PRESETS.iter().enumerate().filter(|(_, preset)| preset.1.runs_here());
            for (number, preset) in here {
                if ui.button(preset.0).clicked() {
                    all.add(number);
                    ui.close();
                }
            }
        });
        let more = all.providers.len() > 1;
        let remove = ui.add_enabled_ui(more, |ui| {
            ui.menu_button("Remove provider", |ui| {
                if ui.button("Yes, with its key and models").clicked() {
                    all.remove_active();
                    ui.close();
                }
            })
        });
        remove.response.on_disabled_hover_text("The only one stays");
    });
    let number = all.active;
    ui.push_id(number, |ui| {
        let provider = all.provider();
        ui.label("Name");
        ui.add(crate::ui::line(&mut provider.name).desired_width(f32::INFINITY));
        let before = provider.protocol;
        ui.horizontal_wrapped(|ui| {
            ui.radio_value(&mut provider.protocol, Protocol::Anthropic, "Anthropic (Claude)");
            ui.radio_value(&mut provider.protocol, Protocol::OpenAi, "OpenAI-compatible")
                .on_hover_text("OpenAI, OpenRouter, Ollama, LM Studio and others");
            for (protocol, name, about) in [
                (
                    Protocol::ClaudeCode,
                    "Claude Code",
                    "The program on this computer, with the account it is signed in to",
                ),
                (
                    Protocol::Antigravity,
                    "Antigravity",
                    "The program agy on this computer, with its Google account",
                ),
                (
                    Protocol::Grok,
                    "Grok",
                    "The program grok on this computer, with the xAI account signed in below",
                ),
            ] {
                if protocol.runs_here() {
                    ui.radio_value(&mut provider.protocol, protocol, name)
                        .on_hover_text(about);
                }
            }
        });
        if !Protocol::ClaudeCode.runs_here() {
            ui.weak("On a tablet the AI is reached with an API key. Claude Code, Antigravity and Grok's program need a computer.");
        }
        if provider.protocol != before {
            // The key of one service is no business of another.
            let service = Service::of(provider.protocol);
            provider.url = service.url;
            provider.key = String::new();
            let sees = !provider.protocol.text_only();
            provider.models = vec![Model { name: service.model, sees, ..Model::default() }];
            provider.model = 0;
        }
        if provider.protocol == Protocol::ClaudeCode {
            ui.label("Program");
            ui.add(crate::ui::line(&mut provider.url).desired_width(f32::INFINITY));
            ui.label("Folder of the account (empty: the usual one)");
            let folder = crate::ui::line(&mut provider.key).hint_text("such as ~/.claude-work");
            ui.add(folder.desired_width(f32::INFINITY));
            ui.weak("No API key: it uses the account signed in there, and its limits.");
        } else if provider.protocol == Protocol::Antigravity {
            ui.label("Program");
            ui.add(crate::ui::line(&mut provider.url).desired_width(f32::INFINITY));
            ui.weak("No API key: each profile has its own Google account, signed in below. It is not shown pictures of the editor.");
            ui.weak(format!("Folder of this account: {}", provider.key));
        } else if provider.protocol == Protocol::Grok {
            ui.label("Program");
            ui.add(crate::ui::line(&mut provider.url).desired_width(f32::INFINITY));
            ui.weak("No API key: each profile has its own xAI account, signed in below. It is not shown pictures of the editor.");
            ui.weak(format!("Folder of this account: {}", provider.key));
        } else {
            ui.label("Address of the API");
            ui.add(crate::ui::line(&mut provider.url).desired_width(f32::INFINITY));
            ui.label("API key");
            ui.horizontal(|ui| {
                let room = (ui.available_width() - 70.0).max(100.0);
                ui.add(crate::ui::line(&mut provider.key).password(true).desired_width(room));
                paste = ui.button("Paste").clicked();
            });
        }
        ui.label("Models (the marked one answers)");
        let mut removed = None;
        let known: &[&str] = match provider.protocol {
            Protocol::Anthropic | Protocol::ClaudeCode => &CLAUDE_MODELS,
            Protocol::Antigravity => &ANTIGRAVITY_MODELS,
            Protocol::Grok => &GROK_MODELS,
            Protocol::OpenAi => &[],
        };
        let sighted = !provider.protocol.text_only();
        for (number, model) in provider.models.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                ui.radio_value(&mut provider.model, number, "");
                let taken = if known.is_empty() { 0.0 } else { 35.0 } + if sighted { 55.0 } else { 0.0 };
                let room = (ui.available_width() - 55.0 - taken).max(80.0);
                let name = crate::ui::line(&mut model.name).hint_text("as the service names it");
                ui.add(name.desired_width(room));
                if !known.is_empty() {
                    ui.menu_button("⏷", |ui| {
                        for &name in known {
                            if ui.button(name).clicked() {
                                model.name = name.into();
                                ui.close();
                            }
                        }
                    });
                }
                if sighted {
                    ui.checkbox(&mut model.sees, "sees").on_hover_text("The model understands pictures");
                }
                if ui.button("🗑").on_hover_text("Remove this model").clicked() {
                    removed = Some(number);
                }
            });
        }
        if let Some(number) = removed {
            provider.remove_model(number);
        }
        if ui.button("+ Add model").clicked() {
            provider.models.push(Model::default());
            provider.model = provider.models.len() - 1;
        }
    });
    if all.service().is_open_to_others() {
        ui.colored_label(
            egui::Color32::from_rgb(245, 194, 66),
            "Without https the key can be read on the way.",
        );
    }
    paste
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_old_file_becomes_the_first_provider() {
        let old = r#"{"protocol":"OpenAi","url":"http://localhost:11434/v1","model":"llama","key":"k","sees":false}"#;
        let found = Providers::read(old).unwrap();
        assert_eq!(found.providers[0].name, "Ollama");
        let service = found.service();
        assert_eq!(
            (service.model.as_str(), service.key.as_str(), service.sees),
            ("llama", "k", false)
        );
    }

    #[test]
    fn what_is_written_is_read_again() {
        let mut all = Providers::default();
        all.add(2);
        all.provider().models.push(Model {
            name: "b".into(),
            sees: false,
            effort: "high".into(),
        });
        all.provider().model = 1;
        let text = serde_json::to_string(&all).unwrap();
        assert!(Providers::read(&text).unwrap() == all);
        assert!(Providers::read("{}").is_none() && Providers::read("no").is_none());
    }

    #[test]
    fn every_profile_of_antigravity_has_a_folder_of_its_own() {
        let mut all = Providers::default();
        all.add(6);
        all.add(6);
        let agy = Path::new("/nowhere/agy");
        let grok = Path::new("/nowhere/grok");
        all.add(8);
        all.separate_accounts(agy, grok);
        assert_eq!(all.providers[0].key, "");
        assert_eq!(Path::new(&all.providers[1].key), agy.join("profile1"));
        assert_eq!(Path::new(&all.providers[2].key), agy.join("profile2"));
        assert_eq!(Path::new(&all.providers[3].key), grok.join("profile1"));
    }

    #[test]
    fn sub_agents_are_who_was_chosen() {
        let mut all = Providers::default();
        all.add(6);
        all.active = 0;
        let leader = all.service();
        assert!(all.sub_service(&leader) == leader);
        all.sub_agents = SubAgents {
            on: true,
            provider: "Antigravity".into(),
            model: "gemini-4-neon-high".into(),
        };
        let theirs = all.sub_service(&leader);
        assert_eq!(
            (theirs.protocol, theirs.model.as_str(), theirs.sees),
            (Protocol::Antigravity, "gemini-4-neon-high", false)
        );
    }

    #[test]
    fn removing_keeps_the_choice_in_place() {
        let mut provider = Provider::preset(0);
        provider.models = ["a", "b", "c"]
            .map(|name| Model {
                name: name.into(),
                ..Model::default()
            })
            .into();
        provider.model = 2;
        provider.remove_model(0);
        assert_eq!(provider.current().unwrap().name, "c");
        provider.remove_model(1);
        assert_eq!(provider.current().unwrap().name, "b");
        provider.remove_model(0);
        assert!(provider.current().is_none());
    }
}
