// Every unsafe operation in an `unsafe` block of its own, with a `// SAFETY:` comment
// saying why it holds (the audit of 2026-12-17).
#![warn(unsafe_op_in_unsafe_fn, clippy::undocumented_unsafe_blocks)]
//! kweb — Kite's web engine.
//!
//! kweb is built on Servo: Servo parses, styles, lays out, runs scripts and paints; kweb
//! is what a browser needs around that, shaped so the browser never sees Servo's types.
//! What Servo cannot do yet (see `docs/kweb.md`) is to be added here or upstream, and a
//! part of Servo that has to be replaced can be, behind this interface.
//!
//! The engine lives on a thread of its own ("kweb"). An [`Engine`] and its [`View`]s are
//! handles that can be used from any thread: a call sends a command and returns at once.
//! What comes back are [`Event`]s, queued on the view; the view's notify function says
//! that there are some (from the engine's thread, so it should only schedule the pick-up).
//!
//! ```no_run
//! let engine = kweb::Engine::start(kweb::Config::default());
//! let view = engine.new_view(1024, 768, 1.0, "https://example.org/", None, false, None);
//! view.set_notify(Some(Box::new(|| { /* wake the user interface */ })));
//! // on the user interface's thread, when woken:
//! for event in view.take_events() {
//!     if let kweb::Event::Frame = event {
//!         let _picture = view.take_frame();
//!     }
//! }
//! ```

pub mod access;
mod asking;
mod engine;
mod foreign;
pub mod pdf;

/// A picture's bytes decoded as kweb decodes pictures in pages (PNG, JPEG, the first
/// picture of a GIF or WebP, BMP, ICO, AVIF): (width, height, RGBA premultiplied by
/// alpha). None for what it can't decode (SVG, say).
fn decode_picture(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let image = pixels::load_from_memory(bytes, pixels::CorsStatus::Safe)?;
    let frame = image.frames.first()?;
    let all = image.bytes.get();
    let rgba = all.get(frame.byte_range.clone())?.to_vec();
    (rgba.len() == frame.width as usize * frame.height as usize * 4).then_some((frame.width, frame.height, rgba))
}

/// The versions kweb is built with, as (Servo, SpiderMonkey, pdf.js): for an About
/// dialog. pdf.js's is "" when kweb was built without it.
pub fn engine_versions() -> (&'static str, &'static str, &'static str) {
    (env!("KWEB_SERVO_VERSION"), env!("KWEB_SPIDERMONKEY_VERSION"), pdf::version())
}
mod clock;
pub mod downloads;
mod gpu;
mod locating;
pub mod page_process;
mod page_sandbox;
pub mod pictures;
mod private_storage;
pub mod push;
/// The push service of a profile, for [`Config::push`].
pub use kweb_push;
mod site_notices;
mod small_window;
pub use gpu::{QtShare, SharedFrame};
pub use site_notices::{site_notice_clicked, site_notice_gone};
pub use small_window::{set_small_window, SmallWindow, VideoCommand, VideoPicture, VideoState};
mod userscripts;

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

/// The keys of a key press, after the UI Events specification.
pub mod keys {
    pub use servo::{Code, Key, KeyState, Location, Modifiers, NamedKey};
}

/// What to ask of a request before it is sent.
pub type RequestFilter = Arc<dyn Fn(&Request) -> Decision + Send + Sync>;

/// What a page asks the user for ([`Event::Permission`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Permission {
    /// To keep the screen from switching off.
    KeepScreenOn,
    /// To know where the user is (`navigator.geolocation`): see [`Event::Locating`].
    Location,
    /// MIDI devices (`navigator.requestMIDIAccess`), for `navigator.permissions.query`: the
    /// question itself is the browser's (Kite's world messages "kite-midi").
    Midi,
    /// MIDI devices with SysEx (`requestMIDIAccess({sysex: true})`), as `Midi`.
    MidiSysex,
    /// To show notifications ([`Event::Notice`]).
    Notifications,
    /// The camera, the microphone, or both: for as long as the page is there
    /// ([`Event::Capturing`]).
    Camera,
    Microphone,
    CameraAndMicrophone,
}

/// What may play of itself ([`Config::autoplay`]).
pub use script::autoplay::Rule as Autoplay;

/// Whether the user has answered a site before ([`Config::permissions`]).
pub struct PermissionQuestion<'a> {
    /// The page shown, whatever frame of it asks.
    pub page: &'a str,
    /// [`Permission::Location`] or [`Permission::Notifications`].
    pub what: Permission,
    /// In a private view.
    pub private: bool,
}

/// Where the user is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Whereabouts {
    pub latitude: f64,
    pub longitude: f64,
    /// In metres, as are the others; the speed in metres a second, the heading in degrees
    /// from the north.
    pub accuracy: f64,
    pub altitude: Option<f64>,
    pub altitude_accuracy: Option<f64>,
    pub heading: Option<f64>,
    pub speed: Option<f64>,
}

/// A notification of a page's.
pub struct Notice {
    pub id: u64,
    /// The site it is from ("https://example.org").
    pub origin: String,
    pub title: String,
    pub body: String,
    pub icon: Option<Frame>,
    /// It stays until the user has seen to it.
    pub stays: bool,
    pub silent: bool,
    /// What stands on its buttons, two at most. Pressing one is a click ([`View::notice_clicked`]).
    pub buttons: Vec<String>,
}

/// A notification of a site's service worker, which belongs to no page.
pub enum SiteNotice {
    /// What becomes of it, [`site_notice_clicked`] and [`site_notice_gone`] are to be told.
    Show { notice: Notice, private: bool },
    /// It is to be taken away.
    Close(u64),
}

/// What a [`RequestFilter`] answers: at once, or with the work that finds out, which is
/// done on another thread while the page and the engine go on. (The request waits. It is
/// for what takes time: asking an extension.)
pub enum Decision {
    Now(Verdict),
    Later(Box<dyn FnOnce() -> Verdict + Send>),
}

impl From<Verdict> for Decision {
    fn from(verdict: Verdict) -> Self {
        Self::Now(verdict)
    }
}

/// What becomes of a request (`RequestFilter`).
#[derive(Clone, Debug, PartialEq)]
pub enum Verdict {
    /// As the page asked.
    Allow,
    /// Not sent.
    Block,
    /// To this address instead, in place of the one asked for (an upgrade to https, an
    /// address without tracking parameters): the page sees the new address.
    Rewrite(String),
    /// Sent with these headers, in place of the request's own of those names, and to
    /// another address if one is given (as `Rewrite`).
    Change { url: Option<String>, headers: Vec<(String, String)> },
    /// Answered with this instead (a content blocker's harmless stand-in).
    Respond { mime: String, body: Vec<u8> },
    /// A top-level page that isn't loaded: the embedder shows this address instead
    /// (`Event::Diverted`), a warning of its own, say. Elsewhere: blocked.
    Divert(String),
}

/// A request a page is about to make.
pub struct Request<'a> {
    pub url: &'a str,
    pub method: &'a str,
    /// The page the request comes from, if known: for what a frame asks for, the frame's
    /// document.
    pub referrer: Option<&'a str>,
    /// The page the view shows, whatever frame the request comes from ("" if none yet).
    pub page: &'a str,
    /// What is asked for: "document", "script", "image", "style", "font", … ("" if unknown).
    pub destination: &'a str,
    pub main_frame: bool,
    /// The origin of the document or worker that asks, also where it sends no referrer;
    /// "null" for an opaque one, "" if it is not known.
    pub asked_by: &'a str,
    /// It comes from a frame, or is a frame's own document.
    pub from_frame: bool,
    /// What `destination` ("") does not tell apart from a `fetch()`.
    pub websocket: bool,
    pub beacon: bool,
    /// The view it is for ([`View::id`]); 0 if for none (a worker of several pages).
    pub view: u64,
    /// The view is a private one.
    pub private: bool,
}

/// The desktop's clipboard, as far as pages and their fields use it. Called on the
/// engine's thread.
pub trait Clipboard: Send + Sync {
    fn text(&self) -> Option<String>;
    fn set_text(&self, text: &str);
    /// All it holds that pages can have: each kind (`text/plain`, `text/html`, `image/png`) with
    /// its bytes, for pastes and `navigator.clipboard.read()`. Called on pages' threads. By
    /// default the text.
    fn read(&self) -> Vec<(String, Vec<u8>)> {
        self.text().filter(|t| !t.is_empty()).map(|t| vec![("text/plain".to_owned(), t.into_bytes())]).unwrap_or_default()
    }
    /// Puts these kinds there at once, in place of what was there (copies, `write()`). By
    /// default the text.
    fn write(&self, items: Vec<(String, Vec<u8>)>) {
        let text = items.iter().find(|(kind, _)| kind == "text/plain").map(|(_, t)| String::from_utf8_lossy(t).into_owned());
        self.set_text(&text.unwrap_or_default());
    }
}

/// The embedder's clipboard for pages' rich reads and writes (`script::rich_clipboard`).
struct RichClipboard(Arc<dyn Clipboard>);

impl script::rich_clipboard::DesktopClipboard for RichClipboard {
    fn read(&self) -> Vec<(String, Vec<u8>)> {
        self.0.read()
    }
    fn write(&self, items: Vec<(String, Vec<u8>)>) {
        self.0.write(items)
    }
}

/// How the engine is set up. There is one engine in a process.
#[derive(Default, Clone)]
pub struct Config {
    /// Where cookies, storage and the cache are kept. None: nothing outlives the engine.
    pub profile_dir: Option<PathBuf>,
    /// A folder in the computer's memory, for what private pages keep and need for a while:
    /// none of it is to be on a disk. None: what sites store is in the system's temporary
    /// folder until the engine ends, and of videos only the part around what plays is there.
    pub private_dir: Option<PathBuf>,
    /// The User-Agent header; None for the engine's own.
    pub user_agent: Option<String>,
    /// The proxy pages' requests go through: an address (`http://host:port`,
    /// `socks5h://host:port`; SOCKS5 with `h` looks names up through it too), "" for
    /// none, or None for the environment's (`http_proxy`, `https_proxy`, `all_proxy`,
    /// `no_proxy`, as other programs take it).
    pub proxy: Option<String>,
    /// A user agent of its own for a site, by host (None: `user_agent`): what a top-level
    /// page there, its requests, frames and workers send and say (the network side
    /// decides it, net_traits::user_agents). A frame there in another site's page as well,
    /// where that site has none.
    pub site_user_agent: Option<std::sync::Arc<dyn Fn(&str) -> Option<String> + Send + Sync>>,
    /// Whether a host's cookies are kept and sent: `(host, third_party)`, where a third
    /// party's are those of a site other than the page shown at the top. None: all are.
    pub cookie_filter: Option<std::sync::Arc<dyn Fn(&str, bool) -> bool + Send + Sync>>,
    /// What the user has answered a site before: true and false are given to the page
    /// unasked, also as what `Notification.permission` and `navigator.permissions` say; None:
    /// it is asked ([`Event::Permission`]), and the answer is to be kept before it is given.
    /// Called on a page's thread.
    pub permissions: Option<Arc<dyn Fn(&PermissionQuestion) -> Option<bool> + Send + Sync>>,
    /// What may play of itself on a site: told the page shown (its origin) and whether it is a
    /// private view's. Asked each time something would play, until the user has clicked or typed
    /// in the page: from then on all may. None: all may always.
    pub autoplay: Option<Arc<dyn Fn(&str, bool) -> Autoplay + Send + Sync>>,
    /// Push messages for sites. Without it pages get no subscription ([`set_push`]).
    pub push: Option<kweb_push::Service>,
    /// Asked for every request, on the engine's thread.
    pub request_filter: Option<RequestFilter>,
    /// Follow the rules of the time of the Acid3 test (2008) in the four places where
    /// today's standards differ from them and the test still checks: which names an
    /// element or doctype made by script may have, which error a malformed qualified
    /// name gives, and that a document's root matches no `:first-child` or its like.
    /// With it Acid3 scores 100; without, 96, which is what following today's standards
    /// comes to.
    pub acid3_rules: bool,
    /// Addresses of the browser's own: a scheme (`moz-extension`, say) and what answers
    /// for it, for anything a page loads from there or goes to. Not answered: the load
    /// fails.
    pub schemes: Vec<(String, SchemeHandler)>,
    /// Without one, copying and pasting stay inside the engine.
    pub clipboard: Option<Arc<dyn Clipboard>>,
    /// Engine features that are off unless asked for, by their names in Servo's
    /// preferences (such as "dom_indexeddb_enabled").
    pub enable: Vec<String>,
    /// How many pages back (and forward) each view keeps alive, so that going back to
    /// them is instant; the others are loaded again. Each such page keeps all its memory
    /// (its script heap, document and layout). None: Servo's 20.
    pub back_forward_pages: Option<usize>,
    /// What pages are painted with (see `Painting`).
    pub painting: Painting,
    /// PDF documents are not shown with pdf.js (`pdf.rs`), as before: they show as content
    /// of an unknown type.
    pub pdf_viewer_off: bool,
    /// Opens a page in a new tab in front: its address, its container ("": none) and whether
    /// it is a private one's. A service worker asks for it when the user has clicked one of
    /// its notifications. None: such a worker is told that it can't.
    pub open_tab: Option<TabOpener>,
    /// Has the desktop show the notifications of service workers, which there may be no page
    /// for. None: they may show none.
    pub site_notices: Option<SiteNoticeSink>,
    /// The pages of each site run in a process of their own. The program has to call
    /// [`page_process::be_one_if_asked`] first of all then.
    pub page_processes: bool,
    /// Pages have WebGPU (`navigator.gpu`), as it starts: [`set_webgpu`]. Only with
    /// [`Self::page_processes`]: what talks to the graphics card for them is a process of
    /// its own too.
    pub webgpu: bool,
}

