//! Voices on their way between players: small packets, a short queue against an uneven
//! network, and a sound that plays the queue. Nothing is ever written to disk.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use kira::info::Info;
use kira::sound::{Sound, SoundData};
use kira::Frame;
use opus_pure::{Application, OpusDecoder, OpusEncoder, MAX_PACKET_BYTES};

pub const RATE: u32 = 48_000;
/// Samples in one packet: 20 ms.
pub const PACKET: usize = 960;
/// Quiet packets that are still sent after a word, so that its end is not cut off.
const TAIL: u32 = 15;
/// Lost packets in a row that are covered up. After more, the speaker has paused.
const MOST_COVERED: u16 = 4;
/// So much must have arrived before playing starts, against stutter.
const HEAD_START: usize = PACKET * 3;
/// Longer queues mean that the voice lags behind: skip some of it.
const LONGEST_QUEUE: usize = PACKET * 14;

/// A numbered piece of somebody's voice.
#[derive(Debug, Clone, PartialEq)]
pub struct VoicePacket {
    pub number: u16,
    pub data: Vec<u8>,
}

/// Turns the microphone into packets.
pub struct VoiceSender {
    encoder: OpusEncoder,
    waiting: Vec<f32>,
    tail: u32,
    number: u16,
}

impl VoiceSender {
    pub fn new() -> Result<Self, String> {
        let mut encoder = OpusEncoder::new(RATE as i32, 1, Application::Voip)
            .map_err(|e| format!("voice encoder: {e}"))?;
        encoder.bitrate_bps = 24_000;
        Ok(Self {
            encoder,
            waiting: Vec::new(),
            tail: 0,
            number: 0,
        })
    }

    /// Takes new samples at [`RATE`] and returns what has to be sent. Silence is not sent.
    pub fn speak(&mut self, samples: &[f32], talking: bool) -> Vec<VoicePacket> {
        if talking {
            self.tail = TAIL;
        }
        self.waiting.extend_from_slice(samples);
        let mut packets = Vec::new();
        let mut bytes = [0u8; MAX_PACKET_BYTES];
        let mut at = 0;
        while self.waiting.len() - at >= PACKET {
            let piece = &self.waiting[at..at + PACKET];
            at += PACKET;
            if self.tail == 0 {
                continue;
            }
            self.tail -= 1;
            match self.encoder.encode(piece, PACKET, &mut bytes) {
                Ok(length) => {
                    self.number = self.number.wrapping_add(1);
                    packets.push(VoicePacket {
                        number: self.number,
                        data: bytes[..length].to_vec(),
                    });
                }
                Err(error) => log::warn!("Voice was not encoded: {error}"),
            }
        }
        self.waiting.drain(..at);
        packets
    }
}

/// Decoded samples between the game and the sound card.
#[derive(Default)]
struct Queue {
    samples: VecDeque<f32>,
    closed: bool,
}

/// Turns one speaker's packets back into sound.
pub struct VoiceReceiver {
    decoder: OpusDecoder,
    last: Option<u16>,
    /// The last of `hear_samples`.
    previous: f32,
    queue: Arc<Mutex<Queue>>,
}

impl VoiceReceiver {
    pub fn new() -> Result<Self, String> {
        Ok(Self {
            decoder: OpusDecoder::new(RATE as i32, 1).map_err(|e| format!("voice decoder: {e}"))?,
            last: None,
            previous: 0.0,
            queue: Arc::default(),
        })
    }

    /// The sound that plays what this receiver hears. It ends when the receiver is dropped.
    pub fn sound(&self) -> VoiceSound {
        VoiceSound {
            queue: self.queue.clone(),
            playing: false,
            waited: 0.0,
            position: 0.0,
            now: 0.0,
            next: 0.0,
            loudness: 0.0,
        }
    }

    pub fn hear(&mut self, packet: &VoicePacket) {
        let step = self.last.map_or(1, |last| packet.number.wrapping_sub(last));
        // Late or doubled: its place has already been played.
        if step == 0 || step > u16::MAX / 2 {
            return;
        }
        self.last = Some(packet.number);
        let mut samples = [0.0f32; PACKET];
        if step - 1 <= MOST_COVERED {
            for _ in 1..step {
                // Without data the decoder carries the voice on by itself.
                if let Ok(count) = self.decoder.decode(&[], PACKET, &mut samples) {
                    self.push(&samples[..count.min(PACKET)]);
                }
            }
        }
        match self.decoder.decode(&packet.data, PACKET, &mut samples) {
            Ok(count) => self.push(&samples[..count.min(PACKET)]),
            Err(error) => log::debug!("Unreadable piece of voice: {error}"),
        }
    }

