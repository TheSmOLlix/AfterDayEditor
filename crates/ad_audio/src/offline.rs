//! Mixes into memory instead of a sound card, for tests and for recording gameplay.

use kira::backend::{Backend, Renderer};

use crate::AudioEngine;

pub const SAMPLE_RATE: u32 = 48_000;

#[derive(Default)]
pub struct OfflineBackend {
    renderer: Option<Renderer>,
}

impl Backend for OfflineBackend {
    type Settings = ();
    type Error = ();

    fn setup(_settings: (), _internal_buffer_size: usize) -> Result<(Self, u32), ()> {
        Ok((Self::default(), SAMPLE_RATE))
    }

    fn start(&mut self, renderer: Renderer) -> Result<(), ()> {
        self.renderer = Some(renderer);
        Ok(())
    }
}

impl AudioEngine<OfflineBackend> {
    pub fn new_offline() -> Self {
        Self::with_backend()
    }

    /// Mixes the next `frames` stereo frames (interleaved left, right) at [`SAMPLE_RATE`].
    pub fn render(&mut self, frames: usize) -> Vec<f32> {
        let mut out = vec![0.0; frames * 2];
        let renderer = self
            .inner
            .as_mut()
            .and_then(|inner| inner.manager.backend_mut().renderer.as_mut());
        if let Some(renderer) = renderer {
            renderer.on_start_processing();
            renderer.process(&mut out, 2);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_core::{Quat, Vec3};
    use ad_world::{Actor, AudioSourceComponent, ComponentKind, World};

    /// A world with one looping 3D tone, and the engine that plays it.
    struct Stage {
        world: World,
        engine: AudioEngine<OfflineBackend>,
        file: std::path::PathBuf,
    }

    impl Stage {
        fn new(name: &str) -> Self {
            let file =
                std::env::temp_dir().join(format!("ad_audio_{name}_{}.wav", std::process::id()));
            write_tone(&file);
            let mut speaker = Actor::new("Speaker", "AAudioActor");
            speaker.add_component(
                "Tone",
                ComponentKind::AudioSource(AudioSourceComponent {
                    clip_path: file.to_string_lossy().into_owned(),
                    looping: true,
                    play_on_start: true,
                    spatial: true,
                    min_distance: 1.0,
                    max_distance: 31.0,
                    ..Default::default()
                }),
            );
            let mut world = World::new("AudioStage");
            world.spawn_actor(speaker);
            Self {
                world,
                engine: AudioEngine::new_offline(),
                file,
            }
        }

        fn source(&mut self) -> &mut AudioSourceComponent {
            match &mut self.world.actors[0].components[0].kind {
                ComponentKind::AudioSource(src) => src,
                _ => unreachable!(),
            }
        }

        /// Loudness (RMS) in the left and right ear over the next `ms` milliseconds.
        fn listen(&mut self, facing: Quat, ms: usize) -> (f32, f32) {
            self.engine.update(&mut self.world, Vec3::ZERO, facing, true);
            let out = self.engine.render(48 * ms);
            let rms = |ear: usize| {
                let sum: f32 = out.chunks_exact(2).map(|f| f[ear] * f[ear]).sum();
                (sum / (48 * ms) as f32).sqrt()
            };
            (rms(0), rms(1))
        }

        fn place(&mut self, position: Vec3) {
            self.world.actors[0].root_transform.position = position;
        }
    }

    impl Drop for Stage {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.file);
        }
    }

