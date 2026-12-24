//! The engine's thread: the only place that touches Servo.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::Instant;

use dpi::PhysicalSize;
use euclid::{Point2D, Scale};
use servo::{
    AllowOrDenyRequest, AuthenticationRequest, ClipboardAction, ConsoleLogLevel, ContextMenuAction, ContextMenuElementInformationFlags,
    CreateNewWebViewRequest, Cursor, DeviceIntRect, DevicePoint, EmbedderControl, EmbedderControlId, EventLoopWaker, InputEvent, JSValue, KeyboardEvent,
    LoadStatus, MouseButton, MouseButtonAction, MouseButtonEvent, MouseLeftViewportEvent, MouseMoveEvent, NavigationRequest, Opts, PixelFormat, PrefValue,
    Preferences, RenderingContext, SelectElementOptionOrOptgroup, Servo, ServoBuilder, SimpleDialog, SoftwareRenderingContext, StorageType, Theme, TouchEvent,
    TouchEventType, TouchId, TouchPointerType, WebResourceLoad, WebResourceResponse, WebView, WebViewBuilder, WebViewDelegate, WheelDelta, WheelEvent,
    WheelMode,
};
use url::Url;

use crate::{
    Button, Clipboard, Cmd, Config, Edit, Event, FilesRequest, Frame, Load, MenuAction, MenuRequest, Painting, Request, SelectRequest, SelectRow, Shared, View,
    ViewCmd,
};

/// The menus and lists a page waits for an answer to, by the number kweb gave them.
type Controls = Rc<RefCell<HashMap<u64, EmbedderControl>>>;
/// What else waits for the user, likewise. (Dropped, it is answered: nobody signs in, and
/// the page is left.)
enum Waiting {
    SignIn(AuthenticationRequest),
    Leave(AllowOrDenyRequest),
    /// (Dropped, it is refused.)
    Permission(servo::PermissionRequest),
}
type Waits = Rc<RefCell<HashMap<u64, Waiting>>>;

pub(crate) fn spawn(config: Config) -> Sender<Cmd> {
    let (tx, rx) = channel();
    let waker = tx.clone();
    let for_views = tx.clone();
    // A test hook: Servo's own memory report (what each part holds), every 15 s, into
    // this file (memory_report).
    if let Some(path) = std::env::var_os("KWEB_MEMORY_REPORT") {
        let tx = tx.clone();
        let _ = std::thread::Builder::new().name("kweb-memreport".into()).spawn(move || loop {
            std::thread::sleep(std::time::Duration::from_secs(15));
            if tx.send(Cmd::MemoryReport(path.clone().into())).is_err() {
                return;
            }
        });
    }
    std::thread::Builder::new()
        .name("kweb".into())
        .spawn(move || {
            let run = std::panic::AssertUnwindSafe(|| run(config, rx, waker, for_views));
            if let Err(fault) = std::panic::catch_unwind(run) {
                crate::ENDED.store(true, Ordering::Relaxed);
                crate::downloads::engine_ended(&words_of(&*fault));
            }
        })
        .expect("the kweb thread");
    tx
}

/// In the numbers of questions about the camera and the microphone.
const CAPTURE_QUESTIONS: u64 = 1 << 62;

/// A notification's icon, as the browser takes it.
fn icon_of(image: &pixels::RasterImage) -> Option<Frame> {
    if image.frames.is_empty() || !matches!(image.format, pixels::PixelFormat::BGRA8 | pixels::PixelFormat::RGBA8) {
        return None;
    }
    let mut picture = image.as_snapshot();
    picture.transform(pixels::SnapshotAlphaMode::Transparent { premultiplied: false }, pixels::SnapshotPixelFormat::RGBA);
    Some(Frame { width: image.metadata.width, height: image.metadata.height, pixels: picture.as_raw_bytes().to_vec() })
}

fn words_of(fault: &(dyn std::any::Any + Send)) -> String {
    fault.downcast_ref::<&str>().map(|s| (*s).to_owned()).or_else(|| fault.downcast_ref::<String>().cloned()).unwrap_or_else(|| "no words for it".into())
}

/// Does a piece of the engine's work. A fault in it (a panic) ends that piece, not the engine:
/// all tabs' pages hang on this one thread, which went down with the first fault of any (a
/// page whose painting had ended, and the next move of the mouse over it: the user, 2026-12-20).
/// One that comes again and again is let through, and the engine ends.
fn guarded<R>(faults: &Faults, what: &str, work: impl FnOnce() -> R) -> Option<R> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)) {
        Ok(done) => Some(done),
        Err(fault) => {
            log::error!("kweb: a fault in {what}: {}", words_of(&*fault));
            let now = Instant::now();
            let mut faults = faults.borrow_mut();
            faults.retain(|at| now.duration_since(*at) < FAULTS_WITHIN);
            faults.push(now);
            if faults.len() > FAULTS_MOST {
                drop(faults);
                std::panic::resume_unwind(fault);
            }
            None
        }
    }
}

type Faults = RefCell<Vec<Instant>>;
const FAULTS_MOST: usize = 12;
const FAULTS_WITHIN: std::time::Duration = std::time::Duration::from_secs(10);

#[derive(Clone)]
struct Waker(Sender<Cmd>);

impl EventLoopWaker for Waker {
    fn clone_box(&self) -> Box<dyn EventLoopWaker> {
        Box::new(self.clone())
    }
    fn wake(&self) {
        let _ = self.0.send(Cmd::Wake);
    }
}

/// What the engine keeps of one view.
struct Page {
    webview: WebView,
    context: Rc<dyn RenderingContext>,
    shared: Arc<Shared>,
    controls: Controls,
    waits: Waits,
    /// Browsing privately (`Engine::new_view`; or opened by a page that is).
    private: bool,
}

struct Core {
    config: Config,
    /// For the views pages open by themselves.
    tx: Sender<Cmd>,
    pages: RefCell<HashMap<u64, Page>>,
    /// Requests that wait for what is being found out about them ([`crate::Decision::Later`]),
    /// each with who hears of it.
    asked: RefCell<HashMap<u64, (WebResourceLoad, Option<Arc<Shared>>)>>,
}

/// Requests that are for no view: a worker several pages share.
struct OfNoView(Rc<Core>);

impl servo::ServoDelegate for OfNoView {
    fn load_web_resource(&self, load: WebResourceLoad) {
        self.0.ask(load, "", 0, false, None);
    }
}