    /// Plays samples that are not packets, at any rate.
    pub fn hear_samples(&mut self, rate: u32, samples: &[f32]) {
        let rate = rate.clamp(8_000, RATE);
        let mut previous = self.previous;
        let step = f64::from(rate) / f64::from(RATE);
        let mut at = 0.0f64;
        let mut out = Vec::with_capacity(samples.len() * (RATE / rate) as usize + 1);
        for &sample in samples {
            while at < 1.0 {
                out.push(previous + (sample - previous) * at as f32);
                at += step;
            }
            at -= 1.0;
            previous = sample;
        }
        self.previous = previous;
        self.push(&out);
    }

    fn push(&self, samples: &[f32]) {
        if let Ok(mut queue) = self.queue.lock() {
            queue.samples.extend(samples.iter().map(|s| s.clamp(-1.0, 1.0)));
            if queue.samples.len() > LONGEST_QUEUE {
                let late = queue.samples.len() - HEAD_START;
                queue.samples.drain(..late);
            }
        }
    }
}

impl Drop for VoiceReceiver {
    fn drop(&mut self) {
        if let Ok(mut queue) = self.queue.lock() {
            queue.closed = true;
        }
    }
}

/// Plays a queue of samples at whatever rate the sound card runs.
pub struct VoiceSound {
    queue: Arc<Mutex<Queue>>,
    playing: bool,
    /// Seconds spent waiting for a head start.
    waited: f64,
    /// How far between two samples the sound card is.
    position: f64,
    now: f32,
    next: f32,
    /// Fades in and out, so that starting and running dry do not click.
    loudness: f32,
}

impl SoundData for VoiceSound {
    type Error = ();
    type Handle = ();

    fn into_sound(self) -> Result<(Box<dyn Sound>, ()), ()> {
        Ok((Box::new(self), ()))
    }
}

impl Sound for VoiceSound {
    fn process(&mut self, out: &mut [Frame], dt: f64, _info: &Info) {
        // The game holds the lock only for a moment. Better a tiny gap than a stuck sound card.
        let Ok(mut queue) = self.queue.try_lock() else {
            out.fill(Frame::ZERO);
            return;
        };
        for frame in out {
            if !self.playing {
                let some = !queue.samples.is_empty();
                self.waited = if some { self.waited + dt } else { 0.0 };
                // The end of a sentence may be shorter than a head start.
                self.playing = queue.samples.len() >= HEAD_START || self.waited > 0.1;
            }
            if self.playing {
                self.position += dt * f64::from(RATE);
                while self.position >= 1.0 {
                    self.position -= 1.0;
                    self.now = self.next;
                    match queue.samples.pop_front() {
                        Some(sample) => self.next = sample,
                        None => {
                            self.next = 0.0;
                            self.playing = false;
                            self.waited = 0.0;
                        }
                    }
                }
            }
            let wanted = if self.playing { 1.0 } else { 0.0 };
            self.loudness += (wanted - self.loudness) * (dt as f32 * 400.0).min(1.0);
            let sample = self.now + (self.next - self.now) * self.position as f32;
            *frame = Frame::from_mono(sample * self.loudness);
        }
    }

    fn finished(&self) -> bool {
        self.queue
            .try_lock()
            .is_ok_and(|queue| queue.closed && queue.samples.is_empty())
    }
}

/// Changes samples from the microphone's rate to [`RATE`].
#[derive(Debug, Default)]
pub struct Resampler {
    position: f64,
    last: f32,
}

