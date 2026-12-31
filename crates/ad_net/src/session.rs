//! A running game between computers: who is in it, and what has to be told to whom.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

use ad_core::Vec3;
use ad_world::{
    Actor, ActorId, AudioSourceComponent, ComponentKind, HudLine, PaintLayerComponent,
    RigidBodyMode, SharedValue, World,
};

use crate::protocol::{ActorState, AnimationState, Message, PlayerState, Refusal, VERSION};
use crate::transport::{Delivery, Failure, PeerId, Transport, TransportEvent, HOST};

const SEND_INTERVAL: f64 = 1.0 / 30.0;
/// The others are shown this far in the past, so that late packets do not make them stutter.
const PLAYBACK_DELAY: f64 = 0.1;
/// A computer that is silent for this long is gone.
const TIMEOUT: f64 = 8.0;
/// Finding the host and the first answer may take longer.
const JOIN_TIMEOUT: f64 = 30.0;
/// How often computers say that they are still there while the level has not started.
const ALIVE_INTERVAL: f64 = 1.0;
/// A key counts as held for this long after it is let go. A quick tap would otherwise be in a
/// single packet, or in none, and get lost.
const TAP: f64 = 0.1;
/// Longer jumps are shown as jumps instead of a very fast walk.
const SNAP_DISTANCE: f32 = 3.0;
const ANIMATION_FADE: f32 = 0.2;
/// Actors per snapshot packet, so that it stays below `protocol::MAX_PACKET`.
const ACTORS_PER_PACKET: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Joining,
    /// In the room; the host has not started the level yet.
    Waiting,
    Playing,
    Ended(End),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum End {
    Refused(Refusal),
    HostLeft,
    Failed(Failure),
}

pub struct Session {
    transport: Box<dyn Transport>,
    status: Status,
    is_host: bool,
    level: u64,
    now: f64,
    started: Option<f64>,
    next_send: f64,
    name: String,
    /// The player slot of this computer.
    slot: usize,
    /// Everybody who is playing, this computer included.
    roster: BTreeMap<usize, String>,
    roster_changed: bool,
    players: HashMap<usize, RemotePlayer>,

    // Host only
    guests: HashMap<PeerId, Guest>,

    // Guests only
    host_clock: Clock,
    host_heard: f64,
    actors: HashMap<ActorId, RemoteActor>,
    teleport: u16,
    /// Keys held on this computer during the last moments.
    keys: VecDeque<(f64, u16)>,
    hud: Vec<String>,
    /// The level the host has started and this computer has not loaded yet.
    restarted: Option<String>,
    /// The scene file being played. Empty is the level the room was opened with.
    scene: String,
    /// Pieces of voices that arrived: slot, number and data.
    voices: Vec<(usize, u16, Vec<u8>)>,
    held: Vec<TransportEvent>,
}

struct Guest {
    slot: usize,
    clock: Clock,
    heard: f64,
    hud: Vec<String>,
    /// What this guest already knows.
    shared: BTreeMap<String, SharedValue>,
    painted: HashSet<ActorId>,
}

#[derive(Default)]
struct RemotePlayer {
    track: Track<PlayerState>,
    latest: Option<PlayerState>,
    /// Where this computer last put the actor. If a script moves it, that is a teleport.
    shown_at: Option<Vec3>,
    teleport: u16,
}

#[derive(Default)]
struct RemoteActor {
    track: Track<ActorState>,
    animated: bool,
}

impl Session {
    /// Opens a room. `world` is the level as it is at the start of the game.
    pub fn host(transport: Box<dyn Transport>, world: &World, name: &str) -> Self {
        let mut session = Self::new(transport, world, name, true);
        session.status = Status::Waiting;
        session.roster.insert(0, session.name.clone());
        session
    }

    /// Starts the level for everybody in the room. Only the host can do that.
    pub fn start(&mut self) {
        if self.is_host && self.status == Status::Waiting {
            self.play();
            self.tell_everyone(&Message::Start, Delivery::Reliable);
        }
    }

    fn play(&mut self) {
        log::info!("The level starts with {} player(s)", self.roster.len());
        self.status = Status::Playing;
        self.roster_changed = true;
        self.next_send = self.now;
    }

    /// Enters somebody else's room.
    pub fn join(transport: Box<dyn Transport>, world: &World, name: &str) -> Self {
        Self::new(transport, world, name, false)
    }

