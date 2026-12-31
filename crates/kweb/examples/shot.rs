//! Renders a page to a PNG file:
//! `cargo run -p kweb --example shot -- <url> <file.png> [width height [script [wait-ms [first-script]]]]`.
//! Prints what the view reports on the way. With a script: what it evaluates to in the
//! page, asked `wait-ms` (1500) after the page has loaded. A first script is run as soon
//! as the page has loaded (to click something, say); what it gives is not printed.
//! KWEB_THEN: one more script, asked KWEB_THEN_MS (3000) after the script's answer and
//! printed too: the script clicks, this one looks at what came of it (a page that
//! reloads itself first, as behind a bot check, loses what a first script set up).
//! KWEB_WATCH: "x,y,w,h;…", boxes of the picture. Of each frame painted it is printed which of
//! them (counted from 0) look other than in the frame before: "812 ms  watched  3 (17,140 40x12)",
//! with the place in the picture that changed. For what flickers.
//! KWEB_UNTIL: a script asked once a second; when it gives true, `wait-ms` is over.

use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

/// A clipboard of files in a folder, for tests (KWEB_CLIPBOARD).
struct FolderClipboard(std::path::PathBuf);

impl kweb::Clipboard for FolderClipboard {
    fn text(&self) -> Option<String> {
        std::fs::read_to_string(self.0.join("text_plain")).ok()
    }
    fn set_text(&self, text: &str) {
        self.write(vec![("text/plain".into(), text.as_bytes().to_vec())]);
    }
    fn read(&self) -> Vec<(String, Vec<u8>)> {
        ["text/plain", "text/html", "image/png"]
            .iter()
            .filter_map(|kind| Some((kind.to_string(), std::fs::read(self.0.join(kind.replace('/', "_"))).ok()?)))
            .collect()
    }
    fn write(&self, items: Vec<(String, Vec<u8>)>) {
        for kind in ["text/plain", "text/html", "image/png"] {
            let _ = std::fs::remove_file(self.0.join(kind.replace('/', "_")));
        }
        for (kind, bytes) in items {
            let _ = std::fs::write(self.0.join(kind.replace('/', "_")), bytes);
        }
    }
}

/// The speech models in a folder, for tests (KWEB_SPEECH), as Kite has them in its own. With
/// KWEB_SPEECH_MISSING they are said not to be there until a page has asked for them.
struct FolderModels {
    store: kite_core::speech_models::Store,
    missing: std::sync::atomic::AtomicBool,
}

impl kweb::dictation::Models for FolderModels {
    fn for_language(&self, language: &str) -> Option<kweb::dictation::Choice> {
        let (model, language) = kite_core::speech_models::for_language(language)?;
        Some(kweb::dictation::Choice { model: model.id.into(), language: language.into() })
    }
    fn is_here(&self, model: &str) -> bool {
        use kite_core::speech_models::{model as find, Here};
        !self.missing.load(std::sync::atomic::Ordering::Relaxed) && find(model).is_some_and(|model| self.store.has(model) == Here::Yes)
    }
    fn open(&self, model: &str) -> std::io::Result<std::fs::File> {
        self.store.open(kite_core::speech_models::model(model).ok_or(std::io::ErrorKind::NotFound)?)
    }
}

/// The boxes of KWEB_WATCH, and how each looked in the last frame.
struct Watched(Vec<([usize; 4], Vec<u8>)>);

impl Watched {
    fn asked() -> Self {
        let asked = std::env::var("KWEB_WATCH").unwrap_or_default();
        let boxes = asked.split(';').filter_map(|one| <[usize; 4]>::try_from(one.split(',').filter_map(|n| n.trim().parse().ok()).collect::<Vec<_>>()).ok());
        Self(boxes.map(|one| (one, vec![])).collect())
    }

    fn changes(&mut self, frame: &kweb::Frame) -> Vec<(usize, String)> {
        let (width, height) = (frame.width as usize, frame.height as usize);
        let mut changes = vec![];
        for (n, ([x, y, w, h], before)) in self.0.iter_mut().enumerate() {
            let (x, y) = ((*x).min(width), (*y).min(height));
            let (w, h) = ((*w).min(width - x), (*h).min(height - y));
            let now: Vec<u8> = (y..y + h).flat_map(|row| &frame.pixels[(row * width + x) * 4..(row * width + x + w) * 4]).copied().collect();
            if before.len() == now.len() && *before != now {
                let other: Vec<(usize, usize)> = (0..w * h).filter(|i| before[i * 4..i * 4 + 4] != now[i * 4..i * 4 + 4]).map(|i| (i % w, i / w)).collect();
                let (left, right) = (other.iter().map(|at| at.0).min().unwrap_or(0), other.iter().map(|at| at.0).max().unwrap_or(0));
                let (top, bottom) = (other.iter().map(|at| at.1).min().unwrap_or(0), other.iter().map(|at| at.1).max().unwrap_or(0));
                changes.push((n, format!("({},{} {}x{})", x + left, y + top, right - left + 1, bottom - top + 1)));
            }
            *before = now;
        }
        changes
    }
}

/// What push messages need to know of the browser (KWEB_PUSH).
struct PushBrowser;

impl kweb_push::Browser for PushBrowser {
    fn may_notify(&self, _: &kweb_push::Who) -> bool {
        std::env::var("KWEB_ANSWERS").as_deref() == Ok("yes")
    }
    fn shows_notification(&self, who: &kweb_push::Who) -> bool {
        kweb::push::shows_notification(who)
    }
    fn is_open(&self, who: &kweb_push::Who) -> bool {
        kweb::push::is_open(who)
    }
    fn is_there(&self, who: &kweb_push::Who) -> bool {
        kweb::push::is_there(who)
    }
    fn tell(&self, word: kweb_push::Word) {
        println!("push: {word:?}");
        kweb::push::tell(word);
    }
}