/// [`Config::open_tab`]. Called on a thread of the engine's.
pub type TabOpener = Arc<dyn Fn(&str, &str, bool) + Send + Sync>;

/// [`Config::site_notices`]. Called on a thread of the engine's.
pub type SiteNoticeSink = Arc<dyn Fn(SiteNotice) + Send + Sync>;

/// What pages are painted with.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Painting {
    /// The CPU (Mesa's software renderer); each picture is read back. The same pixels
    /// everywhere: the test tools use it.
    #[default]
    Software,
    /// The graphics card; each picture is read back.
    Gpu,
    /// The graphics card, sharing textures with the window's OpenGL context: no copy.
    /// A view's pictures are then taken with [`View::take_gpu_frame`], and
    /// [`View::take_frame`] has none.
    GpuShared(QtShare),
}

/// A rendered picture of a view: `width` × `height` pixels, four bytes each (red, green,
/// blue, alpha), rows from the top.
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// How far a page has come.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Load {
    Started,
    /// The page's head is read; the page starts to show.
    Showing,
    Finished,
    Stopped,
}

/// What a view reports.
pub enum Event {
    /// A new picture is ready: [`View::take_frame`].
    Frame,
    /// [`View::print`] has written its file, or could not, for this reason.
    Printed {
        path: PathBuf,
        error: Option<String>,
    },
    Url(String),
    Title(String),
    Load(Load),
    /// The view's page is on its way to this address (a link, a script, a page opened
    /// in a new view): the server has been asked and has not answered yet. `Load`
    /// follows once it has, or `NavigationCalledOff`. (A `View::load` is not told so:
    /// who called it knows.)
    Navigating(String),
    /// The page went to an address the engine cannot show, one for another program
    /// (`mailto:`, `smb://…`, `magnet:`): not followed. The browser may offer to hand it
    /// to the desktop.
    External(String),
    /// The page asks to open links of a kind (`navigator.registerProtocolHandler`:
    /// `mailto:`, `web+…`), at `url`, where "%s" stands for the link. The engine keeps
    /// nothing of it: the browser asks the user, keeps the answer, and takes such links
    /// there itself.
    ProtocolHandler {
        scheme: String,
        url: String,
    },
    /// What `Navigating` told of came to nothing: the server sent nothing to show (a
    /// 204) or a file to save. The page that was there stays.
    NavigationCalledOff,
    /// The link under the pointer, or None when it left one.
    HoveredLink(Option<String>),
    /// The advisory information (`title`) of what is under the pointer changed: the text
    /// to show as a tooltip, or none (Servo's `script::tooltips`).
    Tooltip(Option<String>),
    /// A page's drag begins (a link, a picture, selected text, an element the page lets
    /// be dragged), for the embedder to carry as a drag of the desktop: only with
    /// [`set_desktop_drags`], see there.
    DragStart(DragStart),
    /// Addresses (links, files) were dropped on a page that takes no drops, from another
    /// program or another view: browsers open them in its place.
    DropOpen(Vec<String>),
    /// The pointer's shape, by its CSS name ("default", "pointer", "text", …).
    Cursor(&'static str),
    History {
        can_go_back: bool,
        can_go_forward: bool,
        /// The address Back leads to.
        before: Option<String>,
    },
    /// The page's icon changed: [`View::take_favicon`].
    Favicon,
    /// The page asked to be shown full screen, or to leave it.
    FullScreen(bool),
    /// A line a page wrote to its console, and where: the script's address, line and
    /// column (an empty address where it is not known). And when, by the system's clock:
    /// milliseconds since 1970, with their fractions.
    Console {
        level: &'static str,
        message: String,
        url: String,
        line: u32,
        column: u32,
        time: f64,
    },
    /// What the network says of a request of this view's, while the view is watched
    /// ([`View::watch_network`]).
    Network(NetworkEvent),
    /// The page was right-clicked: a context menu is due.
    ContextMenu(MenuRequest),
    /// A drop-down list was opened.
    Select(SelectRequest),
    /// A file input (`<input type=file>`) asks for files to be picked.
    Files(FilesRequest),
    /// The page asks to read the clipboard (`navigator.clipboard.readText`, after the
    /// user did something): the user is to be asked, as Firefox does with its "Paste"
    /// button. To be answered with [`View::answer_clipboard_read`].
    ClipboardRead(u64),
    /// The page shows a message or asks something (`alert`, `confirm`, `prompt`), and
    /// stands still until it is answered with [`View::answer_dialog`], which whoever
    /// takes a view's events has to do, whatever becomes of it.
    Dialog(DialogRequest),
    /// The page has come to want to be asked before it is left, or a page has taken its place
    /// that doesn't (yet): while it does, the browser asks with [`View::ask_to_leave`] before
    /// it loads another page in the view, goes back or forward, or closes it. (Links,
    /// scripts and a reload ask without that, by a dialog, [`DialogKind::Leave`].)
    AsksToLeave(bool),
    /// The page asks for something that is the user's to give ([`Permission`]), and waits for
    /// [`View::answer_permission`].
    Permission {
        id: u64,
        what: Permission,
    },
    /// The page, which the user lets know, waits to be told where that is
    /// ([`View::place`]): Some(true) if as exactly as can be. None: no longer. Told anew for
    /// each time it asks: one that was told already wants what is known now.
    Locating(Option<bool>),
    /// It could not be told, for what `place_teller` was given.
    NoPlace,
    /// Something in the page would have played of itself, and may not ([`Config::autoplay`]).
    AutoplayBlocked,
    /// A question of [`Event::Permission`]'s is no longer open: its page is gone.
    PermissionWithdrawn(u64),
    /// What the view's pages have open now. ([`View::stop_capturing`] takes it away.)
    Capturing {
        camera: bool,
        microphone: bool,
    },
    /// The page shows a notification: [`View::notice_clicked`], [`View::notice_closed`].
    Notice(Notice),
    /// It takes one away.
    NoticeClosed(u64),
    /// A notification of the page was clicked: the view is to come to the front.
    BringUp,
    /// The page keeps the screen on now, or no longer (`navigator.wakeLock`).
    KeepsScreenOn(bool),
    /// The page, or a frame it lets play protected media (the origin that asked), would play some
    /// if there were a Widevine CDM ([`set_widevine_folder`]); it was told that there is none.
    /// Comes for each time it asks.
    LacksWidevine(String),
    /// The page would like to turn speech into text, for which these models ([`dictation::Models`])
    /// have to be downloaded first: the user is to be asked. [`dictation::answer`] says what has
    /// become of it.
    WantsSpeechModels {
        id: u64,
        models: Vec<String>,
    },
    /// Nobody waits for that answer any more.
    WantsNoSpeechModels(u64),
    /// The page wants the pointer held (`requestPointerLock()`): [`View::pointer_held`] when it
    /// is, then [`View::pointer_moved`]; [`View::pointer_free`] when it isn't, or no longer.
    /// `unadjusted`: moves without the desktop's acceleration.
    HoldPointer {
        unadjusted: bool,
    },
    /// It lets go of it.
    FreePointer,
    /// Its video for the small window, picture-in-picture ([`set_small_window`]).
    SmallWindow(SmallWindow),
    /// A server asks for a name and a password itself (HTTP authentication), for a page or a
    /// frame, which waits for [`View::answer_sign_in`].
    SignIn(SignInRequest),
    /// The field of the page that takes text and has the focus, or that there is none (any
    /// more): an input method is to be on only while there is one. Told again when the
    /// caret in it moves, once something was composed ([`View::compose`]).
    TextField(Option<TextField>),
    /// The user pressed Tab (or Shift and Tab: not `forward`) at the last thing of the page that
    /// can have the focus: the browser's own controls are next. [`View::tab_into`] is the way
    /// back.
    TabbedOut {
        forward: bool,
    },
    /// The page took back a menu, list or dialog it asked for (it went elsewhere, say): what
    /// is shown for it should close. No answer is wanted any more.
    ControlClosed(u64),
    /// A colour, date or time input wants its picker: to be answered with
    /// [`View::answer_pick`].
    Pick(PickRequest),
    /// A page opened another one (`window.open`, a link with a target), or the user
    /// opened a link in a new view (a middle click or a Ctrl+click on it: `user_link`,
    /// which browsers put in a tab behind the current one, or in front with Shift:
    /// `in_front`; a Shift+click: `new_window`). The view is already loading; dropping
    /// it closes it.
    Opened {
        view: View,
        user_link: bool,
        in_front: bool,
        new_window: bool,
    },
    /// The page asked for its view to be closed.
    CloseRequested,
    /// A page saves a file ([`downloads`]): it is on its way to a file of its own until
    /// the browser names the place for it ([`downloads::accept`]) or calls it off
    /// ([`downloads::cancel`]). `total`: its size, if known.
    Download {
        id: u64,
        url: String,
        file_name: String,
        mime: String,
        total: Option<u64>,
    },
    /// The page asked for something from the network (also what the request filter then
    /// refused: `blocked`). `kind`: what it is for ("document", "script", "image", …).
    Request {
        url: String,
        method: String,
        kind: String,
        main_frame: bool,
        blocked: bool,
    },
    /// A page load the request filter sent elsewhere (`Verdict::Divert`): the embedder is
    /// to show this address in the view's place.
    Diverted(String),
    /// The page at the top couldn't be loaded (the view shows an error page in its place):
    /// its address, the server's certificate if that was the reason, and the reason in the
    /// network's words, with what it came from ("HTTP failure: client error (Connect):
    /// tcp connect error: deadline has elapsed" for a server that never answered).
    LoadFailed {
        url: String,
        certificate: Option<BadCertificate>,
        reason: String,
    },
    /// A script in one of the page's worlds wrote to its console (a world's console is
    /// its own: the page neither sees these lines nor can write one). This is how a
    /// browser's scripts talk to it. `top`: from the page itself, not from a frame in
    /// it; `url`: the address of the document the script ran in; `document`: which one it
    /// is, for an answer to it alone ([`View::evaluate_in_document`]).
    Message {
        world: u32,
        top: bool,
        document: String,
        url: String,
        level: String,
        text: String,
    },
    /// The answer to [`View::evaluate`]: the value as JSON, or what went wrong.
    Evaluated {
        id: u64,
        result: Result<String, String>,
    },
    /// The page's content process failed.
    Crashed(String),
    /// After [`Event::Crashed`]: the engine has no page to show in the crashed one's place (it was
    /// the view's first, and still on its way). The view is to be closed, and another made.
    NoPageLeft,
    /// The view's painting ended (a thread of it panicked): nothing is painted in this view any
    /// more, and the page in it runs on unseen. The view is to be closed, and another made.
    PaintingLost(String),
    /// The whole engine ended: nothing is done any more for any view ([`ended`]).
    EngineEnded(String),
}

/// A right click on a page: where, and on what. To be answered with
/// [`View::answer_menu`], whatever the user does.
#[derive(Clone, Debug)]
pub struct MenuRequest {
    pub id: u64,
    /// Where, in device pixels from the view's top left corner.
    pub x: i32,
    pub y: i32,
    /// The link under the pointer, and the picture.
    pub link: Option<String>,
    pub image: Option<String>,
    /// A field that takes text.
    pub editable: bool,
    /// Selected text is under the pointer.
    pub selection: bool,
    /// The `<video>` or `<audio>` under the pointer, if there is one.
    pub media: Option<MenuMedia>,
    /// The word under the pointer, if it is one typed there that is in no dictionary, and
    /// what it might have been, the likeliest first ([`MenuAction::Replace`]).
    pub misspelled: Option<String>,
    pub suggestions: Vec<String>,
}

/// The media element a context menu is for.
#[derive(Clone, Debug)]
pub struct MenuMedia {
    /// A video, else audio.
    pub video: bool,
    /// Its address, if it has one.
    pub url: Option<String>,
    /// Whether it loops, and whether it shows its controls.
    pub looping: bool,
    pub controls: bool,
}

/// What only the engine can do for a context menu's entry. The rest (opening a link in
/// a tab, copying an address) the browser does itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuAction {
    Cut,
    Copy,
    Paste,
    PasteAsText,
    SelectAll,
    /// Of the media element the menu is for.
    MediaPlayPause,
    MediaLoop,
    MediaControls,
    /// The video in the small window ([`set_small_window`]), or back in the page.
    PictureInPicture,
    /// This word in the place of the misspelled one.
    Replace(String),
    Undo,
    Redo,
}

