//! On-screen text written by gameplay scripts.

use crate::actor::ActorId;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Audience {
    Everyone,
    /// Only the person playing this actor.
    Player(ActorId),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HudLine {
    pub text: String,
    pub audience: Audience,
}

impl HudLine {
    pub fn is_for(&self, player: ActorId) -> bool {
        match self.audience {
            Audience::Everyone => true,
            Audience::Player(id) => id == player,
        }
    }
}
