//! Encodes pictures: what `VideoEncoder` does.

use std::collections::VecDeque;
use std::sync::Arc;

use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_video as gst_video;

use crate::chain::{broken, element, set, Chain, Piece, Trouble};
use crate::names::{first_of, VideoCodec, VideoName};
use crate::picture::{Area, ColorSpace, Matrix, Picture, PixelFormat, Primaries, Transfer};
use crate::stream;
use crate::video_decoder::Chunk;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum BitrateMode {
    Constant,
    #[default]
    Variable,
    /// As good as the quantizer says, whatever it takes.
    Quantizer,
}

#[derive(Clone, Debug, PartialEq)]
pub struct VideoEncoderSettings {
    pub codec: String,
    /// The coded pictures' size, to which the others are scaled.
    pub width: u32,
    pub height: u32,
    /// Bits a second.
    pub bitrate: Option<u64>,
    /// Pictures a second, as far as it is known. (Their own times count.)
    pub framerate: Option<f64>,
    pub mode: BitrateMode,
    pub realtime: bool,
    /// How many temporal layers there are to be: one, two or three.
    pub layers: u32,
    /// H.264: start codes and headers in the stream, rather than lengths and a description.
    pub annex_b: bool,
}

/// A picture to encode.
pub struct Given {
    pub picture: Arc<Picture>,
    pub visible: Area,
    pub space: ColorSpace,
    pub timestamp: i64,
    pub duration: Option<u64>,
    pub key: bool,
    /// H.264's, for this one and those after it.
    pub quantizer: Option<u16>,
}

/// An encoded picture.
#[derive(Debug)]
pub struct Coded {
    pub chunk: Chunk,
    /// With the first one, and whenever it changes: what a decoder must know.
    pub config: Option<CodedConfig>,
    pub layer: Option<u32>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct CodedConfig {
    pub description: Option<Vec<u8>>,
}

pub struct VideoEncoder {
    settings: VideoEncoderSettings,
    name: VideoName,
    encoder: &'static str,
    /// None before the first picture, and after a flush that had something to bring out:
    /// encoders end with one.
    line: Option<Line>,
    /// What is known to the page.
    config: Option<CodedConfig>,
    quantizer: Option<u16>,
}

/// An encoder at work.
struct Line {
    chain: Chain,
    encoder: gst::Element,
    /// What goes in, which may change from picture to picture.
    caps: gst::Caps,
    /// How many went in, when the last one did by its own time, and by the encoder's.
    count: u64,
    last: Option<(i64, gst::ClockTime)>,
    waiting: VecDeque<(gst::ClockTime, i64, Option<u64>, Option<u32>)>,
}

/// H.264's levels: the number, blocks a second, blocks of a picture.
const LEVELS: &[(u8, u32, u32)] = &[
    (10, 1_485, 99),
    (11, 3_000, 396),
    (12, 6_000, 396),
    (13, 11_880, 396),
    (20, 11_880, 396),
    (21, 19_800, 792),
    (22, 20_250, 1_620),
    (30, 40_500, 1_620),
    (31, 108_000, 3_600),
    (32, 216_000, 5_120),
    (40, 245_760, 8_192),
    (41, 245_760, 8_192),
    (42, 522_240, 8_704),
    (50, 589_824, 22_080),
    (51, 983_040, 36_864),
    (52, 2_073_600, 36_864),
    (60, 4_177_920, 139_264),
    (61, 8_355_840, 139_264),
    (62, 16_711_680, 139_264),
];

impl VideoName {
    /// The elements that may encode it, the best first; on the processor, as decoders are.
    fn encoders(&self) -> &'static [&'static str] {
        match self.codec {
            VideoCodec::Vp8 => &["vp8enc"],
            VideoCodec::Vp9 => &["vp9enc"],
            // (Not SVT's: it waits for pictures to come when it has given none back.)
            VideoCodec::Av1 => &["av1enc"],
            VideoCodec::H264 => &["x264enc", "openh264enc"],
        }
    }

