//! Sound chunks to samples: floating-point numbers, each moment's channels together, as
//! Firefox gives them for every codec.

use std::sync::Arc;

use gstreamer as gst;
use gstreamer_audio as gst_audio;

use crate::chain::{broken, element, Chain, Piece, Shared, Trouble};
use crate::guard::{vorbis_refused, MOST_CHANNELS, MOST_RATE};
use crate::names::{ready, AudioCodec, Pcm};
use crate::sound::{Sample, SampleFormat, Sound};
use crate::video_decoder::Chunk;

/// Settings of a decoder, as the page gave them.
#[derive(Clone, Debug, Default)]
pub struct AudioDecoderSettings {
    pub codec: String,
    pub rate: u32,
    pub channels: u32,
    pub description: Option<Vec<u8>>,
}

/// Sound out of a decoder.
pub struct Heard {
    pub sound: Sound,
    pub timestamp: i64,
}

pub struct AudioDecoder {
    codec: AudioCodec,
    settings: AudioDecoderSettings,
    /// None for codecs that need none; or AAC's before its first chunk, which shows how it is packed.
    chain: Option<Chain>,
    /// Buffers that go before the first chunk.
    headers: Vec<Vec<u8>>,
    /// Frames at the beginning that are the codec's own, and are not given on.
    skip: usize,
    /// What Opus's header says the samples are to be multiplied with.
    gain: f32,
    /// Where the sound goes on that comes after the last chunk.
    next: i64,
    /// AAC's settings as its chunks' own headers say them (ADTS).
    adts: bool,
}

/// Opus always comes out like this.
const OPUS_RATE: u32 = 48000;

fn unsupported<T>(what: impl Into<String>) -> Result<T, Trouble> {
    Err(Trouble::Unsupported(what.into()))
}

impl AudioDecoder {
    pub fn new(settings: AudioDecoderSettings) -> Result<Self, Trouble> {
        let Some(codec) = AudioCodec::read(&settings.codec) else { return unsupported(format!("No decoder for {}", settings.codec)) };
        if !matches!(codec, AudioCodec::Plain(_)) && !ready() {
            return unsupported("No GStreamer");
        }
        if settings.channels == 0 || settings.channels > 256 || settings.rate == 0 {
            return unsupported("No such sound");
        }
        let mut decoder = Self { codec, chain: None, headers: Vec::new(), skip: 0, gain: 1., next: 0, adts: false, settings };
        let description = decoder.settings.description.clone().filter(|bytes| !bytes.is_empty());
        let caps = match codec {
            AudioCodec::Plain(_) => return Ok(decoder),
            AudioCodec::Aac => match description {
                Some(description) => aac_caps(&description, decoder.settings.rate, decoder.settings.channels),
                None => {
                    codec.decoder().ok_or_else(|| Trouble::Unsupported("No decoder for AAC".into()))?;
                    return Ok(decoder);
                }
            },
            AudioCodec::Opus => decoder.opus(description.as_deref())?,
            AudioCodec::Vorbis => {
                let Some(headers) = description.as_deref().and_then(laced) else { return unsupported("Vorbis needs its headers") };
                if let Some(why) = vorbis_refused(&headers[0]) {
                    return unsupported(why);
                }
                // (GStreamer takes the rate for a number with a sign, can't name the sound then, and divides by zero.)
                if headers[0].get(12..16).is_none_or(|rate| !(1..=MOST_RATE).contains(&u32::from_le_bytes([rate[0], rate[1], rate[2], rate[3]]))) {
                    return unsupported("Vorbis with no such rate");
                }
                decoder.headers = headers;
                gst::Caps::new_empty_simple("audio/x-vorbis")
            }
            AudioCodec::Flac => {
                // ("fLaC", then the stream's header, a block of 34 bytes after its own head of four.)
                let Some(header) = description.filter(|bytes| bytes.starts_with(b"fLaC") && bytes.len() >= 42) else {
                    return unsupported("FLAC needs its header");
                };
                let streaminfo = [&b"\x7fFLAC\x01\x00\x00\x00"[..], &header[..42]].concat();
                let word = u32::from_be_bytes([header[18], header[19], header[20], header[21]]);
                let builder =
                    gst::Caps::builder("audio/x-flac").field("framed", true).field("rate", (word >> 12) as i32).field("channels", (word >> 9 & 7) as i32 + 1);
                builder.field("streamheader", gst::Array::new([gst::Buffer::from_slice(streaminfo)])).build()
            }
            AudioCodec::Mp3 => gst::Caps::builder("audio/mpeg").field("mpegversion", 1i32).field("layer", 3i32).field("parsed", true).build(),
        };
        decoder.start(caps)?;
        Ok(decoder)
    }

