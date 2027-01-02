//! Talking to the AI through the program `grok`, with the account signed in under its `GROK_HOME`.
//! Its own tools are switched off: it only says which of the editor's tools to use.
//! The question is a text file, so pictures are left out of it.

use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::Value;

use super::api::{Reply, Service, Tool};
use super::claude::{account, answer_schema, conversation, program, reply, system_prompt, Limit};

/// Bytes of conversation given to one question. Older tool results are shortened to fit.
const ROOM: usize = 500_000;
/// How long the browser is waited for.
const PATIENCE: Duration = Duration::from_secs(300);

/// Tool ids of `grok` 1.0.122, both spellings where the program accepts either.
const OWN_TOOLS: &str =
    "run_terminal_cmd,run_terminal_command,read_file,grep,list_dir,write,search_replace,\
StrReplace,web_search,web_fetch,task,spawn_subagent,image_gen,image_edit,workflow";

/// `grok`'s default leader socket is `$HOME/.grok/leader.sock`, one for every `GROK_HOME`.
/// A profile that joined it would answer as whoever owns that leader.
fn command(service: &Service) -> Result<Command, String> {
    let home = account(&service.key).ok_or_else(|| "Grok has no account folder yet".to_string())?;
    std::fs::create_dir_all(&home).map_err(|error| format!("Could not prepare Grok: {error}"))?;
    let mut command = Command::new(program(if service.url.trim().is_empty() {
        "grok"
    } else {
        service.url.trim()
    }));
    command
        .env("GROK_HOME", &home)
        .env("GROK_DISABLE_AUTOUPDATER", "1");
    command.arg("--leader-socket").arg(home.join("leader.sock"));
    Ok(command)
}

fn work_dir() -> Result<PathBuf, String> {
    let folder = crate::settings::folder()
        .unwrap_or_else(std::env::temp_dir)
        .join("grok");
    std::fs::create_dir_all(&folder).map_err(|error| format!("Could not prepare Grok: {error}"))?;
    Ok(folder)
}

/// The conversation as text. Image blocks from `conversation` are dropped.
fn asked_text(history: &[Value]) -> String {
    let said = conversation(history, ROOM);
    let mut text = String::new();
    let Some(blocks) = said["message"]["content"].as_array() else {
        return text;
    };
    for block in blocks.iter().filter(|block| block["type"] == "text") {
        let Some(piece) = block["text"].as_str() else {
            continue;
        };
        if piece.is_empty() {
            continue;
        }
        if !text.is_empty() {
            text.push_str("\n\n");
        }
        text.push_str(piece);
    }
    text
}

