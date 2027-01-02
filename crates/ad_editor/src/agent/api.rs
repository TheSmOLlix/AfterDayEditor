//! The two ways AI services are talked to: Anthropic's Messages API, and the Chat Completions API
//! that OpenAI and most others (OpenRouter, Ollama, LM Studio...) offer.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

const ANTHROPIC: &str = "https://api.anthropic.com";
const OPENAI: &str = "https://api.openai.com/v1";
/// Thinking about a big change can take minutes.
const PATIENCE: Duration = Duration::from_secs(600);

#[derive(Clone, Copy, Default, PartialEq, Debug, Serialize, Deserialize)]
pub enum Protocol {
    #[default]
    Anthropic,
    OpenAi,
    /// The program Claude Code with its own account; `url` names the program.
    ClaudeCode,
    /// Antigravity's program, with the account it is signed in to.
    Antigravity,
    /// The program `grok`, with the account signed in under its `GROK_HOME`.
    Grok,
}

impl Protocol {
    /// Some services are reached through their program, and a tablet has none of those.
    pub fn runs_here(self) -> bool {
        let program = matches!(
            self,
            Protocol::ClaudeCode | Protocol::Antigravity | Protocol::Grok
        );
        !(program && cfg!(target_os = "android"))
    }

    /// This program is given the conversation as text, so pictures are left out.
    pub fn text_only(self) -> bool {
        matches!(self, Protocol::Antigravity | Protocol::Grok)
    }
}

/// Where the AI is and how to get in.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Service {
    pub protocol: Protocol,
    pub url: String,
    pub model: String,
    pub key: String,
    /// The model understands pictures.
    pub sees: bool,
    /// How hard it thinks; empty for what the service does by itself.
    pub effort: String,
}

impl Default for Service {
    fn default() -> Self {
        Self::of(Protocol::Anthropic)
    }
}

impl Service {
    pub fn of(protocol: Protocol) -> Self {
        let (url, model) = match protocol {
            Protocol::Anthropic => (ANTHROPIC, "claude-opus-5-6"),
            Protocol::OpenAi => (OPENAI, ""),
            Protocol::ClaudeCode => ("claude", "sonnet"),
            Protocol::Antigravity => ("agy", "gemini-4-neon-medium"),
            Protocol::Grok => ("grok", "grok-4.7"),
        };
        Self {
            protocol,
            url: url.into(),
            model: model.into(),
            key: String::new(),
            sees: !protocol.text_only(),
            effort: String::new(),
        }
    }

    /// The key would go over the network for everybody to read.
    pub fn is_open_to_others(&self) -> bool {
        let Some(rest) = self.url.trim().strip_prefix("http://") else {
            return false;
        };
        let host = rest.split('/').next().unwrap_or_default();
        !["localhost", "127.0.0.1", "[::1]"]
            .iter()
            .any(|own| host == *own || host.starts_with(&format!("{own}:")))
    }

    /// Anthropic's own service knows more fields than those who copy its interface.
    fn is_anthropic_itself(&self) -> bool {
        self.url
            .trim()
            .trim_end_matches('/')
            .trim_end_matches("/v1")
            == ANTHROPIC
    }
}

/// Whether a conversation held with one can be continued with the other: the same service at the
/// same address, and no model without eyes gets pictures that were already shown.
pub fn can_go_on(before: &Service, now: &Service) -> bool {
    before.protocol == now.protocol && before.url == now.url && (now.sees || !before.sees)
}

/// What a model thought is of no use to another one and may be refused by it.
pub fn hand_over(history: &mut [Value], now: &Service) {
    if now.protocol != Protocol::Anthropic {
        return;
    }
    for message in history {
        if let Some(blocks) = message["content"].as_array_mut() {
            blocks.retain(|block| {
                !matches!(
                    block["type"].as_str(),
                    Some("thinking" | "redacted_thinking")
                )
            });
        }
    }
}

pub struct Tool {
    pub name: &'static str,
    pub description: &'static str,
    /// A JSON schema of the input.
    pub schema: Value,
}