    fn start(&mut self, caps: gst::Caps) -> Result<(), Trouble> {
        let Some(factory) = self.codec.decoder() else { return unsupported(format!("No decoder for {}", self.settings.codec)) };
        let mut wanted = gst::Caps::builder("audio/x-raw");
        if self.codec == AudioCodec::Opus {
            wanted = wanted.field("rate", OPUS_RATE as i32);
        }
        let chain = Chain::new(vec![element(factory, &[("plc", "false")])?], caps, &wanted.build())?;
        for header in &self.headers {
            let mut buffer = gst::Buffer::from_slice(header.clone());
            if let Some(buffer) = buffer.get_mut() {
                buffer.set_flags(gst::BufferFlags::HEADER);
            }
            chain.push(buffer).map_err(|trouble| Trouble::Unsupported(trouble.to_string()))?;
        }
        self.chain = Some(chain);
        Ok(())
    }

    /// Opus's settings: from its header (RFC 7845, 5.1), or without one as usual.
    fn opus(&mut self, header: Option<&[u8]>) -> Result<gst::Caps, Trouble> {
        let word = |header: &[u8], at: usize| u16::from_le_bytes([header[at], header[at + 1]]);
        let mut channels = self.settings.channels;
        let caps = gst::Caps::builder("audio/x-opus").field("rate", OPUS_RATE as i32);
        let mut family = (0u8, 1u8, 0u8, Vec::new());
        match header {
            Some(header) if header.starts_with(b"OpusHead") && header.len() >= 19 => {
                channels = u32::from(header[9]);
                self.skip = usize::from(word(header, 10));
                self.gain = 10f32.powf(f32::from(word(header, 16) as i16) / (20. * 256.));
                family.0 = header[18];
                if family.0 != 0 {
                    let Some(map) = header.get(21..21 + channels as usize) else { return unsupported("Opus's header is too short") };
                    (family.1, family.2, family.3) = (header[19], header[20], map.to_vec());
                }
            }
            // (A few bytes alone are how much to skip.)
            Some(header) if header.len() >= 10 && !header.starts_with(b"OpusHead") => return unsupported("No Opus header"),
            _ if channels > 2 => return unsupported("Opus with so many channels needs its header"),
            _ => {}
        }
        if channels == 0 || channels > MOST_CHANNELS || (family.0 == 0 && channels > 2) {
            return unsupported("No such Opus");
        }
        if family.0 == 0 {
            (family.1, family.2) = (1, (channels - 1) as u8);
        }
        let mut caps = caps
            .field("channels", channels as i32)
            .field("channel-mapping-family", i32::from(family.0))
            .field("stream-count", i32::from(family.1))
            .field("coupled-count", i32::from(family.2));
        if !family.3.is_empty() {
            caps = caps.field("channel-mapping", gst::Array::new(family.3.iter().map(|channel| i32::from(*channel))));
        }
        Ok(caps.build())
    }