/// A drop-down list (`<select>`) was opened: what it offers, and where the element is.
/// To be answered with [`View::answer_select`].
#[derive(Clone, Debug)]
pub struct SelectRequest {
    pub id: u64,
    /// The element, in device pixels from the view's top left corner.
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub rows: Vec<SelectRow>,
    /// Several options can be chosen at once.
    pub multiple: bool,
}

/// Which words are right in what is typed in pages: [`spelling::configure`] says by which
/// dictionaries that is checked. Nothing is until then.
pub use kweb_spelling as spelling;

/// The paper that a page is printed on ([`View::print`]).
pub use kweb_print::Settings as PrintSettings;

/// What a page's dialog is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DialogKind {
    /// A message (`alert`).
    Alert,
    /// A question to say yes or no to (`confirm`).
    Confirm,
    /// A question for some text (`prompt`).
    Prompt,
    /// The page is being left, and says that what was done in it would be lost
    /// (`beforeunload`): accepted, it goes. It has no words of its own for it.
    Leave,
    /// The page asks to be printed (`print`): answered with [`View::print`] and this
    /// number, or not accepted.
    Print,
}

/// What the user is about to do to a page ([`View::ask_to_leave`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Leaving {
    /// Close it, or load another in its place.
    For,
    /// A step in the history, which may stay within the page.
    Back,
    Forward,
}

/// A page's dialog ([`Event::Dialog`]). What it says is the page's, for which it must not
/// be mistaken: the browser shows it as the page's, with the origin.
#[derive(Clone, Debug)]
pub struct DialogRequest {
    pub id: u64,
    pub kind: DialogKind,
    /// The origin of the page ("https://example.org"); "null" where it has none to speak of.
    pub origin: String,
    /// What it says, in lines; cut where a page says more than anyone would read.
    pub message: String,
    /// The text a `prompt` begins with.
    pub value: String,
    /// The page has shown a dialog before: the browser may offer to have no more of them.
    pub again: bool,
}

/// A certificate nobody vouches for, or one that has run out, or is another server's: the
/// reason a page was not loaded ([`Event::LoadFailed`]).
#[derive(Clone, Debug, PartialEq)]
pub struct BadCertificate {
    /// Its SHA-256, in hex: what [`accept_certificate`] takes.
    pub fingerprint: String,
    /// The user may go on all the same. Not where the server has said it is only to be
    /// reached with a certificate in order (HSTS), nor where the issuer has taken it back.
    pub overridable: bool,
}

/// The certificates accepted until the engine ends: by host and fingerprint.
static ACCEPTED_CERTIFICATES: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

/// Whether the user has accepted the certificate with this fingerprint for this host, for
/// good ([`set_certificate_exceptions`]).
pub type CertificateExceptions = Box<dyn Fn(&str, &str) -> bool + Send + Sync>;

/// Who knows of the certificates the user has accepted for good. To be called once; asked
/// about a certificate that is not in order alone, on the network's threads.
pub fn set_certificate_exceptions(exceptions: CertificateExceptions) {
    net::certificates::set_accepted_certificates(Box::new(move |host, fingerprint| {
        let for_now = ACCEPTED_CERTIFICATES.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|(h, f)| h == host && f == fingerprint);
        for_now || exceptions(host, fingerprint)
    }));
}

/// What a certificate's issuer, serial number and logs are: what lists of withdrawn ones go by.
pub use net::certificates::Issued;

/// Who knows which certificates were withdrawn by who issued them. To be called once; asked on
/// the network's threads about each that is in order otherwise, as a connection is made. The
/// page is not loaded then ([`Event::LoadFailed`]), and the user can't go on all the same.
pub fn set_revoked_certificates(revoked: net::certificates::Revoked) {
    net::certificates::set_revoked_certificates(revoked);
}

/// The user goes on to `host` with the certificate with this fingerprint, whatever is wrong
/// with it, until the engine ends.
pub fn accept_certificate(host: &str, fingerprint: &str) {
    let accepted = (plain_host(host), fingerprint.to_owned());
    let mut certificates = ACCEPTED_CERTIFICATES.lock().unwrap_or_else(|e| e.into_inner());
    if !certificates.contains(&accepted) {
        certificates.push(accepted);
    }
}

/// Whether `host` was reached with a certificate that is not in order: what is sent there is
/// encrypted, but who reads it is anybody's guess.
pub fn certificate_passed_over(host: &str) -> bool {
    net::certificates::was_passed_over(&plain_host(host))
}

/// Whether a cookie's domain (without its leading dot) is one of these, or, `under`, a name
/// under one of them.
pub(crate) fn is_of(domains: &[String], under: bool, domain: &str) -> bool {
    domains.iter().any(|d| d == domain || (under && domain.strip_suffix(d.as_str()).is_some_and(|sub| sub.ends_with('.'))))
}

/// As the TLS code names it: small letters, and an IPv6 address without its brackets.
fn plain_host(host: &str) -> String {
    host.trim_start_matches('[').trim_end_matches(']').to_ascii_lowercase()
}

/// A server wants a name and a password ([`Event::SignIn`]).
#[derive(Clone, Debug)]
pub struct SignInRequest {
    pub id: u64,
    /// What is asked for; the login is for its origin.
    pub url: String,
    /// What the server names what it guards by: its own words.
    pub realm: String,
    /// What was given before was refused.
    pub refused: bool,
}

pub use script::ime::FieldKind;

/// A field that takes text ([`Event::TextField`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextField {
    /// Another for another field.
    pub id: u64,
    pub kind: FieldKind,
    pub multiline: bool,
    /// Where the caret is, in the engine's device pixels from the view's corner: x, y,
    /// width, height.
    pub caret: [f32; 4],
}

/// What an input's picker picks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PickKind {
    Color,
    Date,
    Time,
    DateTimeLocal,
    Month,
    Week,
}

/// An input wants its value picked ([`Event::Pick`]). Values are as the HTML standard
/// writes them: "#rrggbb", "2026-12-09", "14:30", "2026-12-09T14:30", "2026-12",
/// "2026-W50"; empty for none.
#[derive(Clone, Debug)]
pub struct PickRequest {
    pub id: u64,
    pub kind: PickKind,
    pub value: String,
    /// The least and the greatest value the input takes; empty for none.
    pub min: String,
    pub max: String,
    /// The input's step in seconds (0: any): a time picker shows seconds if it is
    /// not of whole minutes.
    pub step: f64,
    /// Where the input is, in the engine's device pixels from the view's corner.
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

/// A style sheet for how form controls look by default, as one of the engine's own (any
/// style sheet of a page's wins over it). To be called before the engine starts; later
/// calls change nothing. `KWEB_CONTROLS_CSS` names a file to take instead.
pub fn set_control_styles(css: String) {
    page_process::CONTROL_STYLES.set(css)
}

/// The font family that the desktop writes its windows in, for pages that ask for `system-ui`.
/// To be called before the engine starts.
pub fn set_interface_font(family: String) {
    fonts::set_interface_font(family)
}

pub use script::pickers::DateFormats;

/// How the user writes dates and times: what date and time inputs show their values
/// in. To be called once the locale is known (and again when it changes).
pub fn set_date_formats(formats: DateFormats) {
    script::pickers::set_date_formats(formats)
}

/// A file input wants files: to be answered with [`View::answer_files`].
#[derive(Clone, Debug)]
pub struct FilesRequest {
    pub id: u64,
    /// Several files can be picked.
    pub multiple: bool,
    /// A folder is to be picked (`webkitdirectory`): the page gets all files in it and in the
    /// folders inside it.
    pub folder: bool,
    /// The kinds of file the input takes (its `accept`): extensions without the dot, and
    /// MIME types (`text/plain`); empty for any.
    pub extensions: Vec<String>,
}

/// A line of a drop-down list: an option, or the heading of a group of them.
#[derive(Clone, Debug)]
pub struct SelectRow {
    pub label: String,
    /// The option's number, to answer with. None: a group's heading.
    pub option: Option<usize>,
    pub disabled: bool,
    pub selected: bool,
    /// An option that belongs to the group above it.
    pub grouped: bool,
}

/// A pointer button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left,
    Middle,
    Right,
    Back,
    Forward,
}

/// A key press or release.
#[derive(Clone, Debug)]
pub struct KeyInput {
    pub down: bool,
    pub key: keys::Key,
    pub code: keys::Code,
    pub location: keys::Location,
    pub modifiers: keys::Modifiers,
    pub repeat: bool,
}

/// An editing command for the focused field or the selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edit {
    Copy,
    Cut,
    Paste,
    /// Its text alone, without the look it has.
    PasteAsText,
    /// The last edit undone where the focus is (a text field, editable content), or what was
    /// undone redone.
    Undo,
    Redo,
}

/// A page's drag, for the embedder to carry ([`Event::DragStart`]).
#[derive(Clone, Debug)]
pub struct DragStart {
    /// For [`View::drag_enter`], when the drag comes over a view of this process, and
    /// for [`View::drag_end`].
    pub id: u64,
    /// What is dragged, as strings by type ("text/plain", "text/uri-list", "text/html",
    /// types of the page's own).
    pub items: Vec<(String, String)>,
    /// What may be done with it, as a page's `effectAllowed`: "uninitialized" and "all"
    /// for anything, "copy", "move", "link", "copyMove", "copyLink", "linkMove", "none".
    pub effect_allowed: String,
    /// Where what is dragged is shown in the view (x, y, width, height in the view's
    /// pixels), for a picture of it to drag.
    pub picture: Option<(i32, i32, i32, i32)>,
}

/// One thing that is dragged over a view from elsewhere ([`View::drag_enter`]).
#[derive(Clone, Debug)]
pub enum DragData {
    /// A string of a type ("text/plain", "text/uri-list", "text/html").
    Text { mime: String, data: String },
    /// A file of the user's, from another program: a page under the drop is given the
    /// file, never its path.
    File(std::path::PathBuf),
}

/// A view's part in drags.
#[derive(Default)]
pub(crate) struct Drags {
    /// A drag of a page of the view that kweb plays within the view itself (no
    /// [`set_desktop_drags`]): the pointer's moves are the drag's until the left button
    /// is let go, which drops, or Escape, which gives it up.
    pub in_view: Option<u64>,
    /// The drop of the drag the embedder carries was told to this view, with the
    /// button's release: [`View::drag_end`] has none to tell then.
    pub dropped_here: bool,
    /// Where the pointer was last, in the view's pixels.
    pub pointer: (f32, f32),
}

