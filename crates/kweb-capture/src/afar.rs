//! Devices, for a page process: it has none, and no way to any. Kite's process opens them, and
//! sends what they give, as it is, through a line for each: the page's side of it is a source
//! like others.

use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::net::Shutdown;
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use gstreamer as gst;
use gstreamer_video as video;
use kweb_bridge::{theirs, AnyHeard, Bytes, Handed, Known, Order, Question, Setting, Word};
use serde::{Deserialize, Serialize};

use crate::{lock, Device, Echo, Kind, Settings, Source, Track, Trouble, Wish};

#[derive(Serialize, Deserialize)]
pub(crate) enum Wanted {
    Device(Kind, Wish),
    /// What the user picks.
    Screen(Wish),
}

#[derive(Serialize, Deserialize)]
struct Given {
    settings: Settings,
    caps: String,
    line: Handed,
}

#[derive(Serialize, Deserialize)]
enum Failure {
    NoDevice,
    Refused,
    Unfit(String),
    Unreadable(String),
}

static OPEN: Question<Wanted, Result<Given, Failure>> = Question::with_slow("open a device", give);
static DEVICES: Question<(), Vec<Device>> = Question::with_slow("devices", |()| {
    let mut devices = crate::devices();
    for device in &mut devices {
        // (What they are called tells much of a person.)
        if !may_have(device.kind) {
            device.label.clear();
        }
        device.id = id_for_asker(&device.id);
    }
    devices
});
/// There are other devices than before.
pub(crate) static OTHERS: Order<()> = Order::new("other devices", |()| crate::tell_curious());
/// Whether an echo canceller wants to hear what calls play.
pub(crate) static CANCELS: Setting<bool> = Setting::new("a microphone cancels echoes");
type Played = (u64, String, Bytes);
static PLAYED: Word<Played> = Word::with("a call plays", hear);
static SILENT: Word<u64> = Word::with("a call plays no more", |id| {
    let echo = lock(&THEIRS).as_mut().and_then(|theirs| theirs.remove(&(asker(), id)));
    drop(echo);
});

pub fn known(known: &mut Known) {
    known.settings.push(&CANCELS);
    known.orders.push(&OTHERS);
    known.heard.extend([&OPEN as &dyn AnyHeard, &DEVICES, &PLAYED, &SILENT]);
}

// ---- on the page's side ----

pub(crate) fn devices() -> Vec<Device> {
    DEVICES.ask(()).unwrap_or_default()
}

pub(crate) fn open(wanted: Wanted) -> Result<Track, Trouble> {
    let unreadable = |e: &dyn std::fmt::Display| Trouble::Unreadable(e.to_string());
    let kind = match &wanted {
        Wanted::Device(kind, _) => *kind,
        Wanted::Screen(_) => Kind::Camera,
    };
    let given = OPEN.ask(wanted).ok_or_else(|| unreadable(&"Kite does not answer"))?;
    let Given { settings, caps, line } = given.map_err(|failure| match failure {
        Failure::NoDevice => Trouble::NoDevice,
        Failure::Refused => Trouble::Refused,
        Failure::Unfit(what) => Trouble::Unfit(["width", "height", "frameRate", "sampleRate"].into_iter().find(|known| *known == what).unwrap_or("")),
        Failure::Unreadable(why) => Trouble::Unreadable(why),
    })?;
    gst::init().map_err(|e| unreadable(&e))?;
    let caps: gst::Caps = caps.parse().map_err(|e| unreadable(&e))?;
    let line = UnixStream::from(line.0);
    let reads = line.try_clone().map_err(|e| unreadable(&e))?;
    let source = Source::from_afar(kind, settings, caps.clone(), line);
    let (track, listeners, weak) = (Track::of(source.clone()), source.listeners.clone(), Arc::downgrade(&source));
    let hears = std::thread::Builder::new().name("kweb-capture".into()).spawn(move || {
        read(reads, caps, |sample, stand_in| crate::hand_out(&listeners, sample, stand_in));
        if let Some(source) = weak.upgrade() {
            source.gone();
        }
    });
    hears.map_err(|e| unreadable(&e))?;
    Ok(track)
}

/// Until there is no more.
fn read(mut line: UnixStream, mut caps: gst::Caps, give: impl Fn(&gst::Sample, &crate::StandIn)) {
    let stand_in = crate::StandIn::default();
    let mut head = [0; 5];
    while line.read_exact(&mut head).is_ok() {
        let mut data = vec![0; u32::from_le_bytes([head[1], head[2], head[3], head[4]]) as usize];
        if line.read_exact(&mut data).is_err() {
            return;
        }
        match head[0] {
            CAPS => match std::str::from_utf8(&data).ok().and_then(|text| text.parse().ok()) {
                Some(other) => caps = other,
                None => return,
            },
            SAMPLE => give(&gst::Sample::builder().buffer(&gst::Buffer::from_mut_slice(data)).caps(&caps).build(), &stand_in),
            _ => return,
        }
    }
}

