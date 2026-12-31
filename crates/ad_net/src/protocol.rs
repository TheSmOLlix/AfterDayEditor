//! Messages between computers and their compact binary form.

use ad_core::{EntityId, Vec3};
use ad_world::{ActorId, SharedValue};
use uuid::Uuid;

/// Computers with different versions refuse to play together.
pub const VERSION: u16 = 5;
/// Largest message that fits one packet of every transport (EOS allows 1170 bytes).
pub const MAX_PACKET: usize = 1100;

#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    /// First words of a computer that wants to join.
    Hello {
        version: u16,
        level: u64,
        name: String,
    },
    Welcome {
        slot: u8,
    },
    Refused {
        reason: Refusal,
    },
    /// Everyone who is playing: slot and name.
    Roster {
        players: Vec<(u8, String)>,
    },
    /// A player's own movement, sent to the host.
    Player {
        time: f64,
        state: PlayerState,
    },
    /// What the host sees, sent to everybody else.
    Snapshot {
        time: f64,
        players: Vec<(u8, PlayerState)>,
        actors: Vec<ActorState>,
    },
    /// The host moves a player somewhere else.
    Teleport {
        number: u16,
        position: Vec3,
        yaw: f32,
    },
    Sound {
        actor: ActorId,
        component: String,
        start: bool,
        fade: f32,
    },
    Hud {
        lines: Vec<String>,
    },
    /// The host starts the level for everybody.
    Start,
    /// The host starts the level over, or another one from this scene file. Empty is the level
    /// the room was opened with.
    Restart {
        level: String,
    },
    /// Values the host's scripts share. `None` takes one away.
    Shared {
        values: Vec<(String, Option<SharedValue>)>,
    },
    /// A piece of a player's voice.
    Voice {
        slot: u8,
        number: u16,
        data: Vec<u8>,
    },
    /// New values of a paint layer: runs of neighbouring cells.
    Paint {
        actor: ActorId,
        runs: Vec<(u16, u16, Vec<u8>)>,
    },
    /// Sent while there is nothing to say, so that nobody is taken for gone.
    Alive,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    Full,
    OtherVersion,
    OtherLevel,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlayerState {
    pub position: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    /// Brightness of the player's lights, in component order.
    pub lights: Vec<f32>,
    /// Number of the last teleport this player has carried out.
    pub teleport: u16,
    /// What the player holds down, see `ad_world::PLAYER_KEYS`.
    pub keys: u16,
    /// Loudness of the player's voice, 255 is shouting.
    pub voice: u8,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ActorState {
    pub actor: ActorId,
    pub position: Vec3,
    pub rotation_deg: Vec3,
    pub animation: Option<AnimationState>,
    /// Pitch of the actor's sounds, in component order.
    pub sound_pitch: Vec<f32>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AnimationState {
    pub clip: u8,
    pub looping: bool,
    pub speed: f32,
    pub time: f32,
}

impl Message {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        match self {
            Self::Hello {
                version,
                level,
                name,
            } => (0u8, (*version, *level, name.clone())).write(&mut out),
            Self::Welcome { slot } => (1u8, *slot).write(&mut out),
            Self::Refused { reason } => (2u8, *reason as u8).write(&mut out),
            Self::Roster { players } => (3u8, players.clone()).write(&mut out),
            Self::Player { time, state } => (4u8, (*time, state.clone())).write(&mut out),
            Self::Snapshot {
                time,
                players,
                actors,
            } => (5u8, (*time, players.clone(), actors.clone())).write(&mut out),
            Self::Teleport {
                number,
                position,
                yaw,
            } => (6u8, (*number, *position, *yaw)).write(&mut out),
            Self::Sound {
                actor,
                component,
                start,
                fade,
            } => (7u8, ((*actor, component.clone()), *start, *fade)).write(&mut out),
            Self::Hud { lines } => (8u8, lines.clone()).write(&mut out),
            Self::Start => out.push(9),
            Self::Alive => out.push(10),
            Self::Restart { level } => (11u8, level.clone()).write(&mut out),
            Self::Shared { values } => (12u8, values.clone()).write(&mut out),
            Self::Voice { slot, number, data } => {
                (14u8, (*slot, *number, data.clone())).write(&mut out)
            }
            Self::Paint { actor, runs } => (13u8, (*actor, runs.clone())).write(&mut out),
        }
        out
    }

    /// Returns `None` for anything that is not a well-formed message.
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let mut input = bytes;
        let from = &mut input;
        let message = match u8::read(from)? {
            0 => {
                let (version, level, name) = Wire::read(from)?;
                Self::Hello {
                    version,
                    level,
                    name,
                }
            }
            1 => Self::Welcome {
                slot: Wire::read(from)?,
            },
            2 => Self::Refused {
                reason: match u8::read(from)? {
                    0 => Refusal::Full,
                    1 => Refusal::OtherVersion,
                    2 => Refusal::OtherLevel,
                    _ => return None,
                },
            },
            3 => Self::Roster {
                players: Wire::read(from)?,
            },
            4 => {
                let (time, state) = Wire::read(from)?;
                Self::Player { time, state }
            }
            5 => {
                let (time, players, actors) = Wire::read(from)?;
                Self::Snapshot {
                    time,
                    players,
                    actors,
                }
            }
            6 => {
                let (number, position, yaw) = Wire::read(from)?;
                Self::Teleport {
                    number,
                    position,
                    yaw,
                }
            }
            7 => {
                let ((actor, component), start, fade) = Wire::read(from)?;
                Self::Sound {
                    actor,
                    component,
                    start,
                    fade,
                }
            }
            8 => Self::Hud {
                lines: Wire::read(from)?,
            },
            9 => Self::Start,
            10 => Self::Alive,
            11 => Self::Restart {
                level: Wire::read(from)?,
            },
            12 => Self::Shared {
                values: Wire::read(from)?,
            },
            13 => {
                let (actor, runs) = Wire::read(from)?;
                Self::Paint { actor, runs }
            }
            14 => {
                let (slot, number, data) = Wire::read(from)?;
                Self::Voice { slot, number, data }
            }
            _ => return None,
        };
        input.is_empty().then_some(message)
    }
}

