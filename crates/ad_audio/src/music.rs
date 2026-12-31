//! Long pieces that loop in the background. They are decoded while they play: a whole song at
//! once would stop the game for a moment and fill a hundred megabytes.

use std::io::Cursor;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;

use kira::info::Info;
use kira::interpolate_frame;
use kira::sound::{Sound, SoundData};
use kira::Frame;
use symphonia::core::codecs::audio::AudioDecoder;
use symphonia::core::codecs::CodecParameters;
use symphonia::core::formats::{FormatReader, TrackType};
use symphonia::core::io::MediaSourceStream;

/// Seconds it takes to come and to go.
const FADE: f32 = 1.0;
/// Seconds until another volume is reached, so that there is no click.
const STEP: f32 = 0.01;
/// Damaged places in a row that are left out before the piece is given up.
const MOST_DAMAGED: u32 = 50;

/// Reads a file from the start to the end and tells when it is there.
struct Reader {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    track: u32,
    rate: u32,
}

impl Reader {
    fn open(bytes: Arc<[u8]>) -> Result<Self, String> {
        let source = MediaSourceStream::new(Box::new(Cursor::new(bytes)), Default::default());
        let format = symphonia::default::get_probe()
            .probe(
                &Default::default(),
                source,
                Default::default(),
                Default::default(),
            )
            .map_err(|e| e.to_string())?;
        let track = format
            .default_track(TrackType::Audio)
            .ok_or("there is no sound in it")?;
        let Some(CodecParameters::Audio(codec)) = track.codec_params.as_ref() else {
            return Err("unknown kind of sound".into());
        };
        let rate = codec.sample_rate.filter(|rate| *rate > 0);
        let decoder = symphonia::default::get_codecs()
            .make_audio_decoder(codec, &Default::default())
            .map_err(|e| e.to_string())?;
        Ok(Self {
            track: track.id,
            rate: rate.ok_or("unknown sample rate")?,
            decoder,
            format,
        })
    }

    /// The next few hundredths of a second. False: that was all.
    fn more(&mut self, samples: &mut Vec<f32>, frames: &mut Vec<Frame>) -> bool {
        frames.clear();
        let mut damaged = 0;
        while damaged < MOST_DAMAGED {
            let packet = match self.format.next_packet() {
                Ok(Some(packet)) if packet.track_id == self.track => packet,
                Ok(Some(_)) => continue,
                Ok(None) | Err(_) => return false,
            };
            let Ok(sound) = self.decoder.decode(&packet) else {
                damaged += 1;
                continue;
            };
            let channels = sound.num_planes();
            if channels == 0 || sound.frames() == 0 {
                continue;
            }
            sound.copy_to_vec_interleaved(samples);
            frames.extend(samples.chunks_exact(channels).map(|all| match all {
                [one] => Frame::from_mono(*one),
                [left, right, ..] => Frame::new(*left, *right),
                [] => Frame::ZERO,
            }));
            return true;
        }
        false
    }
}

struct Wishes {
    /// Loudness as the bits of an `f32`.
    volume: AtomicU32,
    stop: AtomicBool,
}

/// Turns a piece that plays louder and quieter, and off.
pub struct MusicHandle(Arc<Wishes>);

impl MusicHandle {
    /// 1 is as loud as in the file.
    pub fn set_volume(&self, volume: f32) {
        let volume = volume.clamp(0.0, 4.0);
        self.0.volume.store(volume.to_bits(), Ordering::Relaxed);
    }

    /// It fades out.
    pub fn stop(self) {
        self.0.stop.store(true, Ordering::Relaxed);
    }
}

/// A file that is ready to play again and again.
pub struct Music {
    bytes: Arc<[u8]>,
    reader: Reader,
    volume: f32,
}

impl Music {
    pub fn new(bytes: Vec<u8>, volume: f32) -> Result<Self, String> {
        let bytes: Arc<[u8]> = bytes.into();
        let reader = Reader::open(bytes.clone())?;
        Ok(Self {
            bytes,
            reader,
            volume,
        })
    }
}

impl SoundData for Music {
    type Error = std::convert::Infallible;
    type Handle = MusicHandle;

    fn into_sound(self) -> Result<(Box<dyn Sound>, MusicHandle), Self::Error> {
        let handle = MusicHandle(Arc::new(Wishes {
            volume: AtomicU32::default(),
            stop: AtomicBool::new(false),
        }));
        handle.set_volume(self.volume);
        let sound = Playing {
            bytes: self.bytes,
            reader: Some(self.reader),
            wishes: handle.0.clone(),
            samples: Vec::new(),
            frames: Vec::new(),
            at: 0,
            window: [Frame::ZERO; 4],
            position: 0.0,
            volume: handle_volume(&handle.0),
            fade: 0.0,
        };
        Ok((Box::new(sound), handle))
    }
}

fn handle_volume(wishes: &Wishes) -> f32 {
    f32::from_bits(wishes.volume.load(Ordering::Relaxed))
}

