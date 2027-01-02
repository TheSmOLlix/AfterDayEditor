//! Talking to the AI through Antigravity's program `agy`, with the account it is signed in to.
//! Its own tools are forbidden: it only says which of the editor's tools to use. It takes text
//! alone, no pictures.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::api::{Reply, Service, Tool};
use super::claude::{account, answer_schema, conversation, program, reply, system_prompt, Limit};

/// `agy` cuts off the end of a message of about 190 thousand bytes: this is safely less.
const ROOM: usize = 160_000;

/// Its settings for this question: whatever the user allows elsewhere, nothing is allowed here.
const FORBIDDEN: &str = r#"{"permissions":{"deny":["command(*)","read_file(*)","write_file(*)","read_url(*)","execute_url(*)","mcp(*)"]}}"#;

fn folder() -> Result<PathBuf, String> {
    // A folder of its own, with nothing in it to be read as instructions.
    let folder = crate::settings::folder()
        .unwrap_or_else(std::env::temp_dir)
        .join("antigravity");
    std::fs::create_dir_all(&folder)
        .map_err(|error| format!("Could not prepare Antigravity: {error}"))?;
    Ok(folder)
}

/// Stands in front of `xdg-open`, so that the sign-in page opens in the user's own browser, with
/// the user's own home, and not in one of the account's folder.
const BROWSER: &str = r#"#!/bin/sh
export HOME="$AD_HOME"
if [ -n "$AD_BUS" ]; then export DBUS_SESSION_BUS_ADDRESS="$AD_BUS"; else unset DBUS_SESSION_BUS_ADDRESS; fi
if [ -n "$AD_BROWSER" ]; then export BROWSER="$AD_BROWSER"; else unset BROWSER; fi
export PATH="$AD_PATH"
exec xdg-open "$@"
"#;

/// The program, set to the account of this service. For this protocol the field of the key names
/// the account's folder, which is a home of its own. The system's keyring is one for all homes,
/// so the program is kept from it and then writes its sign-in into a file there.
fn agy(service: &Service) -> Command {
    let mut command = Command::new(program(service.url.trim()));
    let Some(home) = account(&service.key) else {
        return command;
    };
    // If it cannot be made, the program says so itself.
    let _ = std::fs::create_dir_all(&home);
    command
        .env("HOME", &home)
        .env("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let bin = home.join("bin");
        let script = bin.join("xdg-open");
        let made = std::fs::create_dir_all(&bin)
            .and_then(|()| std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o700)))
            .and_then(|()| std::fs::write(&script, BROWSER))
            .and_then(|()| {
                std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700))
            });
        if made.is_ok() {
            let usual = |name| std::env::var_os(name).unwrap_or_default();
            let mut path = std::ffi::OsString::from(&bin);
            path.push(":");
            path.push(usual("PATH"));
            command
                .env("AD_HOME", usual("HOME"))
                .env("AD_BUS", usual("DBUS_SESSION_BUS_ADDRESS"))
                .env("AD_BROWSER", usual("BROWSER"))
                .env("AD_PATH", usual("PATH"))
                .env("BROWSER", &script)
                .env("PATH", path);
        }
    }
    command
}

/// The one message it is given: what it is to do, then the conversation, as text.
fn message(system: &str, tools: &[Tool], history: &[Value]) -> Value {
    let mut blocks = vec![json!({ "type": "text", "text": format!(
        "{}\nDo not use any tool of your own: no files, commands or searches.", system_prompt(system, tools)) })];
    let rules = blocks[0]["text"].as_str().map_or(0, str::len);
    let mut said = conversation(history, ROOM.saturating_sub(rules).max(ROOM / 4));
    if let Some(all) = said["message"]["content"].as_array_mut() {
        all.retain(|block| block["type"] == "text");
        blocks.append(all);
    }
    json!({ "event": "user", "message": { "content": blocks } })
}

