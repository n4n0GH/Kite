//! Sound and pictures on their way: a track's are packed and cut into packets, and what comes
//! is put together again into a `kweb_capture::Feed`, by GStreamer. Which way they are packed is
//! what both sides agreed on.

use crate::codecs::{self, Codec};
use crate::jsep::Encoding;
use crate::transport::{Connection, Media, Order, Packet};
use crate::Kind;
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app::{AppSink, AppSinkCallbacks, AppSrc};
use kweb_capture::{Feed, Listener, Track};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

fn lock<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(|e| e.into_inner())
}

fn has(elements: &[&str]) -> bool {
    elements.iter().all(|name| gst::ElementFactory::find(name).is_some())
}

fn h264_encoder() -> Option<&'static str> {
    ["openh264enc", "x264enc"].into_iter().find(|name| has(&[name]))
}

/// What this computer can pack and unpack, in the order it is offered.
pub fn available() -> &'static [Codec] {
    static ALL: OnceLock<Vec<Codec>> = OnceLock::new();
    ALL.get_or_init(|| {
        if gst::init().is_err() || !has(&["rtpjitterbuffer", "audioconvert", "audioresample", "videoconvert", "videoscale", "videorate"]) {
            return Vec::new();
        }
        let can = |c: &&Codec| match c.name {
            "opus" => has(&["opusenc", "opusdec", "rtpopuspay", "rtpopusdepay"]),
            "G722" => has(&["avenc_g722", "avdec_g722", "rtpg722pay", "rtpg722depay"]),
            "PCMU" => has(&["mulawenc", "mulawdec", "rtppcmupay", "rtppcmudepay"]),
            "PCMA" => has(&["alawenc", "alawdec", "rtppcmapay", "rtppcmadepay"]),
            "VP8" => has(&["vp8enc", "vp8dec", "rtpvp8pay", "rtpvp8depay"]),
            "VP9" => has(&["vp9enc", "vp9dec", "rtpvp9pay", "rtpvp9depay"]),
            "H264" => h264_encoder().is_some() && has(&["avdec_h264", "h264parse", "rtph264pay", "rtph264depay"]),
            _ => true,
        };
        codecs::ALL.iter().filter(can).copied().collect()
    })
}

/// One way out: a line, and which of its layers.
#[derive(Clone)]
pub struct Out {
    pub mid: String,
    pub codec: Codec,
    pub encoding: Encoding,
    pub track: Option<Track>,
}

/// Where what comes on a line goes.
pub struct In {
    pub mid: String,
    pub codecs: Vec<Codec>,
    pub feed: Arc<Feed>,
}

/// A line's: what may come on it, where it goes, and what unpacks it once something has come.
type Incoming = (Vec<Codec>, Arc<Feed>, Option<Unpacker>);

pub struct Desk {
    /// (Taken out when it is closed: it holds the connection's way of waking.)
    connection: Mutex<Option<Connection>>,
    outs: Mutex<Vec<Packer>>,
    ins: Mutex<HashMap<String, Incoming>>,
    estimate: AtomicU64,
    /// Told of the first packet of a line.
    began: Box<dyn Fn(&str) + Send + Sync>,
}

const SOUND_TAKES: u64 = 64_000;
/// Until it is known what the line can do.
const FIRST_GUESS: u64 = 500_000;

impl Desk {
    pub fn new(began: Box<dyn Fn(&str) + Send + Sync>) -> Self {
        Self { connection: Mutex::default(), outs: Mutex::default(), ins: Mutex::default(), estimate: AtomicU64::new(FIRST_GUESS), began }
    }

    pub fn connect(&self, connection: Connection) {
        *lock(&self.connection) = Some(connection);
    }

