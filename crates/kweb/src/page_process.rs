//! The processes pages run in, one for each site ([`Config::page_processes`]
//! (crate::Config::page_processes)): what a program that has kweb in it does when it is
//! started as one, and what such a process has to be told that Kite's has.
//!
//! Servo's constellation starts them (the patched `servo-constellation/page_processes.rs`)
//! by running this program again, as `… --content-process <token> <file descriptor>`. The
//! script threads of the site's pages run there, with their layout; the network, storage,
//! painting and all that Kite shows stay in Kite's process. What kweb adds to Servo and has
//! two sides goes over `kweb_bridge`.

use std::collections::HashMap;
use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock, RwLock};

use kweb_bridge::{Bytes, Handed, Known, Order, Question, Role, Setting, Word};

/// For the beginning of `main`, before anything else: if this program was started to be a
/// page process, this is one, and never returns.
///
/// `begins` is called in it before anything of the engine is there, with a file descriptor to
/// which the program can write what there is to say of a crash of this process, from a signal
/// handler too: Kite's process has it from there ([`on_report`]). (A panic hook then calls
/// [`crate::report_panic`], as in Kite's process.)
pub fn be_one_if_asked(begins: fn(RawFd)) {
    let mut arguments = std::env::args_os().skip(1);
    match arguments.next() {
        Some(first) if first == "--content-process" => be_called(c"kite-page"),
        Some(first) if first == "--graphics-process" => {
            be_called(c"kite-gpu");
            be_graphics(arguments)
        }
        Some(first) if first == "--speech-process" => {
            be_called(c"kite-speech");
            be_speech(arguments)
        }
        Some(first) if first == "--picture-process" => {
            be_called(c"kite-picture");
            crate::pictures::be_one(arguments)
        }
        _ => return,
    }
    let mut text = || arguments.next()?.into_string().ok();
    let (Some(token), Some(door)) = (text(), text()) else {
        eprintln!("kweb: a page process needs to be told whose it is");
        end(2);
    };
    let Some(door) = kweb_bridge::door_given(&door) else {
        eprintln!("kweb: a page process without its bridge");
        end(2);
    };
    // Before there is any other thread, and before anything of a page's is here.
    let process = servo::ContentProcess::meet(token);
    let fence = crate::page_sandbox::enter(arguments);
    // (With Kite gone, whatever a page still does is for nobody.)
    if let Err(error) = kweb_bridge::enter(door, &known(), || end(0)) {
        eprintln!("kweb: a page process heard nothing: {error}");
        end(2);
    }
    log_to_kite();
    begin_report(begins);
    crate::page_sandbox::say(fence);
    set_style_switches();
    pixels::foreign::set_painter(Some(std::sync::Arc::new(|xhtml, width, height, scale| {
        let (width, height, pixels) = PAINT_FOREIGN.ask((xhtml.to_owned(), width, height, scale)).flatten()?;
        Some(pixels::foreign::Painted { width, height, pixels: pixels.0 })
    })));
    process.run();
    kweb_bridge::flush();
    end(0);
}

/// What system monitors and crash reports call this process. The system names it after the file
/// it was run from, which is "exe" for each of these (`kweb_bridge::this_program`).
fn be_called(name: &std::ffi::CStr) {
    // SAFETY: the name is only read, and ends where it says.
    unsafe { libc::prctl(libc::PR_SET_NAME, name.as_ptr()) };
}

/// The other kind of process this program is started as: what does WebGPU for a page process,
/// with the driver of the graphics card in it (servo-webgpu). A fault of that ends it and
/// nothing else.
fn be_graphics(mut arguments: impl Iterator<Item = std::ffi::OsString>) -> ! {
    let mut text = || arguments.next()?.into_string().ok();
    let (Some(token), Some(door)) = (text(), text()) else {
        eprintln!("kweb: a graphics process needs to be told whose it is");
        end(2);
    };
    let Some(door) = kweb_bridge::door_given(&door) else {
        eprintln!("kweb: a graphics process without its door");
        end(2);
    };
    let process = match webgpu::process::GraphicsProcess::meet(token) {
        Ok(process) => process,
        Err(error) => {
            eprintln!("kweb: a graphics process heard nothing: {error}");
            end(2);
        }
    };
    let most = limit_graphics();
    let fence = crate::page_sandbox::enter(arguments);
    process.run(door, most, || crate::page_sandbox::say(fence), end);
    end(0);
}

