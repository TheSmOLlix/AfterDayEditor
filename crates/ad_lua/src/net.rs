//! `Net`: web requests, WebSockets, stored values and voice hand-over for Lua scripts.
//!
//! One [`NetHub`] is shared by the game's screens and the level's scripts, so a login made in
//! the menu is still there in the level. Nothing here blocks a frame: every request and every
//! socket runs on its own thread.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ad_core::notes;

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use mlua::serde::SerializeOptions;
use mlua::{Lua, LuaSerdeExt, Table};
use web_time::{Instant, SystemTime, UNIX_EPOCH};

#[cfg_attr(target_arch = "wasm32", path = "net/browser.rs")]
#[cfg_attr(not(target_arch = "wasm32"), path = "net/threads.rs")]
mod wire;

pub(crate) use wire::open_in_browser;

/// What happened on a socket.
#[derive(Debug, Clone, PartialEq)]
pub enum SocketEvent {
    Open,
    Message(String),
    Closed(String),
}

impl SocketEvent {
    fn parts(self) -> (&'static str, String) {
        match self {
            Self::Open => ("open", String::new()),
            Self::Message(text) => ("message", text),
            Self::Closed(reason) => ("close", reason),
        }
    }
}

struct Socket {
    /// Dropping it closes the connection.
    outgoing: wire::Outgoing,
    events: Receiver<SocketEvent>,
}

/// The answer to a web request.
#[derive(Debug, Clone, Default)]
pub struct Answer {
    pub status: u16,
    pub body: String,
    pub error: String,
}

/// A voice that a script wants to be heard.
#[derive(Debug, Clone)]
pub struct Heard {
    pub speaker: u64,
    /// Mono, -1 to 1, at [`Heard::RATE`].
    pub samples: Vec<f32>,
}

impl Heard {
    pub const RATE: u32 = 16_000;
}

#[derive(Default)]
struct State {
    next_id: u64,
    requests: HashMap<u64, Receiver<Answer>>,
    sockets: HashMap<u64, Socket>,
    folder: Option<PathBuf>,
    stored: BTreeMap<String, String>,
    memory: BTreeMap<String, String>,
    /// The level asked for the microphone.
    voice_wanted: bool,
    /// Loudness of the own voice and pieces of it, μ-law at 16 kHz.
    voice_level: f32,
    spoken: Vec<Vec<u8>>,
    heard: Vec<Heard>,
    /// Where each speaker is and how loud, `[x, y, z, volume]`.
    speakers: HashMap<u64, [f32; 4]>,
    /// Web requests that still have to finish before the program may end.
    pending: Vec<wire::Worker>,
    /// `stored` is newer than its file.
    unwritten: bool,
    /// A thread is writing it.
    writing: bool,
}

#[derive(Clone, Default)]
pub struct NetHub {
    state: Arc<Mutex<State>>,
}

impl NetHub {
    fn with<R>(&self, f: impl FnOnce(&mut State) -> R) -> R {
        f(&mut self.state.lock().expect("NetHub mutex poisoned"))
    }

    /// Where `Net.set` keeps its values. Without a folder they last as long as the program.
    pub fn set_folder(&self, folder: Option<PathBuf>) {
        self.wait_for_writing(Duration::from_secs(5));
        let text = folder
            .as_deref()
            .and_then(|f| notes::read(&f.join("net.json")).ok());
        let stored = text.as_deref().map(serde_json::from_str);
        let damaged = matches!(stored, Some(Err(_)));
        self.with(|state| {
            state.stored = stored.and_then(Result::ok).unwrap_or_default();
            state.folder = folder;
        });
        // The next value would be written over it, and maybe somebody can still repair it.
        if let Some(text) = text.filter(|text| damaged && !text.is_empty()) {
            let kept = self.backup("damaged", &text);
            log::error!("Net: the stored values cannot be read; they are kept as {kept:?}");
        }
    }

