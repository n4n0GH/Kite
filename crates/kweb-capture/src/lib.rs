//! The camera and the microphone, for pages the user lets have them
//! (`navigator.mediaDevices`). A device is opened once, however many tracks of however many
//! pages are of it, and what it gives goes to all that listen, as it is: raw pictures and
//! sound. With the last track it is let go, and its light goes out. All of that in Kite's process:
//! a page's has no devices ([`afar`]).
//!
//! `KWEB_TEST_CAPTURE` puts made-up devices in the place of the real ones, for tests: none is
//! ever opened then. ("none": there are none; "busy": they can't be opened.)

mod afar;
pub use afar::known;
mod echo;
pub use echo::Echo;
mod modes;
pub mod record;
mod samples;
pub mod screen;

pub use modes::Range;
pub use samples::Samples;

use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app::{AppSink, AppSinkCallbacks, AppSrc};
use kweb_bridge::Role;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::os::fd::{IntoRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, Weak};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
pub enum Kind {
    Camera,
    Microphone,
}

/// A device there is.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Device {
    pub kind: Kind,
    /// The system's name for it, the same after a restart. Not for pages: it says too much.
    pub id: String,
    /// What people call it.
    pub label: String,
    /// The one the system uses if none is named.
    pub is_default: bool,
}

/// What a page would like of a device.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Wish {
    /// `Device::id`; None: the system's choice.
    pub device: Option<String>,
    pub width: Range,
    pub height: Range,
    pub frame_rate: Range,
    pub sample_rate: Range,
    /// What is done to the sound, as the page would have it.
    pub processing: Processing,
}

/// What is done to a microphone's sound: echoes of what is played taken out, noise taken out,
/// and the loudness kept even. All on unless a page says otherwise, as in Firefox.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Processing {
    pub echo: bool,
    pub noise: bool,
    pub gain: bool,
}

impl Default for Processing {
    fn default() -> Self {
        Self { echo: true, noise: true, gain: true }
    }
}

impl Processing {
    pub const NONE: Self = Self { echo: false, noise: false, gain: false };
}

/// What it got.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    pub device: String,
    pub label: String,
    pub width: u32,
    pub height: u32,
    pub frame_rate: f64,
    pub sample_rate: u32,
    pub channels: u32,
    /// What is done to the sound (a microphone's).
    pub processing: Processing,
    /// What is shared, for a screen's track: "monitor" or "window"; empty for a device's.
    pub surface: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Trouble {
    NoDevice,
    /// The user said no (a screen not picked).
    Refused,
    /// The device can't do this: the property's name.
    Unfit(&'static str),
    /// It is there, and can't be opened (another program has it).
    Unreadable(String),
}

fn lock<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(|e| e.into_inner())
}

// ---- devices ----

/// How a camera is reached where its device can't be (in a sandbox): whether there is one, and
/// a connection to PipeWire on which there is nothing but cameras.
pub struct CameraDoor {
    pub present: Box<dyn Fn() -> bool + Send + Sync>,
    pub open: Box<dyn Fn() -> Result<OwnedFd, String> + Send + Sync>,
}
static DOOR: OnceLock<CameraDoor> = OnceLock::new();

pub fn set_camera_door(door: CameraDoor) {
    let _ = DOOR.set(door);
}

const BY_THE_DOOR: &str = "the desktop's";

fn test() -> Option<String> {
    std::env::var("KWEB_TEST_CAPTURE").ok()
}

/// The user lets a page (`kweb_bridge::theirs`) of a process have these, for as long as it is
/// there. (In Kite's process.)
pub fn allow(process: u64, page: u64, camera: bool, microphone: bool) {
    afar::allow(process, page, camera, microphone);
}

/// The user takes back what the pages of a tab were let have. (In Kite's process.)
pub fn disallow(view: u64) {
    afar::disallow(view);
}

/// How Kite knows whether a process says that its pages have a camera or a microphone, and so
/// whether the user sees a sign of it: one that has a device and doesn't say so loses it.
pub fn set_signs(shown: fn(u64, Kind) -> bool) {
    let _ = afar::SIGNS.set(shown);
}

/// The devices there are. (It takes a while: not for a page's thread.)
pub fn devices() -> Vec<Device> {
    if kweb_bridge::role() == Role::Page {
        return afar::devices();
    }
    if let Some(test) = test() {
        let device = |kind, id: &str, label: &str, is_default| Device { kind, id: id.into(), label: label.into(), is_default };
        return if test == "none" {
            Vec::new()
        } else {
            vec![
                device(Kind::Camera, "test-camera", "Test Camera", true),
                device(Kind::Camera, "other-camera", "Other Camera", false),
                device(Kind::Microphone, "test-microphone", "Test Microphone", true),
            ]
        };
    }
    let mut all: Vec<Device> = found().into_iter().map(|(device, _)| device).collect();
    if DOOR.get().is_some_and(|door| (door.present)()) {
        all.retain(|device| device.kind != Kind::Camera);
        all.push(Device { kind: Kind::Camera, id: BY_THE_DOOR.into(), label: "Camera".into(), is_default: true });
    }
    all
}