    /// What goes out from now on.
    pub fn set_outs(&self, wanted: Vec<Out>) {
        let Some(connection) = lock(&self.connection).clone() else { return };
        let mut old = std::mem::take(&mut *lock(&self.outs));
        let mut new = Vec::new();
        for out in wanted {
            let Some(track) = out.track.filter(|_| out.encoding.active && out.codec.name != "telephone-event") else { continue };
            let same = old.iter().position(|p| p.mid == out.mid && p.rid == out.encoding.rid && p.codec == out.codec && p.track.is(&track));
            if let Some(at) = same {
                let packer = old.swap_remove(at);
                packer.set_limits(&out.encoding);
                new.push(packer);
                continue;
            }
            // (The same stream goes on with another track: its time does, too.)
            let after = old.iter().find(|p| p.mid == out.mid && p.rid == out.encoding.rid).map_or(0, |p| p.next_time());
            match Packer::new(&out.mid, out.codec, &out.encoding, &track, connection.clone(), after) {
                Ok(packer) => new.push(packer),
                Err(e) => log::warn!("{} can't be sent as {}: {e}", track.settings().label, out.codec.name),
            }
        }
        *lock(&self.outs) = new;
        drop(old);
        self.share_out();
    }

    /// What may come from now on.
    pub fn set_ins(&self, wanted: Vec<In>) {
        let mut ins = lock(&self.ins);
        let mut old = std::mem::take(&mut *ins);
        for i in wanted {
            // (What unpacks goes on if what it unpacks is still agreed on.)
            let known = old.remove(&i.mid).filter(|(_, feed, _)| Arc::ptr_eq(feed, &i.feed));
            let unpacker = known.and_then(|(_, _, unpacker)| unpacker).filter(|u| i.codecs.contains(&u.codec));
            ins.insert(i.mid, (i.codecs, i.feed, unpacker));
        }
    }

    /// Divides what the line can do among those that send.
    fn share_out(&self) {
        let outs = lock(&self.outs);
        let sound = outs.iter().filter(|p| p.codec.kind == Kind::Audio).count() as u64 * SOUND_TAKES;
        let mut left = self.estimate.load(Ordering::Relaxed).saturating_sub(sound);
        let mut pictures: Vec<&Packer> = outs.iter().filter(|p| p.codec.kind == Kind::Video).collect();
        let wish: u64 = pictures.iter().map(|p| p.limit()).sum();
        // (The small ones first: they are what those with a slow line see.)
        pictures.sort_by_key(|p| p.limit());
        for (at, packer) in pictures.iter().enumerate() {
            let part = (left / (pictures.len() - at) as u64).max(if at + 1 == pictures.len() { left } else { 0 });
            let rate = part.min(packer.limit()).max(50_000);
            packer.set_rate(rate);
            left = left.saturating_sub(rate);
        }
        if let Some(connection) = &*lock(&self.connection) {
            connection.order(Order::Bandwidth(sound + pictures.len() as u64 * 50_000, sound + wish));
        }
    }

    /// Size and pictures a second of what goes out on a line, for the statistics.
    pub fn sizes(&self, mid: &str) -> Vec<(String, u32, u32, u64)> {
        lock(&self.outs)
            .iter()
            .filter(|p| p.mid == mid)
            .map(|p| (p.rid.clone(), p.shape.width.load(Ordering::Relaxed), p.shape.height.load(Ordering::Relaxed), p.shape.count.load(Ordering::Relaxed)))
            .collect()
    }
    /// Those of what comes: size, and how many.
    pub fn size_of_in(&self, mid: &str) -> Option<(u32, u32, u64)> {
        let ins = lock(&self.ins);
        let shape = &ins.get(mid)?.2.as_ref()?.shape;
        Some((shape.width.load(Ordering::Relaxed), shape.height.load(Ordering::Relaxed), shape.count.load(Ordering::Relaxed)))
    }
    pub fn codec_of_in(&self, mid: &str) -> Option<Codec> {
        lock(&self.ins).get(mid)?.2.as_ref().map(|u| u.codec)
    }

    pub fn close(&self) {
        lock(&self.outs).clear();
        lock(&self.ins).clear();
        lock(&self.connection).take();
    }
}