fn run(config: Config, rx: Receiver<Cmd>, waker: Sender<Cmd>, tx: Sender<Cmd>) {
    // Servo's network stack wants the process's TLS provider chosen before its first use.
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();

    // With nothing to be kept, Servo still wants a folder of its own: without one, parts
    // of its storage end up in whatever folder the program was started from.
    let scratch = config.profile_dir.is_none().then(|| std::env::temp_dir().join(format!("kweb-{}", std::process::id())));
    if let Some(dir) = &scratch {
        let _ = std::fs::create_dir_all(dir);
    }
    // The origin private file system's files (navigator.storage.getDirectory()).
    script::opfs::set_root(config.profile_dir.clone().or_else(|| scratch.clone()));
    let opts = Opts {
        config_dir: config.profile_dir.clone().or_else(|| scratch.clone()),
        temporary_storage: config.profile_dir.is_none(),
        // A page whose thread panicked is shown as crashed (`Event::Crashed`); Servo's
        // default is to end the whole process, for its test runners.
        hard_fail: false,
        ..Default::default()
    };
    let mut preferences = Preferences::default();
    preferences.dom_webrtc_enabled = script::rtc::is_on();
    // Parts of the web platform Servo has but keeps off until they are finished. Sites
    // of today lean on them (pictures that load when scrolled to, say), so a browser is
    // better off with them on; `Config::enable` adds to these.
    // How many threads style and layout use: Servo's 3 has a to-do to follow the
    // processors. A quarter of them, from 3 to 6: on 24, 6 made Speedometer about 3 %
    // faster than 3 (more did no better). `KWEB_LAYOUT_THREADS=n` sets it (a test hook).
    preferences.layout_threads = std::env::var("KWEB_LAYOUT_THREADS").ok().and_then(|threads| threads.parse().ok()).unwrap_or_else(|| {
        let processors = std::thread::available_parallelism().map_or(4, |n| n.get());
        (processors / 4).clamp(3, 6) as u64
    });
    // Test hook: `KWEB_GC=incremental,zone,malloc=MB,growth=PCT` for the collector.
    if let Ok(gc) = std::env::var("KWEB_GC") {
        for part in gc.split(',') {
            match part.split_once('=') {
                None if part == "incremental" => preferences.js_mem_gc_incremental_enabled = true,
                None if part == "zone" => preferences.js_mem_gc_per_zone_enabled = true,
                Some(("malloc", value)) => preferences.js_mem_gc_malloc_threshold_base_mb = value.parse().unwrap_or(38),
                Some(("growth", value)) => {
                    let value = value.parse().unwrap_or(150);
                    preferences.js_mem_gc_low_frequency_heap_growth = value;
                    preferences.js_mem_gc_high_frequency_heap_growth_min = value;
                    preferences.js_mem_gc_high_frequency_heap_growth_max = value * 2;
                }
                _ => {}
            }
        }
    }
    // The responses kept in memory, by count (Servo's 5000 held a long session's
    // pictures and scripts in memory however large; 512 held about 20 MB with five
    // sites); those that go out of it are kept in the cache on disk, the profile's
    // `http-cache.sqlite3` (servo-net disk_cache.rs; a container's in its own folder).
    preferences.network_http_cache_size = 128;
    // `navigator.clipboard`'s readText and writeText, as Firefox has them: after the user
    // did something, and reading only once the user says so (`Event::ClipboardRead`).
    preferences.dom_async_clipboard_enabled = true;
    // `navigator.registerProtocolHandler`, told to the browser (`Event::ProtocolHandler`).
    preferences.dom_navigator_protocol_handlers_enabled = true;
    preferences.dom_wakelock_enabled = true;
    preferences.dom_geolocation_enabled = true;
    preferences.dom_notification_enabled = true;
    if let Some(pages) = config.back_forward_pages {
        preferences.session_history_max_length = pages as i64;
    }
    preferences.dom_intersection_observer_enabled = true;
    // (Every browser has CompositionEvent; kweb fires them for input methods anyway.)
    preferences.dom_composition_event_enabled = true;
    preferences.dom_adoptedstylesheet_enabled = true;
    preferences.dom_indexeddb_enabled = true;
    preferences.dom_fontface_enabled = true;
    preferences.dom_web_animations_enabled = true;
    preferences.dom_exec_command_enabled = true;
    // (A canvas that is not in the page, for drawing ahead or in a worker. Servo passes
    // four fifths of the standard's tests for it.)
    preferences.dom_offscreen_canvas_enabled = true;
    // (`window.visualViewport`: what of the page shows. There is no pinch zoom here,
    // so it is the window's own size and place.)
    preferences.dom_visual_viewport_enabled = true;
    // `navigator.permissions` (`query()` reads the state of a permission without asking
    // for it) and `navigator.storage` (`estimate()`, `persist()`, `persisted()`): Servo
    // has both and leaves them off. Every other browser has them, and bot checks (AWS
    // WAF on Amazon) hold their absence against a visitor.
    preferences.dom_permissions_enabled = true;
    preferences.dom_storage_manager_api_enabled = true;
    // `navigator.credentials` and `PublicKeyCredential` (kweb's patch: no authenticator,
    // a passkey request is refused as a browser refuses one turned down). Amazon's sign-in
    // script failed without `PublicKeyCredential`. (`PasswordCredential`, Chrome's, stays
    // hidden while kweb names itself Firefox.)
    preferences.dom_credential_management_enabled = true;
    // WebGL 2 beside WebGL 1 (kweb builds Servo with "webgl"): Firefox has both, and a
    // missing `WebGL2RenderingContext` is one more name bot checks look for.
    preferences.dom_webgl2_enabled = true;
    preferences.layout_css_columns_enabled = true;
    preferences.layout_css_container_queries_enabled = true;
    // MathML: its elements are `MathMLElement`s (with `mathcolor`, `displaystyle` and
    // the like read), now that kweb lays formulas out (`servo-layout/mathml`).
    preferences.mathml_core_enabled = true;
    preferences.layout_css_font_variations_enabled = true;
    // What Servo has and leaves off as not finished: `backdrop-filter` and vertical
    // writing modes. Pages use them, and both are drawn.
    preferences.layout_css_backdrop_filter_enabled = true;
    preferences.layout_css_writing_mode_enabled = true;
    // (Servo hands this one to the style engine each time the preferences are set, so that
    // the switch further down alone would not last.)
    preferences.layout_css_webkit_text_fill_color_enabled = true;
    preferences.layout_css_aspect_ratio_enabled = true;
    if let Some(user_agent) = &config.user_agent {
        preferences.user_agent = user_agent.clone();
    }
    // What is seen of a damaged picture's unread rows is the named browser's: white in
    // Firefox (and for Servo's own name), nothing in Chromium and Safari.
    pixels::set_unread_rows_white(!preferences.user_agent.contains("AppleWebKit/"));
    net_traits::user_agents::set_site_user_agents(config.site_user_agent.clone());
    net_traits::site_rules::set_cookie_filter(config.cookie_filter.clone());
    // The proxy (Servo's connector, servo-net/connector.rs: HTTP CONNECT or SOCKS5).
    let env = |names: &[&str]| names.iter().find_map(|name| std::env::var(name).ok().filter(|v| !v.trim().is_empty()));
    let (http, https, no) = match &config.proxy {
        // (Never this computer itself, as Chromium has it.)
        Some(address) => (address.clone(), address.clone(), "localhost,127.0.0.1,::1".to_owned()),
        None => {
            let all = env(&["all_proxy", "ALL_PROXY"]);
            (
                env(&["http_proxy", "HTTP_PROXY"]).or_else(|| all.clone()).unwrap_or_default(),
                env(&["https_proxy", "HTTPS_PROXY"]).or(all).unwrap_or_default(),
                env(&["no_proxy", "NO_PROXY"]).unwrap_or_default(),
            )
        }
    };
    preferences.network_http_proxy_uri = http;
    preferences.network_https_proxy_uri = https;
    preferences.network_http_no_proxy = no;
    script::set_acid3_rules(config.acid3_rules);
    // Downloads (`downloads.rs`), on their way in the profile's folder for them.
    if let Some(profile) = &config.profile_dir {
        crate::downloads::set_folder(profile.join("downloads-on-their-way"));
    }
    script::downloads::set_download_sink(Box::new(crate::downloads::sink));
    // Tooltips: told to the view only when its text changes (the script thread tells
    // each change of the element under the pointer).
    script::load_errors::set_load_error_sink(Box::new(|id, url, certificate, reason| {
        if let Some(shared) = crate::downloads::view(id) {
            let host = Url::parse(&url).ok().and_then(|url| url.host_str().map(crate::plain_host)).unwrap_or_default();
            let certificate = certificate.map(|certificate| crate::BadCertificate {
                fingerprint: net::certificates::fingerprint(&certificate),
                overridable: !net::certificates::is_strict(&host) && !reason.contains("Revoked"),
            });
            shared.push(Event::LoadFailed { url, certificate, reason });
        }
    }));
    // (For trying out a style sheet of form controls: see `set_control_styles`.)
    if let Some(css) = std::env::var_os("KWEB_CONTROLS_CSS").and_then(|path| std::fs::read_to_string(path).ok()) {
        script::set_embedder_stylesheet(css);
    }
    // The pickers of date and time inputs (a colour input's comes as one of Servo's
    // own controls, `show_embedder_control`).
    script::pickers::set_picker_sink(Box::new(|request| {
        let Some(shared) = crate::downloads::view(request.webview_id) else {
            script::pickers::answer_picker(request.id, None);
            return;
        };
        let id = crate::next_id();
        date_picks().lock().unwrap_or_else(|e| e.into_inner()).insert(id, request.id);
        shared.push(Event::Pick(crate::PickRequest {
            id,
            kind: match request.kind {
                script::pickers::PickerKind::Date => crate::PickKind::Date,
                script::pickers::PickerKind::Time => crate::PickKind::Time,
                script::pickers::PickerKind::DateTimeLocal => crate::PickKind::DateTimeLocal,
                script::pickers::PickerKind::Month => crate::PickKind::Month,
                script::pickers::PickerKind::Week => crate::PickKind::Week,
            },
            value: request.value,
            min: request.min,
            max: request.max,
            step: request.step,
            x: request.x,
            y: request.y,
            width: request.width,
            height: request.height,
        }));
    }));
    script::leaving::set_leave_sink(Box::new(|id, asks| {
        if let Some(shared) = crate::downloads::view(id) {
            shared.push(Event::AsksToLeave(asks));
        }
    }));
    script::protected_media::set_lack_sink(Box::new(|id, origin| {
        if let Some(shared) = crate::downloads::view(id) {
            shared.push(Event::LacksWidevine(origin));
        }
    }));
    script::wakelocks::set_wake_sink(Box::new(|id, on| {
        if let Some(shared) = crate::downloads::view(id) {
            shared.push(Event::KeepsScreenOn(on));
        }
    }));
    script::capture::set_capture_sink(Box::new(|id, word| {
        use script::capture::Word;
        let Some(shared) = crate::downloads::view(id) else { return };
        shared.push(match word {
            Word::Ask { id, camera, microphone } => Event::Permission {
                // (Told apart from Servo's own questions, whose answers go another way.)
                id: CAPTURE_QUESTIONS | id,
                what: match (camera, microphone) {
                    (true, true) => crate::Permission::CameraAndMicrophone,
                    (true, false) => crate::Permission::Camera,
                    _ => crate::Permission::Microphone,
                },
            },
            Word::Has { camera, microphone } => Event::Capturing { camera, microphone },
            Word::Withdrawn { id } => Event::PermissionWithdrawn(CAPTURE_QUESTIONS | id),
        });
    }));
    script::notices::set_notice_sink(Box::new(|word| {
        use script::notices::Word;
        let (id, event) = match word {
            Word::Show(notice) => (
                notice.webview,
                Event::Notice(crate::Notice {
                    id: notice.id,
                    origin: notice.origin,
                    title: notice.title,
                    body: notice.body,
                    icon: notice.icon.as_deref().and_then(icon_of),
                    stays: notice.stays,
                    silent: notice.silent,
                    buttons: notice.buttons,
                }),
            ),
            Word::Close(id, notice) => (id, Event::NoticeClosed(notice)),
            Word::BringUp(id) => (id, Event::BringUp),
        };
        if let Some(shared) = crate::downloads::view(id) {
            shared.push(event);
        }
    }));
    if let Some(permissions) = config.permissions.clone() {
        script::site_permissions::set_lookup(Box::new(move |view, feature, page| {
            let what = match feature {
                servo::PermissionFeature::Geolocation => crate::Permission::Location,
                servo::PermissionFeature::Notifications => crate::Permission::Notifications,
                servo::PermissionFeature::Midi => crate::Permission::Midi,
                _ => return None,
            };
            let private = view.is_some_and(net_traits::site_rules::is_private_webview);
            permissions(&crate::PermissionQuestion { page, what, private })
        }));
    }
    if let Some(permissions) = config.permissions.clone() {
        script::site_permissions::set_midi_sysex_lookup(Box::new(move |view, page| {
            let private = view.is_some_and(net_traits::site_rules::is_private_webview);
            permissions(&crate::PermissionQuestion { page, what: crate::Permission::MidiSysex, private })
        }));
    }
    crate::small_window::install();
    script::pointer_lock::set_wish_sink(Box::new(|id, wish| {
        if let Some(shared) = crate::downloads::view(id) {
            shared.push(match wish {
                script::pointer_lock::Wish::Lock { unadjusted } => Event::HoldPointer { unadjusted },
                script::pointer_lock::Wish::Unlock => Event::FreePointer,
            });
        }
    }));
    script::ime::set_field_sink(Box::new(|id, field| {
        if let Some(shared) = crate::downloads::view(id) {
            shared.push(Event::TextField(field.map(|field| crate::TextField {
                id: field.id,
                kind: field.kind,
                multiline: field.multiline,
                caret: field.caret,
            })));
        }
    }));
    // Drags of pages: the embedder's to carry as the desktop's, or played here within
    // the view (`set_desktop_drags`).
    script::drags::set_drag_sink(Box::new(|start| {
        let Some(shared) = crate::downloads::view(start.webview_id) else {
            script::drags::drag_source_ended(start.id, "none");
            return;
        };
        if crate::DESKTOP_DRAGS.load(std::sync::atomic::Ordering::Relaxed) {
            shared.drags.lock().unwrap_or_else(|e| e.into_inner()).dropped_here = false;
            shared.push(Event::DragStart(crate::DragStart { id: start.id, items: start.items, effect_allowed: start.effect_allowed, picture: start.picture }));
        } else {
            shared.drags.lock().unwrap_or_else(|e| e.into_inner()).in_view = Some(start.id);
            script::drags::drag_over(start.webview_id, script::drags::Incoming { source: Some(start.id), items: Vec::new(), effect_allowed: String::new() });
        }
    }));
    script::drags::set_unhandled_drop_sink(Box::new(|id, drop| {
        if let Some(shared) = crate::downloads::view(id) {
            match drop {
                script::drags::UnhandledDrop::Open(addresses) => shared.push(Event::DropOpen(addresses)),
            }
        }
    }));
    script::tooltips::set_tooltip_sink(Box::new(|id, text| {
        static LAST: std::sync::Mutex<Vec<(servo::WebViewId, Option<String>)>> = std::sync::Mutex::new(Vec::new());
        let Some(shared) = crate::downloads::view(id) else { return };
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        last.retain(|(view, _)| crate::downloads::view(*view).is_some());
        match last.iter_mut().find(|(view, _)| *view == id) {
            Some((_, shown)) if *shown == text => return,
            Some((_, shown)) => *shown = text.clone(),
            None => last.push((id, text.clone())),
        }
        drop(last);
        shared.push(Event::Tooltip(text));
    }));

    // CSS masks (`mask-image`): Servo's style engine has them behind a switch that Servo
    // itself never sets. kweb's patch to Servo's layout paints them.
    stylo_static_prefs::set_pref!("layout.css.masking.enabled", true);
    // `background-clip: text` and `-webkit-text-fill-color`, together: a heading in a gradient
    // has the one for its colours and the other to be clear itself. Painted by kweb's patch too.
    stylo_static_prefs::set_pref!("layout.css.background-clip.text.enabled", true);
    stylo_static_prefs::set_pref!("layout.css.webkit-text-fill-color.enabled", true);
    // `:has()` and `:nth-child(… of …)`: also behind switches Servo never sets. A style
    // rule with a selector the engine does not know is dropped whole, with all its
    // other selectors: YouTube's rule for the space between suggested videos went that
    // way. kweb's patch to Servo's script crate restyles what a `:has()` hangs on when
    // the page changes below it.
    stylo_static_prefs::set_pref!("layout.css.has-selector.enabled", true);
    stylo_static_prefs::set_pref!("layout.css.nth-child-of.enabled", true);
    // `@scope` and `@starting-style`: the style engine's own work, behind switches too.
    // `text-overflow` and `line-clamp`: known to the style engine and left off because
    // Servo's layout did nothing with them. kweb's patch to the layout does: a line that
    // is cut short ends with an ellipsis.
    stylo_static_prefs::set_pref!("layout.css.text-overflow.enabled", true);
    stylo_static_prefs::set_pref!("layout.css.line-clamp.enabled", true);
    // `text-indent: hanging` and `each-line`: kweb's patch to the layout indents the
    // lines they say (`text_indent_for_line`).
    stylo_static_prefs::set_pref!("layout.css.text-indent-keywords.enabled", true);
    stylo_static_prefs::set_pref!("layout.css.zoom.enabled", true);
    // `text-underline-offset` and `text-underline-position`: kweb's patch to the layout
    // moves the line (`under`, and by a length; `from-font` and `left`/`right` are as
    // `auto`).
    stylo_static_prefs::set_pref!("layout.css.text-underline-position.enabled", true);
    // CSS counters: the properties are in the style engine, switched off because
    // Servo's layout wrote 0 for every `counter()`. kweb's patch to the layout counts.
    stylo_static_prefs::set_pref!("layout.css.counters.enabled", true);
    // `scrollbar-width` and `scrollbar-color`: the engine draws no scroll bars, the
    // embedder does, and is told what a page's root element has (Kite's handle over a
    // page follows it, js/kweb_scroll.js).
    stylo_static_prefs::set_pref!("layout.css.scrollbar-styling.enabled", true);
    // `scroll-behavior`: kweb's patch to the script side scrolls smoothly
    // (`Window::perform_a_scroll`), unless `set_smooth_scrolling(false)` says not to.
    stylo_static_prefs::set_pref!("layout.css.scroll-behavior.enabled", true);
    // `contain`: kweb's patch to the layout reads it (`ComputedValuesExt::containment`).
    stylo_static_prefs::set_pref!("layout.css.contain.enabled", true);
    // `word-break: break-word`, the old way to say `overflow-wrap: anywhere`: kweb's
    // patch to the layout breaks a word too long for a line (`overflow-wrap`).
    stylo_static_prefs::set_pref!("layout.css.word-break.break-word.enabled", true);
    // What has no effect here, by the standards' own words: there is no forced colours
    // mode, and nothing reads the text that `content` gives for its pictures aloud.
    stylo_static_prefs::set_pref!("layout.css.forced-color-adjust.enabled", true);
    stylo_static_prefs::set_pref!("layout.css.content.alt-text.enabled", true);
    // (The rules in an `@page` rule for a page's margins: read like the rule itself.
    // Nothing is printed here.)
    stylo_static_prefs::set_pref!("layout.css.margin-rules.enabled", true);
    // Animations that a scroll moves (`animation-timeline`, `scroll()`, `view()`): script
    // says where the scroll is, see `scroll_driven.rs` in the patched Servo.
    stylo_static_prefs::set_pref!("layout.css.scroll-driven-animations.enabled", true);
    // `view-transition-name`: the parts of a page that a view transition moves from
    // where they were to where they are (`dom/viewtransition.rs` in the patched Servo).
    stylo_static_prefs::set_pref!("layout.css.view-transitions.enabled", true);
    // Anchor positioning: a positioned box that is placed and sized by another box
    // (`anchor-name`, `anchor()`, `position-area`, `@position-try`; `positioned/anchor.rs`
    // in the patched layout).
    stylo_static_prefs::set_pref!("layout.css.anchor-positioning.enabled", true);
    // Motion path: kweb's layout moves a box along its `offset-path`
    // (`servo-layout/motion_path.rs`).
    stylo_static_prefs::set_pref!("layout.css.motion-path.enabled", true);
    // The font properties that kweb's patches to Servo's font code carry out: all
    // values of `font-variant-caps` (with the font's own small capitals where it has
    // them), `font-synthesis` (a slanted face is made of an upright one, and that
    // can be forbidden), `font-size-adjust` and `font-variant-emoji`.
    stylo_static_prefs::set_pref!("layout.css.font-variant-caps.all-values.enabled", true);
    stylo_static_prefs::set_pref!("layout.css.font-synthesis.enabled", true);
    stylo_static_prefs::set_pref!("layout.css.font-size-adjust.enabled", true);
    stylo_static_prefs::set_pref!("layout.css.font-variant-emoji.enabled", true);
    // Container queries of the scroll state (`@container scroll-state(stuck: top)`):
    // the style engine had the container type behind this switch and no query; the
    // query and where the state comes from are kweb's (servo-patches/README.md).
    stylo_static_prefs::set_pref!("layout.css.scroll-state.enabled", true);
    // MathML: `display: math`, `font-size: math`, `math-depth`, `math-style`,
    // `math-shift` and the `math` font family, which kweb's layout of formulas
    // (`servo-layout/mathml`) goes by.
    stylo_static_prefs::set_pref!("layout.css.math-properties.enabled", true);
    // `overscroll-behavior`: kweb's scroll chaining stops at a box that keeps its
    // scrolls (servo-paint-api's scroll tree, and the keyboard's scrolls in script).
    stylo_static_prefs::set_pref!("layout.css.overscroll-behavior.enabled", true);
    // `sibling-index()` and `sibling-count()`: all in the style engine.
    stylo_static_prefs::set_pref!("layout.css.tree-counting-functions.enabled", true);
    // `text-emphasis`: marks over the characters, drawn by kweb's layout.
    stylo_static_prefs::set_pref!("layout.css.text-emphasis.enabled", true);
    // `text-wrap: balance` and `pretty`: kweb's line layout breaks lines earlier so
    // that they come out alike (`narrowing_for_wrap_style`).
    stylo_static_prefs::set_pref!("layout.css.text-wrap-style.balance.enabled", true);
    stylo_static_prefs::set_pref!("layout.css.text-wrap-style.pretty.enabled", true);
    // `dominant-baseline` (with the kinds of `alignment-baseline` that Servo left to
    // Firefox) and `text-box-trim`, `text-box-edge`: kweb's line layout.
    stylo_static_prefs::set_pref!("layout.css.baseline-metric.modern.enabled", true);
    // What an `<svg>` is drawn with, as CSS properties (`fill`, `stroke`, `cx`, ...), and
    // `transform-box`: kweb's layout and its SVG use both.
    stylo_static_prefs::set_pref!("layout.css.svg-properties.enabled", true);
    stylo_static_prefs::set_pref!("layout.css.transform-box.enabled", true);
    // `display: ruby`, `-webkit-box` and `filter: url()`: Servo keeps them for Firefox alone,
    // kweb lays them out and draws them.
    stylo_static_prefs::set_pref!("layout.css.display-ruby.enabled", true);
    stylo_static_prefs::set_pref!("layout.css.display-webkit-box.enabled", true);
    stylo_static_prefs::set_pref!("layout.css.filter-urls.enabled", true);
    stylo_static_prefs::set_pref!("layout.css.text-box.enabled", true);
    // `hyphens`, `hyphenate-character`, `hyphenate-limit-chars`: a line that ends at a
    // soft hyphen shows a hyphen, and `auto` breaks words by the patterns of their
    // language, where the system has them.
    stylo_static_prefs::set_pref!("layout.css.hyphens.enabled", true);
    // Ruby: `display: ruby` and `ruby-text`, `ruby-position`, `ruby-align`, laid out by
    // kweb (`ruby.rs` in the layout crate).
    stylo_static_prefs::set_pref!("layout.css.ruby.enabled", true);
    // `@font-palette-values` (the `font-palette` property needs no switch): the layers
    // of a colour font are drawn in the palette's colours
    // (`servo-layout`'s `display_list/color_glyphs.rs`).
    stylo_static_prefs::set_pref!("layout.css.font-palette.enabled", true);
    // `::first-line`: the first line of a block in a style of its own, which kweb's
    // inline layout does (`flow/inline/first_line.rs`).
    stylo_static_prefs::set_pref!("layout.css.first-line.enabled", true);
    // `initial-letter`: a first letter that is sunk into the lines after it or raised
    // above them, which kweb's layout makes a float of a size it works out.
    stylo_static_prefs::set_pref!("layout.css.initial-letter.enabled", true);
    // `appearance`: with `none` a check box or a radio button is not drawn by the
    // engine's own style sheet (`@-servo-native-appearance` in `servo.css`).
    stylo_static_prefs::set_pref!("layout.css.appearance.enabled", true);
    // `offset-path: url(#shape)`: motion along a shape of SVG in the document, which
    // kweb's layout looks up.
    stylo_static_prefs::set_pref!("layout.css.motion-path-url.enabled", true);
    // `text-autospace`: ideographs set a little apart from letters and digits of other
    // writing beside them, in kweb's shaping.
    stylo_static_prefs::set_pref!("layout.css.text-autospace.enabled", true);
    stylo_static_prefs::set_pref!("layout.css.at-scope.enabled", true);
    stylo_static_prefs::set_pref!("layout.css.starting-style-at-rules.enabled", true);

    let mut protocols = servo::protocol_handler::ProtocolRegistry::default();
    // PDF documents, with pdf.js (`pdf.rs`).
    if crate::pdf::available() && !config.pdf_viewer_off {
        let handler: crate::SchemeHandler = std::sync::Arc::new(crate::pdf::answer);
        if let Err(error) = protocols.register(crate::pdf::SCHEME, OwnScheme(handler)) {
            log::warn!("kweb: the scheme for PDF documents could not be registered: {error:?}");
        } else {
            script::set_pdf_viewer(Some(crate::pdf::viewer_page()));
        }
    }
    // The documents painted for SVG pictures' `<foreignObject>`s (`foreign.rs`).
    {
        let handler: crate::SchemeHandler = std::sync::Arc::new(crate::foreign::answer);
        if let Err(error) = protocols.register(crate::foreign::SCHEME, OwnScheme(handler)) {
            log::warn!("kweb: the scheme for <foreignObject> painting could not be registered: {error:?}");
        }
    }
    for (scheme, handler) in &config.schemes {
        if let Err(error) = protocols.register(scheme, OwnScheme(handler.clone())) {
            log::warn!("kweb: the scheme {scheme} could not be registered: {error:?}");
        }
    }
    // The private pages' storage, in a folder of kweb's that goes with the engine
    // (`private_storage.rs`).
    if let Some(folder) = crate::private_storage::claim(&std::env::temp_dir()) {
        // (The Cache API's of private views too: servo-script's `cache_api`.)
        script::opfs::set_private_root(Some(folder.clone()));
        servo::set_private_storage_folder(folder);
    }
    let servo = ServoBuilder::default().opts(opts).preferences(preferences).protocol_registry(protocols).event_loop_waker(Box::new(Waker(waker))).build();
    let _ = crate::PANIC_LOGGER.set(Box::new(servo.constellation_logger()));
    for name in &config.enable {
        servo.set_preference(name, PrefValue::Bool(true));
    }

    let core = Rc::new(Core { config, tx, pages: RefCell::new(HashMap::new()), asked: RefCell::new(HashMap::new()) });
    servo.set_delegate(Rc::new(OfNoView(core.clone())));

    let faults = Faults::default();
    while let Ok(first) = rx.recv() {
        // Take all that has piled up before letting Servo work: a burst of pointer moves
        // or wake-ups costs one turn, not one each.
        let mut cmd = Some(first);
        while let Some(c) = cmd {
            match c {
                Cmd::Wake => {}
                Cmd::Decided(id, verdict) => {
                    let asked = core.asked.borrow_mut().remove(&id);
                    if let Some((load, shared)) = asked {
                        decided(load, verdict, shared.as_deref());
                    }
                }
                Cmd::Shutdown(done) => {
                    core.asked.borrow_mut().clear();
                    // (Downloads on their way no longer hold their script threads.)
                    script::downloads::shut_down();
                    crate::downloads::shut_down();
                    // The pages go first, then Servo, and only then what they painted on:
                    // Servo still uses the surfaces while it winds down.
                    let pages: Vec<Page> = core.pages.borrow_mut().drain().map(|(_, page)| page).collect();
                    for page in &pages {
                        dismiss_dialogs(&page.webview, &page.controls, &page.shared);
                    }
                    let surfaces: Vec<_> = pages.into_iter().map(|page| page.context).collect();
                    servo.spin_event_loop();
                    drop(servo);
                    drop(surfaces);
                    if let Some(dir) = &scratch {
                        let _ = std::fs::remove_dir_all(dir);
                    }
                    crate::private_storage::release();
                    let _ = done.send(());
                    return;
                }
                Cmd::MemoryReport(path) => memory_report(&servo, path),
                Cmd::ClearData => {
                    let sites = servo.site_data_manager();
                    sites.clear_cookies(None);
                    let all = StorageType::all();
                    let names: Vec<String> = sites.site_data(all).iter().map(|s| s.name()).collect();
                    let names: Vec<&str> = names.iter().map(String::as_str).collect();
                    sites.clear_site_data(&names, all);
                    servo.network_manager().clear_cache();
                }
                Cmd::Clear { cookies_and_storage, cache } => {
                    let sites = servo.site_data_manager();
                    if cookies_and_storage {
                        sites.clear_cookies(None);
                        let all = StorageType::all();
                        let names: Vec<String> = sites.site_data(all).iter().map(|s| s.name()).collect();
                        let names: Vec<&str> = names.iter().map(String::as_str).collect();
                        sites.clear_site_data(&names, all);
                        script::opfs::clear(None);
                    }
                    if cache {
                        servo.network_manager().clear_cache();
                    }
                }
                Cmd::ClearContainer { name, cookies_and_storage, cache } => {
                    if cookies_and_storage {
                        script::opfs::clear(Some(&name));
                    }
                    if !servo.site_data_manager().clear_container(&name, cookies_and_storage, cache) {
                        if let Some(profile) = &core.config.profile_dir {
                            crate::Engine::clear_stored(&crate::Engine::container_dir(profile, &name), cookies_and_storage, cache);
                        }
                    }
                }
                Cmd::SetCookies(cookies) => {
                    let sites = servo.site_data_manager();
                    let mut set = 0;
                    for (url, line) in cookies {
                        let (Ok(url), Ok(cookie)) = (Url::parse(&url), cookie::Cookie::parse(line)) else { continue };
                        sites.set_cookie_for_url(url, cookie.into_owned(), None);
                        set += 1;
                    }
                    log::info!("kweb: {set} cookies put into the jar");
                }
                Cmd::Cookies(reply) => {
                    let _ = reply.send(servo.site_data_manager().all_cookies());
                }
                Cmd::ForgetCookie { domain, path, name } => {
                    servo.site_data_manager().forget_cookie(&domain, &path, &name);
                }
                Cmd::ClearSites(hosts) => {
                    let sites = servo.site_data_manager();
                    let all = StorageType::all();
                    // A site of the host's (its own, or one it is under), or one under it.
                    let matches = |site: &str| {
                        hosts.iter().any(|host| {
                            let host = host.trim_start_matches('.');
                            site == host || host.ends_with(&format!(".{site}")) || site.ends_with(&format!(".{host}"))
                        })
                    };
                    let known: Vec<String> = sites.site_data(all).iter().map(|s| s.name()).collect();
                    let names: Vec<String> = known.iter().filter(|name| matches(name)).cloned().collect();
                    log::debug!("kweb: forgetting the data of {names:?} (asked for {hosts:?}; there is data of {known:?})");
                    let names: Vec<&str> = names.iter().map(String::as_str).collect();
                    if !names.is_empty() {
                        sites.clear_site_data(&names, all);
                    }
                    // (The origin private file system's files, by the same sites.)
                    script::opfs::clear_sites(&|host: &str| matches(net_traits::pub_domains::reg_suffix(host)) || matches(host));
                }
                Cmd::NewView { id, shared, width, height, scale, url, dark, private, container, foreign } => {
                    let told = shared.clone();
                    let opened =
                        guarded(&faults, "opening a view", || core.open(&servo, id, shared, width, height, scale, &url, dark, private, container, foreign));
                    if opened.is_none() {
                        told.push(Event::PaintingLost("the view could not be opened".into()));
                    }
                }
                Cmd::View(id, ViewCmd::Close) => {
                    let closed = core.pages.borrow_mut().remove(&id);
                    let close = |page: Page| {
                        // (Its script may stand in a dialog, or be caught in a loop of them:
                        // its thread, which other pages may be on, would never end.)
                        dismiss_dialogs(&page.webview, &page.controls, &page.shared);
                        script::refuse_dialogs(page.webview.id(), false);
                        script::view_sound::set_view_muted(page.webview.id(), false);
                        watch_network(page.webview.id(), None);
                        crate::locating::forget(page.webview.id());
                        servo::view_places::forget(page.webview.id());
                        // The last private view: what private browsing kept goes with it.
                        if page.private && !core.pages.borrow().values().any(|other| other.private) {
                            servo.site_data_manager().clear_private_data();
                            script::opfs::clear_private();
                        }
                    };
                    if let Some(page) = closed {
                        guarded(&faults, "closing a view", || close(page));
                    }
                }
                Cmd::View(id, cmd) => {
                    if test_fault(&cmd, "kweb-test-engine-end") {
                        panic!("kweb-test-engine-end");
                    }
                    let page =
                        core.pages.borrow().get(&id).map(|p| (p.webview.clone(), p.context.clone(), p.shared.clone(), p.controls.clone(), p.waits.clone()));
                    if let Some((webview, context, shared, controls, waits)) = page {
                        guarded(&faults, "a view", || view_command(&webview, &context, &shared, &controls, &waits, cmd));
                    }
                }
            }
            cmd = rx.try_recv().ok();
        }
        guarded(&faults, "the engine's turn", || servo.spin_event_loop());
    }
}