struct Playing {
    bytes: Arc<[u8]>,
    /// None: it cannot be read any further.
    reader: Option<Reader>,
    wishes: Arc<Wishes>,
    samples: Vec<f32>,
    /// What was decoded last, and how much of it is played.
    frames: Vec<Frame>,
    at: usize,
    /// The sound card's moments lie between those of the file: the four around the current one.
    window: [Frame; 4],
    position: f64,
    volume: f32,
    fade: f32,
}

impl Playing {
    fn next(&mut self) -> Frame {
        if self.at >= self.frames.len() {
            self.at = 0;
            let reader = self.reader.as_mut();
            if !reader.is_some_and(|r| r.more(&mut self.samples, &mut self.frames)) {
                // From the start again. A file without a single sound must not go round forever.
                self.reader = Reader::open(self.bytes.clone())
                    .ok()
                    .and_then(|mut r| r.more(&mut self.samples, &mut self.frames).then_some(r));
                if self.reader.is_none() {
                    self.frames.clear();
                    return Frame::ZERO;
                }
            }
        }
        self.at += 1;
        self.frames[self.at - 1]
    }
}

impl Sound for Playing {
    fn process(&mut self, out: &mut [Frame], dt: f64, _info: &Info) {
        let rate = self.reader.as_ref().map_or(0.0, |r| f64::from(r.rate));
        let wanted = handle_volume(&self.wishes);
        let way = if self.wishes.stop.load(Ordering::Relaxed) { -1.0 } else { 1.0 };
        for frame in out {
            self.position += dt * rate;
            while self.position >= 1.0 {
                self.position -= 1.0;
                self.window.rotate_left(1);
                self.window[3] = self.next();
            }
            let dt = dt as f32;
            self.fade = (self.fade + way * dt / FADE).clamp(0.0, 1.0);
            self.volume += (wanted - self.volume) * (dt / STEP).min(1.0);
            let [a, b, c, d] = self.window;
            let sound = interpolate_frame(a, b, c, d, self.position as f32);
            *frame = sound * (self.volume * self.fade);
        }
    }

    fn finished(&self) -> bool {
        self.reader.is_none() || self.fade <= 0.0 && self.wishes.stop.load(Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kira::info::MockInfoBuilder;

    /// A tenth of a second of rising numbers, in stereo.
    fn wav() -> Vec<u8> {
        let samples: Vec<u8> = (0..800i16).flat_map(|i| [i * 40, -i * 40]).flat_map(i16::to_le_bytes).collect();
        let mut file = b"RIFF".to_vec();
        file.extend((36 + samples.len() as u32).to_le_bytes());
        file.extend(b"WAVEfmt ");
        file.extend(16u32.to_le_bytes());
        for part in [1u16, 2] {
            file.extend(part.to_le_bytes());
        }
        file.extend(8000u32.to_le_bytes());
        file.extend(32000u32.to_le_bytes());
        for part in [4u16, 16] {
            file.extend(part.to_le_bytes());
        }
        file.extend(b"data");
        file.extend((samples.len() as u32).to_le_bytes());
        file.extend(samples);
        file
    }

    #[test]
    fn plays_round_and_round_gets_louder_and_stops() {
        let (mut sound, handle) = Music::new(wav(), 1.0).unwrap().into_sound().unwrap();
        let info = MockInfoBuilder::new().build();
        let mut out = vec![Frame::ZERO; 8000];
        // The first second fades in, then everything repeats every 800 frames.
        sound.process(&mut out, 1.0 / 8000.0, &info);
        sound.process(&mut out, 1.0 / 8000.0, &info);
        for i in 0..7000 {
            assert!((out[i].left - out[i + 800].left).abs() < 1e-3, "{i}");
            assert!((out[i].left + out[i].right).abs() < 1e-3, "{i}");
        }
        let top = |out: &[Frame]| out.iter().map(|f| f.left).fold(0.0, f32::max);
        assert!((top(&out) - 799.0 * 40.0 / 32768.0).abs() < 1e-2);
        handle.set_volume(0.5);
        sound.process(&mut out, 1.0 / 8000.0, &info);
        assert!((top(&out[4000..]) - 799.0 * 20.0 / 32768.0).abs() < 1e-2);
        handle.stop();
        assert!(!sound.finished());
        sound.process(&mut out, 1.0 / 8000.0, &info);
        sound.process(&mut out, 1.0 / 8000.0, &info);
        assert!(sound.finished());
    }

    #[test]
    fn what_is_no_music_is_refused() {
        assert!(Music::new(b"this is only a text".to_vec(), 1.0).is_err());
        let mut empty = wav();
        empty.truncate(44);
        if let Ok(music) = Music::new(empty, 1.0) {
            let (mut sound, _handle) = music.into_sound().unwrap();
            let mut out = vec![Frame::ZERO; 100];
            sound.process(&mut out, 1.0 / 8000.0, &MockInfoBuilder::new().build());
            assert!(sound.finished() && out.iter().all(|f| *f == Frame::ZERO));
        }
    }
}
