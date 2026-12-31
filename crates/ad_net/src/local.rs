//! Rooms on this computer, for trying out a game in several windows without the internet.

use std::collections::HashMap;
use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::time::Duration;

use crate::transport::{Delivery, PeerId, Transport, TransportEvent, HOST};

const PORT: u16 = 47_801;
/// Code of the only room on this computer.
pub const LOCAL_CODE: &str = "LOCAL";

struct Line {
    stream: TcpStream,
    incoming: Vec<u8>,
    outgoing: Vec<u8>,
}

impl Line {
    fn new(stream: TcpStream) -> std::io::Result<Self> {
        stream.set_nodelay(true)?;
        stream.set_nonblocking(true)?;
        Ok(Self {
            stream,
            incoming: Vec::new(),
            outgoing: Vec::new(),
        })
    }

    fn queue(&mut self, data: &[u8]) {
        if let Ok(length) = u16::try_from(data.len()) {
            self.outgoing.extend_from_slice(&length.to_le_bytes());
            self.outgoing.extend_from_slice(data);
        }
    }

    /// Exchanges what is waiting. Returns the received messages, or an error if the line is dead.
    fn work(&mut self) -> std::io::Result<Vec<Vec<u8>>> {
        while !self.outgoing.is_empty() {
            match self.stream.write(&self.outgoing) {
                Ok(0) => return Err(ErrorKind::ConnectionAborted.into()),
                Ok(n) => drop(self.outgoing.drain(..n)),
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(e) => return Err(e),
            }
        }
        let mut chunk = [0u8; 16 * 1024];
        let mut closed = false;
        loop {
            match self.stream.read(&mut chunk) {
                Ok(0) => {
                    closed = true;
                    break;
                }
                Ok(n) => self.incoming.extend_from_slice(&chunk[..n]),
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(e) => return Err(e),
            }
        }
        let mut messages = Vec::new();
        while let Some(header) = self.incoming.first_chunk::<2>() {
            let end = 2 + usize::from(u16::from_le_bytes(*header));
            if self.incoming.len() < end {
                break;
            }
            messages.push(self.incoming[2..end].to_vec());
            self.incoming.drain(..end);
        }
        if closed && messages.is_empty() {
            return Err(ErrorKind::ConnectionAborted.into());
        }
        Ok(messages)
    }
}

pub struct LocalTransport {
    listener: Option<TcpListener>,
    lines: HashMap<PeerId, Line>,
    next_peer: PeerId,
    waiting: Vec<TransportEvent>,
}

impl LocalTransport {
    pub fn host() -> std::io::Result<Self> {
        Self::host_on(PORT)
    }

    pub fn join() -> std::io::Result<Self> {
        Self::join_on(PORT)
    }

    fn host_on(port: u16) -> std::io::Result<Self> {
        // Only this computer can connect, so the firewall has nothing to ask about.
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
        listener.set_nonblocking(true)?;
        Ok(Self {
            listener: Some(listener),
            lines: HashMap::new(),
            next_peer: HOST + 1,
            waiting: Vec::new(),
        })
    }

    fn join_on(port: u16) -> std::io::Result<Self> {
        let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        let stream = TcpStream::connect_timeout(&address, Duration::from_millis(500))?;
        Ok(Self {
            listener: None,
            lines: HashMap::from([(HOST, Line::new(stream)?)]),
            next_peer: 0,
            waiting: vec![TransportEvent::Joined(HOST)],
        })
    }
}

impl Transport for LocalTransport {
    fn poll(&mut self) -> Vec<TransportEvent> {
        let mut events = std::mem::take(&mut self.waiting);
        while let Some((stream, _)) = self.listener.as_ref().and_then(|l| l.accept().ok()) {
            if let Ok(line) = Line::new(stream) {
                self.lines.insert(self.next_peer, line);
                events.push(TransportEvent::Joined(self.next_peer));
                self.next_peer += 1;
            }
        }
        self.lines.retain(|peer, line| match line.work() {
            Ok(messages) => {
                events.extend(
                    messages
                        .into_iter()
                        .map(|m| TransportEvent::Received(*peer, m)),
                );
                true
            }
            Err(_) => {
                events.push(TransportEvent::Left(*peer));
                false
            }
        });
        events
    }

    fn send(&mut self, to: PeerId, data: &[u8], _delivery: Delivery) {
        if let Some(line) = self.lines.get_mut(&to) {
            line.queue(data);
        }
    }

    fn disconnect(&mut self, peer: PeerId) {
        if let Some(mut line) = self.lines.remove(&peer) {
            let _ = line.work();
        }
    }

    fn room_code(&self) -> Option<String> {
        Some(LOCAL_CODE.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wait_for(transport: &mut LocalTransport, wanted: &TransportEvent) {
        for _ in 0..500 {
            if transport.poll().contains(wanted) {
                return;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        panic!("{wanted:?} never came");
    }

    #[test]
    fn messages_cross_and_leaving_is_noticed() {
        const TEST_PORT: u16 = 47_899;
        assert!(LocalTransport::join_on(TEST_PORT).is_err(), "nobody hosts");
        let mut host = LocalTransport::host_on(TEST_PORT).unwrap();
        let mut guest = LocalTransport::join_on(TEST_PORT).unwrap();
        wait_for(&mut guest, &TransportEvent::Joined(HOST));
        wait_for(&mut host, &TransportEvent::Joined(1));

        guest.send(HOST, b"hej", Delivery::Reliable);
        guest.send(HOST, &[7; 1000], Delivery::Fast);
        guest.poll();
        wait_for(&mut host, &TransportEvent::Received(1, vec![7; 1000]));
        host.send(1, b"no hej", Delivery::Reliable);
        host.poll();
        wait_for(&mut guest, &TransportEvent::Received(HOST, b"no hej".to_vec()));

        drop(guest);
        wait_for(&mut host, &TransportEvent::Left(1));
    }
}
