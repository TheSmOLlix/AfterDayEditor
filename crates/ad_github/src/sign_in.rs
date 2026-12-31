//! Signing in on GitHub's own page: the editor shows a code, and the page asks for it. No password
//! ever comes near the editor.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::api::{agent, Problem, Result};

/// What to type in where.
#[derive(Clone, Debug, PartialEq)]
pub struct Code {
    pub page: String,
    pub code: String,
    secret: String,
    every: Duration,
    until: Instant,
}

fn ask(url: &str, form: &[(&str, &str)]) -> Result<Value> {
    let mut answer = agent()
        .post(url)
        .header("Accept", "application/json")
        .send_form(form.iter().copied())
        .map_err(|error| Problem::NoConnection(error.to_string()))?;
    if answer.status().as_u16() == 404 {
        return Err(Problem::Other("GitHub does not know this Client ID".into()));
    }
    let text = answer.body_mut().read_to_string().map_err(|error| Problem::NoConnection(error.to_string()))?;
    serde_json::from_str(&text).map_err(|_| Problem::Other("GitHub's answer makes no sense".into()))
}

fn said(answer: &Value) -> Problem {
    let what = answer["error_description"].as_str().or(answer["error"].as_str());
    Problem::Other(format!("GitHub answered: {}", what.unwrap_or("something else")))
}

/// `site` is https://github.com. The Client ID belongs to an OAuth app and is not a secret.
pub fn begin(site: &str, client_id: &str) -> Result<Code> {
    let answer = ask(&format!("{site}/login/device/code"), &[("client_id", client_id), ("scope", "repo")])?;
    let part = |name: &str| answer[name].as_str().map(str::to_string).ok_or_else(|| said(&answer));
    let seconds = |name: &str, usual| Duration::from_secs(answer[name].as_u64().unwrap_or(usual));
    Ok(Code {
        page: part("verification_uri")?,
        code: part("user_code")?,
        secret: part("device_code")?,
        every: seconds("interval", 5),
        until: Instant::now() + seconds("expires_in", 900),
    })
}

/// Waits until the code was typed in, and gives the token.
pub fn wait(site: &str, client_id: &str, code: &Code, stop: &AtomicBool) -> Result<String> {
    let mut every = code.every;
    loop {
        let next = Instant::now() + every;
        while Instant::now() < next {
            if stop.load(Ordering::Relaxed) {
                return Err(Problem::Stopped);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        if Instant::now() > code.until {
            return Err(Problem::Other("The code is too old. Try again.".into()));
        }
        let form = [
            ("client_id", client_id),
            ("device_code", &code.secret),
            ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
        ];
        let answer = match ask(&format!("{site}/login/oauth/access_token"), &form) {
            // A tablet that shows the browser may have no connection for a moment.
            Err(Problem::NoConnection(_)) => continue,
            other => other?,
        };
        if let Some(token) = answer["access_token"].as_str() {
            return Ok(token.to_string());
        }
        match answer["error"].as_str() {
            Some("authorization_pending") => {}
            Some("slow_down") => every += Duration::from_secs(5),
            Some("access_denied") => return Err(Problem::Other("The sign-in was refused on GitHub".into())),
            Some("expired_token") => return Err(Problem::Other("The code is too old. Try again.".into())),
            _ => return Err(said(&answer)),
        }
    }
}