/// What a call plays, for the echo canceller in Kite's process, if there is one.
pub(crate) fn play(id: u64, sample: &gst::Sample) {
    if CANCELS.get() != Some(true) {
        return;
    }
    if let (Some(caps), Some(data)) = (sample.caps(), sample.buffer().and_then(|buffer| buffer.map_readable().ok())) {
        PLAYED.tell((id, caps.to_string(), Bytes(data.to_vec())));
    }
}

pub(crate) fn play_no_more(id: u64) {
    SILENT.tell(id);
}

// ---- on Kite's ----

/// The pages the user lets have a camera, or a microphone, each with its process.
static ALLOWED: Mutex<Vec<(u64, u64, Kind)>> = Mutex::new(Vec::new());
/// Whether a process says that its pages have one ([`crate::set_signs`]).
pub(crate) static SIGNS: OnceLock<fn(u64, Kind) -> bool> = OnceLock::new();
/// How long it has to say so: it does at once, unless it is very busy.
const TO_SAY_SO: Duration = Duration::from_secs(10);

pub(crate) fn allow(process: u64, page: u64, camera: bool, microphone: bool) {
    let mut allowed = lock(&ALLOWED);
    // (What was for pages that are there no more goes with them.)
    allowed.retain(|(process, page, _)| theirs::process_of_page(*page) == Some(*process));
    for (kind, yes) in [(Kind::Camera, camera), (Kind::Microphone, microphone)] {
        if yes && !allowed.contains(&(process, page, kind)) {
            allowed.push((process, page, kind));
        }
    }
}

pub(crate) fn disallow(view: u64) {
    lock(&ALLOWED).retain(|(process, page, _)| theirs::page_of(*process, *page).is_some_and(|page| page.view != view));
}

fn may_have(kind: Kind) -> bool {
    let is_there = |process, page| theirs::process_of_page(page) == Some(process);
    kweb_bridge::caller()
        .is_none_or(|(process, _)| lock(&ALLOWED).iter().any(|(whose, page, what)| (*whose, *what) == (process, kind) && is_there(process, *page)))
}

/// Whether a process shows the sign for what it has of a device.
struct Sign {
    process: u64,
    kind: Kind,
    last: Instant,
    is_shown: bool,
}

impl Sign {
    /// Whether it is to get what comes from the device now: not without the sign. (A page may
    /// be held up, by a question of its own say, and shows it after: it goes on then.)
    fn is_shown(&mut self) -> bool {
        if self.is_shown && self.last.elapsed() < TO_SAY_SO {
            return true;
        }
        let is_shown = SIGNS.get().is_none_or(|shown| shown(self.process, self.kind))
            || self.is_shown && !theirs::refused(self.process, format_args!("have a {:?} without saying so", self.kind));
        (self.last, self.is_shown) = (Instant::now(), is_shown);
        is_shown
    }
}

/// What the process that asks knows a device by: the name of the system's tells its make.
fn id_for_asker(id: &str) -> String {
    match kweb_bridge::caller() {
        Some((_, whose)) => crate::page_name(&whose.site, whose.private, id),
        None => id.to_owned(),
    }
}

const CAPS: u8 = b'c';
const SAMPLE: u8 = b's';

fn asker() -> u64 {
    kweb_bridge::caller().map_or(0, |(process, _)| process)
}

/// What calls in page processes play, by the process and its number for it.
type Theirs = HashMap<(u64, u64), Echo>;
static THEIRS: Mutex<Option<Theirs>> = Mutex::new(None);

fn hear((id, caps, data): Played) {
    static CLEARS: std::sync::Once = std::sync::Once::new();
    CLEARS.call_once(|| {
        kweb_bridge::on_gone(|process| {
            let mut gone = Vec::new();
            if let Some(theirs) = lock(&THEIRS).as_mut() {
                gone.extend(theirs.extract_if(|(whose, _), _| *whose == process));
            }
        });
    });
    // (Sound like a call's, and nothing else.)
    let Some(info) = caps.parse::<gst::Caps>().ok().filter(|caps| caps.is_fixed()) else { return };
    let Ok(sound) = gstreamer_audio::AudioInfo::from_caps(&info) else { return };
    if sound.channels() > 8 || data.0.is_empty() || data.0.len() % sound.bpf() as usize != 0 {
        return;
    }
    let sample = gst::Sample::builder().buffer(&gst::Buffer::from_mut_slice(data.0)).caps(&info).build();
    let mut theirs = lock(&THEIRS);
    let theirs = theirs.get_or_insert_default();
    let key = (asker(), id);
    if theirs.len() < 256 || theirs.contains_key(&key) {
        theirs.entry(key).or_default().push_here(&sample);
    }
}

