//! Ways to carry messages between computers.

/// Another computer in the room. For everyone but the host, [`HOST`] is the only one.
pub type PeerId = u32;
pub const HOST: PeerId = 0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Delivery {
    /// Sent once. May get lost or arrive late: for things that are repeated anyway.
    Fast,
    /// Arrives, and in order.
    Reliable,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TransportEvent {
    Joined(PeerId),
    Left(PeerId),
    Received(PeerId, Vec<u8>),
    /// The room cannot be used, now or any more.
    Failed(Failure),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    NoSuchRoom,
    RoomFull,
    /// The room was opened by the same player. The service cannot connect a player with himself.
    SameComputer,
    /// The network or the service does not work. The text is for the log.
    Unreachable(String),
}

pub trait Transport {
    /// Does the network's work and returns what happened. Call once per frame.
    fn poll(&mut self) -> Vec<TransportEvent>;
    fn send(&mut self, to: PeerId, data: &[u8], delivery: Delivery);
    fn disconnect(&mut self, peer: PeerId);
    /// What friends type to join, once the room is open.
    fn room_code(&self) -> Option<String>;
    /// The room's name at the online service, for developers. `None` for rooms without one.
    fn room_id(&self) -> Option<String> {
        None
    }
}

/// Letters and digits that cannot be mistaken for one another.
const CODE_LETTERS: &[u8] = b"ABCDEFGHJKMNPQRSTUVWXYZ23456789";
pub const CODE_LENGTH: usize = 5;

pub(crate) fn new_room_code() -> String {
    // The first bytes of a random UUID are all random.
    uuid::Uuid::new_v4().as_bytes()[..CODE_LENGTH]
        .iter()
        .map(|byte| char::from(CODE_LETTERS[usize::from(*byte) % CODE_LETTERS.len()]))
        .collect()
}
