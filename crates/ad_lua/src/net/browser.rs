//! Talks to servers from a web page, in the ways the browser allows: only with a server that
//! permits it (CORS), and from a page of `https://` only over `https://` and `wss://`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::Sender;

use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::{spawn_local, JsFuture};
use web_sys::{CloseEvent, Headers, MessageEvent, Request, RequestInit, Response, WebSocket};

use super::{Answer, SocketEvent};

/// Requests go on by themselves; a page cannot wait for them.
pub struct Worker;

impl Worker {
    pub fn is_finished(&self) -> bool {
        true
    }
}

pub fn perform(
    method: String,
    url: String,
    headers: Vec<(String, String)>,
    body: Option<String>,
    answer: Sender<Answer>,
) -> Worker {
    spawn_local(async move {
        let result = ask(&method, &url, &headers, body).await;
        let _ = answer.send(result.unwrap_or_else(|error| Answer {
            error: text_of(&error),
            ..Default::default()
        }));
    });
    Worker
}

async fn ask(
    method: &str,
    url: &str,
    headers: &[(String, String)],
    body: Option<String>,
) -> Result<Answer, JsValue> {
    let list = Headers::new()?;
    for (name, value) in headers {
        list.append(name, value)?;
    }
    let options = RequestInit::new();
    options.set_method(method);
    options.set_headers(&list);
    // The browser refuses a GET with a body, even with an empty one.
    if let Some(body) = body.filter(|body| !body.is_empty()) {
        options.set_body(&body.into());
    }
    let request = Request::new_with_str_and_init(url, &options)?;
    let window = web_sys::window().ok_or("no window")?;
    let response: Response = JsFuture::from(window.fetch_with_request(&request))
        .await?
        .dyn_into()?;
    let body = JsFuture::from(response.text()?).await?;
    Ok(Answer {
        status: response.status(),
        body: body.as_string().unwrap_or_default(),
        error: String::new(),
    })
}

fn text_of(error: &JsValue) -> String {
    let error = error.dyn_ref::<js_sys::Error>().map(|e| String::from(e.message()));
    error.unwrap_or_else(|| "the request failed".into())
}

struct Socket {
    socket: WebSocket,
    /// The browser calls these; they must live as long as the socket.
    _open: Closure<dyn FnMut()>,
    _message: Closure<dyn FnMut(MessageEvent)>,
    _close: Closure<dyn FnMut(CloseEvent)>,
}

thread_local! {
    // The scripts' side may move between threads, what belongs to the browser may not.
    static SOCKETS: RefCell<HashMap<u64, Socket>> = RefCell::default();
}

/// Dropping it closes the connection.
pub struct Outgoing(u64);

impl Drop for Outgoing {
    fn drop(&mut self) {
        let socket = SOCKETS.with_borrow_mut(|sockets| sockets.remove(&self.0));
        if let Some(Socket { socket, .. }) = socket {
            socket.set_onopen(None);
            socket.set_onmessage(None);
            socket.set_onclose(None);
            let _ = socket.close();
        }
    }
}

pub fn connect(url: &str, events: Sender<SocketEvent>) -> Outgoing {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let socket = match WebSocket::new(url) {
        Ok(socket) => socket,
        Err(error) => {
            let _ = events.send(SocketEvent::Closed(text_of(&error)));
            return Outgoing(id);
        }
    };
    let to = events.clone();
    let open = Closure::new(move || {
        let _ = to.send(SocketEvent::Open);
    });
    let to = events.clone();
    let message = Closure::new(move |event: MessageEvent| {
        if let Some(text) = event.data().as_string() {
            let _ = to.send(SocketEvent::Message(text));
        }
    });
    let close = Closure::new(move |event: CloseEvent| {
        let _ = events.send(SocketEvent::Closed(event.reason()));
    });
    socket.set_onopen(Some(open.as_ref().unchecked_ref()));
    socket.set_onmessage(Some(message.as_ref().unchecked_ref()));
    socket.set_onclose(Some(close.as_ref().unchecked_ref()));
    let socket = Socket {
        socket,
        _open: open,
        _message: message,
        _close: close,
    };
    SOCKETS.with_borrow_mut(|sockets| sockets.insert(id, socket));
    Outgoing(id)
}

pub fn send(outgoing: &Outgoing, text: String) -> bool {
    SOCKETS.with_borrow(|sockets| {
        sockets
            .get(&outgoing.0)
            .is_some_and(|socket| socket.socket.send_with_str(&text).is_ok())
    })
}

pub fn open_in_browser(url: &str) -> bool {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return false;
    }
    let window = web_sys::window();
    let opened = window.and_then(|w| w.open_with_url_and_target(url, "_blank").ok().flatten());
    opened.is_some()
}
