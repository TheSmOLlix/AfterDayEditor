pub mod microphone;
pub mod music;
pub mod offline;
pub mod voice;

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use ad_core::Vec3;
use ad_world::{AudioSourceComponent, ComponentId, ComponentKind, World};
use glam::Quat;
use kira::backend::mock::MockBackend;
use kira::backend::{Backend, DefaultBackend};
use kira::effect::filter::{FilterBuilder, FilterHandle};
use kira::effect::reverb::{ReverbBuilder, ReverbHandle};
use kira::Mix;
use kira::listener::ListenerHandle;
use kira::sound::PlaybackState;
use kira::sound::static_sound::{StaticSoundData, StaticSoundHandle};
use kira::track::{SpatialTrackBuilder, SpatialTrackHandle};
use kira::{AudioManager, AudioManagerSettings, Decibels, PlaybackRate, Tween};

use crate::music::{Music, MusicHandle};
use crate::voice::{VoicePacket, VoiceReceiver};

struct ActiveSource {
    track: Option<SpatialTrackHandle>,
    sound: StaticSoundHandle,
    clip_path: String,
    looping: bool,
    wall: Option<FilterHandle>,
    room: Option<ReverbHandle>,
}

struct AudioInner<B: Backend> {
    manager: AudioManager<B>,
    listener: ListenerHandle,
    sources: HashMap<ComponentId, ActiveSource>,
    started: HashSet<ComponentId>,
    sound_cache: HashMap<String, StaticSoundData>,
    /// The file that loops in the background. No sound if it could not be played.
    music: Option<(String, Option<MusicHandle>)>,
    /// How loud it was last asked to be.
    music_asked: f32,
    /// Files that loop at the same time, for as long as they are asked for.
    loops: HashMap<String, Option<StaticSoundHandle>>,
    /// Who is speaking, by player slot.
    voices: HashMap<usize, Speaker>,
    /// Who is speaking outside a room of the engine, by the script's number for them.
    streams: HashMap<u64, Speaker>,
    voice_volume: f32,
    sfx_volume: f32,
    music_volume: f32,
}

struct Speaker {
    receiver: VoiceReceiver,
    track: SpatialTrackHandle,
    wall: FilterHandle,
}

/// A silent track that plays one person's voice.
fn new_speaker<B: Backend>(
    manager: &mut AudioManager<B>,
    listener: &ListenerHandle,
) -> Option<Speaker> {
    // The scripts and the places of the players decide how loud it is, not this track.
    let mut builder = SpatialTrackBuilder::new()
        .attenuation_function(None)
        .volume(Decibels::SILENCE);
    let wall = builder.add_effect(FilterBuilder::new().cutoff(f64::from(CLEAR)));
    let track = manager.add_spatial_sub_track(listener.id(), to_mint_vec3(Vec3::ZERO), builder);
    let (Ok(mut track), Ok(receiver)) = (track, VoiceReceiver::new()) else {
        log::warn!("No room for another voice");
        return None;
    };
    if track.play(receiver.sound()).is_err() {
        log::warn!("A voice cannot be played");
        return None;
    }
    Some(Speaker {
        receiver,
        track,
        wall,
    })
}

/// How far a stream of `hear_stream` carries, like the Godot game's proximity chat.
const STREAM_REACH: f32 = 32.0;

/// Beyond this many metres a voice is not heard, unless a script says otherwise.
const VOICE_REACH: f32 = 18.0;
/// Highest tones that are left, in hertz: in the open and behind a thick wall.
const CLEAR: f32 = 16_000.0;
const MUFFLED: f32 = 420.0;

/// Real-time 3D spatial & 2D audio runtime powered by Kira.
pub struct AudioEngine<B: Backend = DefaultBackend> {
    inner: Option<AudioInner<B>>,
}

/// Default audio runtime using Kira's platform audio backend.
pub type AudioRuntime = AudioEngine<DefaultBackend>;