    fn new(transport: Box<dyn Transport>, world: &World, name: &str, is_host: bool) -> Self {
        Self {
            transport,
            status: Status::Joining,
            is_host,
            level: fingerprint(world),
            now: 0.0,
            started: None,
            next_send: 0.0,
            name: name.chars().take(24).collect(),
            slot: 0,
            roster: BTreeMap::new(),
            roster_changed: false,
            players: HashMap::new(),
            guests: HashMap::new(),
            host_clock: Clock::default(),
            host_heard: 0.0,
            actors: HashMap::new(),
            teleport: 0,
            keys: VecDeque::new(),
            hud: Vec::new(),
            restarted: None,
            scene: String::new(),
            voices: Vec::new(),
            held: Vec::new(),
        }
    }

    pub fn status(&self) -> &Status {
        &self.status
    }

    pub fn is_host(&self) -> bool {
        self.is_host
    }

    pub fn room_code(&self) -> Option<String> {
        self.transport.room_code()
    }

    /// See [`Transport::room_id`].
    pub fn room_id(&self) -> Option<String> {
        self.transport.room_id()
    }

    /// Slot and name of everybody who is playing.
    pub fn players(&self) -> impl Iterator<Item = (usize, &str)> {
        self.roster.iter().map(|(slot, name)| (*slot, name.as_str()))
    }

    pub fn local_slot(&self) -> usize {
        self.slot
    }

    /// Given once after the host started a level: the caller loads this scene file, or the level
    /// the room was opened with if it is empty.
    pub fn take_restart(&mut self) -> Option<String> {
        self.restarted.take()
    }

    /// Tells everybody which level starts now, as in [`Self::take_restart`]. The host's own is
    /// loaded by the caller.
    pub fn restart(&mut self, level: &str) {
        if self.is_host && self.status == Status::Playing {
            log::info!("The level starts over {level}");
            self.scene = level.to_string();
            let level = level.to_string();
            self.tell_everyone(&Message::Restart { level }, Delivery::Reliable);
            self.start_over();
        }
    }

    /// Sends a piece of our voice to everybody. Lost pieces are not sent again.
    pub fn say(&mut self, number: u16, data: Vec<u8>) {
        // Longer pieces would not fit into the message.
        if self.status != Status::Playing || data.len() > 255 {
            return;
        }
        let message = Message::Voice {
            slot: self.slot as u8,
            number,
            data,
        };
        if self.is_host {
            self.tell_everyone(&message, Delivery::Fast);
        } else {
            self.transport.send(HOST, &message.encode(), Delivery::Fast);
        }
    }

    /// The pieces of the others' voices since the last call: slot, number and data.
    pub fn take_voices(&mut self) -> Vec<(usize, u16, Vec<u8>)> {
        std::mem::take(&mut self.voices)
    }

    /// Forgets what the others and the level were doing.
    fn start_over(&mut self) {
        for player in self.players.values_mut() {
            player.track.clear();
            player.latest = None;
            player.shown_at = None;
        }
        for guest in self.guests.values_mut() {
            guest.hud.clear();
            guest.shared.clear();
            guest.painted.clear();
        }
        self.actors.clear();
        self.hud.clear();
        self.roster_changed = true;
    }

    /// Text the host's scripts wrote for the player on this computer.
    pub fn hud(&self) -> &[String] {
        &self.hud
    }

    /// Call before the world is simulated. `now` is a clock in seconds that never jumps back.
    pub fn before_step(&mut self, world: &mut World, now: f64) {
        self.now = now;
        self.started.get_or_insert(now);
        let mut events = std::mem::take(&mut self.held);
        events.extend(self.transport.poll());
        for event in events {
            if self.restarted.is_some() {
                // Meant for the level that is about to be loaded.
                self.held.push(event);
            } else {
                self.handle(event, world);
            }
        }
        self.drop_silent();
        if self.status == Status::Waiting {
            self.say_alive();
        }
        if self.status != Status::Playing {
            return;
        }

        if self.roster_changed {
            self.seat(world);
        }
        self.show_players(world);
        self.show_actors(world);
    }

