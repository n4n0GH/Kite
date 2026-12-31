//! Sound and pictures on their way: a track's are packed, by GStreamer, and cut into packets
//! (`packets`), and what comes is put together again and unpacked into a `kweb_capture::Feed`.
//! Which way they are packed is what both sides agreed on. Between the two, packed and in one
//! piece, a page can have a hand in them (`transform`).

use crate::codecs::{self, Codec};
use crate::jsep::Encoding;
use crate::packets::{look_at, Between, Cutter, Gatherer, Look, Packing};
use crate::transform::{Exit, Frame, Gate, Place, Refusal, Way};
use crate::transport::{Connection, Media, Order, Packet};
use crate::Kind;
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app::{AppSink, AppSinkCallbacks, AppSrc};
use kweb_capture::{Feed, Listener, Track};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, Weak};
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

fn av1_decoder() -> Option<&'static str> {
    ["dav1ddec", "av1dec"].into_iter().find(|name| has(&[name]))
}

/// What this computer can pack and unpack, in the order it is offered.
pub fn available() -> &'static [Codec] {
    static ALL: OnceLock<Vec<Codec>> = OnceLock::new();
    ALL.get_or_init(|| {
        if gst::init().is_err() || !has(&["rtpjitterbuffer", "fakesink", "audioconvert", "audioresample", "videoconvert", "videoscale", "videorate"]) {
            return Vec::new();
        }
        // (What a decoder leaves out of a damaged picture is nobody else's.)
        kweb_mse::clean_memory();
        let can = |c: &&Codec| match c.name {
            "opus" => has(&["opusenc", "opusdec"]),
            "G722" => has(&["avenc_g722", "avdec_g722"]),
            "PCMU" => has(&["mulawenc", "mulawdec"]),
            "PCMA" => has(&["alawenc", "alawdec"]),
            "VP8" => has(&["vp8enc", "vp8dec"]),
            "VP9" => has(&["vp9enc", "vp9dec"]),
            "H264" => h264_encoder().is_some() && has(&["avdec_h264", "h264parse"]),
            "AV1" => av1_decoder().is_some() && has(&["av1enc"]),
            _ => true,
        };
        codecs::ALL.iter().filter(can).copied().collect()
    })
}

/// One way out: a line, and which of its layers.
#[derive(Clone)]
pub struct Out {
    /// The transceiver it belongs to.
    pub id: u32,
    pub mid: String,
    pub codec: Codec,
    /// The number of a telephone's keys, for sound.
    pub keys: Option<Codec>,
    pub encoding: Encoding,
    pub first_layer: bool,
    pub ssrc: u32,
    pub track: Option<Track>,
    pub gate: Arc<Gate>,
}

/// Where what comes on a line goes.
pub struct In {
    pub id: u32,
    pub mid: String,
    pub codecs: Vec<Codec>,
    pub feed: Arc<Feed>,
    pub gate: Arc<Gate>,
}

/// A line's: what may come on it, where it goes, and what unpacks it once something has come.
struct Incoming {
    wanted: In,
    unpacker: Option<Unpacker>,
}

pub struct Desk {
    /// (Taken out when it is closed: it holds the connection's way of waking.)
    connection: Mutex<Option<Connection>>,
    outs: Mutex<Vec<Packer>>,
    /// The times that streams were at which nothing goes out on now, and when that was: they go
    /// on from there, as their packets' numbers do.
    rested: Mutex<HashMap<(u32, String, String), (u32, Instant)>>,
    ins: Mutex<HashMap<String, Incoming>>,
    estimate: AtomicU64,
    patience: Arc<Patience>,
    /// Told of the first packet of a line.
    began: Box<dyn Fn(&str) + Send + Sync>,
}

const SOUND_TAKES: u64 = 64_000;
/// Opus, where a page doesn't say how much it may be.
const OPUS_TAKES: i32 = 48_000;
/// Until it is known what the line can do.
const FIRST_GUESS: u64 = 500_000;