    /// Until everything that was set is in its file.
    pub fn wait_for_writing(&self, patience: Duration) {
        let until = Instant::now() + patience;
        while self.with(|state| state.writing) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Writes what is stored, again and again until nothing new has come meanwhile.
    fn write_stored(&self) {
        while let Some((folder, stored)) = self.with(|state| {
            state.writing = std::mem::take(&mut state.unwritten);
            let folder = state.folder.clone().filter(|_| state.writing);
            state.writing = folder.is_some();
            Some((folder?, state.stored.clone()))
        }) {
            let text = serde_json::to_string_pretty(&stored).unwrap_or_default();
            if let Err(error) = notes::write_through(&folder.join("net.json"), &text) {
                log::warn!("Net: not stored: {error}");
            }
        }
    }

    /// True while a socket is open: the world must go on even if this player pauses.
    pub fn is_online(&self) -> bool {
        self.with(|state| !state.sockets.is_empty())
    }

    /// Ends every connection and forgets voices. Requests under way still finish.
    pub fn leave(&self) {
        self.with(|state| {
            state.sockets.clear();
            state.voice_wanted = false;
            state.spoken.clear();
            state.heard.clear();
            state.speakers.clear();
        });
    }

    /// Waits, but not forever, for requests such as the last save to reach the server.
    pub fn finish(&self, patience: Duration) {
        let waiting = self.with(|state| std::mem::take(&mut state.pending));
        let until = Instant::now() + patience;
        while waiting.iter().any(|w| !w.is_finished()) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
        self.wait_for_writing(patience);
    }

    pub fn request(
        &self,
        method: &str,
        url: &str,
        headers: Vec<(String, String)>,
        body: Option<String>,
    ) -> u64 {
        let (send, receive) = std::sync::mpsc::channel();
        let (method, url) = (method.to_ascii_uppercase(), url.to_string());
        let worker = wire::perform(method, url, headers, body, send);
        self.with(|state| {
            state.pending.retain(|w| !w.is_finished());
            state.pending.push(worker);
            state.next_id += 1;
            state.requests.insert(state.next_id, receive);
            state.next_id
        })
    }

    /// `None` while the request is under way, and after its answer was taken.
    pub fn answer(&self, id: u64) -> Option<Answer> {
        self.with(|state| {
            let answer = match state.requests.get(&id)?.try_recv() {
                Ok(answer) => answer,
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => Answer {
                    error: "the request failed".into(),
                    ..Default::default()
                },
            };
            state.requests.remove(&id);
            Some(answer)
        })
    }

    pub fn connect(&self, url: &str) -> u64 {
        let (events_send, events) = std::sync::mpsc::channel();
        let outgoing = wire::connect(url, events_send);
        self.with(|state| {
            state.next_id += 1;
            let id = state.next_id;
            state.sockets.insert(id, Socket { outgoing, events });
            id
        })
    }

    pub fn send(&self, id: u64, text: String) -> bool {
        self.with(|state| {
            state
                .sockets
                .get(&id)
                .is_some_and(|socket| wire::send(&socket.outgoing, text))
        })
    }

    /// What happened on a socket since the last call. A closed socket is forgotten.
    pub fn poll(&self, id: u64) -> Vec<SocketEvent> {
        self.with(|state| {
            let Some(socket) = state.sockets.get(&id) else {
                return Vec::new();
            };
            let events: Vec<SocketEvent> = socket.events.try_iter().collect();
            if events.iter().any(|e| matches!(e, SocketEvent::Closed(_))) {
                state.sockets.remove(&id);
            }
            events
        })
    }

    pub fn close(&self, id: u64) {
        self.with(|state| state.sockets.remove(&id));
    }

    pub fn get(&self, key: &str) -> Option<String> {
        self.with(|state| state.stored.get(key).cloned())
    }

    /// The value is in its file a little later: a disk can take longer than a frame.
    pub fn set(&self, key: &str, value: Option<String>) {
        let start = self.with(|state| {
            let old = match value {
                Some(ref value) => state.stored.insert(key.to_string(), value.clone()),
                None => state.stored.remove(key),
            };
            if old == value {
                return false;
            }
            state.unwritten = true;
            state.folder.is_some() && !std::mem::replace(&mut state.writing, true)
        });
        if start {
            let hub = self.clone();
            #[cfg(not(target_arch = "wasm32"))]
            std::thread::spawn(move || hub.write_stored());
            #[cfg(target_arch = "wasm32")]
            hub.write_stored();
        }
    }

    /// Keeps a copy of something precious next to the stored values. Returns its path.
    pub fn backup(&self, name: &str, text: &str) -> Option<PathBuf> {
        let folder = self.with(|state| state.folder.clone())?.join("backups");
        let name: String = name
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();
        let path = folder.join(format!("{name}-{}.json", unix_time()));
        notes::write(&path, text).ok()?;
        Some(path)
    }

    pub fn voice_wanted(&self) -> bool {
        self.with(|state| state.voice_wanted)
    }

    /// Takes the microphone's news, for the level to send.
    pub fn speak(&self, level: f32, pieces: Vec<Vec<u8>>) {
        self.with(|state| {
            state.voice_level = level;
            state.spoken.extend(pieces);
            // A script that does not take them must not fill the memory.
            let extra = state.spoken.len().saturating_sub(64);
            state.spoken.drain(..extra);
        });
    }

    pub fn take_heard(&self) -> Vec<Heard> {
        self.with(|state| std::mem::take(&mut state.heard))
    }

    pub fn speakers(&self) -> HashMap<u64, [f32; 4]> {
        self.with(|state| state.speakers.clone())
    }
}

fn unix_time() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// 8-bit logarithmic companding, the same as the Godot game's `_encode_ulaw`.
pub fn encode_ulaw(sample: f32) -> u8 {
    let sign = if sample < 0.0 { 0x80 } else { 0x00 };
    let magnitude = sample.abs().min(1.0);
    let compressed = (1.0 + 127.0 * magnitude).ln() / 128f32.ln();
    sign | (compressed * 127.0).round().clamp(0.0, 127.0) as u8
}

pub fn decode_ulaw(byte: u8) -> f32 {
    let sign = if byte & 0x80 != 0 { -1.0 } else { 1.0 };
    let quantised = f32::from(byte & 0x7F) / 127.0;
    sign * (128f32.powf(quantised) - 1.0) / 127.0
}

/// Puts the `Net` table into a Lua state.
pub fn install(lua: &Lua, hub: &NetHub) -> mlua::Result<()> {
    let net = lua.create_table()?;

    let to = hub.clone();
    net.set(
        "http",
        lua.create_function(
            move |_, (method, url, headers, body): (String, String, Option<Table>, Option<String>)| {
                let mut list = Vec::new();
                if let Some(headers) = headers {
                    for pair in headers.pairs::<String, String>() {
                        list.push(pair?);
                    }
                }
                Ok(to.request(&method, &url, list, body))
            },
        )?,
    )?;
    let to = hub.clone();
    net.set(
        "response",
        lua.create_function(move |lua, id: u64| {
            let Some(answer) = to.answer(id) else {
                return Ok(mlua::Value::Nil);
            };
            let table = lua.create_table()?;
            table.set("ok", (200..300).contains(&answer.status))?;
            table.set("status", answer.status)?;
            table.set("body", answer.body)?;
            table.set("error", answer.error)?;
            Ok(mlua::Value::Table(table))
        })?,
    )?;
    let to = hub.clone();
    net.set(
        "connect",
        lua.create_function(move |_, url: String| Ok(to.connect(&url)))?,
    )?;
    let to = hub.clone();
    net.set(
        "send",
        lua.create_function(move |_, (id, text): (u64, String)| Ok(to.send(id, text)))?,
    )?;
    let to = hub.clone();
    net.set(
        "poll",
        lua.create_function(move |lua, id: u64| {
            let list = lua.create_table()?;
            for (i, event) in to.poll(id).into_iter().enumerate() {
                let (kind, data) = event.parts();
                let row = lua.create_table()?;
                row.set("kind", kind)?;
                row.set("data", data)?;
                list.set(i + 1, row)?;
            }
            Ok(list)
        })?,
    )?;
    let to = hub.clone();
    net.set(
        "close",
        lua.create_function(move |_, id: u64| {
            to.close(id);
            Ok(())
        })?,
    )?;

    // Net.parse(text) keeps arrays apart from objects, so that Net.json gives them back as such.
    net.set(
        "parse",
        lua.create_function(|lua, text: String| {
            let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
                return Ok(mlua::Value::Nil);
            };
            let options = SerializeOptions::new()
                .serialize_none_to_null(false)
                .serialize_unit_to_null(false);
            lua.to_value_with(&value, options)
        })?,
    )?;
    net.set(
        "json",
        lua.create_function(|lua, value: mlua::Value| {
            let value: serde_json::Value = lua.from_value(value)?;
            serde_json::to_string(&value).map_err(mlua::Error::external)
        })?,
    )?;
    // Net.array(t) marks a table as a list, also while it is empty.
    net.set(
        "array",
        lua.create_function(|lua, table: Option<Table>| {
            let table = match table {
                Some(table) => table,
                None => lua.create_table()?,
            };
            table.set_metatable(Some(lua.array_metatable()))?;
            Ok(table)
        })?,
    )?;

