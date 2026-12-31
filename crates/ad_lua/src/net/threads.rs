//! Talks to servers. Every request and every socket has a thread.

use std::net::{TcpStream, ToSocketAddrs};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::time::{Duration, Instant};

use tungstenite::{Message, WebSocket};

use super::{Answer, SocketEvent};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a socket waits for news before it looks for something to send.
const READ_TIMEOUT: Duration = Duration::from_millis(10);
/// So often a socket asks whether the other side is still there.
const ASK_EVERY: Duration = Duration::from_secs(10);
/// Without any news for so long the connection is gone: a phone that goes from one network to
/// another is told nothing.
const GONE_AFTER: Duration = Duration::from_secs(35);
/// The largest answer to a web request that is accepted.
const LARGEST_ANSWER: u64 = 8 * 1024 * 1024;

pub type Worker = std::thread::JoinHandle<()>;
/// Dropping it closes the connection.
pub type Outgoing = Sender<String>;

pub fn perform(
    method: String,
    url: String,
    headers: Vec<(String, String)>,
    body: Option<String>,
    answer: Sender<Answer>,
) -> Worker {
    std::thread::spawn(move || {
        let _ = answer.send(ask(&method, &url, &headers, body));
    })
}

pub fn connect(url: &str, events: Sender<SocketEvent>) -> Outgoing {
    let (outgoing, to_send) = channel::<String>();
    let url = url.to_string();
    std::thread::spawn(move || {
        let reason = match open(&url) {
            Ok(socket) => {
                let _ = events.send(SocketEvent::Open);
                talk(socket, &to_send, &events, (ASK_EVERY, GONE_AFTER))
            }
            Err(error) => error,
        };
        let _ = events.send(SocketEvent::Closed(reason));
    });
    outgoing
}

pub fn send(outgoing: &Outgoing, text: String) -> bool {
    outgoing.send(text).is_ok()
}

fn ask(method: &str, url: &str, headers: &[(String, String)], body: Option<String>) -> Answer {
    let failed = |error: String| Answer {
        error,
        ..Default::default()
    };
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(CONNECT_TIMEOUT))
        .http_status_as_error(false)
        .build()
        .into();
    let mut request = ureq::http::Request::builder().method(method).uri(url);
    for (name, value) in headers {
        request = request.header(name, value);
    }
    let sent = match body {
        Some(body) => match request.body(body) {
            Ok(request) => agent.run(request),
            Err(error) => return failed(error.to_string()),
        },
        None => match request.body(()) {
            Ok(request) => agent.run(request),
            Err(error) => return failed(error.to_string()),
        },
    };
    match sent {
        Ok(mut response) => {
            let status = response.status().as_u16();
            match response
                .body_mut()
                .with_config()
                .limit(LARGEST_ANSWER)
                .read_to_string()
            {
                Ok(body) => Answer {
                    status,
                    body,
                    error: String::new(),
                },
                Err(error) => failed(error.to_string()),
            }
        }
        Err(error) => failed(error.to_string()),
    }
}

type Stream = tungstenite::stream::MaybeTlsStream<TcpStream>;

fn open(url: &str) -> Result<WebSocket<Stream>, String> {
    let uri: ureq::http::Uri = url.parse().map_err(|_| "bad address".to_string())?;
    let host = uri.host().ok_or("bad address")?;
    let port = uri
        .port_u16()
        .unwrap_or(if uri.scheme_str() == Some("wss") { 443 } else { 80 });
    let mut last = "the server was not found".to_string();
    let mut tcp = None;
    for address in (host, port).to_socket_addrs().map_err(|e| e.to_string())? {
        match TcpStream::connect_timeout(&address, CONNECT_TIMEOUT) {
            Ok(stream) => {
                tcp = Some(stream);
                break;
            }
            Err(error) => last = error.to_string(),
        }
    }
    let tcp = tcp.ok_or(last)?;
    tcp.set_nodelay(true).map_err(|e| e.to_string())?;
    tcp.set_read_timeout(Some(CONNECT_TIMEOUT))
        .map_err(|e| e.to_string())?;
    let (socket, _) = tungstenite::client_tls(url, tcp).map_err(|e| e.to_string())?;
    let tcp = match socket.get_ref() {
        Stream::Plain(tcp) => tcp,
        Stream::Rustls(tls) => &tls.sock,
        _ => return Err("unknown kind of connection".into()),
    };
    tcp.set_read_timeout(Some(READ_TIMEOUT))
        .map_err(|e| e.to_string())?;
    Ok(socket)
}