impl Desk {
    pub fn new(began: Box<dyn Fn(&str) + Send + Sync>) -> Self {
        Self {
            connection: Mutex::default(),
            outs: Mutex::default(),
            rested: Mutex::default(),
            ins: Mutex::default(),
            estimate: AtomicU64::new(FIRST_GUESS),
            patience: Arc::default(),
            began,
        }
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
            let Some(track) = out.track.clone().filter(|_| out.encoding.active) else { continue };
            let same = old.iter().position(|p| p.is_for(&out) && p.codec == out.codec && p.ssrc == out.ssrc && p.track.is(&track));
            if let Some(at) = same {
                let packer = old.swap_remove(at);
                packer.set_limits(&out.encoding);
                new.push(packer);
                continue;
            }
            // (The same stream goes on with another track: its time does, too.)
            let since = |(time, at): &(u32, Instant)| time.wrapping_add((at.elapsed().as_millis() * out.codec.clock as u128 / 1000) as u32);
            let rested = || lock(&self.rested).get(&(out.id, out.mid.clone(), out.encoding.rid.clone())).map(since);
            let after = old.iter().find(|p| p.is_for(&out)).map(|p| p.next_time()).or_else(rested).unwrap_or(0);
            match Packer::new(&out, &track, connection.clone(), after) {
                Ok(packer) => new.push(packer),
                Err(e) => log::warn!("{} can't be sent as {}: {e}", track.settings().label, out.codec.name),
            }
        }
        lock(&self.rested).extend(old.iter().map(|p| ((p.id, p.mid.clone(), p.rid.clone()), (p.next_time(), Instant::now()))));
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
            let known = old.remove(&i.mid).filter(|known| Arc::ptr_eq(&known.wanted.feed, &i.feed));
            let unpacker = known.and_then(|known| known.unpacker).filter(|u| i.codecs.contains(&u.codec));
            ins.insert(i.mid.clone(), Incoming { wanted: i, unpacker });
        }
    }

    /// Divides what the line can do among those that send.
    fn share_out(&self) {
        let outs = lock(&self.outs);
        let sound: u64 = outs.iter().filter(|p| p.codec.kind == Kind::Audio).map(|p| SOUND_TAKES.max(p.most.load(Ordering::Relaxed))).sum();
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
        let shape = &ins.get(mid)?.unpacker.as_ref()?.shape;
        Some((shape.width.load(Ordering::Relaxed), shape.height.load(Ordering::Relaxed), shape.count.load(Ordering::Relaxed)))
    }
    pub fn codec_of_in(&self, mid: &str) -> Option<Codec> {
        lock(&self.ins).get(mid)?.unpacker.as_ref().map(|u| u.codec)
    }

    /// Presses a telephone's key, for so many milliseconds. False: there is nothing it could be heard on.
    pub fn press(&self, id: u32, key: u8, length: u32) -> bool {
        lock(&self.outs).iter().find(|p| p.id == id).is_some_and(|p| p.press(key, length))
    }

    fn make_whole(&self, id: u32, rid: Option<&str>) -> Result<(), Refusal> {
        let outs = lock(&self.outs);
        let mut of_it = outs.iter().filter(|p| p.id == id).peekable();
        of_it.peek().ok_or(Refusal::Nothing)?;
        let packer = of_it.find(|p| rid.map_or(p.sending.first_layer, |rid| p.rid == rid)).ok_or(Refusal::NoSuchLayer)?;
        packer.make_whole_now();
        Ok(())
    }

    fn ask_whole(&self, id: u32) {
        if let Some(unpacker) = lock(&self.ins).values().find(|i| i.wanted.id == id).and_then(|i| i.unpacker.as_ref()) {
            unpacker.asking.ask_now();
        }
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
        let Some(Incoming { wanted, unpacker }) = ins.get_mut(&packet.mid) else { return };
        let of = |number: u8| wanted.codecs.iter().find(|c| c.number == number).copied();
        let Some(mut codec) = of(packet.number) else { return };
        let mut packet = packet;
        let mut fills = false;
        if codec.name == "red" {
            // Wrapped in what lets a gap be mended without asking for it again. (That is still
            // asked for: what would mend it goes over the packet as it was sent, all of its
            // header with it, and that is not to be had here.)
            let Some((head, rest)) = packet.payload.split_first() else { return };
            match of(head & 127) {
                _ if head & 128 != 0 => return,
                Some(inner) if inner.is_whole() => (codec, packet.payload) = (inner, rest.into()),
                _ => fills = true,
            }
        }
        // (A key of a telephone, or what mends: nothing to unpack, but it has its place in the order.)
        if fills || !codec.is_whole() {
            if let Some(unpacker) = unpacker {
                let key = (codec.name == "telephone-event").then(|| packet.payload.first_chunk().copied()).flatten();
                packet.payload = Arc::new([]);
                unpacker.push(&packet, key);
            }
            return;
        }
        let first = unpacker.is_none();
        if unpacker.as_ref().is_none_or(|u| u.codec != codec) {
            let Some(connection) = lock(&self.connection).clone() else { return };
            match Unpacker::new(&packet.mid, codec, wanted.feed.clone(), wanted.gate.clone(), connection, self.patience.clone()) {
                Ok(new) => *unpacker = Some(new),
                Err(e) => return log::warn!("What comes as {} can't be shown: {e}", codec.name),
            }
        }
        if let Some(unpacker) = unpacker {
            // (Of several layers one is taken: the first that comes.)
            if unpacker.rid.get_or_init(|| packet.rid.clone()) == &packet.rid {
                unpacker.push(&packet, None);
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

/// A sender or a receiver, for the transform that is set on it.
pub struct Spot {
    pub desk: Weak<Desk>,
    pub id: u32,
    pub kind: Kind,
    pub sends: bool,
}

impl Place for Spot {
    fn kind(&self) -> Kind {
        self.kind
    }
    fn sends(&self) -> bool {
        self.sends
    }
    fn make_whole(&self, rid: Option<&str>) -> Result<(), Refusal> {
        self.desk.upgrade().ok_or(Refusal::Nothing)?.make_whole(self.id, rid)
    }
    fn ask_whole(&self) {
        if let Some(desk) = self.desk.upgrade() {
            desk.ask_whole(self.id);
        }
    }
}

/// Keeps the pictures of one track within what the line takes. An encoder can't say a picture in
/// which much happens in fewer and fewer words: what was too much went out all the same, and then
/// all of it was lost, for as long as the line was narrow. So pictures are left out until the line
/// has caught up, and where that happens all the time they are made smaller, and larger again
/// once there is room, as Firefox and Chromium do.
#[derive(Default)]
struct Fitting {
    /// Bits a second that there is room for (0: not known yet).
    rate: u64,
    /// Bits that were given and that the line has not taken yet.
    owed: f64,
    last: Option<Instant>,
    /// How many steps smaller, and the rate at which each was too large before.
    step: usize,
    left_at: [u64; SMALLER.len()],
    /// Since when it is counted, and how many have been let through and left out, and how much came of them.
    since: Option<Instant>,
    count: (u32, u32, u64),
    /// How long all was well, how long that has to be for larger ones, and when that was last tried.
    well: Duration,
    patience: Duration,
    grown: Option<Instant>,
}

/// How much smaller: so many sixteenths of the width and the height.
const SMALLER: [u32; 6] = [16, 12, 8, 6, 4, 3];
/// None smaller than this is made of a larger one (Firefox's 320 by 180).
const SMALLEST: u64 = 320 * 180;

impl Fitting {
    fn pass(&mut self, now: Instant) {
        if let Some(last) = self.last.replace(now) {
            // (A little more than the rate: an encoder that hits it exactly owes nothing in the long run.)
            self.owed = (self.owed - self.rate as f64 * 1.05 * now.saturating_duration_since(last).as_secs_f64()).max(0.);
        }
    }

    /// So much came of a picture.
    fn given(&mut self, now: Instant, bytes: usize) {
        self.pass(now);
        self.owed += bytes as f64 * 8.;
        self.count.2 += bytes as u64 * 8;
    }

    /// Is the next picture to go out? And a new step, if the size is to change: of so many dots at
    /// its full size, none if it is to stay.
    fn next(&mut self, now: Instant, dots: Option<u64>) -> (bool, Option<usize>) {
        if self.rate == 0 {
            return (true, None);
        }
        self.pass(now);
        let goes = self.owed <= self.rate as f64 * 0.3;
        let since = *self.since.get_or_insert(now);
        if goes {
            self.count.0 += 1;
        } else {
            self.count.1 += 1;
        }
        let long = now.saturating_duration_since(since);
        if long < Duration::from_secs(2) {
            return (goes, None);
        }
        let (gone, left_out, bits) = std::mem::take(&mut self.count);
        self.since = Some(now);
        let Some(dots) = dots else { return (goes, None) };
        let fits = |step: usize| SMALLER.get(step).is_some_and(|part| dots * (*part as u64 * *part as u64) / 256 >= SMALLEST);
        let all = gone + left_out;
        if left_out * 4 > all {
            self.well = Duration::ZERO;
            // (Larger ones were tried too soon.)
            let soon = self.grown.take().is_some_and(|at| now.saturating_duration_since(at) < Duration::from_secs(15));
            self.patience = if soon { (self.patience * 2).min(Duration::from_secs(60)) } else { self.patience.max(Duration::from_secs(6)) };
            let steps = if left_out * 2 > all && fits(self.step + 2) { 2 } else { 1 };
            if fits(self.step + steps) {
                for step in &mut self.left_at[self.step..self.step + steps] {
                    *step = self.rate;
                }
                self.step += steps;
                return (goes, Some(self.step));
            }
        } else if left_out == 0 && self.step > 0 {
            self.well += long;
            let used = (bits as f64 / long.as_secs_f64()) as u64;
            if self.well >= self.patience && (self.rate >= self.left_at[self.step - 1] * 7 / 5 || used * 2 < self.rate) {
                (self.well, self.grown) = (Duration::ZERO, Some(now));
                self.step -= 1;
                return (goes, Some(self.step));
            }
        } else {
            self.well = Duration::ZERO;
        }
        (goes, None)
    }
}

#[derive(Default)]
struct Shape {
    /// What comes in, and what goes out.
    from: (AtomicU32, AtomicU32),
    /// How many dots that has before it is made to fit the line, and how it does.
    dots: AtomicU64,
    fitting: Mutex<Fitting>,
    width: AtomicU32,
    height: AtomicU32,
    count: AtomicU64,
}

/// A track on its way out.
struct Packer {
    id: u32,
    mid: String,
    rid: String,
    codec: Codec,
    ssrc: u32,
    sending: Arc<Sending>,
    keys: Option<Codec>,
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
}

/// The last stretch of a track's way out: from the page, if it had a hand in it, to the packets.
struct Sending {
    connection: Connection,
    mid: String,
    rid: String,
    first_layer: bool,
    number: u8,
    /// (None: sound, which needs no cutting.)
    cutter: Option<Mutex<Cutter>>,
    /// The time of the last that went out.
    time: AtomicU32,
    /// Sound: whether some has gone out yet, and whether a key is pressed, for then it is that
    /// which is heard.
    began: AtomicBool,
    pressed: Mutex<Option<Instant>>,
    /// How much of the stream's time a piece takes.
    step: u32,
}

impl Sending {
    fn packet(&self, number: u8, time: u32, marker: bool, level: Option<i8>, payload: Vec<u8>) {
        let video = self.cutter.is_some();
        self.connection.order(Order::Rtp { mid: self.mid.clone(), rid: self.rid.clone(), number, time, marker, video, level, payload });
    }
}

impl Exit for Sending {
    fn go(&self, frame: Frame) {
        self.time.store(frame.time, Ordering::Relaxed);
        if let Some(cutter) = &self.cutter {
            let packets = lock(cutter).cut(frame.way.picture, frame.look, &frame.data);
            let count = packets.len();
            for (n, payload) in packets.into_iter().enumerate() {
                self.packet(self.number, frame.time, n + 1 == count, None, payload);
            }
        } else if !frame.data.is_empty() && lock(&self.pressed).is_none_or(|until| until < Instant::now()) {
            let first = !self.began.swap(true, Ordering::Relaxed);
            self.packet(self.number, frame.time, first, frame.level.map(|l| -(l.min(127) as i8)), frame.data);
        }
    }
}

impl Packer {
    fn new(out: &Out, track: &Track, connection: Connection, after: u32) -> Result<Self, String> {
        let (codec, encoding) = (out.codec, &out.encoding);
        let pipeline = gst::Pipeline::new();
        let (source, listener) = track.listen();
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
                        .property("bitrate", OPUS_TAKES)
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
            let rate = gst::ElementFactory::make("videorate").name("rate").property("drop-only", true);
            chain.push(build(rate.property("max-rate", most_pictures(encoding)))?);
            chain.push(make("videoconvert")?);
            let scaler = make("videoscale")?;
            let filter = make("capsfilter")?;
            follow_size(&scaler, &filter, &shape, &smaller);
            // (A shared screen is to be read: fewer pictures of it, not smaller ones. Of several
            // layers there is a smaller one already.)
            fit_line(&scaler, &filter, &shape, &smaller, encoding.rid.is_empty() && track.settings().surface.is_empty());
            chain.push(scaler);
            chain.push(filter);
            video_encoder(&codec)?
        };
        chain.push(encoder.clone());
        if codec.name == "H264" {
            chain.push(build(gst::ElementFactory::make("capsfilter").property("caps", h264_caps()))?);
            chain.push(build(gst::ElementFactory::make("h264parse").property("config-interval", -1i32))?);
        }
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
        let packing = Packing::of(codec.name);
        let sending = Arc::new(Sending {
            connection,
            mid: out.mid.clone(),
            rid: encoding.rid.clone(),
            first_layer: out.first_layer,
            number: codec.number,
            cutter: packing.map(|p| Mutex::new(Cutter::new(p))),
            time: AtomicU32::new(after),
            began: AtomicBool::new(false),
            pressed: Mutex::default(),
            step: codec.clock / 50,
        });
        let exit: Weak<dyn Exit> = Arc::downgrade(&(sending.clone() as Arc<dyn Exit>));
        let (cut_by, gate, ssrc, size) = (sending.clone(), out.gate.clone(), out.ssrc, shape.clone());
        let (mut count, mut next) = (0u64, None::<u32>);
        sink.set_callbacks(
            AppSinkCallbacks::builder()
                .new_sample(move |sink| {
                    let sample = sink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                    let Some(buffer) = sample.buffer() else { return Ok(gst::FlowSuccess::Ok) };
                    let (Ok(map), Some(at)) = (buffer.map_readable(), buffer.pts()) else { return Ok(gst::FlowSuccess::Ok) };
                    if map.is_empty() {
                        return Ok(gst::FlowSuccess::Ok);
                    }
                    if packing.is_some() {
                        lock(&size.fitting).given(Instant::now(), map.len());
                    }
                    let ticks = |at: gst::ClockTime| (at.nseconds() as u128 * codec.clock as u128 / 1_000_000_000) as u32;
                    let mut time = ticks(at).wrapping_add(after);
                    let mut frame = Frame {
                        codec,
                        data: map.to_vec(),
                        look: Look::default(),
                        time,
                        ssrc,
                        sources: Vec::new(),
                        rid: cut_by.rid.clone(),
                        first_layer: cut_by.first_layer,
                        number: None,
                        leans_on: Vec::new(),
                        spatial: None,
                        temporal: None,
                        level: None,
                        sequence: None,
                        received: None,
                        way: Way::to(exit.clone(), 0, None),
                    };
                    if let (Some(packing), Some(cutter)) = (packing, &cut_by.cutter) {
                        count += 1;
                        frame.look = look_at(packing, &frame.data);
                        (frame.look.width, frame.look.height) = (size.width.load(Ordering::Relaxed) as u16, size.height.load(Ordering::Relaxed) as u16);
                        frame.number = Some(count);
                        if !frame.look.whole {
                            frame.leans_on.push(count - 1);
                        }
                        (frame.spatial, frame.temporal) = (Some(0), Some(0));
                        frame.way.picture = lock(cutter).number();
                    } else {
                        // (Piece after piece without a gap: the clock's own shaking is none.)
                        if let Some(next) = next.filter(|next| next.wrapping_sub(time).wrapping_add(codec.clock / 100) < codec.clock / 50) {
                            time = next;
                        }
                        frame.time = time;
                        next = buffer.duration().map(|d| time.wrapping_add(ticks(d + gst::ClockTime::from_nseconds(500))));
                        frame.level = match level.load(Ordering::Relaxed) {
                            i32::MIN => None,
                            level => Some(-level.clamp(-127, 0) as u8),
                        };
                    }
                    gate.pass(frame);
                    Ok(gst::FlowSuccess::Ok)
                })
                .build(),
        );
        let packer = Self {
            id: out.id,
            mid: out.mid.clone(),
            rid: encoding.rid.clone(),
            codec,
            ssrc: out.ssrc,
            sending,
            keys: out.keys,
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
        };
        packer.set_limits(encoding);
        packer.pipeline.set_state(gst::State::Playing).map_err(|e| e.to_string())?;
        Ok(packer)
    }

    fn is_for(&self, out: &Out) -> bool {
        (self.id, &self.mid, &self.rid) == (out.id, &out.mid, &out.encoding.rid)
    }

    fn next_time(&self) -> u32 {
        self.sending.time.load(Ordering::Relaxed).wrapping_add(self.codec.clock / 25)
    }

    /// A telephone's key (RFC 4733), on the stream the sound goes out on and in its place: what
    /// it is and for how long, said again every 20 ms while it is held, and its end three times.
    fn press(&self, key: u8, length: u32) -> bool {
        let Some(keys) = self.keys else { return false };
        let (sending, began, length) = (self.sending.clone(), Instant::now(), Duration::from_millis(length as u64));
        *lock(&sending.pressed) = Some(began + length);
        let run = move || {
            const STEP: Duration = Duration::from_millis(20);
            let time = sending.time.load(Ordering::Relaxed).wrapping_add(sending.step);
            let (mut held, mut first) = (STEP, true);
            loop {
                std::thread::sleep((began + held.min(length)).saturating_duration_since(Instant::now()));
                let over = held >= length;
                let ticks = (held.min(length).as_millis() as u32 * keys.clock / 1000).min(u16::MAX as u32) as u16;
                // (Its loudness: 6 below the loudest, as Firefox says it.)
                let payload = [&[key, (over as u8) << 7 | 6][..], &ticks.to_be_bytes()].concat();
                for _ in 0..if over { 3 } else { 1 } {
                    sending.packet(keys.number, time, first, None, payload.clone());
                    first = false;
                }
                if over {
                    break;
                }
                held += STEP;
            }
        };
        std::thread::Builder::new().name("rtc-key".into()).spawn(run).is_ok()
    }

    fn set_limits(&self, encoding: &Encoding) {
        self.most.store(encoding.max_bitrate.unwrap_or(0) as u64, Ordering::Relaxed);
        if self.codec.name == "opus" {
            let bits = encoding.max_bitrate.map_or(OPUS_TAKES, |most| most.clamp(6_000, 256_000) as i32);
            if self.encoder.property::<i32>("bitrate") != bits {
                self.encoder.set_property("bitrate", bits);
            }
        }
        if let Some(rate) = self.pipeline.by_name("rate") {
            let most = most_pictures(encoding);
            if rate.property::<i32>("max-rate") != most {
                rate.set_property("max-rate", most);
            }
        }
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
        let good = match self.shape.dots.load(Ordering::Relaxed) {
            0 => 900_000,
            1..=76_800 => 250_000,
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
        log::debug!("Pictures of a call may take {} kbit/s", bits / 1000);
        lock(&self.shape.fitting).rate = bits;
        match self.encoder.factory().map(|f| f.name().to_string()).as_deref() {
            Some("vp8enc" | "vp9enc") => self.encoder.set_property("target-bitrate", bits as i32),
            Some("av1enc") => self.encoder.set_property("target-bitrate", (bits / 1000) as u32),
            Some("openh264enc") => self.encoder.set_property("bitrate", bits as u32),
            Some("x264enc") => self.encoder.set_property("bitrate", (bits / 1000) as u32),
            _ => {}
        }
    }

    /// A whole picture for the other side, which may ask for it several times over.
    fn make_whole(&self) {
        let mut asked = lock(&self.asked);
        if asked.is_none_or(|at| at.elapsed() >= Duration::from_millis(250)) {
            *asked = Some(Instant::now());
            drop(asked);
            self.make_whole_now();
        }
    }

    fn make_whole_now(&self) {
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
                // (A whole picture is not to take longer than 0.3 s: 900 % of the others', at 30 a second.)
                .property("max-intra-bitrate", 900i32)
                .property("static-threshold", 1i32);
            build(if codec.name == "VP8" { e.property_from_str("error-resilient", "default") } else { e.property("row-mt", true) })
        }
        "AV1" => build(
            gst::ElementFactory::make("av1enc")
                .property_from_str("usage-profile", "realtime")
                .property_from_str("end-usage", "cbr")
                .property("cpu-used", 10i32)
                .property("threads", threads.max(1) as u32)
                .property("row-mt", true)
                .property("lag-in-frames", 0u32)
                .property("target-bitrate", FIRST_GUESS as u32 / 1000)
                .property("keyframe-max-dist", 3000i32)
                .property("min-quantizer", 10u32)
                .property("max-quantizer", 56u32)
                .property("undershoot-pct", 50u32)
                .property("overshoot-pct", 50u32)
                .property("buf-sz", 1000u32)
                .property("buf-initial-sz", 500u32)
                .property("buf-optimal-sz", 600u32),
        ),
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

/// How many pictures a second go out at most.
fn most_pictures(encoding: &Encoding) -> i32 {
    encoding.max_framerate.unwrap_or(30.).clamp(1., 60.) as i32
}

fn h264_caps() -> gst::Caps {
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

/// Leaves pictures out that the line has no room for, and makes them smaller if that is not enough.
fn fit_line(scaler: &gst::Element, filter: &gst::Element, shape: &Arc<Shape>, smaller: &Arc<AtomicU32>, shrinks: bool) {
    let (Some(pad), filter, shape, smaller) = (scaler.static_pad("sink"), filter.downgrade(), shape.clone(), smaller.clone()) else { return };
    pad.add_probe(gst::PadProbeType::BUFFER, move |_, _| {
        let dots = Some(shape.dots.load(Ordering::Relaxed)).filter(|dots| shrinks && *dots > 0);
        let (goes, step) = lock(&shape.fitting).next(Instant::now(), dots);
        if let (Some(step), Some(filter)) = (step, filter.upgrade()) {
            log::debug!("Pictures of a call are made {} % of their size", SMALLER[step] * 100 / 16);
            resize(&filter, &shape, smaller.load(Ordering::Relaxed));
        }
        if goes {
            gst::PadProbeReturn::Ok
        } else {
            gst::PadProbeReturn::Drop
        }
    });
}

/// The size of what goes out: what comes in, made smaller (in hundredths), and to fit the line.
fn resize(filter: &gst::Element, shape: &Shape, by: u32) {
    let (width, height) = (shape.from.0.load(Ordering::Relaxed), shape.from.1.load(Ordering::Relaxed));
    if width == 0 {
        return;
    }
    let less = |n: u32, by: u32| ((n as u64 * 100 / by.max(100) as u64).max(16) & !1) as i32;
    let whole = (less(width, by), less(height, by));
    shape.dots.store(whole.0 as u64 * whole.1 as u64, Ordering::Relaxed);
    let part = SMALLER[lock(&shape.fitting).step];
    let (width, height) = (less(whole.0 as u32 * part, 1600), less(whole.1 as u32 * part, 1600));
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

/// The way back to the one who sends pictures: a whole one, please.
struct Asking {
    connection: Connection,
    mid: String,
    ssrc: AtomicU32,
    last: Mutex<Option<Instant>>,
    patience: Arc<Patience>,
}

impl Asking {
    /// (Not again while the last one may still be on its way, longer on a slow line: a whole
    /// picture is large, and several would fill it up.)
    fn ask(&self) {
        let last = *lock(&self.last);
        let long = Duration::from_millis(320 + self.patience.now.load(Ordering::Relaxed) as u64);
        if last.is_none_or(|at| at.elapsed() > long) {
            self.ask_now();
        }
    }

    fn ask_now(&self) {
        log::debug!("A whole picture is asked for");
        *lock(&self.last) = Some(Instant::now());
        self.connection.order(Order::AskWhole(self.mid.clone(), self.ssrc.load(Ordering::Relaxed)));
    }
}

/// What a packet said of itself besides what it holds.
struct Beside {
    received: Instant,
    level: Option<u8>,
    sources: Vec<u32>,
    /// A telephone's key that is held: which, how loud, and for how long by now (RFC 4733).
    key: Option<[u8; 4]>,
}

/// The two tones of a telephone's key that is held on the other side.
struct Keys {
    source: AppSrc,
    /// When the last one began (by its packets), and how much of it has been given on.
    last: Mutex<(u32, u16)>,
}

impl Keys {
    /// Gives on what is new of it. (Each packet says how long the key has been held.)
    fn hear(&self, [key, how, long @ ..]: [u8; 4], time: u32, at: Option<gst::ClockTime>) {
        // (Two channels at 48 000 a second; 8000 ticks a second are what a key's length is told in.)
        const TICK: usize = 6;
        const ROWS: [f32; 4] = [697., 770., 852., 941.];
        const COLUMNS: [f32; 4] = [1209., 1336., 1477., 1633.];
        // (Column and row of each on the keypad.)
        const PLACES: [(usize, usize); 16] =
            [(1, 3), (0, 0), (1, 0), (2, 0), (0, 1), (1, 1), (2, 1), (0, 2), (1, 2), (2, 2), (0, 3), (2, 3), (3, 0), (3, 1), (3, 2), (3, 3)];
        let (Some(&(column, row)), Some(at)) = (PLACES.get(key as usize), at) else { return };
        let long = u16::from_be_bytes(long);
        let from = {
            let mut last = lock(&self.last);
            if last.0 != time {
                *last = (time, 0);
            }
            if long <= last.1 {
                return;
            }
            // (No more than a second at once: more were lost than anyone waits for.)
            std::mem::replace(&mut last.1, long).max(long.saturating_sub(8000))
        };
        // (As loud as Firefox and Chromium play it; the lower one is quieter.)
        let loud = 0.49 * 10f32.powf(-((how & 63) as f32) / 20.);
        let wave = |hz: f32, n: usize| (std::f64::consts::TAU * hz as f64 * n as f64 / 48_000.).sin() as f32;
        let mut bytes = Vec::with_capacity((long - from) as usize * TICK * 8);
        for n in from as usize * TICK..long as usize * TICK {
            let dot = (loud * (0.71 * wave(ROWS[row], n) + wave(COLUMNS[column], n))).to_le_bytes();
            bytes.extend([dot, dot].as_flattened());
        }
        let ticks = |n: u16| gst::ClockTime::from_useconds(n as u64 * 125);
        let mut buffer = gst::Buffer::from_mut_slice(bytes);
        if let Some(buffer) = buffer.get_mut() {
            buffer.set_pts(at + ticks(from));
            buffer.set_duration(ticks(long - from));
        }
        let _ = self.source.push_buffer(buffer);
    }
}

/// What comes on a line, put together again. First in its order: what is late is waited for, then
/// it is lost. Then whole, through the page's hands if it wants; then unpacked, and shown or heard
/// when it is time.
struct Unpacker {
    codec: Codec,
    rid: OnceLock<String>,
    pipeline: gst::Pipeline,
    source: AppSrc,
    shape: Arc<Shape>,
    asking: Arc<Asking>,
    beside: Arc<Mutex<HashMap<u16, Beside>>>,
    patience: Arc<Patience>,
    arrivals: Mutex<Arrivals>,
    between: Option<Mutex<Between>>,
    /// How long this one waits by now, and what is to be told when that changes.
    waits: AtomicU32,
    jitter: gst::Element,
    timed: Vec<AppSrc>,
    _showing: Arc<Showing>,
}

/// How long a packet that is late is waited for, in milliseconds: at least, and at most.
const PATIENCE: std::ops::RangeInclusive<u32> = 80..=800;
/// How long what was late is kept in mind.
const REMEMBERED: Duration = Duration::from_secs(12);

/// How long the late ones are waited for: as long as those of the last seconds took that were
/// sent again (the way there and back), and as a queue on the way held up the others now and then.
/// The same for all that comes in a call, or lips and words would part.
struct Patience {
    now: AtomicU32,
    seen: Mutex<Lateness>,
}

/// When something came, and by how much too late, in milliseconds.
#[derive(Default)]
struct Lateness {
    /// What had been missing.
    missed: VecDeque<(Instant, u32)>,
    /// The latest one of each tenth of a second.
    all: VecDeque<(Instant, u32)>,
    looked: Option<Instant>,
    lowered: Option<Instant>,
}

impl Default for Patience {
    fn default() -> Self {
        Self { now: AtomicU32::new(*PATIENCE.start()), seen: Mutex::default() }
    }
}

impl Patience {
    /// Something has come, so late; others had overtaken it or not. How long to wait from now on?
    fn learn(&self, now: Instant, late: u32, overtaken: bool) -> u32 {
        const PART: Duration = Duration::from_millis(100);
        let mut seen = lock(&self.seen);
        let Lateness { missed, all, looked, lowered } = &mut *seen;
        let old = |at: &Instant| now.saturating_duration_since(*at);
        // (What took longer than anyone would wait says nothing: the line was cut.)
        if late >= 2 * PATIENCE.end() {
            return self.now.load(Ordering::Relaxed);
        }
        if overtaken {
            missed.push_back((now, late));
        }
        match all.back_mut() {
            Some((at, most)) if old(at) < PART => *most = late.max(*most),
            _ => all.push_back((now, late)),
        }
        if !overtaken && looked.as_ref().is_some_and(|at| old(at) < PART) {
            return self.now.load(Ordering::Relaxed);
        }
        *looked = Some(now);
        // (One in twenty may be later still: it was lost twice, or was a whole picture; and what the
        // first moments of a call are like says little.)
        let worst = |list: &mut VecDeque<(Instant, u32)>, but: usize| {
            while list.len() > 512 || list.front().is_some_and(|(at, _)| old(at) > REMEMBERED) {
                list.pop_front();
            }
            let mut late: Vec<u32> = list.iter().map(|(_, late)| *late).collect();
            let at = (late.len() / 20).max(but);
            if at < late.len() {
                *late.select_nth_unstable_by(at, |a, b| b.cmp(a)).1
            } else {
                0
            }
        };
        // (In steps, up at once, and down by one a second: each change is a small jump in what is seen.)
        let wait = (worst(missed, 0).max(worst(all, 4)) * 5 / 4 + 10).next_multiple_of(40).clamp(*PATIENCE.start(), *PATIENCE.end());
        let before = self.now.load(Ordering::Relaxed);
        if wait > before || wait < before && lowered.as_ref().is_none_or(|at| old(at) > Duration::from_secs(1)) {
            *lowered = Some(now);
            self.now.store(wait.max(before.saturating_sub(40)), Ordering::Relaxed);
        }
        self.now.load(Ordering::Relaxed)
    }
}

/// How long a missing packet is waited for, when what comes is shown so late. Of pictures longer
/// than that: with one given up, all are lost until a whole one has come, which is larger and
/// takes longer than what is missing. (Those that were held up are shown as soon as they can be.)
fn waited_for(kind: Kind, wait: u32) -> u32 {
    match kind {
        Kind::Audio => wait,
        Kind::Video => (wait * 3).min(2000),
    }
}

/// The last packets of a line, to tell how late one is, and whether others have overtaken it.
#[derive(Default)]
struct Arrivals {
    highest: Option<u64>,
    /// The time of the first packet that is known: when it came, and by its own clock.
    first: Option<(Instant, u32)>,
    /// How far each had fallen behind that, the least of each second.
    behind: VecDeque<(Instant, i64)>,
}

impl Arrivals {
    /// (Late by its own clock, not from when it was missed: behind a queue that has filled up on
    /// the way everything is late already, and what is missing is to come later still.)
    fn late(&mut self, sequence: u64, time: u32, clock: u32, now: Instant) -> (u32, bool) {
        let (began, first) = *self.first.get_or_insert((now, time));
        let ticks = time.wrapping_sub(first) as i32 as i64;
        let behind = now.saturating_duration_since(began).as_millis() as i64 - ticks * 1000 / clock.max(1) as i64;
        if behind.abs() > 20_000 {
            // (Its clock jumped, or runs differently.)
            *self = Self { highest: Some(sequence), first: Some((now, time)), behind: VecDeque::new() };
            return (0, false);
        }
        let overtaken = self.highest.is_some_and(|highest| highest > sequence);
        self.highest = self.highest.max(Some(sequence));
        while self.behind.front().is_some_and(|(at, _)| now.saturating_duration_since(*at) > REMEMBERED) {
            self.behind.pop_front();
        }
        match self.behind.back_mut() {
            Some((at, least)) if now.saturating_duration_since(*at) < Duration::from_secs(1) => *least = behind.min(*least),
            last => {
                // (A second in which everything was later than anyone waits: so it is now, and the
                // time before is no measure.)
                let last = last.map(|last| *last);
                let before = self.behind.iter().map(|(_, least)| *least).min();
                if last.zip(before).is_some_and(|((_, last), before)| last - before >= 2 * *PATIENCE.end() as i64) {
                    self.behind.drain(..self.behind.len() - 1);
                }
                self.behind.push_back((now, behind));
            }
        }
        let least = self.behind.iter().map(|(_, least)| *least).min().unwrap_or(behind);
        // (Its clock begins anew now and then, before it has run over.)
        if now.saturating_duration_since(began) > Duration::from_secs(3600) {
            *self = Self { highest: self.highest, ..Self::default() };
        }
        ((behind - least).max(0) as u32, overtaken)
    }
}

/// The last stretch of the way in.
struct Showing(AppSrc);

impl Exit for Showing {
    fn go(&self, frame: Frame) {
        if frame.codec.kind == Kind::Video {
            log::trace!(
                "A picture has come: {} bytes, whole {}, from {:?}, now {:?}",
                frame.data.len(),
                frame.look.whole,
                frame.way.at.map(|at| at.mseconds()),
                self.0.current_running_time().map(|at| at.mseconds())
            );
        }
        let mut buffer = gst::Buffer::from_mut_slice(frame.data);
        if let Some(buffer) = buffer.get_mut() {
            buffer.set_pts(frame.way.at);
            if frame.codec.kind == Kind::Video && !frame.look.whole {
                buffer.set_flags(gst::BufferFlags::DELTA_UNIT);
            }
        }
        let _ = self.0.push_buffer(buffer);
    }
}

impl Unpacker {
    fn new(mid: &str, codec: Codec, feed: Arc<Feed>, gate: Arc<Gate>, connection: Connection, patience: Arc<Patience>) -> Result<Self, String> {
        let waits = patience.now.load(Ordering::Relaxed);
        let caps = gst::Caps::builder("application/x-rtp")
            .field("media", codec.kind.name())
            .field("encoding-name", codec.name.to_ascii_uppercase())
            .field("clock-rate", codec.clock as i32)
            .field("payload", codec.number as i32)
            .build();
        let source = AppSrc::builder().caps(&caps).format(gst::Format::Time).is_live(true).max_bytes(0).build();
        let jitter = gst::ElementFactory::make("rtpjitterbuffer")
            .property("latency", waited_for(codec.kind, waits))
            .property("do-lost", true)
            .property("max-misorder-time", 2000u32);
        let jitter = build(jitter)?;
        // (What it gives is taken from it on its way there.)
        let end = build(gst::ElementFactory::make("fakesink").property("sync", false).property("async", false))?;
        let order: [gst::Element; 3] = [source.clone().upcast(), jitter.clone(), end];

        let packed = match codec.name {
            "opus" => gst::Caps::builder("audio/x-opus").field("rate", 48000i32).field("channels", 2i32).field("channel-mapping-family", 0i32),
            "G722" => gst::Caps::builder("audio/G722").field("rate", 16000i32).field("channels", 1i32),
            "PCMU" => gst::Caps::builder("audio/x-mulaw").field("rate", 8000i32).field("channels", 1i32),
            "PCMA" => gst::Caps::builder("audio/x-alaw").field("rate", 8000i32).field("channels", 1i32),
            "VP8" => gst::Caps::builder("video/x-vp8"),
            "VP9" => gst::Caps::builder("video/x-vp9"),
            "AV1" => gst::Caps::builder("video/x-av1").field("stream-format", "obu-stream").field("alignment", "tu"),
            _ => gst::Caps::builder("video/x-h264").field("stream-format", "byte-stream").field("alignment", "au"),
        };
        let latency = waits as i64 * 1_000_000;
        let whole = AppSrc::builder().caps(&packed.build()).format(gst::Format::Time).is_live(true).min_latency(latency).max_bytes(0).build();
        let mut chain: Vec<gst::Element> = vec![whole.clone().upcast()];
        // (One that finds that it can't go on asks for a whole picture itself.)
        let decoder = |name: &'static str| gst::ElementFactory::make(name).property("automatic-request-sync-points", true);
        match codec.name {
            "opus" => chain.push(build(gst::ElementFactory::make("opusdec").property("plc", true).property("use-inband-fec", true))?),
            "G722" => chain.push(make("avdec_g722")?),
            "PCMU" => chain.push(make("mulawdec")?),
            "PCMA" => chain.push(make("alawdec")?),
            "VP8" => chain.push(build(decoder("vp8dec"))?),
            "VP9" => chain.push(build(decoder("vp9dec"))?),
            // (One thread a picture would hold back as many pictures as it has threads.)
            "AV1" => chain.push(match av1_decoder() {
                Some("dav1ddec") => build(decoder("dav1ddec").property("max-frame-delay", 1i64))?,
                _ => build(decoder("av1dec"))?,
            }),
            _ => chain.extend([make("h264parse")?, build(decoder("avdec_h264").property_from_str("thread-type", "slice"))?]),
        }
        let raw = if codec.kind == Kind::Audio {
            chain.extend([make("audioconvert")?, make("audioresample")?]);
            gst::Caps::builder("audio/x-raw").field("format", "F32LE").field("rate", 48000i32).field("channels", 2i32).field("layout", "interleaved").build()
        } else {
            chain.push(make("videoconvert")?);
            gst::Caps::builder("video/x-raw").field("format", "I420").build()
        };
        let end = || AppSink::builder().caps(&raw).sync(true).max_buffers(3).drop(true).async_(false).build();
        let sink = end();
        chain.push(sink.clone().upcast());
        let pipeline = gst::Pipeline::new();
        let mut sinks = vec![sink];
        let mut timed = vec![whole.clone()];
        let mut keys = None;
        if codec.kind == Kind::Audio {
            let source = AppSrc::builder().caps(&raw).format(gst::Format::Time).is_live(true).min_latency(latency).max_bytes(0).build();
            let sink = end();
            pipeline.add_many([source.upcast_ref::<gst::Element>(), sink.upcast_ref()]).map_err(|e| e.to_string())?;
            source.link(&sink).map_err(|e| e.to_string())?;
            sinks.push(sink);
            timed.push(source.clone());
            keys = Some(Keys { source, last: Mutex::default() });
        }
        pipeline.add_many(order.iter().chain(&chain)).map_err(|e| e.to_string())?;
        gst::Element::link_many(&order).map_err(|e| e.to_string())?;
        gst::Element::link_many(&chain).map_err(|e| e.to_string())?;

        // A picture that leans on one that is lost: the other side is asked for a whole one.
        let asking = Arc::new(Asking { connection, mid: mid.to_owned(), ssrc: AtomicU32::new(0), last: Mutex::default(), patience: patience.clone() });
        if let Some(pad) = whole.static_pad("src").filter(|_| codec.kind == Kind::Video) {
            let asking = asking.clone();
            pad.add_probe(gst::PadProbeType::EVENT_UPSTREAM, move |_, info| {
                if info.event().is_some_and(|e| gstreamer_video::ForceKeyUnitEvent::is(e)) {
                    asking.ask();
                    return gst::PadProbeReturn::Drop;
                }
                gst::PadProbeReturn::Ok
            });
        }

        let showing = Arc::new(Showing(whole.clone()));
        let beside: Arc<Mutex<HashMap<u16, Beside>>> = Arc::default();
        if let Some(pad) = jitter.static_pad("src") {
            let gatherer = Mutex::new(Packing::of(codec.name).map(Gatherer::new));
            let (asking, beside) = (asking.clone(), beside.clone());
            let exit: Weak<dyn Exit> = Arc::downgrade(&(showing.clone() as Arc<dyn Exit>));
            pad.add_probe(gst::PadProbeType::BUFFER | gst::PadProbeType::EVENT_DOWNSTREAM, move |_, info| {
                if let Some(s) = info.event().and_then(|e| e.structure()).filter(|s| s.name() == "GstRTPPacketLost") {
                    log::debug!("Given up in a call: {s}");
                    // (What unpacks sound fills the gap as best it can.)
                    if let Some(at) = s.get::<u64>("timestamp").ok().filter(|_| codec.kind == Kind::Audio) {
                        let length = s.get::<u64>("duration").ok().map(gst::ClockTime::from_nseconds);
                        whole.send_event(gst::event::Gap::builder(gst::ClockTime::from_nseconds(at)).duration(length).build());
                    }
                }
                let Some(buffer) = info.buffer() else { return gst::PadProbeReturn::Ok };
                let Ok(map) = buffer.map_readable() else { return gst::PadProbeReturn::Ok };
                let Some((head, payload)) = map.split_at_checked(12) else { return gst::PadProbeReturn::Ok };
                let (sequence, marker) = (u16::from_be_bytes([head[2], head[3]]), head[1] & 128 != 0);
                let time = u32::from_be_bytes([head[4], head[5], head[6], head[7]]);
                let about = lock(&beside).remove(&sequence);
                let mut frame = Frame {
                    codec,
                    data: Vec::new(),
                    look: Look::default(),
                    time,
                    ssrc: asking.ssrc.load(Ordering::Relaxed),
                    sources: Vec::new(),
                    rid: String::new(),
                    first_layer: true,
                    number: None,
                    leans_on: Vec::new(),
                    spatial: None,
                    temporal: None,
                    level: None,
                    sequence: None,
                    received: None,
                    way: Way::to(exit.clone(), 0, buffer.pts()),
                };
                if let Some(about) = about {
                    if let (Some(key), Some(keys)) = (about.key, &keys) {
                        keys.hear(key, time, buffer.pts());
                        return gst::PadProbeReturn::Ok;
                    }
                    (frame.received, frame.sources, frame.level) = (Some(about.received), about.sources, about.level);
                }
                if let Some(gatherer) = &mut *lock(&gatherer) {
                    let picture = gatherer.push(sequence, time, marker, payload);
                    if std::mem::take(&mut gatherer.asks) {
                        asking.ask();
                    }
                    let Some(picture) = picture else { return gst::PadProbeReturn::Ok };
                    (frame.data, frame.look, frame.time) = (picture.data, picture.look, picture.time);
                    (frame.spatial, frame.temporal, frame.level) = (Some(picture.spatial.unwrap_or(0)), Some(picture.temporal.unwrap_or(0)), None);
                } else if payload.is_empty() {
                    return gst::PadProbeReturn::Ok;
                } else {
                    (frame.data, frame.sequence) = (payload.to_vec(), Some(sequence));
                }
                gate.pass(frame);
                gst::PadProbeReturn::Ok
            });
        }

        let shape = Arc::new(Shape::default());
        let seen = shape.clone();
        let warned = AtomicBool::new(false);
        // (What the other side says is what the echo canceller of this side's microphone takes out.)
        let echo = (codec.kind == Kind::Audio).then(kweb_capture::Echo::new);
        let show = Arc::new(move |sample: gst::Sample| {
            if let Some(s) = sample.caps().and_then(|c| c.structure(0)) {
                seen.width.store(s.get::<i32>("width").unwrap_or(0) as u32, Ordering::Relaxed);
                seen.height.store(s.get::<i32>("height").unwrap_or(0) as u32, Ordering::Relaxed);
            } else if !warned.swap(true, Ordering::Relaxed) {
                log::warn!("What comes in a call has no shape");
            }
            seen.count.fetch_add(1, Ordering::Relaxed);
            if codec.kind == Kind::Video {
                log::trace!("It is shown: {:?}", sample.buffer().and_then(|b| b.pts()).map(|at| at.mseconds()));
            }
            feed.push(&sample);
            if let Some(echo) = &echo {
                echo.push(&sample);
            }
        });
        for sink in sinks {
            let show = show.clone();
            let new = move |sink: &AppSink| {
                show(sink.pull_sample().map_err(|_| gst::FlowError::Eos)?);
                Ok(gst::FlowSuccess::Ok)
            };
            sink.set_callbacks(AppSinkCallbacks::builder().new_sample(new).build());
        }
        pipeline.set_state(gst::State::Playing).map_err(|e| e.to_string())?;
        Ok(Self {
            codec,
            rid: OnceLock::new(),
            pipeline,
            source,
            shape,
            asking,
            beside,
            patience,
            arrivals: Mutex::default(),
            between: Packing::of(codec.name).filter(|p| matches!(p, Packing::Vp8 | Packing::Vp9)).map(|p| Mutex::new(Between::new(p))),
            waits: AtomicU32::new(waits),
            jitter,
            timed,
            _showing: showing,
        })
    }

    fn push(&self, p: &Packet, key: Option<[u8; 4]>) {
        // (A telephone's key has one time for as long as it is held.)
        let (late, overtaken) = if key.is_some() { (0, false) } else { lock(&self.arrivals).late(p.sequence, p.time, self.codec.clock, p.received) };
        let wait = self.patience.learn(p.received, late, overtaken);
        if self.waits.swap(wait, Ordering::Relaxed) != wait {
            log::debug!("What is late in a call is waited for {wait} ms ({})", self.codec.name);
            self.jitter.set_property("latency", waited_for(self.codec.kind, wait));
            for source in &self.timed {
                source.set_min_latency(wait as i64 * 1_000_000);
            }
            let _ = self.pipeline.recalculate_latency();
        }
        self.asking.ssrc.store(p.ssrc, Ordering::Relaxed);
        let mut beside = lock(&self.beside);
        // (Those that never came out again are forgotten.)
        if beside.len() > 4096 {
            beside.clear();
        }
        beside.insert(p.sequence as u16, Beside { received: p.received, level: p.level, sources: p.sources.clone(), key });
        drop(beside);
        // (When it should have come. By when it did, the jitter buffer took a queue that filled up on
        // the way for a new beginning, and what came after for much too early.)
        let due = self.source.current_running_time().map(|now| now.saturating_sub(gst::ClockTime::from_mseconds(late as u64)));
        self.give((p.sequence as u16, p.time, p.ssrc), p.marker, &p.payload, due);
        let nothing = self.between.as_ref().map(|between| lock(between).push(p.sequence, p.time, p.marker, &p.payload));
        for sequence in nothing.into_iter().flatten() {
            self.give((sequence as u16, p.time, p.ssrc), false, &[], due);
        }
    }

    /// Puts a packet into its place in the order.
    fn give(&self, (sequence, time, ssrc): (u16, u32, u32), marker: bool, payload: &[u8], due: Option<gst::ClockTime>) {
        let mut bytes = Vec::with_capacity(12 + payload.len());
        bytes.extend([0x80, self.codec.number | if marker { 0x80 } else { 0 }]);
        bytes.extend(sequence.to_be_bytes());
        bytes.extend(time.to_be_bytes());
        bytes.extend(ssrc.to_be_bytes());
        bytes.extend(payload);
        let mut buffer = gst::Buffer::from_mut_slice(bytes);
        if let Some(buffer) = buffer.get_mut() {
            buffer.set_dts(due);
            buffer.set_pts(due);
        }
        let _ = self.source.push_buffer(buffer);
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

    /// A track of 1280 by 720 of which each dot takes so many bits at least, over a line that
    /// takes so many: how many pictures of a hundred go out in the last ten seconds, and their step.
    fn fitted(fitting: &mut Fitting, now: &mut Instant, bits_a_dot: f64, rate: u64, seconds: u64) -> (u32, usize) {
        fitting.rate = rate;
        let mut gone = 0;
        for n in 0..seconds * 30 {
            *now += Duration::from_micros(33_333);
            let dots = 1280. * 720. * (SMALLER[fitting.step] as f64).powi(2) / 256.;
            if fitting.next(*now, Some(1280 * 720)).0 {
                fitting.given(*now, ((dots * bits_a_dot).max(rate as f64 / 30.) / 8.) as usize);
                gone += (n >= (seconds - 10) * 30) as u32;
            }
        }
        (gone / 3, fitting.step)
    }

    #[test]
    fn pictures_fit_the_line() {
        let (mut fitting, mut now) = (Fitting::default(), Instant::now());
        // 1.1 Mbit/s at least: there is room, then not, then hardly any, and then there is again.
        assert_eq!(fitted(&mut fitting, &mut now, 0.04, 2_500_000, 20), (100, 0));
        let (gone, step) = fitted(&mut fitting, &mut now, 0.04, 500_000, 30);
        assert!(gone > 95 && (1..=2).contains(&step), "{gone} {step}");
        let (gone, step) = fitted(&mut fitting, &mut now, 0.04, 100_000, 30);
        assert!(gone > 70 && step == 4, "{gone} {step}");
        let (gone, step) = fitted(&mut fitting, &mut now, 0.04, 2_500_000, 60);
        assert!(gone == 100 && step == 0, "{gone} {step}");
    }

    #[test]
    fn waits_as_long_as_late_ones_take() {
        let (patience, began) = (Patience::default(), Instant::now());
        let after = |ms: u64| began + Duration::from_millis(ms);
        let mut arrivals = Arrivals::default();
        // (A picture each 20 ms.)
        let mut come = |sequence: u64, ms: u64| {
            let (late, overtaken) = arrivals.late(sequence, 5000 + sequence as u32 * 1800, 90_000, after(ms));
            patience.learn(after(ms), late, overtaken)
        };
        for n in (0..50).filter(|n| *n != 40) {
            assert_eq!(come(n, n * 20), 80);
        }
        // It was sent again, 150 ms after its time.
        assert_eq!(come(40, 950), 200);
        // One that was away for as long as nobody waits.
        assert_eq!(come(52, 1040), 200);
        assert_eq!(come(51, 5000), 200);
        // A queue on the way: everything is later and later.
        for n in 250..300 {
            come(n, n * 20 + (n - 250) * 6);
        }
        assert_eq!(come(300, 6300), 280);
        // Then something is missing behind it.
        come(302, 6340);
        assert_eq!(come(301, 6420), 520);
        // And all is well again: after a while it is waited less long, step by step.
        for n in 400..1100 {
            come(n, n * 20);
        }
        assert_eq!(come(1100, 22_000), 360);
        for n in 1101..2100 {
            come(n, n * 20);
        }
        assert_eq!(come(2100, 42_000), 80);
        // The way there is five seconds longer from now on: soon that is no longer late.
        for n in 2101..2300 {
            come(n, n * 20 + 5000);
        }
        assert_eq!(arrivals.late(2300, 5000 + 2300 * 1800, 90_000, after(51_000)), (0, false));
    }
}
