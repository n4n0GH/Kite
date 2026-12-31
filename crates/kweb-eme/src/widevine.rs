//! Widevine: the Content Decryption Module that Chrome, Chromium and Firefox download from
//! Google (`libwidevinecdm.so`), which kweb does not have and cannot bring along. One that is
//! there is used, from where QtWebEngine looks for one, or that the embedder has downloaded
//! for its user (`library`, `set_folder`). Video it decrypts and decodes itself, as Chromium and
//! Firefox have it do on desktops (`start_video`, `decode`): a licence may ask for that
//! ("SW_SECURE_DECODE"), and the CDM then hands no decrypted sample out, but calls the key an
//! "internal-error" (Prime Video, 2026-12-23). Sound it decrypts for kweb's decoders (`decrypt`).
//! Its licence requests and answers go between the page and the page's licence server.
//!
//! The CDM is not to be called from two threads: a thread of its own has it (`Command`), with
//! its instances (one a `MediaKeys`) and their timers. `cdm/host.cpp` is the host the CDM
//! calls; each of its calls comes back here (`kweb_cdm_*`), on that thread.

use std::collections::HashMap;
use std::ffi::{c_char, c_void, CString};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::KeyId;

unsafe extern "C" {
    fn kweb_cdm_create(create: *mut c_void, key_system: *const c_char, owner: *mut c_void) -> *mut c_void;
    fn kweb_cdm_destroy(host: *mut c_void);
    fn kweb_cdm_initialize(host: *mut c_void, persistent_state: bool);
    fn kweb_cdm_create_session(host: *mut c_void, promise: u32, init_type: u32, data: *const u8, size: u32);
    fn kweb_cdm_update_session(host: *mut c_void, promise: u32, id: *const c_char, id_size: u32, response: *const u8, size: u32);
    fn kweb_cdm_close_session(host: *mut c_void, promise: u32, id: *const c_char, id_size: u32);
    fn kweb_cdm_set_server_certificate(host: *mut c_void, promise: u32, data: *const u8, size: u32);
    fn kweb_cdm_get_status_for_policy(host: *mut c_void, promise: u32, hdcp: u32);
    fn kweb_cdm_timer_expired(host: *mut c_void, context: *mut c_void);
    fn kweb_cdm_decrypt(
        host: *mut c_void,
        data: *const u8,
        size: u32,
        scheme: u32,
        key_id: *const u8,
        iv: *const u8,
        iv_size: u32,
        subsamples: *const u32,
        subsample_count: u32,
        crypt: u32,
        skip: u32,
        timestamp: i64,
        out: *mut u8,
        out_size: u32,
        written: *mut u32,
    ) -> u32;
    fn kweb_cdm_video_start(host: *mut c_void, codec: u32, profile: u32, ten_bits: bool, width: i32, height: i32, scheme: u32) -> u32;
    fn kweb_cdm_video_stop(host: *mut c_void);
    fn kweb_cdm_video_reset(host: *mut c_void);
    fn kweb_cdm_video_decode(
        host: *mut c_void,
        data: *const u8,
        size: u32,
        scheme: u32,
        key_id: *const u8,
        iv: *const u8,
        iv_size: u32,
        subsamples: *const u32,
        subsample_count: u32,
        crypt: u32,
        skip: u32,
        timestamp: i64,
        picture: *mut RawPicture,
    ) -> u32;
    fn kweb_cdm_picture_free(buffer: *mut c_void);
}

/// `host.cpp`'s `Picture`.
#[repr(C)]
struct RawPicture {
    buffer: *mut c_void,
    data: *const u8,
    size: u32,
    format: u32,
    width: i32,
    height: i32,
    offsets: [u32; 3],
    strides: [u32; 3],
    timestamp: i64,
}

/// The embedder's own folder of CDMs, a folder in it for each version.
static FOLDER: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Where the embedder keeps CDMs it downloaded: `<folder>/<version>/libwidevinecdm.so`.
pub fn set_folder(folder: PathBuf) {
    *FOLDER.lock().unwrap_or_else(|e| e.into_inner()) = Some(folder);
    look_again();
}

/// The CDM's library: `KWEB_WIDEVINE`, else the newest of those Chromium, Chrome and Firefox
/// downloaded for themselves (where QtWebEngine borrows one too) and the embedder's own.
pub fn library() -> Option<PathBuf> {
    // (A page process cannot look: Kite's does, and lets it read that folder, `folders`.)
    LIBRARY.ask(()).flatten()
}

static LIBRARY: kweb_bridge::Question<(), Option<PathBuf>> = kweb_bridge::Question::with_slow("where the CDM is", |()| library_here());

pub fn known(known: &mut kweb_bridge::Known) {
    known.heard.push(&LIBRARY);
}

/// The folders a page process has to read for a CDM: that of the one there is, and the one it
/// would be downloaded to (which is made if it isn't there: only what is there can be opened to
/// a process).
pub fn folders() -> Vec<PathBuf> {
    let own = FOLDER.lock().unwrap_or_else(|e| e.into_inner()).clone().filter(|own| std::fs::create_dir_all(own).is_ok());
    let there = library_here().and_then(|path| std::fs::canonicalize(path).ok()?.parent().map(Path::to_owned));
    own.into_iter().chain(there).collect()
}