    let to = hub.clone();
    net.set(
        "get",
        lua.create_function(move |_, key: String| Ok(to.get(&key)))?,
    )?;
    let to = hub.clone();
    net.set(
        "set",
        lua.create_function(move |_, (key, value): (String, Option<String>)| {
            to.set(&key, value);
            Ok(())
        })?,
    )?;
    let to = hub.clone();
    net.set(
        "recall",
        lua.create_function(move |_, key: String| {
            Ok(to.with(|state| state.memory.get(&key).cloned()))
        })?,
    )?;
    let to = hub.clone();
    net.set(
        "remember",
        lua.create_function(move |_, (key, value): (String, Option<String>)| {
            to.with(|state| match value {
                Some(value) => state.memory.insert(key, value),
                None => state.memory.remove(&key),
            });
            Ok(())
        })?,
    )?;
    let to = hub.clone();
    net.set(
        "backup",
        lua.create_function(move |_, (name, text): (String, String)| {
            Ok(to
                .backup(&name, &text)
                .map(|path| path.display().to_string()))
        })?,
    )?;

    net.set(
        "open_url",
        lua.create_function(|_, url: String| Ok(open_in_browser(&url)))?,
    )?;
    // A game for Windows in Wine may be on a console, where a page opens nowhere: it shows links as
    // a QR code for the phone.
    net.set(
        "has_browser",
        lua.create_function(|_, ()| Ok(!ad_core::wine::here()))?,
    )?;
    net.set("qr", lua.create_function(|_, text: String| Ok(qr_code(&text)))?)?;
    net.set("time", lua.create_function(|_, ()| Ok(unix_time()))?)?;
    // Today on this computer's calendar: year, month, day, and the clock time after them.
    net.set(
        "date",
        lua.create_function(|_, ()| {
            let now = jiff::ZonedDateTime::now();
            Ok((now.year(), now.month(), now.day(), now.hour(), now.minute(), now.second()))
        })?,
    )?;
    // 32 hex digits that cannot be guessed, for the `state` of a sign-in in the browser.
    net.set(
        "random_hex",
        lua.create_function(|_, ()| Ok(uuid::Uuid::new_v4().simple().to_string()))?,
    )?;