impl Media for Desk {
    fn packet(&self, packet: Packet) {
        let mut ins = lock(&self.ins);
        let Some((codecs, feed, unpacker)) = ins.get_mut(&packet.mid) else { return };
        let Some(codec) = codecs.iter().find(|c| c.number == packet.number).copied() else { return };
        let first = unpacker.is_none();
        if unpacker.as_ref().is_none_or(|u| u.codec != codec) {
            let Some(connection) = lock(&self.connection).clone() else { return };
            match Unpacker::new(&packet.mid, codec, feed.clone(), connection) {
                Ok(new) => *unpacker = Some(new),
                Err(e) => return log::warn!("What comes as {} can't be shown: {e}", codec.name),
            }
        }
        if let Some(unpacker) = unpacker {
            // (Of several layers one is taken: the first that comes.)
            if unpacker.rid.get_or_init(|| packet.rid.clone()) == &packet.rid {
                unpacker.push(&packet);
            }
        }
        drop(ins);
        if first {
            (self.began)(&packet.mid);
        }
    }

    fn wants_whole(&self, mid: &str, rid: &str) {
        for packer in lock(&self.outs).iter().filter(|p| p.mid == mid && (rid.is_empty() || p.rid == rid)) {
            packer.make_whole();
        }
    }

    fn bandwidth(&self, bits: u64) {
        self.estimate.store(bits, Ordering::Relaxed);
        self.share_out();
    }
}

#[derive(Default)]
struct Shape {
    /// What comes in, and what goes out.
    from: (AtomicU32, AtomicU32),
    width: AtomicU32,
    height: AtomicU32,
    count: AtomicU64,
}

/// A track on its way out.
struct Packer {
    mid: String,
    rid: String,
    codec: Codec,
    track: Track,
    pipeline: gst::Pipeline,
    encoder: gst::Element,
    sink: AppSink,
    _listener: Listener,
    shape: Arc<Shape>,
    /// What the page allows, and the shrinking it asks for (in hundredths).
    most: Arc<AtomicU64>,
    smaller: Arc<AtomicU32>,
    rate: AtomicU64,
    asked: Mutex<Option<Instant>>,
    time: Arc<AtomicU32>,
}