/// Reads the line that ends the answer.
fn read(result: &Value, first: usize) -> Result<Reply, String> {
    let answer = &result["structured_output"];
    if result["status"] != "SUCCESS" || !answer.is_object() {
        let why = result["error"].as_str().filter(|why| !why.is_empty());
        return Err(format!(
            "Antigravity: {}",
            why.or(result["status"].as_str()).unwrap_or("no answer")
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
    let mut command = agy(service);
    command
        .current_dir(folder()?)
        // The prompt comes on the input, so the option for it is empty.
        .args([
            "-p=",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
        ])
        .args([
            "--settings",
            FORBIDDEN,
            "--disable-slash-commands",
            "--no-server",
        ])
        .args(["--model", service.model.trim()])
        .args(["--json-schema", &answer_schema().to_string()])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command
        .spawn()
        .map_err(|error| format!("Could not start Antigravity: {error}"))?;
    let mut input = child.stdin.take().ok_or("Antigravity takes no input")?;
    let asked = format!("{}\n", message(system, tools, history));
    let writer = std::thread::spawn(move || input.write_all(asked.as_bytes()));
    let mut errors = child.stderr.take().ok_or("Antigravity has no output")?;
    let errors = std::thread::spawn(move || {
        let mut said = String::new();
        let _ = errors.read_to_string(&mut said);
        said
    });
    let output = child.stdout.take().ok_or("Antigravity has no output")?;
    let result = BufReader::new(output)
        .lines()
        .map_while(Result::ok)
        .filter_map(|line| serde_json::from_str::<Value>(&line).ok())
        .filter(|line| line["event"] == "result")
        .last();
    let _ = child.wait();
    let _ = writer.join();
    let said = errors.join().unwrap_or_default();
    match result {
        Some(line) => read(&line["result"], history.len() * 100),
        None => {
            let said: String = said.trim().chars().take(400).collect();
            Err(format!("Antigravity gave no answer. {said}"))
        }
    }
}

/// How long the browser is waited for.
const PATIENCE: Duration = Duration::from_secs(300);

/// Signing in: `agy login` opens the browser itself and waits for it to come back.
#[derive(Default)]
pub struct Login {
    /// The program and the account's folder that `status` is about.
    about: (String, String),
    status: Option<String>,
    asking: Option<Receiver<String>>,
    running: Option<(Child, Instant)>,
    /// What the program printed while signing in.
    said: Arc<Mutex<String>>,
    problem: String,
}

impl Login {
    /// The button and what is known of the account. True when a sign-in has just succeeded.
    pub fn show(&mut self, ui: &mut egui::Ui, service: &Service) -> bool {
        let about = (service.url.clone(), service.key.clone());
        if about != self.about {
            // What ran for the other program stops.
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
                    self.asking = None;
                }
            }
        }
        if self.status.is_none() && self.asking.is_none() {
            self.asking = Some(ask_status(service.clone()));
        }
        if let Some(Ok(status)) = self.asking.as_ref().map(Receiver::try_recv) {
            self.status = Some(status);
            self.asking = None;
        }
        ui.weak(self.status.as_deref().unwrap_or("Asking who is signed in…"));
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
        } else if ui
            .button("Log in")
            .on_hover_text("Opens the browser to sign in with Google")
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
        let started = agy(service)
            .arg("login")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn();
        match started {
            Ok(mut child) => {
                keep(child.stdout.take(), self.said.clone());
                keep(child.stderr.take(), self.said.clone());
                self.running = Some((child, Instant::now()));
            }
            Err(error) => self.problem = format!("Could not start Antigravity: {error}"),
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

fn ask_status(service: Service) -> Receiver<String> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let done = agy(&service)
            .args(["login", "--status"])
            .stdin(Stdio::null())
            .output();
        let status = match done {
            Ok(done) if !done.status.success() => "Not signed in".into(),
            // What it has to say is on the output; the other stream carries its notes, such as
            // the one about the keyring that it is kept from.
            Ok(done) => last_line(&String::from_utf8_lossy(&done.stdout))
                .unwrap_or_else(|| "Signed in".into()),
            Err(error) => format!("Could not start Antigravity: {error}"),
        };
        tx.send(status)
    });
    rx
}

fn last_line(text: &str) -> Option<String> {
    let said = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !is_note(line));
    said.last().map(|line| line.chars().take(300).collect())
}

/// A line of the program's own log, such as `W0102 03:53:10.669606  1 file.go:1000] ...`.
fn is_note(line: &str) -> bool {
    let mut letters = line.chars();
    matches!(letters.next(), Some('I' | 'W' | 'E' | 'F'))
        && letters.take(4).filter(char::is_ascii_digit).count() == 4
}