pub(crate) struct Shared {
    /// The view's number ([`View::id`]).
    pub id: u64,
    /// (kweb) Servo's name for the view, once it is made (for `script::drags`).
    pub webview_id: std::sync::OnceLock<servo::WebViewId>,
    /// (kweb) Drags from and over the view.
    pub drags: Mutex<Drags>,
    /// (kweb) The page has shown a dialog (`Event::Dialog`).
    pub dialog_shown: std::sync::atomic::AtomicBool,
    pub events: Mutex<VecDeque<Event>>,
    pub frame: Mutex<Option<Frame>>,
    pub favicon: Mutex<Option<Frame>>,
    /// The newest picture for the small window.
    pub video_picture: Mutex<Option<VideoPicture>>,
    pub notify: Mutex<Option<Box<dyn Fn() + Send>>>,
    /// The exchange of pictures with the window, when painting shared (`gpu.rs`).
    pub gpu: Mutex<Option<Arc<gpu::Handoff>>>,
    /// The screen and the window the view is in (`View::set_screen`), in device pixels.
    pub screen: Mutex<Option<Screen>>,
    /// (kweb) The address of the page's navigation still waiting for its page, if any:
    /// a Reload then loads it afresh (Servo's reload is of the page shown, and is not
    /// heard while a navigation waits).
    pub navigating: Mutex<Option<String>>,
    /// (kweb) The refresh rate of the screen the view is shown on, in thousandths of a
    /// hertz (`View::set_frame_rate`; 0: not told), for its frame clock (`clock.rs`).
    pub frame_rate: std::sync::atomic::AtomicU32,
    /// `Event::PaintingLost` was told.
    pub painting_lost: std::sync::atomic::AtomicBool,
}

/// (kweb) The screen a view is shown on and the window it is in, in device pixels: what
/// pages read as `screen.width`, `screen.availHeight`, `outerWidth`, `screenX` and the
/// like. Without it they read 0 for all of these, which is what a browser run without a
/// screen reports, and which Amazon's bot check (AWS WAF) and others hold against a
/// visitor.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Screen {
    pub width: i32,
    pub height: i32,
    pub available_width: i32,
    pub available_height: i32,
    /// The window with its frame: where it is (0, 0 where that is not known, as on
    /// Wayland) and how large.
    pub window_x: i32,
    pub window_y: i32,
    pub window_width: i32,
    pub window_height: i32,
    /// Where the view's top left corner is in that window. With the window's place it
    /// is what mouse events have as `screenX` and `screenY`; a view that says nothing
    /// is at the screen's top left, and a click in it looks like one a script made.
    pub view_x: i32,
    pub view_y: i32,
}

impl Shared {
    pub fn new(id: u64) -> Arc<Self> {
        Arc::new(Self {
            id,
            webview_id: std::sync::OnceLock::new(),
            drags: Mutex::new(Drags::default()),
            video_picture: Mutex::new(None),
            dialog_shown: std::sync::atomic::AtomicBool::new(false),
            events: Mutex::new(VecDeque::new()),
            frame: Mutex::new(None),
            favicon: Mutex::new(None),
            notify: Mutex::new(None),
            gpu: Mutex::new(None),
            screen: Mutex::new(None),
            navigating: Mutex::new(None),
            frame_rate: std::sync::atomic::AtomicU32::new(0),
            painting_lost: std::sync::atomic::AtomicBool::new(false),
        })
    }

    pub fn push(&self, event: Event) {
        self.events.lock().unwrap_or_else(|e| e.into_inner()).push_back(event);
        self.notify();
    }

    pub fn notify(&self) {
        if let Some(notify) = self.notify.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            notify()
        }
    }
}

pub(crate) enum Cmd {
    /// Servo has work to do.
    Wake,
    /// (Test hook, KWEB_MEMORY_REPORT=<file>) What malloc holds, to the file.
    MemoryReport(std::path::PathBuf),
    /// (`foreign`: a view of kweb's own that paints an SVG picture's `<foreignObject>`:
    /// `foreign.rs`.)
    NewView {
        id: u64,
        shared: Arc<Shared>,
        width: u32,
        height: u32,
        scale: f32,
        url: String,
        dark: Option<bool>,
        private: bool,
        container: Option<String>,
        foreign: bool,
    },
    View(u64, ViewCmd),
    Clear {
        cookies: bool,
        storage: bool,
        cache: bool,
    },
    ClearSites(Vec<String>),
    SetCookies(Vec<(String, String)>),
    Cookies {
        container: Option<String>,
        reply: Sender<Vec<Cookie>>,
    },
    KeepCookie {
        container: Option<String>,
        cookie: NewCookie,
        reply: Sender<Result<Option<Cookie>, ()>>,
    },
    ForgetCookie {
        container: Option<String>,
        domain: String,
        path: String,
        name: String,
        partition: Option<Option<String>>,
    },
    /// The cookies of these very domains, or of the names `under` them too, in a container
    /// or (`None`) outside them.
    ForgetCookiesOf {
        container: Option<String>,
        domains: Vec<String>,
        under: bool,
    },
    ClearContainer {
        name: String,
        cookies: bool,
        storage: bool,
        cache: bool,
    },
    /// What becomes of a request that was asked about elsewhere ([`Decision::Later`]).
    Decided(u64, Verdict),
    Shutdown(Sender<()>),
}

/// What a finger on a touch screen did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TouchPhase {
    Down,
    Move,
    Up,
    /// The system took the touch away (a gesture of its own, say).
    Cancel,
}

pub(crate) enum ViewCmd {
    Load(String),
    TabInto {
        forward: bool,
    },
    Reload,
    ReloadAnew,
    Stop,
    GoBack,
    GoForward,
    Resize(u32, u32, f32),
    /// The view's top left corner is here on its screen, in device pixels.
    Place(f32, f32),
    /// The modifier keys and mouse buttons held as the next pointer event comes.
    Held(keys::Modifiers, u16),
    MouseMove(f32, f32),
    MouseButton(f32, f32, Button, bool),
    MouseLeft,
    DragEnter {
        x: f32,
        y: f32,
        source: Option<u64>,
        items: Vec<DragData>,
        effect_allowed: String,
        proposed: String,
    },
    DragMove(f32, f32, String),
    DragLeave,
    DragDrop(f32, f32),
    DragEnd(u64, String),
    Wheel {
        x: f32,
        y: f32,
        dx: f64,
        dy: f64,
        lines: bool,
    },
    Touch {
        id: i32,
        phase: TouchPhase,
        x: f32,
        y: f32,
    },
    Key(KeyInput),
    Edit(Edit),
    Focus(bool),
    Visible(bool),
    Zoom(f32),
    Device {
        user_agent: Option<String>,
        touch: bool,
    },
    Dark(bool),
    ForcedDark(bool),
    Evaluate(u64, String),
    ExitFullScreen,
    AnswerMenu(u64, Option<MenuAction>),
    AnswerSelect(u64, Option<Vec<usize>>),
    AnswerFiles(u64, Option<Vec<std::path::PathBuf>>),
    AnswerPick(u64, Option<String>),
    Compose {
        text: String,
        caret: u32,
        target: Option<(u32, u32)>,
    },
    CommitText(String),
    AnswerSignIn(u64, Option<(String, String)>),
    AnswerPermission(u64, bool),
    Located(Result<Whereabouts, String>),
    Mute(bool),
    FinishComposing,
    AnswerDialog {
        id: u64,
        accepted: bool,
        text: String,
        no_more: bool,
    },
    AnswerClipboardRead(u64, bool),
    Print {
        asked: Option<u64>,
        settings: PrintSettings,
        path: PathBuf,
    },
    WatchNetwork(bool),
    Close,
}

/// What the network says of a request ([`Event::Network`]): the request and the head
/// of its answer; the answer's content; or that there was none.
pub use net::kweb_observer::{Answered as NetworkExchange, Observed as NetworkEvent, Times as NetworkTimes};

/// The engine's logger towards its constellation, which learns of panics by it.
pub(crate) static PANIC_LOGGER: std::sync::OnceLock<Box<dyn log::Log + Send + Sync>> = std::sync::OnceLock::new();

/// Whether a private view was opened in this process (`Engine::new_view`): what the
/// engine logs from then on may name its pages, and the embedder's log scrambles
/// addresses (Kite's `crash::scrambling`).
static PRIVATE_VIEW_OPENED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(crate) static DESKTOP_DRAGS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether the embedder carries the drags of pages as drags of the desktop: it starts one
/// at each [`Event::DragStart`], tells the views what is dragged over them
/// ([`View::drag_enter`] and the calls after it, for its own drags and for those of other
/// programs) and says when its drag is over ([`View::drag_end`]). That is how a link is
/// dragged to a tab bar or into another program. Off (as it starts), kweb plays a page's
/// drag within its view: the pointer's moves are the drag's until the left button is let
/// go, and nothing can be dragged out of the view or into it.
pub fn set_desktop_drags(on: bool) {
    DESKTOP_DRAGS.store(on, std::sync::atomic::Ordering::Relaxed);
}

pub fn private_view_opened() -> bool {
    PRIVATE_VIEW_OPENED.load(std::sync::atomic::Ordering::Relaxed)
}

/// Tells the engine that the thread this is called on is panicking: to be called from the
/// program's panic hook, with what the panic said. If the thread is one that runs pages'
/// script, its pages are closed and their views get [`Event::Crashed`]; a page whose
/// thread ended otherwise stands still, takes no input, and nothing says why. For other
/// threads, and before the engine has started, this does nothing.
///
/// (Servo learns of panics through the `log` logger it installs, which a program with a
/// logger of its own does not use.)
///
/// A thread that paints a view: that view gets [`Event::PaintingLost`].
pub fn report_panic(message: &str) {
    if !std::thread::panicking() {
        return;
    }
    if kweb_bridge::role() == kweb_bridge::Role::Page {
        return page_process::panicked(message);
    }
    let name = std::thread::current().name().unwrap_or("").to_owned();
    if let Some((thread, painter)) = name.split_once('#').filter(|(thread, _)| thread.starts_with("WR")) {
        // (Its other threads end over the first one's end: told once.)
        if thread != "WRWorker" {
            downloads::painting_lost(painter, message);
        }
        return;
    }
    if let Some(logger) = PANIC_LOGGER.get() {
        logger.log(&log::Record::builder().level(log::Level::Error).target("kweb::panic").args(format_args!("{message}")).build());
    }
}

/// Whether the engine has ended by a fault of its own. No view does anything any more then,
/// and no new one can be made: the program has to be started again for it.
pub fn ended() -> bool {
    ENDED.load(Ordering::Relaxed)
}
pub(crate) static ENDED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

pub(crate) fn next_id() -> u64 {
    NEXT_ID.fetch_add(1, Ordering::Relaxed)
}

/// What names pages have for the camera and the microphone are made with: 32 random bytes of
/// the profile's, the same each time. Once, before the engine is started.
pub fn set_device_salt(salt: [u8; 32]) {
    page_process::DEVICE_SALT.set(salt);
}

/// How a camera is reached where its device can't be, in a sandbox ([`kweb_capture::CameraDoor`]).
/// Once.
pub fn set_camera_door(door: CameraDoor) {
    kweb_capture::set_camera_door(door);
}
pub use kweb_capture::CameraDoor;

/// Counts an address as visited: links to it are painted as visited links (`:visited`).
/// The engine does this itself for every page it loads; this is for what the browser
/// knows from elsewhere, its history. Can be called at any time, from any thread, also
/// before the engine is started.
///
/// Pages cannot find out which links are visited: only the painting differs.
pub fn add_visited(url: &str) {
    script::add_visited_link(url)
}

/// Forgets every visited address, the engine's own of this session too: for when the
/// browser's history is cleared.
pub fn clear_visited() {
    script::clear_visited_links()
}

/// Something asked of an address of the browser's own ([`Config::schemes`]).
pub struct SchemeRequest<'a> {
    pub url: &'a str,
    pub method: &'a str,
    /// The origin of the document asking (`https://example.org`), or `null` where
    /// there is none to name: a page gone to, a document without an origin.
    pub initiator: &'a str,
    /// What it is for: "document", "script", "image", …
    pub destination: &'a str,
    /// Whether it is a private window's page that asks.
    pub private: bool,
}

/// The answer to a [`SchemeRequest`].
pub struct SchemeAnswer {
    pub mime: String,
    pub body: Vec<u8>,
    /// More headers of the response, as name and value.
    pub headers: Vec<(String, String)>,
}

/// Answers for a scheme of the browser's own. Called on a thread of the engine's.
pub type SchemeHandler = Arc<dyn Fn(&SchemeRequest) -> Option<SchemeAnswer> + Send + Sync>;