    let to = hub.clone();
    net.set(
        "voice",
        lua.create_function(move |_, wanted: bool| {
            to.with(|state| state.voice_wanted = wanted);
            Ok(())
        })?,
    )?;
    let to = hub.clone();
    net.set(
        "voice_level",
        lua.create_function(move |_, ()| Ok(to.with(|state| state.voice_level)))?,
    )?;
    let to = hub.clone();
    net.set(
        "voice_take",
        lua.create_function(move |lua, ()| {
            let spoken = to.with(|state| std::mem::take(&mut state.spoken));
            lua.create_sequence_from(spoken.into_iter().map(|piece| BASE64.encode(piece)))
        })?,
    )?;
    let to = hub.clone();
    net.set(
        "voice_hear",
        lua.create_function(move |_, (speaker, text): (u64, String)| {
            let Ok(bytes) = BASE64.decode(text) else {
                return Ok(());
            };
            // More than a second at once is not a voice.
            if bytes.len() <= Heard::RATE as usize {
                let samples = bytes.into_iter().map(decode_ulaw).collect();
                to.with(|state| {
                    if state.heard.len() < 256 {
                        state.heard.push(Heard { speaker, samples });
                    }
                });
            }
            Ok(())
        })?,
    )?;
    let to = hub.clone();
    net.set(
        "voice_place",
        lua.create_function(
            move |_, (speaker, x, y, z, volume): (u64, f32, f32, f32, f32)| {
                to.with(|state| state.speakers.insert(speaker, [x, y, z, volume]));
                Ok(())
            },
        )?,
    )?;
    let to = hub.clone();
    net.set(
        "voice_forget",
        lua.create_function(move |_, speaker: u64| {
            to.with(|state| state.speakers.remove(&speaker));
            Ok(())
        })?,
    )?;