impl Default for AudioEngine<DefaultBackend> {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioEngine<DefaultBackend> {
    /// Creates an audio runtime, degrading gracefully to no-op if no output device is present.
    pub fn new() -> Self {
        Self::with_backend()
    }
}

impl AudioEngine<MockBackend> {
    /// Creates a deterministic headless audio runtime backed by Kira's `MockBackend`.
    pub fn new_mock() -> Self {
        Self::with_backend()
    }
}

impl<B: Backend> AudioEngine<B>
where
    B::Settings: Default,
    B::Error: std::fmt::Debug,
{
    fn with_backend() -> Self {
        let mut manager = match AudioManager::<B>::new(AudioManagerSettings::<B>::default()) {
            Ok(manager) => manager,
            Err(err) => {
                log::warn!("Audio backend unavailable, running silent: {err:?}");
                return Self { inner: None };
            }
        };
        let listener = match manager.add_listener(to_mint_vec3(Vec3::ZERO), to_mint_quat(Quat::IDENTITY)) {
            Ok(listener) => listener,
            Err(err) => {
                log::warn!("Failed to create Kira audio listener: {err:?}");
                return Self { inner: None };
            }
        };
        Self {
            inner: Some(AudioInner {
                manager,
                listener,
                sources: HashMap::new(),
                started: HashSet::new(),
                sound_cache: HashMap::new(),
                music: None,
                music_asked: -1.0,
                loops: HashMap::new(),
                voices: HashMap::new(),
                streams: HashMap::new(),
                voice_volume: 1.0,
                sfx_volume: 1.0,
                music_volume: 1.0,
            }),
        }
    }
}

impl<B: Backend> AudioEngine<B> {
    /// Returns the number of currently active playing audio sources.
    pub fn active_source_count(&self) -> usize {
        self.inner.as_ref().map_or(0, |inner| inner.sources.len())
    }

    /// Stops all playing sources and resets play-on-start tracking.
    pub fn stop_all(&mut self) {
        let Some(inner) = self.inner.as_mut() else {
            return;
        };
        for (_, mut active) in inner.sources.drain() {
            active.sound.stop(Tween::default());
        }
        inner.started.clear();
        inner.voices.clear();
    }

    /// Reads every sound from its file again.
    pub fn forget_files(&mut self) {
        if let Some(inner) = self.inner.as_mut() {
            inner.sound_cache.clear();
        }
    }

    /// Loudness of everything together, from 0 to 1.
    pub fn set_master_volume(&mut self, volume: f32) {
        if let Some(inner) = self.inner.as_mut() {
            inner
                .manager
                .main_track()
                .set_volume(linear_to_db(volume), Tween::default());
        }
    }

    /// Loudness of sound effects, 0 to 1.
    pub fn set_sfx_volume(&mut self, volume: f32) {
        if let Some(inner) = self.inner.as_mut() {
            inner.sfx_volume = volume.clamp(0.0, 1.0);
        }
    }

    /// Loudness of background music, 0 to 1.
    pub fn set_music_volume(&mut self, volume: f32) {
        if let Some(inner) = self.inner.as_mut() {
            inner.music_volume = volume.clamp(0.0, 1.0);
        }
    }

    /// Plays a file once, as loud everywhere: for menus and the like.
    pub fn play_once(&mut self, path: &str, volume: f32) {
        self.play_once_at(path, volume, 1.0);
    }

    /// The same, faster and higher with a `pitch` over 1.
    pub fn play_once_at(&mut self, path: &str, volume: f32, pitch: f32) {
        let Some(inner) = self.inner.as_mut() else {
            return;
        };
        if let Some(clip) = load_clip(inner, path) {
            let volume = volume * inner.sfx_volume;
            if let Err(err) = inner.manager.play(
                clip.volume(linear_to_db(volume))
                    .playback_rate(PlaybackRate(f64::from(pitch.max(0.05)))),
            ) {
                log::warn!("Failed to play sound '{path}': {err}");
            }
        }
    }