    pub fn decode(&mut self, chunk: &Chunk) -> Result<Vec<Heard>, Trouble> {
        if chunk.data.is_empty() {
            return broken("A chunk without data");
        }
        self.next = chunk.timestamp;
        if let AudioCodec::Plain(kind) = self.codec {
            return self.plain(kind, chunk);
        }
        let mut data = chunk.data.clone();
        if self.codec == AudioCodec::Aac {
            if self.chain.is_none() {
                let found = Adts::read(&data);
                self.adts = found.is_some();
                let config = found.map(|header| header.config()).unwrap_or_else(|| aac_config(2, self.settings.rate, self.settings.channels));
                self.start(aac_caps(&config, self.settings.rate, self.settings.channels))?;
            }
            if self.adts {
                let Some(header) = Adts::read(&data).filter(|header| header.size < data.len()) else { return broken("A chunk without its ADTS header") };
                data = Arc::new(data[header.size..].to_vec());
            }
        }
        // (Without it the decoder would look for the next one, and say nothing.)
        if self.codec == AudioCodec::Flac && !matches!(data[..], [0xff, second, ..] if second & 0xfc == 0xf8) {
            return broken("Not a FLAC frame");
        }
        // (FFmpeg reads what comes as MP3 as layers I and II too, and past its end to check a damaged one's sum.)
        if self.codec == AudioCodec::Mp3 {
            match mp3_frames(&data) {
                0 => return broken("Not an MP3 frame"),
                size if size < data.len() => data = Arc::new(data[..size].to_vec()),
                _ => {}
            }
        }
        // (Nor may new headers come as chunks, which the decoders would start anew with.)
        let header = match self.codec {
            AudioCodec::Vorbis => data[0] & 1 == 1,
            AudioCodec::Opus => data.starts_with(b"OpusHead") || data.starts_with(b"OpusTags"),
            _ => false,
        };
        if header {
            return broken("A header, not sound");
        }
        let Some(chain) = &self.chain else { return broken("No decoder") };
        let pieces = chain.push(gst::Buffer::from_slice(Shared(data)))?;
        self.finish(pieces)
    }

    pub fn drain(&mut self) -> Result<Vec<Heard>, Trouble> {
        let Some(chain) = &self.chain else { return Ok(Vec::new()) };
        let pieces = chain.drain()?;
        self.finish(pieces)
    }

    fn finish(&mut self, pieces: Vec<Piece>) -> Result<Vec<Heard>, Trouble> {
        let mut heard = Vec::with_capacity(pieces.len());
        for piece in pieces {
            let failed = || Trouble::Broken(format!("No sound: {}", piece.caps));
            let info = gst_audio::AudioInfo::from_caps(&piece.caps).map_err(|_| failed())?;
            let buffer = gst_audio::AudioBuffer::from_buffer_readable(piece.buffer, &info).map_err(|_| failed())?;
            let (channels, frames) = (info.channels() as usize, buffer.n_samples());
            let mut samples = floats(&buffer, channels, frames).ok_or_else(failed)?;
            let skipped = self.skip.min(frames);
            self.skip -= skipped;
            samples.drain(..skipped * channels);
            if self.gain != 1. {
                samples.iter_mut().for_each(|sample| *sample *= self.gain);
            }
            heard.extend(self.heard(samples, info.rate(), channels as u32));
        }
        Ok(heard)
    }

    fn heard(&mut self, samples: Vec<f32>, rate: u32, channels: u32) -> Option<Heard> {
        let frames = samples.len() / channels.max(1) as usize;
        let sound = Sound::new(SampleFormat::F32, rate as f32, u32::try_from(frames).ok()?, channels, Arc::new(Floats(samples)))?;
        let timestamp = self.next;
        self.next = timestamp.saturating_add(sound.duration() as i64);
        Some(Heard { sound, timestamp })
    }

    fn plain(&mut self, kind: Pcm, chunk: &Chunk) -> Result<Vec<Heard>, Trouble> {
        let channels = self.settings.channels as usize;
        let size = match kind {
            Pcm::U8 | Pcm::Ulaw | Pcm::Alaw => 1,
            Pcm::S16 => 2,
            Pcm::S24 => 3,
            Pcm::S32 | Pcm::F32 => 4,
        };
        // (Whole frames only: what is over at the end is left out.)
        let count = chunk.data.len() / (size * channels) * channels;
        let samples = chunk.data.chunks_exact(size).take(count).map(|bytes| match kind {
            Pcm::U8 => Sample::U8.to_float(bytes),
            Pcm::S16 => Sample::S16.to_float(bytes),
            Pcm::S24 => Sample::S32.to_float(&[0, bytes[0], bytes[1], bytes[2]]),
            Pcm::S32 => Sample::S32.to_float(bytes),
            Pcm::F32 => Sample::F32.to_float(bytes),
            Pcm::Ulaw => Sample::S16.to_float(&ulaw(bytes[0]).to_le_bytes()),
            Pcm::Alaw => Sample::S16.to_float(&alaw(bytes[0]).to_le_bytes()),
        });
        let samples = samples.collect();
        Ok(self.heard(samples, self.settings.rate, channels as u32).into_iter().collect())
    }
}