fn id_of(device: &gst::Device) -> String {
    let properties = device.properties();
    let text = |name: &str| properties.as_ref().and_then(|p| p.get::<String>(name).ok());
    ["node.name", "device.path", "api.v4l2.path", "device.bus_path"]
        .iter()
        .find_map(|name| text(name))
        .or_else(|| device.find_property("internal-name").and_then(|_| device.property::<Option<String>>("internal-name")))
        .unwrap_or_else(|| device.display_name().to_string())
}

// ---- what is plugged in and out while something is open ----

const SOUND: &str = "pulsedeviceprovider";
const PICTURES: &str = "v4l2deviceprovider";
static WATCHERS: Mutex<Vec<gst::DeviceProvider>> = Mutex::new(Vec::new());
type Curious = Arc<Mutex<Box<dyn Fn() + Send>>>;
static CURIOUS: Mutex<Vec<(u64, Curious)>> = Mutex::new(Vec::new());

/// While it is held, the function is called when there are other devices than before. (Looked
/// for only while a device is open.)
pub struct Watch(u64);

pub fn on_change(tell: Box<dyn Fn() + Send>) -> Watch {
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    lock(&CURIOUS).push((id, Arc::new(Mutex::new(tell))));
    Watch(id)
}

impl Drop for Watch {
    fn drop(&mut self) {
        lock(&CURIOUS).retain(|(id, _)| *id != self.0);
    }
}

fn tell_curious() {
    let curious: Vec<_> = lock(&CURIOUS).iter().map(|(_, tell)| tell.clone()).collect();
    curious.iter().for_each(|tell| lock(tell)());
}

/// A sound server lets one who records go on with another microphone when his is gone: it is not
/// what the page was given, nor what the user has allowed it.
fn watch(on: bool) {
    let mut watchers = lock(&WATCHERS);
    if !on {
        for provider in watchers.drain(..) {
            provider.bus().unset_sync_handler();
            provider.stop();
        }
        return;
    }
    if !watchers.is_empty() || test().is_some() {
        return;
    }
    for name in [SOUND, PICTURES] {
        let Some(provider) = gst::DeviceProviderFactory::by_name(name) else { continue };
        if provider.start().is_err() {
            continue;
        }
        let bus = provider.bus();
        // (Those that are there already come as new ones.)
        while bus.pop().is_some() {}
        bus.set_sync_handler(|_, message| {
            let gone = match message.view() {
                gst::MessageView::DeviceRemoved(m) => Some(id_of(&m.device())),
                gst::MessageView::DeviceAdded(_) => None,
                _ => return gst::BusSyncReply::Drop,
            };
            // (Not on the sound server's thread, which is held meanwhile.)
            std::thread::spawn(move || {
                if let Some(gone) = gone {
                    let open: Vec<_> = lock(&OPEN).iter().flatten().filter(|((_, id, _), _)| *id == gone).filter_map(|(_, source)| source.upgrade()).collect();
                    open.iter().for_each(|source| source.gone());
                }
                afar::OTHERS.give(());
            });
            gst::BusSyncReply::Drop
        });
        watchers.push(provider);
    }
}

fn found() -> Vec<(Device, gst::Device)> {
    if gst::init().is_err() {
        return Vec::new();
    }
    // (Not all that GStreamer can ask at once: beside the sound server it would ask the sound
    // cards themselves, which opens each for a moment, and lists every microphone twice, once as
    // one that is busy.)
    let asked = |class: &str, providers: [&str; 2]| -> Vec<gst::Device> {
        let answers = providers.iter().filter_map(|name| Some(gst::DeviceProviderFactory::by_name(name)?.devices()));
        let first = answers.into_iter().find(|devices| !devices.is_empty());
        first.into_iter().flatten().filter(|device| device.has_classes(class)).collect()
    };
    let cameras = asked("Video/Source", [PICTURES, "pipewiredeviceprovider"]).into_iter().map(|device| (Kind::Camera, device));
    let microphones = asked("Audio/Source", [SOUND, "alsadeviceprovider"]).into_iter().map(|device| (Kind::Microphone, device));
    let mut all = Vec::<(Device, gst::Device)>::new();
    for (kind, device) in cameras.chain(microphones) {
        let properties = device.properties();
        let text = |name: &str| properties.as_ref().and_then(|p| p.get::<String>(name).ok());
        let label = device.display_name().to_string();
        let id = id_of(&device);
        // (What the loudspeakers play is offered as a source as well.)
        let is_monitor =
            text("device.class").as_deref() == Some("monitor") || id.ends_with(".monitor") || text("media.class").is_some_and(|c| c.contains("Sink"));
        if is_monitor || all.iter().any(|(known, _)| known.id == id && known.kind == kind) {
            continue;
        }
        let is_default = properties.as_ref().and_then(|p| p.get::<bool>("is-default").ok()).unwrap_or(false);
        all.push((Device { kind, id, label, is_default }, device));
    }
    for kind in [Kind::Camera, Kind::Microphone] {
        if !all.iter().any(|(device, _)| device.kind == kind && device.is_default) {
            if let Some((first, _)) = all.iter_mut().find(|(device, _)| device.kind == kind) {
                first.is_default = true;
            }
        }
    }
    all
}