/// The address of the sign-in page among what was printed.
fn address(said: &str) -> Option<&str> {
    said.split_whitespace()
        .find(|word| word.starts_with("https://"))
}

pub fn models(service: &Service) -> Result<Vec<String>, String> {
    let done = agy(service)
        .current_dir(folder()?)
        .arg("models")
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("Could not start Antigravity: {error}"))?;
    Ok(read_models(&String::from_utf8_lossy(&done.stdout)))
}

/// Rows such as `gemini-4-neon-low<tab>Gemini Neon (Low)`.
fn read_models(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|line| line.split_once('\t'))
        .map(|(name, _)| name.trim().to_string())
        .collect()
}

/// Reads rows such as `Gemini Models<tab>Weekly Limit Remaining<tab>94%<tab>2027-01-02T23:21:10Z`.
fn read_limits(text: &str) -> Vec<Limit> {
    text.lines()
        .filter_map(|line| {
            let mut parts = line.split('\t').map(str::trim);
            let (group, span, left) = (parts.next()?, parts.next()?, parts.next()?);
            let left: u8 = left.strip_suffix('%')?.parse().ok()?;
            let span = match span {
                "Five Hour Limit Remaining" => "5h",
                "Weekly Limit Remaining" => "Weekly",
                other => other,
            };
            // `2027-01-02T23:21:10Z` is shown as `01-02 23:21 UTC`.
            let resets = parts.next().and_then(|when| when.get(5..16));
            let resets = resets
                .map(|when| format!("{} UTC", when.replace('T', " ")))
                .unwrap_or_default();
            let name = format!(
                "{} {span}",
                group
                    .trim_end_matches(" models")
                    .trim_end_matches(" Models")
            );
            Some(Limit {
                name,
                used: 100u8.saturating_sub(left),
                resets,
            })
        })
        .collect()
}

pub fn limits(service: &Service) -> Result<Vec<Limit>, String> {
    let done = agy(service)
        .current_dir(folder()?)
        .arg("usage")
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("Could not start Antigravity: {error}"))?;
    let found = read_limits(&String::from_utf8_lossy(&done.stdout));
    if found.is_empty() {
        return Err("Antigravity told no limits".into());
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_and_the_limits_are_read() {
        let result = json!({ "status": "SUCCESS", "structured_output": { "text": "ok", "calls": [{ "tool": "get_scene", "input": {} }] } });
        let reply = read(&result, 0).unwrap();
        assert_eq!(
            (reply.text.as_str(), reply.calls[0].name.as_str()),
            ("ok", "get_scene")
        );
        assert!(read(&json!({ "status": "ERROR", "error": "no" }), 0).is_err());
        let found = read_limits("Gemini Models\tFive Hour Limit Remaining\t92%\t2027-01-02T06:52:30Z\nClaude and GPT models\tWeekly Limit Remaining\t100%\t\n");
        assert_eq!(
            found[0],
            Limit {
                name: "Gemini 5h".into(),
                used: 8,
                resets: "01-02 06:52 UTC".into()
            }
        );
        assert_eq!(
            (
                found[1].name.as_str(),
                found[1].used,
                found[1].resets.as_str()
            ),
            ("Claude and GPT Weekly", 0, "")
        );
    }

    #[test]
    fn the_address_of_the_sign_in_is_found() {
        let said = "Opening your browser...\nIf it does not open, visit:\n\n  https://a.b/auth?x=1\n\nWaiting...\n";
        assert_eq!(address(said), Some("https://a.b/auth?x=1"));
        assert_eq!(last_line(said).as_deref(), Some("Waiting..."));
        let noted =
            "Signed in as a@b.c\nW0102 03:53:10.669606 1 composite_token_storage.go:1000] Failed\n";
        assert_eq!(last_line(noted).as_deref(), Some("Signed in as a@b.c"));
    }

    #[test]
    fn pictures_are_not_sent() {
        let history =
            [json!({ "role": "tool", "id": "cc1", "content": "seen", "picture": "AAAA" })];
        let said = message("s", &[], &history).to_string();
        assert!(said.contains("seen") && !said.contains("AAAA"));
    }
}