impl Packer {
    fn new(mid: &str, codec: Codec, encoding: &Encoding, track: &Track, connection: Connection, after: u32) -> Result<Self, String> {
        let pipeline = gst::Pipeline::new();
        let (source, listener) = track.listen();
        let number = codec.number as u32;
        let mut chain: Vec<gst::Element> = vec![source.upcast()];
        let shape = Arc::new(Shape::default());
        let smaller = Arc::new(AtomicU32::new(100));
        let encoder = if codec.kind == Kind::Audio {
            let caps = gst::Caps::builder("audio/x-raw").field("rate", codec_rate(&codec) as i32).field("channels", codec.channels as i32).build();
            chain.push(make("queue")?);
            chain.push(make("audioconvert")?);
            chain.push(make("audioresample")?);
            chain.push(build(gst::ElementFactory::make("capsfilter").property("caps", caps))?);
            match codec.name {
                "opus" => build(
                    gst::ElementFactory::make("opusenc")
                        .property("bitrate", 48_000i32)
                        .property("inband-fec", true)
                        .property("packet-loss-percentage", 10i32)
                        .property_from_str("frame-size", "20")
                        .property_from_str("audio-type", "generic"),
                )?,
                "G722" => make("avenc_g722")?,
                "PCMU" => make("mulawenc")?,
                _ => make("alawenc")?,
            }
        } else {
            let queue = gst::ElementFactory::make("queue").property("max-size-buffers", 2u32).property("max-size-bytes", 0u32).property("max-size-time", 0u64);
            chain.push(build(queue.property_from_str("leaky", "downstream"))?);
            let most = encoding.max_framerate.unwrap_or(30.).clamp(1., 60.) as i32;
            chain.push(build(gst::ElementFactory::make("videorate").property("drop-only", true).property("max-rate", most))?);
            chain.push(make("videoconvert")?);
            let scaler = make("videoscale")?;
            let filter = make("capsfilter")?;
            follow_size(&scaler, &filter, &shape, &smaller);
            chain.push(scaler);
            chain.push(filter);
            video_encoder(&codec)?
        };
        chain.push(encoder.clone());
        if codec.name == "H264" {
            chain.push(build(gst::ElementFactory::make("capsfilter").property("caps", h264_caps(&codec)))?);
            chain.push(build(gst::ElementFactory::make("h264parse").property("config-interval", -1i32))?);
        }
        let payloader = match codec.name {
            "opus" => "rtpopuspay",
            "G722" => "rtpg722pay",
            "PCMU" => "rtppcmupay",
            "PCMA" => "rtppcmapay",
            "VP8" => "rtpvp8pay",
            "VP9" => "rtpvp9pay",
            _ => "rtph264pay",
        };
        let payloader = gst::ElementFactory::make(payloader)
            .property("pt", number)
            .property("mtu", 1160u32)
            .property("timestamp-offset", 0u32)
            .property("seqnum-offset", 0i32);
        chain.push(build(match codec.name {
            "VP8" | "VP9" => payloader.property_from_str("picture-id-mode", "15-bit"),
            "H264" => payloader.property_from_str("aggregate-mode", "zero-latency"),
            _ => payloader,
        })?);
        let sink = AppSink::builder().sync(false).max_buffers(0).build();
        // (Not to wait for a first packet before it plays: a paused pipeline is given one piece of
        // sound, 10 ms of a microphone's, and the encoder wants 20 before it gives anything.)
        sink.set_property("async", false);
        chain.push(sink.clone().upcast());
        pipeline.add_many(&chain).map_err(|e| e.to_string())?;
        gst::Element::link_many(&chain).map_err(|e| e.to_string())?;

        let level = Arc::new(AtomicI32::new(i32::MIN));
        let measured = shape.clone();
        if let Some(pad) = encoder.static_pad("sink") {
            let level = (codec.kind == Kind::Audio).then(|| level.clone());
            pad.add_probe(gst::PadProbeType::BUFFER, move |_, info| {
                measured.count.fetch_add(1, Ordering::Relaxed);
                if let (Some(level), Some(buffer)) = (&level, info.buffer()) {
                    level.store(loudness(buffer), Ordering::Relaxed);
                }
                gst::PadProbeReturn::Ok
            });
        }
        let (to, rid, video) = (mid.to_owned(), encoding.rid.clone(), codec.kind == Kind::Video);
        let time = Arc::new(AtomicU32::new(after));
        let last = time.clone();
        sink.set_callbacks(
            AppSinkCallbacks::builder()
                .new_sample(move |sink| {
                    let sample = sink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                    let Some(map) = sample.buffer().and_then(|b| b.map_readable().ok()) else { return Ok(gst::FlowSuccess::Ok) };
                    let Some((marker, time, payload)) = read_packet(&map) else { return Ok(gst::FlowSuccess::Ok) };
                    let time = time.wrapping_add(after);
                    last.store(time, Ordering::Relaxed);
                    let level = match level.load(Ordering::Relaxed) {
                        i32::MIN => None,
                        level => Some(level as i8),
                    };
                    connection.order(Order::Rtp {
                        mid: to.clone(),
                        rid: rid.clone(),
                        number: number as u8,
                        time,
                        marker,
                        video,
                        level,
                        payload: payload.to_vec(),
                    });
                    Ok(gst::FlowSuccess::Ok)
                })
                .build(),
        );
        let packer = Self {
            mid: mid.into(),
            rid: encoding.rid.clone(),
            codec,
            track: track.clone(),
            pipeline,
            encoder,
            sink,
            _listener: listener,
            shape,
            most: Arc::default(),
            smaller,
            rate: AtomicU64::new(0),
            asked: Mutex::new(None),
            time,
        };
        packer.set_limits(encoding);
        packer.pipeline.set_state(gst::State::Playing).map_err(|e| e.to_string())?;
        Ok(packer)
    }