fn read_answer(result: &Value, first: usize) -> Result<Reply, String> {
    if result["type"] == "error" {
        return Err(format!("Grok: {}", result["message"].as_str().unwrap_or("no answer")));
    }
    let answer = &result["structured_output"];
    if result["is_error"] == true || !answer.is_object() {
        let why = result["structuredOutputError"]
            .as_str()
            .or(result["error"].as_str())
            .or(result["result"].as_str())
            .filter(|why| !why.is_empty());
        let errors = result["errors"]
            .as_array()
            .and_then(|all| all.first())
            .and_then(|one| one.as_str());
        return Err(format!("Grok: {}", why.or(errors).unwrap_or("no answer")));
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
    let folder = work_dir()?;
    static WRITTEN: AtomicUsize = AtomicUsize::new(0);
    let number = WRITTEN.fetch_add(1, Ordering::Relaxed);
    let system_file = folder.join(format!("system-{}-{number}.md", std::process::id()));
    let prompt_file = folder.join(format!("prompt-{}-{number}.txt", std::process::id()));
    let asked = asked_text(history);
    let asked = if asked.is_empty() {
        "Go on.".to_string()
    } else {
        asked
    };
    std::fs::write(&system_file, system_prompt(system, tools))
        .and_then(|()| std::fs::write(&prompt_file, asked))
        .map_err(|error| format!("Could not prepare Grok: {error}"))?;
    let mut command = command(service)?;
    command
        .current_dir(&folder)
        .args(["--prompt-file"])
        .arg(&prompt_file)
        .args(["--system-prompt-file"])
        .arg(&system_file)
        .args(["--output-format", "json", "--json-schema"])
        .arg(answer_schema().to_string())
        .args([
            "--max-turns",
            "1",
            "--no-subagents",
            "--disable-web-search",
            "--no-memory",
            "--no-plan",
            "--verbatim",
        ])
        .args(["--disallowed-tools", OWN_TOOLS]);
    let model = service.model.trim();
    if !model.is_empty() {
        command.args(["--model", model]);
    }
    if !service.effort.is_empty() {
        command.args(["--reasoning-effort", service.effort.trim()]);
    }
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let run = command
        .spawn()
        .map_err(|error| format!("Could not start Grok: {error}"));
    let result = run.and_then(|mut child| finish(&mut child));
    let _ = std::fs::remove_file(&system_file);
    let _ = std::fs::remove_file(&prompt_file);
    let (printed, said) = result?;
    match serde_json::from_str::<Value>(printed.trim()) {
        Ok(value) => read_answer(&value, history.len() * 100),
        Err(_) => {
            let said: String = said.trim().chars().take(400).collect();
            Err(format!("Grok gave no answer. {said}"))
        }
    }
}

fn finish(child: &mut Child) -> Result<(String, String), String> {
    let mut output = child.stdout.take().ok_or("Grok has no output")?;
    let mut errors = child.stderr.take().ok_or("Grok has no output")?;
    let errors = std::thread::spawn(move || {
        let mut said = String::new();
        let _ = errors.read_to_string(&mut said);
        said
    });
    let printed = std::thread::spawn(move || {
        let mut said = String::new();
        let _ = output.read_to_string(&mut said);
        said
    });
    let _ = child.wait();
    Ok((
        printed.join().unwrap_or_default(),
        errors.join().unwrap_or_default(),
    ))
}

/// Rows such as `  * grok-4.7 (default)` and `  - grok-4.6`.
fn read_models(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|line| {
            let line = line.trim();
            let name = line
                .strip_prefix("* ")
                .or_else(|| line.strip_prefix("- "))?;
            let name = name.trim().trim_end_matches(" (default)").trim();
            if name.is_empty() || name.contains(char::is_whitespace) {
                None
            } else {
                Some(name.to_string())
            }
        })
        .collect()
}

pub fn models(service: &Service) -> Result<Vec<String>, String> {
    let done = command(service)?
        .current_dir(work_dir()?)
        .arg("models")
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("Could not start Grok: {error}"))?;
    Ok(read_models(&String::from_utf8_lossy(&done.stdout)))
}

/// `grok usage --json`: one object with `status`, `plan`, `period`, `usedPercent`, `resetsAt`.
fn read_limits(value: &Value) -> Result<Vec<Limit>, String> {
    match value["status"].as_str() {
        Some("ok") => {}
        Some("managedByTeam") => return Err("Your team shows the limits".into()),
        Some("apiKey") => return Err("This sign-in has no plan limit".into()),
        Some("selfMetered") => return Err("This deployment counts its own use".into()),
        Some("modelEndpoint") => return Err("This account uses its own model endpoint".into()),
        Some("noBillingData") => return Err("Grok told no limits".into()),
        Some(other) => return Err(format!("Grok: {other}")),
        None => return Err("Grok told no limits".into()),
    }
    let Some(used) = value["usedPercent"].as_f64() else {
        return Err("Grok told no limits".into());
    };
    let used = used.round().clamp(0.0, 100.0) as u8;
    let period = match value["period"].as_str() {
        Some("weekly") => "Weekly",
        Some("monthly") => "Monthly",
        Some(other) => other,
        None => "limit",
    };
    let plan = value["plan"].as_str().unwrap_or("Grok");
    let resets = value["resetsAt"].as_str().and_then(|when| when.get(5..16));
    let resets = resets
        .map(|when| format!("{} UTC", when.replace('T', " ")))
        .unwrap_or_default();
    Ok(vec![Limit {
        name: format!("{plan} {period}"),
        used,
        resets,
    }])
}