/// The third kind: what turns speech into text (kweb-dictation), with nothing but a model that
/// it was handed.
fn be_speech(mut arguments: impl Iterator<Item = std::ffi::OsString>) -> ! {
    let mut text = || arguments.next()?.into_string().ok();
    let (Some(door), Some(threads)) = (text().and_then(|door| kweb_bridge::door_given(&door)), text().and_then(|threads| threads.parse().ok())) else {
        eprintln!("kweb: a speech process needs to be told whose it is");
        end(2);
    };
    // (The larger model takes some 800 MB.)
    limit_memory(3 << 30);
    let fence = crate::page_sandbox::enter(arguments);
    kweb_dictation::process::run(door, threads, || crate::page_sandbox::say(fence), end);
}

/// What a page has the graphics process keep in memory (not on the card) has an end, before
/// the system has to look for something to stop; and if it must, then this comes first. The
/// limit in bytes: files of memory, as Mesa's software renderer has them, don't count for the
/// system's, and the process looks after them itself.
fn limit_graphics() -> u64 {
    limit_memory(8 << 30)
}

/// To `most` bytes, and to half of what the computer has.
pub(crate) fn limit_memory(most: libc::rlim_t) -> u64 {
    let _ = std::fs::write("/proc/self/oom_score_adj", "800");
    // SAFETY: numbers of this process; `limit` is there for the call.
    unsafe {
        let all = libc::sysconf(libc::_SC_PHYS_PAGES).max(0) as libc::rlim_t * libc::sysconf(libc::_SC_PAGESIZE).max(0) as libc::rlim_t;
        let most = most.min((all / 2).max(1 << 30));
        limit(libc::RLIMIT_DATA, most);
        most
    }
}

/// For good: this process may not have more of it.
pub(crate) fn limit(what: libc::__rlimit_resource_t, most: libc::rlim_t) {
    // SAFETY: numbers of this process; the limit is there for the call.
    unsafe { libc::setrlimit(what, &libc::rlimit { rlim_cur: most, rlim_max: most }) };
}

/// The page processes there are, as the system calls them, and what does graphics for them
/// (none while all pages are in this one); and the one that recognises speech, while it does.
pub fn in_system() -> Vec<u32> {
    let mut all = kweb_bridge::in_system();
    all.extend(webgpu::kite::in_system());
    all.extend(kweb_dictation::kite::in_system());
    all
}

/// glibc keeps what is freed in the heaps of the threads that had it, and a loaded page has
/// freed a lot: hundreds of megabytes.
static GIVE_BACK: Order<()> = Order::new("give back freed memory", |()| {
    static RUNNING: AtomicBool = AtomicBool::new(false);
    if RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }
    // (Not on the thread that hears Kite, which would hear nothing for that long.)
    let begun = std::thread::Builder::new().name("kweb-trim".into()).spawn(|| {
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        // SAFETY: only hands free memory back to the system.
        unsafe {
            libc::malloc_trim(0)
        };
        RUNNING.store(false, Ordering::SeqCst);
    });
    if begun.is_err() {
        RUNNING.store(false, Ordering::SeqCst);
    }
});

/// The page processes give the memory that is free in them back to the system, as Kite does
/// with its own. (Nothing while all pages are in this process.)
pub fn give_back_memory() {
    if kweb_bridge::role() == Role::Kite {
        GIVE_BACK.give(());
    }
}