/// A script of the browser's, run in the pages it applies to.
///
/// Which pages: the script says so itself in a user script header at its top
/// (`// ==UserScript==`, with `@match`, `@include` and `@exclude` lines); without one it
/// applies to every page.
pub struct UserScript {
    /// Shown where a script's file name would be.
    pub name: String,
    pub source: String,
    /// The world it runs in: 0 is the page's own, any other number a world apart, made
    /// for each document when first used. Scripts of one world share their names with
    /// each other and with nothing else. A world sees the page's document as the page
    /// does; `window` and `self` in it are the page's, `globalThis` is the world's own.
    ///
    /// A world keeps names apart, it is not a wall: a page that sets out to can reach
    /// into one (the document's objects are shared). Don't put into a world what a page
    /// must never get hold of.
    pub world: u32,
    /// Also in the frames of a page.
    pub all_frames: bool,
    pub when: When,
    /// Also in private views' pages (`Engine::new_view`'s `private`).
    pub in_private: bool,
}

/// When in a document's life a [`UserScript`] runs.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum When {
    /// Once the document has its root element, before any script of its own.
    Start,
    /// When the document is read to its end, before `DOMContentLoaded`.
    End,
    /// After `DOMContentLoaded`.
    Idle,
}

/// After how many seconds a video that is paused, has ended or was never played lets go
/// of its player (the decoder and its pictures, some 80 MB for a 1080p video); its
/// picture stays, and it takes a moment to go on when played or sought again. None for
/// never. 15 seconds unless said otherwise; only videos from a file, not those of a media
/// source. Can be called at any time, from any thread.
pub fn set_idle_video_release(after_secs: Option<u64>) {
    #[cfg(feature = "media")]
    page_process::IDLE_RELEASE.set(after_secs.unwrap_or(0));
    #[cfg(not(feature = "media"))]
    let _ = after_secs;
}

/// Keep the frames of animated pictures once decoded (on at the start), within a budget of an
/// eighth of the memory (a gigabyte at most), or decode them anew at each loop (off). See
/// servo-pixels' `stream`.
pub fn set_keep_animation_frames(keep: bool) {
    page_process::KEEP_FRAMES.set(keep);
}

/// Whether video is decoded on the graphics card where it can be (VA-API, through
/// GStreamer's `va` decoders); off: on the processor, as Servo has it. On at the start.
/// Holds for videos started from then on; can be called at any time, from any thread.
pub fn set_hardware_video_decoding(on: bool) {
    #[cfg(feature = "media")]
    page_process::HARDWARE_VIDEO.set(on);
    #[cfg(not(feature = "media"))]
    let _ = on;
}

/// Whether video protected by Widevine plays, with a CDM that Chromium, Chrome or Firefox
/// downloaded or that is in the embedder's folder (`kweb_eme::widevine`). On at the start.
/// Holds for `requestMediaKeySystemAccess` from then on.
pub fn set_widevine(allowed: bool) {
    page_process::WIDEVINE.set(allowed);
}

/// Where the embedder keeps the Widevine CDMs it downloaded (`<folder>/<version>/
/// libwidevinecdm.so`). To be called again when one was put there or taken away; pages
/// loaded from then on have it.
pub fn set_widevine_folder(folder: std::path::PathBuf) {
    page_process::WIDEVINE_FOLDER.set(folder);
}

/// The Widevine CDM that is used, wherever it is from.
pub fn widevine_library() -> Option<std::path::PathBuf> {
    kweb_eme::widevine::library()
}

/// The most frames a second a view has, whatever its screen's rate (None, as at the
/// start: its screen's); see `View::set_frame_rate`. Fewer save the processor's work on
/// pages that move, at the cost of smoothness. Can be called at any time, from any
/// thread.
pub fn set_frame_rate_cap(hz: Option<f64>) {
    clock::set_cap(hz);
}

/// After how many seconds a view lets go of the pages it keeps for Back and Forward that
/// belong to another site than the one it shows (`Config::back_forward_pages` keeps them
/// whatever their site, each with all its memory): their places in the history stay and
/// going to one loads it again. Counted from the view's last change of page, so that
/// going back at once is still instant. None (as at the start): they stay. Can be called
/// at any time, from any thread; holds from the next change of page.
pub fn set_left_site_release(after_secs: Option<u64>) {
    servo::set_left_site_grace(after_secs.map(std::time::Duration::from_secs));
}

/// Whether pages can connect to another browser directly (WebRTC: calls, files sent from one
/// to the other), and whether the other side then gets a name in place of this computer's
/// address in its own network. Such connections go past a proxy, as in other browsers. Off
/// unless said otherwise. Can be called at any time, from any thread; holds for pages loaded,
/// and connections made, from then on.
pub fn set_web_rtc(on: bool, hides_addresses: bool) {
    script::rtc::set_on(on);
    script::rtc::set_hides_addresses(hides_addresses);
}

/// Whether pages can have speech turned into text (`SpeechRecognition`), which kweb does on
/// this computer. The models for it are the program's to look after ([`dictation::Models`]);
/// without any there is no language for it. On unless said otherwise, but never on a computer
/// that can't ([`dictation::supported`]). Can be called at any time, from any thread: pages
/// loaded from then on have it or not, and nobody is listened to any more once it is off.
pub fn set_speech_recognition(on: bool) {
    let on = on && kweb_dictation::supported().is_ok();
    script::dictation::set_on(on);
    kweb_dictation::kite::set_on(on);
}

/// Speech to text for pages, on this computer: what the program that has kweb in it has to do
/// with it.
pub mod dictation {
    pub use kweb_dictation::kite::{answer, set_models, Choice, Models};
    pub use kweb_dictation::{supported, Installed, Unsupported};
}

/// Whether a page that asks to be cross-origin isolated is (by sending
/// `Cross-Origin-Opener-Policy: same-origin` with `Cross-Origin-Embedder-Policy:
/// require-corp`): such a page reads `crossOriginIsolated` as true, has the
/// `SharedArrayBuffer` constructor, and its clocks go in steps of 20 µs where they are
/// whole milliseconds otherwise, as in Firefox. Every browser grants this, and bot checks
/// ask for it to see whether they have met one. What kweb does not do is hold the page
/// to what the headers promise in return: it embeds what it likes, and with a finer
/// clock and shared memory it can time what is in its own process. That is its site's
/// alone, unless `Config` has all pages in one. On unless said otherwise. Can be called at any time, from any thread; holds for
/// pages loaded from then on.
pub fn set_cross_origin_isolation(on: bool) {
    net_traits::site_rules::set_cross_origin_isolation(on);
}

/// Whether a scroll that a page asks to be smooth is smooth (`scroll-behavior: smooth`,
/// `scrollTo({behavior: "smooth"})`, a link to a place in such a page), or a jump like
/// every other. On unless said otherwise. Can be called at any time, from any thread.
pub fn set_smooth_scrolling(on: bool) {
    page_process::SMOOTH_SCROLLING.set(on)
}

/// The languages pages are asked for, most wanted first, and the `Accept-Language` header
/// saying them (`navigator.languages` follows); None: the system's one language. Can be
/// called at any time.
pub fn set_languages(languages: Option<(Vec<String>, String)>) {
    net_traits::site_rules::set_languages(languages);
}

/// How kweb looks up names: `None` (as it starts), by the system; else by DNS over HTTPS
/// at `server` (`https://…`, an RFC 8484 template too), `secure` with no other way, else
/// with the system's when the server fails or knows no such name. `localhost` stays the
/// computer's, `.local` names the system's. Can be called at any time, for connections made
/// from then on (not through a proxy, which looks names up itself).
pub fn set_dns_over_https(server: Option<String>, secure: bool) {
    let mode = if secure { net_traits::site_rules::DnsOverHttps::Secure } else { net_traits::site_rules::DnsOverHttps::Auto };
    net_traits::site_rules::set_dns_over_https(server.filter(|s| !s.is_empty()).map(|server| (mode, server)));
}

/// The sites whose pages get fingerprint protection, each host with the seed of the changes
/// to its readings (canvas and WebGL pictures, sound read back, a generic graphics card,
/// processor count and screen area): keep a seed for a site through a session, so that a page
/// reading twice sees the same. The host must be the document's own (`www.` included). Can be
/// called at any time.
pub fn set_fingerprint_sites(sites: std::collections::HashMap<String, u32>) {
    net_traits::site_rules::set_fingerprint_sites(sites);
}

/// Whether pages may keep data in `localStorage` (on as it starts): off, it is `null` for
/// them, as in Firefox with storage turned off. Can be called at any time: documents that
/// have not yet asked for it follow it.
pub fn set_local_storage(enabled: bool) {
    net_traits::site_rules::set_local_storage(enabled);
}

/// Whether pages have service workers (they do, as it starts): scripts that answer for a site's
/// pages, without a network too. Can be called at any time: pages loaded from then on follow
/// it, and workers that run end.
pub fn set_service_workers(enabled: bool) {
    net_traits::service_workers::set_on(enabled);
}

/// Whether pages have WebGPU ([`Config::webgpu`]). Can be called at any time: pages loaded from
/// then on follow it.
pub fn set_webgpu(on: bool) {
    let mut preferences = servo_config::prefs::get().clone();
    preferences.dom_webgpu_enabled = on && page_process::are_elsewhere();
    servo_config::prefs::set(preferences);
}

/// A site's service worker, as it is registered.
#[derive(Clone, Debug, PartialEq)]
pub struct ServiceWorker {
    pub id: u64,
    /// The pages it answers for: those whose address begins so.
    pub scope: String,
    pub host: String,
    /// What its scripts and those of its origin's others take on disk.
    pub size: u64,
}

/// The profile's service workers (not private windows', nor containers'): the engine's, if it
/// runs; else those kept in its folder.
pub fn service_workers(profile: Option<&std::path::Path>) -> Vec<ServiceWorker> {
    use net_traits::service_workers::keeper;
    let all = match profile {
        Some(root) => keeper::kept_in(root),
        None => keeper::all(),
    };
    let own = all.into_iter().filter(|(about, _)| !about.private && about.container.is_empty());
    own.map(|(about, size)| ServiceWorker { id: about.id, host: about.scope.host_str().unwrap_or("").to_owned(), scope: about.scope.as_str().to_owned(), size })
        .collect()
}

/// Forgets one of them.
pub fn forget_service_worker(profile: Option<&std::path::Path>, id: u64) {
    use net_traits::service_workers::keeper;
    match profile {
        Some(root) => keeper::forget_in(root, id),
        None => keeper::forget(id),
    }
}

/// Whether pages' own scripts run (on as it starts). Can be called at any time: pages
/// loaded from then on follow it.
pub fn set_scripts_enabled(enabled: bool) {
    net_traits::site_rules::set_scripts_enabled(enabled);
}

/// Connections to these names go to the servers of other names instead, under the name
/// asked for: each `(name, instead)`, a name may end in `*`. For search engines' own
/// addresses for safe search. Can be called at any time, for connections made from then on.
/// (Not through a proxy, which looks names up itself.)
pub fn set_connect_names(names: Vec<(String, String)>) {
    net_traits::site_rules::set_connect_names(names);
}

/// Whether requests send the `Referer` header, saying the page they come from (on as it
/// starts). Can be called at any time.
pub fn set_send_referer(send: bool) {
    net_traits::site_rules::set_send_referer(send);
}

/// Whether a site whose window a page opened, and in which the user then clicked or typed, has its
/// cookies in that page for the next 30 days, although `Config::cookie_filter` refuses third
/// parties'. On by default.
pub fn set_window_cookies(on: bool) {
    net_traits::window_access::set_on(on);
}

/// Whether sites can subscribe to push messages, for the pages opened from now on: without
/// it they find no `PushManager` and the like. (Off as it starts.)
pub fn set_push(on: bool) {
    script::push::set_available(on);
}

/// The key the cookie jars and HTTP-auth caches are sealed with on disk, and whether
/// to seal them (servo-net `sealed.rs`). Before the engine starts.
pub fn set_storage_key(key: Option<[u8; 32]>, seal: bool) {
    net::sealed::set(key, seal);
}

/// The user's Do Not Track and Global Privacy Control: `navigator.doNotTrack` ("1" or
/// "unspecified") and `navigator.globalPrivacyControl`, and the `DNT: 1` and `Sec-GPC: 1`
/// headers on every request, as Firefox has them. Both off unless said otherwise. Can be
/// called at any time, from any thread. (Built in, not a page script: a script's getter
/// on `navigator` is told from a native one, which bot checks look for.)
pub fn set_privacy_signals(do_not_track: bool, global_privacy_control: bool) {
    page_process::PRIVACY_SIGNALS.set((do_not_track, global_privacy_control));
    net::http_loader::set_privacy_headers(do_not_track, global_privacy_control);
}