/// Samples as the bytes that an `AudioData` has.
struct Floats(Vec<f32>);

impl AsRef<[u8]> for Floats {
    fn as_ref(&self) -> &[u8] {
        // SAFETY: numbers are bytes, so many each, and shared as long as they are borrowed.
        unsafe { std::slice::from_raw_parts(self.0.as_ptr().cast(), size_of_val(self.0.as_slice())) }
    }
}

/// A decoder's samples as numbers from -1 to 1, each moment's channels together.
fn floats(buffer: &gst_audio::AudioBuffer<gst_audio::audio_buffer::Readable>, channels: usize, frames: usize) -> Option<Vec<f32>> {
    use gst_audio::AudioFormat as F;
    let format = buffer.format();
    let size = (buffer.info().width() / 8) as usize;
    let read = |bytes: &[u8]| -> f32 {
        let word = |at: usize| bytes[at];
        match format {
            F::S8 => f32::from(bytes[0] as i8) / 128.,
            F::U8 => (f32::from(bytes[0]) - 128.) / 128.,
            F::S16le => f32::from(i16::from_le_bytes([word(0), word(1)])) / 32768.,
            F::S2432le => (i32::from_le_bytes([0, word(0), word(1), word(2)]) >> 8) as f32 / 8_388_608.,
            F::S32le => i32::from_le_bytes([word(0), word(1), word(2), word(3)]) as f32 / 2_147_483_648.,
            F::F32le => f32::from_le_bytes([word(0), word(1), word(2), word(3)]),
            _ => f64::from_le_bytes([word(0), word(1), word(2), word(3), word(4), word(5), word(6), word(7)]) as f32,
        }
    };
    if !matches!(format, F::S8 | F::U8 | F::S16le | F::S2432le | F::S32le | F::F32le | F::F64le) || channels == 0 {
        return None;
    }
    let mut samples = vec![0.; frames * channels];
    if buffer.layout() == gst_audio::AudioLayout::Interleaved {
        for (sample, bytes) in samples.iter_mut().zip(buffer.plane_data(0).ok()?.chunks_exact(size)) {
            *sample = read(bytes);
        }
    } else {
        for channel in 0..channels {
            let plane = buffer.plane_data(channel as u32).ok()?;
            for (sample, bytes) in samples[channel..].iter_mut().step_by(channels).zip(plane.chunks_exact(size)) {
                *sample = read(bytes);
            }
        }
    }
    Some(samples)
}

/// How many of the bytes are frames of MPEG's layer III, one after the other. (The last may be cut off.)
fn mp3_frames(data: &[u8]) -> usize {
    const FIRST: [usize; 15] = [0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320];
    const SECOND: [usize; 15] = [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160];
    let size = |header: &[u8]| {
        let &[0xff, kind, bits, _, ..] = header else { return None };
        // (Version 1 with 1152 samples a frame; 2 and 2.5 with half of them.)
        let (kilobits, samples, slower) = match kind & 0xfe {
            0xfa => (FIRST, 144, 1),
            0xf2 => (SECOND, 72, 2),
            0xe2 => (SECOND, 72, 4),
            _ => return None,
        };
        let rate = [44100, 48000, 32000].get(usize::from(bits >> 2 & 3))? / slower;
        let kilobits = *kilobits.get(usize::from(bits >> 4)).filter(|kilobits| **kilobits > 0)?;
        Some(samples * kilobits * 1000 / rate + usize::from(bits >> 1 & 1))
    };
    let mut at = 0;
    while let Some(size) = data.get(at..).and_then(size) {
        at += size;
    }
    at.min(data.len())
}