fn give(mut wanted: Wanted) -> Result<Given, Failure> {
    if let Wanted::Device(kind, wish) = &mut wanted {
        if !theirs::caller_may(may_have(*kind), format_args!("have a {kind:?} without being let")) {
            return Err(Failure::Refused);
        }
        if let Some(wished) = &mut wish.device {
            let found = crate::devices().into_iter().find(|device| id_for_asker(&device.id) == *wished);
            *wished = found.ok_or(Failure::NoDevice)?.id;
        }
    }
    let unreadable = |e: std::io::Error| Failure::Unreadable(e.to_string());
    let device_of = match &wanted {
        Wanted::Device(kind, _) => kweb_bridge::caller().map(|(process, _)| (process, *kind)),
        Wanted::Screen(_) => None,
    };
    let track = match wanted {
        Wanted::Device(kind, wish) => crate::open(kind, &wish),
        Wanted::Screen(wish) => crate::screen::share(&wish),
    };
    let track = track.map_err(|trouble| match trouble {
        Trouble::NoDevice => Failure::NoDevice,
        Trouble::Refused => Failure::Refused,
        Trouble::Unfit(what) => Failure::Unfit(what.to_owned()),
        Trouble::Unreadable(why) => Failure::Unreadable(why),
    })?;
    let (ours, theirs) = UnixStream::pair().map_err(unreadable)?;
    let caps = track.0.source.caps.as_ref().map(|caps| caps.to_string()).unwrap_or_default();
    let mut settings = track.settings();
    settings.device = id_for_asker(&settings.device);
    let given = Given { settings, caps: caps.clone(), line: Handed(theirs.into()) };
    let line = Arc::new(Line { waits: Mutex::default(), more: Condvar::new(), most: if track.kind() == Kind::Camera { 2 } else { 25 } });
    let _ = std::thread::Builder::new()
        .name("kweb-capture".into())
        .spawn(move || {
            let _listens = track.listen_by_line(line.clone());
            let mut sign = device_of.map(|(process, kind)| Sign { process, kind, last: Instant::now(), is_shown: true });
            line.write_all(ours, caps, || sign.as_mut().is_none_or(Sign::is_shown));
            track.stop();
        })
        .map_err(unreadable)?;
    Ok(given)
}

/// What waits to be sent to a page.
pub(crate) struct Line {
    waits: Mutex<Waits>,
    more: Condvar,
    /// (Who does not keep up misses the oldest.)
    most: usize,
}

#[derive(Default)]
struct Waits {
    samples: VecDeque<(gst::Buffer, Option<gst::Caps>)>,
    over: bool,
}

impl Line {
    pub(crate) fn put(&self, buffer: gst::Buffer, caps: Option<&gst::CapsRef>) {
        let mut waits = lock(&self.waits);
        if waits.samples.len() >= self.most {
            waits.samples.pop_front();
        }
        waits.samples.push_back((buffer, caps.map(ToOwned::to_owned)));
        self.more.notify_one();
    }

    pub(crate) fn end(&self) {
        lock(&self.waits).over = true;
        self.more.notify_one();
    }

    /// Until there is no more, or the page's side is gone. What comes while the page may not
    /// have it (`may_have`) is left out.
    fn write_all(&self, mut to: UnixStream, mut known: String, mut may_have: impl FnMut() -> bool) {
        let mut said: Option<gst::Caps> = None;
        loop {
            let next = {
                let mut waits = lock(&self.waits);
                loop {
                    if let Some(next) = waits.samples.pop_front() {
                        break Some(next);
                    }
                    if waits.over || is_gone(&to) {
                        break None;
                    }
                    waits = self.more.wait_timeout(waits, Duration::from_millis(500)).unwrap_or_else(|e| e.into_inner()).0;
                }
            };
            let Some((buffer, caps)) = next else { break };
            if !may_have() {
                if is_gone(&to) {
                    break;
                }
                continue;
            }
            let mut sent = Ok(());
            if caps.is_some() && caps != said {
                let text = caps.as_ref().map(|caps| caps.to_string()).unwrap_or_default();
                if text != known {
                    sent = message(&mut to, CAPS, text.as_bytes());
                    known = text;
                }
                said = caps;
            }
            let Some(data) = flat(&buffer, said.as_ref()) else { continue };
            if sent.and_then(|()| message(&mut to, SAMPLE, &data)).is_err() {
                break;
            }
        }
        let _ = to.shutdown(Shutdown::Both);
    }
}