// ---- names for pages ----

static SALT: OnceLock<[u8; 32]> = OnceLock::new();

/// What makes pages' names for devices this profile's own: 32 random bytes that stay the same.
/// (Once, and before any page asks. Without it they are others each time.)
pub fn set_salt(salt: [u8; 32]) {
    let _ = SALT.set(salt);
}

fn random() -> [u8; 32] {
    use std::hash::{BuildHasher, Hasher};
    let mut bytes = [0; 32];
    for part in bytes.chunks_mut(8) {
        part.copy_from_slice(&std::collections::hash_map::RandomState::new().build_hasher().finish().to_ne_bytes());
    }
    bytes
}

/// What a site calls a device (`deviceId`): the same each time, and nothing another site could
/// put with its own name for it. In private windows until the program ends.
pub fn page_name(origin: &str, private: bool, device: &str) -> String {
    use sha2::Digest;
    static PRIVATE: OnceLock<[u8; 32]> = OnceLock::new();
    let salt = if private { PRIVATE.get_or_init(random) } else { SALT.get_or_init(random) };
    let hash = sha2::Sha256::new().chain_update(salt).chain_update(origin).chain_update([0]).chain_update(device).finalize();
    hash.iter().map(|byte| format!("{byte:02x}")).collect()
}

// ---- an open device ----

type Listeners = Mutex<Vec<Ear>>;

/// Where what a track gives goes.
#[derive(Clone)]
enum To {
    Pipeline(AppSrc),
    /// To a page process.
    Line(Arc<afar::Line>),
}

/// One that plays or hears a track, in a pipeline of its own with its own time.
struct Ear {
    id: u64,
    track: Weak<TrackInner>,
    to: To,
    /// What it was given last was for this time.
    last: gst::ClockTime,
    /// What it was told the pictures are like: those of a `Feed` change.
    caps: Option<gst::Caps>,
    /// It is paused, and has been given the one picture (or sound) it needs for that: what it
    /// doesn't play it misses, or it would play on from there, late for good.
    rests: bool,
}

impl Ear {
    fn give(&mut self, mut buffer: gst::Buffer, caps: Option<&gst::CapsRef>) {
        let to = match &self.to {
            To::Pipeline(to) => to,
            To::Line(line) => return line.put(buffer, caps),
        };
        let time = match to.current_state() {
            gst::State::Playing => {
                self.rests = false;
                let Some(now) = to.current_running_time() else { return };
                now.max(self.last + gst::ClockTime::from_useconds(1))
            }
            gst::State::Paused if !self.rests => {
                self.rests = true;
                self.last
            }
            _ => return,
        };
        self.last = time;
        if let Some(caps) = caps.filter(|caps| self.caps.as_deref() != Some(caps)) {
            self.caps = Some(caps.to_owned());
            to.set_caps(self.caps.as_ref());
        }
        let b = buffer.make_mut();
        b.set_pts(time);
        b.set_dts(None);
        let _ = to.push_buffer(buffer);
    }
}

/// What a track that is switched off gives: black, or silence, like what comes.
type StandIn = Mutex<Option<(gst::Caps, usize, gst::Buffer)>>;

fn hand_out(listeners: &Listeners, sample: &gst::Sample, stand_in: &StandIn) {
    let (Some(buffer), Some(caps)) = (sample.buffer(), sample.caps()) else { return };
    // (Let go of without the lock: a track that ends with its last holder takes it.)
    let mut held = Vec::new();
    let mut listeners = lock(listeners);
    for ear in listeners.iter_mut() {
        let Some(track) = ear.track.upgrade() else { continue };
        held.push(track.clone());
        let buffer = if track.enabled.load(Ordering::Relaxed) {
            buffer.to_owned()
        } else {
            let mut stand_in = lock(stand_in);
            let fits = stand_in.as_ref().is_some_and(|(c, size, _)| **c == *caps && *size == buffer.size());
            if !fits {
                *stand_in = Some((caps.to_owned(), buffer.size(), modes::nothing_like(sample)));
            }
            match &*stand_in {
                Some((_, _, nothing)) => nothing.copy(),
                None => continue,
            }
        };
        ear.give(buffer, Some(caps));
    }
    drop(listeners);
}