    /// What the encoder is given for this profile and depth.
    fn encoded_format(&self) -> Option<&'static str> {
        Some(match (self.codec, self.profile, self.depth) {
            (VideoCodec::Vp8, ..) | (VideoCodec::Vp9 | VideoCodec::Av1, 0, 8) | (VideoCodec::H264, 0x42 | 0x4d | 0x64, _) => "I420",
            (VideoCodec::Vp9, 2, 10) | (VideoCodec::Av1, 0, 10) => "I420_10LE",
            (VideoCodec::Vp9, 2, 12) => "I420_12LE",
            (VideoCodec::Vp9 | VideoCodec::Av1, 1, 8) => "Y444",
            (VideoCodec::Vp9, 3, 10) => "Y444_10LE",
            (VideoCodec::Vp9, 3, 12) => "Y444_12LE",
            _ => return None,
        })
    }
}

impl VideoEncoderSettings {
    /// The encoder for these settings, if there is one that takes them.
    fn encoder(&self) -> Option<(VideoName, &'static str)> {
        let name = VideoName::read(&self.codec)?;
        let (width, height) = (self.width, self.height);
        let most = match name.codec {
            VideoCodec::H264 if width % 2 != 0 || height % 2 != 0 => return None,
            VideoCodec::Vp8 => 16_383,
            _ => 16_384,
        };
        if width == 0 || height == 0 || width > most || height > most || u64::from(width) * u64::from(height) > 1 << 26 {
            return None;
        }
        // (Pictures of which not all are needed: only libvpx's encoders say which are.)
        if self.layers > 1 && !(self.layers <= 3 && matches!(name.codec, VideoCodec::Vp8 | VideoCodec::Vp9)) {
            return None;
        }
        let format = name.encoded_format()?;
        first_of(name.encoders())?;
        let taken = gst::Caps::builder("video/x-raw").field("format", format).field("width", width as i32).field("height", height as i32).build();
        let takes = |element: &&&'static str| {
            let small = **element != "openh264enc" || (width <= 3840 && height <= 2160 && width >= 16 && height >= 16);
            small && gst::ElementFactory::find(element).is_some_and(|factory| factory.can_sink_any_caps(&taken))
        };
        name.encoders().iter().find(takes).map(|element| (name, *element))
    }

    pub fn can_encode(&self) -> bool {
        self.encoder().is_some()
    }

    fn rate(&self) -> f64 {
        self.framerate.filter(|rate| (0.1..=1000.).contains(rate)).unwrap_or(30.)
    }

    /// Bits a second: those asked for, or what makes a fair picture.
    fn bits(&self) -> u64 {
        let fair = f64::from(self.width) * f64::from(self.height) * self.rate().min(60.) * 0.08;
        self.bitrate.unwrap_or(fair as u64).clamp(10_000, 1_000_000_000)
    }

    /// Whether an encoder can go from the others to these as it is.
    fn only_faster_or_slower(&self, other: &Self) -> bool {
        let same = Self { bitrate: other.bitrate, framerate: other.framerate, ..self.clone() };
        same == *other && self.layers <= 1 && self.mode != BitrateMode::Quantizer
    }
}

/// Every how many pictures the pattern of layers starts again, and which layer each is in.
fn pattern(layers: u32) -> &'static [u32] {
    match layers {
        2 => &[0, 1],
        3 => &[0, 2, 1, 2],
        _ => &[0],
    }
}

impl VideoEncoder {
    pub fn new(settings: VideoEncoderSettings) -> Result<Self, Trouble> {
        let Some((name, encoder)) = settings.encoder() else {
            return Err(Trouble::Unsupported(format!("No encoder for {} at {}x{}", settings.codec, settings.width, settings.height)));
        };
        let mut encoder = Self { settings, name, encoder, line: None, config: None, quantizer: None };
        // (Made at once, so that `configure()` fails with what can't be.)
        encoder.line = Some(encoder.start()?);
        Ok(encoder)
    }

    /// Goes on with other settings. What was held back comes out first.
    pub fn change(mut self, settings: VideoEncoderSettings, out: &mut dyn FnMut(Coded)) -> Result<Self, Trouble> {
        if settings.only_faster_or_slower(&self.settings) {
            if settings.bitrate != self.settings.bitrate {
                if let Some(line) = &self.line {
                    let bits = settings.bits();
                    let value = if matches!(self.encoder, "vp8enc" | "vp9enc" | "openh264enc") { bits } else { (bits / 1000).max(1) };
                    set(&line.encoder, "target-bitrate", &value.to_string());
                    set(&line.encoder, "bitrate", &value.to_string());
                }
            }
            self.settings = settings;
            return Ok(self);
        }
        self.drain()?.into_iter().for_each(out);
        Self::new(settings)
    }