/// Ends this process at once, with nothing of what a program does at its end: there may be
/// threads that still use what would be taken down.
pub(crate) fn end(code: i32) -> ! {
    // SAFETY: it ends the process, whatever state it is in.
    unsafe { libc::_exit(code) }
}

static ELSEWHERE: AtomicBool = AtomicBool::new(false);

/// In Kite's process: whether the pages of each site have one of their own.
pub(crate) fn are_elsewhere() -> bool {
    ELSEWHERE.load(Ordering::SeqCst)
}

/// In Kite's process, before the engine is built.
pub(crate) fn pages_elsewhere() {
    ELSEWHERE.store(true, Ordering::SeqCst);
    kweb_bridge::pages_elsewhere(&known());
    kweb_bridge::tell_at_start(crate::page_sandbox::arguments);
    webgpu::kite::tell_at_start(crate::page_sandbox::graphics_arguments);
    // (A page process begins with the preferences its first page came with, and one that is
    // there hears of what changes.)
    struct Changed;
    impl servo_config::prefs::PreferencesObserver for Changed {
        fn prefs_changed(&self, _: &[(&'static str, servo_config::pref_util::PrefValue)]) {
            PREFERENCES.set(servo_config::prefs::get().clone());
        }
    }
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| servo_config::prefs::add_observer(Box::new(Changed)));
}

static PREFERENCES: Setting<servo_config::prefs::Preferences> = Setting::with("preferences", |preferences| servo_config::prefs::set(preferences.clone()));

/// All that Kite can say to a page process.
fn known() -> Known {
    script::service_workers::hear();
    let mut known = Known::default();
    known.settings.extend([
        &PREFERENCES as &dyn kweb_bridge::AnySetting,
        &CONTROL_STYLES,
        &ACID3_RULES,
        &PDF_VIEWER,
        &SMOOTH_SCROLLING,
        &PRIVACY_SIGNALS,
        &UNREAD_ROWS_WHITE,
        &KEEP_FRAMES,
        &IDLE_RELEASE,
        &HARDWARE_VIDEO,
        &WIDEVINE,
        &WIDEVINE_FOLDER,
        &DEVICE_SALT,
    ]);
    known.heard.push(&kweb_bridge::CATCH_UP);
    known.heard.push(&LOGGED);
    known.heard.push(&REPORT_BEGUN);
    known.heard.push(&REPORTED);
    known.orders.push(&GIVE_BACK);
    kweb_gamepad::known(&mut known);
    kweb_print::known(&mut known);
    kweb_sound::known(&mut known);
    #[cfg(feature = "media")]
    servo_media_gstreamer::known(&mut known);
    kweb_capture::known(&mut known);
    kweb_dictation::known(&mut known);
    kweb_spelling::known(&mut known);
    pixels::discard::known(&mut known);
    pixels::placeholder::known(&mut known);
    net_traits::site_rules::known(&mut known);
    net_traits::cookie_sites::known(&mut known);
    net_traits::service_workers::known(&mut known);
    net_traits::user_agents::known(&mut known);
    paint_api::known(&mut known);
    script::known(&mut known);
    servo::known_of_fonts(&mut known);
    known
}

// ---- what is set in every process that has pages ----

pub(crate) static CONTROL_STYLES: Setting<String> = Setting::everywhere("control styles", |css| script::set_embedder_stylesheet(css.clone()));
pub(crate) static ACID3_RULES: Setting<bool> = Setting::everywhere("acid3", |on| script::set_acid3_rules(*on));
pub(crate) static PDF_VIEWER: Setting<Option<String>> = Setting::everywhere("pdf viewer", |page| script::set_pdf_viewer(page.clone()));
pub(crate) static SMOOTH_SCROLLING: Setting<bool> = Setting::everywhere("smooth scrolling", |on| script::set_smooth_scrolling(*on));
/// (Do Not Track, Global Privacy Control.)
pub(crate) static PRIVACY_SIGNALS: Setting<(bool, bool)> = Setting::everywhere("privacy signals", |(dnt, gpc)| script::set_privacy_signals(*dnt, *gpc));
pub(crate) static UNREAD_ROWS_WHITE: Setting<bool> = Setting::everywhere("unread rows", |white| pixels::set_unread_rows_white(*white));
pub(crate) static KEEP_FRAMES: Setting<bool> = Setting::everywhere("keep frames", |keep| pixels::stream::set_keep_frames(*keep));
pub(crate) static IDLE_RELEASE: Setting<u64> = Setting::everywhere("idle video release", |_after| {
    #[cfg(feature = "media")]
    servo_media_gstreamer::player::set_idle_release_secs(*_after);
});
pub(crate) static HARDWARE_VIDEO: Setting<bool> = Setting::everywhere("hardware video", |_on| {
    #[cfg(feature = "media")]
    servo_media_gstreamer::set_hardware_video_decoding(*_on);
});
pub(crate) static WIDEVINE: Setting<bool> = Setting::everywhere("widevine", |allowed| kweb_eme::widevine::set_allowed(*allowed));
pub(crate) static WIDEVINE_FOLDER: Setting<PathBuf> = Setting::everywhere("widevine's folder", |folder| kweb_eme::widevine::set_folder(folder.clone()));
pub(crate) static DEVICE_SALT: Setting<[u8; 32]> = Setting::everywhere("device salt", |salt| kweb_capture::set_salt(*salt));

/// What a page process has the `<foreignObject>`s of SVG pictures painted by (`foreign.rs`).
static PAINT_FOREIGN: Question<(String, f32, f32, f32), Option<(u32, u32, Bytes)>> = Question::slow("paint a foreignObject");

pub(crate) fn set_foreign_painter(painter: pixels::foreign::Painter) {
    pixels::foreign::set_painter(Some(painter.clone()));
    PAINT_FOREIGN.answer(move |(xhtml, width, height, scale)| {
        painter(&xhtml, width, height, scale).map(|painted| (painted.width, painted.height, Bytes(painted.pixels)))
    });
}

/// Channels to a page process are some seventy open files in Kite's, and a desktop gives the
/// programs it starts no more than 1024 in all, unless they ask for more.
pub(crate) fn allow_open_files() {
    const ENOUGH: libc::rlim_t = 65536;
    let mut limit = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
    // SAFETY: `limit` is there for both calls; the first fills it.
    unsafe {
        if libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) == 0 && limit.rlim_cur < ENOUGH.min(limit.rlim_max) {
            limit.rlim_cur = ENOUGH.min(limit.rlim_max);
            if libc::setrlimit(libc::RLIMIT_NOFILE, &limit) != 0 {
                log::warn!("kweb: the limit of open files stays as it is: {}", std::io::Error::last_os_error());
            }
        }
    }
}