/// What gives a track its pictures or its sound where no device does: the other side of a call,
/// a canvas, what a page mixes. Raw (I420 pictures, interleaved F32LE sound), in real time.
pub struct Feed {
    source: Weak<Source>,
    listeners: Arc<Listeners>,
    stand_in: StandIn,
}

impl Feed {
    pub fn push(&self, sample: &gst::Sample) {
        if let (Some(source), Some(s)) = (self.source.upgrade(), sample.caps().and_then(|c| c.structure(0))) {
            let size = (s.get::<i32>("width").unwrap_or(0) as u32, s.get::<i32>("height").unwrap_or(0) as u32);
            let mut settings = lock(&source.settings);
            if source.key.0 == Kind::Camera && (settings.width, settings.height) != size {
                (settings.width, settings.height) = size;
            }
        }
        hand_out(&self.listeners, sample, &self.stand_in);
    }

    /// A picture of RGBA dots, row after row.
    pub fn push_rgba(&self, width: u32, height: u32, dots: Vec<u8>) {
        let caps = gst::Caps::builder("video/x-raw")
            .field("format", "RGBA")
            .field("width", width as i32)
            .field("height", height as i32)
            .field("framerate", gst::Fraction::new(0, 1))
            .field("pixel-aspect-ratio", gst::Fraction::new(1, 1))
            .build();
        let sample = gst::Sample::builder().buffer(&gst::Buffer::from_mut_slice(dots)).caps(&caps).build();
        self.push(&sample);
    }

    /// Whether its tracks are there yet.
    pub fn is_there(&self) -> bool {
        self.source.upgrade().is_some()
    }

    /// Whether anyone looks or listens.
    pub fn is_wanted(&self) -> bool {
        !lock(&self.listeners).is_empty()
    }

    /// There is no more: the tracks end, and their pages are told.
    pub fn end(&self) {
        if let Some(source) = self.source.upgrade() {
            source.gone();
        }
    }
}

struct Source {
    key: (Kind, String, Processing),
    /// None once it is closed.
    pipeline: Mutex<Option<gst::Pipeline>>,
    /// (None: a `Feed` says with each picture what it is like.)
    caps: Option<gst::Caps>,
    settings: Mutex<Settings>,
    listeners: Arc<Listeners>,
    tracks: Mutex<Vec<Weak<TrackInner>>>,
    closed: AtomicBool,
    /// (The echo canceller's probe, for as long as it is open.)
    _echo: Option<echo::Listening>,
    /// (A shared screen's: ends the portal's session when it closes.)
    session: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    /// (In a page process: it is Kite's, which is told here when it is over.)
    line: Mutex<Option<UnixStream>>,
}

/// The devices that are open, by kind and name.
type Open = HashMap<(Kind, String, Processing), Weak<Source>>;
static OPEN: Mutex<Option<Open>> = Mutex::new(None);
static NEXT: AtomicU64 = AtomicU64::new(1);

impl Source {
    /// One of Kite's process.
    fn from_afar(kind: Kind, settings: Settings, caps: gst::Caps, line: UnixStream) -> Arc<Self> {
        Arc::new(Source {
            session: Mutex::new(None),
            _echo: None,
            key: (kind, settings.device.clone(), settings.processing),
            pipeline: Mutex::new(None),
            caps: Some(caps),
            settings: Mutex::new(settings),
            listeners: Arc::default(),
            tracks: Mutex::default(),
            closed: AtomicBool::new(false),
            line: Mutex::new(Some(line)),
        })
    }

    fn open(kind: Kind, wish: &Wish) -> Result<Arc<Self>, Trouble> {
        gst::init().map_err(|e| Trouble::Unreadable(e.to_string()))?;
        let made = if let Some(test) = test() { Self::test_elements(kind, wish, &test)? } else { Self::elements(kind, wish)? };
        Self::open_made(kind, wish, made, None)
    }