/// Servo's own user agent ("… Servo/0.9.0 Firefox/…"), which kweb sends when the
/// embedder names none.
pub fn servo_user_agent() -> String {
    servo::Preferences::default().user_agent
}

/// Sets the scripts run in pages, in place of those set before. Documents loaded from
/// now on get them; open ones keep what they have. Can be called at any time, from any
/// thread, also before the engine is started.
pub fn set_user_scripts(scripts: Vec<UserScript>) {
    script::set_world_scripts(world_scripts(scripts));
}

/// A document that starts, as [`set_site_scripts`] is asked about it.
pub struct StartingDocument<'a> {
    /// Its address (http, https, file or kite).
    pub url: &'a str,
    /// The host of the page its view shows: its own, unless it is a frame's.
    pub top_host: &'a str,
    /// Whether the view is a private one.
    pub private: bool,
}

/// Scripts made ready to be run, to be kept and given again ([`set_site_scripts`]).
#[derive(Clone)]
pub struct ScriptSet(Arc<Vec<script::WorldScript>>);

impl ScriptSet {
    pub fn new(scripts: Vec<UserScript>) -> Self {
        Self(Arc::new(world_scripts(scripts)))
    }
}

/// Who is asked for more scripts as each document starts, frames' documents among them
/// (those with `all_frames`), after the ones of [`set_user_scripts`]: for scripts that
/// depend on the site, of which there are too many to set beforehand, and which must be
/// there before the document's own. Only scripts that run at [`When::Start`] are. Called on
/// a thread of the engine's that waits for the answer. Can be set at any time.
pub fn set_site_scripts(scripts: impl Fn(&StartingDocument) -> Option<ScriptSet> + Send + Sync + 'static) {
    script::set_site_scripts(Some(Arc::new(move |url, top_host, private| scripts(&StartingDocument { url, top_host, private }).map(|set| set.0))));
}

/// Who is asked, as each page starts (not a frame's document), whether the page's own scripts
/// wait: until [`View::go_on`], or for a second and a half if that never comes. Its argument says
/// whether the view is a private one. For what the embedder does in a page before these run, and
/// only learns of as the page comes: the page says so itself, as a message of Kite's world
/// ([`Event::Message`], world 1) with the level "kite-start", sent for every page with a web
/// address or a file's. Its text is "waits" or empty; "again" for a page that was kept and is
/// shown once more, of which no load is told. Called on a thread of the engine's that waits for
/// the answer. Can be set at any time.
pub fn set_pages_wait(wait: impl Fn(bool) -> bool + Send + Sync + 'static) {
    script::set_pages_wait(Some(Arc::new(wait)));
}

fn world_scripts(scripts: Vec<UserScript>) -> Vec<script::WorldScript> {
    scripts
        .into_iter()
        .map(|s| {
            let applies = userscripts::Applies::of(&s.source);
            script::WorldScript {
                name: s.name,
                source: s.source,
                world: s.world,
                all_frames: s.all_frames,
                when: match s.when {
                    When::Start => 0,
                    When::End => 1,
                    When::Idle => 2,
                },
                // (Never in a view painting a picture's `<foreignObject>`.)
                applies: Arc::new(move |address| !foreign::is_ours(address) && applies.to(address)),
                in_private: s.in_private,
            }
        })
        .collect()
}

/// A cookie of the jar, as [`Engine::cookies`] tells it: `domain` with a leading dot
/// unless the cookie is its host's only, `expires` in seconds since the epoch (0 for a
/// cookie of the session), `same_site` as the WebExtension API names it.
pub type Cookie = net_traits::CookieListing;

/// A cookie to set, for [`Engine::keep_cookie`].
#[derive(Clone, Debug)]
pub struct NewCookie {
    /// The address it is set from, which says what it may be.
    pub url: String,
    /// As a server's `Set-Cookie` has it.
    pub line: String,
    /// For one that says `Partitioned`: whose it is ([`partition_of`]).
    pub partition: Option<String>,
}

impl NewCookie {
    pub(crate) fn parsed(&self) -> Option<(url::Url, cookie::Cookie<'static>)> {
        let mut cookie = cookie::Cookie::parse(self.line.clone()).ok()?;
        // (Said, or it is written with `Secure` on its way if it says `Partitioned` or
        // `SameSite=None`.)
        if cookie.secure().is_none() {
            cookie.set_secure(false);
        }
        Some((url::Url::parse(&self.url).ok()?, cookie))
    }
}

/// The cookie as its address may set it, or None if it may not: what [`Engine::keep_cookie`]
/// keeps. (It may be one that has ended already.)
pub fn cookie_set_by(new: &NewCookie) -> Option<Cookie> {
    let (url, parsed) = new.parsed()?;
    let partitioned = parsed.partitioned() == Some(true);
    if !net::cookie::ServoCookie::may_be_of_no_site(&parsed) || (partitioned && parsed.secure() != Some(true)) {
        return None;
    }
    let cookie = net::cookie::ServoCookie::new_wrapped(parsed, &url.into(), net_traits::CookieSource::HTTP)?;
    Some(Cookie { partition: new.partition.clone(), ..net::cookie_storage::listed(&cookie) })
}

/// The name a cookie's `partition` has for the pages of this address at the top.
pub fn partition_of(page: &str) -> Option<String> {
    let url = url::Url::parse(page).ok()?;
    net_traits::CookiePlace::at_the_top(&url.into(), net_traits::CookieSource::HTTP).partition
}

/// What came or went in a cookie jar, for [`set_cookie_watch`].
pub use net_traits::cookie_watch::CookieNews;

/// Who hears of every cookie that comes or goes, those of private pages apart. It is called
/// with the jar locked, and may only pass the news on.
pub fn set_cookie_watch(watch: Box<dyn Fn(CookieNews) + Send + Sync>) {
    net_traits::cookie_watch::set(watch);
}

/// (kweb) A view of the engine's own painting an SVG picture's `<foreignObject>` (`foreign.rs`):
/// not focused, nothing loaded but its document and `data:`, no user scripts.
pub(crate) fn open_foreign_view(tx: &Sender<Cmd>, width: u32, height: u32, scale: f32, url: &str) -> View {
    let id = next_id();
    let shared = Shared::new(id);
    let _ = tx.send(Cmd::NewView {
        id,
        shared: shared.clone(),
        width: width.max(1),
        height: height.max(1),
        scale,
        url: url.to_owned(),
        dark: None,
        private: false,
        container: None,
        foreign: true,
    });
    View { id, shared, tx: tx.clone() }
}

/// The engine. Cloning gives another handle to the same engine.
#[derive(Clone)]
pub struct Engine {
    tx: Sender<Cmd>,
}

impl Engine {
    /// Starts the engine on its own thread. Only one may run in a process.
    pub fn start(config: Config) -> Engine {
        script::rich_clipboard::set_desktop(config.clipboard.clone().map(|c| Arc::new(RichClipboard(c)) as Arc<dyn script::rich_clipboard::DesktopClipboard>));
        let tx = engine::spawn(config);
        // SVG pictures' `<foreignObject>`s are painted in views of the engine's own.
        page_process::set_foreign_painter(foreign::painter(tx.clone()));
        engine::start_net_log();
        Engine { tx }
    }

    /// Opens a view of `width` × `height` device pixels showing `url`. `scale` is how many
    /// device pixels make one of the page's; `dark` what `prefers-color-scheme` says.
    /// `private`: its pages, and those it opens, keep cookies, storage and the cache apart
    /// and in memory only (Servo's private set), all of which goes when the last private
    /// view closes; only scripts `in_private` run in them. `container`: its pages, and those
    /// it opens, have that container's own cookies, storage and cache, kept in the
    /// profile's `containers/<name>` folder (not with `private`).
    pub fn new_view(&self, width: u32, height: u32, scale: f32, url: &str, dark: Option<bool>, private: bool, container: Option<&str>) -> View {
        if private {
            PRIVATE_VIEW_OPENED.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        let id = next_id();
        let shared = Shared::new(id);
        let _ = self.tx.send(Cmd::NewView {
            id,
            shared: shared.clone(),
            width: width.max(1),
            height: height.max(1),
            scale,
            url: url.to_owned(),
            dark,
            private,
            container: container.filter(|_| !private).map(str::to_owned),
            foreign: false,
        });
        View { id, shared, tx: self.tx.clone() }
    }

    /// Forgets the cookies of all sites, what else they stored, and/or the cache (the first
    /// two are Firefox's "Cookies and site data").
    pub fn clear(&self, cookies: bool, storage: bool, cache: bool) {
        let _ = self.tx.send(Cmd::Clear { cookies, storage, cache });
    }

    /// Forgets the cookies and storage of the sites of these hosts (a site being what
    /// Servo keeps them by: `example.com` for `www.example.com`), and of names under them.
    pub fn clear_sites(&self, hosts: Vec<String>) {
        let _ = self.tx.send(Cmd::ClearSites(hosts));
    }

    /// Puts cookies into the jar (of what isn't private or a container's): each a
    /// `Set-Cookie` line and the address it is set from. Taken as from HTTP, so
    /// `HttpOnly` ones are kept; one the address may not set is dropped.
    pub fn set_cookies(&self, cookies: Vec<(String, String)>) {
        let _ = self.tx.send(Cmd::SetCookies(cookies));
    }

    /// Every cookie of a container's jar, or of the one outside them (`None`; never a private
    /// window's). Empty if the engine doesn't answer within three seconds.
    pub fn cookies(&self, container: Option<&str>) -> Vec<Cookie> {
        let (reply, rx) = std::sync::mpsc::channel();
        if self.tx.send(Cmd::Cookies { container: container.map(str::to_owned), reply }).is_err() {
            return Vec::new();
        }
        rx.recv_timeout(std::time::Duration::from_secs(3)).unwrap_or_default()
    }

    /// Sets a cookie, in a container or outside them, taken as from HTTP. What the jar has of
    /// it then: None if it is one that ends at once, Err if its address may not set it.
    pub fn keep_cookie(&self, container: Option<&str>, cookie: NewCookie) -> Result<Option<Cookie>, ()> {
        let (reply, rx) = std::sync::mpsc::channel();
        self.tx.send(Cmd::KeepCookie { container: container.map(str::to_owned), cookie, reply }).map_err(|_| ())?;
        rx.recv_timeout(std::time::Duration::from_secs(3)).unwrap_or(Err(()))
    }

    /// Forgets one cookie, as [`Cookie`] names it: its domain (a leading dot unless it is its
    /// host's only), path and name; the one of this `partition`, or, None, in all of them. In a
    /// container, or outside them.
    pub fn forget_cookie(&self, container: Option<&str>, domain: &str, path: &str, name: &str, partition: Option<Option<String>>) {
        let _ = self.tx.send(Cmd::ForgetCookie {
            container: container.map(str::to_owned),
            domain: domain.to_owned(),
            path: path.to_owned(),
            name: name.to_owned(),
            partition,
        });
    }

    /// What `cookies` gives, for an engine that isn't running: the jar kept in
    /// `profile_dir` (the folder `Config::profile_dir` names), unsealed with the key
    /// [`set_storage_key`] gave.
    pub fn stored_cookies(profile_dir: &std::path::Path) -> Vec<Cookie> {
        let mut jar = net::cookie_storage::CookieStorage::new(150);
        net::sealed::read_json(&mut jar, profile_dir, "cookie_jar.json", net::cookie_storage::CookieStorage::take_in);
        // (Those of the session ended with it: the engine drops them as it starts, from
        // jars written before it left them out.)
        jar.clear_session_cookies();
        jar.listing()
    }

    /// What `forget_cookie` does, for an engine that isn't running: in the jar kept in
    /// `profile_dir`. Not while an engine using that folder runs: it writes its own jar
    /// as it ends.
    pub fn forget_stored_cookie(profile_dir: &std::path::Path, domain: &str, path: &str, name: &str, partition: Option<Option<&str>>) {
        let mut jar = net::cookie_storage::CookieStorage::new(150);
        net::sealed::read_json(&mut jar, profile_dir, "cookie_jar.json", net::cookie_storage::CookieStorage::take_in);
        if jar.forget(domain, path, name, partition) {
            net::sealed::write_json(&jar, profile_dir, "cookie_jar.json");
        }
    }

    /// Forgets the cookies of these domains (a leading dot or not; of names under them
    /// only with `under`), and nothing else of the sites: of a container's jar, or of the
    /// profile's own (`None`).
    pub fn forget_cookies_of(&self, container: Option<&str>, domains: Vec<String>, under: bool) {
        let _ = self.tx.send(Cmd::ForgetCookiesOf { container: container.map(str::to_owned), domains, under });
    }

    /// What `forget_cookies_of` does, for a jar no engine is using, kept in `dir` (the
    /// profile's folder, or a container's: `container_dir`).
    pub fn forget_stored_cookies_of(dir: &std::path::Path, domains: &[String], under: bool) {
        let mut jar = net::cookie_storage::CookieStorage::new(150);
        net::sealed::read_json(&mut jar, dir, "cookie_jar.json", net::cookie_storage::CookieStorage::take_in);
        let of_them: Vec<Cookie> = jar.listing().into_iter().filter(|c| is_of(domains, under, c.domain.trim_start_matches('.'))).collect();
        if of_them.is_empty() {
            return;
        }
        for c in of_them {
            jar.forget(&c.domain, &c.path, &c.name, None);
        }
        net::sealed::write_json(&jar, dir, "cookie_jar.json");
    }

    /// What `clear` does, for a container's own set (`new_view`'s `container`): through
    /// the engine if one of its views was opened, else in its files.
    pub fn clear_container(&self, name: &str, cookies: bool, storage: bool, cache: bool) {
        let _ = self.tx.send(Cmd::ClearContainer { name: name.to_owned(), cookies, storage, cache });
    }

    /// Where a container's set keeps what it holds, in `profile_dir` (as Servo names it).
    pub fn container_dir(profile_dir: &std::path::Path, name: &str) -> std::path::PathBuf {
        let name: String = name.chars().map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
        profile_dir.join("containers").join(name)
    }

    /// What `clear` does, for an engine that isn't running: the files it keeps them in,
    /// in `profile_dir` (the folder `Config::profile_dir` names).
    pub fn clear_stored(profile_dir: &std::path::Path, cookies: bool, storage: bool, cache: bool) {
        const COOKIES: &[&str] = &["cookie_jar.json", "cookie_jar.json.sealed"];
        // (The Cache API's, "caches", are site data, as in Firefox.)
        const STORAGE: &[&str] = &[net_traits::window_access::FILE, "localstorage.json", "webstorage", "clientstorage", "opfs", "caches", "serviceworkers"];
        const CACHE: &[&str] = &["cachestorage", "http-cache.sqlite3", "http-cache.sqlite3-wal", "http-cache.sqlite3-shm"];
        let files = [(cookies, COOKIES), (storage, STORAGE), (cache, CACHE)].into_iter().filter(|(wanted, _)| *wanted).flat_map(|(_, files)| files);
        for name in files {
            let path = profile_dir.join(name);
            let _ = if path.is_dir() { std::fs::remove_dir_all(&path) } else { std::fs::remove_file(&path) };
        }
    }

    /// Stops the engine and waits until it has wound down (a few seconds at most).
    /// Views that are still open stop answering. `false` if it had not wound down by
    /// then: its threads still run, and the process must not end with `exit()`, whose
    /// destructors would take away what those threads use (the JavaScript engine aborts
    /// when a lock its helper threads wait on is destroyed). End it with `_exit()`.
    pub fn shutdown(&self) -> bool {
        let (done, wait) = std::sync::mpsc::channel();
        // (If that fails its thread is gone already.)
        let ended = self.tx.send(Cmd::Shutdown(done)).is_err() || wait.recv_timeout(std::time::Duration::from_secs(5)).is_ok();
        kweb_dictation::kite::end_all();
        page_sandbox::clear();
        ended
    }
}

/// One page view: a tab. Dropping it closes the page.
pub struct View {
    id: u64,
    shared: Arc<Shared>,
    tx: Sender<Cmd>,
}

impl View {
    /// The number requests name this view by ([`Request::view`]).
    pub fn id(&self) -> u64 {
        self.id
    }