    /// Puts everybody into their seats of the level. Call it after loading the level again.
    pub fn seat(&mut self, world: &mut World) {
        self.roster_changed = false;
        let present: Vec<usize> = self.roster.keys().copied().collect();
        world.seat_players(self.slot, &present, self.is_host);
        let slots = world.player_slots();
        for (slot, name) in &self.roster {
            let actor = slots.get(*slot).and_then(|id| world.find_actor_mut(*id));
            for comp in actor.into_iter().flat_map(|a| &mut a.components) {
                if let ComponentKind::Player(player) = &mut comp.kind {
                    player.nick.clone_from(name);
                }
            }
        }
        self.players
            .retain(|slot, _| self.roster.contains_key(slot) && *slot != self.slot);
    }

    /// Call after the world is simulated, but before its sounds start playing.
    pub fn after_step(&mut self, world: &mut World, hud: &[HudLine]) {
        if self.status != Status::Playing {
            return;
        }
        let due = self.now >= self.next_send;
        if due {
            self.next_send = self.now + SEND_INTERVAL;
        }
        if self.is_host {
            self.send_teleports(world);
            self.send_sounds(world);
            self.send_hud(world, hud);
            if due {
                self.send_shared(world);
                self.send_paint(world);
                self.send_snapshot(world);
            }
        } else {
            let slots = world.player_slots();
            if let Some(me) = slots.get(self.slot).and_then(|id| world.find_actor(*id)) {
                let mut state = state_of(me, self.teleport);
                self.keys.push_back((self.now, state.keys));
                self.keys.retain(|(time, _)| self.now - time <= TAP);
                if !due {
                    return;
                }
                state.keys = self.keys.iter().fold(0, |all, (_, keys)| all | keys);
                let message = Message::Player {
                    time: self.now,
                    state,
                };
                self.transport
                    .send(HOST, &message.encode(), Delivery::Fast);
            }
        }
    }

    // ------------------------------------------------------------ receiving

    fn handle(&mut self, event: TransportEvent, world: &mut World) {
        match event {
            TransportEvent::Joined(HOST) if !self.is_host => {
                self.host_heard = self.now;
                let hello = Message::Hello {
                    version: VERSION,
                    level: self.level,
                    name: self.name.clone(),
                };
                self.transport
                    .send(HOST, &hello.encode(), Delivery::Reliable);
            }
            TransportEvent::Joined(_) => {}
            TransportEvent::Left(peer) if self.is_host => self.remove_guest(peer),
            TransportEvent::Left(_) => self.end(End::HostLeft),
            TransportEvent::Failed(failure) => self.end(End::Failed(failure)),
            TransportEvent::Received(peer, bytes) => match Message::decode(&bytes) {
                Some(message) if self.is_host => self.hear_guest(peer, message, world),
                Some(message) => self.hear_host(message, world),
                None => log::warn!("Unreadable message from computer {peer}"),
            },
        }
    }

    fn hear_guest(&mut self, peer: PeerId, message: Message, world: &World) {
        if let Message::Hello {
            version,
            level,
            name,
        } = message
        {
            self.welcome(peer, version, level, name, world.player_slots().len());
            return;
        }
        let Some(guest) = self.guests.get_mut(&peer) else {
            return;
        };
        guest.heard = self.now;
        if let Message::Voice { number, data, .. } = message {
            // The host knows whose connection this is, whatever the message says.
            let slot = guest.slot;
            let message = Message::Voice {
                slot: slot as u8,
                number,
                data: data.clone(),
            };
            let bytes = message.encode();
            for other in self.guests.keys().filter(|other| **other != peer) {
                self.transport.send(*other, &bytes, Delivery::Fast);
            }
            self.voices.push((slot, number, data));
            return;
        }
        if let Message::Player { time, state } = message {
            guest.clock.hear(self.now, time);
            let player = self.players.entry(guest.slot).or_default();
            // Until the guest has carried out a teleport, it reports the old place.
            if state.teleport == player.teleport {
                player.latest = Some(state.clone());
                player.track.push(time, state);
            }
        }
    }