    /// One of the elements given (a shared screen's, `screen`): `session` ends what gives them
    /// when it closes.
    fn open_made(
        kind: Kind,
        wish: &Wish,
        (device, elements, mode): (Device, Vec<gst::Element>, modes::Mode),
        session: Option<(String, Box<dyn FnOnce() + Send>)>,
    ) -> Result<Arc<Self>, Trouble> {
        let (surface, session) = session.unzip();
        // (Made-up devices are not worked on, as in Firefox: their steady tone would be taken for
        // noise. They say what was asked for.)
        let worked_on = kind == Kind::Microphone && has_processing() && test().is_none();
        let processing = if worked_on { wish.processing } else { Processing::NONE };
        let key = (kind, device.id.clone(), processing);
        // (Held until it is open: two who want the same device at once get the same.)
        let mut open = lock(&OPEN);
        let open = open.get_or_insert_with(HashMap::new);
        if let Some(source) = open.get(&key).and_then(Weak::upgrade).filter(|source| !source.closed.load(Ordering::Acquire)) {
            return Ok(source);
        }
        let unreadable = |e: &dyn std::fmt::Display| Trouble::Unreadable(e.to_string());
        let pipeline = gst::Pipeline::new();
        let sink = AppSink::builder().caps(&modes::output_caps(kind, &mode)).sync(false).drop(true).max_buffers(4).build();
        let mut chain = elements;
        let most = mode.most;
        for name in modes::converters(kind, &mode) {
            chain.push(gst::ElementFactory::make(name).build().map_err(|e| unreadable(&e))?);
        }
        // (The canceller hears what is played by the probe: that is there before it starts.)
        let echo = (processing != Processing::NONE).then(echo::listen).flatten();
        if processing != Processing::NONE {
            let caps = gst::Caps::builder("audio/x-raw")
                .field("format", "S16LE")
                .field("layout", "interleaved")
                .field("rate", 48000i32)
                .field("channels", 1i32)
                .build();
            let dsp = gst::ElementFactory::make("webrtcdsp")
                .property("probe", echo::PROBE)
                .property("echo-cancel", processing.echo && echo.is_some())
                .property("noise-suppression", processing.noise)
                .property("gain-control", processing.gain)
                .property("high-pass-filter", processing.noise)
                .property("delay-agnostic", true)
                .property("extended-filter", true);
            let made = [
                gst::ElementFactory::make("capsfilter").property("caps", caps),
                dsp,
                gst::ElementFactory::make("audioconvert"),
                gst::ElementFactory::make("audioresample"),
            ];
            for element in made {
                chain.push(element.build().map_err(|e| unreadable(&e))?);
            }
        }
        chain.push(sink.clone().upcast());
        pipeline.add_many(&chain).map_err(|e| unreadable(&e))?;
        gst::Element::link_many(&chain).map_err(|e| unreadable(&e))?;

        let listeners: Arc<Listeners> = Arc::default();
        let (first, opened) = channel();
        let failed = first.clone();
        let heard = listeners.clone();
        let stand_in = StandIn::default();
        // (A little less: what comes at just that pace comes a little early now and then.)
        let apart = most.map(|most| Duration::from_secs_f64(0.9 / most.max(0.1)));
        let mut last: Option<Instant> = None;
        sink.set_callbacks(
            AppSinkCallbacks::builder()
                .new_sample(move |sink| {
                    let sample = sink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                    let _ = first.send(Ok(sample.caps_owned()));
                    if let Some(apart) = apart {
                        if last.is_some_and(|last| last.elapsed() < apart) {
                            return Ok(gst::FlowSuccess::Ok);
                        }
                        last = Some(Instant::now());
                    }
                    hand_out(&heard, &sample, &stand_in);
                    Ok(gst::FlowSuccess::Ok)
                })
                .build(),
        );
        let this: Arc<OnceLock<Weak<Source>>> = Arc::default();
        let ended = this.clone();
        if let Some(bus) = pipeline.bus() {
            bus.set_sync_handler(move |_, message| {
                match message.view() {
                    gst::MessageView::Error(e) => {
                        let _ = failed.send(Err(e.error().to_string()));
                        // (Unplugged, say.)
                        if let Some(source) = ended.get().and_then(Weak::upgrade) {
                            std::thread::spawn(move || source.gone());
                        }
                    }
                    gst::MessageView::Eos(_) => {
                        if let Some(source) = ended.get().and_then(Weak::upgrade) {
                            std::thread::spawn(move || source.gone());
                        }
                    }
                    _ => {}
                }
                gst::BusSyncReply::Drop
            });
        }
        let close = |why: String| {
            let _ = pipeline.set_state(gst::State::Null);
            Trouble::Unreadable(why)
        };
        pipeline.set_state(gst::State::Playing).map_err(|e| close(e.to_string()))?;
        let caps = match opened.recv_timeout(Duration::from_secs(10)) {
            Ok(Ok(Some(caps))) => caps,
            Ok(Ok(None)) | Err(RecvTimeoutError::Disconnected) => return Err(close("it gives nothing".into())),
            Ok(Err(why)) => return Err(close(why)),
            Err(RecvTimeoutError::Timeout) => return Err(close("it does not answer".into())),
        };
        let mut settings = modes::settings(&device, &caps);
        settings.processing = if kind == Kind::Microphone { wish.processing } else { Processing::NONE };
        settings.surface = surface.unwrap_or_default();
        if let Some(most) = most.filter(|most| settings.frame_rate == 0. || settings.frame_rate > *most) {
            settings.frame_rate = most;
        }
        let source = Arc::new(Source {
            session: Mutex::new(session),
            line: Mutex::new(None),
            _echo: echo,
            key: key.clone(),
            pipeline: Mutex::new(Some(pipeline)),
            caps: Some(caps),
            settings: Mutex::new(settings),
            listeners,
            tracks: Mutex::default(),
            closed: AtomicBool::new(false),
        });
        let _ = this.set(Arc::downgrade(&source));
        open.insert(key, Arc::downgrade(&source));
        watch(true);
        Ok(source)
    }