/// Runs a socket until either side closes it. Returns why.
fn talk(
    mut socket: WebSocket<Stream>,
    to_send: &Receiver<String>,
    events: &Sender<SocketEvent>,
    (ask_every, gone_after): (Duration, Duration),
) -> String {
    let (mut heard, mut asked) = (Instant::now(), Instant::now());
    loop {
        loop {
            match to_send.try_recv() {
                Ok(text) => {
                    if let Err(error) = socket.send(Message::text(text)) {
                        return error.to_string();
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    let _ = socket.close(None);
                    let _ = socket.flush();
                    return "Client disconnect".into();
                }
            }
        }
        if heard.elapsed() > gone_after {
            return "the server does not answer".into();
        }
        // Every server has to answer that, whatever else it says.
        if asked.elapsed() > ask_every {
            asked = Instant::now();
            if let Err(error) = socket.send(Message::Ping(Default::default())) {
                return error.to_string();
            }
        }
        let news = socket.read();
        if news.is_ok() {
            heard = Instant::now();
        }
        match news {
            Ok(Message::Text(text)) => {
                if events
                    .send(SocketEvent::Message(text.as_str().to_string()))
                    .is_err()
                {
                    let _ = socket.close(None);
                    let _ = socket.flush();
                    return String::new();
                }
            }
            Ok(Message::Close(frame)) => {
                let _ = socket.flush();
                return frame.map_or(String::new(), |f| f.reason.as_str().to_string());
            }
            Ok(_) => {}
            Err(tungstenite::Error::Io(error))
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            Err(error) => return error.to_string(),
        }
    }
}

pub fn open_in_browser(url: &str) -> bool {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return false;
    }
    // A phone has no program to start: it is asked to show the page.
    #[cfg(target_os = "android")]
    return webbrowser::open(url).is_ok();
    #[cfg(not(target_os = "android"))]
    let mut command = if cfg!(target_os = "windows") {
        let mut command = std::process::Command::new("rundll32");
        command.arg("url.dll,FileProtocolHandler");
        command
    } else if cfg!(target_os = "macos") {
        std::process::Command::new("open")
    } else {
        std::process::Command::new("xdg-open")
    };
    #[cfg(not(target_os = "android"))]
    return command.arg(url).spawn().is_ok();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How long a socket stays open with a server that answers or, as after a change of the
    /// network, is not there any more.
    fn talk_with(answers: bool) -> (Duration, String) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("ws://{}/", listener.local_addr().unwrap());
        let until = Instant::now() + Duration::from_millis(900);
        let server = std::thread::spawn(move || {
            let mut socket = tungstenite::accept(listener.accept().unwrap().0).unwrap();
            let wait = Some(Duration::from_millis(5));
            socket.get_ref().set_read_timeout(wait).unwrap();
            while Instant::now() < until {
                if answers {
                    let _ = socket.read();
                } else {
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
        });
        let (_keep, to_send) = channel();
        let (events, _news) = channel();
        let pace = (Duration::from_millis(50), Duration::from_millis(300));
        let (start, socket) = (Instant::now(), open(&url).unwrap());
        let reason = talk(socket, &to_send, &events, pace);
        let time = start.elapsed();
        server.join().unwrap();
        (time, reason)
    }

    #[test]
    fn a_lost_connection_is_noticed_and_a_quiet_one_is_kept() {
        let (time, reason) = talk_with(false);
        assert!(time < Duration::from_millis(700), "{time:?}");
        assert_eq!(reason, "the server does not answer");
        assert!(talk_with(true).0 > Duration::from_millis(800));
    }
}