    fn welcome(&mut self, peer: PeerId, version: u16, level: u64, name: String, slots: usize) {
        // A computer that introduces itself again has started over.
        self.remove_guest(peer);
        let free = (1..slots).find(|slot| !self.roster.contains_key(slot));
        let refusal = if version != VERSION {
            Some(Refusal::OtherVersion)
        } else if level != self.level {
            Some(Refusal::OtherLevel)
        } else {
            free.is_none().then_some(Refusal::Full)
        };
        let (Some(slot), None) = (free, refusal) else {
            let reason = refusal.unwrap_or(Refusal::Full);
            log::warn!("{name} may not come in: {reason:?}");
            let message = Message::Refused { reason };
            self.transport
                .send(peer, &message.encode(), Delivery::Reliable);
            return;
        };
        self.guests.insert(
            peer,
            Guest {
                slot,
                clock: Clock::default(),
                heard: self.now,
                hud: Vec::new(),
                shared: Default::default(),
                painted: Default::default(),
            },
        );
        self.players.insert(slot, RemotePlayer::default());
        let name: String = name.chars().take(24).collect();
        log::info!("{name} came in as player {}", slot + 1);
        self.roster.insert(slot, name);
        let welcome = Message::Welcome { slot: slot as u8 };
        self.transport
            .send(peer, &welcome.encode(), Delivery::Reliable);
        self.announce_roster();
        if self.status == Status::Playing {
            self.transport
                .send(peer, &Message::Start.encode(), Delivery::Reliable);
            if !self.scene.is_empty() {
                let level = self.scene.clone();
                self.transport
                    .send(peer, &Message::Restart { level }.encode(), Delivery::Reliable);
            }
        }
    }

    fn remove_guest(&mut self, peer: PeerId) {
        if let Some(guest) = self.guests.remove(&peer) {
            if let Some(name) = self.roster.remove(&guest.slot) {
                log::info!("{name} left");
            }
            self.announce_roster();
        }
    }

    fn announce_roster(&mut self) {
        self.roster_changed = true;
        let players = self
            .roster
            .iter()
            .map(|(slot, name)| (*slot as u8, name.clone()))
            .collect();
        self.tell_everyone(&Message::Roster { players }, Delivery::Reliable);
    }

    fn hear_host(&mut self, message: Message, world: &mut World) {
        self.host_heard = self.now;
        match message {
            Message::Welcome { slot } => {
                log::info!("The host let us in as player {}", slot + 1);
                self.slot = usize::from(slot);
                self.status = Status::Waiting;
            }
            Message::Start if self.status == Status::Waiting => self.play(),
            Message::Refused { reason } => self.end(End::Refused(reason)),
            Message::Roster { players } => {
                self.roster = players
                    .into_iter()
                    .map(|(slot, name)| (usize::from(slot), name))
                    .collect();
                self.roster_changed = true;
            }
            Message::Snapshot {
                time,
                players,
                actors,
            } => {
                self.host_clock.hear(self.now, time);
                for (slot, state) in players {
                    let slot = usize::from(slot);
                    if slot != self.slot {
                        let player = self.players.entry(slot).or_default();
                        player.latest = Some(state.clone());
                        player.track.push(time, state);
                    }
                }
                for state in actors {
                    let actor = self.actors.entry(state.actor).or_default();
                    actor.track.push(time, state);
                }
            }
            Message::Teleport {
                number,
                position,
                yaw,
            } => {
                self.teleport = number;
                let slots = world.player_slots();
                if let Some(me) = slots.get(self.slot).and_then(|id| world.find_actor_mut(*id)) {
                    me.root_transform.position = position;
                    me.root_transform.rotation_deg.y = yaw;
                }
            }
            Message::Sound {
                actor,
                component,
                start,
                fade,
            } => {
                for comp in world
                    .find_actor_mut(actor)
                    .into_iter()
                    .flat_map(|a| &mut a.components)
                    .filter(|c| c.name == component)
                {
                    if let ComponentKind::AudioSource(src) = &mut comp.kind {
                        src.pending_play = start;
                        src.pending_stop = !start;
                        src.pending_fade = fade.clamp(0.0, 10.0);
                    }
                }
            }
            Message::Hud { lines } => self.hud = lines,
            Message::Voice { slot, number, data } => {
                self.voices.push((usize::from(slot), number, data));
            }
            Message::Restart { level } => {
                self.start_over();
                self.restarted = Some(level);
            }
            Message::Shared { values } => {
                for (name, value) in values {
                    match value {
                        Some(value) => world.shared.insert(name, value),
                        None => world.shared.remove(&name),
                    };
                }
            }
            Message::Paint { actor, runs } => {
                if let Some(layer) = world.find_actor_mut(actor).and_then(paint_layer) {
                    for (low, high, values) in runs {
                        let first = u32::from(low) | u32::from(high) << 16;
                        for (index, value) in (first..).zip(values) {
                            layer.set_cell(index, value);
                        }
                    }
                }
            }
            Message::Start | Message::Alive | Message::Hello { .. } | Message::Player { .. } => {}
        }
    }