fn library_here() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("KWEB_WIDEVINE") {
        let path = PathBuf::from(path);
        return path.is_file().then_some(path);
    }
    let home = PathBuf::from(std::env::var_os("HOME")?);
    let config = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".config"));
    let mut found: Vec<(Vec<u32>, PathBuf)> = Vec::new();
    let mut versions_in = |folder: &Path, inside: &str| {
        let Ok(entries) = std::fs::read_dir(folder) else {
            return;
        };
        for entry in entries.flatten() {
            let version: Vec<u32> = entry.file_name().to_string_lossy().split('.').map_while(|part| part.parse().ok()).collect();
            let path = entry.path().join(inside).join("libwidevinecdm.so");
            if !version.is_empty() && path.is_file() {
                found.push((version, path));
            }
        }
    };
    let platform = "_platform_specific/linux_x64";
    versions_in(&config.join("chromium/WidevineCdm"), platform);
    versions_in(&config.join("google-chrome/WidevineCdm"), platform);
    if let Ok(profiles) = std::fs::read_dir(home.join(".mozilla/firefox")) {
        for profile in profiles.flatten() {
            versions_in(&profile.path().join("gmp-widevinecdm"), "");
        }
    }
    if let Some(folder) = FOLDER.lock().unwrap_or_else(|e| e.into_inner()).as_deref() {
        versions_in(folder, "");
    }
    let chrome = PathBuf::from("/opt/google/chrome/WidevineCdm").join(platform).join("libwidevinecdm.so");
    if chrome.is_file() {
        found.push((vec![0], chrome));
    }
    // (Of the same version, the first: Chromium's, which QtWebEngine borrows.)
    found.into_iter().rev().max_by(|a, b| a.0.cmp(&b.0)).map(|(_, path)| path)
}

/// A refusal of the CDM's: its exception (0 TypeError, 1 NotSupportedError, 2
/// InvalidStateError, 3 QuotaExceededError), its code, its words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    pub exception: u32,
    pub code: u32,
    pub message: String,
}

/// What a session of the CDM's says, as it comes.
#[derive(Clone, Debug)]
pub enum Event {
    /// To be sent to the licence server (0 request, 1 renewal, 2 release, 3 individualization).
    Message {
        session: String,
        kind: u32,
        message: Vec<u8>,
    },
    /// Its keys and their statuses (0 usable, 1 internal error, 2 expired, 3 output restricted,
    /// 4 output downscaled, 5 pending, 6 released).
    Keys {
        session: String,
        keys: Vec<(KeyId, u32)>,
    },
    Expiration {
        session: String,
        time: f64,
    },
    Closed {
        session: String,
    },
}

/// A sample to decrypt: as `decrypt::decrypt` takes it, with its key's id.
#[derive(Default)]
pub struct Sample {
    /// Not encrypted at all (a stream that is may have such samples): only its data counts.
    pub clear: bool,
    pub data: Vec<u8>,
    pub cbcs: Option<(u32, u32)>,
    pub key_id: KeyId,
    pub iv: Vec<u8>,
    pub subsamples: Vec<(u32, u32)>,
    pub timestamp: i64,
}

/// The video codecs that a CDM decodes, as it numbers them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoCodec {
    Vp8 = 1,
    H264 = 2,
    Vp9 = 3,
    Av1 = 4,
}

/// A stream for the CDM's video decoder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Video {
    pub codec: VideoCodec,
    /// As the codec's own headers number it (H.264's `profile_idc`, VP9's and AV1's 0, 1, 2 …).
    pub profile: u8,
    pub ten_bits: bool,
    pub width: i32,
    pub height: i32,
    /// Encrypted by "cbcs", not "cenc".
    pub cbcs: bool,
}

impl Video {
    /// The profile as the CDM numbers it (`cdm::VideoCodecProfile`).
    fn cdm_profile(&self) -> u32 {
        match (self.codec, self.profile) {
            (VideoCodec::Vp8, _) => 1,
            (VideoCodec::H264, 66) => 2,
            (VideoCodec::H264, 77) => 3,
            (VideoCodec::H264, 88) => 4,
            (VideoCodec::H264, 100) => 5,
            (VideoCodec::H264, 110) => 6,
            (VideoCodec::H264, 122) => 7,
            (VideoCodec::H264, 244) => 8,
            (VideoCodec::Vp9, profile @ 0..=3) => 9 + u32::from(profile),
            (VideoCodec::Av1, profile @ 0..=2) => 13 + u32::from(profile),
            _ => 0,
        }
    }
}

/// How a picture's points are kept: three planes, brightness, blue and red, the colours' at half
/// the width and height.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PictureFormat {
    /// 8 bits.
    I420,
    /// 10 bits in 16 each.
    I42010,
}

/// A picture of the CDM's decoder's.
pub struct Picture {
    raw: RawPicture,
    pub format: PictureFormat,
    pub width: u32,
    pub height: u32,
    /// The sample's it was decoded from.
    pub timestamp: i64,
}

// SAFETY: its bytes are the host's own (`Buffer` in host.cpp), which nobody else has any more.
unsafe impl Send for Picture {}

impl Picture {
    /// `None`: a kind of picture kweb does not know, or one whose planes are not all in its bytes.
    fn take(raw: RawPicture) -> Option<Self> {
        let format = match raw.format {
            // (1: the other order in memory, of planes that are named all the same.)
            1 | 2 => Some(PictureFormat::I420),
            17 => Some(PictureFormat::I42010),
            _ => None,
        };
        // (Made first, so that its bytes are given back whatever is wrong with it.)
        let picture = Self {
            format: format.unwrap_or(PictureFormat::I420),
            width: u32::try_from(raw.width).unwrap_or(0),
            height: u32::try_from(raw.height).unwrap_or(0),
            timestamp: raw.timestamp,
            raw,
        };
        let whole = (0..3).all(|plane| {
            let (width, height) = picture.plane_size(plane);
            let (offset, stride) = (u64::from(picture.raw.offsets[plane]), u64::from(picture.raw.strides[plane]));
            width != 0 && height != 0 && stride >= width as u64 && offset + stride * (height as u64 - 1) + width as u64 <= u64::from(picture.raw.size)
        });
        (format.is_some() && whole).then_some(picture)
    }