impl Core {
    /// Asks the embedder what becomes of a request, and has it done.
    fn ask(&self, load: WebResourceLoad, page: &str, view: u64, private: bool, shared: Option<Arc<Shared>>) {
        // (One the page's own policy refuses isn't sent: told of, with nothing to decide. No
        // one waits for an answer.)
        if load.request().is_refused {
            if let Some(shared) = &shared {
                told(load.request(), true, shared);
            }
            return;
        }
        let Some(filter) = self.config.request_filter.as_ref() else {
            return decided(load, crate::Verdict::Allow, shared.as_deref());
        };
        let request = load.request();
        let referrer = request.referrer_url.as_ref().map(|u| u.as_str().to_owned());
        let decision = filter(&Request {
            page,
            url: request.url.as_str(),
            method: request.method.as_str(),
            referrer: referrer.as_deref(),
            destination: request.destination.as_str(),
            main_frame: request.is_for_main_frame,
            asked_by: &request.asked_by,
            from_frame: request.from_frame,
            websocket: request.is_websocket,
            beacon: request.is_beacon,
            view,
            private,
        });
        match decision {
            crate::Decision::Now(verdict) => decided(load, verdict, shared.as_deref()),
            crate::Decision::Later(find_out) => {
                let id = crate::next_id();
                self.asked.borrow_mut().insert(id, (load, shared));
                // (Told also if finding out fails: the request goes on as asked then, as
                // one whose load is dropped does.)
                struct Tell(u64, Sender<Cmd>, Option<crate::Verdict>);
                impl Drop for Tell {
                    fn drop(&mut self) {
                        let _ = self.1.send(Cmd::Decided(self.0, self.2.take().unwrap_or(crate::Verdict::Allow)));
                    }
                }
                let tell = Tell(id, self.tx.clone(), None);
                crate::asking::later(Box::new(move || {
                    let mut tell = tell;
                    tell.2 = Some(find_out());
                    drop(tell);
                }));
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn open(
        self: &Rc<Self>,
        servo: &Servo,
        id: u64,
        shared: Arc<Shared>,
        width: u32,
        height: u32,
        scale: f32,
        url: &str,
        dark: Option<bool>,
        private: bool,
        container: Option<String>,
        foreign: bool,
    ) {
        // (A view painting a picture's `<foreignObject>` is read back, never shown: on the
        // graphics card of its own if it can be.)
        let painting = match self.config.painting {
            Painting::GpuShared(_) if foreign => Painting::Gpu,
            painting => painting,
        };
        let Some((context, handoff)) = new_context(width, height, painting) else {
            shared.push(Event::Crashed("kweb could not make a surface to paint on".into()));
            return;
        };
        let context = crate::clock::Clocked::wrap(context, shared.clone());
        *shared.gpu.lock().unwrap_or_else(|e| e.into_inner()) = handoff.clone();
        let controls = Controls::default();
        let waits = Waits::default();
        let delegate = Rc::new(Delegate {
            id,
            core: self.clone(),
            shared: shared.clone(),
            context: context.clone(),
            handoff,
            wanted: Cell::new(true),
            controls: controls.clone(),
            waits: waits.clone(),
            foreign,
        });
        let mut builder = WebViewBuilder::new(servo, context.clone())
            .hidpi_scale_factor(Scale::new(scale))
            .delegate(delegate)
            .clipboard_delegate(Rc::new(ClipboardBridge(self.config.clipboard.clone(), shared.clone())))
            .geolocation_delegate(Rc::new(crate::locating::Delegate(shared.clone())))
            .private(private)
            .container(container);
        // Given to the builder: a load asked for right after the view is made can get lost.
        match Url::parse(url) {
            Ok(url) => builder = builder.url(url),
            Err(error) => log::warn!("kweb: not an address: {url} ({error})"),
        }
        let webview = builder.build();
        let _ = shared.webview_id.set(webview.id());
        if let Some(dark) = dark {
            webview.notify_theme_change(if dark { Theme::Dark } else { Theme::Light });
        }
        // (A view painting a picture takes no focus from the browser's pages.)
        if !foreign {
            webview.set_focused(true);
            crate::downloads::register_view(webview.id(), &shared);
        }
        self.pages.borrow_mut().insert(id, Page { webview, context, shared, controls, waits, private });
    }
}

/// Says of a request to its view's embedder.
fn told(request: &servo::WebResourceRequest, blocked: bool, shared: &Shared) {
    shared.push(Event::Request {
        url: request.url.as_str().to_owned(),
        method: request.method.as_str().to_owned(),
        kind: request.destination.as_str().to_owned(),
        main_frame: request.is_for_main_frame,
        blocked,
    });
}

/// Does with a request what was decided, and says so to its view's embedder.
fn decided(load: WebResourceLoad, verdict: crate::Verdict, shared: Option<&Shared>) {
    let request = load.request();
    let main_frame = request.is_for_main_frame;
    let url = request.url.clone().into_url();
    if let Some(shared) = shared {
        told(request, matches!(verdict, crate::Verdict::Block | crate::Verdict::Divert(_)), shared);
    }
    let (to, headers) = match verdict {
        // A load that is dropped goes on as asked.
        crate::Verdict::Allow => return,
        crate::Verdict::Block => return load.intercept(WebResourceResponse::new(url)).cancel(),
        crate::Verdict::Divert(to) => {
            load.intercept(WebResourceResponse::new(url)).cancel();
            if let (true, Some(shared)) = (main_frame, shared) {
                shared.push(Event::Diverted(to));
            }
            return;
        }
        crate::Verdict::Respond { mime, body } => {
            let mut answer = WebResourceResponse::new(url);
            if let Ok(kind) = http::HeaderValue::from_str(&mime) {
                answer.headers.insert(http::header::CONTENT_TYPE, kind);
            }
            let mut intercepted = load.intercept(answer);
            intercepted.send_body_data(body);
            return intercepted.finish();
        }
        crate::Verdict::Rewrite(to) => (Some(to), Vec::new()),
        crate::Verdict::Change { url, headers } => (url, headers),
    };
    // (servo-net's request_interceptor.rs takes this answer as "go there instead", "with
    // these headers".)
    let mut answer = WebResourceResponse::new(url.clone()).status_code(http::StatusCode::TEMPORARY_REDIRECT);
    for (name, value) in headers {
        match (http::HeaderName::try_from(name.as_str()), http::HeaderValue::from_str(&value)) {
            (Ok(name), Ok(value)) if name != http::header::LOCATION => drop(answer.headers.insert(name, value)),
            _ => log::debug!("kweb: not a header to send: {name}"),
        }
    }
    if let Some(to) = to {
        let Ok(location) = http::HeaderValue::from_str(&to) else {
            return load.intercept(WebResourceResponse::new(url)).cancel();
        };
        answer.headers.insert(http::header::LOCATION, location);
    }
    answer.headers.insert("kweb-rewrite", http::HeaderValue::from_static("1"));
    load.intercept(answer).finish();
}

/// A view's rendering context, as `painting` asks if it can be had: on the graphics card
/// sharing textures with the window, on the graphics card alone, or on the CPU. A way
/// that failed once is not tried again (each view would wait for it to fail).
fn new_context(width: u32, height: u32, painting: Painting) -> Option<(Rc<dyn RenderingContext>, Option<Arc<crate::gpu::Handoff>>)> {
    thread_local! {
        static FAILED_SHARED: Cell<bool> = const { Cell::new(false) };
        static FAILED_GPU: Cell<bool> = const { Cell::new(false) };
    }
    let size = PhysicalSize::new(width.max(1), height.max(1));
    if let Painting::GpuShared(share) = painting {
        if !FAILED_SHARED.get() {
            match crate::gpu::GpuContext::new(size, Some(share)) {
                Ok(context) => {
                    let _ = context.make_current();
                    let handoff = context.handoff();
                    return Some((Rc::new(context), handoff));
                }
                Err(error) => {
                    log::warn!("kweb: no painting shared with the window ({error:?}); painting on the graphics card alone");
                    FAILED_SHARED.set(true);
                }
            }
        }
    }
    if matches!(painting, Painting::Gpu | Painting::GpuShared(_)) && !FAILED_GPU.get() {
        match crate::gpu::GpuContext::new(size, None) {
            Ok(context) => {
                let _ = context.make_current();
                return Some((Rc::new(context), None));
            }
            Err(error) => {
                log::warn!("kweb: no painting on the graphics card ({error:?}); painting in software");
                FAILED_GPU.set(true);
            }
        }
    }
    // (Servo's context on the CPU sets LIBGL_ALWAYS_SOFTWARE for the whole process.)
    match crate::gpu::with_environment_kept(|| SoftwareRenderingContext::new(size)) {
        Ok(context) => {
            let _ = context.make_current();
            Some((Rc::new(context), None))
        }
        Err(error) => {
            log::error!("kweb: no rendering context: {error:?}");
            None
        }
    }
}

/// (kweb) How long a page's script thread must have been busy for a Stop or Reload to
/// end its script.
const BUSY_FOR_STOP: std::time::Duration = std::time::Duration::from_millis(500);

/// The longest text of a page's dialog that is handed on, in characters (Chromium cuts
/// them too): a page can say as much as it likes, and a window would have to lay it out.
const DIALOG_TEXT: usize = 10_000;

/// Closes the dialogs the view's page waits in (there is one, if any), as if the user had
/// said no, and has what is shown for them closed.
fn close_dialogs(controls: &Controls, shared: &Shared) {
    let open: Vec<_> = controls.borrow_mut().extract_if(|_, control| matches!(control, EmbedderControl::SimpleDialog(_))).collect();
    for (id, _) in &open {
        shared.push(Event::ControlClosed(*id));
    }
    // (Dropped, they answer the page.)
}

/// The page is being left, stopped or loaded again by the user: if its script waits in a
/// dialog, the dialog is closed and the script ended, which might else go on to the next
/// dialog, and the next, with its thread hearing nothing of what the user asked for. (The
/// same where the user would have no more dialogs: the script may go round without them.)
fn dismiss_dialogs(webview: &WebView, controls: &Controls, shared: &Shared) {
    let open = controls.borrow().values().any(|control| matches!(control, EmbedderControl::SimpleDialog(_)));
    if open || script::dialogs_refused(webview.id()) {
        script::stop_busy_script(webview.id(), if open { std::time::Duration::ZERO } else { BUSY_FOR_STOP });
        close_dialogs(controls, shared);
    }
}

/// (Test hooks, with KWEB_TEST_PANIC: addresses that are a fault of the engine's.)
fn test_fault(cmd: &ViewCmd, name: &str) -> bool {
    matches!(cmd, ViewCmd::Load(url) if url.contains(name)) && std::env::var_os("KWEB_TEST_PANIC").is_some()
}

fn view_command(webview: &WebView, context: &Rc<dyn RenderingContext>, shared: &Arc<Shared>, controls: &Controls, waits: &Waits, cmd: ViewCmd) {
    if test_fault(&cmd, "kweb-test-engine-fault") {
        panic!("kweb-test-engine-fault");
    }
    let at = |x: f32, y: f32| DevicePoint::new(x, y).into();
    if matches!(cmd, ViewCmd::Load(_) | ViewCmd::Reload | ViewCmd::Stop | ViewCmd::GoBack | ViewCmd::GoForward) {
        dismiss_dialogs(webview, controls, shared);
        // (What was waited for is not any more.)
        let waiting = std::mem::take(&mut *waits.borrow_mut());
        for (id, waiting) in waiting {
            shared.push(Event::ControlClosed(id));
            // ("Leave this page?": not by a reload's way, which asks anew, or a stop's.)
            if let (Waiting::Leave(request), ViewCmd::Reload | ViewCmd::Stop) = (waiting, &cmd) {
                request.deny();
            }
        }
        // (Servo tells nothing as a page that is loaded again or was kept for Back begins.)
        if !matches!(cmd, ViewCmd::Stop) {
            shared.dialog_shown.store(false, Ordering::Relaxed);
        }
    }
    match cmd {
        ViewCmd::Load(url) => match Url::parse(&url) {
            Ok(url) => {
                // (Until it has its page: a Reload meanwhile asks for it again.)
                *shared.navigating.lock().unwrap_or_else(|e| e.into_inner()) = matches!(url.scheme(), "http" | "https").then(|| url.as_str().to_owned());
                webview.load(url)
            }
            Err(error) => log::warn!("kweb: not an address: {url} ({error})"),
        },
        // (A page whose script keeps its thread busy hears nothing until it is ended: see
        // `script::stop_busy_script`. Half a second: a turn of a busy page's own work,
        // not a caught one, is shorter.)
        ViewCmd::Reload => {
            script::stop_busy_script(webview.id(), BUSY_FOR_STOP);
            let navigating = shared.navigating.lock().unwrap_or_else(|e| e.into_inner()).clone();
            match navigating.and_then(|url| Url::parse(&url).ok()) {
                // The page waited for, afresh, in place of the request on its way (work.txt
                // 2026-12-12: a page still loading could not be reloaded).
                Some(url) => webview.load(url),
                None => webview.reload(),
            }
        }
        ViewCmd::Stop => {
            script::stop_busy_script(webview.id(), BUSY_FOR_STOP);
            shared.navigating.lock().unwrap_or_else(|e| e.into_inner()).take();
            webview.stop();
        }
        ViewCmd::GoBack => {
            nav_trace(format_args!("Back from Kite (can go back: {})", webview.can_go_back()));
            if webview.can_go_back() {
                webview.go_back(1);
            }
        }
        ViewCmd::GoForward => {
            nav_trace(format_args!("Forward from Kite (can go forward: {})", webview.can_go_forward()));
            if webview.can_go_forward() {
                webview.go_forward(1);
            }
        }
        ViewCmd::Resize(width, height, scale) => {
            if webview.hidpi_scale_factor().get() != scale {
                webview.set_hidpi_scale_factor(Scale::new(scale));
            }
            let _ = context.make_current();
            webview.resize(PhysicalSize::new(width, height));
        }
        ViewCmd::Place(x, y) => servo::view_places::set(webview.id(), x, y),
        ViewCmd::MouseMove(x, y) => {
            shared.drags.lock().unwrap_or_else(|e| e.into_inner()).pointer = (x, y);
            webview.notify_input_event(InputEvent::MouseMove(MouseMoveEvent::new(at(x, y))));
        }
        ViewCmd::MouseButton(x, y, button, down) => {
            // A drag played within the view: letting go of the left button drops it.
            let in_view = if matches!(button, Button::Left) && !down { shared.drags.lock().unwrap_or_else(|e| e.into_inner()).in_view.take() } else { None };
            if in_view.is_some() {
                script::drags::drag_dropped(webview.id());
            }
            let button = match button {
                Button::Left => MouseButton::Primary,
                Button::Middle => MouseButton::Auxiliary,
                Button::Right => MouseButton::Secondary,
                Button::Back => MouseButton::Back,
                Button::Forward => MouseButton::Forward,
            };
            let action = if down { MouseButtonAction::Down } else { MouseButtonAction::Up };
            webview.notify_input_event(InputEvent::MouseButton(MouseButtonEvent::new(action, button, at(x, y))));
            if let Some(id) = in_view {
                // (What the page under the drop made of it is what was done.)
                script::drags::drag_source_ended(id, "none");
            }
        }
        ViewCmd::MouseLeft => {
            webview.notify_input_event(InputEvent::MouseLeftViewport(MouseLeftViewportEvent::default()));
        }
        ViewCmd::DragEnter { x, y, source, items, effect_allowed, proposed } => {
            shared.drags.lock().unwrap_or_else(|e| e.into_inner()).pointer = (x, y);
            let items = items
                .into_iter()
                .map(|item| match item {
                    crate::DragData::Text { mime, data } => script::drags::DragItem::Text { type_: mime, data },
                    crate::DragData::File(path) => script::drags::DragItem::File {
                        name: path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default(),
                        type_: mime_guess::from_path(&path).first().map(|mime| mime.to_string()).unwrap_or_default(),
                        path,
                    },
                })
                .collect();
            script::drags::drag_over(webview.id(), script::drags::Incoming { source, items, effect_allowed });
            script::drags::drag_proposed(webview.id(), &proposed);
            webview.notify_input_event(InputEvent::MouseMove(MouseMoveEvent::new(at(x, y))));
        }
        ViewCmd::DragMove(x, y, proposed) => {
            shared.drags.lock().unwrap_or_else(|e| e.into_inner()).pointer = (x, y);
            script::drags::drag_proposed(webview.id(), &proposed);
            webview.notify_input_event(InputEvent::MouseMove(MouseMoveEvent::new(at(x, y))));
        }
        ViewCmd::DragLeave => {
            script::drags::drag_left(webview.id());
            webview.notify_input_event(InputEvent::MouseLeftViewport(MouseLeftViewportEvent::default()));
        }
        ViewCmd::DragDrop(x, y) => {
            {
                let mut drags = shared.drags.lock().unwrap_or_else(|e| e.into_inner());
                drags.pointer = (x, y);
                drags.dropped_here = true;
            }
            // The drop is the release of the button, to the page under it.
            script::drags::drag_dropped(webview.id());
            webview.notify_input_event(InputEvent::MouseButton(MouseButtonEvent::new(MouseButtonAction::Up, MouseButton::Primary, at(x, y))));
        }
        ViewCmd::DragEnd(id, operation) => {
            let (dropped_here, (x, y)) = {
                let mut drags = shared.drags.lock().unwrap_or_else(|e| e.into_inner());
                (std::mem::take(&mut drags.dropped_here), drags.pointer)
            };
            script::drags::drag_source_ended(id, &operation);
            // The button that began the drag was let go where the view did not hear of
            // it (the desktop had the pointer): it is told now, and the page is not.
            if !dropped_here {
                webview.notify_input_event(InputEvent::MouseButton(MouseButtonEvent::new(MouseButtonAction::Up, MouseButton::Primary, at(x, y))));
            }
        }
        ViewCmd::Wheel { x, y, dx, dy, lines } => {
            let mode = if lines { WheelMode::DeltaLine } else { WheelMode::DeltaPixel };
            let delta = WheelDelta { x: dx, y: dy, z: 0.0, mode };
            webview.notify_input_event(InputEvent::Wheel(WheelEvent::new(delta, at(x, y), Default::default())));
        }
        ViewCmd::Touch { id, phase, x, y } => {
            let kind = match phase {
                crate::TouchPhase::Down => TouchEventType::Down,
                crate::TouchPhase::Move => TouchEventType::Move,
                crate::TouchPhase::Up => TouchEventType::Up,
                crate::TouchPhase::Cancel => TouchEventType::Cancel,
            };
            webview.notify_input_event(InputEvent::Touch(TouchEvent::new(kind, TouchId(id), at(x, y), TouchPointerType::Touch)));
        }
        ViewCmd::Key(key) => {
            // A drag played within the view: Escape gives it up, and is not the page's key.
            if key.key == servo::Key::Named(servo::NamedKey::Escape) {
                let mut drags = shared.drags.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(id) = if key.down { drags.in_view.take() } else { None } {
                    drop(drags);
                    script::drags::drag_left(webview.id());
                    script::drags::drag_source_ended(id, "none");
                    return;
                }
            }
            let state = if key.down { servo::KeyState::Down } else { servo::KeyState::Up };
            let event = KeyboardEvent::new_without_event(state, key.key, key.code, key.location, key.modifiers, key.repeat, false);
            webview.notify_input_event(InputEvent::Keyboard(event));
        }
        ViewCmd::AnswerPermission(id, granted) if id & CAPTURE_QUESTIONS != 0 => script::capture::answer(id & !CAPTURE_QUESTIONS, granted),
        ViewCmd::AnswerPermission(id, granted) => {
            let waiting = waits.borrow_mut().remove(&id);
            if let (Some(Waiting::Permission(request)), true) = (waiting, granted) {
                request.allow();
            }
        }
        ViewCmd::Located(place) => crate::locating::tell(webview.id(), place),
        ViewCmd::AnswerSignIn(id, login) => {
            let waiting = waits.borrow_mut().remove(&id);
            // (Dropped, it is answered no.)
            if let (Some(Waiting::SignIn(request)), Some((name, password))) = (waiting, login) {
                request.authenticate(name, password);
            }
        }
        ViewCmd::Mute(muted) => script::view_sound::set_view_muted(webview.id(), muted),
        ViewCmd::Compose { text, caret, target } => {
            webview.notify_input_event(InputEvent::Ime(servo::ImeEvent::Preedit { text, caret, target }));
        }
        ViewCmd::CommitText(text) => {
            webview.notify_input_event(InputEvent::Ime(servo::ImeEvent::Commit(text)));
        }
        ViewCmd::FinishComposing => {
            webview.notify_input_event(InputEvent::Ime(servo::ImeEvent::Finish));
        }
        ViewCmd::Edit(edit) => {
            let event = match edit {
                Edit::Copy => InputEvent::EditingAction(ClipboardAction::Copy),
                Edit::Cut => InputEvent::EditingAction(ClipboardAction::Cut),
                Edit::Paste => InputEvent::EditingAction(ClipboardAction::Paste),
                Edit::PasteAsText => InputEvent::EditingAction(ClipboardAction::PasteAsText),
                Edit::Undo => InputEvent::Undo { redo: false },
                Edit::Redo => InputEvent::Undo { redo: true },
            };
            webview.notify_input_event(event);
        }
        ViewCmd::Focus(focused) => webview.set_focused(focused),
        ViewCmd::Visible(visible) => {
            if visible {
                webview.show()
            } else {
                webview.hide()
            }
        }
        ViewCmd::Zoom(zoom) => webview.set_page_zoom(zoom),
        ViewCmd::Device { user_agent, touch } => net_traits::user_agents::set_device(webview.id(), Some(net_traits::user_agents::Device { user_agent, touch })),
        ViewCmd::Dark(dark) => webview.notify_theme_change(if dark { Theme::Dark } else { Theme::Light }),
        ViewCmd::ForcedDark(on) => webview.set_forced_dark(on),
        ViewCmd::Evaluate(id, script) => {
            let shared = shared.clone();
            webview.evaluate_javascript(script, move |result| {
                let result = result.map(|value| json(&value)).map_err(|error| format!("{error:?}"));
                shared.push(Event::Evaluated { id, result });
            });
        }
        ViewCmd::ExitFullScreen => webview.exit_fullscreen(),
        ViewCmd::AnswerMenu(id, action) => {
            log::debug!("kweb: control {id} answered: {action:?}");
            // (Taken out before it is answered: answering can bring the next one.)
            let control = controls.borrow_mut().remove(&id);
            if let Some(EmbedderControl::ContextMenu(menu)) = control {
                match action {
                    Some(MenuAction::Cut) => menu.select(ContextMenuAction::Cut),
                    Some(MenuAction::Copy) => menu.select(ContextMenuAction::Copy),
                    Some(MenuAction::Paste) => menu.select(ContextMenuAction::Paste),
                    Some(MenuAction::PasteAsText) => menu.select(ContextMenuAction::PasteAsText),
                    Some(MenuAction::SelectAll) => menu.select(ContextMenuAction::SelectAll),
                    Some(MenuAction::MediaPlayPause) => menu.select(ContextMenuAction::ToggleMediaPlayPause),
                    Some(MenuAction::MediaLoop) => menu.select(ContextMenuAction::ToggleMediaLoop),
                    Some(MenuAction::PictureInPicture) => menu.select(ContextMenuAction::TogglePictureInPicture),
                    Some(MenuAction::MediaControls) => menu.select(ContextMenuAction::ToggleMediaControls),
                    Some(MenuAction::Replace(word)) => menu.select(ContextMenuAction::ReplaceMisspelledWord(word)),
                    Some(MenuAction::Undo) => menu.select(ContextMenuAction::Undo),
                    Some(MenuAction::Redo) => menu.select(ContextMenuAction::Redo),
                    None => menu.dismiss(),
                }
            }
        }
        ViewCmd::AnswerSelect(id, options) => {
            let control = controls.borrow_mut().remove(&id);
            if let Some(EmbedderControl::SelectElement(mut select)) = control {
                if let Some(options) = options {
                    select.select(options);
                }
                select.submit();
            }
        }
        ViewCmd::AnswerPick(id, value) => {
            // A date or time input's (the script side waits for it) or a colour's.
            let date_pick = date_picks().lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
            if let Some(date_pick) = date_pick {
                script::pickers::answer_picker(date_pick, value);
            } else if let Some(EmbedderControl::ColorPicker(mut picker)) = controls.borrow_mut().remove(&id) {
                let color = value.as_deref().and_then(|value| {
                    let hex = value.strip_prefix('#').filter(|hex| hex.len() == 6)?;
                    let part = |at: usize| u8::from_str_radix(hex.get(at..at + 2)?, 16).ok();
                    Some(servo::RgbColor { red: part(0)?, green: part(2)?, blue: part(4)? })
                });
                if color.is_some() {
                    picker.select(color);
                    picker.submit();
                }
            }
        }
        ViewCmd::AnswerDialog { id, accepted, text, no_more } => {
            // (Not held while it is answered: the answer can bring the next thing to wait for.)
            let waiting = waits.borrow_mut().remove(&id);
            if let Some(Waiting::Leave(request)) = waiting {
                if accepted {
                    request.allow();
                } else {
                    request.deny();
                }
                return;
            }
            let control = controls.borrow_mut().remove(&id);
            if let Some(EmbedderControl::SimpleDialog(dialog)) = control {
                // (Said before the page goes on, which may be to its next one.)
                if no_more {
                    script::refuse_dialogs(webview.id(), true);
                }
                match dialog {
                    // (Accepted, it is answered by `ViewCmd::Print`.)
                    SimpleDialog::Print(_) => {}
                    SimpleDialog::Prompt(mut prompt) if accepted => {
                        prompt.set_current_value(&text);
                        prompt.confirm();
                    }
                    dialog if accepted => dialog.confirm(),
                    dialog => dialog.dismiss(),
                }
            }
        }
        ViewCmd::AnswerClipboardRead(id, allowed) => answer_page_read(id, allowed),
        ViewCmd::Print { asked, settings, path } => print(webview, shared, controls, asked, settings, path),
        ViewCmd::AnswerFiles(id, paths) => {
            let control = controls.borrow_mut().remove(&id);
            if let Some(EmbedderControl::FilePicker(mut picker)) = control {
                match paths {
                    Some(paths) => {
                        picker.select(&paths);
                        picker.submit();
                    }
                    None => picker.dismiss(),
                }
            }
        }
        ViewCmd::WatchNetwork(watch) => watch_network(webview.id(), watch.then(|| shared.clone())),
        ViewCmd::Close => {}
    }
}

/// The longest a page is waited for to be laid out and written.
const PRINT_WAIT: std::time::Duration = std::time::Duration::from_secs(120);

/// Has the page written to a file as a PDF: by its script thread, for a job whose file comes
/// out on another thread.
fn print(webview: &WebView, shared: &Arc<Shared>, controls: &Controls, asked: Option<u64>, settings: crate::PrintSettings, path: std::path::PathBuf) {
    let (job, file) = kweb_print::add(settings);
    match asked {
        Some(id) => {
            let control = controls.borrow_mut().remove(&id);
            match control {
                Some(EmbedderControl::SimpleDialog(SimpleDialog::Print(dialog))) => dialog.print(job),
                // (The page has gone meanwhile. Let go of, the job says so.)
                _ => drop(kweb_print::take(job)),
            }
        }
        None => webview.evaluate_javascript(format!("{}{job}", script::printing::PRINT), move |result| {
            if result.is_err() {
                drop(kweb_print::take(job));
            }
        }),
    }
    let shared = shared.clone();
    let write = move || {
        let error = match file.recv_timeout(PRINT_WAIT) {
            Ok(Ok(pdf)) => std::fs::write(&path, pdf).err().map(|error| error.to_string()),
            Ok(Err(error)) => Some(error),
            Err(_) => Some("the page is not there any more".into()),
        };
        if let Some(error) = &error {
            log::warn!("kweb: a page could not be printed: {error}");
        }
        shared.push(Event::Printed { path, error });
    };
    if let Err(error) = std::thread::Builder::new().name("kweb-print-file".into()).spawn(write) {
        log::error!("kweb: no thread to print on: {error}");
    }
}

/// The pickers of date and time inputs that are waited for: kweb's number of each
/// (`PickRequest::id`) and the script side's (`script::pickers`).
fn date_picks() -> &'static std::sync::Mutex<HashMap<u64, u64>> {
    static PICKS: std::sync::OnceLock<std::sync::Mutex<HashMap<u64, u64>>> = std::sync::OnceLock::new();
    PICKS.get_or_init(Default::default)
}

/// The views whose requests are told to them (`View::watch_network`).
static WATCHED: std::sync::Mutex<Vec<(servo::WebViewId, Arc<Shared>)>> = std::sync::Mutex::new(Vec::new());

/// The network code's one function for it, set when the first view asks (or at start,
/// for `KWEB_NET_LOG`).
fn set_network_observer() {
    static SET: std::sync::Once = std::sync::Once::new();
    SET.call_once(|| {
        net::kweb_observer::set_observer(Box::new(|observed| {
            use net::kweb_observer::Observed;
            net_log(&observed);
            let webview = match &observed {
                Observed::Answered(answered) => answered.webview,
                Observed::Cached { answer, .. } => answer.webview,
                Observed::Finished { webview, .. } | Observed::Failed { webview, .. } => *webview,
            };
            let shared = WATCHED.lock().ok().and_then(|watched| watched.iter().find(|(id, _)| Some(*id) == webview).map(|(_, shared)| shared.clone()));
            if let Some(shared) = shared {
                shared.push(Event::Network(observed));
            }
        }));
    });
}

fn watch_network(id: servo::WebViewId, shared: Option<Arc<Shared>>) {
    let Ok(mut watched) = WATCHED.lock() else {
        return;
    };
    watched.retain(|(watched, _)| *watched != id);
    if let Some(shared) = shared {
        watched.push((id, shared));
        set_network_observer();
    }
    net::kweb_observer::set_watching(!watched.is_empty() || net_log_file().is_some());
}

/// `KWEB_NET_LOG=<file>`: every view's requests written to a file, for tests: the
/// answer's status and address, then its length (and, for addresses that contain
/// `KWEB_NET_LOG_SHOW`, the start of the content).
fn net_log_file() -> Option<&'static std::sync::Mutex<std::fs::File>> {
    static FILE: std::sync::OnceLock<Option<std::sync::Mutex<std::fs::File>>> = std::sync::OnceLock::new();
    FILE.get_or_init(|| {
        let path = std::env::var_os("KWEB_NET_LOG")?;
        std::fs::File::create(path).ok().map(std::sync::Mutex::new)
    })
    .as_ref()
}

/// Turns the network log on when `KWEB_NET_LOG` asks for it (called at start).
pub(crate) fn start_net_log() {
    if net_log_file().is_some() {
        set_network_observer();
        net::kweb_observer::set_watching(true);
    }
}

fn net_log(observed: &net::kweb_observer::Observed) {
    use net::kweb_observer::Observed;
    use std::io::Write;
    use std::sync::Mutex;
    static URLS: Mutex<Vec<(u64, String)>> = Mutex::new(Vec::new());
    let Some(file) = net_log_file() else {
        return;
    };
    let show = std::env::var("KWEB_NET_LOG_SHOW").ok();
    let line = match observed {
        Observed::Answered(a) => {
            if let Ok(mut urls) = URLS.lock() {
                urls.push((a.id, a.url.clone()));
                if urls.len() > 4000 {
                    urls.drain(..1000);
                }
            }
            let mut line = format!("head {} {} {} {}", a.id, a.status, a.method, a.url);
            if show.as_ref().is_some_and(|show| a.url.contains(show.as_str())) {
                // (Cookies by name only.)
                let header = |(name, value): &(String, String)| {
                    if name.eq_ignore_ascii_case("cookie") {
                        let names: Vec<&str> = value.split(';').map(|c| c.trim().split('=').next().unwrap_or("")).collect();
                        format!("\n    {name}: {}", names.join(" "))
                    } else if name.eq_ignore_ascii_case("set-cookie") {
                        format!("\n    {name}: {}", value.split('=').next().unwrap_or(""))
                    } else {
                        format!("\n    {name}: {value}")
                    }
                };
                line.push_str("\n  request:");
                a.request_headers.iter().for_each(|h| line.push_str(&header(h)));
                line.push_str("\n  answer:");
                a.response_headers.iter().for_each(|h| line.push_str(&header(h)));
            }
            line
        }
        Observed::Finished { id, content, length, .. } => {
            let url = URLS.lock().ok().and_then(|u| u.iter().find(|(i, _)| i == id).map(|(_, u)| u.clone()));
            let mut line = format!("done {id} {length}");
            if let (Some(show), Some(url)) = (&show, &url) {
                if url.contains(show.as_str()) {
                    let start = String::from_utf8_lossy(&content[..content.len().min(300)]).replace('\n', " ");
                    line.push_str(&format!(" {url} | {start}"));
                }
            }
            line
        }
        Observed::Cached { answer, content, .. } => {
            format!("cache {} {} {} {}", answer.id, answer.status, content.as_ref().map(|c| c.1).unwrap_or(0), answer.url)
        }
        Observed::Failed { id, request, error, .. } => format!("fail {id} {} {error}", request.as_ref().map(|r| r.url.as_str()).unwrap_or("")),
    };
    if let Ok(mut file) = file.lock() {
        let _ = writeln!(file, "{line}");
    }
}

fn json(value: &JSValue) -> String {
    fn text(s: &str) -> String {
        let mut out = String::with_capacity(s.len() + 2);
        out.push('"');
        for c in s.chars() {
            match c {
                '"' => out.push_str("\\\""),
                '\\' => out.push_str("\\\\"),
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
                c => out.push(c),
            }
        }
        out.push('"');
        out
    }
    match value {
        JSValue::Undefined | JSValue::Null => "null".into(),
        JSValue::Boolean(b) => b.to_string(),
        JSValue::Number(n) if n.is_finite() => n.to_string(),
        JSValue::Number(_) => "null".into(),
        JSValue::String(s) | JSValue::Element(s) | JSValue::ShadowRoot(s) | JSValue::Frame(s) | JSValue::Window(s) => text(s),
        JSValue::Array(items) => format!("[{}]", items.iter().map(json).collect::<Vec<_>>().join(",")),
        JSValue::Object(fields) => {
            let mut fields: Vec<_> = fields.iter().collect();
            fields.sort_by(|a, b| a.0.cmp(b.0));
            format!("{{{}}}", fields.iter().map(|(k, v)| format!("{}:{}", text(k), json(v))).collect::<Vec<_>>().join(","))
        }
    }
}

struct Delegate {
    /// The view's ([`crate::View::id`]).
    id: u64,
    core: Rc<Core>,
    shared: Arc<Shared>,
    context: Rc<dyn RenderingContext>,
    /// When painting shared with the window: the picture goes there as a texture.
    handoff: Option<Arc<crate::gpu::Handoff>>,
    /// False once the page asked to be closed.
    wanted: Cell<bool>,
    controls: Controls,
    waits: Waits,
    /// A view of kweb's own painting a picture's `<foreignObject>` (`foreign.rs`).
    foreign: bool,
}

/// With `KWEB_FRAME_LOG=1`, when each frame of a view was painted (milliseconds since 1970, as
/// a page's `Date.now()`): what reached the screen while the page's script was at work.
fn note_frame() {
    static WANTED: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| std::env::var_os("KWEB_FRAME_LOG").is_some());
    if *WANTED {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |now| now.as_secs_f64() * 1000.0);
        eprintln!("kweb frame {now:.1}");
    }
}