    fn make_encoder(&self) -> Result<gst::Element, Trouble> {
        let settings = &self.settings;
        let (bits, kilobits) = (settings.bits().to_string(), (settings.bits() / 1000).max(1).to_string());
        let cores = std::thread::available_parallelism().map_or(2, |count| count.get());
        let threads = crate::worker::threads(cores.min(8).min((settings.height as usize / 64).max(1))).to_string();
        let end = match settings.mode {
            BitrateMode::Constant => "cbr",
            BitrateMode::Variable => "vbr",
            BitrateMode::Quantizer => "cq",
        };
        let fast = settings.realtime;
        // VP8's speed, if not below 0, is only a hint for one that it chooses by the clock, picture by
        // picture: the same pictures came out worse on a busy machine. (-4 is what it came to on an
        // idle one; -6 takes less than half the time at 1080p, for hardly less.)
        let small = settings.width as u64 * settings.height as u64 <= 640 * 480;
        let speed = match (self.encoder, fast) {
            (_, false) => "5",
            ("vp8enc", true) => {
                if small {
                    "-4"
                } else {
                    "-6"
                }
            }
            _ => "8",
        };
        // (None of them looks ahead, nor makes key frames that the page didn't ask for: each
        // picture that goes in comes out by itself.)
        let encoder = match self.encoder {
            name @ ("vp8enc" | "vp9enc") => {
                let encoder = element(
                    name,
                    &[
                        // (VP9 without a deadline takes ten times as long, for little.)
                        ("deadline", if fast || name == "vp9enc" { "1" } else { "1000000" }),
                        ("cpu-used", speed),
                        ("threads", &threads),
                        ("row-mt", "true"),
                        ("tile-columns", "2"),
                        ("lag-in-frames", "0"),
                        ("auto-alt-ref", "false"),
                        ("keyframe-mode", "disabled"),
                        ("keyframe-max-dist", "1000000"),
                        ("timebase", "1/1000000"),
                        ("end-usage", end),
                        ("cq-level", "24"),
                        ("min-quantizer", "2"),
                        ("max-quantizer", if fast { "56" } else { "60" }),
                    ],
                )?;
                if settings.mode == BitrateMode::Constant || fast {
                    for (name, value) in [("undershoot", "95"), ("buffer-size", "1000"), ("buffer-initial-size", "500"), ("buffer-optimal-size", "600")] {
                        set(&encoder, name, value);
                    }
                }
                if settings.layers > 1 {
                    layered(&encoder, settings.layers, settings.bits());
                }
                set(&encoder, "target-bitrate", &bits);
                encoder
            }
            "av1enc" => element(
                "av1enc",
                &[
                    ("usage-profile", "realtime"),
                    ("cpu-used", if fast { "9" } else { "7" }),
                    ("threads", &threads),
                    ("row-mt", "true"),
                    ("tile-columns", if settings.width > 1000 { "2" } else { "0" }),
                    ("lag-in-frames", "0"),
                    ("keyframe-mode", "disabled"),
                    ("keyframe-max-dist", "1000000"),
                    ("timebase", "1/1000000"),
                    ("end-usage", if end == "cq" { "q" } else { end }),
                    ("max-quantizer", "60"),
                    ("target-bitrate", &kilobits),
                ],
            )?,
            "x264enc" => {
                let quantizer = self.quantizer.unwrap_or(24).min(50).to_string();
                let encoder = element(
                    "x264enc",
                    &[
                        ("speed-preset", if fast { "superfast" } else { "veryfast" }),
                        ("tune", "zerolatency"),
                        ("bframes", "0"),
                        ("byte-stream", "true"),
                        ("key-int-max", "1000000"),
                        ("option-string", "scenecut=0:force-cfr=0"),
                        ("threads", &threads),
                        ("bitrate", &kilobits),
                        ("quantizer", &quantizer),
                        ("cabac", if self.name.profile == 0x42 { "false" } else { "true" }),
                        ("dct8x8", if self.name.profile == 0x64 { "true" } else { "false" }),
                    ],
                )?;
                match settings.mode {
                    BitrateMode::Constant => set(&encoder, "pass", "cbr"),
                    // (Ten times the buffer: what it varies by must even out some time.)
                    BitrateMode::Variable => set(&encoder, "vbv-buf-capacity", "6000"),
                    BitrateMode::Quantizer => set(&encoder, "pass", "quant"),
                }
                encoder
            }
            _ => {
                let quantizer = self.quantizer.unwrap_or(24).min(51).to_string();
                let encoder = element(
                    "openh264enc",
                    &[
                        ("complexity", if fast { "low" } else { "medium" }),
                        ("gop-size", "0"),
                        ("multi-thread", &threads),
                        ("bitrate", &bits),
                        ("rate-control", if end == "cq" { "off" } else { "bitrate" }),
                    ],
                )?;
                if end == "cq" {
                    set(&encoder, "qp-min", &quantizer);
                    set(&encoder, "qp-max", &quantizer);
                }
                encoder
            }
        };
        Ok(encoder)
    }