    /// The bytes of a plane's row, and how many rows it has.
    fn plane_size(&self, plane: usize) -> (usize, usize) {
        let (width, height) = (self.width as usize, self.height as usize);
        let (width, height) = if plane == 0 { (width, height) } else { (width.div_ceil(2), height.div_ceil(2)) };
        (if self.format == PictureFormat::I42010 { 2 * width } else { width }, height)
    }

    /// A plane's rows (0 brightness, 1 blue, 2 red).
    pub fn rows(&self, plane: usize) -> impl Iterator<Item = &[u8]> {
        let (width, height) = self.plane_size(plane);
        let (offset, stride) = (self.raw.offsets[plane] as usize, self.raw.strides[plane] as usize);
        // SAFETY: the host's bytes, of that size, kept until this is dropped; `take` has seen
        // that every row is in them.
        let data = unsafe { std::slice::from_raw_parts(self.raw.data, self.raw.size as usize) };
        (0..height).map(move |row| &data[offset + row * stride..][..width])
    }
}

impl Drop for Picture {
    fn drop(&mut self) {
        // SAFETY: the host's buffer, given back once.
        unsafe { kweb_cdm_picture_free(self.raw.buffer) };
    }
}

type Reply<T> = Box<dyn FnOnce(Result<T, Refusal>) + Send>;

/// Where an instance keeps its files: none (persistent state not allowed), in memory (a private
/// window's), or in a folder (the site's, in the profile).
#[derive(Clone, Debug)]
pub enum Storage {
    None,
    Memory,
    Folder(PathBuf),
}

enum Command {
    New { media_keys: u64, storage: Storage, events: Box<dyn Fn(Event) + Send>, reply: Box<dyn FnOnce(Option<u64>) + Send> },
    CreateSession { instance: u64, init_type: u32, data: Vec<u8>, reply: Reply<String> },
    Update { instance: u64, session: String, response: Vec<u8>, reply: Reply<()> },
    Close { instance: u64, session: String, reply: Reply<()> },
    SetServerCertificate { instance: u64, certificate: Vec<u8>, reply: Reply<()> },
    StatusForPolicy { instance: u64, hdcp: u32, reply: Reply<u32> },
    Decrypt { instance: u64, sample: Sample, reply: mpsc::SyncSender<Result<Vec<u8>, u32>> },
    StartVideo { instance: u64, decoder: u64, video: Video, reply: mpsc::SyncSender<Result<(), u32>> },
    Decode { instance: u64, decoder: u64, sample: Option<Sample>, reply: mpsc::SyncSender<Result<Option<Picture>, u32>> },
    ResetVideo { instance: u64, decoder: u64 },
    StopVideo { instance: u64, decoder: u64 },
    Destroy { instance: u64 },
}

enum Pending {
    NewSession(Reply<String>),
    Done(Reply<()>),
    Status(Reply<u32>),
}

/// An instance of the CDM, as its host sees it (the `owner` of `host.cpp`'s calls).
struct Instance {
    host: *mut c_void,
    media_keys: u64,
    storage: Storage,
    /// The files kept in memory.
    files: HashMap<String, Vec<u8>>,
    events: Box<dyn Fn(Event) + Send>,
    initialized: Option<Box<dyn FnOnce(Option<u64>) + Send>>,
    id: u64,
    pending: HashMap<u32, Pending>,
    next_promise: u32,
    /// Whose stream the CDM's video decoder is set up for (it has one), and who is to be told
    /// when it is ready.
    decoder: Option<u64>,
    video_ready: Option<mpsc::SyncSender<Result<(), u32>>>,
}

/// What the CDM's thread does after the call it is in: timers by when they are due, and tasks.
struct Later {
    timers: Vec<(Instant, *mut c_void, *mut c_void)>,
    tasks: Vec<(unsafe extern "C" fn(*mut c_void), *mut c_void)>,
}

thread_local! {
    static LATER: std::cell::RefCell<Later> = const { std::cell::RefCell::new(Later { timers: Vec::new(), tasks: Vec::new() }) };
}

/// The CDM's thread, started with the first `MediaKeys` of Widevine's (`None`: not yet, or there
/// was no library, or it would not load).
static THREAD: Mutex<Option<Sender<Command>>> = Mutex::new(None);

/// Starts it, if it has not been. Whether it is there. (A CDM that came later than the first try,
/// downloaded, is found then; one that is loaded stays, whatever is downloaded.)
fn start() -> bool {
    let mut thread = THREAD.lock().unwrap_or_else(|e| e.into_inner());
    if thread.is_none() {
        *thread = library().and_then(|path| {
            let (sender, receiver) = mpsc::channel();
            let (ready, is_ready) = mpsc::channel();
            std::thread::Builder::new().name("kweb-cdm".into()).spawn(move || run(&path, receiver, ready)).ok()?;
            is_ready.recv().ok()?.then_some(sender)
        });
    }
    thread.is_some()
}