/// The style engine's own switches that Servo has no preference for: in every process with
/// pages in it, before the first of them.
pub(crate) fn set_style_switches() {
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
    // (The rules in an `@page` rule for a page's margins.)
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
}

// ---- what a page process logs, and says of its crashes ----

/// (Level, target, message.)
static LOGGED: Word<(usize, String, String)> = Word::with("log", |(level, target, message)| {
    let level = log::Level::iter().find(|known| *known as usize == level).unwrap_or(log::Level::Error);
    log::logger().log(&log::Record::builder().level(level).target(&target).args(format_args!("{message}")).build());
});

/// Has what is logged in this page process logged in Kite's: `RUST_LOG` says what is (or, as
/// in Kite, what else would be).
fn log_to_kite() {
    struct ToKite(env_logger::Logger);
    impl log::Log for ToKite {
        fn enabled(&self, metadata: &log::Metadata) -> bool {
            self.0.enabled(metadata)
        }
        fn log(&self, record: &log::Record) {
            // (What the bridge itself has to say would go over the bridge again.)
            if self.0.matches(record) && record.target().starts_with("kweb_bridge") {
                self.0.log(record);
            } else if self.0.matches(record) {
                LOGGED.tell((record.level() as usize, record.target().to_owned(), record.args().to_string()));
            }
        }
        fn flush(&self) {}
    }
    let logger = env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn,console::page=error")).build();
    let most = logger.filter();
    if log::set_boxed_logger(Box::new(ToKite(logger))).is_ok() {
        log::set_max_level(most);
    }
}