pub fn limits(service: &Service) -> Result<Vec<Limit>, String> {
    let signed_in = account(&service.key).is_some_and(|home| home.join("auth.json").exists());
    if !signed_in {
        return Err("Log in under Settings to see the limits".into());
    }
    let done = command(service)?
        .current_dir(work_dir()?)
        .args(["usage", "--json"])
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("Could not start Grok: {error}"))?;
    let told: Value = serde_json::from_slice(&done.stdout).map_err(|_| {
        let said = String::from_utf8_lossy(&done.stderr);
        let said = said.trim();
        // grok 1.0.122 on the shell route prints this and exits 1. The plan limit is only on the daemon route.
        if said.contains("can't show your plan's usage") {
            return "This grok does not report the plan limit from a program yet".to_string();
        }
        if said.is_empty() {
            "Grok told no limits".to_string()
        } else {
            said.chars().take(300).collect()
        }
    })?;
    read_limits(&told)
}

/// The address of the sign-in page among what was printed.
fn address(said: &str) -> Option<&str> {
    said.split_whitespace()
        .find(|word| word.starts_with("https://"))
}

fn last_line(text: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .last()
        .map(|line| line.chars().take(300).collect())
}

/// An `email` field anywhere in `auth.json`. The file also holds the tokens, which stay there.
fn email_in(value: &Value) -> Option<String> {
    match value {
        Value::Object(map) => map
            .get("email")
            .and_then(|email| email.as_str())
            .filter(|email| email.contains('@'))
            .map(str::to_string)
            .or_else(|| map.values().find_map(email_in)),
        Value::Array(list) => list.iter().find_map(email_in),
        _ => None,
    }
}

fn who(home: &Path) -> String {
    let Ok(text) = std::fs::read_to_string(home.join("auth.json")) else {
        return "Not signed in".into();
    };
    match serde_json::from_str::<Value>(&text)
        .ok()
        .as_ref()
        .and_then(email_in)
    {
        Some(email) => format!("Signed in as {email}"),
        None if text.trim().is_empty() => "Not signed in".into(),
        None => "Signed in".into(),
    }
}

/// Signing in: `grok login --oauth` opens the browser and waits for it to come back.
#[derive(Default)]
pub struct Login {
    about: (String, String),
    status: Option<String>,
    running: Option<(Child, Instant)>,
    said: Arc<Mutex<String>>,
    problem: String,
}

impl Login {
    /// The button and what is known of the account. True when a sign-in has just succeeded.
    pub fn show(&mut self, ui: &mut egui::Ui, service: &Service) -> bool {
        let about = (service.url.clone(), service.key.clone());
        if about != self.about {
            *self = Self::default();
            self.about = about;
        }
        let mut signed_in = false;
        if let Some((child, since)) = &mut self.running {
            let late = since.elapsed() > PATIENCE;
            match child.try_wait() {
                Ok(None) if !late => {}
                ended => {
                    signed_in = matches!(ended, Ok(Some(status)) if status.success());
                    if !signed_in {
                        let said = self
                            .said
                            .lock()
                            .map(|said| said.clone())
                            .unwrap_or_default();
                        self.problem = last_line(&said)
                            .unwrap_or_else(|| "The sign-in was not finished".into());
                    }
                    self.stop();
                    self.status = None;
                }
            }
        }
        let home = account(&service.key);
        if self.status.is_none() && self.running.is_none() {
            self.status = Some(
                home.as_ref()
                    .map(|home| who(home))
                    .unwrap_or_else(|| "Not signed in".into()),
            );
        }
        ui.weak(self.status.as_deref().unwrap_or("Not signed in"));
        if self.running.is_some() {
            let said = self
                .said
                .lock()
                .map(|said| said.clone())
                .unwrap_or_default();
            ui.horizontal_wrapped(|ui| {
                ui.spinner();
                ui.label("Finish signing in in the browser.");
                if let Some(url) = address(&said) {
                    if ui
                        .button("Copy the address")
                        .on_hover_text("If no browser opened")
                        .clicked()
                    {
                        ui.ctx().copy_text(url.to_string());
                    }
                }
                if ui.button("Cancel").clicked() {
                    self.stop();
                }
            });
        } else if home.is_none() {
            ui.weak("The account folder is not ready yet.");
        } else if ui
            .button("Log in")
            .on_hover_text("Opens the browser to sign in to xAI")
            .clicked()
        {
            self.start(service);
        }
        if !self.problem.is_empty() {
            ui.colored_label(ui.visuals().warn_fg_color, &self.problem);
        }
        signed_in
    }