    /// What the encoder is given: its format, the size, and BT.709's colours, as every
    /// browser says of what it encodes.
    fn raw(&self) -> Result<gst::Caps, Trouble> {
        let Some(format) = self.name.encoded_format() else { return Err(Trouble::Unsupported("Not a format to encode".into())) };
        let rate = gst::Fraction::approximate_f64(self.settings.rate()).unwrap_or(gst::Fraction::new(30, 1));
        Ok(gst::Caps::builder("video/x-raw")
            .field("format", format)
            .field("width", self.settings.width as i32)
            .field("height", self.settings.height as i32)
            .field("pixel-aspect-ratio", gst::Fraction::new(1, 1))
            .field("framerate", rate)
            .field("colorimetry", "bt709")
            .build())
    }

    fn coded(&self) -> gst::Caps {
        match self.name.codec {
            VideoCodec::Vp8 => gst::Caps::builder("video/x-vp8").build(),
            VideoCodec::Vp9 => gst::Caps::builder("video/x-vp9").build(),
            VideoCodec::Av1 => gst::Caps::builder("video/x-av1").field("stream-format", "obu-stream").field("alignment", "tu").build(),
            VideoCodec::H264 => {
                // (Who can decode a profile can decode those before it.)
                let profiles: &[&str] = match self.name.profile {
                    0x42 => &["constrained-baseline", "baseline"],
                    0x4d => &["main", "constrained-baseline", "baseline"],
                    _ => &["high", "main", "constrained-high", "constrained-baseline", "baseline"],
                };
                let caps = gst::Caps::builder("video/x-h264")
                    .field("stream-format", "byte-stream")
                    .field("alignment", "au")
                    .field("profile", gst::List::new(profiles.iter().copied()));
                match self.level().filter(|_| self.encoder == "x264enc") {
                    Some(level) => caps.field("level", level).build(),
                    None => caps.build(),
                }
            }
        }
    }

    /// The level asked for, if pictures of this size and rate are within it.
    fn level(&self) -> Option<String> {
        let blocks = self.settings.width.div_ceil(16) * self.settings.height.div_ceil(16);
        let (level, speed, most) = LEVELS.iter().find(|(level, ..)| *level == self.name.level)?;
        let fits = blocks <= *most && f64::from(blocks) * self.settings.rate() <= f64::from(*speed);
        let (whole, part) = (level / 10, level % 10);
        fits.then(|| if part == 0 { whole.to_string() } else { format!("{whole}.{part}") })
    }

    fn start(&self) -> Result<Line, Trouble> {
        let raw = self.raw()?;
        let encoder = self.make_encoder()?;
        // (Scaled to the size, whatever becomes of its shape, as browsers do.)
        let threads = crate::worker::threads(4).to_string();
        let converter = match element("videoconvertscale", &[("add-borders", "false"), ("n-threads", &threads)]) {
            Ok(both) => vec![both],
            Err(_) => vec![element("videoconvert", &[("n-threads", &threads)])?, element("videoscale", &[("add-borders", "false"), ("n-threads", &threads)])?],
        };
        let filter = element("capsfilter", &[])?;
        filter.set_property("caps", &raw);
        let mut elements = converter;
        elements.extend([filter, encoder.clone()]);
        let chain = Chain::new(elements, raw.clone(), &self.coded())?;
        Ok(Line { chain, encoder, caps: raw, count: 0, last: None, waiting: VecDeque::new() })
    }