/// ITU-T G.711.
fn ulaw(byte: u8) -> i16 {
    let byte = !byte;
    let size = ((i32::from(byte & 0xf) << 3) + 0x84) << (byte >> 4 & 7);
    (if byte & 0x80 != 0 { 0x84 - size } else { size - 0x84 }) as i16
}

fn alaw(byte: u8) -> i16 {
    let byte = byte ^ 0x55;
    let (segment, step) = (byte >> 4 & 7, i32::from(byte & 0xf) << 4);
    let size = if segment == 0 { step + 8 } else { (step + 0x108) << (segment - 1) };
    (if byte & 0x80 != 0 { size } else { -size }) as i16
}

/// Vorbis's three headers, as WebM and WebCodecs pack them: how many there are but one, the
/// sizes of all but the last (255 and 255 and … and less), then the headers.
fn laced(description: &[u8]) -> Option<Vec<Vec<u8>>> {
    if *description.first()? != 2 {
        return None;
    }
    let (mut at, mut sizes) = (1, [0usize; 2]);
    for size in &mut sizes {
        loop {
            let byte = *description.get(at)?;
            at += 1;
            *size += usize::from(byte);
            if byte < 255 {
                break;
            }
        }
    }
    let first = description.get(at..at.checked_add(sizes[0])?)?;
    at += sizes[0];
    let second = description.get(at..at.checked_add(sizes[1])?)?;
    let third = &description[at + sizes[1]..];
    let whole = |header: &[u8], kind: u8| header.len() > 7 && header[0] == kind && header[1..7] == *b"vorbis";
    (whole(first, 1) && whole(second, 3) && whole(third, 5)).then(|| vec![first.to_vec(), second.to_vec(), third.to_vec()])
}

const AAC_RATES: [u32; 13] = [96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350];

/// AAC's settings as its decoders take them (ISO/IEC 14496-3, 1.6.2.1).
fn aac_config(kind: u8, rate: u32, channels: u32) -> Vec<u8> {
    let channels = match channels {
        8 => 7,
        channels => channels.min(7) as u8,
    };
    match AAC_RATES.iter().position(|known| *known == rate) {
        Some(index) => vec![kind << 3 | index as u8 >> 1, (index as u8) << 7 | channels << 3],
        None => {
            let bits = u64::from(kind) << 35 | 15 << 31 | u64::from(rate & 0xff_ffff) << 7 | u64::from(channels) << 3;
            bits.to_be_bytes()[3..].to_vec()
        }
    }
}

fn aac_caps(config: &[u8], rate: u32, channels: u32) -> gst::Caps {
    gst::Caps::builder("audio/mpeg")
        .field("mpegversion", 4i32)
        .field("stream-format", "raw")
        .field("framed", true)
        .field("rate", rate.min(i32::MAX as u32) as i32)
        .field("channels", channels as i32)
        .field("codec_data", gst::Buffer::from_slice(config.to_vec()))
        .build()
}

/// The header of an AAC frame that has its own.
struct Adts {
    kind: u8,
    rate: u32,
    channels: u32,
    size: usize,
}

impl Adts {
    fn read(data: &[u8]) -> Option<Self> {
        if data.len() < 7 || data[0] != 0xff || data[1] & 0xf6 != 0xf0 {
            return None;
        }
        Some(Self {
            kind: (data[2] >> 6) + 1,
            rate: *AAC_RATES.get(usize::from(data[2] >> 2 & 0xf))?,
            channels: match (data[2] & 1) << 2 | data[3] >> 6 {
                7 => 8,
                channels => u32::from(channels),
            },
            size: if data[1] & 1 == 1 { 7 } else { 9 },
        })
    }