/// Whether Widevine may be used (the user's setting; on at the start).
static ALLOWED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

pub fn set_allowed(allowed: bool) {
    ALLOWED.store(allowed, std::sync::atomic::Ordering::Relaxed);
}

/// Whether Widevine can be had: allowed, and its CDM there and loaded.
///
/// The CDM is not loaded for this: pages ask whether there is Widevine to know what they may play,
/// and scripts that tell browsers apart ask it too. Its library is found once (Chromium and Firefox
/// answer from its manifest the same way); it is loaded with the first `MediaKeys`.
pub fn available() -> bool {
    ALLOWED.load(std::sync::atomic::Ordering::Relaxed) && is_found()
}

/// Whether Widevine may be used and is not there: a CDM would make the difference.
pub fn is_missing() -> bool {
    ALLOWED.load(std::sync::atomic::Ordering::Relaxed) && !is_found()
}

/// Whether there is a library, as it was last looked for.
static FOUND: Mutex<Option<bool>> = Mutex::new(None);

fn is_found() -> bool {
    *FOUND.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(|| library().is_some())
}

/// One has been put there, or taken away.
pub fn look_again() {
    *FOUND.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// The version of the CDM that is on disk now, as it says it. (One that is running may be older.)
pub fn version() -> Option<String> {
    let path = library()?;
    // SAFETY: the CDM's own function, which returns a string of its own.
    unsafe {
        let library = libloading::Library::new(&path).ok()?;
        let version: libloading::Symbol<unsafe extern "C" fn() -> *const c_char> = library.get(b"GetCdmVersion").ok()?;
        let text = std::ffi::CStr::from_ptr(version()).to_string_lossy().into_owned();
        std::mem::forget(library);
        Some(text)
    }
}

fn send(command: Command) -> bool {
    THREAD.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_ref().is_some_and(|thread| thread.send(command).is_ok())
}

/// A new instance of the CDM for a `MediaKeys` (its number in `keys`); `ready` gets its number
/// once it is initialized, or none. `events` gets what its sessions say, on the CDM's thread.
pub fn new_instance(media_keys: u64, storage: Storage, events: Box<dyn Fn(Event) + Send>, ready: Box<dyn FnOnce(Option<u64>) + Send>) {
    // (Here the CDM is loaded, with its thread, if it is not yet.)
    if !start() {
        ready(None);
        return;
    }
    send(Command::New { media_keys, storage, events, reply: ready });
}

pub fn create_session(instance: u64, init_type: &str, data: Vec<u8>, reply: Reply<String>) {
    let init_type = match init_type {
        "cenc" => 0,
        "keyids" => 1,
        _ => 2,
    };
    send(Command::CreateSession { instance, init_type, data, reply });
}

pub fn update(instance: u64, session: String, response: Vec<u8>, reply: Reply<()>) {
    send(Command::Update { instance, session, response, reply });
}

pub fn close(instance: u64, session: String, reply: Reply<()>) {
    send(Command::Close { instance, session, reply });
}

pub fn set_server_certificate(instance: u64, certificate: Vec<u8>, reply: Reply<()>) {
    send(Command::SetServerCertificate { instance, certificate, reply });
}

/// The status a key would have under a policy: an HDCP version the page asks for ("" none, "1.0"
/// … "2.3"), as the CDM answers it (as `Event::Keys`' statuses are numbered).
pub fn status_for_policy(instance: u64, hdcp: &str, reply: Reply<u32>) {
    let versions = ["", "1.0", "1.1", "1.2", "1.3", "1.4", "2.0", "2.1", "2.2", "2.3"];
    let Some(hdcp) = versions.iter().position(|version| *version == hdcp) else {
        reply(Err(Refusal { exception: 0, code: 0, message: "Not an HDCP version".into() }));
        return;
    };
    send(Command::StatusForPolicy { instance, hdcp: hdcp as u32, reply });
}

pub fn destroy(instance: u64) {
    send(Command::Destroy { instance });
}

/// A sample decrypted by the instance: its bytes, or the CDM's status (2: no key for it yet).
pub fn decrypt(instance: u64, sample: Sample) -> Result<Vec<u8>, u32> {
    let (reply, answer) = mpsc::sync_channel(1);
    if !send(Command::Decrypt { instance, sample, reply }) {
        return Err(4);
    }
    answer.recv().unwrap_or(Err(4))
}

/// A number for whoever uses a CDM's video decoder.
pub fn new_decoder() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// What a decoder is told that is not the CDM's any more: another has it.
pub const TAKEN: u32 = u32::MAX;

/// The instance's video decoder set up for a stream; it has one, which is `decoder`'s from now on.
/// The CDM's status if it will not have it (a codec it does not know).
pub fn start_video(instance: u64, decoder: u64, video: Video) -> Result<(), u32> {
    let (reply, answer) = mpsc::sync_channel(1);
    if !send(Command::StartVideo { instance, decoder, video, reply }) {
        return Err(3);
    }
    answer.recv().unwrap_or(Err(3))
}

/// A sample decrypted and decoded by the instance: a picture, often of an earlier sample, or none
/// yet. No sample: the stream has ended; asked again until there are no more pictures. Else the
/// CDM's status (2: no key for it yet).
pub fn decode(instance: u64, decoder: u64, sample: Option<Sample>) -> Result<Option<Picture>, u32> {
    let (reply, answer) = mpsc::sync_channel(1);
    if !send(Command::Decode { instance, decoder, sample, reply }) {
        return Err(4);
    }
    answer.recv().unwrap_or(Err(4))
}

/// The pictures the decoder still has are not wanted; the next sample is a key frame.
pub fn reset_video(instance: u64, decoder: u64) {
    send(Command::ResetVideo { instance, decoder });
}

pub fn stop_video(instance: u64, decoder: u64) {
    send(Command::StopVideo { instance, decoder });
}

fn run(path: &Path, commands: Receiver<Command>, ready: Sender<bool>) {
    // SAFETY: the CDM's library, loaded once and kept to the end of the process, as browsers do;
    // its module is initialized once before anything else of it is called.
    let create = unsafe {
        let Ok(library) = libloading::Library::new(path) else {
            let _ = ready.send(false);
            return;
        };
        let initialize: Result<libloading::Symbol<unsafe extern "C" fn()>, _> = library.get(b"InitializeCdmModule_4");
        let create: Result<libloading::Symbol<*mut c_void>, _> = library.get(b"CreateCdmInstance");
        let (Ok(initialize), Ok(create)) = (initialize, create) else {
            let _ = ready.send(false);
            return;
        };
        initialize();
        let create = *create.into_raw() as *mut c_void;
        std::mem::forget(library);
        create
    };
    let _ = ready.send(true);
    let key_system = CString::new(crate::WIDEVINE).unwrap();
    let mut instances: HashMap<u64, Box<Instance>> = HashMap::new();
    let mut next = 0;
    loop {
        let wait = LATER.with(|later| {
            let later = later.borrow();
            later.timers.iter().map(|(due, _, _)| due.saturating_duration_since(Instant::now())).min().unwrap_or(Duration::from_secs(3600))
        });
        match commands.recv_timeout(wait) {
            Ok(command) => match command {
                Command::New { media_keys, storage, events, reply } => {
                    next += 1;
                    let persistent = !matches!(storage, Storage::None);
                    let mut instance = Box::new(Instance {
                        host: std::ptr::null_mut(),
                        media_keys,
                        storage,
                        files: HashMap::new(),
                        events,
                        initialized: Some(reply),
                        id: next,
                        pending: HashMap::new(),
                        next_promise: 1,
                        decoder: None,
                        video_ready: None,
                    });
                    let owner = &mut *instance as *mut Instance as *mut c_void;
                    // SAFETY: the library's CreateCdmInstance; the instance stays where it is (boxed)
                    // while the host may call it.
                    instance.host = unsafe { kweb_cdm_create(create, key_system.as_ptr(), owner) };
                    if instance.host.is_null() {
                        if let Some(reply) = instance.initialized.take() {
                            reply(None);
                        }
                        continue;
                    }
                    let host = instance.host;
                    instances.insert(next, instance);
                    // SAFETY: a host made just now.
                    unsafe { kweb_cdm_initialize(host, persistent) };
                }
                Command::CreateSession { instance, init_type, data, reply } => {
                    let Some(instance) = instances.get_mut(&instance) else {
                        reply(Err(gone()));
                        continue;
                    };
                    let promise = instance.promise(Pending::NewSession(reply));
                    // SAFETY: the host of a live instance; the data is valid for the call.
                    unsafe { kweb_cdm_create_session(instance.host, promise, init_type, data.as_ptr(), data.len() as u32) };
                }
                Command::Update { instance, session, response, reply } => {
                    let Some(instance) = instances.get_mut(&instance) else {
                        reply(Err(gone()));
                        continue;
                    };
                    let promise = instance.promise(Pending::Done(reply));
                    // SAFETY: as above.
                    unsafe {
                        kweb_cdm_update_session(
                            instance.host,
                            promise,
                            session.as_ptr() as *const c_char,
                            session.len() as u32,
                            response.as_ptr(),
                            response.len() as u32,
                        )
                    };
                }
                Command::Close { instance, session, reply } => {
                    let Some(instance) = instances.get_mut(&instance) else {
                        reply(Err(gone()));
                        continue;
                    };
                    let promise = instance.promise(Pending::Done(reply));
                    // SAFETY: as above.
                    unsafe { kweb_cdm_close_session(instance.host, promise, session.as_ptr() as *const c_char, session.len() as u32) };
                }
                Command::SetServerCertificate { instance, certificate, reply } => {
                    let Some(instance) = instances.get_mut(&instance) else {
                        reply(Err(gone()));
                        continue;
                    };
                    let promise = instance.promise(Pending::Done(reply));
                    // SAFETY: as above.
                    unsafe { kweb_cdm_set_server_certificate(instance.host, promise, certificate.as_ptr(), certificate.len() as u32) };
                }
                Command::StatusForPolicy { instance, hdcp, reply } => {
                    let Some(instance) = instances.get_mut(&instance) else {
                        reply(Err(gone()));
                        continue;
                    };
                    let promise = instance.promise(Pending::Status(reply));
                    // SAFETY: as above.
                    unsafe { kweb_cdm_get_status_for_policy(instance.host, promise, hdcp) };
                }
                Command::Decrypt { instance, sample, reply } => {
                    let Some(instance) = instances.get(&instance) else {
                        let _ = reply.send(Err(4));
                        continue;
                    };
                    let _ = reply.send(decrypt_now(instance.host, sample));
                }
                Command::StartVideo { instance, decoder, video, reply } => {
                    let Some(instance) = instances.get_mut(&instance) else {
                        let _ = reply.send(Err(3));
                        continue;
                    };
                    instance.stop_video();
                    // (Kept before the call, in which the CDM may already say that it is ready.)
                    instance.video_ready = Some(reply);
                    instance.decoder = Some(decoder);
                    // SAFETY: the host of a live instance.
                    let status = unsafe {
                        kweb_cdm_video_start(
                            instance.host,
                            video.codec as u32,
                            video.cdm_profile(),
                            video.ten_bits,
                            video.width,
                            video.height,
                            if video.cbcs { 2 } else { 1 },
                        )
                    };
                    // (6: told later, or it was already.)
                    if !matches!(status, 0 | 6) {
                        instance.decoder = None;
                    }
                    if status != 6 {
                        if let Some(reply) = instance.video_ready.take() {
                            let _ = reply.send(if status == 0 { Ok(()) } else { Err(status) });
                        }
                    }
                }
                Command::Decode { instance, decoder, sample, reply } => {
                    let _ = reply.send(match instances.get(&instance) {
                        Some(instance) if instance.decoder == Some(decoder) => decode_now(instance.host, sample),
                        Some(_) => Err(TAKEN),
                        None => Err(4),
                    });
                }
                Command::ResetVideo { instance, decoder } => {
                    if let Some(instance) = instances.get(&instance).filter(|instance| instance.decoder == Some(decoder)) {
                        // SAFETY: as above, with its decoder set up.
                        unsafe { kweb_cdm_video_reset(instance.host) };
                    }
                }
                Command::StopVideo { instance, decoder } => {
                    if let Some(instance) = instances.get_mut(&instance).filter(|instance| instance.decoder == Some(decoder)) {
                        instance.stop_video();
                    }
                }
                Command::Destroy { instance } => {
                    if let Some(instance) = instances.remove(&instance) {
                        // (Its video decoder goes with it; one that waits for it is told.)
                        // SAFETY: a live host, not called again: what it still has to do is dropped.
                        unsafe { kweb_cdm_destroy(instance.host) };
                        // (Afterwards: the CDM may still say something as it ends.)
                        crate::keys::forget(instance.media_keys);
                        LATER.with(|later| later.borrow_mut().timers.retain(|(_, host, _)| *host != instance.host));
                    }
                }
            },
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        }
        // What the call left to do: its tasks, then the timers that are due.
        loop {
            let (tasks, due) = LATER.with(|later| {
                let mut later = later.borrow_mut();
                let now = Instant::now();
                let tasks = std::mem::take(&mut later.tasks);
                let (due, waiting): (Vec<_>, Vec<_>) = later.timers.drain(..).partition(|(when, _, _)| *when <= now);
                later.timers = waiting;
                (tasks, due)
            });
            if tasks.is_empty() && due.is_empty() {
                break;
            }
            for (task, data) in tasks {
                // SAFETY: a task of the host's, with its data.
                unsafe { task(data) };
            }
            for (_, host, context) in due {
                if instances.values().any(|instance| instance.host == host) {
                    // SAFETY: a live host, its own timer's context.
                    unsafe { kweb_cdm_timer_expired(host, context) };
                }
            }
        }
    }
}

fn gone() -> Refusal {
    Refusal { exception: 2, code: 0, message: "The CDM is gone".into() }
}

/// What the CDM takes of a sample besides its data: the IV (one of 8 bytes is the first half of
/// the counter block: the CDM takes 16), the subsamples, the scheme, the pattern.
fn encryption(sample: &Sample) -> (Vec<u8>, Vec<u32>, u32, (u32, u32)) {
    let mut iv = sample.iv.clone();
    iv.resize(16, 0);
    let subsamples = sample.subsamples.iter().flat_map(|(clear, encrypted)| [*clear, *encrypted]).collect();
    let (scheme, pattern) = match sample.cbcs {
        _ if sample.clear => (0, (0, 0)),
        Some(pattern) => (2, pattern),
        None => (1, (0, 0)),
    };
    (iv, subsamples, scheme, pattern)
}

fn decode_now(host: *mut c_void, sample: Option<Sample>) -> Result<Option<Picture>, u32> {
    let ends = sample.is_none();
    let sample = sample.unwrap_or_else(|| Sample { clear: true, ..Default::default() });
    let (iv, subsamples, scheme, (crypt, skip)) = encryption(&sample);
    let mut picture = std::mem::MaybeUninit::<RawPicture>::uninit();
    // SAFETY: the host of a live instance whose video decoder is set up; every pointer is valid
    // for the call; the picture is written if the status is 0.
    let (status, picture) = unsafe {
        let status = kweb_cdm_video_decode(
            host,
            if ends { std::ptr::null() } else { sample.data.as_ptr() },
            sample.data.len() as u32,
            scheme,
            sample.key_id.as_ptr(),
            iv.as_ptr(),
            16,
            subsamples.as_ptr(),
            sample.subsamples.len() as u32,
            crypt,
            skip,
            sample.timestamp,
            picture.as_mut_ptr(),
        );
        (status, (status == 0).then(|| picture.assume_init()))
    };
    match status {
        0 => picture.and_then(Picture::take).map(Some).ok_or(5),
        1 => Ok(None),
        _ => Err(status),
    }
}

fn decrypt_now(host: *mut c_void, sample: Sample) -> Result<Vec<u8>, u32> {
    let (iv, subsamples, scheme, (crypt, skip)) = encryption(&sample);
    let mut out = vec![0u8; sample.data.len()];
    let mut written = 0u32;
    // SAFETY: the host of a live instance; every pointer is valid for the call, `out` as long as
    // it says.
    let status = unsafe {
        kweb_cdm_decrypt(
            host,
            sample.data.as_ptr(),
            sample.data.len() as u32,
            scheme,
            sample.key_id.as_ptr(),
            iv.as_ptr(),
            16,
            subsamples.as_ptr(),
            sample.subsamples.len() as u32,
            crypt,
            skip,
            sample.timestamp,
            out.as_mut_ptr(),
            out.len() as u32,
            &mut written,
        )
    };
    if status != 0 {
        return Err(status);
    }
    out.truncate(written as usize);
    Ok(out)
}

impl Instance {
    fn promise(&mut self, pending: Pending) -> u32 {
        let promise = self.next_promise;
        self.next_promise += 1;
        self.pending.insert(promise, pending);
        promise
    }

    fn stop_video(&mut self) {
        if let Some(waiting) = self.video_ready.take() {
            let _ = waiting.send(Err(TAKEN));
        }
        if self.decoder.take().is_some() {
            // SAFETY: a live host, its decoder set up.
            unsafe { kweb_cdm_video_stop(self.host) };
        }
    }
}

/// The instance a host's call is of.
///
/// SAFETY: `owner` is the `Instance` the host was made for, boxed and alive while its host is;
/// the host calls on the CDM's thread alone.
unsafe fn instance<'a>(owner: *mut c_void) -> &'a mut Instance {
    unsafe { &mut *(owner as *mut Instance) }
}

fn text(data: *const c_char, size: u32) -> String {
    if data.is_null() || size == 0 {
        return String::new();
    }
    // SAFETY: the CDM hands bytes of that size.
    String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(data as *const u8, size as usize) }).into_owned()
}