    fn next_time(&self) -> u32 {
        self.time.load(Ordering::Relaxed).wrapping_add(codec_rate(&self.codec) / 25)
    }

    fn set_limits(&self, encoding: &Encoding) {
        self.most.store(encoding.max_bitrate.unwrap_or(0) as u64, Ordering::Relaxed);
        let smaller = (encoding.smaller_by.max(1.) * 100.) as u32;
        if self.smaller.swap(smaller, Ordering::Relaxed) != smaller {
            // (The next picture is to be of another size.)
            if let Some(filter) = self.pipeline.by_name("size") {
                resize(&filter, &self.shape, smaller);
            }
        }
    }

    /// What it would take if the line were good, in bits a second.
    fn limit(&self) -> u64 {
        let (width, height) = (self.shape.width.load(Ordering::Relaxed) as u64, self.shape.height.load(Ordering::Relaxed) as u64);
        let dots = if width == 0 { 640 * 480 } else { width * height };
        let good = match dots {
            0..=76_800 => 250_000,
            76_801..=307_200 => 900_000,
            307_201..=921_600 => 2_500_000,
            _ => 4_500_000,
        };
        match self.most.load(Ordering::Relaxed) {
            0 => good,
            most => good.min(most),
        }
    }

    fn set_rate(&self, bits: u64) {
        // (Not for every small change: each has the encoder think again.)
        let old = self.rate.load(Ordering::Relaxed);
        if old != 0 && bits.abs_diff(old) < old / 12 {
            return;
        }
        self.rate.store(bits, Ordering::Relaxed);
        match self.encoder.factory().map(|f| f.name().to_string()).as_deref() {
            Some("vp8enc" | "vp9enc") => self.encoder.set_property("target-bitrate", bits as i32),
            Some("openh264enc") => self.encoder.set_property("bitrate", bits as u32),
            Some("x264enc") => self.encoder.set_property("bitrate", (bits / 1000) as u32),
            _ => {}
        }
    }

    fn make_whole(&self) {
        let mut asked = lock(&self.asked);
        if asked.is_some_and(|at| at.elapsed() < Duration::from_millis(250)) {
            return;
        }
        *asked = Some(Instant::now());
        self.sink.send_event(gstreamer_video::UpstreamForceKeyUnitEvent::builder().all_headers(true).build());
    }
}

impl Drop for Packer {
    fn drop(&mut self) {
        end(&self.pipeline);
    }
}

/// Stops a pipeline, aside: it waits for its threads.
fn end(pipeline: &gst::Pipeline) {
    let pipeline = pipeline.clone();
    let _ = std::thread::Builder::new().name("rtc-end".into()).spawn(move || {
        let _ = pipeline.set_state(gst::State::Null);
    });
}

fn make(name: &str) -> Result<gst::Element, String> {
    build(gst::ElementFactory::make(name))
}
fn build(builder: gst::element_factory::ElementBuilder<'_>) -> Result<gst::Element, String> {
    builder.build().map_err(|e| e.to_string())
}

/// What the sound is taken at. (G.722's clock is wrong by its standard: it is 16 kHz sound.)
fn codec_rate(codec: &Codec) -> u32 {
    if codec.name == "G722" {
        16000
    } else {
        codec.clock
    }
}