    /// Loops a file in the background, as loud everywhere. `None` fades it out.
    pub fn set_music(&mut self, music: Option<(&str, f32)>) {
        let Some(inner) = self.inner.as_mut() else {
            return;
        };
        if inner.music.as_ref().map(|(path, _)| path.as_str()) == music.map(|(path, _)| path) {
            // The same piece goes on, maybe louder or quieter than before.
            if let (Some((_, Some(sound))), Some((_, volume))) = (inner.music.as_mut(), music) {
                let volume = volume * inner.music_volume;
                if (volume - inner.music_asked).abs() > 0.001 {
                    inner.music_asked = volume;
                    sound.set_volume(volume);
                }
            }
            return;
        }
        if let Some((_, Some(sound))) = inner.music.take() {
            sound.stop();
        }
        if let Some((path, volume)) = music {
            let volume = volume * inner.music_volume;
            inner.music_asked = volume;
            let sound = ad_core::files::read(path.as_ref())
                .map_err(|e| e.to_string())
                .and_then(|bytes| Music::new(bytes, volume))
                .and_then(|music| inner.manager.play(music).map_err(|e| e.to_string()));
            let sound = match sound {
                Ok(sound) => Some(sound),
                Err(error) => {
                    log::warn!("No music '{path}': {error}");
                    None
                }
            };
            inner.music = Some((path.to_string(), sound));
        }
    }

    /// Files that loop at the same time: path, volume and pitch. What is no longer named stops.
    pub fn set_loops(&mut self, wanted: &[(String, f32, f32)]) {
        let Some(inner) = self.inner.as_mut() else {
            return;
        };
        inner.loops.retain(|path, sound| {
            let stays = wanted.iter().any(|(name, ..)| name == path);
            if let (false, Some(sound)) = (stays, sound) {
                sound.stop(Tween::default());
            }
            stays
        });
        for (path, volume, pitch) in wanted {
            let volume = linear_to_db(volume * inner.sfx_volume);
            let rate = PlaybackRate(f64::from(pitch.max(0.05)));
            if let Some(sound) = inner.loops.get_mut(path) {
                if let Some(sound) = sound {
                    sound.set_volume(volume, Tween::default());
                    sound.set_playback_rate(rate, Tween::default());
                }
                continue;
            }
            let sound = load_clip(inner, path).and_then(|clip| {
                let clip = clip.volume(volume).playback_rate(rate).loop_region(..);
                inner.manager.play(clip).ok()
            });
            inner.loops.insert(path.clone(), sound);
        }
    }

    /// Loudness of the other players' voices, 1 is as they come.
    pub fn set_voice_volume(&mut self, volume: f32) {
        if let Some(inner) = self.inner.as_mut() {
            inner.voice_volume = volume.clamp(0.0, 3.0);
        }
    }

    /// Plays a piece of the voice of the player in `slot`.
    pub fn hear_voice(&mut self, slot: usize, packet: &VoicePacket) {
        let Some(inner) = self.inner.as_mut() else {
            return;
        };
        if let std::collections::hash_map::Entry::Vacant(place) = inner.voices.entry(slot) {
            let Some(new) = new_speaker(&mut inner.manager, &inner.listener) else {
                return;
            };
            place.insert(new);
        }
        if let Some(speaker) = inner.voices.get_mut(&slot) {
            speaker.receiver.hear(packet);
        }
    }

    /// Plays mono samples of a voice that does not come through a room of the engine.
    /// It is silent until `place_streams` says where the speaker is.
    pub fn hear_stream(&mut self, speaker: u64, rate: u32, samples: &[f32]) {
        let Some(inner) = self.inner.as_mut() else {
            return;
        };
        if let std::collections::hash_map::Entry::Vacant(place) = inner.streams.entry(speaker) {
            let Some(new) = new_speaker(&mut inner.manager, &inner.listener) else {
                return;
            };
            place.insert(new);
        }
        if let Some(speaker) = inner.streams.get_mut(&speaker) {
            speaker.receiver.hear_samples(rate, samples);
        }
    }

