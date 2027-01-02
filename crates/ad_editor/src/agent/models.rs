//! Asks every service which models it has, so that none has to be typed in by hand.

use std::collections::BTreeMap;
use std::sync::mpsc::{channel, Receiver};
use std::time::Duration;

use serde_json::Value;

use super::api::{Protocol, Service};
use super::providers::{Provider, Providers};

/// Who was asked: the way of talking, the address and the key or the account's folder.
type About = (&'static str, String, String);

fn about(provider: &Provider) -> About {
    let protocol = match provider.protocol {
        Protocol::Anthropic => "anthropic",
        Protocol::OpenAi => "openai",
        Protocol::ClaudeCode => "claude",
        Protocol::Antigravity => "antigravity",
        Protocol::Grok => "grok",
    };
    (protocol, provider.url.clone(), provider.key.clone())
}

enum Asked {
    Waiting(Receiver<Result<Vec<String>, String>>),
    Answered(String),
}

#[derive(Default)]
pub struct Models {
    asked: BTreeMap<About, Asked>,
}

impl Models {
    /// Ask again at the next look, such as after a sign-in.
    pub fn forget(&mut self) {
        self.asked.clear();
    }

    /// Asks the active service once, unless `wait` says its address or key is still being typed,
    /// and adds what it names. Returns what is to be told about that.
    pub fn follow(&mut self, all: &mut Providers, wait: bool) -> Option<&str> {
        let who = about(&all.providers[all.active]);
        if !wait && !self.asked.contains_key(&who) {
            let service = all.service();
            let (tx, rx) = channel();
            std::thread::spawn(move || tx.send(fetch(&service)));
            self.asked.insert(who.clone(), Asked::Waiting(rx));
        }
        for (who, asked) in &mut self.asked {
            let Asked::Waiting(coming) = asked else {
                continue;
            };
            let Ok(found) = coming.try_recv() else {
                continue;
            };
            *asked = Asked::Answered(match found {
                Ok(names) => {
                    for provider in all
                        .providers
                        .iter_mut()
                        .filter(|provider| about(provider) == *who)
                    {
                        add(provider, &names);
                    }
                    format!("The service has {} models", names.len())
                }
                Err(why) => format!("No list of models: {why}"),
            });
        }
        match self.asked.get(&who)? {
            Asked::Waiting(_) => Some("Asking for the models…"),
            Asked::Answered(told) => Some(told),
        }
    }
}

/// The new names go to the end: what was set for the others stays, and so does the choice.
fn add(provider: &mut Provider, names: &[String]) {
    let chosen = provider
        .current()
        .map(|model| model.name.clone())
        .unwrap_or_default();
    provider.models.retain(|model| !model.name.is_empty());
    for name in names {
        if !provider.models.iter().any(|model| model.name == *name) {
            provider.models.push(super::providers::Model {
                name: name.clone(),
                sees: !provider.protocol.text_only(),
                effort: String::new(),
            });
        }
    }
    provider.model = provider
        .models
        .iter()
        .position(|model| model.name == chosen)
        .unwrap_or(0);
}

fn fetch(service: &Service) -> Result<Vec<String>, String> {
    let names = match service.protocol {
        Protocol::ClaudeCode => super::claude::models(service)?,
        Protocol::Antigravity => super::antigravity::models(service)?,
        Protocol::Grok => super::grok::models(service)?,
        Protocol::Anthropic | Protocol::OpenAi => from_address(service)?,
    };
    if names.is_empty() {
        return Err("none was named".into());
    }
    Ok(names)
}

fn from_address(service: &Service) -> Result<Vec<String>, String> {
    let base = service.url.trim().trim_end_matches('/');
    let key = service.key.trim();
    let anthropic = service.protocol == Protocol::Anthropic;
    if anthropic && key.is_empty() {
        return Err("give the API key first".into());
    }
    let url = if anthropic {
        format!("{}/v1/models?limit=1000", base.trim_end_matches("/v1"))
    } else {
        format!("{base}/models")
    };
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(30)))
        // The key is for this address alone, not for wherever it sends us.
        .max_redirects(0)
        .user_agent("AfterDayEditor")
        .build()
        .into();
    let mut request = agent.get(&url);
    if anthropic {
        request = request
            .header("x-api-key", key)
            .header("anthropic-version", "2023-06-01");
    } else if !key.is_empty() {
        request = request.header("Authorization", &format!("Bearer {key}"));
    }
    let mut answer = request.call().map_err(|error| error.to_string())?;
    let text = answer
        .body_mut()
        .read_to_string()
        .map_err(|error| error.to_string())?;
    Ok(named(
        &serde_json::from_str(&text).map_err(|_| "the answer is not a list".to_string())?,
    ))
}

/// The ids of `{"data": [{"id": ...}]}`.
fn named(answer: &Value) -> Vec<String> {
    answer["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|model| model["id"].as_str())
        .map(String::from)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_models_are_added_and_the_choice_stays() {
        let mut provider = Provider::preset(0);
        provider.models[0].effort = "high".into();
        let chosen = provider.models[0].name.clone();
        let list = serde_json::json!({ "data": [{ "id": "new" }, { "id": chosen }] });
        add(&mut provider, &named(&list));
        assert_eq!(provider.models.len(), 2);
        assert_eq!(provider.current().unwrap().effort, "high");
        provider.models = vec![Default::default()];
        add(&mut provider, &named(&list));
        assert_eq!(provider.current().unwrap().name, "new");
    }
}