impl WebViewDelegate for Delegate {
    fn notify_new_frame_ready(&self, webview: WebView) {
        note_frame();
        let _ = self.context.make_current();
        webview.paint();
        if self.handoff.is_some() {
            self.context.present();
            self.shared.push(Event::Frame);
            return;
        }
        let size = self.context.size2d().to_i32();
        let Some(image) = self.context.read_to_image(DeviceIntRect::from_origin_and_size(Point2D::origin(), size)) else {
            return;
        };
        let (width, height) = (image.width(), image.height());
        *self.shared.frame.lock().unwrap_or_else(|e| e.into_inner()) = Some(Frame { width, height, pixels: image.into_raw() });
        self.shared.push(Event::Frame);
    }

    fn notify_url_changed(&self, _: WebView, url: Url) {
        nav_trace(format_args!("address shown: {}", url.as_str()));
        // (The navigation has its page.)
        self.shared.navigating.lock().unwrap_or_else(|e| e.into_inner()).take();
        self.shared.push(Event::Url(url.into()));
    }

    /// (kweb) The screen and window that `View::set_screen` gave; without them (a view
    /// drawn off screen, as in `shot`) a screen and a window of the view's own size.
    fn screen_geometry(&self, _: WebView) -> Option<servo::ScreenGeometry> {
        let screen = (*self.shared.screen.lock().unwrap_or_else(|e| e.into_inner())).unwrap_or_else(|| {
            let size = self.context.size2d().to_i32();
            crate::Screen {
                width: size.width,
                height: size.height,
                available_width: size.width,
                available_height: size.height,
                window_x: 0,
                window_y: 0,
                window_width: size.width,
                window_height: size.height,
                view_x: 0,
                view_y: 0,
            }
        });
        Some(servo::ScreenGeometry {
            size: servo::DeviceIntSize::new(screen.width, screen.height),
            available_size: servo::DeviceIntSize::new(screen.available_width, screen.available_height),
            window_rect: DeviceIntRect::from_origin_and_size(
                Point2D::new(screen.window_x, screen.window_y),
                servo::DeviceIntSize::new(screen.window_width, screen.window_height),
            ),
        })
    }