/// Something with a binary form. Reading never panics, whatever the other side sends.
trait Wire: Sized {
    fn write(&self, out: &mut Vec<u8>);
    fn read(from: &mut &[u8]) -> Option<Self>;
}

fn take<'a>(from: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
    let (head, tail) = from.split_at_checked(n)?;
    *from = tail;
    Some(head)
}

macro_rules! wire_number {
    ($($t:ty),*) => {$(
        impl Wire for $t {
            fn write(&self, out: &mut Vec<u8>) {
                out.extend_from_slice(&self.to_le_bytes());
            }
            fn read(from: &mut &[u8]) -> Option<Self> {
                let bytes = take(from, std::mem::size_of::<$t>())?;
                Some(<$t>::from_le_bytes(bytes.try_into().ok()?))
            }
        }
    )*};
}
wire_number!(u8, u16, u64);

macro_rules! wire_float {
    ($($t:ty),*) => {$(
        impl Wire for $t {
            fn write(&self, out: &mut Vec<u8>) {
                out.extend_from_slice(&self.to_le_bytes());
            }
            fn read(from: &mut &[u8]) -> Option<Self> {
                let bytes = take(from, std::mem::size_of::<$t>())?;
                let value = <$t>::from_le_bytes(bytes.try_into().ok()?);
                value.is_finite().then_some(value)
            }
        }
    )*};
}
wire_float!(f32, f64);

macro_rules! wire_tuple {
    ($($name:ident $index:tt),*) => {
        impl<$($name: Wire),*> Wire for ($($name,)*) {
            fn write(&self, out: &mut Vec<u8>) {
                $(self.$index.write(out);)*
            }
            fn read(from: &mut &[u8]) -> Option<Self> {
                Some(($($name::read(from)?,)*))
            }
        }
    };
}
wire_tuple!(A 0, B 1);
wire_tuple!(A 0, B 1, C 2);

macro_rules! wire_struct {
    ($name:ident { $($field:ident),* }) => {
        impl Wire for $name {
            fn write(&self, out: &mut Vec<u8>) {
                $(self.$field.write(out);)*
            }
            fn read(from: &mut &[u8]) -> Option<Self> {
                Some(Self { $($field: Wire::read(from)?),* })
            }
        }
    };
}
wire_struct!(PlayerState { position, yaw, pitch, lights, teleport, keys, voice });

impl Wire for SharedValue {
    fn write(&self, out: &mut Vec<u8>) {
        match self {
            Self::Number(number) => (0u8, *number).write(out),
            Self::Text(text) => (1u8, text.clone()).write(out),
            Self::Flag(flag) => (2u8, *flag).write(out),
        }
    }
    fn read(from: &mut &[u8]) -> Option<Self> {
        Some(match u8::read(from)? {
            0 => Self::Number(Wire::read(from)?),
            1 => Self::Text(Wire::read(from)?),
            2 => Self::Flag(Wire::read(from)?),
            _ => return None,
        })
    }
}

wire_struct!(ActorState { actor, position, rotation_deg, animation, sound_pitch });
wire_struct!(AnimationState { clip, looping, speed, time });

impl Wire for bool {
    fn write(&self, out: &mut Vec<u8>) {
        out.push(u8::from(*self));
    }
    fn read(from: &mut &[u8]) -> Option<Self> {
        Some(u8::read(from)? != 0)
    }
}

impl Wire for String {
    fn write(&self, out: &mut Vec<u8>) {
        let mut end = self.len().min(255);
        while !self.is_char_boundary(end) {
            end -= 1;
        }
        out.push(end as u8);
        out.extend_from_slice(&self.as_bytes()[..end]);
    }
    fn read(from: &mut &[u8]) -> Option<Self> {
        let length = usize::from(u8::read(from)?);
        String::from_utf8(take(from, length)?.to_vec()).ok()
    }
}