/// A tool the model wants to be used.
pub struct Call {
    pub id: String,
    pub name: String,
    /// What is wrong with it, if the model wrote no JSON.
    pub input: Result<Value, String>,
}

pub struct Reply {
    /// To be appended to the conversation as it is. `None` if it must not be kept.
    pub message: Option<Value>,
    pub text: String,
    pub calls: Vec<Call>,
    /// Why the answer is not a whole one.
    pub problem: Option<String>,
}

/// What a tool gave.
pub struct Output {
    pub id: String,
    pub text: String,
    pub failed: bool,
    /// A PNG in base64.
    pub picture: Option<String>,
}

pub struct Request {
    pub url: String,
    pub headers: Vec<(&'static str, String)>,
    pub body: Value,
}

pub fn request(service: &Service, system: &str, tools: &[Tool], history: &[Value]) -> Request {
    let url = service.url.trim().trim_end_matches('/');
    let model = service.model.trim();
    let key = service.key.trim();
    match service.protocol {
        Protocol::Anthropic => {
            let tools: Vec<Value> = tools
                .iter()
                .map(|t| json!({ "name": t.name, "description": t.description, "input_schema": t.schema }))
                .collect();
            let mut body = json!({
                "model": model,
                "max_tokens": 16000,
                "system": system,
                "tools": tools,
                "messages": history,
            });
            let mut headers = vec![
                ("x-api-key", key.to_string()),
                ("anthropic-version", "2023-06-01".to_string()),
            ];
            if service.is_anthropic_itself() {
                body["cache_control"] = json!({ "type": "ephemeral" });
                if ["claude-opus-5", "claude-sonnet-5", "claude-fable-5"]
                    .iter()
                    .any(|m| model.starts_with(m))
                {
                    body["output_config"] = json!({ "effort": "high" });
                    // Another model takes over if this one's safety checks refuse.
                    body["fallbacks"] = json!("default");
                    headers.push((
                        "anthropic-beta",
                        "server-side-fallback-2026-07-01".to_string(),
                    ));
                }
            }
            if !service.effort.is_empty() {
                body["output_config"] = json!({ "effort": service.effort });
            }
            let url = format!("{}/v1/messages", url.trim_end_matches("/v1"));
            Request { url, headers, body }
        }
        Protocol::OpenAi => {
            let tools: Vec<Value> = tools
                .iter()
                .map(|t| json!({ "type": "function", "function": { "name": t.name, "description": t.description, "parameters": t.schema } }))
                .collect();
            let mut messages = vec![json!({ "role": "system", "content": system })];
            messages.extend_from_slice(history);
            let mut body = json!({ "model": model, "messages": messages, "tools": tools });
            if !service.effort.is_empty() {
                body["reasoning_effort"] = json!(service.effort);
            }
            let headers = if key.is_empty() {
                Vec::new()
            } else {
                vec![("Authorization", format!("Bearer {key}"))]
            };
            Request {
                url: format!("{url}/chat/completions"),
                headers,
                body,
            }
        }
        Protocol::ClaudeCode | Protocol::Antigravity | Protocol::Grok => {
            unreachable!("a program, not an address")
        }
    }
}

pub fn read(protocol: Protocol, answer: &Value) -> Result<Reply, String> {
    match protocol {
        Protocol::Anthropic => read_anthropic(answer),
        Protocol::OpenAi => read_openai(answer),
        Protocol::ClaudeCode | Protocol::Antigravity | Protocol::Grok => {
            Err("A program is not read here".into())
        }
    }
}

fn read_anthropic(answer: &Value) -> Result<Reply, String> {
    let content = answer["content"]
        .as_array()
        .ok_or("The answer has no content; is this the Anthropic API?")?;
    let kind = |block: &Value| block["type"].as_str().unwrap_or_default().to_string();
    // After another model took over, what the first one had begun does not count.
    let from = content
        .iter()
        .rposition(|block| kind(block) == "fallback")
        .unwrap_or(0);
    let content: Vec<Value> = content
        .iter()
        .enumerate()
        .filter(|(at, block)| {
            *at >= from
                || !["thinking", "redacted_thinking", "tool_use"].contains(&kind(block).as_str())
        })
        .map(|(_, block)| block.clone())
        .collect();
    let text: Vec<&str> = content
        .iter()
        .filter_map(|block| block["text"].as_str())
        .collect();
    let text = text.join("\n").trim().to_string();
    let stop = answer["stop_reason"].as_str().unwrap_or_default();
    let problem = match stop {
        "end_turn" | "tool_use" | "stop_sequence" => None,
        "max_tokens" => {
            Some("The answer was cut off: it got too long. Ask for a smaller step.".to_string())
        }
        "refusal" => Some("The model refused to answer this.".to_string()),
        "model_context_window_exceeded" => {
            Some("The conversation got too long. Start a new chat.".to_string())
        }
        other => Some(format!("The model stopped: {other}")),
    };
    let calls = content
        .iter()
        .filter(|block| stop == "tool_use" && kind(block) == "tool_use")
        .map(|block| Call {
            id: block["id"].as_str().unwrap_or_default().into(),
            name: block["name"].as_str().unwrap_or_default().into(),
            input: Ok(block["input"].clone()),
        })
        .collect();
    // A half answer with a call in it could never be answered, so it is forgotten.
    let keep = problem.is_none() && !content.is_empty();
    let message = keep.then(|| json!({ "role": "assistant", "content": content }));
    Ok(Reply {
        message,
        text,
        calls,
        problem,
    })
}

fn read_openai(answer: &Value) -> Result<Reply, String> {
    let choice = &answer["choices"][0];
    let said = choice["message"]
        .as_object()
        .ok_or("The answer has no message; is this a Chat Completions API?")?;
    let text = said
        .get("content")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string();
    let problem = match choice["finish_reason"].as_str().unwrap_or_default() {
        "length" => {
            Some("The answer was cut off: it got too long. Ask for a smaller step.".to_string())
        }
        "content_filter" => Some("The service held the answer back.".to_string()),
        _ => None,
    };
    let wanted = said
        .get("tool_calls")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    // Some local servers give no ids.
    let wanted: Vec<Value> = wanted
        .into_iter()
        .enumerate()
        .map(|(at, mut call)| {
            if call["id"].as_str().is_none_or(str::is_empty) {
                call["id"] = json!(format!("call_{at}_{}", uuid::Uuid::new_v4().simple()));
            }
            call["type"] = json!("function");
            call
        })
        .collect();
    let calls = wanted
        .iter()
        .filter(|_| problem.is_none())
        .map(|call| {
            let arguments = &call["function"]["arguments"];
            let input = match arguments.as_str() {
                Some(text) if text.trim().is_empty() => Ok(json!({})),
                Some(text) => serde_json::from_str(text)
                    .map_err(|e| format!("The arguments are no JSON: {e}")),
                None => Ok(arguments.clone()),
            };
            Call {
                id: call["id"].as_str().unwrap_or_default().into(),
                name: call["function"]["name"].as_str().unwrap_or_default().into(),
                input,
            }
        })
        .collect();
    // Only what every server takes back.
    let mut message = Map::from_iter([("role".to_string(), json!("assistant"))]);
    message.insert(
        "content".into(),
        said.get("content").cloned().unwrap_or(Value::Null),
    );
    if !wanted.is_empty() {
        message.insert("tool_calls".into(), Value::Array(wanted));
    }
    let keep = problem.is_none() && (!text.is_empty() || message.contains_key("tool_calls"));
    Ok(Reply {
        message: keep.then_some(Value::Object(message)),
        text,
        calls,
        problem,
    })
}

pub fn user(text: &str) -> Value {
    json!({ "role": "user", "content": text })
}

/// The messages that hand the results of the tools back.
pub fn results(protocol: Protocol, outputs: &[Output]) -> Vec<Value> {
    let png = "image/png";
    match protocol {
        Protocol::ClaudeCode | Protocol::Antigravity | Protocol::Grok => outputs
            .iter()
            .map(|o| json!({ "role": "tool", "id": o.id, "content": o.text, "failed": o.failed, "picture": o.picture }))
            .collect(),
        Protocol::Anthropic => {
            let blocks: Vec<Value> = outputs
                .iter()
                .map(|output| {
                    let mut content = vec![json!({ "type": "text", "text": output.text })];
                    if let Some(data) = &output.picture {
                        content.push(json!({ "type": "image", "source": { "type": "base64", "media_type": png, "data": data } }));
                    }
                    json!({ "type": "tool_result", "tool_use_id": output.id, "content": content, "is_error": output.failed })
                })
                .collect();
            vec![json!({ "role": "user", "content": blocks })]
        }
        Protocol::OpenAi => {
            let mut all: Vec<Value> = outputs
                .iter()
                .map(|output| json!({ "role": "tool", "tool_call_id": output.id, "content": output.text }))
                .collect();
            // A tool can give only text here, so pictures follow as a message of the user.
            let pictures: Vec<Value> = outputs
                .iter()
                .filter_map(|output| output.picture.as_ref())
                .map(|data| json!({ "type": "image_url", "image_url": { "url": format!("data:{png};base64,{data}") } }))
                .collect();
            if !pictures.is_empty() {
                let mut content = vec![json!({ "type": "text", "text": "The pictures of the tools above:" })];
                content.extend(pictures);
                all.push(json!({ "role": "user", "content": content }));
            }
            all
        }
    }
}

/// Asks and waits for the answer. Only for a thread of its own.
pub fn send(
    service: &Service,
    system: &str,
    tools: &[Tool],
    history: &[Value],
) -> Result<Reply, String> {
    if service.protocol == Protocol::ClaudeCode {
        return super::claude::send(service, system, tools, history);
    }
    if service.protocol == Protocol::Antigravity {
        return super::antigravity::send(service, system, tools, history);
    }
    if service.protocol == Protocol::Grok {
        return super::grok::send(service, system, tools, history);
    }
    let Request { url, headers, body } = request(service, system, tools, history);
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_global(Some(PATIENCE))
        .http_status_as_error(false)
        // The key is for this address alone, not for wherever it sends us.
        .max_redirects(0)
        .max_redirects_will_error(false)
        .user_agent("AfterDayEditor")
        .build()
        .into();
    let body = body.to_string();
    let mut tries = 0;
    loop {
        tries += 1;
        let mut request = agent.post(&url).header("Content-Type", "application/json");
        for (name, value) in &headers {
            request = request.header(*name, value);
        }
        let mut answer = request
            .send(&body)
            .map_err(|error| format!("No connection to the AI ({error})"))?;
        let status = answer.status().as_u16();
        let wait = answer
            .headers()
            .get("retry-after")
            .and_then(|v| v.to_str().ok()?.parse::<u64>().ok());
        let text = answer
            .body_mut()
            .with_config()
            .limit(64 * 1024 * 1024)
            .read_to_string()
            .map_err(|error| format!("The answer did not arrive ({error})"))?;
        let said: Value = serde_json::from_str(&text).unwrap_or_default();
        if (200..300).contains(&status) {
            return read(service.protocol, &said);
        }
        // Busy for a moment.
        if tries < 4 && (status == 429 || status >= 500) {
            std::thread::sleep(Duration::from_secs(wait.unwrap_or(2 * tries).min(30)));
            continue;
        }
        let why = said["error"]["message"]
            .as_str()
            .or(said["error"].as_str())
            .unwrap_or(text.trim());
        let why: String = why.chars().take(600).collect();
        return Err(format!("The AI service answered {status}: {why}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool() -> Tool {
        Tool {
            name: "look",
            description: "Looks",
            schema: json!({ "type": "object", "properties": {} }),
        }
    }

    #[test]
    fn only_anthropic_itself_gets_its_extras() {
        let mut service = Service {
            key: "k".into(),
            ..Default::default()
        };
        let own = request(&service, "s", &[tool()], &[user("hi")]);
        assert_eq!(own.url, "https://api.anthropic.com/v1/messages");
        assert_eq!(own.body["fallbacks"], "default");
        assert_eq!(own.body["tools"][0]["input_schema"]["type"], "object");

        service.url = "http://localhost:8080/v1/".into();
        let other = request(&service, "s", &[tool()], &[user("hi")]);
        assert_eq!(other.url, "http://localhost:8080/v1/messages");
        assert!(other.body.get("fallbacks").is_none() && other.body.get("cache_control").is_none());
        assert!(!service.is_open_to_others());
        service.url = "http://localhost.example.com".into();
        assert!(service.is_open_to_others());
    }

    #[test]
    fn a_call_of_claude_is_answered_with_its_id() {
        let answer = json!({ "stop_reason": "tool_use", "content": [
            { "type": "thinking", "thinking": "", "signature": "abc" },
            { "type": "tool_use", "id": "t1", "name": "look", "input": { "a": 1 } },
        ] });
        let reply = read(Protocol::Anthropic, &answer).unwrap();
        // The thinking goes back untouched.
        assert_eq!(reply.message.unwrap()["content"], answer["content"]);
        assert_eq!(reply.calls[0].input.as_ref().unwrap()["a"], 1);
        let out = Output {
            id: "t1".into(),
            text: "ok".into(),
            failed: false,
            picture: Some("AA==".into()),
        };
        let back = results(Protocol::Anthropic, &[out]);
        assert_eq!(back[0]["content"][0]["tool_use_id"], "t1");
        assert_eq!(back[0]["content"][0]["content"][1]["type"], "image");
    }

    #[test]
    fn what_was_begun_before_a_fallback_is_not_run() {
        let answer = json!({ "stop_reason": "tool_use", "content": [
            { "type": "tool_use", "id": "old", "name": "look", "input": {} },
            { "type": "fallback" },
            { "type": "tool_use", "id": "new", "name": "look", "input": {} },
        ] });
        let reply = read(Protocol::Anthropic, &answer).unwrap();
        assert_eq!(reply.calls.len(), 1);
        assert_eq!(reply.calls[0].id, "new");
    }

    #[test]
    fn a_cut_answer_is_not_kept() {
        let answer = json!({ "stop_reason": "max_tokens", "content": [{ "type": "tool_use", "id": "t", "name": "x", "input": {} }] });
        let reply = read(Protocol::Anthropic, &answer).unwrap();
        assert!(reply.message.is_none() && reply.calls.is_empty() && reply.problem.is_some());
    }

    #[test]
    fn a_call_in_the_other_way_is_understood() {
        let answer = json!({ "choices": [{ "finish_reason": "tool_calls", "message": {
            "role": "assistant", "content": null, "reasoning": "x",
            "tool_calls": [{ "function": { "name": "look", "arguments": "{broken" } }],
        } }] });
        let reply = read(Protocol::OpenAi, &answer).unwrap();
        let message = reply.message.unwrap();
        assert!(message.get("reasoning").is_none());
        assert_eq!(message["tool_calls"][0]["id"], reply.calls[0].id.as_str());
        assert!(reply.calls[0].input.is_err());
        let out = Output {
            id: reply.calls[0].id.clone(),
            text: "no".into(),
            failed: true,
            picture: Some("AA==".into()),
        };
        let back = results(Protocol::OpenAi, &[out]);
        assert_eq!(
            (back[0]["role"].as_str(), back[1]["role"].as_str()),
            (Some("tool"), Some("user"))
        );
    }

    #[test]
    fn another_model_goes_on_without_the_thoughts() {
        let before = Service::default();
        let mut now = Service {
            model: "other".into(),
            ..before.clone()
        };
        assert!(can_go_on(&before, &now));
        let mut history = vec![
            user("hi"),
            json!({ "role": "assistant", "content": [
            { "type": "thinking", "thinking": "", "signature": "s" }, { "type": "text", "text": "yes" } ] }),
        ];
        hand_over(&mut history, &now);
        assert_eq!(history[1]["content"].as_array().unwrap().len(), 1);
        now.sees = false;
        assert!(!can_go_on(&before, &now));
    }
}
