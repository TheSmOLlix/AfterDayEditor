//! The player's microphone: how loud somebody speaks and, for the voice chat, the last moment of
//! sound. Nothing is ever written to disk.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

use crate::voice::Resampler;

/// Samples that wait to be taken, at most half a second. Older ones are thrown away.
type Heard = Arc<Mutex<VecDeque<f32>>>;

/// An open microphone. Dropping it switches the microphone off.
pub struct Microphone {
    heard: Heard,
    rate: u32,
    resampler: Resampler,
    /// Loudness of the last few milliseconds, as the bits of an `f32`.
    power: Arc<AtomicU32>,
    meter: Meter,
    _stream: cpal::Stream,
}

impl Microphone {
    /// Listens to the system's default microphone.
    pub fn open() -> Result<Self, String> {
        let device = cpal::default_host()
            .default_input_device()
            .ok_or("there is no microphone")?;
        let config = device.default_input_config().map_err(|e| e.to_string())?;
        let power = Arc::new(AtomicU32::new(0));
        let heard = Heard::default();
        let rate = config.sample_rate();
        let channels = usize::from(config.channels()).max(1);
        let ear = Ear {
            power: power.clone(),
            heard: heard.clone(),
            most: rate as usize / 2,
            channels,
        };
        let failed = |error: cpal::Error| log::warn!("Microphone: {error}");
        let format = config.sample_format();
        let config: cpal::StreamConfig = config.into();
        let stream = match format {
            cpal::SampleFormat::F32 => device.build_input_stream(
                config,
                move |data: &[f32], _: &_| ear.hear(data.iter().copied()),
                failed,
                None,
            ),
            cpal::SampleFormat::I16 => device.build_input_stream(
                config,
                move |data: &[i16], _: &_| ear.hear(data.iter().map(|v| f32::from(*v) / 32768.0)),
                failed,
                None,
            ),
            other => return Err(format!("sound format {other} is not supported")),
        }
        .map_err(|e| e.to_string())?;
        stream.play().map_err(|e| e.to_string())?;
        Ok(Self {
            heard,
            rate,
            resampler: Resampler::default(),
            power,
            meter: Meter::default(),
            _stream: stream,
        })
    }

    /// Loudness of the voice from 0 (quiet) to 1 (shouting). Call once per frame.
    pub fn level(&mut self, dt: f32) -> f32 {
        let rms = f32::from_bits(self.power.load(Ordering::Relaxed));
        self.meter.step(rms, dt)
    }

    /// What was said since the last call, at [`crate::voice::RATE`].
    pub fn take(&mut self) -> Vec<f32> {
        let samples: Vec<f32> = match self.heard.lock() {
            Ok(mut heard) => heard.drain(..).collect(),
            Err(_) => Vec::new(),
        };
        self.resampler.convert(self.rate, &samples)
    }
}

/// The part that lives on the sound card's thread.
struct Ear {
    power: Arc<AtomicU32>,
    heard: Heard,
    most: usize,
    channels: usize,
}

impl Ear {
    fn hear(&self, samples: impl Iterator<Item = f32>) {
        let mut heard = self.heard.lock().ok();
        let (mut sum, mut count, mut mix) = (0.0f32, 0usize, 0.0f32);
        for sample in samples {
            sum += sample * sample;
            count += 1;
            mix += sample;
            if count % self.channels == 0 {
                if let Some(heard) = &mut heard {
                    heard.push_back(mix / self.channels as f32);
                    if heard.len() > self.most {
                        heard.pop_front();
                    }
                }
                mix = 0.0;
            }
        }
        if count > 0 {
            let rms = (sum / count as f32).sqrt();
            self.power.store(rms.to_bits(), Ordering::Relaxed);
        }
    }
}

/// Turns the measured power into the loudness of a voice. Learns how noisy the room is.
#[derive(Debug, Default)]
struct Meter {
    /// Decibels of the quiet room. `None` until something was heard.
    room: Option<f32>,
    level: f32,
}

impl Meter {
    fn step(&mut self, rms: f32, dt: f32) -> f32 {
        let decibels = 20.0 * rms.max(1e-5).log10();
        // Follows silence quickly and a lasting hum slowly. Speech has pauses.
        let room = self.room.unwrap_or(-50.0);
        let follow = if decibels < room { 4.0 } else { 0.05 };
        let room = (room + (decibels - room) * (follow * dt).min(1.0)).clamp(-75.0, -32.0);
        self.room = Some(room);
        let quietest = (room + 12.0).max(-46.0);
        let loudest = quietest.max(-34.0) + 26.0;
        let now = ((decibels - quietest) / (loudest - quietest)).clamp(0.0, 1.0);
        // Up at once, down gently, so that the bar can be read.
        self.level = if now > self.level {
            self.level + (now - self.level) * (30.0 * dt).min(1.0)
        } else {
            (self.level - 1.8 * dt).max(now)
        };
        self.level
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn amplitude(decibels: f32) -> f32 {
        10.0f32.powf(decibels / 20.0)
    }

    fn after(meter: &mut Meter, decibels: f32, seconds: f32) -> f32 {
        let mut level = 0.0;
        for _ in 0..(seconds * 60.0) as usize {
            level = meter.step(amplitude(decibels), 1.0 / 60.0);
        }
        level
    }

    #[test]
    fn stereo_becomes_one_voice_and_old_sound_is_dropped() {
        let ear = Ear {
            power: Arc::default(),
            heard: Heard::default(),
            most: 100,
            channels: 2,
        };
        ear.hear([0.2, 0.4].into_iter().cycle().take(20));
        let heard: Vec<f32> = ear.heard.lock().unwrap().iter().copied().collect();
        assert_eq!(heard.len(), 10);
        assert!(heard.iter().all(|s| (s - 0.3).abs() < 1e-6));
        ear.hear(std::iter::repeat_n(0.5, 1000));
        assert_eq!(ear.heard.lock().unwrap().len(), 100);
        assert!((f32::from_bits(ear.power.load(Ordering::Relaxed)) - 0.5).abs() < 1e-3);
    }

    #[test]
    fn silence_talk_and_shouting_are_told_apart() {
        let mut meter = Meter::default();
        assert_eq!(after(&mut meter, -62.0, 2.0), 0.0);
        let whisper = after(&mut meter, -40.0, 0.4);
        let talk = after(&mut meter, -26.0, 0.4);
        let shout = after(&mut meter, -9.0, 0.4);
        assert!(whisper < 0.25 && whisper < talk, "{whisper}");
        assert!((0.3..0.8).contains(&talk), "{talk}");
        assert!(shout > 0.95, "{shout}");
        assert_eq!(after(&mut meter, -62.0, 1.0), 0.0);
    }

    #[test]
    fn a_noisy_fan_is_not_a_voice_and_no_microphone_is_silence() {
        let mut meter = Meter::default();
        after(&mut meter, -40.0, 60.0);
        assert!(after(&mut meter, -40.0, 1.0) < 0.05);
        assert!(after(&mut meter, -16.0, 0.4) > 0.4);
        assert_eq!(Meter::default().step(0.0, 0.1), 0.0);
    }
}