fn video_encoder(codec: &Codec) -> Result<gst::Element, String> {
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get()).clamp(1, 8) as i32 / 2;
    match codec.name {
        "VP8" | "VP9" => {
            let e = gst::ElementFactory::make(if codec.name == "VP8" { "vp8enc" } else { "vp9enc" })
                .property("deadline", 1i64)
                .property("cpu-used", 8i32)
                .property("threads", threads.max(1))
                .property("lag-in-frames", 0i32)
                .property_from_str("end-usage", "cbr")
                .property("target-bitrate", FIRST_GUESS as i32)
                .property("keyframe-max-dist", 3000i32)
                .property("min-quantizer", 4i32)
                .property("max-quantizer", 56i32)
                .property("undershoot", 95i32)
                .property("buffer-size", 1000i32)
                .property("buffer-initial-size", 500i32)
                .property("buffer-optimal-size", 600i32)
                .property("static-threshold", 1i32);
            build(if codec.name == "VP8" { e.property_from_str("error-resilient", "default") } else { e.property("row-mt", true) })
        }
        _ => match h264_encoder() {
            Some("openh264enc") => build(
                gst::ElementFactory::make("openh264enc")
                    .property("gop-size", 3000u32)
                    .property("bitrate", FIRST_GUESS as u32)
                    .property("max-bitrate", 6_000_000u32)
                    .property_from_str("rate-control", "bitrate")
                    .property_from_str("complexity", "low")
                    .property_from_str("usage-type", "camera"),
            ),
            _ => build(
                gst::ElementFactory::make("x264enc")
                    .property("bitrate", FIRST_GUESS as u32 / 1000)
                    .property("key-int-max", 3000u32)
                    .property("bframes", 0u32)
                    .property("byte-stream", true)
                    .property_from_str("tune", "zerolatency")
                    .property_from_str("speed-preset", "ultrafast"),
            ),
        },
    }
}

fn h264_caps(_: &Codec) -> gst::Caps {
    gst::Caps::builder("video/x-h264").field("profile", "constrained-baseline").field("stream-format", "byte-stream").build()
}

/// The pictures may change in size as they come: what is sent follows, made smaller as asked.
fn follow_size(scaler: &gst::Element, filter: &gst::Element, shape: &Arc<Shape>, smaller: &Arc<AtomicU32>) {
    filter.set_property("name", "size");
    let (Some(pad), filter, shape, smaller) = (scaler.static_pad("sink"), filter.downgrade(), shape.clone(), smaller.clone()) else { return };
    pad.add_probe(gst::PadProbeType::EVENT_DOWNSTREAM, move |_, info| {
        let Some(gst::EventView::Caps(event)) = info.event().map(|e| e.view()) else { return gst::PadProbeReturn::Ok };
        let Some(s) = event.caps().structure(0) else { return gst::PadProbeReturn::Ok };
        if let (Ok(width), Ok(height), Some(filter)) = (s.get::<i32>("width"), s.get::<i32>("height"), filter.upgrade()) {
            shape.from.0.store(width as u32, Ordering::Relaxed);
            shape.from.1.store(height as u32, Ordering::Relaxed);
            resize(&filter, &shape, smaller.load(Ordering::Relaxed));
        }
        gst::PadProbeReturn::Ok
    });
}

/// The size of what goes out: what comes in, made smaller (in hundredths).
fn resize(filter: &gst::Element, shape: &Shape, by: u32) {
    let (width, height) = (shape.from.0.load(Ordering::Relaxed), shape.from.1.load(Ordering::Relaxed));
    if width == 0 {
        return;
    }
    let less = |n: u32| ((n * 100 / by.max(100)).max(16) & !1) as i32;
    let (width, height) = (less(width), less(height));
    shape.width.store(width as u32, Ordering::Relaxed);
    shape.height.store(height as u32, Ordering::Relaxed);
    let caps = gst::Caps::builder("video/x-raw")
        .field("format", "I420")
        .field("width", width)
        .field("height", height)
        .field("pixel-aspect-ratio", gst::Fraction::new(1, 1))
        .build();
    filter.set_property("caps", caps);
}

/// How loud it is, in decibels below the loudest there can be.
fn loudness(buffer: &gst::BufferRef) -> i32 {
    let Ok(map) = buffer.map_readable() else { return -127 };
    // (S16LE is what the encoders take.)
    let samples = map.as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b) as f64 / 32768.);
    let count = (map.len() / 2).max(1) as f64;
    let power = samples.map(|s| s * s).sum::<f64>() / count;
    if power < 1e-13 {
        -127
    } else {
        (10. * power.log10()).round().clamp(-127., 0.) as i32
    }
}

