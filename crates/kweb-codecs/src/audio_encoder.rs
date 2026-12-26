//! Encodes sound: what `AudioEncoder` does. Opus and Vorbis, as in Firefox.

use std::sync::Arc;

use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_audio as gst_audio;

use crate::chain::{broken, element, set, Chain, Piece, Trouble};
use crate::guard::MOST_CHANNELS;
use crate::names::{first_of, AudioCodec};
use crate::sound::{SampleFormat, Sound};
use crate::video_decoder::Chunk;

/// Opus's own settings.
#[derive(Clone, Debug, PartialEq)]
pub struct OpusSettings {
    /// How much sound a packet holds, in microseconds.
    pub packet: u64,
    /// How much work goes into it, up to ten.
    pub complexity: u32,
    /// How many of a hundred packets get lost, for which it prepares.
    pub lost: u32,
    /// Whether packets hold a poor copy of the one before.
    pub spare: bool,
    /// Whether next to nothing is sent when there is nothing to hear.
    pub quiet: bool,
}

impl Default for OpusSettings {
    fn default() -> Self {
        Self { packet: 20_000, complexity: 9, lost: 0, spare: false, quiet: false }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AudioEncoderSettings {
    pub codec: String,
    pub rate: u32,
    pub channels: u32,
    /// Bits a second.
    pub bitrate: Option<u64>,
    pub constant: bool,
    pub opus: OpusSettings,
}

/// An encoded piece of sound.
#[derive(Debug)]
pub struct CodedSound {
    pub chunk: Chunk,
    /// With the first one: what a decoder must know.
    pub config: Option<SoundConfig>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SoundConfig {
    pub rate: u32,
    pub channels: u32,
    pub description: Option<Vec<u8>>,
}

pub struct AudioEncoder {
    settings: AudioEncoderSettings,
    codec: AudioCodec,
    /// What the codec takes, which may not be the page's rate.
    rate: u32,
    /// None after a flush: encoders end with one.
    line: Option<Line>,
    config: Option<SoundConfig>,
}

struct Line {
    chain: Chain,
    /// When the first sound was, by its own time, and how many frames there were since.
    first: Option<i64>,
    frames: u64,
    packets: u64,
    /// What Opus puts before the sound, in microseconds.
    ahead: i64,
}

impl AudioCodec {
    fn encoder(self) -> Option<&'static str> {
        first_of(match self {
            Self::Opus => &["opusenc"],
            Self::Vorbis => &["vorbisenc"],
            _ => return None,
        })
    }
}

impl AudioEncoderSettings {
    /// (Made on trial: what an encoder takes of rates, channels and bitrates only it knows.)
    pub fn can_encode(&self) -> bool {
        AudioEncoder::new(self.clone()).is_ok()
    }
}

impl AudioEncoder {
    pub fn new(settings: AudioEncoderSettings) -> Result<Self, Trouble> {
        let unsupported = || Trouble::Unsupported(format!("No encoder for {} with {} channels at {} Hz", settings.codec, settings.channels, settings.rate));
        let codec = AudioCodec::read(&settings.codec).filter(|codec| codec.encoder().is_some()).ok_or_else(unsupported)?;
        // (The rates are Firefox's bounds.)
        if !(1..=MOST_CHANNELS).contains(&settings.channels) || !(3000..=384_000).contains(&settings.rate) {
            return Err(unsupported());
        }
        let rate = match codec {
            AudioCodec::Opus => [8000, 12000, 16000, 24000].into_iter().find(|rate| *rate >= settings.rate).unwrap_or(48000),
            _ => settings.rate,
        };
        let mut encoder = Self { settings, codec, rate, line: None, config: None };
        encoder.line = Some(encoder.start()?);
        Ok(encoder)
    }

    fn start(&self) -> Result<Line, Trouble> {
        let settings = &self.settings;
        let name = self.codec.encoder().ok_or_else(|| Trouble::Unsupported("No encoder".into()))?;
        let encoder = element(name, &[])?;
        if self.codec == AudioCodec::Opus {
            let opus = &settings.opus;
            // (libopus's own idea of what is fair, which its element doesn't leave to it.)
            let fair = 60 * 1_000_000 / opus.packet.max(1) + u64::from(self.rate) * u64::from(settings.channels);
            let packet = if opus.packet == 2500 { "2".to_owned() } else { (opus.packet / 1000).to_string() };
            for (property, value) in [
                ("bitrate", settings.bitrate.unwrap_or(fair).clamp(6000, 510_000).to_string()),
                ("bitrate-type", if settings.constant { "cbr" } else { "vbr" }.to_owned()),
                ("frame-size", packet),
                ("complexity", opus.complexity.min(10).to_string()),
                ("packet-loss-percentage", opus.lost.min(100).to_string()),
                ("inband-fec", opus.spare.to_string()),
                ("dtx", opus.quiet.to_string()),
                ("audio-type", if opus.packet < 10_000 { "restricted-lowdelay" } else { "generic" }.to_owned()),
            ] {
                set(&encoder, property, &value);
            }
        } else if let Some(bitrate) = settings.bitrate {
            let bitrate = bitrate.min(250_001).to_string();
            set(&encoder, "bitrate", &bitrate);
            if settings.constant {
                set(&encoder, "min-bitrate", &bitrate);
                set(&encoder, "max-bitrate", &bitrate);
            }
        }
        let raw = |rate: u32| {
            let caps = gst::Caps::builder("audio/x-raw").field("rate", rate as i32).field("channels", settings.channels as i32);
            match settings.channels {
                1 | 2 => caps,
                // (Left, right, centre, rather than a bass.)
                3 => caps.field("channel-mask", gst::Bitmask::new(7)),
                channels => caps.field("channel-mask", gst::Bitmask::new(gst_audio::AudioChannelPosition::fallback_mask(channels))),
            }
        };
        let filter = element("capsfilter", &[])?;
        filter.set_property("caps", raw(self.rate).build());
        let elements = vec![element("audioconvert", &[])?, element("audioresample", &[])?, filter, encoder];
        let given = raw(settings.rate).field("format", "F32LE").field("layout", "interleaved").build();
        let coded = gst::Caps::new_empty_simple(if self.codec == AudioCodec::Opus { "audio/x-opus" } else { "audio/x-vorbis" });
        Ok(Line { chain: Chain::new(elements, given, &coded)?, first: None, frames: 0, packets: 0, ahead: 0 })
    }

    pub fn encode(&mut self, sound: &Sound, timestamp: i64) -> Result<Vec<CodedSound>, Trouble> {
        let (rate, channels) = (self.settings.rate, self.settings.channels);
        if sound.rate != rate as f32 || sound.channels != channels {
            return broken(format!("Sound with {} channels at {} Hz, not with {channels} at {rate} Hz", sound.channels, sound.rate));
        }
        if self.line.is_none() {
            self.line = Some(self.start()?);
        }
        let Some(line) = &mut self.line else { return broken("No encoder") };
        line.first.get_or_insert(timestamp);
        let mut samples = vec![0; Sound::size(SampleFormat::F32, sound.frames, channels).unwrap_or(0)];
        if !sound.copy_to(SampleFormat::F32, 0, 0..sound.frames, &mut samples) {
            return broken("Not enough samples");
        }
        // (One after the other, whatever their own times say: as in Firefox, only the first
        // one's counts.)
        let time = |frames: u64| gst::ClockTime::from_nseconds((u128::from(frames) * 1_000_000_000 / u128::from(rate)) as u64);
        let mut buffer = gst::Buffer::from_mut_slice(samples);
        if let Some(buffer) = buffer.get_mut() {
            buffer.set_pts(time(line.frames));
            buffer.set_duration(time(line.frames + u64::from(sound.frames)) - time(line.frames));
        }
        line.frames += u64::from(sound.frames);
        let pieces = line.chain.push(buffer)?;
        self.finish(pieces)
    }

    /// What is held back. The next sound starts anew.
    pub fn drain(&mut self) -> Result<Vec<CodedSound>, Trouble> {
        let Some(line) = self.line.take_if(|line| line.frames > 0) else { return Ok(Vec::new()) };
        let pieces = line.chain.drain()?;
        self.line = Some(line);
        let coded = self.finish(pieces);
        self.line = None;
        coded
    }

    fn finish(&mut self, pieces: Vec<Piece>) -> Result<Vec<CodedSound>, Trouble> {
        let mut coded = Vec::with_capacity(pieces.len());
        for piece in pieces {
            let Some(line) = &mut self.line else { break };
            // (Vorbis's headers come by themselves too.)
            if piece.buffer.flags().contains(gst::BufferFlags::HEADER) || piece.buffer.size() == 0 {
                continue;
            }
            let mut config = None;
            if line.packets == 0 {
                let headers = headers(&piece.caps);
                let description = match self.codec {
                    AudioCodec::Opus => headers.into_iter().next(),
                    _ => laced(&headers),
                };
                if let Some([low, high]) = description.as_deref().filter(|_| self.codec == AudioCodec::Opus).and_then(|head| head.get(10..12)) {
                    line.ahead = i64::from(u16::from_le_bytes([*low, *high])) * 1_000_000 / 48000;
                }
                let new = SoundConfig { rate: self.rate, channels: self.settings.channels, description };
                config = Some(new).filter(|new| self.config.as_ref() != Some(new));
                if config.is_some() {
                    self.config.clone_from(&config);
                }
            }
            let first = line.first.unwrap_or(0);
            let (timestamp, duration) = match self.codec {
                AudioCodec::Opus => {
                    let packet = self.settings.opus.packet;
                    let since = (line.packets.saturating_mul(packet) as i64).saturating_sub(line.ahead).max(0);
                    (first.saturating_add(since), Some(packet))
                }
                _ => {
                    let since = piece.buffer.pts().map_or(0, |time| time.useconds() as i64);
                    (first.saturating_add(since), piece.buffer.duration().map(|time| time.useconds()))
                }
            };
            line.packets += 1;
            let data = piece.buffer.map_readable().map_err(|error| Trouble::Broken(error.to_string()))?.to_vec();
            coded.push(CodedSound { chunk: Chunk { key: true, timestamp, duration, data: Arc::new(data) }, config });
        }
        Ok(coded)
    }
}

/// The headers that go before a stream, which its caps have.
fn headers(caps: &gst::CapsRef) -> Vec<Vec<u8>> {
    let Some(headers) = caps.structure(0).and_then(|caps| caps.get::<gst::Array>("streamheader").ok()) else { return Vec::new() };
    let bytes = |header: &gst::glib::SendValue| header.get::<gst::Buffer>().ok()?.map_readable().ok().map(|bytes| bytes.to_vec());
    headers.iter().filter_map(bytes).collect()
}

/// Vorbis's three headers in one, as WebCodecs has them.
fn laced(headers: &[Vec<u8>]) -> Option<Vec<u8>> {
    let [first, second, third, ..] = headers else { return None };
    let mut all = vec![2];
    for header in [first, second] {
        all.extend(std::iter::repeat_n(255, header.len() / 255));
        all.push((header.len() % 255) as u8);
    }
    for header in [first, second, third] {
        all.extend_from_slice(header);
    }
    Some(all)
}