    pub fn encode(&mut self, given: &Given) -> Result<Vec<Coded>, Trouble> {
        if self.settings.mode == BitrateMode::Quantizer && given.quantizer.is_some() && given.quantizer != self.quantizer {
            self.quantizer = given.quantizer;
            // (Which encoders take only when they start.)
            if self.name.codec == VideoCodec::H264 {
                self.line = None;
            }
        }
        let rate = self.settings.rate();
        let layers = self.settings.layers;
        // (A key frame starts the pattern of layers again, which the encoder only does if it
        // is new: it must be in the lowest.)
        let mut coded = Vec::new();
        if given.key && layers > 1 {
            coded = self.drain()?;
            self.line = None;
        }
        if self.line.is_none() {
            self.line = Some(self.start()?);
        }
        let Some(line) = &mut self.line else { return broken("No encoder") };
        let caps = gst::Caps::builder("video/x-raw")
            .field("format", raw_format(given.picture.format()))
            .field("width", given.visible.width as i32)
            .field("height", given.visible.height as i32)
            .field("pixel-aspect-ratio", gst::Fraction::new(1, 1))
            .field("framerate", line.caps.structure(0).and_then(|caps| caps.get::<gst::Fraction>("framerate").ok()).unwrap_or(gst::Fraction::new(30, 1)))
            .field("colorimetry", colorimetry(&given.space, given.picture.format()))
            .build();
        if caps != line.caps {
            if !line.chain.send(gst::event::Caps::new(&caps)) {
                return broken(format!("Not a picture to be encoded: {caps}"));
            }
            line.caps = caps;
        }
        // The encoder's time, which must go forwards: the page's own as far as it does.
        let usual = 1e6 / rate;
        let time = match line.last {
            None => gst::ClockTime::ZERO,
            Some((stamp, time)) => {
                let since = given.timestamp.saturating_sub(stamp);
                let since = if since > 0 { (since as f64).min(2e6) } else { usual };
                time + gst::ClockTime::from_nseconds((since * 1000.) as u64)
            }
        };
        line.last = Some((given.timestamp, time));
        if given.key || line.count == 0 {
            line.chain.send(gst_video::DownstreamForceKeyUnitEvent::builder().all_headers(true).build());
        }
        let layer = (layers > 1).then(|| pattern(layers)[line.count as usize % pattern(layers).len()]);
        line.count += 1;
        line.waiting.push_back((time, given.timestamp, given.duration, layer));
        let mut buffer = buffer_of(given)?;
        if let Some(buffer) = buffer.get_mut() {
            buffer.set_pts(time);
            let duration = given.duration.filter(|duration| *duration > 0).map_or(usual, |duration| (duration as f64).min(2e6));
            buffer.set_duration(gst::ClockTime::from_nseconds((duration * 1000.) as u64));
            gst::ReferenceTimestampMeta::add(buffer, &marks(), time, gst::ClockTime::NONE);
        }
        let pieces = line.chain.push(buffer)?;
        coded.extend(self.finish(pieces)?);
        Ok(coded)
    }

    /// What is held back. If anything was, the next picture will be a key frame.
    pub fn drain(&mut self) -> Result<Vec<Coded>, Trouble> {
        let Some(line) = self.line.take() else { return Ok(Vec::new()) };
        // (All is out already as a rule, since none looks ahead. An encoder that is told of an end
        // must begin anew, with a key frame: a page that flushes after each picture had nothing
        // but key frames.)
        if line.count == 0 || line.waiting.is_empty() {
            self.line = Some(line);
            return Ok(Vec::new());
        }
        let pieces = line.chain.drain()?;
        self.line = Some(line);
        let coded = self.finish(pieces);
        self.line = None;
        coded
    }