    fn send(&self, cmd: ViewCmd) {
        let _ = self.tx.send(Cmd::View(self.id, cmd));
    }

    /// The function called whenever there are events to take. It runs on whichever thread
    /// has one to tell (the engine's mostly; this one, if there are some already) and must
    /// not block; once this returns, an earlier function is not called again.
    pub fn set_notify(&self, notify: Option<Box<dyn Fn() + Send>>) {
        let pending = {
            let mut slot = self.shared.notify.lock().unwrap_or_else(|e| e.into_inner());
            *slot = notify;
            slot.is_some() && !self.shared.events.lock().unwrap_or_else(|e| e.into_inner()).is_empty()
        };
        if pending {
            self.shared.notify()
        }
    }

    /// What happened since the last call, oldest first.
    pub fn take_events(&self) -> Vec<Event> {
        self.shared.events.lock().unwrap_or_else(|e| e.into_inner()).drain(..).collect()
    }

    /// The newest picture, if there is one that was not taken yet.
    pub fn take_frame(&self) -> Option<Frame> {
        self.shared.frame.lock().unwrap_or_else(|e| e.into_inner()).take()
    }

    /// Whether this view's pictures are images on the graphics card for the window to draw
    /// ([`Painting::GpuShared`]), taken with [`View::take_gpu_frame`].
    pub fn paints_shared(&self) -> bool {
        self.shared.gpu.lock().unwrap_or_else(|e| e.into_inner()).is_some()
    }

    /// (On the window's render thread, its OpenGL context current) The newest picture,
    /// after [`Event::Frame`], when painting shared: an `EGLImage` for a texture of that
    /// context (`glEGLImageTargetTexture2DOES`), good until the next is taken. What the
    /// context draws from now on waits for it to be done; the picture drawn until now is
    /// drawn into again once what was drawn so far is done. Its rows go up, as GL's do.
    pub fn take_gpu_frame(&self) -> Option<SharedFrame> {
        let handoff = self.shared.gpu.lock().unwrap_or_else(|e| e.into_inner()).clone()?;
        handoff.take()
    }

    /// The page's icon, after [`Event::Favicon`].
    pub fn take_favicon(&self) -> Option<Frame> {
        self.shared.favicon.lock().unwrap_or_else(|e| e.into_inner()).take()
    }

    pub fn load(&self, url: &str) {
        self.send(ViewCmd::Load(url.to_owned()))
    }
    pub fn reload(&self) {
        self.send(ViewCmd::Reload)
    }
    /// The same past the caches, and past the service worker that answers for the page.
    pub fn reload_anew(&self) {
        self.send(ViewCmd::ReloadAnew)
    }
    /// The browser's Stop: what is still loading is stopped (a navigation still waiting
    /// for its page is called off, the page shown stops loading), and a script that has
    /// kept the page busy for a while is ended.
    pub fn stop(&self) {
        self.send(ViewCmd::Stop)
    }
    pub fn go_back(&self) {
        self.send(ViewCmd::GoBack)
    }
    pub fn go_forward(&self) {
        self.send(ViewCmd::GoForward)
    }
    /// The view's size in device pixels, and how many of them make one of the page's.
    pub fn resize(&self, width: u32, height: u32, scale: f32) {
        self.send(ViewCmd::Resize(width.max(1), height.max(1), scale))
    }
    /// The refresh rate of the screen the view is shown on: its animations, the scrolls
    /// the renderer does and `requestAnimationFrame` go at that rate (within
    /// [`set_frame_rate_cap`]); 60 a second until this is called.
    pub fn set_frame_rate(&self, hz: f64) {
        self.shared.frame_rate.store(clock::millihertz(hz), std::sync::atomic::Ordering::Relaxed);
    }

