//! A pretend network inside one program, with delay and loss, for tests.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use crate::transport::{Delivery, PeerId, Transport, TransportEvent, HOST};

struct Wires {
    now: f64,
    delay: f64,
    /// Every n-th fast packet is lost.
    lose_every: u32,
    sent: u32,
    next_peer: PeerId,
    /// Queue of every computer: arrival time and what arrives. The host has key `HOST`.
    queues: HashMap<PeerId, Vec<(f64, TransportEvent)>>,
}

#[derive(Clone)]
pub struct MemoryNetwork(Rc<RefCell<Wires>>);

impl MemoryNetwork {
    pub fn new(delay: f64, lose_every: u32) -> Self {
        Self(Rc::new(RefCell::new(Wires {
            now: 0.0,
            delay,
            lose_every,
            sent: 0,
            next_peer: HOST + 1,
            queues: HashMap::from([(HOST, Vec::new())]),
        })))
    }

    pub fn advance(&self, dt: f64) {
        self.0.borrow_mut().now += dt;
    }

    pub fn host(&self) -> MemoryTransport {
        MemoryTransport {
            network: self.clone(),
            me: HOST,
        }
    }

    pub fn join(&self) -> MemoryTransport {
        let mut wires = self.0.borrow_mut();
        let me = wires.next_peer;
        wires.next_peer += 1;
        wires.queues.insert(me, Vec::new());
        wires.deliver(HOST, TransportEvent::Joined(me));
        wires.deliver(me, TransportEvent::Joined(HOST));
        drop(wires);
        MemoryTransport {
            network: self.clone(),
            me,
        }
    }
}

impl Wires {
    fn deliver(&mut self, to: PeerId, event: TransportEvent) {
        let arrival = self.now + self.delay;
        if let Some(queue) = self.queues.get_mut(&to) {
            queue.push((arrival, event));
        }
    }
}

pub struct MemoryTransport {
    network: MemoryNetwork,
    me: PeerId,
}

impl Transport for MemoryTransport {
    fn poll(&mut self) -> Vec<TransportEvent> {
        let mut wires = self.network.0.borrow_mut();
        let now = wires.now;
        let Some(queue) = wires.queues.get_mut(&self.me) else {
            return Vec::new();
        };
        let arrived = queue.partition_point(|(time, _)| *time <= now);
        queue.drain(..arrived).map(|(_, event)| event).collect()
    }

    fn send(&mut self, to: PeerId, data: &[u8], delivery: Delivery) {
        let mut wires = self.network.0.borrow_mut();
        if delivery == Delivery::Fast {
            wires.sent += 1;
            if wires.lose_every > 0 && wires.sent % wires.lose_every == 0 {
                return;
            }
        }
        wires.deliver(to, TransportEvent::Received(self.me, data.to_vec()));
    }

    fn disconnect(&mut self, peer: PeerId) {
        self.network
            .0
            .borrow_mut()
            .deliver(peer, TransportEvent::Left(self.me));
    }

    fn room_code(&self) -> Option<String> {
        Some("TEST".into())
    }
}

impl Drop for MemoryTransport {
    fn drop(&mut self) {
        let mut wires = self.network.0.borrow_mut();
        wires.queues.remove(&self.me);
        let others: Vec<PeerId> = if self.me == HOST {
            wires.queues.keys().copied().collect()
        } else {
            vec![HOST]
        };
        for peer in others {
            wires.deliver(peer, TransportEvent::Left(self.me));
        }
    }
}