    lua.globals().set("Net", net)
}

/// The rows of a QR code, `#` for dark, without the bright edge it needs around it.
fn qr_code(text: &str) -> Option<Vec<String>> {
    // A screen has no scratches to make up for, and fewer squares can be read from further away.
    let code = qrcodegen::QrCode::encode_text(text, qrcodegen::QrCodeEcc::Low).ok()?;
    let side = 0..code.size();
    let row = |y| side.clone().map(|x| if code.get_module(x, y) { '#' } else { '.' }).collect();
    Some(side.clone().map(row).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ulaw_matches_the_godot_formula() {
        assert_eq!(encode_ulaw(0.0), 0);
        assert_eq!(encode_ulaw(1.0), 127);
        assert_eq!(encode_ulaw(-1.0), 255);
        for sample in [-0.8, -0.1, -0.01, 0.01, 0.1, 0.5, 0.9] {
            assert!((decode_ulaw(encode_ulaw(sample)) - sample).abs() < 0.03);
        }
    }

    #[test]
    fn stored_values_outlive_the_program_and_damage() {
        let folder = std::env::temp_dir().join(format!("ad_net_stored_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let open = || {
            let hub = NetHub::default();
            hub.set_folder(Some(folder.clone()));
            hub
        };
        let hub = open();
        for i in 0..200 {
            hub.set("save", Some(i.to_string()));
            hub.set("gone", Some(i.to_string()));
        }
        hub.set("gone", None);
        hub.finish(Duration::from_secs(10));
        let hub = open();
        assert_eq!((hub.get("save").as_deref(), hub.get("gone")), (Some("199"), None));

        let file = folder.join("net.json");
        std::fs::write(&file, "{\"save\": \"19").unwrap();
        let hub = open();
        assert_eq!(hub.get("save"), None);
        hub.set("save", Some("new".into()));
        hub.finish(Duration::from_secs(10));
        assert_eq!(open().get("save").as_deref(), Some("new"));
        let kept = std::fs::read_dir(folder.join("backups")).unwrap().next().unwrap().unwrap();
        assert_eq!(std::fs::read_to_string(kept.path()).unwrap(), "{\"save\": \"19");
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn json_keeps_empty_lists_and_empty_objects() {
        let lua = Lua::new();
        install(&lua, &NetHub::default()).unwrap();
        let text: String = lua
            .load(r#"return Net.json(Net.parse('{"a":[],"b":{},"c":[1],"d":"x"}'))"#)
            .eval()
            .unwrap();
        assert_eq!(text, r#"{"a":[],"b":{},"c":[1],"d":"x"}"#);
    }

    #[test]
    fn a_socket_talks_to_a_server_and_is_closed_by_leaving() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let mut socket = tungstenite::accept(listener.accept().unwrap().0).unwrap();
            let asked = socket.read().unwrap().into_text().unwrap();
            socket
                .send(tungstenite::Message::text(format!("echo {}", asked.as_str())))
                .unwrap();
            // Ends when the client closes.
            while socket.read().is_ok() {}
        });
        let hub = NetHub::default();
        let id = hub.connect(&format!("ws://127.0.0.1:{port}/ws?room=1"));
        assert!(hub.send(id, "hello".into()));
        let mut events = Vec::new();
        while events.len() < 2 {
            events.extend(hub.poll(id));
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(
            events,
            [SocketEvent::Open, SocketEvent::Message("echo hello".into())]
        );
        assert!(hub.is_online());
        hub.leave();
        assert!(!hub.is_online());
        server.join().unwrap();
    }
}
