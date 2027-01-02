//! Talking to the AI through the program Claude Code, with the account it is signed in to, instead
//! of an API key. Its own tools are switched off: it only says which of the editor's tools to use.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::api::{Call, Protocol, Reply, Service, Tool};

/// Pictures of earlier steps are left out, or every question would carry all of them.
const PICTURES: usize = 2;
const AGAIN: Duration = Duration::from_secs(120);

/// What the model is told besides the task of the agent: how to use tools that are not its own.
pub(super) fn system_prompt(system: &str, tools: &[Tool]) -> String {
    let mut text = format!(
        "{system}\n\nThe tools of the editor, listed below, are not functions that you can call: calling \
         one by its name only answers that there is no such tool. That does not mean it is missing. To use \
         one, give your answer with it in `calls`, as {{\"tool\": name, \"input\": {{...}}}}; the editor runs \
         it and its result is in the next message. Put what the user should read in `text`. When the work is done or \
         you need an answer from the user, leave `calls` empty. The messages below are the conversation \
         so far: go on from its end.\n\n# Tools of the editor\n"
    );
    for tool in tools {
        text += &format!(
            "\n## {}\n{}\nInput: {}\n",
            tool.name, tool.description, tool.schema
        );
    }
    text
}

pub(super) fn answer_schema() -> Value {
    json!({ "type": "object", "required": ["text", "calls"], "properties": {
        "text": { "type": "string" },
        "calls": { "type": "array", "items": { "type": "object", "required": ["tool", "input"],
            "properties": { "tool": { "type": "string" }, "input": { "type": "object" } } } },
    } })
}

/// How much of a conversation Claude Code is given at once, in bytes.
const ROOM: usize = 600_000;
/// What is left of an old result or call that had to be shortened.
const HEAD: usize = 300;
/// The last entries are not shortened: the model is working with them.
const FRESH: usize = 4;

/// The beginning of `text`, at most `most` bytes of it, and how much was left out.
fn head(text: &str, most: usize) -> String {
    if text.len() <= most {
        return text.to_string();
    }
    let mut end = most;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!(
        "{}\n[… {} more bytes left out to save room; ask for it again if you need it]",
        &text[..end],
        text.len() - end
    )
}

/// Makes a long conversation fit: what does not fit would be cut off at its end, which is the part
/// that matters most. Each entry says whether the user wrote it; those are kept longest.
fn fit(entries: &mut [(bool, String)], room: usize) {
    // No single entry takes the room of all the others.
    for (_, text) in entries.iter_mut() {
        *text = head(text, room / 4);
    }
    let mut total: usize = entries.iter().map(|(_, text)| text.len()).sum();
    let old = entries.len().saturating_sub(FRESH);
    // First the old results and calls are shortened, the oldest first, then dropped, and only
    // then what the user wrote.
    for (users, to) in [(false, HEAD), (false, 0), (true, 0)] {
        for (number, (user, text)) in entries[..old].iter_mut().enumerate() {
            if total <= room {
                return;
            }
            // The first message says what it is all about.
            if *user != users || number == 0 || text.len() <= to {
                continue;
            }
            let shorter = if to == 0 {
                String::new()
            } else {
                head(text, to)
            };
            if shorter.len() < text.len() {
                total -= text.len() - shorter.len();
                *text = shorter;
            }
        }
    }
}

/// The conversation as one message, a block for each part, so that what was sent before stays the
/// same at its beginning and can be cached.
pub(super) fn conversation(history: &[Value], room: usize) -> Value {
    let pictured: Vec<usize> = (0..history.len())
        .filter(|&i| history[i]["picture"].is_string())
        .rev()
        .take(PICTURES)
        .collect();
    let mut entries = Vec::new();
    for message in history {
        let content = message["content"].as_str().unwrap_or_default();
        let text = match message["role"].as_str() {
            Some("user") => format!("[user]\n{content}"),
            Some("assistant") => format!("[you]\n{content}\ncalls: {}", message["calls"]),
            _ => {
                let failed = if message["failed"] == true {
                    " (failed)"
                } else {
                    ""
                };
                format!(
                    "[result of call {}{failed}]\n{content}",
                    message["id"].as_str().unwrap_or_default()
                )
            }
        };
        entries.push((message["role"] == "user", text));
    }
    fit(&mut entries, room);
    let mut blocks = Vec::new();
    for (number, ((_, text), message)) in entries.into_iter().zip(history).enumerate() {
        if !text.is_empty() {
            blocks.push(json!({ "type": "text", "text": text }));
        }
        if pictured.contains(&number) {
            let source =
                json!({ "type": "base64", "media_type": "image/png", "data": message["picture"] });
            blocks.push(json!({ "type": "image", "source": source }));
        }
    }
    json!({ "type": "user", "message": { "role": "user", "content": blocks } })
}