fn main() {
    // (Without the hook, the pages of a thread that panicked would stand still unheard of.)
    kweb::page_process::be_one_if_asked(|_| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            previous(info);
            kweb::report_panic(&info.to_string());
        }));
    });
    env_logger::init();
    // (KWEB_PTRACE_ANY: any process of the user may attach a debugger to this one, where
    // the system lets only a parent do so otherwise. For looking at a hang.)
    if std::env::var_os("KWEB_PTRACE_ANY").is_some() {
        unsafe { libc::prctl(libc::PR_SET_PTRACER, libc::PR_SET_PTRACER_ANY, 0, 0, 0) };
    }
    let mut args = std::env::args().skip(1);
    let url = args.next().unwrap_or_else(|| "https://example.org/".into());
    let out = args.next().unwrap_or_else(|| "shot.png".into());
    let width: u32 = args.next().and_then(|s| s.parse().ok()).unwrap_or(1280);
    let height: u32 = args.next().and_then(|s| s.parse().ok()).unwrap_or(800);
    let script = args.next();
    let wait = Duration::from_millis(args.next().and_then(|s| s.parse().ok()).unwrap_or(1500));
    let first_script = args.next();
    let mut first_id = None;
    let mut asked = false;
    let mut answered = script.is_none();
    // (KWEB_THEN: a script asked KWEB_THEN_MS (3000) after the script's answer, and
    // printed too: to look at what a click by the script came to.)
    let then_script = std::env::var("KWEB_THEN").ok().filter(|s| !s.is_empty());
    let then_wait = Duration::from_millis(std::env::var("KWEB_THEN_MS").ok().and_then(|s| s.parse().ok()).unwrap_or(3000));
    let mut answered_at: Option<Instant> = None;
    // (KWEB_UNTIL: for a page that says when it has done, on machines of any speed. One
    // question at a time: a busy page answers late.)
    let until_script = std::env::var("KWEB_UNTIL").ok().filter(|s| !s.is_empty());
    let (mut until_id, mut until_at, mut until_true) = (None, Instant::now(), false);
    let mut then_asked = false;
    let mut then_answered = then_script.is_none();
    // (KWEB_PDF: the page is printed to this file at the end, on A4 with margins of half an
    // inch, or as KWEB_PDF_SETTINGS says (kweb::PrintSettings as JSON); KWEB_PDF_ASKED=1:
    // only if it asks for it, with window.print().)
    let pdf = std::env::var("KWEB_PDF").ok().map(|path| {
        let settings = std::env::var("KWEB_PDF_SETTINGS")
            .unwrap_or_else(|_| r#"{"width": 793.7, "height": 1122.5, "margins": [48, 48, 48, 48], "free_size": true, "backgrounds": true}"#.into());
        (path, serde_json::from_str::<kweb::PrintSettings>(&settings).expect("KWEB_PDF_SETTINGS"))
    });
    let only_if_asked = std::env::var_os("KWEB_PDF_ASKED").is_some();
    let mut pdf_asked = false;
    let mut pdf_done = pdf.is_none();

    // (KWEB_ACID3_RULES=1: with the older rules Acid3 tests, see `Config::acid3_rules`.)
    // (KWEB_RTC=open: the other side of a call sees this computer's address.)
    kweb::set_web_rtc(true, std::env::var("KWEB_RTC").as_deref() != Ok("open"));
    // (KWEB_SPELLING=<file.dic>[,<file.dic>…]: words in none of them are marked, but for those
    // in KWEB_SPELLING_WORDS.)
    let list = |name: &str| std::env::var(name).map(|list| list.split(',').map(str::to_owned).collect::<Vec<_>>()).unwrap_or_default();
    kweb::spelling::configure(Some(kweb::spelling::Settings {
        dictionaries: list("KWEB_SPELLING").into_iter().map(Into::into).collect(),
        words: list("KWEB_SPELLING_WORDS"),
    }));
    // (KWEB_SPEECH=<folder>: speech is turned into text with the models there; "off": not at
    // all. KWEB_SPEECH_MISSING=yes, no or failed: a page has to ask for them first, and hears
    // that half a second later.)
    let speech_missing = std::env::var("KWEB_SPEECH_MISSING").ok();
    let speech = std::env::var("KWEB_SPEECH").ok().filter(|folder| {
        kweb::set_speech_recognition(folder != "off");
        folder != "off"
    });
    let speech = speech.map(|folder| {
        let models = std::sync::Arc::new(FolderModels {
            store: kite_core::speech_models::Store::at(folder.into()),
            missing: std::sync::atomic::AtomicBool::new(speech_missing.is_some()),
        });
        kweb::dictation::set_models(models.clone());
        models
    });
    kweb::set_small_window(std::env::var("KWEB_PERMIT").as_deref() != Ok("no"));
    // (KWEB_PUSH=<folder>: push messages, from a distributor on the session bus: one of a
    // test's own. The subscriptions are kept in <folder>/profiles/shot/push. Without it pages
    // see the names, and can't subscribe; "off": they don't see them.)
    let push = std::env::var_os("KWEB_PUSH");
    kweb::set_push(push.as_deref() != Some(std::ffi::OsStr::new("off")));
    let push = push.filter(|base| base != "off").and_then(|base| {
        let base = std::path::PathBuf::from(base);
        kweb_push::Service::open(&base, &base.join("profiles/shot"), std::path::Path::new("/nonexistent"), Box::new(PushBrowser))
    });
    // The notifications of service workers are printed: "siteclick 0" clicks the last,
    // "sitepress <n>" its button, "siteaway 0" puts it away.
    let last_notice = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    let notice_shown = last_notice.clone();
    let engine = kweb::Engine::start(kweb::Config {
        acid3_rules: std::env::var_os("KWEB_ACID3_RULES").is_some(),
        // (KWEB_GPU=1: painted on the graphics card, read back; else in software.)
        painting: if std::env::var_os("KWEB_GPU").is_some() { kweb::Painting::Gpu } else { kweb::Painting::Software },
        // (KWEB_UA: another user agent.)
        user_agent: std::env::var("KWEB_UA").ok(),
        // (KWEB_NO_PDF: PDF documents not shown with pdf.js.)
        pdf_viewer_off: std::env::var_os("KWEB_NO_PDF").is_some(),
        // (KWEB_PROFILE=<folder>: cookies, storage and files kept there.)
        profile_dir: std::env::var_os("KWEB_PROFILE").map(Into::into),
        // (KWEB_CLIPBOARD=<folder>: a clipboard of files there, one a kind, named as the kind
        // with "_" for "/": text_plain, text_html, image_png.)
        clipboard: std::env::var("KWEB_CLIPBOARD").ok().map(|dir| std::sync::Arc::new(FolderClipboard(dir.into())) as std::sync::Arc<dyn kweb::Clipboard>),
        // (KWEB_ENABLE: engine features by their names in Servo's preferences, with commas.)
        enable: list("KWEB_ENABLE").into_iter().filter(|name| !name.is_empty()).collect(),
        // (KWEB_ANSWERS=yes or no: what sites have been answered about all they ask for.
        // KWEB_ANSWERS_TO=<part of an address>: yes only to those.)
        permissions: std::env::var("KWEB_ANSWERS").ok().map(|answer| {
            let to = std::env::var("KWEB_ANSWERS_TO").unwrap_or_default();
            std::sync::Arc::new(move |question: &kweb::PermissionQuestion| Some(answer == "yes" && question.page.contains(&to)))
                as std::sync::Arc<dyn Fn(&kweb::PermissionQuestion) -> Option<bool> + Send + Sync>
        }),
        // (KWEB_AUTOPLAY=sound: what is to be heard doesn't play of itself, as in Kite and
        // Firefox; "all": nothing does. Without it all does.)
        autoplay: std::env::var("KWEB_AUTOPLAY").ok().map(|blocks| {
            std::sync::Arc::new(move |_: &str, _: bool| match blocks.as_str() {
                "sound" => kweb::Autoplay::Silent,
                "all" => kweb::Autoplay::Nothing,
                _ => kweb::Autoplay::All,
            }) as std::sync::Arc<dyn Fn(&str, bool) -> kweb::Autoplay + Send + Sync>
        }),
        push,
        // (What a service worker opens is only told.)
        open_tab: Some(std::sync::Arc::new(|url: &str, container: &str, private: bool| println!("           opens {url} in {container:?}, private {private}"))),
        site_notices: Some(std::sync::Arc::new(move |notice| match notice {
            kweb::SiteNotice::Show { notice, private } => {
                notice_shown.store(notice.id, std::sync::atomic::Ordering::Relaxed);
                let icon = notice.icon.as_ref().map(|icon| (icon.width, icon.height));
                println!(
                    "site notice: {:?} {:?} of {}, icon {icon:?}, buttons {:?}, stays {}, silent {}, private {private}",
                    notice.title, notice.body, notice.origin, notice.buttons, notice.stays, notice.silent
                );
            }
            kweb::SiteNotice::Close(_) => println!("site notice: one is taken away"),
        })),
        // (As Kite has it; KWEB_PROCESSES=0: all pages in this process.)
        page_processes: true,
        // (KWEB_WEBGPU=1: pages have WebGPU.)
        webgpu: std::env::var_os("KWEB_WEBGPU").is_some(),
        ..Default::default()
    });
    kweb::set_certificate_exceptions(Box::new(|_, _| false));
    // (KWEB_CLEAR=1: cookies and storage forgotten first; KWEB_CLEAR_SITES=host,…: those sites'.)
    if std::env::var_os("KWEB_CLEAR").is_some() {
        engine.clear(true, true, false);
    }
    if let Ok(hosts) = std::env::var("KWEB_CLEAR_SITES") {
        engine.clear_sites(hosts.split(',').map(str::to_owned).collect());
    }
    // (KWEB_SCRIPTS: user scripts, as `world:when:frames:file` joined by `;`, `when` one
    // of start, end, idle and `frames` one of all, top. KWEB_WORLD: the world the script
    // arguments are evaluated in, with an `a` after the number in the frames as well.)
    if let Ok(list) = std::env::var("KWEB_SCRIPTS") {
        let scripts = list
            .split(';')
            .filter_map(|entry| {
                let mut parts = entry.splitn(4, ':');
                let (world, when, frames, file) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
                Some(kweb::UserScript {
                    name: file.to_owned(),
                    source: std::fs::read_to_string(file).expect("a readable script"),
                    world: world.parse().ok()?,
                    all_frames: frames == "all",
                    when: match when {
                        "start" => kweb::When::Start,
                        "end" => kweb::When::End,
                        _ => kweb::When::Idle,
                    },
                    in_private: true,
                })
            })
            .collect();
        kweb::set_user_scripts(scripts);
    }
    let world = std::env::var("KWEB_WORLD").unwrap_or_default();
    let all_frames = world.ends_with('a');
    let world: u32 = world.trim_end_matches('a').parse().unwrap_or(0);
    // (KWEB_SCALE: the scale of the screen, 1.25 say; width and height are the
    // screen's own pixels.)
    let scale = std::env::var("KWEB_SCALE").ok().and_then(|scale| scale.parse().ok()).unwrap_or(1.0);
    // (KWEB_LANGUAGES: the languages pages are asked for, "de-DE,de,en-US,en"; a browser
    // sends them with every request, and some sites refuse one that does not.)
    if let Ok(list) = std::env::var("KWEB_LANGUAGES") {
        let languages: Vec<String> = list.split(',').map(|l| l.trim().to_owned()).filter(|l| !l.is_empty()).collect();
        let header = languages
            .iter()
            .enumerate()
            .map(|(i, l)| if i == 0 { l.clone() } else { format!("{l};q={:.1}", (1.0 - 0.1 * i as f32).max(0.1)) })
            .collect::<Vec<_>>()
            .join(",");
        kweb::set_languages((!languages.is_empty()).then_some((languages, header)));
    }
    // (KWEB_HW_DECODE=0: video decoded by the processor, as Kite's setting "In kweb,
    // decode video with the graphics card" off.)
    if std::env::var("KWEB_HW_DECODE").is_ok_and(|v| v == "0") {
        kweb::set_hardware_video_decoding(false);
    }
    // Local storage off; fingerprint protection for "host:seed,…"; DNS over HTTPS,
    // "auto:https://…" or "secure:https://…".
    if std::env::var("KWEB_LOCAL_STORAGE").is_ok_and(|v| v == "0") {
        kweb::set_local_storage(false);
    }
    if let Ok(list) = std::env::var("KWEB_FINGERPRINT") {
        let sites = list.split(',').filter_map(|s| s.rsplit_once(':')).filter_map(|(h, seed)| Some((h.to_owned(), seed.parse().ok()?))).collect();
        kweb::set_fingerprint_sites(sites);
    }
    if let Ok(how) = std::env::var("KWEB_DOH") {
        let (mode, server) = how.split_once(':').unwrap_or(("auto", &how));
        kweb::set_dns_over_https(Some(server.to_owned()), mode == "secure");
    }
    // (KWEB_DNT=1: Do Not Track and Global Privacy Control said, as Kite says them by
    // default.)
    if std::env::var_os("KWEB_DNT").is_some() {
        kweb::set_privacy_signals(true, true);
    }
    // (KWEB_COOKIES=<file>: cookies put into the jar before the page is asked for, a line
    // each: the address it is set from, a tab, and the `Set-Cookie` line.)
    if let Ok(file) = std::env::var("KWEB_COOKIES") {
        let lines = std::fs::read_to_string(&file).expect("KWEB_COOKIES file");
        let cookies = lines.lines().filter_map(|line| line.split_once('\t')).map(|(url, cookie)| (url.trim().to_owned(), cookie.trim().to_owned())).collect();
        engine.set_cookies(cookies);
    }
    // (KWEB_PRIVATE=1: a private view.)
    // (KWEB_KEEP_FRAMES=0: animated pictures' frames decoded anew at each loop.)
    if std::env::var("KWEB_KEEP_FRAMES").as_deref() == Ok("0") {
        kweb::set_keep_animation_frames(false);
    }
    // (KWEB_CONTAINER=name: a view of that container.)
    let container = std::env::var("KWEB_CONTAINER").ok();
    // (KWEB_DARK=1: the page is told that the user prefers a dark look.)
    let dark = std::env::var_os("KWEB_DARK").map(|_| true);
    let view = engine.new_view(width, height, scale, &url, dark, std::env::var_os("KWEB_PRIVATE").is_some(), container.as_deref());
    // (KWEB_BESIDE=<address>: an ordinary view with that, in the same engine.)
    let _beside = std::env::var("KWEB_BESIDE").ok().map(|url| engine.new_view(width, height, scale, &url, dark, false, None));
    // (KWEB_FORCED_DARK=1: forced dark mode.)
    if std::env::var_os("KWEB_FORCED_DARK").is_some() {
        view.set_forced_dark(true);
    }
    // (For tracing a site's scripts, read by the engine itself: KWEB_JS_DUMP=<folder> for
    // every script compiled and every string made into code, a file each; KWEB_WORKER_PRELUDE=
    // <file> run in every worker before its own script, and what workers are sent and post
    // on standard error; KWEB_NET_ERRORS=1 for every request ending in a network error and
    // why, a refused one included.)
    // (KWEB_NET: each request as it is answered, with the headers sent and the cookies
    // the answer sets; KWEB_NET=full for all the answer's headers too.)
    let net = std::env::var("KWEB_NET").ok();
    if net.is_some() {
        view.watch_network(true);
    }
    let (tx, rx) = channel();
    view.set_notify(Some(Box::new(move || {
        let _ = tx.send(());
    })));

    // (KWEB_INPUT: the pointer, at times after the start, in milliseconds, in the
    // view's pixels: "9000 move 300,540; 9500 click 300,540; 9800 wheel 640,400,0,300";
    // "press x,y" and "release x,y" are the left button going down and up;
    // "back x,y" and "forward x,y" press the mouse's side buttons; "goback" and "goforward"
    // are the browser's Back and Forward; "reload" reloads, "reloadanew" too, past
    // the caches; "stop" stops;
    // "out": the pointer leaves the view.)
    let mut input: Vec<(u128, String, Vec<f32>, String)> = std::env::var("KWEB_INPUT")
        .unwrap_or_default()
        .split(';')
        .filter_map(|step| {
            let mut parts = step.split_whitespace();
            let at = parts.next()?.parse().ok()?;
            let what = parts.next()?.to_owned();
            let numbers = parts.next().unwrap_or("").split(',').filter_map(|n| n.parse().ok()).collect();
            Some((at, what, numbers, parts.collect::<Vec<_>>().join(" ")))
        })
        .collect();
    input.sort_by_key(|(at, _, _, _)| *at);
    input.reverse();

    let started = Instant::now();
    let mut finished: Option<Instant> = None;
    let mut last = None;
    let mut downloads: Vec<u64> = Vec::new();
    let mut frames = 0;
    let mut watched = Watched::asked();
    let mut sign_ins = 0;
    let mut video_pictures = 0;
    let mut leaving = None;
    // (KWEB_POPUPS=1: the views that the page opens stay; else they are closed at once.)
    let mut popups = std::env::var_os("KWEB_POPUPS").map(|_| Vec::new());
    // (KWEB_CLICK_WHEN=<script>: a click at the place it gives as "x,y", once it gives one.)
    let mut click_when = std::env::var("KWEB_CLICK_WHEN").ok();
    let mut click_asked = (Instant::now(), None);
    loop {
        let _ = rx.recv_timeout(Duration::from_millis(50));
        while input.last().is_some_and(|(at, _, _, _)| *at <= started.elapsed().as_millis()) {
            let (at, what, n, words) = input.pop().unwrap();
            let point = (n.first().copied().unwrap_or(0.0), n.get(1).copied().unwrap_or(0.0));
            match what.as_str() {
                "move" => view.mouse_move(point.0, point.1),
                "click" | "back" | "forward" | "rightclick" => {
                    let button = match what.as_str() {
                        "back" => kweb::Button::Back,
                        "forward" => kweb::Button::Forward,
                        "rightclick" => kweb::Button::Right,
                        _ => kweb::Button::Left,
                    };
                    view.mouse_move(point.0, point.1);
                    view.mouse_button(point.0, point.1, button, true);
                    view.mouse_button(point.0, point.1, button, false);
                }
                // ("press x,y" and "release x,y": the left button alone, for drags.)
                "press" | "release" => {
                    view.mouse_move(point.0, point.1);
                    view.mouse_button(point.0, point.1, kweb::Button::Left, what == "press");
                }
                // (A drag from another program, over the view: "dragtext x,y some text",
                // "dragurl x,y address" and "dragfile x,y path" enter with that at a place;
                // then "dragmove x,y", "dragleave", "dragdrop x,y".)
                "dragtext" | "dragurl" | "dragfile" => {
                    let item = match what.as_str() {
                        "dragtext" => vec![kweb::DragData::Text { mime: "text/plain".into(), data: words.clone() }],
                        "dragurl" => vec![
                            kweb::DragData::Text { mime: "text/uri-list".into(), data: words.clone() },
                            kweb::DragData::Text { mime: "text/plain".into(), data: words.clone() },
                        ],
                        // (Several with "|" between them.)
                        _ => words.split('|').map(|path| kweb::DragData::File(path.into())).collect(),
                    };
                    view.drag_enter(point.0, point.1, None, item, "copyMove", "");
                }
                "dragmove" => {
                    let answer = view.drag_move(point.0, point.1, "", Duration::from_millis(300));
                    println!("{at:>6} ms  answer   {answer}");
                }
                "dragleave" => view.drag_leave(),
                "dragdrop" => {
                    println!("{at:>6} ms  answer   {}", view.drag_answer());
                    view.drag_drop(point.0, point.1);
                }
                // ("escape": the Escape key, down and up.)
                // (The edit commands, as Kite's menus give them.)
                "copy" => view.edit(kweb::Edit::Copy),
                "cut" => view.edit(kweb::Edit::Cut),
                "paste" => view.edit(kweb::Edit::Paste),
                "pasteastext" => view.edit(kweb::Edit::PasteAsText),
                "undo" => view.edit(kweb::Edit::Undo),
                "redo" => view.edit(kweb::Edit::Redo),
                "escape" => {
                    for down in [true, false] {
                        view.key(kweb::KeyInput {
                            down,
                            key: kweb::keys::Key::Named(kweb::keys::NamedKey::Escape),
                            code: kweb::keys::Code::Escape,
                            location: kweb::keys::Location::Standard,
                            modifiers: kweb::keys::Modifiers::empty(),
                            repeat: false,
                        });
                    }
                }
                // ("key - Enter": a key by its name, down and up; "key - Shift+Enter" with Shift,
                // "key - Ctrl+z", "key - Ctrl+Shift+z" with Control; a letter, F2, the arrows.)
                "key" => {
                    let mut modifiers = kweb::keys::Modifiers::empty();
                    let mut name = &*words;
                    loop {
                        if let Some(rest) = name.strip_prefix("Shift+") {
                            modifiers |= kweb::keys::Modifiers::SHIFT;
                            name = rest;
                        } else if let Some(rest) = name.strip_prefix("Ctrl+") {
                            modifiers |= kweb::keys::Modifiers::CONTROL;
                            name = rest;
                        } else {
                            break;
                        }
                    }
                    use kweb::keys::{Code, Key, NamedKey};
                    let (key, code) = match name {
                        "Enter" => (Key::Named(NamedKey::Enter), Code::Enter),
                        "Backspace" => (Key::Named(NamedKey::Backspace), Code::Backspace),
                        "Delete" => (Key::Named(NamedKey::Delete), Code::Delete),
                        "Left" | "ArrowLeft" => (Key::Named(NamedKey::ArrowLeft), Code::ArrowLeft),
                        "Right" | "ArrowRight" => (Key::Named(NamedKey::ArrowRight), Code::ArrowRight),
                        "ArrowUp" => (Key::Named(NamedKey::ArrowUp), Code::ArrowUp),
                        "ArrowDown" => (Key::Named(NamedKey::ArrowDown), Code::ArrowDown),
                        "Home" => (Key::Named(NamedKey::Home), Code::Home),
                        "End" => (Key::Named(NamedKey::End), Code::End),
                        "F2" => (Key::Named(NamedKey::F2), Code::F2),
                        "F8" => (Key::Named(NamedKey::F8), Code::F8),
                        letter if letter.len() == 1 && letter.chars().all(|c| c.is_ascii_alphabetic()) => {
                            let shifted = modifiers.contains(kweb::keys::Modifiers::SHIFT);
                            let code = format!("Key{}", letter.to_ascii_uppercase()).parse().expect("a letter's key");
                            (Key::Character(if shifted { letter.to_ascii_uppercase() } else { letter.to_ascii_lowercase() }), code)
                        }
                        other => panic!("no such key here: {other}"),
                    };
                    for down in [true, false] {
                        view.key(kweb::KeyInput { down, key: key.clone(), code, location: kweb::keys::Location::Standard, modifiers, repeat: false });
                    }
                }
                // ("compose 2 text": what an input method composes, with the caret at 2;
                // "compose 2,0,3 text": the part from 0 to 3 being converted; "compose 0":
                // taken back; "commit - text": it has become that; "finish": the input
                // method is gone. "type - text": keys, "␣" for a space at an end.)
                // ("mute" and "unmute": the tab's sound; "leave", "leaveback", "leaveforward": may
                // the page be left? its answer comes as a script's.)
                "mute" | "unmute" => view.set_muted(what == "mute"),
                "forcedark" | "forcelight" => view.set_forced_dark(what == "forcedark"),
                // ("plmove" dx dy: the mouse while the pointer is held; "plfree": it is no longer.)
                "plmove" => view.pointer_moved(point.0 as f64, point.1 as f64),
                "plfree" => view.pointer_free(""),
                "leave" => leaving = Some(view.ask_to_leave(kweb::Leaving::For)),
                "leaveback" => leaving = Some(view.ask_to_leave(kweb::Leaving::Back)),
                "leaveforward" => leaving = Some(view.ask_to_leave(kweb::Leaving::Forward)),
                "compose" => view.compose(words.clone(), point.0 as u32, (n.len() == 3).then(|| (n[1] as u32, n[2] as u32))),
                "commit" => view.commit_text(words.clone()),
                "finish" => view.finish_composing(),
                "type" => {
                    for character in words.chars() {
                        for down in [true, false] {
                            view.key(kweb::KeyInput {
                                down,
                                key: kweb::keys::Key::Character(character.to_string().replace('␣', " ")),
                                code: kweb::keys::Code::Unidentified,
                                location: kweb::keys::Location::Standard,
                                modifiers: kweb::keys::Modifiers::empty(),
                                repeat: false,
                            });
                        }
                    }
                }
                "wheel" => view.wheel(point.0, point.1, n.get(2).copied().unwrap_or(0.0) as f64, n.get(3).copied().unwrap_or(0.0) as f64, false),
                // (What the user does in the small window: "videoplay", "videopause",
                // "videomute", "videosound", "videoseek 0 <second>", "videosize w,h", "videoback",
                // "videoclose".)
                "videoplay" => view.video_command(kweb::VideoCommand::Play),
                "videopause" => view.video_command(kweb::VideoCommand::Pause),
                "videomute" | "videosound" => view.video_command(kweb::VideoCommand::Mute(what == "videomute")),
                "videoseek" => view.video_command(kweb::VideoCommand::Seek(words.parse().unwrap_or(0.0))),
                "videosize" => view.small_window_sized(point.0 as i32, point.1 as i32, scale),
                "videoback" | "videoclose" => {
                    println!("{at:>6} ms  small window had {video_pictures} pictures");
                    view.small_window_closed(what == "videoclose");
                }
                // (The setting for WebGPU, turned while pages are open.)
                "gpuon" | "gpuoff" => kweb::set_webgpu(what == "gpuon"),
                "reload" => view.reload(),
                "reloadanew" => view.reload_anew(),
                // ("swlist"; "swfire 0 <event>": at each service worker there is, "swuser": as the
                // user's doing; "swoff", "swon"; "forget 0 <host>": a site's data; "forgetall".)
                "swlist" => {
                    for (about, size) in net_traits::service_workers::keeper::all() {
                        println!(
                            "{at:>6} ms  worker   {} in {:?}, {:?}, private {}, active {}, {size} bytes",
                            about.scope, about.within, about.container, about.private, about.active
                        );
                    }
                }
                "swfire" | "swuser" => {
                    for (about, _) in net_traits::service_workers::keeper::all() {
                        let scope = about.scope.to_string();
                        net_traits::service_workers::keeper::fire(about.id, &words, Vec::new(), what == "swuser", move |came| {
                            println!("fired at {scope}: {came:?}")
                        });
                    }
                }
                "siteclick" | "sitepress" => {
                    let button = (what == "sitepress").then_some(point.0 as usize);
                    kweb::site_notice_clicked(last_notice.load(std::sync::atomic::Ordering::Relaxed), button);
                }
                "siteaway" => kweb::site_notice_gone(last_notice.load(std::sync::atomic::Ordering::Relaxed)),
                "swoff" | "swon" => kweb::set_service_workers(what == "swon"),
                "forget" => engine.clear_sites(vec![words.clone()]),
                "forgetall" => engine.clear(true, true, false),
                "goback" => view.go_back(),
                "goforward" => view.go_forward(),
                "stop" => view.stop(),
                "out" => view.mouse_left(),
                _ => {}
            }
            println!("{at:>6} ms  input    {what} {n:?}");
        }
        for event in view.take_events() {
            let at = started.elapsed().as_millis();
            match event {
                kweb::Event::Network(kweb::NetworkEvent::Answered(exchange)) => {
                    println!(
                        "{at:>6} ms  net      #{} {} {} -> {} {} ({}, {})",
                        exchange.id, exchange.method, exchange.url, exchange.status, exchange.version, exchange.destination, exchange.mode
                    );
                    for (name, value) in &exchange.request_headers {
                        println!("{at:>6} ms  net        > {name}: {value}");
                    }
                    for (name, value) in &exchange.response_headers {
                        if net.as_deref() == Some("full") || name.eq_ignore_ascii_case("set-cookie") {
                            println!("{at:>6} ms  net        < {name}: {value}");
                        }
                    }
                }
                kweb::Event::Network(kweb::NetworkEvent::Failed { request, error, .. }) => {
                    println!("{at:>6} ms  net      FAILED {error}: {request:?}");
                }
                // (KWEB_NET_KEEP=<folder>: what each answer held goes into a file there,
                // named by the request's number.)
                kweb::Event::Network(kweb::NetworkEvent::Finished { id, content, length, .. }) => {
                    if let Ok(folder) = std::env::var("KWEB_NET_KEEP") {
                        let _ = std::fs::write(format!("{folder}/{id}.bin"), &content);
                    }
                    println!("{at:>6} ms  net      #{id} done, {length} bytes");
                }
                kweb::Event::Network(_) => {}
                kweb::Event::Frame => {
                    if let Some(frame) = view.take_frame() {
                        frames += 1;
                        // (KWEB_FRAMES: each painted frame's time, to see the frame rate.)
                        if std::env::var_os("KWEB_FRAMES").is_some() {
                            println!("{at:>6} ms  frame");
                        }
                        for (n, change) in watched.changes(&frame) {
                            println!("{at:>6} ms  watched  {n} {change}");
                        }
                        last = Some(frame);
                    }
                }
                // (KWEB_ACCEPT_CERTIFICATES=1: one that is not in order is accepted, and the page
                // asked for again.)
                kweb::Event::LoadFailed { url, certificate, reason } => {
                    println!("{at:>6} ms  failed   {url} {certificate:?} {reason}");
                    if let Some(bad) = certificate.filter(|bad| bad.overridable && std::env::var_os("KWEB_ACCEPT_CERTIFICATES").is_some()) {
                        let place = url.split('/').nth(2).unwrap_or("");
                        let host = place.rsplit_once(':').filter(|(_, port)| port.parse::<u16>().is_ok()).map_or(place, |(host, _)| host);
                        kweb::accept_certificate(host, &bad.fingerprint);
                        view.load(&url);
                    }
                }
                // (KWEB_SIGN_IN: "name:password" for servers that ask; a second and third,
                // after "|", for when they refuse. Nobody without it.)
                kweb::Event::SignIn(s) => {
                    println!("{at:>6} ms  sign in  {} {:?}{}", s.url, s.realm, if s.refused { " (refused)" } else { "" });
                    let logins = std::env::var("KWEB_SIGN_IN").unwrap_or_default();
                    let login = logins.split('|').nth(sign_ins).and_then(|login| login.split_once(':'));
                    sign_ins += 1;
                    view.answer_sign_in(s.id, login.map(|(name, password)| (name.to_owned(), password.to_owned())));
                }
                // (KWEB_DIALOGS: what a page's dialogs are answered, "no" without it: "ok",
                // "ok:text" for what a prompt is given, "none" to leave them open.)
                // (KWEB_PDF is where a page is printed to that asks for it.)
                kweb::Event::Dialog(d) if d.kind == kweb::DialogKind::Print => {
                    println!("{at:>6} ms  asks to be printed ({})", d.origin);
                    match &pdf {
                        Some((path, settings)) if !pdf_asked => {
                            pdf_asked = true;
                            view.print(settings.clone(), path.into(), Some(d.id));
                        }
                        _ => view.answer_dialog(d.id, false, String::new(), false),
                    }
                }
                kweb::Event::Printed { path, error } => {
                    println!(
                        "{at:>6} ms  printed  {} ({} bytes){}",
                        path.display(),
                        std::fs::metadata(&path).map_or(0, |m| m.len()),
                        error.map(|e| format!(": {e}")).unwrap_or_default()
                    );
                    pdf_done = true;
                }
                kweb::Event::Dialog(d) => {
                    println!("{at:>6} ms  dialog   {:?} of {} {:?} {:?}{}", d.kind, d.origin, d.message, d.value, if d.again { " (again)" } else { "" });
                    let answer = std::env::var("KWEB_DIALOGS").unwrap_or_default();
                    if answer != "none" {
                        let text = answer.strip_prefix("ok:").map_or(d.value, str::to_owned);
                        view.answer_dialog(d.id, answer.starts_with("ok"), text, false);
                    }
                }
                // (A page's menu: closed again, or with KWEB_MENU=<n> the misspelled word under
                // the pointer replaced by the suggestion of that number, from 0.)
                kweb::Event::ContextMenu(menu) => {
                    println!(
                        "{at:>6} ms  menu     editable {} selection {} misspelled {:?} {:?}",
                        menu.editable, menu.selection, menu.misspelled, menu.suggestions
                    );
                    let chosen = std::env::var("KWEB_MENU").ok().and_then(|n| menu.suggestions.get(n.parse::<usize>().ok()?).cloned());
                    view.answer_menu(menu.id, chosen.map(kweb::MenuAction::Replace));
                }
                kweb::Event::WantsSpeechModels { id, models } => {
                    println!("{at:>6} ms  speech   wants {models:?} ({id})");
                    let (speech, how) = (speech.clone(), speech_missing.clone());
                    std::thread::spawn(move || {
                        std::thread::sleep(Duration::from_millis(500));
                        let how = match how.as_deref() {
                            Some("yes") => kweb::dictation::Installed::Yes,
                            Some("failed") => kweb::dictation::Installed::Failed,
                            _ => kweb::dictation::Installed::Refused,
                        };
                        if let (Some(speech), kweb::dictation::Installed::Yes) = (speech, how) {
                            speech.missing.store(false, std::sync::atomic::Ordering::Relaxed);
                        }
                        kweb::dictation::answer(id, how);
                    });
                }
                kweb::Event::WantsNoSpeechModels(id) => println!("{at:>6} ms  speech   wants nothing more ({id})"),
                kweb::Event::TextField(field) => println!("{at:>6} ms  field    {field:?}"),
                // (A page's read of the clipboard: allowed, unless KWEB_PASTE=no.)
                kweb::Event::Files(files) => {
                    // (KWEB_FILES=<paths, a comma between them>: what the file dialog gives; without it, none.)
                    println!("{at:>6} ms  files    folder {}, multiple {}, {:?}", files.folder, files.multiple, files.extensions);
                    let paths = std::env::var("KWEB_FILES").ok().map(|paths| paths.split(',').map(Into::into).collect());
                    view.answer_files(files.id, paths);
                }
                kweb::Event::ClipboardRead(id) => {
                    let yes = std::env::var("KWEB_PASTE").as_deref() != Ok("no");
                    println!("{at:>6} ms  pasteask {}", if yes { "yes" } else { "no" });
                    view.answer_clipboard_read(id, yes);
                }
                kweb::Event::Url(url) => println!("{at:>6} ms  url      {url}"),
                kweb::Event::Title(title) => println!("{at:>6} ms  title    {title}"),
                kweb::Event::Cursor(cursor) => println!("{at:>6} ms  cursor   {cursor}"),
                kweb::Event::Navigating(url) => println!("{at:>6} ms  going to {url}"),
                kweb::Event::Load(load) => {
                    println!("{at:>6} ms  load     {load:?}");
                    if load == kweb::Load::Finished {
                        finished = Some(Instant::now());
                        if let (Some(script), None) = (&first_script, first_id) {
                            first_id = Some(view.evaluate(script));
                        }
                    }
                }
                kweb::Event::History { can_go_back, can_go_forward, .. } => println!("{at:>6} ms  history  back {can_go_back}, forward {can_go_forward}"),
                kweb::Event::Console { level, message, url, line, column, .. } => {
                    let place = if url.is_empty() { String::new() } else { format!("  [{url}:{line}:{column}]") };
                    println!("{at:>6} ms  console  {level}: {message}{place}")
                }
                kweb::Event::Message { world, top, url, level, text, .. } => {
                    println!("{at:>6} ms  world {world} ({}, {url})  {level}: {text}", if top { "top" } else { "frame" })
                }
                kweb::Event::Capturing { camera, microphone } => println!("{at:>6} ms  has      camera {camera}, microphone {microphone}"),
                kweb::Event::Crashed(reason) => println!("{at:>6} ms  crashed  {reason}"),
                kweb::Event::NoPageLeft => println!("{at:>6} ms  no page left"),
                kweb::Event::PaintingLost(reason) => println!("{at:>6} ms  painting lost  {reason}"),
                kweb::Event::EngineEnded(reason) => println!("{at:>6} ms  engine ended  {reason}"),
                kweb::Event::Tooltip(text) => println!("{at:>6} ms  tooltip  {text:?}"),
                kweb::Event::DragStart(start) => println!("{at:>6} ms  dragstart {start:?}"),
                kweb::Event::DropOpen(addresses) => println!("{at:>6} ms  dropopen {addresses:?}"),
                // (KWEB_DOWNLOADS: a folder downloads are saved in, by the names they come with.)
                kweb::Event::Download { id, url, file_name, mime, total } => {
                    println!("{at:>6} ms  download {id} {file_name} ({mime}, {total:?}) from {url}");
                    match std::env::var("KWEB_DOWNLOADS") {
                        Ok(folder) => {
                            let accepted = kweb::downloads::accept(id, &std::path::Path::new(&folder).join(&file_name));
                            downloads.push(id);
                            println!("{at:>6} ms  download {id} saved in {folder}: {accepted}");
                            // (KWEB_DOWNLOAD_CANCEL: called off half a second later.)
                            if std::env::var_os("KWEB_DOWNLOAD_CANCEL").is_some() {
                                std::thread::spawn(move || {
                                    std::thread::sleep(Duration::from_millis(500));
                                    kweb::downloads::cancel(id);
                                });
                            }
                        }
                        Err(_) => kweb::downloads::cancel(id),
                    }
                }
                kweb::Event::Favicon => {
                    println!("{at:>6} ms  favicon");
                    // (KWEB_FAVICON: a file to write the page's icon to, as a PNG.)
                    if let (Ok(file), Some(icon)) = (std::env::var("KWEB_FAVICON"), view.take_favicon()) {
                        image::save_buffer(&file, &icon.pixels, icon.width, icon.height, image::ColorType::Rgba8).expect("write the icon");
                        println!("{at:>6} ms  favicon  {}x{} written to {file}", icon.width, icon.height);
                    }
                }
                kweb::Event::Evaluated { id, .. } if Some(id) == first_id => {}
                kweb::Event::Evaluated { id, result } if Some(id) == click_asked.1 => {
                    click_asked.1 = None;
                    let place: Vec<f32> = result.unwrap_or_default().trim_matches('"').split(',').filter_map(|n| n.parse().ok()).collect();
                    if let [x, y] = place[..] {
                        println!("{at:>6} ms  clicks   {x},{y}");
                        click_when = None;
                        view.mouse_move(x, y);
                        view.mouse_button(x, y, kweb::Button::Left, true);
                        view.mouse_button(x, y, kweb::Button::Left, false);
                    }
                }
                kweb::Event::Opened { view, .. } => {
                    if let Some(popups) = &mut popups {
                        popups.push(view);
                    }
                }
                kweb::Event::AutoplayBlocked => println!("{at:>6} ms  autoplay blocked"),
                kweb::Event::Evaluated { id, result } if Some(id) == until_id => {
                    until_id = None;
                    until_true |= result.is_ok_and(|value| value == "true");
                }
                kweb::Event::Evaluated { id, result } if Some(id) == leaving => println!("{at:>6} ms  may leave {result:?}"),
                // (KWEB_PERMIT=no: what the page asks for is refused, as is the pointer.)
                kweb::Event::Permission { id, what } => {
                    let yes = std::env::var("KWEB_PERMIT").as_deref() != Ok("no");
                    println!("{at:>6} ms  asks for {what:?}: {yes}");
                    view.answer_permission(id, yes);
                }
                kweb::Event::KeepsScreenOn(on) => println!("{at:>6} ms  keeps the screen on: {on}"),
                kweb::Event::HoldPointer { unadjusted } => {
                    let yes = std::env::var("KWEB_PERMIT").as_deref() != Ok("no");
                    println!("{at:>6} ms  wants the pointer (unadjusted: {unadjusted}): {yes}");
                    if yes {
                        view.pointer_held();
                    } else {
                        view.pointer_free("Not here.");
                    }
                }
                // (The small window: always there, 400 wide. KWEB_VIDEO_PNG: a file for its
                // newest picture. KWEB_PERMIT=no: there is none.)
                kweb::Event::SmallWindow(kweb::SmallWindow::Open { width, height }) => {
                    println!("{at:>6} ms  small window for {width}x{height}");
                    view.small_window_sized(400, (400 * height / width.max(1)) as i32, scale);
                }
                kweb::Event::SmallWindow(kweb::SmallWindow::Picture) => {
                    if let Some(mut picture) = view.take_video_picture() {
                        video_pictures += 1;
                        if let Ok(file) = std::env::var("KWEB_VIDEO_PNG") {
                            picture.pixels.chunks_exact_mut(4).for_each(|pixel| pixel.swap(0, 2));
                            image::save_buffer(&file, &picture.pixels, picture.width, picture.height, image::ColorType::Rgba8).expect("write the picture");
                        }
                    }
                }
                kweb::Event::SmallWindow(kweb::SmallWindow::State(state)) => println!("{at:>6} ms  small window {state:?}"),
                kweb::Event::SmallWindow(kweb::SmallWindow::Close) => println!("{at:>6} ms  small window closed after {video_pictures} pictures"),
                kweb::Event::Notice(notice) => println!("{at:>6} ms  notice   {:?} {:?} of {}", notice.title, notice.body, notice.origin),
                kweb::Event::NoticeClosed(_) => println!("{at:>6} ms  a notice is taken away"),
                kweb::Event::BringUp => println!("{at:>6} ms  comes to the front"),
                kweb::Event::FreePointer => println!("{at:>6} ms  lets go of the pointer"),
                kweb::Event::AsksToLeave(asks) => println!("{at:>6} ms  asks to leave: {asks}"),
                kweb::Event::Evaluated { result, .. } => {
                    if answered && then_asked {
                        then_answered = true;
                    }
                    if !answered {
                        answered = true;
                        answered_at = Some(Instant::now());
                    }
                    match result {
                        Ok(value) => println!("{at:>6} ms  script   {value}"),
                        Err(error) => println!("{at:>6} ms  script failed: {error}"),
                    }
                }
                _ => {}
            }
        }
        if let (Some(script), None) = (&click_when, click_asked.1) {
            if finished.is_some() && click_asked.0.elapsed() > Duration::from_millis(250) {
                click_asked = (Instant::now(), Some(view.evaluate(script)));
            }
        }
        // A little time after the load for late pictures and fonts.
        if let (Some(script), true, None, false) = (&until_script, finished.is_some(), until_id, until_true) {
            if until_at.elapsed() > Duration::from_secs(1) {
                until_at = Instant::now();
                until_id = Some(view.evaluate(script));
            }
        }
        let settled = until_true || finished.is_some_and(|t| t.elapsed() > wait);
        if settled && !asked {
            asked = true;
            if let Some(script) = &script {
                // (KWEB_FORMAT: the world whose __kwebFormat describes the outcome.)
                match std::env::var("KWEB_FORMAT").ok().and_then(|w| w.parse().ok()) {
                    Some(format) => view.evaluate_formatted(format, script),
                    None => view.evaluate_in(world, all_frames, script),
                };
            }
        }
        if let (Some(script), Some(at), false) = (&then_script, answered_at, then_asked) {
            if at.elapsed() > then_wait {
                then_asked = true;
                view.evaluate_in(world, all_frames, script);
            }
        }
        if settled && answered && then_answered && !pdf_asked && !only_if_asked {
            if let Some((path, settings)) = &pdf {
                pdf_asked = true;
                view.print(settings.clone(), path.into(), None);
            }
        }
        if (settled && answered && then_answered && pdf_done) || started.elapsed() > wait + then_wait + Duration::from_secs(40) {
            break;
        }
    }
    for id in &downloads {
        println!("download {id}: {:?}", kweb::downloads::state(*id));
    }
    println!("{frames} frames in {} ms", started.elapsed().as_millis());
    match last {
        Some(frame) => {
            image::save_buffer(&out, &frame.pixels, frame.width, frame.height, image::ColorType::Rgba8).expect("write the picture");
            println!("wrote {out} ({}x{})", frame.width, frame.height);
        }
        None => {
            println!("no frame was painted");
            std::process::exit(1);
        }
    }
    engine.shutdown();
}