    fn start(&mut self, service: &Service) {
        self.problem.clear();
        self.said = Arc::default();
        let started = command(service).and_then(|mut command| {
            command
                .arg("login")
                .arg("--oauth")
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            command
                .spawn()
                .map_err(|error| format!("Could not start Grok: {error}"))
        });
        match started {
            Ok(mut child) => {
                keep(child.stdout.take(), self.said.clone());
                keep(child.stderr.take(), self.said.clone());
                self.running = Some((child, Instant::now()));
            }
            Err(error) => self.problem = error,
        }
    }

    fn stop(&mut self) {
        if let Some((mut child, _)) = self.running.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for Login {
    fn drop(&mut self) {
        self.stop();
    }
}

fn keep(from: Option<impl Read + Send + 'static>, said: Arc<Mutex<String>>) {
    let Some(from) = from else { return };
    std::thread::spawn(move || {
        for line in BufReader::new(from).lines().map_while(Result::ok) {
            if let Ok(mut said) = said.lock() {
                *said += &line;
                said.push('\n');
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_answer_the_models_and_the_limit_are_read() {
        let result = json!({ "is_error": false, "structured_output": { "text": "ok", "calls": [{ "tool": "get_scene", "input": {} }] } });
        let reply = read_answer(&result, 0).unwrap();
        assert_eq!(
            (reply.text.as_str(), reply.calls[0].name.as_str()),
            ("ok", "get_scene")
        );
        assert!(read_answer(&json!({ "is_error": true, "subtype": "error_max_structured_output_retries", "errors": ["no"] }), 0).is_err());
        match read_answer(&json!({ "type": "error", "message": "Not signed in." }), 0) {
            Err(why) => assert!(why.contains("Not signed in"), "{why}"),
            Ok(_) => panic!("an error object was taken as an answer"),
        }
        let listed = "You are logged in with grok.com.\n\nDefault model: grok-4.7\n\nAvailable models:\n  * grok-4.7 (default)\n  - grok-4.6\n";
        assert_eq!(
            read_models(listed),
            vec!["grok-4.7".to_string(), "grok-4.6".to_string()]
        );
        let found = read_limits(&json!({
            "status": "ok", "plan": "Pro", "period": "weekly", "usedPercent": 42.5, "resetsAt": "2026-06-08T00:00:00Z"
        }))
        .unwrap();
        assert_eq!(
            found[0],
            Limit {
                name: "Pro Weekly".into(),
                used: 43,
                resets: "06-08 00:00 UTC".into()
            }
        );
        assert!(read_limits(&json!({ "status": "noBillingData" })).is_err());
    }

    #[test]
    fn the_sign_in_address_and_the_account_email_are_found() {
        let said =
            "Opening your browser...\nVisit:\n\n  https://auth.x.ai/oauth?x=1\n\nWaiting...\n";
        assert_eq!(address(said), Some("https://auth.x.ai/oauth?x=1"));
        assert_eq!(last_line(said).as_deref(), Some("Waiting..."));
        let stored = json!({ "https://auth.x.ai::account": { "key": "secret", "email": "a@b.c" } });
        assert_eq!(email_in(&stored).as_deref(), Some("a@b.c"));
        assert_eq!(email_in(&json!({ "key": "secret" })), None);
    }

    #[test]
    fn pictures_are_left_out_of_the_question() {
        let history =
            [json!({ "role": "tool", "id": "cc1", "content": "seen", "picture": "AAAA" })];
        let said = asked_text(&history);
        assert!(said.contains("seen") && !said.contains("AAAA"));
    }
}