/// Where a page process notes its crashes: a file of memory that Kite's process has too, which
/// is still there when the process is not.
static REPORT_BEGUN: Word<Handed> = Word::with("crash report", |file| {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        kweb_bridge::on_gone(|gone| {
            read_report(gone);
            reports().remove(&gone);
        })
    });
    if let Some((process, _)) = kweb_bridge::caller() {
        reports().insert(process, (file.0, 0));
    }
});
/// (A question, for it to be read before anyone hears that the page has crashed.)
static REPORTED: Question<(), ()> = Question::with("read the crash report", |()| {
    if let Some((process, _)) = kweb_bridge::caller() {
        read_report(process);
    }
});

/// Of each page process: its file, and how far it has been read.
type Reports = HashMap<u64, (OwnedFd, u64)>;
static REPORTS: OnceLock<Mutex<Reports>> = OnceLock::new();
fn reports() -> std::sync::MutexGuard<'static, Reports> {
    REPORTS.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}
/// The most that is read of what one process writes.
const MOST_OF_A_REPORT: usize = 4 * 1024 * 1024;

fn read_report(process: u64) {
    let mut said = Vec::new();
    if let Some((file, read)) = reports().get_mut(&process) {
        let mut part = vec![0u8; 64 * 1024];
        while *read as usize + said.len() < MOST_OF_A_REPORT {
            // SAFETY: at most `part`'s length, from a file descriptor that is open. (Without
            // moving the place in the file, which is the writer's too.)
            let length = unsafe { libc::pread(file.as_raw_fd(), part.as_mut_ptr().cast(), part.len(), (*read + said.len() as u64) as libc::off_t) };
            let Ok(length) = usize::try_from(length) else { break };
            if length == 0 {
                break;
            }
            said.extend_from_slice(&part[..length]);
        }
        *read += said.len() as u64;
    }
    if said.is_empty() {
        return;
    }
    if let Some(hears) = HEARS_REPORTS.read().unwrap_or_else(|e| e.into_inner()).as_ref() {
        hears(String::from_utf8_lossy(&said).into_owned());
    }
}

type HearsReports = Box<dyn Fn(String) + Send + Sync>;
static HEARS_REPORTS: RwLock<Option<HearsReports>> = RwLock::new(None);

/// In Kite's process: `hears` is given what page processes write of their crashes.
pub fn on_report(hears: impl Fn(String) + Send + Sync + 'static) {
    *HEARS_REPORTS.write().unwrap_or_else(|e| e.into_inner()) = Some(Box::new(hears));
}

fn begin_report(begins: fn(RawFd)) {
    // SAFETY: a name that ends with a zero; what comes back is ours if it is a descriptor.
    let file = unsafe {
        let file = libc::memfd_create(c"kweb-crash".as_ptr(), libc::MFD_CLOEXEC);
        if file < 0 {
            return;
        }
        // (Each write at the end, wherever the one before was cut off.)
        libc::fcntl(file, libc::F_SETFL, libc::O_APPEND);
        <OwnedFd as std::os::fd::FromRawFd>::from_raw_fd(file)
    };
    let Ok(theirs) = file.try_clone() else { return };
    REPORT_BEGUN.tell(Handed(theirs));
    // (For as long as the process is there.)
    begins(std::os::fd::IntoRawFd::into_raw_fd(file));
}

/// In a page process: a thread panics, and what there is to say of it has been written.
pub(crate) fn panicked(message: &str) {
    REPORTED.ask(());
    servo::page_process_panicked(message);
}