    fn finish(&mut self, pieces: Vec<Piece>) -> Result<Vec<Coded>, Trouble> {
        let mut coded = Vec::with_capacity(pieces.len());
        for piece in pieces {
            let Some(line) = &mut self.line else { break };
            let marks = marks();
            let mark = piece.buffer.iter_meta::<gst::ReferenceTimestampMeta>().find(|meta| meta.reference() == &*marks).map(|meta| meta.timestamp());
            // (Without its mark it is the next one. Those before it were dropped.)
            let index = line.waiting.iter().position(|(time, ..)| Some(*time) == mark).unwrap_or(0);
            let Some((_, timestamp, duration, layer)) = line.waiting.drain(..=index.min(line.waiting.len().saturating_sub(1))).next_back() else { continue };
            let key = !piece.buffer.flags().contains(gst::BufferFlags::DELTA_UNIT);
            let data = piece.buffer.map_readable().map_err(|error| Trouble::Broken(error.to_string()))?.to_vec();
            let (data, config) = match self.name.codec {
                VideoCodec::H264 if !self.settings.annex_b => {
                    let (sample, description) = stream::with_lengths(&data);
                    // (Only key frames bring one along.)
                    (sample, description.map(|description| CodedConfig { description: Some(description) }))
                }
                _ => (data, key.then(CodedConfig::default)),
            };
            let config = config.filter(|config| self.config.as_ref() != Some(config));
            if config.is_some() {
                self.config.clone_from(&config);
            }
            coded.push(Coded { chunk: Chunk { key, timestamp, duration, data: Arc::new(data) }, config, layer });
        }
        Ok(coded)
    }
}

fn marks() -> gst::Caps {
    gst::Caps::new_empty_simple("timestamp/x-kweb-given")
}

/// Has libvpx make layers: pictures of the higher ones may be left out, as none in a lower
/// one refers to them.
fn layered(encoder: &gst::Element, layers: u32, bits: u64) {
    const NONE_NEW: &str = "no-upd-last+no-upd-golden+no-upd-alt+no-upd-entropy";
    const LAST_ONLY: &str = "no-ref-golden+no-ref-alt";
    let part = |hundredths: u64| (bits * hundredths / 100).min(i32::MAX as u64) as i32;
    let base = format!("{LAST_ONLY}+no-upd-golden+no-upd-alt");
    let top = format!("{LAST_ONLY}+{NONE_NEW}");
    // (Whether one refers to the lowest layer alone must be said too: without it the element
    // divides by nothing, which ends the process.)
    let (flags, alone, decimator, bits) = if layers == 2 {
        (vec![base, top], "< (boolean)false, (boolean)true >", vec![2, 1], vec![part(60), part(100)])
    } else {
        // (The middle one is kept as the golden picture, for the one after it.)
        let middle = format!("{LAST_ONLY}+no-upd-last+no-upd-alt+no-upd-entropy");
        let last = format!("no-ref-alt+{NONE_NEW}");
        let alone = "< (boolean)false, (boolean)true, (boolean)true, (boolean)false >";
        (vec![base, top, middle, last], alone, vec![4, 2, 1], vec![part(40), part(60), part(100)])
    };
    let ids = pattern(layers);
    set(encoder, "error-resilient", "default");
    set(encoder, "temporal-scalability-number-layers", &layers.to_string());
    set(encoder, "temporal-scalability-periodicity", &ids.len().to_string());
    let numbers = |property: &str, values: Vec<i32>| {
        if encoder.find_property(property).is_some() {
            encoder.set_property(property, gst::glib::ValueArray::new(values));
        }
    };
    numbers("temporal-scalability-layer-id", ids.iter().map(|id| *id as i32).collect());
    numbers("temporal-scalability-rate-decimator", decimator);
    numbers("temporal-scalability-target-bitrate", bits);
    let flags: Vec<_> = flags.iter().map(|flags| format!("(GstVPXEncTsLayerFlags){flags}")).collect();
    set(encoder, "temporal-scalability-layer-sync-flags", alone);
    set(encoder, "temporal-scalability-layer-flags", &format!("< {} >", flags.join(", ")));
}

/// A plane of a picture from some byte on, as a buffer's memory.
struct PlaneOf {
    picture: Arc<Picture>,
    plane: usize,
    from: usize,
    to: usize,
}

impl AsRef<[u8]> for PlaneOf {
    fn as_ref(&self) -> &[u8] {
        self.picture.plane(self.plane).get(self.from..self.to).unwrap_or_default()
    }
}