fn message(to: &mut UnixStream, kind: u8, data: &[u8]) -> std::io::Result<()> {
    let length = u32::try_from(data.len()).map_err(std::io::Error::other)?.to_le_bytes();
    to.write_all(&[kind, length[0], length[1], length[2], length[3]])?;
    to.write_all(data)
}

fn is_gone(line: &UnixStream) -> bool {
    let mut asked = libc::pollfd { fd: line.as_raw_fd(), events: 0, revents: 0 };
    // SAFETY: one structure, as is said, with a descriptor that is open.
    unsafe { libc::poll(&mut asked, 1, 0) > 0 }
}

/// The samples one after the other, without what a camera's memory may have between the rows of
/// a picture.
fn flat(buffer: &gst::Buffer, caps: Option<&gst::Caps>) -> Option<Vec<u8>> {
    if let (Some(caps), Some(meta)) = (caps, buffer.meta::<video::VideoMeta>()) {
        let info = video::VideoInfo::from_caps(caps).ok()?;
        if meta.stride() != info.stride() || meta.offset() != info.offset() {
            let mut whole = gst::Buffer::with_size(info.size()).ok()?;
            let from = video::VideoFrameRef::from_buffer_ref_readable(buffer, &info).ok()?;
            let mut to = video::VideoFrameRef::from_buffer_ref_writable(whole.get_mut()?, &info).ok()?;
            from.copy(&mut to).ok()?;
            drop(to);
            return Some(whole.map_readable().ok()?.to_vec());
        }
    }
    Some(buffer.map_readable().ok()?.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A device's sound through a line, read as a page's process does.
    #[test]
    fn samples_arrive_in_their_order() {
        gst::init().unwrap();
        let caps: gst::Caps = "audio/x-raw,format=F32LE,rate=48000,channels=1,layout=interleaved".parse().unwrap();
        let other: gst::Caps = "audio/x-raw,format=F32LE,rate=48000,channels=2,layout=interleaved".parse().unwrap();
        let line = Line { waits: Mutex::default(), more: Condvar::new(), most: 3 };
        for (number, caps) in [(1u8, &caps), (2, &caps), (3, &other), (4, &other)] {
            line.put(gst::Buffer::from_slice(vec![number; 8]), Some(caps));
        }
        line.end();
        let (ours, theirs) = UnixStream::pair().unwrap();
        line.write_all(ours, caps.to_string(), || true);
        let heard = Mutex::new(Vec::new());
        read(theirs, caps.clone(), |sample, _| {
            lock(&heard).push((sample.buffer().unwrap().map_readable().unwrap()[0], sample.caps_owned().unwrap()));
        });
        // (The first is missed: there is room for three.)
        assert_eq!(*lock(&heard), [(2, caps), (3, other.clone()), (4, other)]);
    }

    /// What comes while the page may not have it is left out, and the line goes on after.
    #[test]
    fn a_page_without_the_sign_waits_for_it() {
        gst::init().unwrap();
        let caps: gst::Caps = "audio/x-raw,format=F32LE,rate=48000,channels=1,layout=interleaved".parse().unwrap();
        let line = Line { waits: Mutex::default(), more: Condvar::new(), most: 5 };
        for number in 1u8..=4 {
            line.put(gst::Buffer::from_slice(vec![number; 8]), Some(&caps));
        }
        line.end();
        let (ours, theirs) = UnixStream::pair().unwrap();
        let mut asked = 0;
        line.write_all(ours, caps.to_string(), || {
            asked += 1;
            !(2..=3).contains(&asked)
        });
        let heard = Mutex::new(Vec::new());
        read(theirs, caps, |sample, _| lock(&heard).push(sample.buffer().unwrap().map_readable().unwrap()[0]));
        assert_eq!(*lock(&heard), [1, 4]);
    }

    /// Rows with something between them come without it.
    #[test]
    fn pictures_are_flat() {
        gst::init().unwrap();
        let caps: gst::Caps = "video/x-raw,format=GRAY8,width=2,height=2,framerate=30/1".parse().unwrap();
        let mut buffer = gst::Buffer::from_mut_slice(vec![1, 2, 0, 0, 0, 0, 0, 0, 3, 4, 0, 0, 0, 0, 0, 0]);
        video::VideoMeta::add_full(buffer.get_mut().unwrap(), video::VideoFrameFlags::empty(), video::VideoFormat::Gray8, 2, 2, &[0], &[8]).unwrap();
        let data = flat(&buffer, Some(&caps)).unwrap();
        assert_eq!((&data[..2], &data[4..6]), (&[1, 2][..], &[3, 4][..]));
    }
}