    fn say_alive(&mut self) {
        if self.now < self.next_send {
            return;
        }
        self.next_send = self.now + ALIVE_INTERVAL;
        if self.is_host {
            self.tell_everyone(&Message::Alive, Delivery::Reliable);
        } else {
            self.transport
                .send(HOST, &Message::Alive.encode(), Delivery::Reliable);
        }
    }

    fn drop_silent(&mut self) {
        if self.is_host {
            let silent: Vec<PeerId> = self
                .guests
                .iter()
                .filter(|(_, guest)| self.now - guest.heard > TIMEOUT)
                .map(|(peer, _)| *peer)
                .collect();
            for peer in silent {
                self.transport.disconnect(peer);
                self.remove_guest(peer);
            }
        } else if !matches!(self.status, Status::Ended(_)) {
            let patience = if self.status == Status::Joining {
                JOIN_TIMEOUT
            } else {
                TIMEOUT
            };
            let last = self.host_heard.max(self.started.unwrap_or(self.now));
            if self.now - last > patience {
                self.end(End::Failed(Failure::Unreachable("no answer".into())));
            }
        }
    }

    fn end(&mut self, reason: End) {
        if !matches!(self.status, Status::Ended(_)) {
            self.status = Status::Ended(reason);
        }
    }

    // ------------------------------------------------------------ showing the others

    fn show_players(&mut self, world: &mut World) {
        let slots = world.player_slots();
        for (slot, player) in &mut self.players {
            let Some(actor) = slots.get(*slot).and_then(|id| world.find_actor_mut(*id)) else {
                continue;
            };
            let clock = if self.is_host {
                self.guests.values().find(|g| g.slot == *slot).map(|g| &g.clock)
            } else {
                Some(&self.host_clock)
            };
            let time = clock.and_then(|c| c.playback(self.now));
            let state = match time.and_then(|t| player.track.around(t)) {
                Some((a, b, f)) => blend_players(a, b, f),
                None => match &player.latest {
                    Some(state) => state.clone(),
                    None => {
                        player.shown_at = Some(actor.root_transform.position);
                        continue;
                    }
                },
            };
            show_player(actor, &state);
            player.shown_at = Some(actor.root_transform.position);
        }
    }

    fn show_actors(&mut self, world: &mut World) {
        let Some(time) = self.host_clock.playback(self.now) else {
            return;
        };
        for (id, remote) in &mut self.actors {
            let (Some(actor), Some((a, b, f))) = (world.find_actor_mut(*id), remote.track.around(time))
            else {
                continue;
            };
            let (from, to) = (a.position, b.position);
            let jump = from.distance(to) > SNAP_DISTANCE;
            let f = if jump { f.round() } else { f };
            actor.root_transform.position = from.lerp(to, f);
            actor.root_transform.rotation_deg = Vec3::new(
                blend_angle(a.rotation_deg.x, b.rotation_deg.x, f),
                blend_angle(a.rotation_deg.y, b.rotation_deg.y, f),
                blend_angle(a.rotation_deg.z, b.rotation_deg.z, f),
            );
            let mut pitches = a.sound_pitch.iter();
            for src in sounds_mut(actor) {
                if let Some(pitch) = pitches.next() {
                    src.pitch = *pitch;
                }
            }
            if let Some(animation) = a.animation {
                let since = (time - remote.track.time_before(time)).max(0.0) as f32;
                show_animation(actor, animation, since, &mut remote.animated);
            }
        }
    }

    // ------------------------------------------------------------ sending (host)

    fn send_teleports(&mut self, world: &World) {
        let slots = world.player_slots();
        for (peer, guest) in &self.guests {
            let (Some(player), Some(actor)) = (
                self.players.get_mut(&guest.slot),
                slots.get(guest.slot).and_then(|id| world.find_actor(*id)),
            ) else {
                continue;
            };
            let position = actor.root_transform.position;
            let moved = player
                .shown_at
                .is_some_and(|shown| shown.distance(position) > 1e-3);
            if !moved {
                continue;
            }
            player.teleport = player.teleport.wrapping_add(1);
            player.track.clear();
            player.latest = Some(state_of(actor, player.teleport));
            player.shown_at = Some(position);
            let message = Message::Teleport {
                number: player.teleport,
                position,
                yaw: actor.root_transform.rotation_deg.y,
            };
            self.transport
                .send(*peer, &message.encode(), Delivery::Reliable);
        }
    }