/// The last of a picture (or the first of sound)? Its time, and what it holds.
fn read_packet(packet: &[u8]) -> Option<(bool, u32, &[u8])> {
    let first = *packet.first()?;
    let marker = *packet.get(1)? & 0x80 != 0;
    let time = u32::from_be_bytes(packet.get(4..8)?.try_into().ok()?);
    let mut at = 12 + (first & 0xf) as usize * 4;
    if first & 0x10 != 0 {
        at += 4 + u16::from_be_bytes(packet.get(at + 2..at + 4)?.try_into().ok()?) as usize * 4;
    }
    Some((marker, time, packet.get(at..)?))
}

/// What comes on a line, put together again.
struct Unpacker {
    codec: Codec,
    rid: OnceLock<String>,
    pipeline: gst::Pipeline,
    source: AppSrc,
    shape: Arc<Shape>,
    ssrc: Arc<AtomicU32>,
}

/// How long a packet that is late is waited for.
const PATIENCE: u32 = 80;

impl Unpacker {
    fn new(mid: &str, codec: Codec, feed: Arc<Feed>, connection: Connection) -> Result<Self, String> {
        let mut caps = gst::Caps::builder("application/x-rtp")
            .field("media", codec.kind.name())
            .field("encoding-name", codec.name.to_ascii_uppercase())
            .field("clock-rate", codec.clock as i32)
            .field("payload", codec.number as i32);
        if codec.kind == Kind::Audio {
            caps = caps.field("encoding-params", codec.channels.to_string());
        }
        let source = AppSrc::builder().caps(&caps.build()).format(gst::Format::Time).is_live(true).do_timestamp(true).max_bytes(0).build();
        let jitter =
            gst::ElementFactory::make("rtpjitterbuffer").property("latency", PATIENCE).property("do-lost", true).property("max-misorder-time", 2000u32);
        let mut chain: Vec<gst::Element> = vec![source.clone().upcast(), build(jitter)?];
        let depayloader = |name: &'static str| gst::ElementFactory::make(name).property("wait-for-keyframe", true).property("request-keyframe", true);
        match codec.name {
            "opus" => {
                chain.push(make("rtpopusdepay")?);
                chain.push(build(gst::ElementFactory::make("opusdec").property("plc", true).property("use-inband-fec", true))?);
            }
            "G722" => chain.extend([make("rtpg722depay")?, make("avdec_g722")?]),
            "PCMU" => chain.extend([make("rtppcmudepay")?, make("mulawdec")?]),
            "PCMA" => chain.extend([make("rtppcmadepay")?, make("alawdec")?]),
            "VP8" => chain.extend([build(depayloader("rtpvp8depay"))?, make("vp8dec")?]),
            "VP9" => chain.extend([build(depayloader("rtpvp9depay"))?, make("vp9dec")?]),
            _ => {
                // (One thread a picture would hold back as many pictures as it has threads.)
                let decoder = build(gst::ElementFactory::make("avdec_h264").property_from_str("thread-type", "slice"))?;
                chain.extend([build(depayloader("rtph264depay"))?, make("h264parse")?, decoder]);
            }
        }
        let raw = if codec.kind == Kind::Audio {
            chain.extend([make("audioconvert")?, make("audioresample")?]);
            gst::Caps::builder("audio/x-raw").field("format", "F32LE").field("rate", 48000i32).field("channels", 2i32).field("layout", "interleaved").build()
        } else {
            chain.push(make("videoconvert")?);
            gst::Caps::builder("video/x-raw").field("format", "I420").build()
        };
        let sink = AppSink::builder().caps(&raw).sync(true).max_buffers(3).drop(true).build();
        chain.push(sink.clone().upcast());
        let pipeline = gst::Pipeline::new();
        pipeline.add_many(&chain).map_err(|e| e.to_string())?;
        gst::Element::link_many(&chain).map_err(|e| e.to_string())?;

        // A picture that leans on one that is lost: the other side is asked for a whole one.
        let ssrc = Arc::new(AtomicU32::new(0));
        if codec.kind == Kind::Video {
            let (mid, asked) = (mid.to_owned(), Mutex::new(None::<Instant>));
            let ssrc = ssrc.clone();
            if let Some(pad) = source.static_pad("src") {
                pad.add_probe(gst::PadProbeType::EVENT_UPSTREAM, move |_, info| {
                    if let Some(event) = info.event().filter(|e| gstreamer_video::ForceKeyUnitEvent::is(e)) {
                        let _ = event;
                        let mut asked = lock(&asked);
                        if asked.is_none_or(|at| at.elapsed() > Duration::from_millis(400)) {
                            *asked = Some(Instant::now());
                            connection.order(Order::AskWhole(mid.clone(), ssrc.load(Ordering::Relaxed)));
                        }
                        return gst::PadProbeReturn::Drop;
                    }
                    gst::PadProbeReturn::Ok
                });
            }
        }
        let shape = Arc::new(Shape::default());
        let seen = shape.clone();
        let warned = AtomicBool::new(false);
        // (What the other side says is what the echo canceller of this side's microphone takes out.)
        let echo = (codec.kind == Kind::Audio).then(kweb_capture::Echo::new);
        sink.set_callbacks(
            AppSinkCallbacks::builder()
                .new_sample(move |sink| {
                    let sample = sink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                    if let Some(s) = sample.caps().and_then(|c| c.structure(0)) {
                        seen.width.store(s.get::<i32>("width").unwrap_or(0) as u32, Ordering::Relaxed);
                        seen.height.store(s.get::<i32>("height").unwrap_or(0) as u32, Ordering::Relaxed);
                    } else if !warned.swap(true, Ordering::Relaxed) {
                        log::warn!("What comes in a call has no shape");
                    }
                    seen.count.fetch_add(1, Ordering::Relaxed);
                    feed.push(&sample);
                    if let Some(echo) = &echo {
                        echo.push(&sample);
                    }
                    Ok(gst::FlowSuccess::Ok)
                })
                .build(),
        );
        pipeline.set_state(gst::State::Playing).map_err(|e| e.to_string())?;
        Ok(Self { codec, rid: OnceLock::new(), pipeline, source, shape, ssrc })
    }