impl<T: Wire> Wire for Vec<T> {
    fn write(&self, out: &mut Vec<u8>) {
        let count = self.len().min(255);
        out.push(count as u8);
        for item in &self[..count] {
            item.write(out);
        }
    }
    fn read(from: &mut &[u8]) -> Option<Self> {
        let count = u8::read(from)?;
        (0..count).map(|_| T::read(from)).collect()
    }
}

impl<T: Wire> Wire for Option<T> {
    fn write(&self, out: &mut Vec<u8>) {
        self.is_some().write(out);
        if let Some(value) = self {
            value.write(out);
        }
    }
    fn read(from: &mut &[u8]) -> Option<Self> {
        Some(if bool::read(from)? {
            Some(T::read(from)?)
        } else {
            None
        })
    }
}

impl Wire for Vec3 {
    fn write(&self, out: &mut Vec<u8>) {
        (self.x, self.y, self.z).write(out);
    }
    fn read(from: &mut &[u8]) -> Option<Self> {
        let (x, y, z) = Wire::read(from)?;
        Some(Vec3::new(x, y, z))
    }
}

impl Wire for ActorId {
    fn write(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(self.0.as_bytes());
    }
    fn read(from: &mut &[u8]) -> Option<Self> {
        Some(EntityId(Uuid::from_slice(take(from, 16)?).ok()?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn samples() -> Vec<Message> {
        let state = PlayerState {
            position: Vec3::new(1.5, 0.52, -7.25),
            yaw: 270.5,
            pitch: -12.0,
            lights: vec![5.0, 3.0],
            teleport: 3,
            keys: 0b1010_0000_0001,
            voice: 200,
        };
        vec![
            Message::Hello {
                version: VERSION,
                level: u64::MAX - 5,
                name: "Zażółć gęślą".into(),
            },
            Message::Welcome { slot: 2 },
            Message::Refused {
                reason: Refusal::OtherLevel,
            },
            Message::Roster {
                players: vec![(0, "Ania".into()), (3, String::new())],
            },
            Message::Player {
                time: 12.25,
                state: state.clone(),
            },
            Message::Snapshot {
                time: 99.5,
                players: vec![(0, state.clone()), (1, state)],
                actors: vec![ActorState {
                    actor: EntityId::new(),
                    position: Vec3::ONE,
                    rotation_deg: Vec3::new(0.0, 90.0, 0.0),
                    animation: Some(AnimationState {
                        clip: 4,
                        looping: true,
                        speed: 1.25,
                        time: 0.75,
                    }),
                    sound_pitch: vec![1.0; 8],
                }],
            },
            Message::Teleport {
                number: 7,
                position: Vec3::ZERO,
                yaw: 45.0,
            },
            Message::Sound {
                actor: EntityId::new(),
                component: "alarm".into(),
                start: true,
                fade: 0.25,
            },
            Message::Hud {
                lines: vec!["UCIEKAJ!".into()],
            },
            Message::Start,
            Message::Alive,
            Message::Restart {
                level: "Scenes/Shop.adworld.json".into(),
            },
            Message::Shared {
                values: vec![
                    ("woda_2".into(), Some(SharedValue::Number(0.75))),
                    ("mop_1".into(), Some(SharedValue::Text("Ola".into()))),
                    ("koniec".into(), Some(SharedValue::Flag(true))),
                    ("nic".into(), None),
                ],
            },
            Message::Voice {
                slot: 2,
                number: 65535,
                data: vec![1, 2, 3, 250],
            },
            Message::Paint {
                actor: EntityId::new(),
                runs: vec![(7, 0, vec![0, 5, 255]), (65535, 1, vec![9])],
            },
        ]
    }

    #[test]
    fn messages_survive_the_trip() {
        for message in samples() {
            assert_eq!(Message::decode(&message.encode()), Some(message));
        }
    }

    #[test]
    fn damaged_messages_are_rejected_without_panic() {
        for message in samples() {
            let bytes = message.encode();
            for cut in 0..bytes.len() {
                assert_eq!(Message::decode(&bytes[..cut]), None);
            }
            for i in 0..bytes.len() {
                let mut noise = bytes.clone();
                noise[i] ^= 0xFF;
                let _ = Message::decode(&noise);
            }
        }
        let far_away = Message::Teleport {
            number: 1,
            position: Vec3::new(f32::NAN, 0.0, 0.0),
            yaw: 0.0,
        };
        assert_eq!(Message::decode(&far_away.encode()), None);
    }

    #[test]
    fn long_text_is_cut_at_a_letter() {
        let message = Message::Hud {
            lines: vec!["ż".repeat(300)],
        };
        let Some(Message::Hud { lines }) = Message::decode(&message.encode()) else {
            panic!("not readable");
        };
        assert_eq!(lines[0], "ż".repeat(127));
    }
}