    fn send_sounds(&mut self, world: &World) {
        let mut messages = Vec::new();
        for actor in world.actors.iter().filter(|a| a.enabled && !a.is_player()) {
            for comp in actor.components.iter().filter(|c| c.active) {
                if let ComponentKind::AudioSource(src) = &comp.kind {
                    if src.pending_play || src.pending_stop {
                        messages.push(Message::Sound {
                            actor: actor.id,
                            component: comp.name.clone(),
                            start: src.pending_play,
                            fade: src.pending_fade,
                        });
                    }
                }
            }
        }
        for message in messages {
            self.tell_everyone(&message, Delivery::Reliable);
        }
    }

    fn send_hud(&mut self, world: &World, hud: &[HudLine]) {
        let slots = world.player_slots();
        for (peer, guest) in &mut self.guests {
            let Some(player) = slots.get(guest.slot) else {
                continue;
            };
            let lines: Vec<String> = hud
                .iter()
                .filter(|line| line.is_for(*player))
                .map(|line| line.text.clone())
                .collect();
            if lines != guest.hud {
                let message = Message::Hud {
                    lines: lines.clone(),
                };
                self.transport
                    .send(*peer, &message.encode(), Delivery::Reliable);
                guest.hud = lines;
            }
        }
    }

    fn send_shared(&mut self, world: &World) {
        for (peer, guest) in &mut self.guests {
            let mut news: Vec<(String, Option<SharedValue>)> = world
                .shared
                .iter()
                .filter(|(name, value)| guest.shared.get(*name) != Some(*value))
                .map(|(name, value)| (name.clone(), Some(value.clone())))
                .collect();
            let gone = guest.shared.keys().filter(|name| !world.shared.contains_key(*name));
            news.extend(gone.map(|name| (name.clone(), None)));
            if news.is_empty() {
                continue;
            }
            // Two of the longest fit into one packet.
            for values in news.chunks(2) {
                let message = Message::Shared {
                    values: values.to_vec(),
                };
                self.transport
                    .send(*peer, &message.encode(), Delivery::Reliable);
            }
            guest.shared.clone_from(&world.shared);
        }
    }

    fn send_paint(&mut self, world: &mut World) {
        for actor in &mut world.actors {
            let id = actor.id;
            let Some(layer) = paint_layer(actor) else {
                continue;
            };
            layer.prepare();
            let changed = std::mem::take(&mut layer.runtime.changed);
            let paint = &layer.runtime.paint;
            let mut start = None;
            for (peer, guest) in &mut self.guests {
                let message = if guest.painted.insert(id) {
                    // A new guest has the floor as it was at the start.
                    let start = start.get_or_insert_with(|| layer.starting_paint());
                    let cells = (0..paint.len()).filter(|i| paint[*i] != start[*i]);
                    paint_messages(id, cells.map(|i| i as u32), paint)
                } else {
                    paint_messages(id, changed.iter().copied(), paint)
                };
                for message in message {
                    self.transport
                        .send(*peer, &message.encode(), Delivery::Reliable);
                }
            }
        }
    }

    fn send_snapshot(&mut self, world: &World) {
        let slots = world.player_slots();
        let mut players = Vec::new();
        for slot in self.roster.keys() {
            let state = if *slot == self.slot {
                slots
                    .get(*slot)
                    .and_then(|id| world.find_actor(*id))
                    .map(|actor| state_of(actor, 0))
            } else {
                self.players.get(slot).and_then(|p| p.latest.clone())
            };
            players.extend(state.map(|state| (*slot as u8, state)));
        }
        let actors: Vec<ActorState> = world
            .actors
            .iter()
            .filter(|a| a.enabled && is_shared(a))
            .map(actor_state)
            .collect();
        let mut packets = actors.chunks(ACTORS_PER_PACKET);
        let mut next = packets.next();
        loop {
            let message = Message::Snapshot {
                time: self.now,
                players: std::mem::take(&mut players),
                actors: next.unwrap_or_default().to_vec(),
            };
            self.tell_everyone(&message, Delivery::Fast);
            next = packets.next();
            if next.is_none() {
                break;
            }
        }
    }