    /// `[x, y, z, volume]` of every speaker. Whoever is missing is forgotten.
    pub fn place_streams(&mut self, places: &HashMap<u64, [f32; 4]>, listener: Vec3) {
        let Some(inner) = self.inner.as_mut() else {
            return;
        };
        let smooth = Tween {
            duration: Duration::from_millis(80),
            ..Default::default()
        };
        let volume = inner.voice_volume;
        inner.streams.retain(|id, speaker| {
            let Some([x, y, z, loud]) = places.get(id).copied() else {
                return false;
            };
            let mouth = Vec3::new(x, y, z);
            let near = 1.0 - (mouth.distance(listener) - 6.0) / (STREAM_REACH - 6.0);
            let heard = near.clamp(0.0, 1.0).powi(2) * loud.max(0.0) * volume;
            speaker.track.set_volume(linear_to_db(heard), smooth);
            speaker.track.set_position(to_mint_vec3(mouth), smooth);
            speaker.track.set_spatialization_strength(0.75, smooth);
            true
        });
    }

    /// Forgets everybody's voice.
    pub fn stop_voices(&mut self) {
        if let Some(inner) = self.inner.as_mut() {
            inner.voices.clear();
            inner.streams.clear();
        }
    }

    /// Puts every voice where its player is and as loud as the level's scripts want.
    fn place_voices(inner: &mut AudioInner<B>, world: &World, listener: Vec3) {
        if inner.voices.is_empty() {
            return;
        }
        let smooth = Tween {
            duration: Duration::from_millis(80),
            ..Default::default()
        };
        let slots = world.player_slots();
        let volume = inner.voice_volume;
        inner.voices.retain(|slot, speaker| {
            let actor = slots.get(*slot).and_then(|id| world.find_actor(*id));
            let Some(actor) = actor.filter(|actor| actor.enabled) else {
                return false;
            };
            let player = actor.components.iter().find_map(|c| match &c.kind {
                ComponentKind::Player(player) => Some(player),
                _ => None,
            });
            let Some(player) = player else {
                return false;
            };
            let mouth = actor.root_transform.position + Vec3::Y * player.eye_offset;
            let near = 1.0 - (mouth.distance(listener) - 1.0) / (VOICE_REACH - 1.0);
            let loud = player
                .hearing
                .volume
                .unwrap_or_else(|| near.clamp(0.0, 1.0).powi(2));
            let muffled = player.hearing.muffled.clamp(0.0, 1.0);
            // Tones are heard by ratio, so the way from clear to muffled is one too.
            let cutoff = CLEAR * (MUFFLED / CLEAR).powf(muffled);
            let strength = if player.hearing.from_place { 0.75 } else { 0.0 };
            speaker.track.set_volume(linear_to_db(loud * volume), smooth);
            speaker.track.set_position(to_mint_vec3(mouth), smooth);
            speaker.track.set_spatialization_strength(strength, smooth);
            speaker.wall.set_cutoff(f64::from(cutoff), smooth);
            true
        });
    }