    /// The screen the view is shown on and the window it is in (see [`Screen`]).
    pub fn set_screen(&self, screen: Screen) {
        *self.shared.screen.lock().unwrap_or_else(|e| e.into_inner()) = Some(screen);
        self.send(ViewCmd::Place((screen.window_x + screen.view_x) as f32, (screen.window_y + screen.view_y) as f32))
    }
    /// The modifier keys and the buttons of the mouse (as `MouseEvent.buttons`: 1 left, 2 right,
    /// 4 middle, 8 back, 16 forward) that are held just before the next pointer event, whichever
    /// view it is for. For all views at once: to be told whenever it is not what the last key
    /// or button said, since a view hears nothing of those that went elsewhere.
    pub fn held(&self, modifiers: keys::Modifiers, buttons: u16) {
        self.send(ViewCmd::Held(modifiers, buttons))
    }
    /// Pointer positions are in device pixels from the view's top left corner.
    pub fn mouse_move(&self, x: f32, y: f32) {
        self.send(ViewCmd::MouseMove(x, y))
    }
    pub fn mouse_button(&self, x: f32, y: f32, button: Button, down: bool) {
        self.send(ViewCmd::MouseButton(x, y, button, down))
    }
    /// The pointer left the view.
    pub fn mouse_left(&self) {
        self.send(ViewCmd::MouseLeft)
    }
    /// Something is dragged over the view now, at this place (as browsers have it: a drag
    /// is the desktop's, and the embedder tells the view of it). `source`: the drag of a
    /// page of this process ([`DragStart::id`]), whose data is then what that page set,
    /// and `items` is not looked at. `effect_allowed`: what the source lets be done, as a
    /// page's `effectAllowed` ("copy", "copyMove", "all", …). `proposed`: what the keys
    /// held ask for ("copy", "move", "link"), or "". The page under the pointer gets
    /// `dragenter` and `dragover`.
    pub fn drag_enter(&self, x: f32, y: f32, source: Option<u64>, items: Vec<DragData>, effect_allowed: &str, proposed: &str) {
        self.send(ViewCmd::DragEnter { x, y, source, items, effect_allowed: effect_allowed.to_owned(), proposed: proposed.to_owned() })
    }
    /// The drag over the view moved (or the keys held changed). What a drop there would
    /// do, as [`View::drag_answer`]: the page under the pointer is waited for, `wait` at
    /// most (it answers within a frame; the desktop wants its answer with the move, and
    /// when the pointer comes to rest no later move brings a better one).
    pub fn drag_move(&self, x: f32, y: f32, proposed: &str, wait: std::time::Duration) -> &'static str {
        let Some(id) = self.shared.webview_id.get() else { return "none" };
        let answers = script::drags::drag_answers(*id);
        self.send(ViewCmd::DragMove(x, y, proposed.to_owned()));
        script::drags::drag_answer_after(*id, answers, wait)
    }
    /// What a drop would do where the pointer was when the page last answered: "none"
    /// (the page takes no drop there), "copy", "link" or "move".
    pub fn drag_answer(&self) -> &'static str {
        self.shared.webview_id.get().map_or("none", |id| script::drags::drag_answer(*id))
    }
    /// The drag left the view, or ended elsewhere.
    pub fn drag_leave(&self) {
        self.send(ViewCmd::DragLeave)
    }
    /// What was dragged over the view was let go at this place. The page under it gets
    /// `drop` if it asked for one; text goes into a text field; addresses no page took
    /// come back as [`Event::DropOpen`].
    pub fn drag_drop(&self, x: f32, y: f32) {
        self.send(ViewCmd::DragDrop(x, y))
    }
    /// The drag of a page of this view that the embedder carried ([`Event::DragStart`])
    /// is over, and `operation` was done with it as far as the desktop says ("none" when
    /// it was dropped on nothing or given up, else "copy", "move" or "link"). The page
    /// gets its `dragend`, and the mouse back.
    pub fn drag_end(&self, id: u64, operation: &str) {
        self.send(ViewCmd::DragEnd(id, operation.to_owned()))
    }
    /// A turn of the wheel at a place: in pixels, or in lines if `lines`. Positive `dy`
    /// moves the page down (shows what is above).
    pub fn wheel(&self, x: f32, y: f32, dx: f64, dy: f64, lines: bool) {
        self.send(ViewCmd::Wheel { x, y, dx, dy, lines })
    }
    /// A finger on a touch screen: `id` tells the fingers apart while they are down.
    /// The engine pans and zooms the page with them as the page's `touch-action` lets
    /// it, and a tap is a click.
    pub fn touch(&self, id: i32, phase: TouchPhase, x: f32, y: f32) {
        self.send(ViewCmd::Touch { id, phase, x, y })
    }
    pub fn key(&self, input: KeyInput) {
        self.send(ViewCmd::Key(input))
    }
    pub fn edit(&self, edit: Edit) {
        self.send(ViewCmd::Edit(edit))
    }
    /// Whether the view has the keyboard.
    pub fn set_focused(&self, focused: bool) {
        self.send(ViewCmd::Focus(focused))
    }
    /// A view that is not visible is not painted.
    pub fn set_visible(&self, visible: bool) {
        self.send(ViewCmd::Visible(visible))
    }
    /// 1.0 is the page's own size.
    pub fn set_zoom(&self, zoom: f32) {
        self.send(ViewCmd::Zoom(zoom))
    }
    /// A device for the view to stand in for (developer tools' device sizes): its user
    /// agent in place of any other (None: the view's own), and a touch screen in place
    /// of a mouse (`navigator.maxTouchPoints`, the `pointer` and `hover` media
    /// features). The next page the view loads takes it up: reload for the one shown.
    pub fn set_device(&self, user_agent: Option<String>, touch: bool) {
        self.send(ViewCmd::Device { user_agent, touch })
    }
    /// What the page is told the user prefers: a dark or a light look.
    pub fn set_dark(&self, dark: bool) {
        self.send(ViewCmd::Dark(dark))
    }
    /// Forced dark mode for the view's pages (as Chromium's "force dark"): light backgrounds
    /// and dark text painted the other way round, pictures as they are. Pages are painted anew.
    pub fn set_forced_dark(&self, on: bool) {
        self.send(ViewCmd::ForcedDark(on))
    }
    /// The focus comes into the page with Tab from what is around it: to the first thing that
    /// can have it, or not `forward` to the last.
    pub fn tab_into(&self, forward: bool) {
        self.send(ViewCmd::TabInto { forward })
    }
    /// Whether the network's doings for this view are told ([`Event::Network`]): for
    /// each request that goes out over the network, the headers sent, the answer's
    /// status and headers, its content (the first 4 MiB) and when each step was. For
    /// developer tools, while they are open: the content of every answer is copied
    /// for it. An answer from the HTTP cache is not told of, nor what is not asked of
    /// the network (`data:`, `blob:`).
    pub fn watch_network(&self, watch: bool) {
        self.send(ViewCmd::WatchNetwork(watch))
    }
    /// Runs a script in the page. The answer comes as [`Event::Evaluated`] with the
    /// returned id.
    pub fn evaluate(&self, script: &str) -> u64 {
        let id = next_id();
        self.send(ViewCmd::Evaluate(id, script.to_owned()));
        id
    }
    /// Runs a script in the page's own world and hands what it evaluates to (or the
    /// error it ends with: `{message, file, line, column, stack}`) to the function
    /// `__kwebFormat(value, error)` of another world, whose answer is the answer here.
    /// For developer tools: the page's values, described by code the page has no part in.
    pub fn evaluate_formatted(&self, format_world: u32, script: &str) -> u64 {
        let id = next_id();
        self.send(ViewCmd::Evaluate(id, format!("//kweb:0:t:{format_world}\n{script}")));
        id
    }
    /// Runs a script in one of the page's worlds (see [`UserScript::world`]), and with
    /// `all_frames` in the frames' documents too (those of the page's own site: a frame
    /// from elsewhere is not reached). The answer is the page's own document's.
    pub fn evaluate_in(&self, world: u32, all_frames: bool, script: &str) -> u64 {
        let id = next_id();
        let frames = if all_frames { 'a' } else { 't' };
        self.send(ViewCmd::Evaluate(id, format!("//kweb:{world}:{frames}\n{script}")));
        id
    }
    /// Runs a script in one document of the page, the page's own or any frame's, also one
    /// of another site's: the one a message came from ([`Event::Message`]), and no other.
    /// An error if it is no longer shown.
    pub fn evaluate_in_document(&self, world: u32, document: &str, script: &str) -> u64 {
        let id = next_id();
        // (Digits in brackets, as it was told; a line of its own must stay one.)
        let document: String = document.chars().filter(|c| c.is_ascii_digit() || "(),".contains(*c)).collect();
        self.send(ViewCmd::Evaluate(id, format!("//kweb:{world}:d{document}\n{script}")));
        id
    }
    /// The scripts of this page (`document` as for [`Self::evaluate_in_document`]) wait no longer
    /// ([`set_pages_wait`]): after all that was asked of it before this, and after those of
    /// [`set_user_scripts`] for [`When::Start`] that have come since the page began, `except` the
    /// ones with these names, a line each.
    pub fn go_on(&self, document: &str, except: &str) {
        let document: String = document.chars().filter(|c| c.is_ascii_digit() || "(),".contains(*c)).collect();
        self.send(ViewCmd::Evaluate(next_id(), format!("{}{document}\n{except}", script::GO_ON)));
    }
    /// Which documents the view shows, the page's own first and those of all its frames, also of
    /// other sites'. The answer is a list as a script's would be, of `{frame, parent, document,
    /// url}`: `document` as for [`Self::evaluate_in_document`], and numbers for the frame and
    /// the one it is in, which stay when it goes elsewhere (0: the page, whose parent is -1).
    pub fn list_frames(&self) -> u64 {
        let id = next_id();
        self.send(ViewCmd::Evaluate(id, servo_constellation_traits::LIST_FRAMES.into()));
        id
    }
    /// Puts values into the fields of one document (as [`Self::evaluate_in_document`]), as if
    /// the user had typed them: saved logins and addresses. `fields` is a JSON list of
    /// `{at, name, id, value, seen}`: which of the document's `input`, `select` and
    /// `textarea` elements, in its order, with its name and id; `seen`: only if it is one
    /// that somebody can see. The engine writes them itself: no script in the page, not the
    /// browser's own either, comes to know a value that is not in a field. The answer is how
    /// many were filled.
    pub fn fill_fields(&self, document: &str, fields: &str) -> u64 {
        let id = next_id();
        let document: String = document.chars().filter(|c| c.is_ascii_digit() || "(),".contains(*c)).collect();
        self.send(ViewCmd::Evaluate(id, format!("{}{document}\n{fields}", script::fill::FILL)));
        id
    }
    pub fn exit_full_screen(&self) {
        self.send(ViewCmd::ExitFullScreen)
    }
    /// What became of a context menu ([`Event::ContextMenu`]): the entry for the engine
    /// to carry out, or None when the menu was closed or the browser did the entry itself.
    pub fn answer_menu(&self, id: u64, action: Option<MenuAction>) {
        self.send(ViewCmd::AnswerMenu(id, action))
    }
    /// What was chosen in a drop-down list ([`Event::Select`]): the options' numbers, or
    /// None to leave the list as it was.
    pub fn answer_select(&self, id: u64, options: Option<Vec<usize>>) {
        self.send(ViewCmd::AnswerSelect(id, options))
    }
    /// The files picked for a file input ([`Event::Files`]), or None when the picker was
    /// closed without any.
    pub fn answer_files(&self, id: u64, paths: Option<Vec<std::path::PathBuf>>) {
        self.send(ViewCmd::AnswerFiles(id, paths))
    }
    /// What became of a page's dialog ([`Event::Dialog`]): whether it was accepted ("OK";
    /// an `alert` has nothing else), with the text of a `prompt`. `no_more`: the page's
    /// further dialogs are answered no unseen, until it has gone.
    pub fn answer_dialog(&self, id: u64, accepted: bool, text: String, no_more: bool) {
        self.send(ViewCmd::AnswerDialog { id, accepted, text, no_more })
    }
    /// Writes the page as a PDF to a file, laid out for this paper: [`Event::Printed`] says
    /// when it is there. `asked` is the page's own question ([`DialogKind::Print`]), which
    /// this answers: then it is the document that asked, a frame's maybe.
    pub fn print(&self, settings: PrintSettings, path: PathBuf, asked: Option<u64>) {
        self.send(ViewCmd::Print { asked, settings, path })
    }
    /// The name and password for a server that asks ([`Event::SignIn`]), kept for its origin
    /// until the engine ends; or None, and the server's own page for strangers is shown.
    pub fn answer_sign_in(&self, id: u64, login: Option<(String, String)>) {
        self.send(ViewCmd::AnswerSignIn(id, login))
    }
    /// The user's answer to [`Event::Permission`].
    pub fn answer_permission(&self, id: u64, granted: bool) {
        self.send(ViewCmd::AnswerPermission(id, granted))
    }
    /// The camera and the microphone are closed; the page hears that its tracks have ended.
    pub fn stop_capturing(&self) {
        if let Some(id) = self.shared.webview_id.get() {
            script::capture::stop_view(*id);
        }
    }
    /// Where the user is, or why that can't be told ([`Event::Locating`]); from any thread.
    pub fn place_teller(&self) -> impl Fn(Result<Whereabouts, String>) + Send + Sync + 'static {
        let (id, tx) = (self.id, self.tx.clone());
        move |place| {
            let _ = tx.send(Cmd::View(id, ViewCmd::Located(place)));
        }
    }
    /// A notification ([`Event::Notice`]) was clicked, or this one of its buttons.
    pub fn notice_clicked(&self, id: u64, button: Option<usize>) {
        script::notices::clicked(id, button)
    }
    /// It is gone, or could not be shown.
    pub fn notice_closed(&self, id: u64, shown: bool) {
        script::notices::happened(id, if shown { script::notices::Outcome::Closed } else { script::notices::Outcome::Failed })
    }
    /// The pointer is held for the page ([`Event::HoldPointer`]).
    pub fn pointer_held(&self) {
        if let Some(id) = self.shared.webview_id.get() {
            script::pointer_lock::granted(*id);
        }
    }
    /// It isn't, for this reason, or (if it was) no longer.
    pub fn pointer_free(&self, why: &str) {
        if let Some(id) = self.shared.webview_id.get() {
            script::pointer_lock::ended(*id, why);
        }
    }
    /// The mouse has moved so far while the pointer is held, in the page's CSS pixels.
    pub fn pointer_moved(&self, dx: f64, dy: f64) {
        if let Some(id) = self.shared.webview_id.get() {
            script::pointer_lock::moved(*id, dx, dy);
        }
    }
    /// Whether the page may be left; the answer, `true` or `false`, comes as
    /// [`Event::Evaluated`] with the number this gives back, after a dialog if the page has
    /// one to show. (Not at all if its script never ends: not to be waited for for long.)
    pub fn ask_to_leave(&self, leaving: Leaving) -> u64 {
        self.evaluate(match leaving {
            Leaving::For => script::leaving::MAY_LEAVE,
            Leaving::Back => script::leaving::MAY_GO_BACK,
            Leaving::Forward => script::leaving::MAY_GO_FORWARD,
        })
    }
    /// The view's sound is off, or on again, whatever its pages do; for the pages to come as
    /// well.
    pub fn set_muted(&self, muted: bool) {
        self.send(ViewCmd::Mute(muted))
    }
    /// What an input method composes in the page's field is `text` now (empty: it was taken
    /// back), with the caret at `caret` in it and `target` the part being converted, in
    /// UTF-16 code units.
    pub fn compose(&self, text: String, caret: u32, target: Option<(u32, u32)>) {
        self.send(ViewCmd::Compose { text, caret, target })
    }
    /// What was composed has become `text`; or text that was not composed is put in (an
    /// emoji from a panel). What is one key's is better sent as that ([`View::key`]).
    pub fn commit_text(&self, text: String) {
        self.send(ViewCmd::CommitText(text))
    }
    /// The input method was turned off: what is composed stays as it is.
    pub fn finish_composing(&self) {
        self.send(ViewCmd::FinishComposing)
    }
    /// What was picked for an input ([`Event::Pick`]): a value as the request's are
    /// written (an empty one clears a date or time input), or None when the picker was
    /// closed without.
    pub fn answer_pick(&self, id: u64, value: Option<String>) {
        self.send(ViewCmd::AnswerPick(id, value))
    }
    /// Whether the user lets the page read the clipboard ([`Event::ClipboardRead`]).
    pub fn answer_clipboard_read(&self, id: u64, allowed: bool) {
        self.send(ViewCmd::AnswerClipboardRead(id, allowed))
    }
}

impl Drop for View {
    fn drop(&mut self) {
        access::forget_view(self.id);
        *self.shared.notify.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.send(ViewCmd::Close);
    }
}