    fn elements(kind: Kind, wish: &Wish) -> Result<(Device, Vec<gst::Element>, modes::Mode), Trouble> {
        let unreadable = |e: &dyn std::fmt::Display| Trouble::Unreadable(e.to_string());
        if let (Kind::Camera, Some(door)) = (kind, DOOR.get()) {
            let fd = (door.open)().map_err(Trouble::Unreadable)?;
            let device = Device { kind, id: BY_THE_DOOR.into(), label: "Camera".into(), is_default: true };
            let source = gst::ElementFactory::make("pipewiresrc").property("fd", fd.into_raw_fd()).build().map_err(|e| unreadable(&e))?;
            return Ok((device, vec![source], modes::Mode::any(wish)?));
        }
        let mut all = found();
        all.retain(|(device, _)| device.kind == kind);
        let at = match &wish.device {
            Some(id) => all.iter().position(|(device, _)| device.id == *id),
            None => all.iter().position(|(device, _)| device.is_default),
        };
        let (device, found) = all.swap_remove(at.ok_or(Trouble::NoDevice)?);
        let source = found.create_element(None).map_err(|e| unreadable(&e))?;
        if kind == Kind::Microphone {
            return Ok((device, vec![source], modes::Mode::sound(wish)?));
        }
        let mode = found.caps().map_or_else(|| modes::Mode::any(wish), |caps| modes::Mode::choose(&caps, wish))?;
        let mut elements = vec![source];
        if let Some(caps) = mode.input_caps() {
            elements.push(gst::ElementFactory::make("capsfilter").property("caps", caps).build().map_err(|e| unreadable(&e))?);
        }
        if mode.is_jpeg() {
            elements.push(gst::ElementFactory::make("jpegdec").build().map_err(|e| unreadable(&e))?);
        }
        Ok((device, elements, mode))
    }

    fn test_elements(kind: Kind, wish: &Wish, test: &str) -> Result<(Device, Vec<gst::Element>, modes::Mode), Trouble> {
        let all = devices();
        let device = all
            .into_iter()
            .find(|device| device.kind == kind && wish.device.as_ref().map_or(device.is_default, |id| device.id == *id))
            .ok_or(Trouble::NoDevice)?;
        if test == "busy" {
            return Err(Trouble::Unreadable("another program has it".into()));
        }
        let make = |name: &str, what: &str, how: &str| {
            let element = gst::ElementFactory::make(name).property("is-live", true).property_from_str(what, how);
            element.build().map_err(|e| Trouble::Unreadable(e.to_string()))
        };
        if kind == Kind::Microphone {
            return Ok((device, vec![make("audiotestsrc", "freq", "440")?], modes::Mode::sound(wish)?));
        }
        let sizes = if device.is_default {
            "video/x-raw,width=640,height=480,framerate=30/1;video/x-raw,width=1280,height=720,framerate={30/1,10/1}"
        } else {
            "video/x-raw,width=320,height=240,framerate=15/1"
        };
        let caps: gst::Caps = sizes.parse().map_err(|_| Trouble::NoDevice)?;
        let mode = modes::Mode::choose(&caps, wish)?;
        let source = make("videotestsrc", "pattern", if device.is_default { "red" } else { "blue" })?;
        let filter = gst::ElementFactory::make("capsfilter").property("caps", mode.input_caps().unwrap_or(caps)).build();
        Ok((device, vec![source, filter.map_err(|e| Trouble::Unreadable(e.to_string()))?], mode))
    }

    /// Lets the device go if no track is left of it.
    fn look_whether_over(&self) {
        let over = {
            let mut tracks = lock(&self.tracks);
            tracks.retain(|track| track.upgrade().is_some_and(|track| !track.ended.load(Ordering::Acquire)));
            // (Said while nobody can add one: see `open`.)
            tracks.is_empty() && !self.closed.swap(true, Ordering::AcqRel)
        };
        if over {
            self.let_go();
        }
    }

    fn close(&self) {
        if !self.closed.swap(true, Ordering::AcqRel) {
            self.let_go();
        }
    }

    fn let_go(&self) {
        if let Some(line) = lock(&self.line).take() {
            let _ = line.shutdown(std::net::Shutdown::Both);
        }
        // (Not on a thread of the pipeline's own, nor on a page's: it waits for the device.)
        let session = lock(&self.session).take();
        let Some(pipeline) = lock(&self.pipeline).take() else { return };
        let (key, own) = (self.key.clone(), std::ptr::from_ref(self) as usize);
        std::thread::spawn(move || {
            if let Some(end) = session {
                end();
            }
            if let Some(bus) = pipeline.bus() {
                bus.unset_sync_handler();
            }
            let _ = pipeline.set_state(gst::State::Null);
            drop(pipeline);
            // (Last: whoever opens another device just now, which can take long, has the lock.
            // Until then it is known as closed.)
            let mut open = lock(&OPEN);
            if let Some(open) = &mut *open {
                if open.get(&key).is_some_and(|source| source.as_ptr() as usize == own) {
                    open.remove(&key);
                }
            }
            if open.as_ref().is_none_or(HashMap::is_empty) {
                watch(false);
            }
        });
    }