    fn notify_page_title_changed(&self, _: WebView, title: Option<String>) {
        self.shared.push(Event::Title(title.unwrap_or_default()));
    }

    fn notify_status_text_changed(&self, _: WebView, status: Option<String>) {
        self.shared.push(Event::HoveredLink(status));
    }

    fn notify_load_status_changed(&self, _: WebView, status: LoadStatus) {
        // (What Kite shows as loading follows these and the navigations below: a tab
        // that never stops loading, work.txt 2026-12-15.)
        nav_trace(format_args!("load state for Kite: {status:?}"));
        // A new page: a dialog of the one before is not to stand over it (a frame of
        // another site, on a thread of its own, may have sent the page elsewhere). (Told
        // by the page's own thread, before anything its scripts ask for.)
        if status == LoadStatus::Started {
            close_dialogs(&self.controls, &self.shared);
            self.shared.dialog_shown.store(false, Ordering::Relaxed);
        }
        self.shared.push(Event::Load(match status {
            LoadStatus::Started => Load::Started,
            LoadStatus::HeadParsed => Load::Showing,
            LoadStatus::Complete => Load::Finished,
            LoadStatus::Stopped => Load::Stopped,
        }));
    }

    fn notify_cursor_changed(&self, _: WebView, cursor: Cursor) {
        self.shared.push(Event::Cursor(cursor_name(cursor)));
    }