impl Resampler {
    pub fn convert(&mut self, from: u32, samples: &[f32]) -> Vec<f32> {
        if from == RATE {
            return samples.to_vec();
        }
        let step = f64::from(from) / f64::from(RATE);
        let mut out = Vec::with_capacity((samples.len() as f64 / step) as usize + 1);
        for &sample in samples {
            while self.position < 1.0 {
                out.push(self.last + (sample - self.last) * self.position as f32);
                self.position += step;
            }
            self.position -= 1.0;
            self.last = sample;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A hum with overtones that swells like syllables.
    fn voice(seconds: f32) -> Vec<f32> {
        (0..(seconds * RATE as f32) as usize)
            .map(|i| {
                let t = i as f32 / RATE as f32;
                let tone: f32 = (1..6)
                    .map(|k| (t * 170.0 * k as f32 * std::f32::consts::TAU).sin() / k as f32)
                    .sum();
                tone * 0.2 * (0.6 + 0.4 * (t * 25.0).sin())
            })
            .collect()
    }

    fn rms(samples: &[f32]) -> f32 {
        (samples.iter().map(|s| s * s).sum::<f32>() / samples.len().max(1) as f32).sqrt()
    }

    fn play(sound: &mut VoiceSound, seconds: f32, rate: u32) -> Vec<f32> {
        let mut out = vec![Frame::ZERO; (seconds * rate as f32) as usize];
        let info = kira::info::MockInfoBuilder::new().build();
        for chunk in out.chunks_mut(256) {
            sound.process(chunk, 1.0 / f64::from(rate), &info);
        }
        out.iter().map(|f| f.left).collect()
    }

    #[test]
    fn a_voice_survives_a_bad_network() {
        let mut sender = VoiceSender::new().unwrap();
        let packets = sender.speak(&voice(2.0), true);
        // Only the tail follows once nobody talks.
        assert_eq!(packets.len(), TAIL as usize);
        let mut packets = packets;
        for piece in voice(2.0).chunks(700) {
            packets.extend(sender.speak(piece, true));
        }
        assert!(packets.len() > 95, "{}", packets.len());
        let bytes: usize = packets.iter().map(|p| p.data.len()).sum();
        assert!(bytes / packets.len() < 110, "{} bytes each", bytes / packets.len());

        let mut receiver = VoiceReceiver::new().unwrap();
        let mut sound = receiver.sound();
        let mut heard = Vec::new();
        for (i, packet) in packets.iter().enumerate() {
            // Every ninth is lost, some come twice, and they arrive in bursts.
            if i % 9 != 4 {
                receiver.hear(packet);
            }
            if i % 7 == 0 {
                receiver.hear(packet);
            }
            if i % 2 == 1 {
                heard.extend(play(&mut sound, 0.04, 44_100));
            }
        }
        let middle = &heard[heard.len() / 4..];
        assert!((0.08..0.3).contains(&rms(middle)), "loudness {}", rms(middle));
        let quiet = middle.chunks(441).filter(|c| rms(c) < 0.01).count();
        assert!(quiet * 20 < middle.len() / 441, "{quiet} gaps of 10 ms");
    }

    #[test]
    fn silence_is_not_sent_and_the_queue_never_lags_far_behind() {
        let mut sender = VoiceSender::new().unwrap();
        assert!(sender.speak(&vec![0.0; RATE as usize], false).is_empty());

        let mut receiver = VoiceReceiver::new().unwrap();
        let mut sound = receiver.sound();
        assert_eq!(rms(&play(&mut sound, 0.2, RATE)), 0.0);
        // Three seconds arrive at once after the network was stuck.
        for piece in voice(3.0).chunks(PACKET) {
            for packet in sender.speak(piece, true) {
                receiver.hear(&packet);
            }
        }
        assert!(receiver.queue.lock().unwrap().samples.len() <= LONGEST_QUEUE);
        play(&mut sound, 1.0, RATE);
        assert!(rms(&play(&mut sound, 0.2, RATE)) < 1e-4, "ends in silence");
        assert!(!sound.finished());
        drop(receiver);
        assert!(sound.finished());
    }

    #[test]
    fn other_microphones_keep_their_pitch() {
        let mut resampler = Resampler::default();
        let tone: Vec<f32> = (0..44_100).map(|i| (i as f32 / 44_100.0 * 440.0 * std::f32::consts::TAU).sin()).collect();
        let out: Vec<f32> = tone.chunks(441).flat_map(|c| resampler.convert(44_100, c)).collect();
        assert!((47_900..48_100).contains(&out.len()), "{}", out.len());
        let crossings = out.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
        assert!((438..=441).contains(&crossings), "{crossings} Hz");
    }
}