fn bytes(data: *const c_char, size: u32) -> Vec<u8> {
    if data.is_null() || size == 0 {
        return Vec::new();
    }
    // SAFETY: as above.
    unsafe { std::slice::from_raw_parts(data as *const u8, size as usize) }.to_vec()
}

#[unsafe(no_mangle)]
unsafe extern "C" fn kweb_cdm_on_initialized(owner: *mut c_void, success: bool) {
    let instance = unsafe { instance(owner) };
    if let Some(reply) = instance.initialized.take() {
        if success {
            crate::keys::set_instance(instance.media_keys, instance.id);
        }
        reply(success.then_some(instance.id));
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn kweb_cdm_on_video_ready(owner: *mut c_void, status: u32) {
    let instance = unsafe { instance(owner) };
    if let Some(reply) = instance.video_ready.take() {
        if status != 0 {
            instance.decoder = None;
        }
        let _ = reply.send(if status == 0 { Ok(()) } else { Err(status) });
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn kweb_cdm_on_key_status(owner: *mut c_void, promise: u32, status: u32) {
    match unsafe { instance(owner) }.pending.remove(&promise) {
        Some(Pending::Status(reply)) => reply(Ok(status)),
        Some(Pending::Done(reply)) => reply(Ok(())),
        _ => {}
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn kweb_cdm_on_new_session(owner: *mut c_void, promise: u32, id: *const c_char, size: u32) {
    if let Some(Pending::NewSession(reply)) = unsafe { instance(owner) }.pending.remove(&promise) {
        reply(Ok(text(id, size)));
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn kweb_cdm_on_resolve(owner: *mut c_void, promise: u32) {
    match unsafe { instance(owner) }.pending.remove(&promise) {
        Some(Pending::Done(reply)) => reply(Ok(())),
        Some(Pending::NewSession(reply)) => reply(Ok(String::new())),
        Some(Pending::Status(reply)) => reply(Ok(0)),
        None => {}
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn kweb_cdm_on_reject(owner: *mut c_void, promise: u32, exception: u32, code: u32, message: *const c_char, size: u32) {
    let refusal = Refusal { exception, code, message: text(message, size) };
    match unsafe { instance(owner) }.pending.remove(&promise) {
        Some(Pending::Done(reply)) => reply(Err(refusal)),
        Some(Pending::NewSession(reply)) => reply(Err(refusal)),
        Some(Pending::Status(reply)) => reply(Err(refusal)),
        None => {}
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn kweb_cdm_on_message(owner: *mut c_void, id: *const c_char, id_size: u32, kind: u32, message: *const c_char, size: u32) {
    let instance = unsafe { instance(owner) };
    (instance.events)(Event::Message { session: text(id, id_size), kind, message: bytes(message, size) });
}

#[unsafe(no_mangle)]
unsafe extern "C" fn kweb_cdm_on_keys(owner: *mut c_void, id: *const c_char, id_size: u32, ids: *const u8, statuses: *const u32, count: u32) {
    let instance = unsafe { instance(owner) };
    let session = text(id, id_size);
    let mut keys = Vec::with_capacity(count as usize);
    for index in 0..count as usize {
        // SAFETY: `count` ids of 16 bytes and as many statuses, from the host.
        let (key, status) = unsafe { (std::slice::from_raw_parts(ids.add(16 * index), 16), *statuses.add(index)) };
        let key: KeyId = key.try_into().unwrap_or_default();
        keys.push((key, status));
    }
    // Usable keys are known to the decryptors at once (the page hears of them later).
    crate::keys::set_cdm_keys(instance.media_keys, instance.id, &session, &keys);
    (instance.events)(Event::Keys { session, keys });
}

#[unsafe(no_mangle)]
unsafe extern "C" fn kweb_cdm_on_expiration(owner: *mut c_void, id: *const c_char, id_size: u32, time: f64) {
    let instance = unsafe { instance(owner) };
    (instance.events)(Event::Expiration { session: text(id, id_size), time });
}

#[unsafe(no_mangle)]
unsafe extern "C" fn kweb_cdm_on_closed(owner: *mut c_void, id: *const c_char, id_size: u32) {
    let instance = unsafe { instance(owner) };
    let session = text(id, id_size);
    crate::keys::set_cdm_keys(instance.media_keys, instance.id, &session, &[]);
    (instance.events)(Event::Closed { session });
}

#[unsafe(no_mangle)]
unsafe extern "C" fn kweb_cdm_set_timer(owner: *mut c_void, delay_ms: i64, context: *mut c_void) {
    let host = unsafe { instance(owner) }.host;
    let due = Instant::now() + Duration::from_millis(delay_ms.max(0) as u64);
    LATER.with(|later| later.borrow_mut().timers.push((due, host, context)));
}

/// A name the CDM may give a file: its own, plain (Chromium allows no leading `_` either).
fn file_name(name: *const c_char, size: u32) -> Option<String> {
    let name = text(name, size);
    let plain =
        !name.is_empty() && name.len() <= 256 && !name.starts_with('_') && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'));
    plain.then_some(name)
}

#[unsafe(no_mangle)]
unsafe extern "C" fn kweb_cdm_file_load(owner: *mut c_void, name: *const c_char, size: u32, data: *mut *mut u8, length: *mut u32) -> bool {
    let instance = unsafe { instance(owner) };
    let Some(name) = file_name(name, size) else {
        return false;
    };
    let bytes = match &instance.storage {
        Storage::None => return false,
        Storage::Memory => instance.files.get(&name).cloned().unwrap_or_default(),
        // (One that isn't there is empty; one that can't be read is a fault.)
        Storage::Folder(folder) => match kweb_files::read(&folder.join(&name)) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(_) => return false,
        },
    };
    let bytes = bytes.into_boxed_slice();
    // SAFETY: the host's out pointers; the bytes are given back with `kweb_cdm_free`.
    unsafe {
        *length = bytes.len() as u32;
        *data = Box::into_raw(bytes) as *mut u8;
    }
    true
}

#[unsafe(no_mangle)]
unsafe extern "C" fn kweb_cdm_file_store(owner: *mut c_void, name: *const c_char, size: u32, data: *const u8, length: u32) -> bool {
    let instance = unsafe { instance(owner) };
    let Some(name) = file_name(name, size) else {
        return false;
    };
    let bytes = if data.is_null() || length == 0 {
        Vec::new()
    } else {
        // SAFETY: the CDM's bytes, of that length, for the call.
        unsafe { std::slice::from_raw_parts(data, length as usize) }.to_vec()
    };
    match &instance.storage {
        Storage::None => false,
        Storage::Memory => {
            instance.files.insert(name, bytes);
            true
        }
        // (Written whole, then put in its place: a file the CDM finds is never half written.)
        Storage::Folder(folder) => {
            let path = folder.join(&name);
            let part = folder.join(format!(".{name}.part"));
            kweb_files::create_dir_all(folder).is_ok() && kweb_files::write(&part, &bytes).is_ok() && kweb_files::rename(&part, &path).is_ok()
        }
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn kweb_cdm_free(data: *mut u8, length: u32) {
    if !data.is_null() {
        // SAFETY: bytes `kweb_cdm_file_load` gave, of that length.
        drop(unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(data, length as usize)) });
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn kweb_cdm_later(_owner: *mut c_void, task: unsafe extern "C" fn(*mut c_void), data: *mut c_void) {
    LATER.with(|later| later.borrow_mut().tasks.push((task, data)));
}

/// Whether there is a CDM is the whole process's: the tests that look take turns.
#[cfg(test)]
pub(crate) static TURN: Mutex<()> = Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    /// (One test: the environment is the process's.)
    #[test]
    fn finds_the_newest_and_looks_again() {
        let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
        let base = std::env::temp_dir().join(format!("kweb-eme-cdm-{}", std::process::id()));
        let own = base.join("own");
        let put = |folder: &Path| {
            std::fs::create_dir_all(folder).unwrap();
            std::fs::write(folder.join("libwidevinecdm.so"), "no library").unwrap();
        };
        // SAFETY: the tests of this crate that read or write these take turns.
        unsafe {
            std::env::remove_var("KWEB_WIDEVINE");
            std::env::set_var("HOME", &base);
            std::env::remove_var("XDG_CONFIG_HOME");
        }
        std::fs::create_dir_all(&base).unwrap();
        // (A machine with Google Chrome has one there whatever the home folder holds.)
        let chrome = Path::new("/opt/google/chrome/WidevineCdm").exists();
        set_folder(own.clone());
        assert!(chrome || (is_missing() && !available()));
        put(&own.join("4.9.3112.0"));
        assert!(chrome || is_missing());
        look_again();
        assert!(available() && !is_missing());
        put(&own.join("4.10.1.0"));
        put(&own.join("not a version"));
        assert_eq!(library(), Some(own.join("4.10.1.0/libwidevinecdm.so")));
        put(&base.join(".config/chromium/WidevineCdm/4.10.2.0/_platform_specific/linux_x64"));
        assert!(library().unwrap().starts_with(base.join(".config")));
        // Off is not missing.
        set_allowed(false);
        assert!(!available() && !is_missing());
        set_allowed(true);
        // One that won't load is no thread's; the next try looks anew.
        assert!(!start());
        std::fs::remove_dir_all(&base).unwrap();
    }
}