    fn push(&self, p: &Packet) {
        self.ssrc.store(p.ssrc, Ordering::Relaxed);
        let mut bytes = Vec::with_capacity(12 + p.payload.len());
        bytes.extend([0x80, p.number | if p.marker { 0x80 } else { 0 }]);
        bytes.extend((p.sequence as u16).to_be_bytes());
        bytes.extend(p.time.to_be_bytes());
        bytes.extend(p.ssrc.to_be_bytes());
        bytes.extend(&p.payload[..]);
        let _ = self.source.push_buffer(gst::Buffer::from_mut_slice(bytes));
    }
}

impl Drop for Unpacker {
    fn drop(&mut self) {
        end(&self.pipeline);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packets() {
        let mut packet = vec![0x80, 0x80 | 96, 0, 7, 0, 0, 1, 0, 1, 2, 3, 4, 9, 9];
        assert_eq!(read_packet(&packet), Some((true, 256, &[9u8, 9][..])));
        // With one of each thing that can come before what it holds.
        packet = [vec![0x91, 96, 0, 7, 0, 0, 1, 0, 1, 2, 3, 4], vec![0; 4], vec![0xbe, 0xde, 0, 1, 0, 0, 0, 0], vec![5]].concat();
        assert_eq!(read_packet(&packet), Some((false, 256, &[5u8][..])));
        for length in 0..packet.len() {
            let _ = read_packet(&packet[..length]);
        }
    }
}