    /// The device has gone.
    fn gone(&self) {
        let tracks: Vec<_> = lock(&self.tracks).iter().filter_map(Weak::upgrade).collect();
        for track in tracks {
            track.end(true);
        }
        self.close();
    }
}

impl Drop for Source {
    fn drop(&mut self) {
        self.close();
    }
}

// ---- tracks ----

struct TrackInner {
    source: Arc<Source>,
    enabled: AtomicBool,
    ended: AtomicBool,
    /// Told if it ends without the page's doing.
    on_end: Mutex<Option<Box<dyn Fn() + Send>>>,
}

impl TrackInner {
    fn end(&self, by_itself: bool) {
        if self.ended.swap(true, Ordering::AcqRel) {
            return;
        }
        let mine: Vec<To> = {
            let mut listeners = lock(&self.source.listeners);
            let is_mine = |ear: &Ear| std::ptr::eq(ear.track.as_ptr(), self);
            let mine = listeners.iter().filter(|ear| is_mine(ear)).map(|ear| ear.to.clone()).collect();
            listeners.retain(|ear| !is_mine(ear));
            mine
        };
        for to in mine {
            match to {
                To::Pipeline(to) => drop(to.end_of_stream()),
                To::Line(line) => line.end(),
            }
        }
        // (Not kept: what it tells may well keep this track.)
        let tell = lock(&self.on_end).take();
        if let (true, Some(tell)) = (by_itself, tell) {
            tell();
        }
        self.source.look_whether_over();
    }
}

impl Drop for TrackInner {
    fn drop(&mut self) {
        self.end(false);
    }
}

/// What comes of a device, for a page: a `MediaStreamTrack`.
#[derive(Clone)]
pub struct Track(Arc<TrackInner>);

/// Whether the sound can be worked on at all (GStreamer's `webrtcdsp` is there).
fn has_processing() -> bool {
    static HAS: OnceLock<bool> = OnceLock::new();
    *HAS.get_or_init(|| ["webrtcdsp", "webrtcechoprobe", "audiomixer"].iter().all(|name| gst::ElementFactory::find(name).is_some()))
}

/// Opens a device. (It takes a while: not for a page's thread.)
pub fn open(kind: Kind, wish: &Wish) -> Result<Track, Trouble> {
    if kweb_bridge::role() == Role::Page {
        return afar::open(afar::Wanted::Device(kind, wish.clone()));
    }
    loop {
        let track = Source::open(kind, wish).map(Track::of)?;
        // (One that was open already may have lost its last track, and be closed, just before it
        // got this one.)
        if !track.0.source.closed.load(Ordering::Acquire) || track.ended() {
            return Ok(track);
        }
    }
}

impl Track {
    fn of(source: Arc<Source>) -> Self {
        let track = Arc::new(TrackInner { source, enabled: AtomicBool::new(true), ended: AtomicBool::new(false), on_end: Mutex::new(None) });
        lock(&track.source.tracks).push(Arc::downgrade(&track));
        Self(track)
    }

    /// One that gets what is pushed into the `Feed` that comes with it.
    pub fn fed(kind: Kind, label: &str) -> (Self, Feed) {
        let settings = Settings {
            device: format!("fed-{}", NEXT.fetch_add(1, Ordering::Relaxed)),
            label: label.into(),
            sample_rate: 48000,
            channels: 2,
            frame_rate: 30.,
            ..Default::default()
        };
        let listeners: Arc<Listeners> = Arc::default();
        let source = Arc::new(Source {
            session: Mutex::new(None),
            line: Mutex::new(None),
            _echo: None,
            key: (kind, settings.device.clone(), Processing::NONE),
            pipeline: Mutex::new(None),
            caps: None,
            settings: Mutex::new(settings),
            listeners: listeners.clone(),
            tracks: Mutex::default(),
            closed: AtomicBool::new(false),
        });
        let feed = Feed { source: Arc::downgrade(&source), listeners, stand_in: StandIn::default() };
        (Self::of(source), feed)
    }

    /// Whether it is of a shared screen or window (`screen::share`).
    pub fn is_screen(&self) -> bool {
        !lock(&self.0.source.settings).surface.is_empty()
    }

    /// Whether it is of a camera or a microphone.
    pub fn is_of_device(&self) -> bool {
        self.0.source.caps.is_some()
    }