    fn tell_everyone(&mut self, message: &Message, delivery: Delivery) {
        let bytes = message.encode();
        for peer in self.guests.keys() {
            self.transport.send(*peer, &bytes, delivery);
        }
    }
}

/// Follows another computer's clock by the stamps on its packets.
#[derive(Default)]
struct Clock {
    /// Our clock minus theirs, plus the shortest travel time seen.
    lag: Option<f64>,
}

impl Clock {
    fn hear(&mut self, now: f64, stamp: f64) {
        let lag = now - stamp;
        self.lag = Some(match self.lag {
            // Quick packets show the real delay at once; slower ones only gradually.
            Some(known) if lag > known => known + (lag - known) * 0.01,
            _ => lag,
        });
    }

    /// The moment of their clock to show now.
    fn playback(&self, now: f64) -> Option<f64> {
        self.lag.map(|lag| now - lag - PLAYBACK_DELAY)
    }
}

/// Stamped states in order.
struct Track<T>(VecDeque<(f64, T)>);

impl<T> Default for Track<T> {
    fn default() -> Self {
        Self(VecDeque::new())
    }
}

impl<T> Track<T> {
    fn push(&mut self, time: f64, state: T) {
        if self.0.back().is_none_or(|(last, _)| time > *last) {
            self.0.push_back((time, state));
            if self.0.len() > 60 {
                self.0.pop_front();
            }
        }
    }

    fn clear(&mut self) {
        self.0.clear();
    }