    fn notify_history_changed(&self, _: WebView, entries: Vec<Url>, current: usize) {
        nav_trace(format_args!(
            "history for Kite: at {current} of {}{}",
            entries.len(),
            entries.iter().enumerate().map(|(i, url)| format!("\n         {} {}", if i == current { ">" } else { " " }, url.as_str())).collect::<String>()
        ));
        self.shared.push(Event::History { can_go_back: current > 0, can_go_forward: current + 1 < entries.len() });
    }

    fn notify_favicon_changed(&self, webview: WebView) {
        let Some(icon) = webview.favicon() else { return };
        // (Servo's pictures have their colours multiplied by their alpha, as WebRender
        // takes them; the icon is given on with plain colours, as `Frame`s are read.
        // Taken as plain, what is half see-through came out darker: a light ring was
        // grey.)
        let unpremultiply = |p: [u8; 4]| -> [u8; 4] {
            match p[3] {
                0 | 255 => p,
                a => {
                    let plain = |c: u8| ((c as u32 * 255 + a as u32 / 2) / a as u32).min(255) as u8;
                    [plain(p[0]), plain(p[1]), plain(p[2]), a]
                }
            }
        };
        let pixels: Vec<u8> = match icon.format {
            PixelFormat::RGBA8 => icon.data().chunks_exact(4).flat_map(|p| unpremultiply([p[0], p[1], p[2], p[3]])).collect(),
            PixelFormat::BGRA8 => icon.data().chunks_exact(4).flat_map(|p| unpremultiply([p[2], p[1], p[0], p[3]])).collect(),
            PixelFormat::RGB8 => icon.data().chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect(),
            PixelFormat::KA8 => icon.data().chunks_exact(2).flat_map(|p| [p[0], p[0], p[0], p[1]]).collect(),
            PixelFormat::K8 => icon.data().iter().flat_map(|&k| [k, k, k, 255]).collect(),
        };
        if pixels.len() != (icon.width as usize) * (icon.height as usize) * 4 {
            return;
        }
        *self.shared.favicon.lock().unwrap_or_else(|e| e.into_inner()) = Some(Frame { width: icon.width, height: icon.height, pixels });
        self.shared.push(Event::Favicon);
    }