    pub fn is(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    /// Another track of the same device.
    pub fn another(&self) -> Self {
        let other = Self::of(self.0.source.clone());
        other.set_enabled(self.enabled());
        if self.ended() {
            other.stop();
        }
        other
    }

    pub fn kind(&self) -> Kind {
        self.0.source.key.0
    }
    pub fn settings(&self) -> Settings {
        lock(&self.0.source.settings).clone()
    }
    pub fn enabled(&self) -> bool {
        self.0.enabled.load(Ordering::Relaxed)
    }
    pub fn set_enabled(&self, enabled: bool) {
        self.0.enabled.store(enabled, Ordering::Relaxed);
    }
    pub fn ended(&self) -> bool {
        self.0.ended.load(Ordering::Acquire)
    }
    pub fn stop(&self) {
        self.0.end(false);
    }
    /// Ends it, and its page is told: the user's doing, or the browser's.
    pub fn take_away(&self) {
        self.0.end(true);
    }
    /// Told once, if it ends without having been stopped; at once if it has.
    pub fn on_end(&self, tell: Box<dyn Fn() + Send>) {
        *lock(&self.0.on_end) = Some(tell);
        if self.ended() {
            let tell = lock(&self.0.on_end).take();
            if let Some(tell) = tell {
                tell();
            }
        }
    }

    /// An element that gives what the track gives, for a pipeline of its own, until what is
    /// returned with it is dropped, or the track ends: then comes the end of the stream.
    pub fn listen(&self) -> (AppSrc, Listener) {
        // (Not "live" in GStreamer's sense: such a source gives nothing to a pipeline that is
        // paused, and a page that waits for a video's size before it plays it would wait for good.
        // But what it gives is of now, so sinks are told to leave it a little time.)
        let to = AppSrc::builder().format(gst::Format::Time).is_live(false).max_bytes(0).build();
        // (What a `Feed` gives is known in part before the first picture: enough for a player.)
        let kind_of = || match self.kind() {
            Kind::Camera => gst::Caps::builder("video/x-raw").field("format", "I420").build(),
            Kind::Microphone => gst::Caps::builder("audio/x-raw")
                .field("format", "F32LE")
                .field("rate", 48000i32)
                .field("channels", 2i32)
                .field("layout", "interleaved")
                .build(),
        };
        to.set_caps(Some(&self.0.source.caps.clone().unwrap_or_else(kind_of)));
        if let Some(pad) = to.static_pad("src") {
            pad.add_probe(gst::PadProbeType::QUERY_UPSTREAM, |_, info| {
                if let Some(gst::QueryViewMut::Latency(latency)) = info.query_mut().map(|query| query.view_mut()) {
                    latency.set(true, gst::ClockTime::from_mseconds(20), None);
                    return gst::PadProbeReturn::Handled;
                }
                gst::PadProbeReturn::Ok
            });
        }
        to.set_property("max-buffers", 8u64);
        // (One that does not keep up misses the oldest.)
        to.set_property_from_str("leaky-type", "downstream");
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        lock(&self.0.source.listeners).push(Ear {
            id,
            track: Arc::downgrade(&self.0),
            to: To::Pipeline(to.clone()),
            last: gst::ClockTime::ZERO,
            rests: false,
            caps: self.0.source.caps.clone(),
        });
        if self.ended() {
            let _ = to.end_of_stream();
        }
        (to, Listener { id, listeners: Arc::downgrade(&self.0.source.listeners) })
    }

    /// Has it go to a page process.
    fn listen_by_line(&self, line: Arc<afar::Line>) -> Listener {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let ear = Ear { id, track: Arc::downgrade(&self.0), to: To::Line(line.clone()), last: gst::ClockTime::ZERO, rests: false, caps: None };
        lock(&self.0.source.listeners).push(ear);
        if self.ended() {
            line.end();
        }
        Listener { id, listeners: Arc::downgrade(&self.0.source.listeners) }
    }
}

pub struct Listener {
    id: u64,
    listeners: Weak<Listeners>,
}

impl Drop for Listener {
    fn drop(&mut self) {
        if let Some(listeners) = self.listeners.upgrade() {
            lock(&listeners).retain(|ear| ear.id != self.id);
        }
    }
}

// ---- tracks by a number, for those that are handed only that ----

static NAMED: Mutex<Option<HashMap<u128, Track>>> = Mutex::new(None);

pub fn name_track(id: u128, track: Track) {
    lock(&NAMED).get_or_insert_with(HashMap::new).insert(id, track);
}
pub fn track_named(id: u128) -> Option<Track> {
    lock(&NAMED).as_ref()?.get(&id).cloned()
}
pub fn forget_track(id: u128) {
    // (Dropped when the lock is released: that may close the device.)
    let track = lock(&NAMED).as_mut().and_then(|named| named.remove(&id));
    drop(track);
}

impl std::fmt::Debug for Track {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Track({:?}, {:?})", self.kind(), self.settings().label)
    }
}