/// How GStreamer calls it. (Alpha isn't encoded, and its plane left out.)
fn raw_format(format: PixelFormat) -> &'static str {
    use PixelFormat::*;
    match format {
        I420 | I420A => "I420",
        I420P10 | I420AP10 => "I420_10LE",
        I420P12 | I420AP12 => "I420_12LE",
        I422 | I422A => "Y42B",
        I422P10 | I422AP10 => "I422_10LE",
        I422P12 | I422AP12 => "I422_12LE",
        I444 | I444A => "Y444",
        I444P10 | I444AP10 => "Y444_10LE",
        I444P12 | I444AP12 => "Y444_12LE",
        Nv12 => "NV12",
        Rgba | Rgbx => "RGBx",
        Bgra | Bgrx => "BGRx",
    }
}

/// Its colours, in GStreamer's words: "range:matrix:transfer:primaries", by number.
fn colorimetry(space: &ColorSpace, format: PixelFormat) -> String {
    let full = space.full_range.unwrap_or(format.is_rgb());
    let matrix = match space.matrix {
        _ if format.is_rgb() => 1,
        Some(Matrix::Rgb) => 1,
        Some(Matrix::Bt470bg | Matrix::Smpte170m) => 4,
        Some(Matrix::Bt2020) => 6,
        Some(Matrix::Bt709) | None => 3,
    };
    let transfer = match space.transfer {
        Some(Transfer::Srgb) => 7,
        Some(Transfer::Linear) => 1,
        Some(Transfer::Pq) => 14,
        Some(Transfer::Hlg) => 15,
        Some(Transfer::Smpte170m) => 16,
        Some(Transfer::Bt709) | None => 5,
    };
    let primaries = match space.primaries {
        Some(Primaries::Bt470bg) => 3,
        Some(Primaries::Smpte170m) => 4,
        Some(Primaries::Bt2020) => 7,
        Some(Primaries::Smpte432) => 11,
        Some(Primaries::Bt709) | None => 1,
    };
    let known = [(2, 3, 5, 1, "bt709"), (1, 1, 7, 1, "sRGB"), (2, 4, 16, 4, "bt601")];
    let own = (if full { 1 } else { 2 }, matrix, transfer, primaries);
    match known.iter().find(|(range, matrix, transfer, primaries, _)| (*range, *matrix, *transfer, *primaries) == own) {
        Some((.., name)) => (*name).to_owned(),
        None => format!("{}:{}:{}:{}", own.0, own.1, own.2, own.3),
    }
}

/// The part of the picture that shows, where it is.
fn buffer_of(given: &Given) -> Result<gst::Buffer, Trouble> {
    let (picture, area) = (&given.picture, given.visible);
    if !picture.contains(area) || area.width == 0 || area.height == 0 {
        return broken("Not a part of the picture");
    }
    let format: gst_video::VideoFormat = raw_format(picture.format()).parse().unwrap_or(gst_video::VideoFormat::Unknown);
    let mut buffer = gst::Buffer::new();
    let whole = buffer.get_mut().ok_or_else(|| Trouble::Broken("No buffer".into()))?;
    let (mut offsets, mut strides, mut size) = (Vec::new(), Vec::new(), 0);
    for (index, shape) in picture.format().opaque().planes().iter().enumerate() {
        let stride = picture.stride(index);
        let from = (area.y / shape.down) as usize * stride + shape.row(area.x / shape.across * shape.across);
        let to = from + (shape.rows(area.height) - 1) * stride + shape.row(area.width);
        whole.append_memory(gst::Memory::from_slice(PlaneOf { picture: picture.clone(), plane: index, from, to }));
        offsets.push(size);
        strides.push(i32::try_from(stride).map_err(|_| Trouble::Broken("Rows too long".into()))?);
        size += to - from;
    }
    // (The planes are looked for by the meta alone. But it is only taken for a buffer that
    // is as large as one with the usual gaps would be.)
    let usual = gst_video::VideoInfo::builder(format, area.width, area.height).build().map_or(0, |info| info.size());
    if usual > size {
        whole.append_memory(gst::Memory::from_slice(vec![0; usual - size]));
    }
    gst_video::VideoMeta::add_full(whole, gst_video::VideoFrameFlags::empty(), format, area.width, area.height, &offsets, &strides)
        .map_err(|error| Trouble::Broken(error.to_string()))?;
    Ok(buffer)
}