/// A program that was not started from a terminal may not have the user's own folders in its path.
pub(super) fn program(named: &str) -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let folders: &[&str] = match named {
        "claude" | "agy" => &[".local/bin", ".bun/bin", ".claude/local"],
        "grok" | "gork" => &[".grok/bin", ".local/bin"],
        _ => &[],
    };
    for folder in folders {
        if let Some(found) = home
            .as_ref()
            .map(|home| home.join(folder).join(named))
            .filter(|p| p.is_file())
        {
            return found;
        }
    }
    PathBuf::from(named)
}

/// Which account: Claude Code keeps each in a folder of settings of its own. `~` is the home.
pub(super) fn account(named: &str) -> Option<PathBuf> {
    let named = named.trim();
    if named.is_empty() {
        return None;
    }
    let home = std::env::var_os("HOME").map(PathBuf::from);
    Some(match (named.strip_prefix("~/"), home) {
        (Some(rest), Some(home)) => home.join(rest),
        _ => PathBuf::from(named),
    })
}

/// The editor's tools that a printed line calls as if they were the model's own, which they are not.
fn called_directly(line: &Value, tools: &[Tool]) -> Vec<(String, Value)> {
    if line["type"] != "assistant" {
        return Vec::new();
    }
    line["message"]["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|block| block["type"] == "tool_use")
        .filter(|block| tools.iter().any(|tool| block["name"] == tool.name))
        .map(|block| {
            (
                block["name"].as_str().unwrap_or_default().to_string(),
                block["input"].clone(),
            )
        })
        .collect()
}

pub(super) fn reply(text: String, asked: Vec<(String, Value)>, first: usize) -> Reply {
    let calls: Vec<Call> = asked
        .into_iter()
        .enumerate()
        .map(|(number, (name, input))| Call {
            id: format!("cc{}", first + number),
            name,
            input: Ok(input),
        })
        .collect();
    let asked: Vec<Value> = calls
        .iter()
        .map(|c| json!({ "id": c.id, "tool": c.name, "input": c.input.as_ref().ok() }))
        .collect();
    let message = json!({ "role": "assistant", "content": text, "calls": asked });
    Reply {
        message: Some(message),
        text,
        calls,
        problem: None,
    }
}

/// The program, set to the account of this service.
fn claude(service: &Service, folder: &std::path::Path) -> Command {
    let mut command = Command::new(program(service.url.trim()));
    command
        .current_dir(folder)
        // The account is wanted, not a key that happens to be set, and no session around us.
        .env_remove("ANTHROPIC_API_KEY")
        .env_remove("CLAUDECODE")
        .env_remove("CLAUDE_CODE_ENTRYPOINT")
        .env_remove("CLAUDE_CODE_CHILD_SESSION")
        .env_remove("CLAUDE_CODE_SESSION_ID");
    // For this protocol the field of the key names the folder of the account.
    if let Some(folder) = account(&service.key) {
        command.env("CLAUDE_CONFIG_DIR", folder);
    }
    command
}

/// The models of the account, from the answer the program gives when it is started: no model is
/// asked.
pub fn models(service: &Service) -> Result<Vec<String>, String> {
    let folder = crate::settings::folder()
        .unwrap_or_else(std::env::temp_dir)
        .join("claude_code");
    std::fs::create_dir_all(&folder).map_err(|error| error.to_string())?;
    let mut child = claude(service, &folder)
        .args([
            "-p",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
        ])
        .args([
            "--tools",
            "",
            "--strict-mcp-config",
            "--setting-sources",
            "",
            "--no-session-persistence",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("Could not start Claude Code: {error}"))?;
    let asked = json!({ "type": "control_request", "request_id": "models", "request": { "subtype": "initialize" } });
    // The input is closed after this, so the program ends by itself.
    let written = child
        .stdin
        .take()
        .map(|mut input| writeln!(input, "{asked}"));
    let done = child
        .wait_with_output()
        .map_err(|error| error.to_string())?;
    if !matches!(written, Some(Ok(()))) {
        return Err("Claude Code takes no input".into());
    }
    Ok(read_models(&String::from_utf8_lossy(&done.stdout)))
}

/// The full names, each once: `sonnet` and `claude-sonnet-...` can be the same model.
fn read_models(printed: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for line in printed
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
    {
        for model in line["response"]["response"]["models"]
            .as_array()
            .into_iter()
            .flatten()
        {
            if let Some(name) = model["resolvedModel"].as_str().or(model["value"].as_str()) {
                if !names.iter().any(|known| known == name) {
                    names.push(name.to_string());
                }
            }
        }
    }
    names
}

/// How much of one of the account's limits is used up.
#[derive(Debug, PartialEq)]
pub struct Limit {
    pub name: String,
    /// In percent.
    pub used: u8,
    pub resets: String,
}

/// Reads the lines such as `Current session: 18% used · ... · resets Jan 2, 4:10am (Europe/Warsaw)`.
fn read_limits(text: &str) -> Vec<Limit> {
    text.lines()
        .filter_map(|line| {
            let (title, rest) = line.strip_prefix("Current ")?.split_once(": ")?;
            let used = rest.split_once("% used")?.0.trim().parse().ok()?;
            let name = match title {
                "session" => "5h".to_string(),
                "week (all models)" => "Weekly".to_string(),
                other => other.replacen("week", "Weekly", 1),
            };
            let resets = rest
                .split_once("resets ")
                .map_or("", |(_, when)| when.split(" (").next().unwrap_or(when));
            Some(Limit {
                name,
                used,
                resets: resets.trim().to_string(),
            })
        })
        .collect()
}

/// Asks the program about the limits. That is a command of its own: no model is asked.
fn limits(service: &Service) -> Result<Vec<Limit>, String> {
    if service.protocol == Protocol::Antigravity {
        return super::antigravity::limits(service);
    }
    if service.protocol == Protocol::Grok {
        return super::grok::limits(service);
    }
    let folder = crate::settings::folder()
        .unwrap_or_else(std::env::temp_dir)
        .join("claude_code");
    std::fs::create_dir_all(&folder).map_err(|error| error.to_string())?;
    let done = claude(service, &folder)
        .args([
            "-p",
            "/usage",
            "--output-format",
            "json",
            "--setting-sources",
            "",
        ])
        .args(["--strict-mcp-config", "--no-session-persistence"])
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("Could not start Claude Code: {error}"))?;
    let told: Value =
        serde_json::from_slice(&done.stdout).map_err(|_| "Claude Code told nothing".to_string())?;
    let found = read_limits(told["result"].as_str().unwrap_or_default());
    if found.is_empty() {
        return Err("Claude Code told no limits for this account".into());
    }
    Ok(found)
}

/// The limits as the chat shows them, asked for again from time to time.
#[derive(Default)]
pub struct Usage {
    /// Who was asked, by which program and with which account.
    about: (Protocol, String, String),
    asked: Option<Instant>,
    coming: Option<Receiver<Result<Vec<Limit>, String>>>,
    found: Option<Result<Vec<Limit>, String>>,
}

impl Usage {
    /// They have changed: ask at the next look.
    pub fn outdated(&mut self) {
        self.asked = None;
    }

    pub fn show(&mut self, ui: &mut egui::Ui, service: &Service) {
        let about = (service.protocol, service.url.clone(), service.key.clone());
        if about != self.about {
            *self = Self {
                about,
                ..Self::default()
            };
        }
        if let Some(Ok(found)) = self.coming.as_ref().map(Receiver::try_recv) {
            self.found = Some(found);
            self.coming = None;
        }
        if self.coming.is_none() && self.asked.map_or(true, |then| then.elapsed() > AGAIN) {
            self.asked = Some(Instant::now());
            let (tx, rx) = channel();
            let service = service.clone();
            std::thread::spawn(move || tx.send(limits(&service)));
            self.coming = Some(rx);
        }
        match &self.found {
            None => {
                ui.weak("Asking about the limits…");
            }
            Some(Err(why)) => {
                ui.weak(why);
            }
            Some(Ok(found)) => {
                for limit in found {
                    let color = match limit.used {
                        90.. => egui::Color32::from_rgb(190, 60, 60),
                        70.. => egui::Color32::from_rgb(170, 125, 30),
                        _ => ui.visuals().selection.bg_fill,
                    };
                    let mut text = format!("{}: {}% used", limit.name, limit.used);
                    if !limit.resets.is_empty() {
                        text += &format!(" · resets {}", limit.resets);
                    }
                    let bar = egui::ProgressBar::new(f32::from(limit.used) / 100.0).fill(color);
                    ui.add(
                        bar.text(egui::RichText::new(text).small())
                            .desired_height(14.0),
                    );
                }
            }
        }
    }
}

/// Reads what the program printed. `first` numbers the calls.
fn read(printed: &str, tools: &[Tool], first: usize) -> Result<Reply, String> {
    let lines = || {
        printed
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
    };
    // What came after such a call is about the tool "missing": the call is what counts.
    let direct: Vec<(String, Value)> = lines()
        .flat_map(|line| called_directly(&line, tools))
        .collect();
    if !direct.is_empty() {
        return Ok(reply(String::new(), direct, first));
    }
    let result = lines()
        .filter(|line| line["type"] == "result")
        .last()
        .ok_or("Claude Code gave no answer")?;
    let answer = &result["structured_output"];
    if result["is_error"] == true || !answer.is_object() {
        let why = result["result"].as_str().filter(|why| !why.is_empty());
        return Err(format!(
            "Claude Code: {}",
            why.or(result["subtype"].as_str()).unwrap_or("no answer")
        ));
    }
    let text = answer["text"].as_str().unwrap_or_default().to_string();
    let asked = answer["calls"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|call| {
            (
                call["tool"].as_str().unwrap_or_default().to_string(),
                call["input"].clone(),
            )
        })
        .collect();
    Ok(reply(text, asked, first))
}

pub fn send(
    service: &Service,
    system: &str,
    tools: &[Tool],
    history: &[Value],
) -> Result<Reply, String> {
    // A folder of its own: no CLAUDE.md of a project gets into the conversation.
    let folder = crate::settings::folder()
        .unwrap_or_else(std::env::temp_dir)
        .join("claude_code");
    // Several may ask at once: each text has a file of its own, put there whole.
    let text = system_prompt(system, tools);
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    let prompt = folder.join(format!("system-{:016x}.md", hasher.finish()));
    static WRITTEN: AtomicUsize = AtomicUsize::new(0);
    let half = folder.join(format!(
        "system-{}-{}.tmp",
        std::process::id(),
        WRITTEN.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&folder)
        .and_then(|()| std::fs::write(&half, text))
        .and_then(|()| std::fs::rename(&half, &prompt))
        .map_err(|error| format!("Could not prepare Claude Code: {error}"))?;
    let mut command = claude(service, &folder);
    command
        .args([
            "-p",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
        ])
        .args([
            "--tools",
            "",
            "--strict-mcp-config",
            "--setting-sources",
            "",
        ])
        .args(["--disable-slash-commands", "--no-session-persistence"])
        .args(["--model", service.model.trim()])
        .args(["--json-schema", &answer_schema().to_string()])
        .arg("--system-prompt-file")
        .arg(&prompt)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if !service.effort.is_empty() {
        command.args(["--effort", &service.effort]);
    }
    let mut child = command
        .spawn()
        .map_err(|error| format!("Could not start Claude Code: {error}"))?;
    let mut input = child.stdin.take().ok_or("Claude Code takes no input")?;
    let asked = format!("{}\n", conversation(history, ROOM));
    let writer = std::thread::spawn(move || input.write_all(asked.as_bytes()));
    let mut errors = child.stderr.take().ok_or("Claude Code has no output")?;
    let errors = std::thread::spawn(move || {
        let mut said = String::new();
        let _ = errors.read_to_string(&mut said);
        said
    });
    let output = child.stdout.take().ok_or("Claude Code has no output")?;
    let mut printed = String::new();
    // The message in which it called a tool of the editor as if it were its own.
    let mut direct: Option<Value> = None;
    for line in BufReader::new(output).lines() {
        let line = line.map_err(|error| format!("Claude Code failed: {error}"))?;
        if let Ok(told) = serde_json::from_str::<Value>(&line) {
            if !called_directly(&told, tools).is_empty() {
                direct.get_or_insert_with(|| told["message"]["id"].clone());
            }
            // That message may hold more calls, each told no such tool exists in between. What
            // comes after it is about the tool "missing": no need to hear that.
            if told["type"] == "assistant"
                && direct
                    .as_ref()
                    .is_some_and(|id| told["message"]["id"] != *id)
            {
                let _ = child.kill();
                break;
            }
        }
        printed += &line;
        printed.push('\n');
    }
    let _ = child.wait();
    let _ = writer.join();
    let said = errors.join().unwrap_or_default();
    read(&printed, tools, history.len() * 100).map_err(|why| {
        let said: String = said.trim().chars().take(400).collect();
        if said.is_empty() {
            why
        } else {
            format!("{why}. {said}")
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_with_calls_is_understood() {
        let printed = concat!(
            "{\"type\":\"system\"}\n",
            "{\"type\":\"result\",\"is_error\":false,\"structured_output\":",
            "{\"text\":\"ok\",\"calls\":[{\"tool\":\"read_log\",\"input\":{\"count\":3}}]}}\n",
        );
        let reply = read(printed, &[], 100).unwrap();
        assert_eq!(
            (reply.text.as_str(), reply.calls[0].name.as_str()),
            ("ok", "read_log")
        );
        assert_eq!(reply.calls[0].id, "cc100");
        assert_eq!(reply.message.unwrap()["calls"][0]["input"]["count"], 3);
        let failed = read(
            "{\"type\":\"result\",\"is_error\":true,\"result\":\"Not logged in\"}",
            &[],
            0,
        );
        assert_eq!(failed.err().unwrap(), "Claude Code: Not logged in");
    }

    #[test]
    fn a_tool_called_directly_is_run_all_the_same() {
        let tools = [Tool {
            name: "read_log",
            description: "",
            schema: json!({}),
        }];
        let printed = concat!(
            "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"tool_use\",\"name\":\"read_log\",",
            "\"input\":{\"count\":2}}]}}\n",
            "{\"type\":\"result\",\"is_error\":false,\"structured_output\":{\"text\":\"no tools\",\"calls\":[]}}\n",
        );
        let reply = read(printed, &tools, 0).unwrap();
        assert_eq!(
            (reply.text.as_str(), reply.calls[0].name.as_str()),
            ("", "read_log")
        );
        assert_eq!(reply.calls[0].input.as_ref().unwrap()["count"], 2);
    }

    #[test]
    fn a_long_conversation_is_made_to_fit_and_keeps_its_end() {
        let mut entries = vec![(true, "task".to_string())];
        entries.extend((0..50).map(|n| (false, format!("{n} {}", "ą".repeat(2000)))));
        entries.push((true, "the newest words".into()));
        fit(&mut entries, 20_000);
        let total: usize = entries.iter().map(|(_, text)| text.len()).sum();
        assert!(total <= 20_000, "{total}");
        assert_eq!(
            (entries[0].1.as_str(), entries[51].1.as_str()),
            ("task", "the newest words")
        );
        assert!(entries[50].1.len() > 3000, "the fresh results stay whole");
    }

    #[test]
    fn the_limits_are_read() {
        let text = "You are using your subscription\n\nCurrent session: 18% used · 4h 17m of 5h · resets Jan 2, 4:10am (Europe/Warsaw)\n\
            Current week (all models): 75% used · day 5 of 7 · resets Jan 4, 9am (Europe/Warsaw)\n";
        let found = read_limits(text);
        assert_eq!(
            found[0],
            Limit {
                name: "5h".into(),
                used: 18,
                resets: "Jan 2, 4:10am".into()
            }
        );
        assert_eq!((found[1].name.as_str(), found[1].used), ("Weekly", 75));
    }

    #[test]
    fn only_the_last_pictures_are_sent() {
        let shot =
            |id: &str| json!({ "role": "tool", "id": id, "content": "view", "picture": "AA==" });
        let history = [shot("a"), shot("b"), shot("c")];
        let sent = conversation(&history, ROOM);
        let blocks = sent["message"]["content"].as_array().unwrap();
        assert_eq!(
            blocks
                .iter()
                .filter(|block| block["type"] == "image")
                .count(),
            PICTURES
        );
        assert_eq!(blocks[1]["type"], "text");
    }
}