    fn notify_fullscreen_state_changed(&self, _: WebView, full_screen: bool) {
        self.shared.push(Event::FullScreen(full_screen));
    }

    fn notify_crashed(&self, webview: WebView, reason: String, _backtrace: Option<String>) {
        // (The page can't say any more that it has no use for these.)
        script::notices::view_gone(webview.id());
        script::capture::stop_view(webview.id());
        crate::locating::forget(webview.id());
        self.shared.push(Event::Locating(None));
        self.shared.push(Event::Crashed(reason));
    }

    fn notify_closed(&self, _: WebView) {
        if self.wanted.replace(false) {
            self.shared.push(Event::CloseRequested);
        }
    }

    fn request_navigation(&self, _: WebView, request: NavigationRequest) {
        // (An address of another program's, `mailto:`, `smb:`, `magnet:`, `ftp:`: the engine
        // cannot show it, and the page showed "Error loading page". The browser is told,
        // and asks whether to hand it to the desktop, as with QtWebEngine; work.txt
        // 2026-12-12.)
        let scheme = request.url.scheme().to_owned();
        let loads = matches!(scheme.as_str(), "http" | "https" | "file" | "data" | "blob" | "about" | "javascript" | "view-source")
            || scheme == crate::pdf::SCHEME
            || self.core.config.schemes.iter().any(|(own, _)| *own == scheme);
        if !loads {
            if request.main_frame {
                self.shared.push(Event::External(request.url.as_str().to_owned()));
            }
            request.deny();
            return;
        }
        // (Addresses a server answers: only those end in a page or in being called off.)
        nav_trace(format_args!("navigation asked: {} (the view's own page: {})", request.url.as_str(), request.main_frame));
        if request.main_frame && matches!(request.url.scheme(), "http" | "https") {
            *self.shared.navigating.lock().unwrap_or_else(|e| e.into_inner()) = Some(request.url.as_str().to_owned());
            self.shared.push(Event::Navigating(request.url.as_str().to_owned()));
        }
        request.allow();
    }

    fn notify_navigation_called_off(&self, _: WebView) {
        nav_trace(format_args!("navigation called off"));
        self.shared.navigating.lock().unwrap_or_else(|e| e.into_inner()).take();
        self.shared.push(Event::NavigationCalledOff);
    }

    fn request_create_new(&self, parent: WebView, request: CreateNewWebViewRequest) {
        let size = parent.rendering_context().size();
        let Some((context, handoff)) = new_context(size.width, size.height, self.core.config.painting) else { return };
        let shared = Shared::new();
        // (At its opener's screen's rate until its own window says.)
        shared.frame_rate.store(self.shared.frame_rate.load(std::sync::atomic::Ordering::Relaxed), std::sync::atomic::Ordering::Relaxed);
        let context = crate::clock::Clocked::wrap(context, shared.clone());
        *shared.gpu.lock().unwrap_or_else(|e| e.into_inner()) = handoff.clone();
        let controls = Controls::default();
        let waits = Waits::default();
        let id = crate::next_id();
        let delegate = Rc::new(Delegate {
            id,
            core: self.core.clone(),
            shared: shared.clone(),
            context: context.clone(),
            handoff,
            wanted: Cell::new(true),
            controls: controls.clone(),
            waits: waits.clone(),
            foreign: false,
        });
        // (A container's page opens one of the same container; a private one, a private
        // one: Servo makes that so from the opener.)
        let webview = request
            .builder(context.clone())
            .container(net_traits::site_rules::container_of_webview(parent.id()))
            .hidpi_scale_factor(parent.hidpi_scale_factor())
            .delegate(delegate)
            .clipboard_delegate(Rc::new(ClipboardBridge(self.core.config.clipboard.clone(), shared.clone())))
            .geolocation_delegate(Rc::new(crate::locating::Delegate(shared.clone())))
            .build();
        // (Servo makes it private as its opener is; kweb notes it for the scripts, which
        // ask net_traits, and for clearing when the last private view goes.)
        let private = net_traits::site_rules::is_private_webview(parent.id());
        if private {
            net_traits::site_rules::set_private_webview(webview.id());
        }
        crate::downloads::register_view(webview.id(), &shared);
        self.core.pages.borrow_mut().insert(id, Page { webview, context, shared: shared.clone(), controls, waits, private });
        let user_link = script::take_user_opened_link();
        self.shared.push(Event::Opened {
            view: View { id, shared, tx: self.core.tx.clone() },
            user_link: user_link.is_some(),
            in_front: user_link == Some(script::UserLink::InFront),
            new_window: user_link == Some(script::UserLink::NewWindow),
        });
    }

    /// (What becomes of the request is `Core::ask`'s.)
    fn load_web_resource(&self, webview: WebView, load: WebResourceLoad) {
        // A view painting a picture's `<foreignObject>` loads only what the picture holds,
        // as browsers draw one: its own document and `data:` (not asked of the browser).
        if self.foreign {
            let url = load.request().url.clone().into_url();
            if !matches!(url.scheme(), "data" | "blob") && !crate::foreign::is_ours(url.as_str()) {
                load.intercept(WebResourceResponse::new(url)).cancel();
            }
            return;
        }
        // (For tests: KWEB_REPLACE="part of an address=file;…" answers a request whose
        // address has that part with the file, a script with logging added, say.)
        if let Some(file) = replacement_for(load.request().url.as_str()) {
            if let Ok(body) = std::fs::read(&file) {
                let url = load.request().url.clone().into_url();
                let mut response = WebResourceResponse::new(url);
                let kind = if file.ends_with(".js") {
                    "text/javascript"
                } else if file.ends_with(".css") {
                    "text/css"
                } else {
                    "text/html"
                };
                response.headers.insert(http::header::CONTENT_TYPE, http::HeaderValue::from_static(kind));
                // (Also for a page of another site that fetches it.)
                response.headers.insert(http::header::ACCESS_CONTROL_ALLOW_ORIGIN, http::HeaderValue::from_static("*"));
                let mut intercepted = load.intercept(response);
                intercepted.send_body_data(body);
                intercepted.finish();
                return;
            }
        }
        let private = net_traits::site_rules::is_private_webview(webview.id());
        let page = webview.url();
        self.core.ask(load, page.as_ref().map_or("", |url| url.as_str()), self.id, private, Some(self.shared.clone()));
    }

    /// What a page asks the user for. (What kweb has nothing behind yet is refused.)
    fn request_protocol_handler(&self, _: WebView, registration: servo::protocol_handler::ProtocolHandlerRegistration, request: servo::AllowOrDenyRequest) {
        // (Refused for Servo, which would keep it nowhere: the browser keeps it.)
        self.shared.push(Event::ProtocolHandler { scheme: registration.scheme, url: registration.url.as_str().replace("%25s", "%s") });
        request.deny();
    }

    fn request_permission(&self, _: WebView, request: servo::PermissionRequest) {
        let what = match request.feature() {
            servo::PermissionFeature::ScreenWakeLock(_) => crate::Permission::KeepScreenOn,
            servo::PermissionFeature::Geolocation => crate::Permission::Location,
            servo::PermissionFeature::Notifications => crate::Permission::Notifications,
            _ => return request.deny(),
        };
        let id = crate::next_id();
        self.waits.borrow_mut().insert(id, Waiting::Permission(request));
        self.shared.push(Event::Permission { id, what });
    }

    fn show_embedder_control(&self, _: WebView, control: EmbedderControl) {
        let id = crate::next_id();
        let event = match &control {
            EmbedderControl::ContextMenu(menu) => {
                let info = menu.element_info();
                let at = menu.position().min;
                let mut request = MenuRequest {
                    id,
                    x: at.x,
                    y: at.y,
                    link: info.link_url.as_ref().map(|url| url.to_string()),
                    image: info.image_url.as_ref().map(|url| url.to_string()),
                    editable: info.flags.contains(ContextMenuElementInformationFlags::EditableText),
                    selection: info.flags.contains(ContextMenuElementInformationFlags::Selection),
                    media: info.flags.intersects(ContextMenuElementInformationFlags::Video | ContextMenuElementInformationFlags::Audio).then(|| {
                        crate::MenuMedia {
                            video: info.flags.contains(ContextMenuElementInformationFlags::Video),
                            url: info.media_url.as_ref().map(|url| url.to_string()),
                            looping: info.flags.contains(ContextMenuElementInformationFlags::MediaLoop),
                            controls: info.flags.contains(ContextMenuElementInformationFlags::MediaControls),
                        }
                    }),
                    misspelled: info.misspelled_word.clone(),
                    suggestions: vec![],
                };
                // (To think of other words takes a moment: not here, where all pages would wait
                // for it.)
                if let Some(word) = request.misspelled.clone() {
                    self.controls.borrow_mut().insert(id, control);
                    let shared = self.shared.clone();
                    let think = move || {
                        request.suggestions = kweb_spelling::suggestions_within(&word, std::time::Duration::from_millis(400));
                        shared.push(Event::ContextMenu(request));
                    };
                    if let Err(error) = std::thread::Builder::new().name("kweb-menu".into()).spawn(think) {
                        log::warn!("kweb: no suggestions: {error}");
                    }
                    return;
                }
                Event::ContextMenu(request)
            }
            EmbedderControl::SelectElement(select) => {
                let chosen = select.selected_options();
                let mut rows = Vec::new();
                let option_row = |option: &servo::SelectElementOption, grouped: bool| SelectRow {
                    label: option.label.clone(),
                    option: Some(option.id),
                    disabled: option.is_disabled,
                    selected: chosen.contains(&option.id),
                    grouped,
                };
                for entry in select.options() {
                    match entry {
                        SelectElementOptionOrOptgroup::Option(option) => rows.push(option_row(option, false)),
                        SelectElementOptionOrOptgroup::Optgroup { label, options } => {
                            rows.push(SelectRow { label: label.clone(), option: None, disabled: true, selected: false, grouped: false });
                            rows.extend(options.iter().map(|option| option_row(option, true)));
                        }
                    }
                }
                let rect = select.position();
                Event::Select(SelectRequest {
                    id,
                    x: rect.min.x,
                    y: rect.min.y,
                    width: rect.width(),
                    height: rect.height(),
                    rows,
                    multiple: select.allow_select_multiple(),
                })
            }
            EmbedderControl::FilePicker(picker) => Event::Files(FilesRequest {
                id,
                multiple: picker.allow_select_multiple(),
                extensions: picker.filter_patterns().iter().map(|pattern| pattern.0.clone()).collect(),
            }),
            EmbedderControl::ColorPicker(picker) => {
                let color = picker.current_color().unwrap_or(servo::RgbColor { red: 0, green: 0, blue: 0 });
                let rect = picker.position();
                Event::Pick(crate::PickRequest {
                    id,
                    kind: crate::PickKind::Color,
                    value: format!("#{:02x}{:02x}{:02x}", color.red, color.green, color.blue),
                    min: String::new(),
                    max: String::new(),
                    step: 0.0,
                    x: rect.min.x,
                    y: rect.min.y,
                    width: rect.width(),
                    height: rect.height(),
                })
            }
            EmbedderControl::SimpleDialog(dialog) => {
                // (Dropped, the dialog answers no: a view that paints a picture's
                // `<foreignObject>` has nobody to ask.)
                if self.foreign {
                    return;
                }
                let cut = |text: &str| text.chars().take(DIALOG_TEXT).collect::<String>();
                let (kind, value) = match dialog {
                    SimpleDialog::Alert(_) => (crate::DialogKind::Alert, String::new()),
                    SimpleDialog::Confirm(_) => (crate::DialogKind::Confirm, String::new()),
                    SimpleDialog::Prompt(prompt) => (crate::DialogKind::Prompt, cut(prompt.current_value())),
                    SimpleDialog::Print(_) => (crate::DialogKind::Print, String::new()),
                };
                Event::Dialog(crate::DialogRequest {
                    id,
                    kind,
                    origin: dialog.origin().to_owned(),
                    message: cut(dialog.message()),
                    value,
                    // (Printing is no message of the page's.)
                    again: kind != crate::DialogKind::Print && self.shared.dialog_shown.swap(true, Ordering::Relaxed),
                })
            }
            // (An input method's field is told by `Event::TextField`.)
            // Dropping one answers it with its default, so a page is never left waiting.
            other => {
                log::debug!("kweb: a control was asked for and dismissed: {:?}", other.id());
                return;
            }
        };
        log::debug!(
            "kweb: control {id} asked for: {}",
            match &event {
                Event::ContextMenu(_) => "a context menu",
                Event::Files(_) => "files",
                Event::Dialog(_) => "a dialog",
                _ => "a list",
            }
        );
        self.controls.borrow_mut().insert(id, control);
        self.shared.push(event);
    }