    /// Synchronizes listener pose and all active `AudioSourceComponent`s with `world`.
    pub fn update(
        &mut self,
        world: &mut World,
        listener_pos: Vec3,
        listener_rot: Quat,
        is_playing: bool,
    ) {
        let Some(inner) = self.inner.as_mut() else {
            return;
        };

        if !is_playing {
            if !inner.sources.is_empty() || !inner.started.is_empty() {
                self.stop_all();
            }
            return;
        }

        inner
            .listener
            .set_position(to_mint_vec3(listener_pos), Tween::default());
        inner
            .listener
            .set_orientation(to_mint_quat(listener_rot), Tween::default());

        Self::place_voices(inner, world, listener_pos);
        let enclosed = room_enclosure(&world.actors, listener_pos);
        let mut occlusion = HashMap::new();
        for actor in &world.actors {
            if !actor.enabled {
                continue;
            }
            let actor_pos = actor.root_transform.position;
            for comp in &actor.components {
                if matches!(comp.kind, ComponentKind::AudioSource(_)) {
                    occlusion.insert(comp.id, wall_between(&world.actors, listener_pos, actor_pos));
                }
            }
        }

        let mut seen_ids = HashSet::new();

        for actor in &mut world.actors {
            if !actor.enabled {
                continue;
            }
            let actor_pos = actor.root_transform.position;
            for comp in &mut actor.components {
                if !comp.active {
                    continue;
                }
                let ComponentKind::AudioSource(src) = &mut comp.kind else {
                    continue;
                };
                seen_ids.insert(comp.id);

                // Without a fade, Kira's default of 10 ms avoids a click.
                let fade = Tween {
                    duration: Duration::from_secs_f32(
                        std::mem::take(&mut src.pending_fade).max(0.01),
                    ),
                    ..Default::default()
                };
                if src.pending_stop {
                    src.pending_stop = false;
                    if let Some(mut active) = inner.sources.remove(&comp.id) {
                        active.sound.stop(fade);
                    }
                }

                let auto_start = src.play_on_start && !inner.started.contains(&comp.id);
                if src.play_on_start {
                    inner.started.insert(comp.id);
                }
                let trigger_play = std::mem::take(&mut src.pending_play) || auto_start;

                if trigger_play && !src.clip_path.trim().is_empty() {
                    if let Some(mut old) = inner.sources.remove(&comp.id) {
                        old.sound.stop(fade);
                    }
                    if let Some(active) = start_source(inner, actor_pos, src, fade) {
                        inner.sources.insert(comp.id, active);
                    }
                    continue;
                }

                if let Some(active) = inner.sources.get_mut(&comp.id) {
                    let clip_changed = active.clip_path != src.clip_path;
                    let stopped = active.sound.state() == PlaybackState::Stopped;
                    if clip_changed || (stopped && !active.looping) {
                        if let Some(mut old) = inner.sources.remove(&comp.id) {
                            old.sound.stop(Tween::default());
                        }
                        continue;
                    }
                    if let Some(track) = active.track.as_mut() {
                        track.set_position(to_mint_vec3(actor_pos), Tween::default());
                    }
                    let blocked = occlusion.get(&comp.id).copied().unwrap_or(0.0);
                    if let Some(wall) = active.wall.as_mut() {
                        let cutoff = CLEAR * (MUFFLED / CLEAR).powf(blocked);
                        wall.set_cutoff(f64::from(cutoff), Tween::default());
                    }
                    if let Some(room) = active.room.as_mut() {
                        room.set_feedback(f64::from(0.25 + enclosed * 0.55), Tween::default());
                        room.set_mix(Mix(0.08 + enclosed * 0.28), Tween::default());
                    }
                    let heard = src.volume * inner.sfx_volume * (1.0 - blocked * 0.45);
                    active
                        .sound
                        .set_volume(linear_to_db(heard), Tween::default());
                    active.sound.set_playback_rate(
                        PlaybackRate(src.pitch.max(0.05) as f64),
                        Tween::default(),
                    );
                }
            }
        }

        inner.sources.retain(|id, active| {
            let keep = seen_ids.contains(id);
            if !keep {
                active.sound.stop(Tween::default());
            }
            keep
        });
    }
}

fn load_clip<B: Backend>(inner: &mut AudioInner<B>, path: &str) -> Option<StaticSoundData> {
    if let Some(cached) = inner.sound_cache.get(path) {
        return Some(cached.clone());
    }
    let sound = ad_core::files::read(path.as_ref())
        .map_err(|e| e.to_string())
        .and_then(|bytes| {
            StaticSoundData::from_cursor(std::io::Cursor::new(bytes)).map_err(|e| e.to_string())
        });
    match sound {
        Ok(data) => {
            inner.sound_cache.insert(path.to_string(), data.clone());
            Some(data)
        }
        Err(err) => {
            log::warn!("Failed to load audio clip '{path}': {err}");
            None
        }
    }
}

fn start_source<B: Backend>(
    inner: &mut AudioInner<B>,
    actor_pos: Vec3,
    src: &AudioSourceComponent,
    fade_in: Tween,
) -> Option<ActiveSource> {
    let mut data = load_clip(inner, &src.clip_path)?
        .volume(linear_to_db(src.volume * inner.sfx_volume))
        .playback_rate(PlaybackRate(src.pitch.max(0.05) as f64))
        .fade_in_tween(fade_in);
    data = if src.looping {
        data.loop_region(..)
    } else {
        data.loop_region(None)
    };

    if src.spatial {
        let min_d = src.min_distance.max(0.01);
        let max_d = src.max_distance.max(min_d + 0.01);
        // The handle is dropped when a sound is stopped, but its fade-out must still be heard.
        let mut builder = SpatialTrackBuilder::new()
            .distances((min_d, max_d))
            .persist_until_sounds_finish(true);
        let wall = builder.add_effect(FilterBuilder::new().cutoff(f64::from(CLEAR)));
        let room = builder.add_effect(
            ReverbBuilder::new()
                .feedback(0.35)
                .damping(0.5)
                .mix(Mix(0.12)),
        );
        let mut track = match inner.manager.add_spatial_sub_track(
            inner.listener.id(),
            to_mint_vec3(actor_pos),
            builder,
        ) {
            Ok(track) => track,
            Err(err) => {
                log::warn!("Failed to create Kira spatial track: {err}");
                return None;
            }
        };
        let sound = match track.play(data) {
            Ok(handle) => handle,
            Err(err) => {
                log::warn!("Failed to play spatial sound '{}': {err}", src.clip_path);
                return None;
            }
        };
        Some(ActiveSource {
            track: Some(track),
            sound,
            clip_path: src.clip_path.clone(),
            looping: src.looping,
            wall: Some(wall),
            room: Some(room),
        })
    } else {
        let sound = match inner.manager.play(data) {
            Ok(handle) => handle,
            Err(err) => {
                log::warn!("Failed to play 2D sound '{}': {err}", src.clip_path);
                return None;
            }
        };
        Some(ActiveSource {
            track: None,
            sound,
            clip_path: src.clip_path.clone(),
            looping: src.looping,
            wall: None,
            room: None,
        })
    }
}

/// 0 in the open, 1 behind a thick wall, from boxes of solid meshes.
fn wall_between(actors: &[ad_world::Actor], from: Vec3, to: Vec3) -> f32 {
    let dir = to - from;
    let dist = dir.length();
    if dist < 0.2 {
        return 0.0;
    }
    let dir = dir / dist;
    let mut hits = 0.0;
    for actor in actors {
        if !actor.enabled {
            continue;
        }
        for comp in &actor.components {
            if !comp.active {
                continue;
            }
            let ComponentKind::StaticMesh(mesh) = &comp.kind else {
                continue;
            };
            if !mesh.scene.visible {
                continue;
            }
            let matrix = actor.component_world_matrix(comp);
            let center = matrix.transform_point3(Vec3::ZERO);
            let scale = actor.root_transform.scale * mesh.scene.relative_transform.scale;
            let half = scale.abs() * 0.5;
            if ray_hits_box(from, dir, dist, center, half) {
                hits += 1.0;
            }
        }
    }
    (hits / 3.0f32).clamp(0.0, 1.0)
}

fn room_enclosure(actors: &[ad_world::Actor], listener: Vec3) -> f32 {
    let mut nearby = 0.0;
    for actor in actors {
        if !actor.enabled {
            continue;
        }
        let d = actor.root_transform.position.distance(listener);
        if d < 8.0
            && actor
                .components
                .iter()
                .any(|c| matches!(c.kind, ComponentKind::StaticMesh(_)))
        {
            nearby += 1.0;
        }
    }
    (nearby / 10.0f32).clamp(0.0, 1.0)
}

fn ray_hits_box(origin: Vec3, dir: Vec3, max_dist: f32, center: Vec3, half: Vec3) -> bool {
    let min = center - half;
    let max = center + half;
    let mut tmin: f32 = 0.0;
    let mut tmax = max_dist;
    for i in 0..3 {
        let o = origin[i];
        let d = dir[i];
        if d.abs() < 1e-6 {
            if o < min[i] || o > max[i] {
                return false;
            }
            continue;
        }
        let mut t1 = (min[i] - o) / d;
        let mut t2 = (max[i] - o) / d;
        if t1 > t2 {
            std::mem::swap(&mut t1, &mut t2);
        }
        tmin = tmin.max(t1);
        tmax = tmax.min(t2);
        if tmin > tmax {
            return false;
        }
    }
    tmax > 0.05 && tmin < max_dist - 0.05
}

fn to_mint_vec3(v: Vec3) -> mint::Vector3<f32> {
    mint::Vector3 {
        x: v.x,
        y: v.y,
        z: v.z,
    }
}

fn to_mint_quat(q: Quat) -> mint::Quaternion<f32> {
    mint::Quaternion {
        v: mint::Vector3 {
            x: q.x,
            y: q.y,
            z: q.z,
        },
        s: q.w,
    }
}

fn linear_to_db(volume: f32) -> Decibels {
    if volume <= 0.0001 {
        Decibels::SILENCE
    } else {
        Decibels(20.0 * volume.clamp(0.0001, 4.0).log10())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_core::Transform;
    use ad_world::{Actor, ActorComponent};
    use std::path::PathBuf;

    fn write_test_wav(path: &PathBuf) {
        let sample_rate: u32 = 8000;
        let num_samples: u32 = 8;
        let data_bytes: u32 = num_samples * 2;
        let riff_size: u32 = 36 + data_bytes;

        let mut bytes = Vec::with_capacity((44 + data_bytes) as usize);
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&riff_size.to_le_bytes());
        bytes.extend_from_slice(b"WAVEfmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes()); // PCM
        bytes.extend_from_slice(&1u16.to_le_bytes()); // mono
        bytes.extend_from_slice(&sample_rate.to_le_bytes());
        bytes.extend_from_slice(&(sample_rate * 2).to_le_bytes());
        bytes.extend_from_slice(&2u16.to_le_bytes());
        bytes.extend_from_slice(&16u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&data_bytes.to_le_bytes());
        for i in 0..num_samples {
            let sample: i16 = if i % 2 == 0 { 1000 } else { -1000 };
            bytes.extend_from_slice(&sample.to_le_bytes());
        }
        std::fs::write(path, bytes).expect("write test wav");
    }

    #[test]
    fn spatial_audio_plays_and_updates_on_mock_backend() {
        let wav_path = std::env::temp_dir().join(format!(
            "afterday_audio_test_{}.wav",
            std::process::id()
        ));
        write_test_wav(&wav_path);

        let mut world = World::new("AudioTest");
        let speaker = world.spawn_actor(
            Actor::new("Speaker", "AAudioActor")
                .with_transform(Transform::from_position(Vec3::new(3.0, 0.0, 0.0))),
        );
        if let Some(actor) = world.find_actor_mut(speaker) {
            actor.components.push(ActorComponent::new(
                "AudioSource",
                ComponentKind::AudioSource(AudioSourceComponent {
                    clip_path: wav_path.to_string_lossy().into_owned(),
                    looping: true,
                    play_on_start: true,
                    spatial: true,
                    ..Default::default()
                }),
            ));
        }

        let mut engine = AudioEngine::<MockBackend>::new_mock();
        engine.update(&mut world, Vec3::ZERO, Quat::IDENTITY, true);
        assert_eq!(engine.active_source_count(), 1);

        if let Some(actor) = world.find_actor_mut(speaker) {
            actor.root_transform.position = Vec3::new(5.0, 1.0, -2.0);
            for comp in &mut actor.components {
                if let ComponentKind::AudioSource(src) = &mut comp.kind {
                    src.pending_stop = true;
                }
            }
        }
        engine.update(&mut world, Vec3::new(0.0, 1.0, 0.0), Quat::IDENTITY, true);
        assert_eq!(engine.active_source_count(), 0);

        let _ = std::fs::remove_file(&wav_path);
    }
}