    /// The states before and after `time`, and how far between them it is.
    fn around(&mut self, time: f64) -> Option<(&T, &T, f32)> {
        while self.0.len() > 1 && self.0[1].0 <= time {
            self.0.pop_front();
        }
        let (t0, a) = self.0.front()?;
        let (t1, b) = self.0.get(1).unwrap_or(&self.0[0]);
        let f = if t1 > t0 {
            ((time - t0) / (t1 - t0)).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        Some((a, b, f))
    }

    fn time_before(&self, time: f64) -> f64 {
        self.0.front().map_or(time, |(t, _)| *t)
    }
}

fn blend_angle(a: f32, b: f32, f: f32) -> f32 {
    a + ((b - a + 540.0).rem_euclid(360.0) - 180.0) * f
}

fn blend_players(a: &PlayerState, b: &PlayerState, f: f32) -> PlayerState {
    let jump = a.position.distance(b.position) > SNAP_DISTANCE;
    let f = if jump { f.round() } else { f };
    PlayerState {
        position: a.position.lerp(b.position, f),
        yaw: blend_angle(a.yaw, b.yaw, f),
        pitch: a.pitch + (b.pitch - a.pitch) * f,
        ..a.clone()
    }
}

/// Everything another computer needs to know about a player.
fn state_of(actor: &Actor, teleport: u16) -> PlayerState {
    let mut pitch = 0.0;
    let mut keys = 0;
    let mut voice = 0;
    let mut lights = Vec::new();
    for comp in &actor.components {
        match &comp.kind {
            ComponentKind::Camera(c) => pitch = c.scene.relative_transform.rotation_deg.x,
            ComponentKind::PointLight(l) => lights.push(l.intensity),
            ComponentKind::SpotLight(l) => lights.push(l.intensity),
            ComponentKind::Player(p) => {
                keys = p.keys as u16;
                voice = (p.voice.clamp(0.0, 1.0) * 255.0) as u8;
            }
            _ => {}
        }
    }
    PlayerState {
        position: actor.root_transform.position,
        yaw: actor.root_transform.rotation_deg.y,
        pitch,
        lights,
        teleport,
        keys,
        voice,
    }
}

fn show_player(actor: &mut Actor, state: &PlayerState) {
    actor.root_transform.position = state.position;
    actor.root_transform.rotation_deg.y = state.yaw;
    let mut lights = state.lights.iter();
    for comp in &mut actor.components {
        let (scene, intensity) = match &mut comp.kind {
            ComponentKind::Camera(c) => (&mut c.scene, None),
            ComponentKind::PointLight(l) => (&mut l.scene, Some(&mut l.intensity)),
            ComponentKind::SpotLight(l) => (&mut l.scene, Some(&mut l.intensity)),
            ComponentKind::Player(p) => {
                p.keys = u32::from(state.keys);
                p.voice = f32::from(state.voice) / 255.0;
                continue;
            }
            _ => continue,
        };
        scene.relative_transform.rotation_deg.x = state.pitch;
        if let (Some(intensity), Some(value)) = (intensity, lights.next()) {
            *intensity = *value;
        }
    }
}

fn paint_layer(actor: &mut Actor) -> Option<&mut PaintLayerComponent> {
    actor.components.iter_mut().find_map(|c| match &mut c.kind {
        ComponentKind::PaintLayer(layer) => Some(layer),
        _ => None,
    })
}

/// The values of the given cells, which come in order, packed into messages.
fn paint_messages(actor: ActorId, cells: impl Iterator<Item = u32>, paint: &[u8]) -> Vec<Message> {
    const LONGEST_RUN: usize = 200;
    const MOST_BYTES: usize = 900;
    let mut messages = Vec::new();
    let mut runs: Vec<(u16, u16, Vec<u8>)> = Vec::new();
    let (mut bytes, mut next) = (0, None);
    for cell in cells {
        let value = paint[cell as usize];
        match runs.last_mut() {
            Some(run) if next == Some(cell) && run.2.len() < LONGEST_RUN => run.2.push(value),
            _ => {
                runs.push((cell as u16, (cell >> 16) as u16, vec![value]));
                bytes += 5;
            }
        }
        bytes += 1;
        next = Some(cell + 1);
        if bytes >= MOST_BYTES {
            messages.push(Message::Paint {
                actor,
                runs: std::mem::take(&mut runs),
            });
            (bytes, next) = (0, None);
        }
    }
    if !runs.is_empty() {
        messages.push(Message::Paint { actor, runs });
    }
    messages
}

/// True for actors that scripts or physics may move, so that the others must follow them.
fn is_shared(actor: &Actor) -> bool {
    !actor.is_player()
        && actor.components.iter().any(|c| match &c.kind {
            ComponentKind::Animator(_) => true,
            ComponentKind::RigidBody(body) => body.mode != RigidBodyMode::Fixed,
            _ => false,
        })
}

fn actor_state(actor: &Actor) -> ActorState {
    let animation = actor.components.iter().find_map(|c| match &c.kind {
        ComponentKind::Animator(a) => Some(AnimationState {
            clip: a.clip_index as u8,
            looping: a.looping,
            speed: a.speed,
            time: a.time,
        }),
        _ => None,
    });
    let sound_pitch = actor
        .components
        .iter()
        .filter_map(|c| match &c.kind {
            ComponentKind::AudioSource(src) => Some(src.pitch),
            _ => None,
        })
        .collect();
    ActorState {
        actor: actor.id,
        position: actor.root_transform.position,
        rotation_deg: actor.root_transform.rotation_deg,
        animation,
        sound_pitch,
    }
}

fn sounds_mut(actor: &mut Actor) -> impl Iterator<Item = &mut AudioSourceComponent> {
    actor.components.iter_mut().filter_map(|c| match &mut c.kind {
        ComponentKind::AudioSource(src) => Some(src),
        _ => None,
    })
}

/// Follows the host's animation `since` seconds after the given state.
fn show_animation(actor: &mut Actor, state: AnimationState, since: f32, started: &mut bool) {
    let clip = usize::from(state.clip);
    let time = state.time + since * state.speed;
    for comp in &mut actor.components {
        let ComponentKind::Animator(anim) = &mut comp.kind else {
            continue;
        };
        let restarted = !state.looping && time + 0.3 < anim.time;
        if anim.clip_index != clip || restarted {
            let fade = if *started { ANIMATION_FADE } else { 0.0 };
            anim.play(clip, state.looping, state.speed, fade);
            anim.time = time;
        } else {
            anim.speed = state.speed;
            anim.looping = state.looping;
            if (anim.time - time).abs() > 0.15 {
                anim.time = time;
            }
        }
    }
    *started = true;
}

/// Tells levels apart: the same file gives the same number on every computer.
fn fingerprint(world: &World) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in world.actors.iter().flat_map(|a| a.id.0.into_bytes()) {
        hash = (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
    }
    hash
}