    /// One second of a 440 Hz tone at half volume, mono, 16 bit.
    fn write_tone(path: &std::path::Path) {
        let samples: Vec<u8> = (0..SAMPLE_RATE)
            .flat_map(|i| {
                let phase = i as f32 / SAMPLE_RATE as f32 * 440.0 * std::f32::consts::TAU;
                ((phase.sin() * 16_384.0) as i16).to_le_bytes()
            })
            .collect();
        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + samples.len() as u32).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
        wav.extend_from_slice(&(SAMPLE_RATE * 2).to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(samples.len() as u32).to_le_bytes());
        wav.extend_from_slice(&samples);
        std::fs::write(path, wav).unwrap();
    }

    #[test]
    fn sound_comes_from_its_side_and_fades_with_distance() {
        let mut stage = Stage::new("side");
        stage.place(Vec3::new(5.0, 0.0, 0.0));
        stage.listen(Quat::IDENTITY, 100);
        let (left, right) = stage.listen(Quat::IDENTITY, 200);
        assert!(right > left * 2.0 && right > 0.1, "left {left}, right {right}");

        let turned = Quat::from_rotation_y(std::f32::consts::PI);
        stage.listen(turned, 100);
        let (left_turned, right_turned) = stage.listen(turned, 200);
        assert!(left_turned > right_turned * 2.0);

        stage.place(Vec3::new(20.0, 0.0, 0.0));
        stage.listen(Quat::IDENTITY, 100);
        let (_, far) = stage.listen(Quat::IDENTITY, 200);
        assert!(far > 0.0 && far < right * 0.1, "near {right}, far {far}");

        stage.place(Vec3::new(40.0, 0.0, 0.0));
        stage.listen(Quat::IDENTITY, 100);
        let (_, out_of_range) = stage.listen(Quat::IDENTITY, 200);
        assert!(out_of_range < 1e-3, "{out_of_range}");
    }

    #[test]
    fn menus_have_music_sounds_and_one_volume_for_all() {
        let mut stage = Stage::new("menu");
        stage.source().play_on_start = false;
        let file = stage.file.to_string_lossy().into_owned();
        stage.engine.set_music(Some((&file, 1.0)));
        stage.engine.render(48 * 1500);
        let (music, _) = stage.listen(Quat::IDENTITY, 500);
        assert!((music - 0.35).abs() < 0.02, "a tone at half volume: {music}");
        stage.engine.set_music(Some((&file, 1.0)));
        let (same, _) = stage.listen(Quat::IDENTITY, 100);
        assert!((same - music).abs() < 0.02, "it does not start again: {same}");

        stage.engine.set_master_volume(0.5);
        stage.listen(Quat::IDENTITY, 100);
        let (quieter, _) = stage.listen(Quat::IDENTITY, 200);
        assert!((quieter - music * 0.5).abs() < 0.02, "{quieter}");

        stage.engine.set_music(None);
        stage.engine.render(48 * 1200);
        assert!(stage.listen(Quat::IDENTITY, 100).0 < 1e-3);
        stage.engine.play_once(&file, 1.0);
        assert!(stage.listen(Quat::IDENTITY, 200).0 > 0.1);
        stage.engine.render(48 * 1000);
        assert!(stage.listen(Quat::IDENTITY, 100).0 < 1e-3, "only once");
    }

    #[test]
    fn stop_and_start_can_fade() {
        let mut stage = Stage::new("fade");
        stage.place(Vec3::new(0.0, 0.0, -2.0));
        stage.listen(Quat::IDENTITY, 100);
        let (full, _) = stage.listen(Quat::IDENTITY, 100);

        let source = stage.source();
        source.pending_stop = true;
        source.pending_fade = 0.4;
        let (early, _) = stage.listen(Quat::IDENTITY, 60);
        let (late, _) = stage.listen(Quat::IDENTITY, 200);
        assert!(early > full * 0.3, "cut off instead of fading: {full} -> {early}");
        assert!(late < early, "{early} -> {late}");
        stage.listen(Quat::IDENTITY, 200);
        let (after, _) = stage.listen(Quat::IDENTITY, 100);
        assert!(after < 1e-4, "still playing: {after}");

        let source = stage.source();
        source.pending_play = true;
        source.pending_fade = 0.4;
        let (rising, _) = stage.listen(Quat::IDENTITY, 60);
        stage.listen(Quat::IDENTITY, 400);
        let (risen, _) = stage.listen(Quat::IDENTITY, 100);
        assert!(rising < full * 0.3, "no fade in: {rising} of {full}");
        assert!((risen - full).abs() < full * 0.05, "{risen} of {full}");
    }

    #[test]
    fn a_voice_comes_from_its_player_and_walls_muffle_it() {
        use crate::voice::{VoiceSender, PACKET};
        let mut world = World::new("Voices");
        world.spawn_player_actor("Player", Vec3::ZERO);
        let friend = world.spawn_player_actor("Player_2", Vec3::new(4.0, 0.0, 0.0));
        world.is_playing = true;
        let mut engine = AudioEngine::new_offline();
        let mut sender = VoiceSender::new().unwrap();
        let mut time = 0usize;
        // Loudness left and right, and the share of high tones.
        let mut say = |world: &mut World, engine: &mut AudioEngine<OfflineBackend>| {
            let mut out = Vec::new();
            for _ in 0..40 {
                let piece: Vec<f32> = (0..PACKET)
                    .map(|i| {
                        let t = (time + i) as f32 / SAMPLE_RATE as f32 * std::f32::consts::TAU;
                        (t * 200.0).sin() * 0.2 + (t * 2600.0).sin() * 0.2
                    })
                    .collect();
                time += PACKET;
                for packet in sender.speak(&piece, true) {
                    engine.hear_voice(1, &packet);
                }
                engine.update(world, Vec3::ZERO, Quat::IDENTITY, true);
                out.extend(engine.render(PACKET));
            }
            let late = &out[out.len() / 2..];
            let ear = |side: usize| {
                let sum: f32 = late.iter().skip(side).step_by(2).map(|s| s * s).sum();
                (sum / (late.len() / 2) as f32).sqrt()
            };
            let high: f32 = late.windows(3).step_by(2).map(|w| (w[2] - w[0]).powi(2)).sum();
            let all: f32 = late.iter().step_by(2).map(|s| s * s).sum();
            (ear(0), ear(1), high / all.max(1e-9))
        };
        let (left, right, clear) = say(&mut world, &mut engine);
        assert!(right > 0.03 && right > left * 1.5, "left {left}, right {right}");

        let set = |world: &mut World, x: f32, volume, muffled, from_place| {
            let actor = world.find_actor_mut(friend).unwrap();
            actor.root_transform.position.x = x;
            for comp in &mut actor.components {
                if let ComponentKind::Player(player) = &mut comp.kind {
                    player.hearing = ad_world::Hearing {
                        volume,
                        muffled,
                        from_place,
                    };
                }
            }
        };
        set(&mut world, 4.0, Some(0.5), 1.0, true);
        let (_, _, behind_wall) = say(&mut world, &mut engine);
        assert!(behind_wall < clear * 0.25, "{behind_wall} of {clear}");
        set(&mut world, 4.0, Some(0.5), 0.0, false);
        let (left, right, _) = say(&mut world, &mut engine);
        assert!((left - right).abs() < 0.1 * right && right > 0.03, "{left} {right}");
        set(&mut world, 40.0, None, 0.0, true);
        let (left, right, _) = say(&mut world, &mut engine);
        assert!(left + right < 1e-3, "far away: {left} {right}");
        world.find_actor_mut(friend).unwrap().enabled = false;
        engine.update(&mut world, Vec3::ZERO, Quat::IDENTITY, true);
        assert!(engine.inner.as_ref().unwrap().voices.is_empty());
    }
}