    fn config(&self) -> Vec<u8> {
        aac_config(self.kind, self.rate, self.channels)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn telephone_codes() {
        // (As ITU-T G.711's tables; bg/wcdec1.html's "ulaw" and "alaw".)
        assert_eq!([0u8, 1, 127, 128, 254].map(ulaw), [-32124, -31100, 0, 32124, 8]);
        assert_eq!([0u8, 1, 127, 128, 129].map(alaw), [-5504, -5248, -848, 5504, 5248]);
    }

    #[test]
    fn aac_settings() {
        assert_eq!(aac_config(2, 44100, 2), [0x12, 0x10]);
        assert_eq!(aac_config(2, 48000, 1), [0x11, 0x88]);
        let odd = aac_config(2, 12345, 2);
        assert_eq!((odd.len(), odd[0] >> 3, (odd[0] & 7) << 1 | odd[1] >> 7), (5, 2, 15));
        assert!(Adts::read(&[0xff, 0xf1, 0x50]).is_none());
    }

    #[test]
    fn only_layer_three_is_mp3() {
        // (64 kbit/s at 48000: 192 bytes.)
        let frame = [&[0xff, 0xfb, 0x54, 0xc4][..], &[0; 188]].concat();
        assert_eq!(mp3_frames(&frame), 192);
        assert_eq!(mp3_frames(&[&frame[..], &frame, &frame[..100]].concat()), 484);
        // Layer II, which ended the process, also behind another frame.
        assert_eq!(mp3_frames(&[&frame[..], &[0xff, 0xfc, 0x54, 0xc4]].concat()), 192);
        for other in [&[0xff, 0xfc, 0x54, 0xc4][..], &[0xff, 0xfb, 0xf4, 0xc4], &[0xff, 0xfb, 0x04, 0xc4], &[0xff, 0xfb, 0x5c, 0xc4], &[0xff, 0xfb, 0x54], &[0]]
        {
            assert_eq!(mp3_frames(other), 0);
        }
        // Version 2 and 2.5, with a byte more.
        assert_eq!(mp3_frames(&[&[0xff, 0xf3, 0x86, 0xc4][..], &[0; 900]].concat()), 72 * 64000 / 24000 + 1);
        assert_eq!(mp3_frames(&[&[0xff, 0xe3, 0x86, 0xc4][..], &[0; 900]].concat()), 72 * 64000 / 12000 + 1);
    }

    #[test]
    fn vorbis_with_a_negative_rate_is_refused() {
        let vorbis = |rate: u32| {
            let first = [&b"\x01vorbis\0\0\0\0\x01"[..], &rate.to_le_bytes(), &[0; 12], &[0xb8, 1]].concat();
            let description = [&[2, first.len() as u8, 8][..], &first, b"\x03vorbis\0\x05vorbis\0"].concat();
            match AudioDecoder::new(AudioDecoderSettings { codec: "vorbis".into(), rate: 48000, channels: 1, description: Some(description) }) {
                Err(Trouble::Unsupported(why)) => why,
                _ => String::new(),
            }
        };
        let refused = |rate| vorbis(rate).starts_with("Vorbis with");
        assert!(refused(0xe200_bb80) && refused(0) && !refused(48000));
    }

    #[test]
    fn too_many_channels_are_refused() {
        let opus = |channels: u8| {
            let mut head = b"OpusHead\x01".to_vec();
            head.extend([channels, 0, 0, 0x80, 0xbb, 0, 0, 0, 0, 255, channels, 0]);
            head.extend(0..channels);
            AudioDecoder::new(AudioDecoderSettings { codec: "opus".into(), rate: 48000, channels: 2, description: Some(head) })
        };
        assert!(opus(200).is_err());
        // (Their first header, with 200 channels; the others only as far as they are looked at.)
        let mut first = b"\x01vorbis\0\0\0\0".to_vec();
        first.extend([200, 0x80, 0xbb, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xb8, 1]);
        let mut all = vec![2, first.len() as u8, 8];
        all.extend_from_slice(&first);
        all.extend_from_slice(b"\x03vorbis\x01\x05vorbis\x01");
        assert_eq!(laced(&all).map(|headers| headers.len()), Some(3));
        assert!(AudioDecoder::new(AudioDecoderSettings { codec: "vorbis".into(), rate: 48000, channels: 2, description: Some(all) }).is_err());
    }

    #[test]
    fn odd_lacings() {
        assert_eq!(laced(&[]), None);
        assert_eq!(laced(&[2, 255, 255]), None);
        assert_eq!(laced(&[2, 1, 1, 0]), None);
        assert_eq!(laced(&[2, 200, 200, 0, 1, 2]), None);
    }
}