    fn request_unload(&self, _: WebView, request: AllowOrDenyRequest) {
        if self.foreign {
            return;
        }
        let id = crate::next_id();
        self.waits.borrow_mut().insert(id, Waiting::Leave(request));
        self.shared.push(Event::Dialog(crate::DialogRequest {
            id,
            kind: crate::DialogKind::Leave,
            origin: String::new(),
            message: String::new(),
            value: String::new(),
            again: false,
        }));
    }

    fn request_authentication(&self, _: WebView, request: AuthenticationRequest) {
        if self.foreign || request.for_proxy() {
            return;
        }
        let id = crate::next_id();
        let event = Event::SignIn(crate::SignInRequest {
            id,
            url: request.url().to_string(),
            realm: request.realm().chars().take(200).collect(),
            refused: request.refused(),
        });
        self.waits.borrow_mut().insert(id, Waiting::SignIn(request));
        self.shared.push(event);
    }

    fn hide_embedder_control(&self, _: WebView, control_id: EmbedderControlId) {
        let id = self.controls.borrow().iter().find(|(_, control)| control.id() == control_id).map(|(id, _)| *id);
        if let Some(id) = id {
            // (Dropped: the page doesn't wait for it any more.)
            let control = self.controls.borrow_mut().remove(&id);
            drop(control);
            self.shared.push(Event::ControlClosed(id));
        }
    }

    fn show_console_message(&self, _: WebView, level: ConsoleLogLevel, message: String) {
        // What a script world says comes this way too, marked by the engine.
        if let Some(message) = message.strip_prefix(script::world_message_prefix()) {
            if let Ok(serde_json::Value::Object(m)) = serde_json::from_str(message) {
                let text = |key: &str| m.get(key).and_then(|v| v.as_str()).unwrap_or("").to_owned();
                self.shared.push(Event::Message {
                    world: m.get("world").and_then(|v| v.as_u64()).unwrap_or(0) as u32,
                    top: m.get("top").and_then(|v| v.as_bool()).unwrap_or(false),
                    document: text("document"),
                    url: text("url"),
                    level: text("level"),
                    text: text("text"),
                });
            }
            return;
        }
        // Its time and place, where the engine knows them (servo-script `console::placed_at`).
        let now = || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0., |time| time.as_secs_f64() * 1000.);
        let (message, url, line, column, time) = match message.strip_prefix(script::console_place_prefix()) {
            Some(placed) => {
                let mut parts = placed.splitn(5, '\u{1f}');
                match (parts.next(), parts.next(), parts.next(), parts.next(), parts.next()) {
                    (Some(time), Some(url), Some(line), Some(column), Some(text)) => {
                        (text.to_owned(), url.to_owned(), line.parse().unwrap_or(0), column.parse().unwrap_or(0), time.parse().unwrap_or_else(|_| now()))
                    }
                    _ => (message, String::new(), 0, 0, now()),
                }
            }
            None => (message, String::new(), 0, 0, now()),
        };
        let level = match level {
            ConsoleLogLevel::Error => "error",
            ConsoleLogLevel::Warn => "warning",
            ConsoleLogLevel::Debug | ConsoleLogLevel::Trace => "debug",
            // (console.info apart from console.log, which developer tools tell apart.)
            ConsoleLogLevel::Info => "info",
            // (The message is the table as JSON: servo-script's ConsoleTable::to_json.)
            ConsoleLogLevel::Table => "table",
            _ => "log",
        };
        console_log(level, &url, &message);
        self.shared.push(Event::Console { level, message, url, line, column, time });
    }
}

struct ClipboardBridge(Option<Arc<dyn Clipboard>>, Arc<Shared>);

thread_local! {
    /// Reads of the clipboard a page asked for (`readText`), waiting for the user's
    /// answer (`Event::ClipboardRead`, `View::answer_clipboard_read`), with the clipboard
    /// they would read.
    static PAGE_READS: RefCell<HashMap<u64, (servo::StringRequest, Option<Arc<dyn Clipboard>>)>> =
        RefCell::new(HashMap::new());
}

/// The user's answer to a page's read of the clipboard: the text, or a refusal.
fn answer_page_read(id: u64, allowed: bool) {
    let Some((request, clipboard)) = PAGE_READS.with(|reads| reads.borrow_mut().remove(&id)) else {
        return;
    };
    match (allowed, clipboard.as_ref().and_then(|c| c.text())) {
        (true, Some(text)) => request.success(text),
        (true, None) => request.failure("nothing to paste".into()),
        // (The name servo-script's Clipboard rejects with.)
        (false, _) => request.failure("NotAllowedError".into()),
    }
}

impl servo::ClipboardDelegate for ClipboardBridge {
    fn clear(&self, _: WebView) {
        if let Some(clipboard) = &self.0 {
            clipboard.set_text("")
        }
    }
    fn get_text(&self, webview: WebView, request: servo::StringRequest) {
        // A page's own read (readText) waits for the user to say yes; a paste the user
        // asked for is answered at once.
        if script::take_clipboard_page_read(webview.id()) {
            let id = crate::next_id();
            PAGE_READS.with(|reads| reads.borrow_mut().insert(id, (request, self.0.clone())));
            self.1.push(Event::ClipboardRead(id));
            return;
        }
        match self.0.as_ref().and_then(|c| c.text()) {
            Some(text) => request.success(text),
            None => request.failure("nothing to paste".into()),
        }
    }
    fn set_text(&self, _: WebView, text: String) {
        if let Some(clipboard) = &self.0 {
            clipboard.set_text(&text)
        }
    }
}

fn cursor_name(cursor: Cursor) -> &'static str {
    match cursor {
        Cursor::None => "none",
        Cursor::Default => "default",
        Cursor::Pointer => "pointer",
        Cursor::ContextMenu => "context-menu",
        Cursor::Help => "help",
        Cursor::Progress => "progress",
        Cursor::Wait => "wait",
        Cursor::Cell => "cell",
        Cursor::Crosshair => "crosshair",
        Cursor::Text => "text",
        Cursor::VerticalText => "vertical-text",
        Cursor::Alias => "alias",
        Cursor::Copy => "copy",
        Cursor::Move => "move",
        Cursor::NoDrop => "no-drop",
        Cursor::NotAllowed => "not-allowed",
        Cursor::Grab => "grab",
        Cursor::Grabbing => "grabbing",
        Cursor::EResize => "e-resize",
        Cursor::NResize => "n-resize",
        Cursor::NeResize => "ne-resize",
        Cursor::NwResize => "nw-resize",
        Cursor::SResize => "s-resize",
        Cursor::SeResize => "se-resize",
        Cursor::SwResize => "sw-resize",
        Cursor::WResize => "w-resize",
        Cursor::EwResize => "ew-resize",
        Cursor::NsResize => "ns-resize",
        Cursor::NeswResize => "nesw-resize",
        Cursor::NwseResize => "nwse-resize",
        Cursor::ColResize => "col-resize",
        Cursor::RowResize => "row-resize",
        Cursor::AllScroll => "all-scroll",
        Cursor::ZoomIn => "zoom-in",
        Cursor::ZoomOut => "zoom-out",
    }
}

/// `KWEB_CONSOLE_LOG=<file>`: what scripts write to the console, also written to a file, for
/// tests; with `KWEB_CONSOLE_LOG_OF="part of an address;…"`, only what those scripts say.
fn console_log(level: &str, url: &str, message: &str) {
    use std::io::Write;
    static FILE: std::sync::OnceLock<Option<std::sync::Mutex<std::fs::File>>> = std::sync::OnceLock::new();
    let file = FILE.get_or_init(|| std::fs::File::create(std::env::var_os("KWEB_CONSOLE_LOG")?).ok().map(std::sync::Mutex::new));
    if let Some(mut file) = file.as_ref().and_then(|file| file.lock().ok()) {
        if std::env::var("KWEB_CONSOLE_LOG_OF").is_ok_and(|parts| !parts.split(';').any(|part| url.contains(part))) {
            return;
        }
        let _ = writeln!(file, "{level}: {message}");
    }
}

/// The file KWEB_REPLACE names for an address (see `load_web_resource`).
fn replacement_for(url: &str) -> Option<String> {
    use std::sync::OnceLock;
    static REPLACE: OnceLock<Vec<(String, String)>> = OnceLock::new();
    REPLACE
        .get_or_init(|| {
            std::env::var("KWEB_REPLACE")
                .unwrap_or_default()
                .split(';')
                .filter_map(|pair| pair.rsplit_once('=').map(|(part, file)| (part.to_owned(), file.to_owned())))
                .filter(|(part, _)| !part.is_empty())
                .collect()
        })
        .iter()
        .find(|(part, _)| url.contains(part.as_str()))
        .map(|(_, file)| file.clone())
}

/// A scheme of the browser's own ([`Config::schemes`]) as Servo's network code asks it.
struct OwnScheme(crate::SchemeHandler);

impl servo::protocol_handler::ProtocolHandler for OwnScheme {
    fn load<'a>(
        &'a self,
        request: &'a mut servo::protocol_handler::Request,
        _: &mut servo::protocol_handler::DoneChannel,
        _: &servo::protocol_handler::FetchContext,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = servo::protocol_handler::Response> + Send + 'a>> {
        use servo::protocol_handler::{HttpStatus, NetworkError, ResourceFetchTiming, Response, ResponseBody};
        let url = request.current_url();
        // Who asks, as the engine knows it: never what a page says of itself.
        let initiator = match &request.origin {
            // (An origin that has no name gives "null" itself.)
            net_traits::request::Origin::Origin(origin) => origin.ascii_serialization().into_owned(),
            _ => "null".to_owned(),
        };
        let answer = (self.0)(&crate::SchemeRequest {
            url: url.as_str(),
            method: request.method.as_str(),
            initiator: &initiator,
            destination: request.destination.as_str(),
        });
        let response = match answer {
            Some(answer) => {
                let mut response = Response::new(url, ResourceFetchTiming::new(request.timing_type()));
                *response.body.lock() = ResponseBody::Done(answer.body);
                let headers = std::iter::once(("content-type".to_owned(), answer.mime)).chain(answer.headers);
                for (name, value) in headers {
                    if let (Ok(name), Ok(value)) = (http::HeaderName::from_bytes(name.as_bytes()), http::HeaderValue::from_str(&value)) {
                        response.headers.insert(name, value);
                    }
                }
                response.status = HttpStatus::default();
                response
            }
            // A page gone to and refused: a page saying so, with 403. As a network error
            // Servo's script thread panicked loading it (servoparser encoding.rs "Can't
            // push after call to finish()": the error page parsed, then the empty body).
            None if request.destination.as_str() == "document" => {
                let mut response = Response::new(url, ResourceFetchTiming::new(request.timing_type()));
                *response.body.lock() = ResponseBody::Done(
                    b"<!DOCTYPE html><meta charset=utf-8><title>Not available</title><p style=\"font:16px sans-serif;margin:3em\">This page isn't available here.</p>".to_vec(),
                );
                response.headers.insert(http::header::CONTENT_TYPE, http::HeaderValue::from_static("text/html"));
                response.status = HttpStatus::new_raw(403, b"Forbidden".to_vec());
                response
            }
            None => Response::network_error(NetworkError::ResourceLoadError("Not there, or not for this page".into())),
        };
        Box::pin(std::future::ready(response))
    }

    fn is_fetchable(&self) -> bool {
        true
    }

    fn is_secure(&self) -> bool {
        true
    }
}

/// (Test hook) What malloc holds (glibc's mallinfo2: in use, free but kept, mapped
/// apart), into `path`. (Servo's own memory report assumes jemalloc's answers for its
/// blocks; under glibc's malloc it reads nonsense and faults, so it isn't asked.)
fn memory_report(_servo: &Servo, path: std::path::PathBuf) {
    #[repr(C)]
    #[derive(Default)]
    struct MallInfo2 {
        arena: usize,
        ordblks: usize,
        smblks: usize,
        hblks: usize,
        hblkhd: usize,
        usmblks: usize,
        fsmblks: usize,
        uordblks: usize,
        fordblks: usize,
        keepcost: usize,
    }
    extern "C" {
        fn mallinfo2() -> MallInfo2;
    }
    // SAFETY: glibc's own account of its heap, given back by value; nothing is passed.
    let m = unsafe { mallinfo2() };
    let mb = |v: usize| v as f64 / 1048576.0;
    let out = format!(
        "malloc arenas {:.1} MB: in use {:.1} MB, free but kept {:.1} MB ({} free chunks); mmapped blocks {:.1} MB ({})\n",
        mb(m.arena),
        mb(m.uordblks),
        mb(m.fordblks),
        m.ordblks,
        mb(m.hblkhd),
        m.hblks
    );
    let _ = std::fs::write(&path, out);
}

/// For following what a tab's history does (KWEB_NAV_TRACE=<file>, never set by Kite;
/// the engine's script and constellation write to the same file): a line appended,
/// after the time of day (UTC).
fn nav_trace(args: std::fmt::Arguments) {
    use std::io::Write;
    static FILE: std::sync::OnceLock<Option<std::sync::Mutex<std::fs::File>>> = std::sync::OnceLock::new();
    let Some(file) = FILE.get_or_init(|| {
        let path = std::env::var_os("KWEB_NAV_TRACE")?;
        std::fs::OpenOptions::new().create(true).append(true).open(path).ok().map(std::sync::Mutex::new)
    }) else {
        return;
    };
    let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis() % 86_400_000;
    let line = format!("{:02}:{:02}:{:02}.{:03} kweb   {args}\n", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000);
    if let Ok(mut file) = file.lock() {
        let _ = file.write_all(line.as_bytes());
    }
}
