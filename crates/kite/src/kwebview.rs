//! kweb, Kite's own web engine (`crates/kweb`), as cpp/kwebview.cpp sees it: a C ABI
//! over one engine and its views. The engine starts with the first view.
//!
//! A view's events come as a JSON list (`kweb_view_events`); its pictures as plain
//! bytes. The engine calls a view's `notify` from its own thread, so the C++ side only
//! schedules the pick-up there.

use crate::ffi::KiteBuf;
use crate::state::app;
use kweb::keys::{Code, Key, Location, Modifiers, NamedKey};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_void, CStr};
use std::sync::{Arc, Mutex, OnceLock};

extern "C" {
    /// The clipboard's text as the user interface last saw it (malloc'd, or null).
    fn kite_cpp_kweb_clipboard_text() -> *mut c_char;
    /// Puts text on the clipboard, from any thread.
    fn kite_cpp_kweb_set_clipboard_text(text: *const c_char, len: usize);
    /// All the clipboard holds of text, HTML and pictures, packed (see `unpack`; malloc'd, or
    /// null), from any thread but the user interface's own.
    fn kite_cpp_kweb_clipboard_read(len: *mut usize) -> *mut u8;
    /// Puts these kinds there at once, packed as `read` gives them, from any thread.
    fn kite_cpp_kweb_clipboard_write(packed: *const u8, len: usize);
}

/// Kinds and their bytes as Kite's C++ packs them: for each, the name's length (32 bits, little
/// endian), the name, the data's length, the data.
fn unpack(mut packed: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut take = || -> Option<Vec<u8>> {
        let n = u32::from_le_bytes(packed.get(..4)?.try_into().ok()?) as usize;
        let part = packed.get(4..4 + n)?.to_vec();
        packed = &packed[4 + n..];
        Some(part)
    };
    let mut kinds = Vec::new();
    while let (Some(kind), Some(data)) = (take(), take()) {
        kinds.push((String::from_utf8_lossy(&kind).into_owned(), data));
    }
    kinds
}

fn pack(kinds: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    for (kind, data) in kinds {
        for part in [kind.as_bytes(), data.as_slice()] {
            out.extend_from_slice(&(part.len() as u32).to_le_bytes());
            out.extend_from_slice(part);
        }
    }
    out
}

struct DesktopClipboard;

impl kweb::Clipboard for DesktopClipboard {
    fn text(&self) -> Option<String> {
        // SAFETY: a function of Kite's C++ (`cpp/`), with the C signature declared above; it
        // gives back null or a NUL-terminated copy made with `malloc`, which is ours to
        // free, and is freed once, after it is copied.
        unsafe {
            let p = kite_cpp_kweb_clipboard_text();
            if p.is_null() {
                return None;
            }
            let text = CStr::from_ptr(p).to_string_lossy().into_owned();
            libc::free(p.cast());
            Some(text)
        }
    }
    fn set_text(&self, text: &str) {
        // SAFETY: a function of Kite's C++ (`cpp/`), with the C signature declared above; it
        // reads `text.len()` bytes of `text` (no NUL needed) during the call.
        unsafe { kite_cpp_kweb_set_clipboard_text(text.as_ptr().cast(), text.len()) }
    }
    fn read(&self) -> Vec<(String, Vec<u8>)> {
        let mut len = 0usize;
        // SAFETY: a function of Kite's C++ (`cpp/`), with the C signature declared above; it
        // writes the length to `len` and gives back null or `len` bytes made with `malloc`,
        // which are ours to free, and are freed once, after they are copied.
        unsafe {
            let p = kite_cpp_kweb_clipboard_read(&mut len);
            if p.is_null() {
                return Vec::new();
            }
            let kinds = unpack(std::slice::from_raw_parts(p, len));
            libc::free(p.cast());
            kinds
        }
    }
    fn write(&self, items: Vec<(String, Vec<u8>)>) {
        let packed = pack(&items);
        // SAFETY: a function of Kite's C++ (`cpp/`), with the C signature declared above; it
        // reads `packed.len()` bytes of `packed` during the call.
        unsafe { kite_cpp_kweb_clipboard_write(packed.as_ptr(), packed.len()) }
    }
}

#[cfg(test)]
mod clipboard_tests {
    #[test]
    fn packed_both_ways() {
        let kinds = vec![("text/plain".to_owned(), b"hi".to_vec()), ("image/png".to_owned(), vec![0, 1, 2, 255])];
        assert_eq!(super::unpack(&super::pack(&kinds)), kinds);
        assert_eq!(super::unpack(&[3, 0, 0]), vec![]);
    }
}

/// Hands kweb the addresses of Kite's history, which is what makes a link a visited one
/// (`:visited`) in the pages kweb shows: when the engine starts, and anew whenever
/// history was removed. Not a private Kite's: it has no history to show.
pub(crate) fn sync_visited_links() {
    kweb::clear_visited();
    let a = app();
    if a.private {
        return;
    }
    if let Ok(urls) = kite_core::history::urls(&a.shared.db()) {
        for url in urls {
            kweb::add_visited(&url);
        }
    }
}

/// History was removed. (Nothing to do before the engine runs: it reads the history
/// when it starts.)
pub(crate) fn history_removed() {
    if STARTED.get().is_some() {
        sync_visited_links();
    }
}

/// The languages for pages (Settings → Browsing), as QtWebEngine's pages are asked for
/// them: the `Accept-Language` header and `navigator.languages`.
pub(crate) fn languages_changed() {
    let languages = kite_core::util::page_languages(&app().shared.settings().get_str("web.languages"));
    let header = kite_core::util::accept_language_header(&languages);
    kweb::set_languages((!languages.is_empty()).then_some((languages, header)));
}

/// The spelling of what is typed in kweb's pages (Settings → Browsing): the dictionaries of
/// the languages chosen, and the user's own words.
pub(crate) fn spelling_changed() {
    let (on, languages, words) = {
        let settings = app().shared.settings();
        let list = |key: &str| serde_json::from_value::<Vec<String>>(settings.get(key)).unwrap_or_default();
        (settings.get_bool("web.spellcheck"), list("web.spellcheckLanguages"), list("web.spellcheckWords"))
    };
    let settings = on.then(|| {
        let mut installed = kweb::spelling::dictionaries::installed();
        let names: Vec<String> = installed.keys().cloned().collect();
        let dictionaries = kite_core::util::spell_languages(&languages, &names).iter().filter_map(|name| installed.remove(name)).collect();
        kweb::spelling::Settings { dictionaries, words }
    });
    kweb::spelling::configure(settings);
}

/// At most 60 frames a second in kweb's pages, whatever the screen's rate (Settings →
/// Browsing; `kweb::set_frame_rate_cap`).
pub(crate) fn frame_rate_cap_changed() {
    let capped = app().shared.settings().get_bool("engine.kwebFrameRate60");
    kweb::set_frame_rate_cap(capped.then_some(60.));
}

/// Whether, and how long after, a tab that has gone to another site lets go of the pages
/// it kept of the site it left (Settings → Browsing; `kweb::set_left_site_release`).
pub(crate) fn left_site_release_changed() {
    let after = {
        let settings = app().shared.settings();
        settings.get_bool("engine.kwebReleaseLeftSites").then(|| settings.get_i64("engine.kwebLeftSiteSeconds").clamp(0, 3600) as u64)
    };
    kweb::set_left_site_release(after);
}

/// Calls and data between browsers (Settings → Privacy; `kweb::set_web_rtc`).
pub(crate) fn web_rtc_changed() {
    let settings = app().shared.settings();
    let (on, hides) = (settings.get_bool("privacy.webrtc"), settings.get_bool("privacy.webrtcPublicOnly"));
    drop(settings);
    kweb::set_web_rtc(on, hides);
}

/// Speech to text for pages (Settings → Privacy; `kweb::set_speech_recognition`).
pub(crate) fn speech_recognition_changed() {
    let on = app().shared.settings().get_bool("privacy.speechRecognition");
    if !on {
        crate::dictation::stop("");
    }
    kweb::set_speech_recognition(on);
}

/// Whether pages that ask for it are cross-origin isolated (Settings → Browsing;
/// `kweb::set_cross_origin_isolation`).
pub(crate) fn cross_origin_isolation_changed() {
    let on = app().shared.settings().get_bool("engine.kwebCrossOriginIsolation");
    kweb::set_cross_origin_isolation(on);
}

/// Clears cookies, what else sites stored, and/or the cache in kweb's own store, of a
/// container or ("") outside them (containers.rs): through the engine while it runs, else
/// in its files.
pub(crate) fn clear(id: &str, cookies: bool, storage: bool, cache: bool) {
    match (STARTED.get().is_some(), id) {
        (true, "") => engine().clear(cookies, storage, cache),
        (true, id) => engine().clear_container(id, cookies, storage, cache),
        (false, id) => {
            clear_files(id, cookies, storage, cache);
            if storage {
                let id = id.to_owned();
                crate::push::clear(move |who| who.container == id);
            }
        }
    }
}

/// The files `clear` is about, deleted: for when no engine holds them.
pub(crate) fn clear_files(id: &str, cookies: bool, storage: bool, cache: bool) {
    let profile = app().shared.profile.root.join("kweb");
    let dir = if id.is_empty() { profile } else { kweb::Engine::container_dir(&profile, id) };
    kweb::Engine::clear_stored(&dir, cookies, storage, cache);
}

/// kweb's cookies of these very domains (`under`: and of names under them), and nothing else
/// of the sites (an extension's `browsingData.removeCookies` with `hostnames`, and a
/// container's cookies kept "until Kite closes"): a container's, or the profile's own (`None`).
pub(crate) fn forget_cookies_of(container: Option<&str>, domains: Vec<String>, under: bool) {
    if STARTED.get().is_some() {
        engine().forget_cookies_of(container, domains, under);
    } else {
        let dir = container.map_or_else(kweb_dir, |id| kweb::Engine::container_dir(&kweb_dir(), id));
        kweb::Engine::forget_stored_cookies_of(&dir, &domains, under);
    }
}

/// Sites whose cookies are deleted (one in Settings, those kept "until Kite closes"): kweb
/// forgets theirs too, now or as it starts.
pub(crate) fn clear_sites(hosts: Vec<String>) {
    if hosts.is_empty() {
        return;
    }
    if STARTED.get().is_some() {
        engine().clear_sites(hosts);
    } else {
        PENDING_SITES.lock().unwrap_or_else(|e| e.into_inner()).extend(hosts);
    }
}
static PENDING_SITES: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Whether kweb runs. (It starts with the first page it is to show.)
pub(crate) fn is_started() -> bool {
    STARTED.get().is_some()
}

/// kweb's cookies, of a container or (`None`) outside them, never a private window's: from the
/// engine, or from the jar it keeps if it hasn't started this run (read again only when the
/// file changes: the list in Settings asks each second). Sites whose clearing waits for the
/// engine are left out.
pub(crate) fn cookies(container: Option<&str>) -> Vec<kite_core::shared::Cookie> {
    let listed = match container {
        _ if is_started() => engine().cookies(container),
        None => stored_cookies(),
        Some(id) => return kweb::Engine::stored_cookies(&kweb::Engine::container_dir(&kweb_dir(), id)).into_iter().map(cookie).collect(),
    };
    if container.is_some() {
        return listed.into_iter().map(cookie).collect();
    }
    let pending = PENDING_SITES.lock().unwrap_or_else(|e| e.into_inner()).iter().map(|h| crate::ffi::site_of(h)).filter(|s| !s.is_empty()).collect::<Vec<_>>();
    listed.into_iter().filter(|c| pending.is_empty() || !pending.contains(&crate::ffi::site_of(c.domain.trim_start_matches('.')))).map(cookie).collect()
}

/// A cookie of kweb's, as Kite has those of both engines.
pub(crate) fn cookie(c: kweb::Cookie) -> kite_core::shared::Cookie {
    kite_core::shared::Cookie {
        name: c.name,
        value: c.value,
        domain: c.domain,
        path: c.path,
        secure: c.secure,
        http_only: c.http_only,
        session: c.session,
        expiration_date: c.expires,
        same_site: c.same_site,
        partition: c.partition,
    }
}

/// Sets a cookie in kweb, in a container or outside them (an extension's `cookies.set`), and
/// says what kweb has of it then: None if it is one that ends at once, Err if its address may
/// not set it. (The engine starts for it: one for the session is nowhere else.)
pub(crate) fn keep_cookie(container: Option<&str>, cookie: kweb::NewCookie) -> Result<Option<kweb::Cookie>, ()> {
    engine().keep_cookie(container, cookie)
}

fn kweb_dir() -> std::path::PathBuf {
    app().shared.profile.root.join("kweb")
}

fn stored_cookies() -> Vec<kweb::Cookie> {
    static CACHE: Mutex<Option<(Option<std::time::SystemTime>, Vec<kweb::Cookie>)>> = Mutex::new(None);
    let dir = kweb_dir();
    let changed =
        ["cookie_jar.json.sealed", "cookie_jar.json"].iter().filter_map(|name| std::fs::metadata(dir.join(name)).and_then(|m| m.modified()).ok()).max();
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    match &*cache {
        Some((when, cookies)) if *when == changed => cookies.clone(),
        _ => {
            let cookies = if changed.is_some() { kweb::Engine::stored_cookies(&dir) } else { Vec::new() };
            *cache = Some((changed, cookies.clone()));
            cookies
        }
    }
}

/// Forgets one of kweb's cookies (as `cookies` gave it), or with `partition` None those of all
/// partitions: in the engine, or in the jar it keeps if it hasn't started this run.
pub(crate) fn forget_cookie(container: Option<&str>, domain: &str, path: &str, name: &str, partition: Option<Option<String>>) {
    if is_started() {
        engine().forget_cookie(container, domain, path, name, partition);
    } else {
        let dir = container.map_or_else(kweb_dir, |id| kweb::Engine::container_dir(&kweb_dir(), id));
        kweb::Engine::forget_stored_cookie(&dir, domain, path, name, partition.as_ref().map(Option::as_deref));
    }
}

/// The service workers sites have registered in kweb (of the profile, as `cookies`).
pub(crate) fn service_workers() -> Vec<kweb::ServiceWorker> {
    let dir = kweb_dir();
    let pending = PENDING_SITES.lock().unwrap_or_else(|e| e.into_inner()).iter().map(|h| crate::ffi::site_of(h)).filter(|s| !s.is_empty()).collect::<Vec<_>>();
    let mut all = kweb::service_workers(STARTED.get().is_none().then_some(dir.as_path()));
    all.retain(|worker| pending.is_empty() || !pending.contains(&crate::ffi::site_of(&worker.host)));
    all
}

pub(crate) fn forget_service_worker(id: u64) {
    let dir = kweb_dir();
    kweb::forget_service_worker(STARTED.get().is_none().then_some(dir.as_path()), id);
}

/// QtWebEngine's cookies (of the profile, not of private windows or containers) into
/// kweb's jar, so what one is logged in to the other is too: now, or as kweb starts.
/// Each as glue.cpp's `cookieJson` tells it. How many were handed over.
pub(crate) fn copy_cookies(cookies: &[serde_json::Value]) -> usize {
    let lines: Vec<(String, String)> = cookies.iter().filter_map(set_cookie_line).collect();
    let n = lines.len();
    if n == 0 {
        return 0;
    }
    if STARTED.get().is_some() {
        engine().set_cookies(lines);
    } else {
        PENDING_COOKIES.lock().unwrap_or_else(|e| e.into_inner()).extend(lines);
    }
    n
}
static PENDING_COOKIES: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

/// A cookie as QtWebEngine tells it, as a `Set-Cookie` line and the address it comes
/// from: a host's own (no leading dot) without a domain, so it stays the host's; one
/// for the session without an expiry.
fn set_cookie_line(c: &serde_json::Value) -> Option<(String, String)> {
    let name = c["name"].as_str().filter(|n| !n.is_empty())?;
    let value = c["value"].as_str().unwrap_or("");
    let domain = c["domain"].as_str().filter(|d| !d.is_empty())?;
    if name.contains([';', '\r', '\n']) || value.contains([';', '\r', '\n']) || domain.contains(['/', ';', ' ']) {
        return None;
    }
    let host = domain.trim_start_matches('.');
    let secure = c["secure"].as_bool().unwrap_or(false);
    let path = c["path"].as_str().filter(|p| p.starts_with('/') && !p.contains(';')).unwrap_or("/");
    let mut line = format!("{name}={value}; Path={path}");
    if domain.starts_with('.') {
        line.push_str(&format!("; Domain={host}"));
    }
    if secure {
        line.push_str("; Secure");
    }
    if c["httpOnly"].as_bool().unwrap_or(false) {
        line.push_str("; HttpOnly");
    }
    line.push_str(match c["sameSite"].as_str() {
        Some("strict") => "; SameSite=Strict",
        Some("no_restriction") => "; SameSite=None",
        Some("lax") => "; SameSite=Lax",
        // (It said nothing, which is not the same.)
        _ => "",
    });
    let session = c["session"].as_bool().unwrap_or(true);
    let expires = c["expirationDate"].as_f64().unwrap_or(0.0) as i64;
    if !session && expires > 0 {
        let at = std::time::UNIX_EPOCH + std::time::Duration::from_secs(expires as u64);
        line.push_str(&format!("; Expires={}", httpdate::fmt_http_date(at)));
    }
    Some((format!("{}://{host}{path}", if secure { "https" } else { "http" }), line))
}

/// A page was visited (in a tab of either engine): links to it are visited ones now.
pub(crate) fn add_visited_link(url: &str) {
    kweb::add_visited(url)
}

/// The desktop's accent colour ("#rrggbb"), told by the user interface before the engine
/// starts (`kweb_set_accent`); empty if it was not.
static DESKTOP_ACCENT: Mutex<String> = Mutex::new(String::new());

/// The desktop's accent colour, as "#rrggbb": for the form controls of kweb's pages.
#[no_mangle]
pub unsafe extern "C" fn kweb_set_accent(color: *const c_char) {
    crate::ffi::guard("kweb_set_accent", || {
        // SAFETY: `color` is null or a NUL-terminated string C++ keeps for the call.
        unsafe {
            if color.is_null() {
                return;
            }
            let color = std::ffi::CStr::from_ptr(color).to_string_lossy().into_owned();
            // (Only a colour written so: it goes into a style sheet.)
            if color.len() == 7 && color.starts_with('#') && color[1..].chars().all(|c| c.is_ascii_hexdigit()) {
                *DESKTOP_ACCENT.lock().unwrap_or_else(|e| e.into_inner()) = color;
            }
        }
    })
}

fn engine() -> &'static kweb::Engine {
    static ENGINE: OnceLock<kweb::Engine> = OnceLock::new();
    ENGINE.get_or_init(|| {
        let a = app();
        sync_visited_links();
        let filter: kweb::RequestFilter = Arc::new(crate::kweb_requests::decide);
        // (Each read on its own: the settings are behind a mutex, and a guard taken in
        // the call below would be held to its end.)
        let acid3_rules = a.shared.settings().get_bool("engine.kwebAcid3Rules");
        // Form controls as the desktop draws them (css/kweb-controls.css), in its accent
        // colour or in Breeze's blue. Read once, here: a change counts from the next start.
        if a.shared.settings().get_bool("engine.kwebDesktopControls") {
            let accent = Some(DESKTOP_ACCENT.lock().unwrap_or_else(|e| e.into_inner()).clone())
                .filter(|accent| !accent.is_empty() && a.shared.settings().get_bool("engine.kwebDesktopAccent"))
                .unwrap_or_else(|| "#3daee9".to_owned());
            kweb::set_control_styles(include_str!("css/kweb-controls.css").replace("__KITE_ACCENT__", &accent));
        }
        let back_forward_pages = a.shared.settings().get_i64("engine.kwebBackForwardPages").clamp(0, 20) as usize;
        let painting = if a.shared.settings().get_bool("engine.kwebGpu") {
            match *GPU_SHARE.lock().unwrap_or_else(|e| e.into_inner()) {
                Some(share) => kweb::Painting::GpuShared(share),
                None => kweb::Painting::Gpu,
            }
        } else {
            kweb::Painting::Software
        };
        // The user agent (Settings → Browsing): Kite's own is kweb's Firefox identity,
        // "kweb, naming Servo" Servo's own, another browser's that one. Each request's
        // TLS and HTTP/2 follow the user agent it is sent with (servo-net), a site's own
        // as well.
        let user_agent = Some(kweb_user_agent(None));
        // The proxy (Settings → Privacy), as QtWebEngine's pages and Kite's own requests
        // take it: that one, none, or the environment's ("system"). One that can't be used
        // goes nowhere (kite_core::net), as for them.
        let route = kite_core::net::route();
        let proxy = match (&route, route.proxy_address()) {
            (_, Some(address)) => Some(address),
            (kite_core::net::Route::Direct, _) => Some(String::new()),
            _ => None,
        };
        kweb::set_device_salt(device_salt(&a.shared.profile.root.join("kweb")));
        // (Before the engine starts: it begins with preferences of its own.)
        web_rtc_changed();
        speech_recognition_changed();
        if std::path::Path::new("/.flatpak-info").exists() {
            kweb::set_camera_door(kweb::CameraDoor {
                present: Box::new(kite_core::camera::present),
                open: Box::new(|| kite_core::camera::open().map_err(|e| e.to_string())),
            });
        }
        // (Read here: in one statement with another, the second would wait for ever for the
        // first to let go of the settings.)
        let pdf_viewer_off = !a.shared.settings().get_bool("web.pdfViewer");
        let page_processes = a.shared.settings().get_bool("engine.kwebProcesses");
        let push = crate::push::for_engine();
        let webgpu = a.shared.settings().get_bool("engine.kwebWebGpu");
        kweb::set_cookie_watch(crate::cookies::watch_kweb());
        let engine = kweb::Engine::start(kweb::Config {
            profile_dir: Some(a.shared.profile.root.join("kweb")),
            private_dir: kite_core::util::memory_dir(),
            user_agent,
            proxy,
            // A site's own (Site Settings), as QtWebEngine's pages get it.
            site_user_agent: Some(Arc::new(|host: &str| app().privacy.site_user_agent_kweb(host, &kweb::servo_user_agent()))),
            // Cookies as QtWebEngine's pages have them (glue.cpp's cookie filter): the site's
            // own rule (allow, block, allow until Kite closes), else the policy (Settings →
            // Privacy: all, none from third parties, none).
            cookie_filter: Some(Arc::new(|host: &str, third_party: bool| match app().privacy.cookie_rule(host) {
                1 | 3 => true,
                2 => false,
                _ => match app().cookie_policy.load(std::sync::atomic::Ordering::Relaxed) {
                    0 => true,
                    1 => !third_party,
                    _ => false,
                },
            })),
            request_filter: Some(filter),
            permissions: Some(Arc::new(|asked| site_permission(asked.page, asked.what, asked.private))),
            autoplay: Some(Arc::new(|page, private| match crate::siteanswers::autoplay(&kite_core::util::host_of(page), private) {
                1 => kweb::Autoplay::All,
                3 => kweb::Autoplay::Nothing,
                _ => kweb::Autoplay::Silent,
            })),
            push,
            clipboard: Some(Arc::new(DesktopClipboard)),
            acid3_rules,
            schemes: vec![("moz-extension".to_owned(), Arc::new(extension_file)), ("kite".to_owned(), Arc::new(kite_page))],
            enable: Vec::new(),
            back_forward_pages: Some(back_forward_pages),
            painting,
            // (PDF documents with pdf.js, as QtWebEngine shows them with its own viewer:
            // Settings → "PDF documents: Show in the tab".)
            pdf_viewer_off,
            // (Whoever does these two may not be there yet as the engine starts.)
            open_tab: Some(Arc::new(|url: &str, container: &str, private: bool| {
                if let Some(open) = TAB_OPENER.get() {
                    open(url, container, private);
                }
            })),
            site_notices: Some(Arc::new(site_notice)),
            // (`KWEB_PROCESSES=0` or `1` says otherwise, for tests.)
            page_processes,
            webgpu,
        });
        kweb::set_site_scripts(site_scripts);
        // (Extensions put scripts into a page as they are told of it: KwebPage.qml, `arrives`.)
        kweb::set_pages_wait(|private| app().runtime().hears_of_pages(private));
        // (Settings → Privacy → Certificate Exceptions, as QtWebEngine's pages have them.)
        kweb::set_certificate_exceptions(Box::new(|host, fingerprint| {
            let now = kite_core::util::now_ms() / 1000;
            let db = app().shared.db();
            kite_core::certs::accepted(&db, host, fingerprint, now)
                || (host.contains(':') && kite_core::certs::accepted(&db, &format!("[{host}]"), fingerprint, now))
        }));
        // (Settings → Privacy → Certificates: those withdrawn by who issued them.)
        if let Some(revocations) = &a.revocations {
            revocations.start();
            kweb::set_revoked_certificates(Box::new(|issued| {
                app().revocations.as_ref().is_some_and(|revocations| {
                    revocations.is_revoked(&kite_core::revocation::Asked { issuers: issued.issuers, serial: issued.serial, logged: issued.logged })
                })
            }));
        }
        kweb::set_send_referer(a.send_referer.load(std::sync::atomic::Ordering::Relaxed));
        kweb::set_window_cookies(a.shared.settings().get_bool("privacy.windowCookies"));
        safe_search_changed();
        languages_changed();
        kweb::set_scripts_enabled(a.shared.settings().get_bool("web.javascript"));
        kweb::set_local_storage(a.shared.settings().get_bool("web.localStorage"));
        kweb::set_service_workers(a.shared.settings().get_bool("engine.kwebServiceWorkers"));
        dns_changed(&a.shared.settings());
        kweb::set_idle_video_release(a.shared.settings().get_bool("tabs.releaseIdleVideos").then_some(15));
        kweb::set_keep_animation_frames(a.shared.settings().get_bool("tabs.keepAnimationFrames"));
        left_site_release_changed();
        frame_rate_cap_changed();
        spelling_changed();
        kweb::set_hardware_video_decoding(a.shared.settings().get_bool("engine.kwebHardwareVideo"));
        kweb::set_widevine(a.shared.settings().get_bool("engine.kwebWidevine"));
        crate::widevine::tell_engine();
        crate::dictation::tell_engine();
        cross_origin_isolation_changed();
        // Sites whose cookies were deleted before it ran, and those kept "until Kite
        // closes" (left over from a session that didn't end normally, as for QtWebEngine).
        let mut sites = std::mem::take(&mut *PENDING_SITES.lock().unwrap_or_else(|e| e.into_inner()));
        sites.extend(a.privacy.session_cookie_hosts());
        if !sites.is_empty() {
            engine.clear_sites(sites);
        }
        let cookies = std::mem::take(&mut *PENDING_COOKIES.lock().unwrap_or_else(|e| e.into_inner()));
        if !cookies.is_empty() {
            engine.set_cookies(cookies);
        }
        engine
    })
}

/// Kite's EGL display and Qt's global share context, when Kite's windows draw with
/// OpenGL on EGL: kweb then paints into textures that the window draws (`kweb::Painting`).
static GPU_SHARE: Mutex<Option<kweb::QtShare>> = Mutex::new(None);

/// (C++, at start, before any kweb view) See `GPU_SHARE`.
#[no_mangle]
pub extern "C" fn kweb_set_gpu_share(egl_display: *mut c_void, egl_context: *mut c_void) {
    crate::ffi::guard("kweb_set_gpu_share", || {
        if egl_display.is_null() || egl_context.is_null() {
            return;
        }
        *GPU_SHARE.lock().unwrap_or_else(|e| e.into_inner()) = Some(kweb::QtShare { egl_display: egl_display as usize, egl_context: egl_context as usize });
    })
}

/// A picture of a view on the graphics card, for a texture of the window's.
#[repr(C)]
pub struct KwebGpuFrame {
    /// An `EGLImage` (`glEGLImageTargetTexture2DOES`), good until the next is taken.
    pub image: *mut c_void,
    pub width: u32,
    pub height: u32,
}

/// Whether the view's pictures come as textures (`kweb_view_take_gpu_frame`) rather
/// than as pixels (`kweb_view_frame`).
#[no_mangle]
pub unsafe extern "C" fn kweb_view_paints_shared(h: *mut KwebHandle) -> bool {
    crate::ffi::guard("kweb_view_paints_shared", || {
        // SAFETY: `h` is a live handle of C++'s (see `KwebHandle`).
        unsafe { (*h).view.paints_shared() }
    })
}

/// (On the window's render thread, its context current) The newest picture into
/// `frame`, if there's one not taken (see `kweb::View::take_gpu_frame`, which has the
/// graphics card wait for it and gives the one drawn until now back).
#[no_mangle]
pub unsafe extern "C" fn kweb_view_take_gpu_frame(h: *mut KwebHandle, frame: *mut KwebGpuFrame) -> bool {
    crate::ffi::guard("kweb_view_take_gpu_frame", || {
        // SAFETY: `h` is a live handle of C++'s (see `KwebHandle`); `frame` points to C++'s
        // KwebGpuFrame, written for the call.
        unsafe {
            match (*h).view.take_gpu_frame() {
                Some(taken) => {
                    *frame = KwebGpuFrame { image: taken.image as *mut c_void, width: taken.width, height: taken.height };
                    true
                }
                None => false,
            }
        }
    })
}

/// An extension's file for a page kweb shows: what a content script put into the page
/// by its address (a style sheet, a picture, a font). By the rules QtWebEngine's pages
/// are served by (`ffi::serve`): a page gets what the extension's manifest lets its
/// site load, and nothing else. Who asks is the origin kweb names, "null" when it has
/// none, which is never taken for Kite itself (an empty one would be).
///
/// Not the extension's API (`__kite__/`): an extension's page in a frame of a kweb page
/// would have no line to the runtime, so it isn't served one.
/// Reader view's page (`kite:reader?…`, the reader-view plugin), the only page of Kite's
/// that kweb shows: a static one, cleaned and without scripts (kite_core::reader), and
/// in kweb of no origin with rights of its own. Only as the page a tab goes to, at
/// Kite's asking (or back to it), never in a frame or from a web page.
///
/// Also the start page (`kite:start`, `kite:newtab`…), when a tab of kweb's opens one, and
/// its search box (`kite:search?q=`). Kite's pages have no origin of their own in kweb ("null", as a
/// sandboxed frame has), so the start page takes an edit only with the run's secret and
/// carries the sites' icons itself (`startpage::render_for_kweb`); a search from "null"
/// goes only to a web address, as one from a web page would (`ffi::serve`).
///
/// And the start page that the user wrote and Kite keeps a copy of ([`start_page_file`]).
fn kite_page(request: &kweb::SchemeRequest) -> Option<kweb::SchemeAnswer> {
    if request.method != "GET" {
        return None;
    }
    if let Some(file) = request.url.strip_prefix(START_PAGE).and_then(|rest| rest.strip_prefix('/')) {
        return start_page_file(request, file);
    }
    if request.destination != "document" || !(request.initiator.is_empty() || matches!(request.initiator, "null" | START_PAGE)) {
        return None;
    }
    let page = request.url.strip_prefix("kite:")?.split(['?', '#']).next().unwrap_or("");
    let no_store = || vec![("cache-control".to_owned(), "no-store".to_owned())];
    match page {
        "reader" => {
            let (status, mime, body) = crate::ffi::serve(request.url, "", request.private);
            (status == 200).then(|| kweb::SchemeAnswer { mime, body, headers: no_store() })
        }
        "start" | "speeddial" | "newtab" | "home" => Some(kweb::SchemeAnswer {
            mime: "text/html".into(),
            body: crate::startpage::render_for_kweb(request.url, request.private).into_bytes(),
            headers: no_store(),
        }),
        "search" => {
            // (As from a page of Kite's that isn't the address bar: a web address only.)
            let (status, mime, body) = crate::ffi::serve(request.url, "kite:start", request.private);
            (status == 200).then(|| kweb::SchemeAnswer { mime, body, headers: no_store() })
        }
        _ => None,
    }
}

/// Where kweb has the copies of start pages that a profile keeps (`kite:startpage/home/`, as
/// Kite and QtWebEngine say): with a host, or nothing next to the page could be named from it.
/// WebTab.qml translates. Pages there have this origin, the only one of Kite's that has one:
/// they keep what they store, and load their own files (servo-url's origin.rs).
const START_PAGE: &str = "kite://startpage";

/// A file of such a page: the page a tab goes to, and for the page itself what is next to it.
fn start_page_file(request: &kweb::SchemeRequest, file: &str) -> Option<kweb::SchemeAnswer> {
    let its_own = request.initiator == START_PAGE;
    if !(its_own || request.destination == "document" && matches!(request.initiator, "" | "null")) {
        return None;
    }
    let (status, mime, body) = crate::ffi::serve(&format!("kite:startpage/{file}"), "", false);
    // (That there is no such file is told as a page.)
    (status == 200 || request.destination == "document").then(|| kweb::SchemeAnswer {
        mime,
        body,
        headers: vec![("cache-control".to_owned(), "no-store".to_owned())],
    })
}

fn extension_file(request: &kweb::SchemeRequest) -> Option<kweb::SchemeAnswer> {
    if request.method != "GET" || request.initiator.is_empty() || request.url.contains("/__kite__/") {
        return None;
    }
    let (status, mime, body) = crate::ffi::serve(request.url, request.initiator, request.private);
    if status != 200 {
        return None;
    }
    let mut headers = vec![("cache-control".to_owned(), "no-cache".to_owned())];
    if crate::ffi::readable_cross_origin(request.url, request.initiator) {
        headers.push(("access-control-allow-origin".to_owned(), "*".to_owned()));
    }
    Some(kweb::SchemeAnswer { mime, body, headers })
}

/// Whether pages may be shown with kweb here: a Kite built with it, whose engine has not
/// ended by a fault. (A child's profile is held to its limits in kweb as well:
/// `kweb_requests`, `safe_search_changed`.)
#[no_mangle]
pub extern "C" fn kweb_available() -> c_int {
    (!kweb::ended()) as c_int
}

/// Holds kweb's pages to safe search, or no longer, as the profile is (parental controls):
/// the search engines' names lead to the addresses they keep for it, as QtWebEngine's do
/// by a start-up flag (main.rs).
pub(crate) fn safe_search_changed() {
    let on = app().parental.restrictions().is_some_and(|r| r.safe_search);
    let names = if on { &kite_core::parental::SAFE_SEARCH_NAMES[..] } else { &[] };
    kweb::set_connect_names(names.iter().map(|(name, instead)| ((*name).into(), (*instead).into())).collect());
}

/// Winds the engine down before Kite ends (a process that ends under it crashes).
#[no_mangle]
pub extern "C" fn kweb_shutdown() {
    crate::ffi::guard("kweb_shutdown", || {
        static ONCE: OnceLock<()> = OnceLock::new();
        if STARTED.get().is_some() {
            ONCE.get_or_init(|| {
                if !engine().shutdown() {
                    log::warn!("kweb: the engine had not wound down when Kite ended; ending without the C library's exit handlers");
                    LEFT_RUNNING.store(true, std::sync::atomic::Ordering::Relaxed);
                }
            });
        }
    })
}

static LEFT_RUNNING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether the engine was told to wind down and had not when the wait for it ended:
/// its threads still run. Kite then ends with `_exit()` (`main`): `exit()` runs the
/// destructors of what those threads use, and the JavaScript engine aborts when a lock
/// that threads wait on is destroyed (Kite 1.0.2 crashed so at exit, 2026-12-09, a
/// shared worker having kept the engine from shutting down).
pub fn engine_left_running() -> bool {
    LEFT_RUNNING.load(std::sync::atomic::Ordering::Relaxed)
}

static STARTED: OnceLock<()> = OnceLock::new();

/// What opens a tab for a site's service worker (Main.qml, through a signal of Browser's).
static TAB_OPENER: OnceLock<kweb::TabOpener> = OnceLock::new();

pub fn set_tab_opener(open: impl Fn(&str, &str, bool) + Send + Sync + 'static) {
    let _ = TAB_OPENER.set(Arc::new(open));
}

/// A notification of a site's service worker, for the user interface: as an object of JSON.
/// None: the one with this number is to be taken away.
type NoticeShower = Box<dyn Fn(u64, Option<Value>) + Send + Sync>;
static NOTICE_SHOWER: OnceLock<NoticeShower> = OnceLock::new();

pub fn set_notice_shower(show: impl Fn(u64, Option<Value>) + Send + Sync + 'static) {
    let _ = NOTICE_SHOWER.set(Box::new(show));
}

/// Where the icon of such a notification is while it is shown: the desktop takes files.
fn site_icon(id: u64) -> Option<std::path::PathBuf> {
    // (Not in the Flatpak, whose files the desktop doesn't see.)
    let there = !std::path::Path::new("/.flatpak-info").exists();
    kite_core::util::private_temp_dir().ok().filter(|_| there).map(|folder| folder.join(format!("notice-{id}.png")))
}

fn site_notice(what: kweb::SiteNotice) {
    // (Started by itself for a message, it can be there before the user interface is.)
    let Some(show) = NOTICE_SHOWER.get() else { return };
    match what {
        kweb::SiteNotice::Close(id) => {
            site_notice_gone(id);
            show(id, None);
        }
        kweb::SiteNotice::Show { notice, private } => {
            let icon = notice.icon.zip(site_icon(notice.id)).and_then(|(icon, file)| {
                let name = std::ffi::CString::new(file.to_str()?).ok()?;
                let whole = icon.pixels.len() as u128 >= icon.width as u128 * icon.height as u128 * 4;
                // SAFETY: a function of Kite's C++ (`cpp/`), with the C signature declared below;
                // it reads the pixels, as many as it is told there are, and the name during the
                // call.
                let saved = whole && unsafe { kite_cpp_save_icon(icon.pixels.as_ptr(), icon.width, icon.height, name.as_ptr()) } != 0;
                saved.then(|| file.to_string_lossy().into_owned())
            });
            let shown = json!({"id": notice.id.to_string(), "origin": notice.origin, "title": notice.title, "body": notice.body, "icon": icon,
                               "stays": notice.stays, "silent": notice.silent, "buttons": notice.buttons, "private": private});
            show(notice.id, Some(shown));
        }
    }
}

extern "C" {
    fn kite_cpp_save_icon(rgba: *const u8, width: u32, height: u32, file: *const c_char) -> c_int;
    fn kite_cpp_before_kweb();
}

fn site_notice_gone(id: u64) {
    if let Some(icon) = site_icon(id) {
        let _ = std::fs::remove_file(icon);
    }
}

/// What became of one: 0 clicked (`button`: this one of its buttons, or -1), 1 gone.
pub fn site_notice_is(id: u64, what: i32, button: i32) {
    if what == 0 {
        return kweb::site_notice_clicked(id, usize::try_from(button).ok());
    }
    site_notice_gone(id);
    kweb::site_notice_gone(id);
}

/// Starts the engine, if it doesn't run, without a page: there is something for a site's
/// service worker. On the user interface's thread.
pub fn start_engine() {
    if STARTED.get().is_none() {
        // SAFETY: a function of Kite's C++ (`cpp/`), with the C signature declared above, called
        // on the thread it is for.
        unsafe { kite_cpp_before_kweb() };
        engine();
        let _ = STARTED.set(());
    }
}

/// The tab each view is in, as Kite's user interface numbers them: extensions are told it
/// with a request. A request can be ahead of it: a page that another opens loads before
/// there is a tab for it.
static TABS: Mutex<Option<HashMap<u64, i64>>> = Mutex::new(None);
static TAB_KNOWN: std::sync::Condvar = std::sync::Condvar::new();

fn set_tab_of(view: u64, tab: Option<i64>) {
    let mut tabs = TABS.lock().unwrap_or_else(|e| e.into_inner());
    let tabs = tabs.get_or_insert_default();
    match tab {
        Some(tab) => drop(tabs.insert(view, tab)),
        None => drop(tabs.remove(&view)),
    }
    TAB_KNOWN.notify_all();
}

/// The tab a view is in, waited for if there is none yet. (Not on the engine's thread or
/// the user interface's.) None: for no view, or in no tab.
pub(crate) fn tab_of(view: u64) -> Option<i64> {
    if view == 0 {
        return None;
    }
    let tabs = TABS.lock().unwrap_or_else(|e| e.into_inner());
    let known = |tabs: &Option<HashMap<u64, i64>>| tabs.as_ref().and_then(|tabs| tabs.get(&view).copied());
    let wait = std::time::Duration::from_millis(700);
    let (mut tabs, _) = TAB_KNOWN.wait_timeout_while(tabs, wait, |tabs| known(tabs).is_none()).unwrap_or_else(|e| e.into_inner());
    // (One that is in none after that is not waited for again. A tab it gets later counts.)
    let tab = *tabs.get_or_insert_default().entry(view).or_insert(-1);
    (tab >= 0).then_some(tab)
}

/// The user's answer to a "permission" event.
#[no_mangle]
pub unsafe extern "C" fn kweb_view_answer_permission(h: *mut KwebHandle, id: u64, granted: c_int) {
    crate::ffi::guard("kweb_view_answer_permission", || {
        // SAFETY: `h` is a live handle of C++'s (see `KwebHandle`).
        unsafe { (*h).view.answer_permission(id, granted != 0) }
    })
}

/// The pointer is held for the page (`why` null), or it isn't, or no longer.
#[no_mangle]
pub unsafe extern "C" fn kweb_view_pointer_held(h: *mut KwebHandle, why: *const c_char) {
    crate::ffi::guard("kweb_view_pointer_held", || {
        // SAFETY: `h` is a live handle of C++'s (see `KwebHandle`); `why` is null or a
        // NUL-terminated string C++ keeps for the call.
        unsafe {
            if why.is_null() {
                (*h).view.pointer_held()
            } else {
                (*h).view.pointer_free(text(&why))
            }
        }
    })
}

/// How far the mouse moved while the pointer is held, in the page's CSS pixels.
#[no_mangle]
pub unsafe extern "C" fn kweb_view_pointer_moved(h: *mut KwebHandle, dx: f64, dy: f64) {
    crate::ffi::guard("kweb_view_pointer_moved", || {
        // SAFETY: `h` is a live handle of C++'s (see `KwebHandle`).
        unsafe { (*h).view.pointer_moved(dx, dy) }
    })
}

/// The tab a view is in.
#[no_mangle]
pub unsafe extern "C" fn kweb_view_set_tab(h: *mut KwebHandle, tab: i64) {
    crate::ffi::guard("kweb_view_set_tab", || {
        // SAFETY: `h` is a live handle of C++'s (see `KwebHandle`).
        let view = unsafe { (*h).view.id() };
        set_tab_of(view, Some(tab));
    })
}

/// What C++ holds of a view.
pub struct KwebHandle {
    view: kweb::View,
    /// What answers held, for the developer tools while they watch the network
    /// (`kweb_view_watch_network`): by the request's number, with the answer's content
    /// type. The oldest go when it is more than `NET_KEPT` in all.
    net: Mutex<NetContents>,
    /// Icons of notifications, until C++ takes them (`kweb_view_notice_icon`).
    notice_icons: Mutex<HashMap<u64, kweb::Frame>>,
    /// The page waits to be told where the user is, and whether as exactly as can be; and
    /// whether the view is shown.
    locating: Mutex<(Option<bool>, bool)>,
}

/// What pages' names for the camera and the microphone are made with: the profile's own random
/// bytes, so that a page finds the one it was told of the next time.
fn device_salt(folder: &std::path::Path) -> [u8; 32] {
    let file = folder.join("device-salt");
    if let Some(salt) = std::fs::read(&file).ok().and_then(|bytes| <[u8; 32]>::try_from(bytes).ok()) {
        return salt;
    }
    let mut salt = [0; 32];
    let random = std::fs::File::open("/dev/urandom").and_then(|mut f| std::io::Read::read_exact(&mut f, &mut salt));
    if let Err(e) = random.and_then(|()| std::fs::create_dir_all(folder)).and_then(|()| std::fs::write(&file, salt)) {
        log::warn!("Pages' names for devices won't last: {e}");
    }
    salt
}

/// For kweb's pages (`kweb::Config::permissions`).
pub fn site_permission(page: &str, what: kweb::Permission, private: bool) -> Option<bool> {
    // MIDI: what the user answered the site (WebTab.midiChoice; a private window's are its own,
    // kept in its QML: asked again there).
    if matches!(what, kweb::Permission::Midi | kweb::Permission::MidiSysex) {
        let host = kite_core::util::host_of(page);
        if private || app().private || host.is_empty() {
            return None;
        }
        let kept = kite_core::sitesettings::get(&app().shared.db(), &host).unwrap_or_default();
        // (As WebTab.midiChoice: SysEx allowed allows plain access; plain blocked blocks SysEx.)
        let choice = match what {
            kweb::Permission::MidiSysex if kept.midi == 2 => 2,
            kweb::Permission::MidiSysex => kept.midi_sysex,
            _ if kept.midi_sysex == 1 => 1,
            _ => kept.midi,
        };
        return match choice {
            1 => Some(true),
            2 => Some(false),
            _ => None,
        };
    }
    let what = match what {
        kweb::Permission::Location => "geolocation",
        kweb::Permission::Notifications => "notifications",
        _ => return None,
    };
    // (Settings → Privacy: private windows show none.)
    if what == "notifications" && (private || app().private) && !app().shared.settings().get_bool("privacy.privateNotifications") {
        return Some(false);
    }
    let host = kite_core::util::host_of(page);
    if host.is_empty() {
        return None;
    }
    match crate::siteanswers::site_answer(&host, what, private) {
        1 => Some(true),
        2 => Some(false),
        _ => None,
    }
}

/// Where the user is, for pages that may know.
static LOCATOR: kite_core::location::Locator = kite_core::location::Locator::new();

impl KwebHandle {
    fn new(view: kweb::View) -> Self {
        Self { view, net: Mutex::default(), notice_icons: Mutex::default(), locating: Mutex::new((None, true)) }
    }

    /// The page waits for a place, or no longer.
    fn locate(&self, exact: Option<bool>) {
        let mut locating = self.locating.lock().unwrap_or_else(|e| e.into_inner());
        locating.0 = exact;
        self.follow_place(*locating);
    }

    /// (In a tab nobody sees nothing is told, and nothing is asked for.)
    fn shown(&self, shown: bool) {
        let mut locating = self.locating.lock().unwrap_or_else(|e| e.into_inner());
        if std::mem::replace(&mut locating.1, shown) != shown && locating.0.is_some() {
            self.follow_place(*locating);
        }
    }

    fn follow_place(&self, locating: (Option<bool>, bool)) {
        let (Some(exact), true) = locating else { return LOCATOR.enough(self.view.id()) };
        let tell = self.view.place_teller();
        LOCATOR.want(
            self.view.id(),
            exact,
            Arc::new(move |place| {
                tell(match place {
                    Ok(fix) => Ok(kweb::Whereabouts {
                        latitude: fix.latitude,
                        longitude: fix.longitude,
                        accuracy: fix.accuracy,
                        altitude: fix.altitude,
                        altitude_accuracy: None,
                        heading: fix.heading,
                        speed: fix.speed,
                    }),
                    Err(kite_core::location::Trouble::Refused) => {
                        NO_PLACE.store(1, std::sync::atomic::Ordering::Relaxed);
                        Err("The system's location service has refused the browser.".to_owned())
                    }
                    Err(kite_core::location::Trouble::Unavailable(_)) => {
                        NO_PLACE.store(2, std::sync::atomic::Ordering::Relaxed);
                        Err("The system has no location service.".to_owned())
                    }
                })
            }),
        );
    }
}

impl Drop for KwebHandle {
    fn drop(&mut self) {
        LOCATOR.enough(self.view.id());
    }
}

/// Why no place could be told last: 1 the location service refused, 2 there is none.
static NO_PLACE: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

/// The icon of a notification (the event "notice" with "icon"), as `kweb_view_frame`. Once.
#[no_mangle]
pub unsafe extern "C" fn kweb_view_notice_icon(h: *mut KwebHandle, id: u64, width: *mut u32, height: *mut u32) -> KiteBuf {
    crate::ffi::guard("kweb_view_notice_icon", || {
        // SAFETY: `h` is a live handle of C++'s (see `KwebHandle`); `width` points to C++'s
        // u32, written for the call; `height` points to C++'s u32, written for the call.
        unsafe {
            let icon = (*h).notice_icons.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
            picture(icon, width, height)
        }
    })
}

/// What became of a notification: 0 clicked (`button`: this one of its buttons, or -1), 1 gone,
/// 2 it was not shown.
#[no_mangle]
pub unsafe extern "C" fn kweb_view_notice_is(h: *mut KwebHandle, id: u64, what: c_int, button: c_int) {
    crate::ffi::guard("kweb_view_notice_is", || {
        // SAFETY: `h` is a live handle of C++'s (see `KwebHandle`).
        let view = unsafe { &(*h).view };
        match what {
            0 => view.notice_clicked(id, usize::try_from(button).ok()),
            what => view.notice_closed(id, what == 1),
        }
    })
}

#[derive(Default)]
struct NetContents {
    types: HashMap<u64, String>,
    contents: HashMap<u64, (Vec<u8>, usize)>,
    order: std::collections::VecDeque<u64>,
    bytes: usize,
}

const NET_KEPT: usize = 96 * 1024 * 1024;

impl NetContents {
    fn keep(&mut self, id: u64, content: Vec<u8>, length: usize) {
        self.bytes += content.len();
        self.contents.insert(id, (content, length));
        self.order.push_back(id);
        while self.bytes > NET_KEPT {
            let Some(old) = self.order.pop_front() else { break };
            if let Some((content, _)) = self.contents.remove(&old) {
                self.bytes -= content.len();
            }
            self.types.remove(&old);
        }
    }
    fn clear(&mut self) {
        *self = Self::default();
    }
}

fn net_times(times: &kweb::NetworkTimes) -> serde_json::Value {
    json!({"dns": times.name_lookup, "connect": times.connect_start, "tls": times.secure_start, "connected": times.connect_end,
           "sent": times.request_sent, "answer": times.answer_start, "end": times.answer_end})
}

fn net_exchange(phase: &str, exchange: &kweb::NetworkExchange) -> serde_json::Value {
    let pairs = |headers: &[(String, String)]| headers.iter().map(|(name, value)| json!([name, value])).collect::<Vec<_>>();
    json!({"t": "net", "phase": phase, "id": exchange.id.to_string(), "url": exchange.url, "method": exchange.method, "kind": exchange.destination,
           "mode": exchange.mode, "referrer": exchange.referrer, "requestHeaders": pairs(&exchange.request_headers), "status": exchange.status,
           "statusText": exchange.status_text, "version": exchange.version, "responseHeaders": pairs(&exchange.response_headers),
           "times": net_times(&exchange.times)})
}

/// Views pages opened by themselves, until the user interface takes or refuses them.
fn opened() -> &'static Mutex<HashMap<u64, kweb::View>> {
    static OPENED: OnceLock<Mutex<HashMap<u64, kweb::View>>> = OnceLock::new();
    OPENED.get_or_init(Default::default)
}

struct Notify(extern "C" fn(*mut c_void), *mut c_void);
// SAFETY: the pointer is never read here, only handed back to the C++ function it came
// with, which may be called from any thread (`kweb_view_new` says so to C++).
unsafe impl Send for Notify {}

fn watch(view: &kweb::View, notify: extern "C" fn(*mut c_void), ctx: *mut c_void) {
    let n = Notify(notify, ctx);
    view.set_notify(Some(Box::new(move || {
        let Notify(f, ctx) = &n;
        f(*ctx)
    })));
}

/// A string of C++'s, borrowed: "" for a null pointer or one that isn't UTF-8. It lives
/// as long as the borrow of `p`, so no longer than the call it is made in.
///
/// # Safety
/// `p` is null or points to a NUL-terminated string C++ keeps for the call.
unsafe fn text(p: &*const c_char) -> &str {
    if p.is_null() {
        ""
    } else {
        // SAFETY: not null, and NUL-terminated and alive for the call (the caller's promise).
        unsafe { CStr::from_ptr(*p) }.to_str().unwrap_or("")
    }
}

/// A new view. `notify(ctx)` is called on the engine's thread whenever there are events;
/// after `kweb_view_free` it is not called again.
#[no_mangle]
pub unsafe extern "C" fn kweb_view_new(
    url: *const c_char,
    width: u32,
    height: u32,
    scale: f32,
    dark: c_int,
    private: c_int,
    container: *const c_char,
    notify: extern "C" fn(*mut c_void),
    ctx: *mut c_void,
) -> *mut KwebHandle {
    crate::ffi::guard("kweb_view_new", || {
        // SAFETY: `url` is null or a NUL-terminated string C++ keeps for the call; `container`
        // is null or a NUL-terminated string C++ keeps for the call; `ctx` is C++'s, given back
        // to its functions and not read here.
        unsafe {
            let container = text(&container);
            let view = engine().new_view(width, height, scale, text(&url), Some(dark != 0), private != 0, (!container.is_empty()).then_some(container));
            // (What pages let be dragged is dragged as the desktop's, by KwebView.)
            kweb::set_desktop_drags(true);
            let _ = STARTED.set(());
            watch(&view, notify, ctx);
            Box::into_raw(Box::new(KwebHandle::new(view)))
        }
    })
}

/// Takes a view a page opened (the token of its "opened" event). Null if it's gone.
#[no_mangle]
pub unsafe extern "C" fn kweb_view_adopt(token: u64, notify: extern "C" fn(*mut c_void), ctx: *mut c_void) -> *mut KwebHandle {
    crate::ffi::guard("kweb_view_adopt", || {
        let Some(view) = opened().lock().unwrap_or_else(|e| e.into_inner()).remove(&token) else { return std::ptr::null_mut() };
        watch(&view, notify, ctx);
        Box::into_raw(Box::new(KwebHandle::new(view)))
    })
}

/// Closes a view a page opened without showing it.
#[no_mangle]
pub extern "C" fn kweb_view_refuse(token: u64) {
    crate::ffi::guard("kweb_view_refuse", || {
        opened().lock().unwrap_or_else(|e| e.into_inner()).remove(&token);
    })
}

/// The number the engine has for a view.
#[no_mangle]
pub unsafe extern "C" fn kweb_view_number(h: *mut KwebHandle) -> u64 {
    crate::ffi::guard("kweb_view_number", || {
        // SAFETY: `h` is a live handle of C++'s (see `KwebHandle`).
        unsafe { (*h).view.id() }
    })
}

#[no_mangle]
pub unsafe extern "C" fn kweb_view_free(h: *mut KwebHandle) {
    crate::ffi::guard("kweb_view_free", || {
        // SAFETY: `h` is a live handle of C++'s (see `KwebHandle`).
        unsafe {
            if !h.is_null() {
                let h = Box::from_raw(h);
                h.view.set_notify(None);
                set_tab_of(h.view.id(), None);
            }
        }
    })
}

/// What happened since the last call: a JSON list of `{"t": kind, ...}`.
#[no_mangle]
pub unsafe extern "C" fn kweb_view_events(h: *mut KwebHandle) -> KiteBuf {
    crate::ffi::guard("kweb_view_events", || {
        // SAFETY: `h` is a live handle of C++'s (see `KwebHandle`).
        unsafe {
            let h = &*h;
            let mut out = Vec::new();
            for event in h.view.take_events() {
                out.push(match event {
                    kweb::Event::Frame => json!({"t": "frame"}),
                    kweb::Event::Url(url) => json!({"t": "url", "url": url}),
                    kweb::Event::Navigating(url) => json!({"t": "navigating", "url": url}),
                    kweb::Event::NavigationCalledOff => json!({"t": "navigating", "url": ""}),
                    kweb::Event::External(url) => json!({"t": "external", "url": url}),
                    kweb::Event::ProtocolHandler { scheme, url } => json!({"t": "protocolHandler", "scheme": scheme, "url": url}),
                    kweb::Event::Title(title) => json!({"t": "title", "title": title}),
                    kweb::Event::Permission { id, what } => json!({"t": "permission", "id": id.to_string(), "what": match what {
                        kweb::Permission::KeepScreenOn => "wakeLock",
                        kweb::Permission::Location => "geolocation",
                        kweb::Permission::Notifications => "notifications",
                        kweb::Permission::Camera => "camera",
                        kweb::Permission::Microphone => "microphone",
                        kweb::Permission::CameraAndMicrophone => "cameraAndMicrophone",
                        // (Never asked this way: Web MIDI asks through Kite's world.)
                        kweb::Permission::Midi => "midi",
                        kweb::Permission::MidiSysex => "midiSysex",
                    }}),
                    kweb::Event::PermissionWithdrawn(id) => json!({"t": "permissionWithdrawn", "id": id.to_string()}),
                    kweb::Event::Capturing { camera, microphone } => json!({"t": "capturing", "what": match (camera, microphone) {
                        (true, true) => "both",
                        (true, false) => "camera",
                        (false, true) => "microphone",
                        _ => "",
                    }}),
                    kweb::Event::AutoplayBlocked => json!({"t": "autoplayBlocked"}),
                    kweb::Event::Locating(exact) => {
                        h.locate(exact);
                        json!({"t": "locating", "on": exact.is_some()})
                    }
                    kweb::Event::Notice(notice) => {
                        let shown = json!({"t": "notice", "id": notice.id.to_string(), "origin": notice.origin, "title": notice.title, "body": notice.body,
                                           "stays": notice.stays, "silent": notice.silent, "icon": notice.icon.is_some(), "buttons": notice.buttons});
                        if let Some(icon) = notice.icon {
                            h.notice_icons.lock().unwrap_or_else(|e| e.into_inner()).insert(notice.id, icon);
                        }
                        shown
                    }
                    kweb::Event::NoPlace => json!({"t": "noPlace", "why": NO_PLACE.load(std::sync::atomic::Ordering::Relaxed)}),
                    kweb::Event::NoticeClosed(id) => json!({"t": "noticeClosed", "id": id.to_string()}),
                    kweb::Event::BringUp => json!({"t": "bringUp"}),
                    kweb::Event::KeepsScreenOn(on) => json!({"t": "screenOn", "on": on}),
                    kweb::Event::LacksWidevine(origin) => json!({"t": "lacksWidevine", "origin": origin}),
                    kweb::Event::WantsSpeechModels { id, models } => json!({"t": "speechModels", "id": id.to_string(), "models": models}),
                    kweb::Event::WantsNoSpeechModels(id) => json!({"t": "speechModelsOver", "id": id.to_string()}),
                    kweb::Event::HoldPointer { unadjusted } => json!({"t": "pointer", "hold": true, "unadjusted": unadjusted}),
                    kweb::Event::SmallWindow(kweb::SmallWindow::Open { width, height }) => json!({"t": "smallWindow", "width": width, "height": height}),
                    kweb::Event::SmallWindow(kweb::SmallWindow::Picture) => json!({"t": "videoPicture"}),
                    // (JSON has no infinity: a live stream's length is -1.)
                    kweb::Event::SmallWindow(kweb::SmallWindow::State(state)) => json!({"t": "video", "state": {
                        "width": state.width, "height": state.height, "paused": state.paused, "ended": state.ended, "muted": state.muted, "time": state.time,
                        "duration": if state.duration.is_finite() { state.duration } else { -1.0 }}}),
                    kweb::Event::SmallWindow(kweb::SmallWindow::Close) => json!({"t": "smallWindowOver"}),
                    kweb::Event::TabbedOut { forward } => json!({"t": "tabbedOut", "forward": forward}),
                    kweb::Event::FreePointer => json!({"t": "pointer", "hold": false}),
                    kweb::Event::Load(load) => json!({"t": "load", "state": match load {
                        kweb::Load::Started => "started",
                        kweb::Load::Showing => "showing",
                        kweb::Load::Finished => "finished",
                        kweb::Load::Stopped => "stopped",
                    }}),
                    kweb::Event::HoveredLink(url) => json!({"t": "hover", "url": url.unwrap_or_default()}),
                    kweb::Event::Tooltip(text) => json!({"t": "tooltip", "text": text.unwrap_or_default()}),
                    kweb::Event::DragStart(start) => {
                        let (x, y, width, height) = start.picture.unwrap_or_default();
                        json!({"t": "dragStart", "id": start.id.to_string(), "items": start.items, "effectAllowed": start.effect_allowed,
                            "x": x, "y": y, "width": width, "height": height})
                    }
                    kweb::Event::DropOpen(urls) => json!({"t": "dropOpen", "urls": urls}),
                    kweb::Event::Cursor(name) => json!({"t": "cursor", "name": name}),
                    kweb::Event::History { can_go_back, can_go_forward, before } => json!({"t": "history", "back": can_go_back, "forward": can_go_forward, "before": before.unwrap_or_default()}),
                    kweb::Event::Favicon => json!({"t": "favicon"}),
                    kweb::Event::FullScreen(on) => json!({"t": "fullscreen", "on": on}),
                    kweb::Event::Console { level, message, url, line, column, time } => json!({"t": "console", "level": level, "message": message, "url": url, "line": line, "column": column, "time": time}),
                    kweb::Event::Diverted(url) => json!({"t": "divert", "url": url}),
                    kweb::Event::LoadFailed { url, certificate, reason } => {
                        let words = certificate.as_ref().map(|_| certificate_words(&reason));
                        json!({"t": "loadfailed", "url": url, "certificate": certificate.is_some(), "reason": words.unwrap_or(&reason),
                               "fingerprint": certificate.as_ref().map_or("", |c| &c.fingerprint), "overridable": certificate.as_ref().is_some_and(|c| c.overridable)})
                    }
                    kweb::Event::Request { url, method, kind, main_frame, blocked } => {
                        json!({"t": "request", "url": url, "method": method, "kind": kind, "main": main_frame, "blocked": blocked})
                    }
                    kweb::Event::Network(kweb::NetworkEvent::Answered(exchange)) => {
                        let content_type = exchange.response_headers.iter().find(|(name, _)| name.eq_ignore_ascii_case("content-type"));
                        if let (Ok(mut net), Some((_, content_type))) = (h.net.lock(), content_type) {
                            net.types.insert(exchange.id, content_type.clone());
                        }
                        net_exchange("answered", &exchange)
                    }
                    kweb::Event::Network(kweb::NetworkEvent::Cached { answer, content, validated }) => {
                        let content_type = answer.response_headers.iter().find(|(name, _)| name.eq_ignore_ascii_case("content-type"));
                        let mut said = net_exchange("cached", &answer);
                        said["validated"] = json!(validated);
                        if let Ok(mut net) = h.net.lock() {
                            if let Some((_, content_type)) = content_type {
                                net.types.insert(answer.id, content_type.clone());
                            }
                            if let Some((content, length)) = content {
                                said["length"] = json!(length);
                                said["kept"] = json!(content.len());
                                net.keep(answer.id, content, length);
                            }
                        }
                        said
                    }
                    kweb::Event::Network(kweb::NetworkEvent::Finished { id, content, length, times, .. }) => {
                        let kept = content.len();
                        if let Ok(mut net) = h.net.lock() {
                            net.keep(id, content, length);
                        }
                        json!({"t": "net", "phase": "finished", "id": id.to_string(), "length": length, "kept": kept, "times": net_times(&times)})
                    }
                    kweb::Event::Network(kweb::NetworkEvent::Failed { id, request, error, .. }) => {
                        let mut said = match &request {
                            Some(exchange) => net_exchange("failed", exchange),
                            None => json!({"t": "net", "phase": "failed", "id": id.to_string()}),
                        };
                        said["error"] = json!(error);
                        said
                    }
                    kweb::Event::Message { world, top, document, url, level, text } => {
                        json!({"t": "message", "world": world, "top": top, "document": document, "url": url, "level": level, "text": text})
                    }
                    kweb::Event::Opened { view, user_link, in_front, new_window } => {
                        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
                        let token = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        opened().lock().unwrap_or_else(|e| e.into_inner()).insert(token, view);
                        json!({"t": "opened", "token": token.to_string(), "userLink": user_link, "inFront": in_front, "newWindow": new_window})
                    }
                    kweb::Event::CloseRequested => json!({"t": "close"}),
                    kweb::Event::Download { id, url, file_name, mime, total } => {
                        json!({"t": "download", "id": id.to_string(), "url": url, "name": file_name, "mime": mime, "total": total.map_or(-1, |t| t as i64)})
                    }
                    kweb::Event::ContextMenu(m) => json!({"t": "menu", "id": m.id.to_string(), "x": m.x, "y": m.y, "link": m.link.unwrap_or_default(),
                        "image": m.image.unwrap_or_default(), "editable": m.editable, "selection": m.selection,
                        "media": m.media.as_ref().map_or("", |media| if media.video { "video" } else { "audio" }),
                        "mediaUrl": m.media.as_ref().and_then(|media| media.url.clone()).unwrap_or_default(),
                        "mediaLoop": m.media.as_ref().is_some_and(|media| media.looping),
                        "mediaControls": m.media.as_ref().is_some_and(|media| media.controls),
                        "misspelled": m.misspelled.unwrap_or_default(), "suggestions": m.suggestions}),
                    kweb::Event::Select(s) => json!({"t": "select", "id": s.id.to_string(), "x": s.x, "y": s.y, "width": s.width, "height": s.height, "multiple": s.multiple,
                        "rows": s.rows.iter().map(|r| json!({"label": r.label, "option": r.option.map_or(-1, |o| o as i64), "disabled": r.disabled, "selected": r.selected, "grouped": r.grouped})).collect::<Vec<_>>()}),
                    kweb::Event::Files(f) => json!({"t": "files", "id": f.id.to_string(), "multiple": f.multiple, "folder": f.folder,
                        // (An extension, or a MIME type kept as one: see servo-script's file_input_type.rs.)
                        "accept": f.extensions.iter().map(|e| if e.contains('/') { e.clone() } else { format!(".{e}") }).collect::<Vec<_>>()}),
                    kweb::Event::Pick(p) => json!({"t": "pick", "id": p.id.to_string(), "x": p.x, "y": p.y, "width": p.width, "height": p.height,
                        "kind": match p.kind { kweb::PickKind::Color => "color", kweb::PickKind::Date => "date", kweb::PickKind::Time => "time",
                            kweb::PickKind::DateTimeLocal => "datetime-local", kweb::PickKind::Month => "month", kweb::PickKind::Week => "week" },
                        "value": p.value, "min": p.min, "max": p.max, "step": p.step}),
                    kweb::Event::ClipboardRead(id) => json!({"t": "clipboardRead", "id": id.to_string()}),
                    kweb::Event::Dialog(d) => json!({"t": "dialog", "id": d.id.to_string(), "kind": match d.kind {
                        kweb::DialogKind::Alert => "alert",
                        kweb::DialogKind::Confirm => "confirm",
                        kweb::DialogKind::Prompt => "prompt",
                        kweb::DialogKind::Leave => "leave",
                        kweb::DialogKind::Print => "print",
                    }, "origin": d.origin, "message": d.message, "value": d.value, "again": d.again}),
                    kweb::Event::Printed { path, error } => json!({"t": "printed", "path": path.to_string_lossy(), "ok": error.is_none(), "error": error}),
                    kweb::Event::AsksToLeave(on) => json!({"t": "asksToLeave", "on": on}),
                    kweb::Event::SignIn(s) => json!({"t": "signin", "id": s.id.to_string(), "url": s.url, "realm": s.realm, "refused": s.refused}),
                    kweb::Event::TextField(None) => json!({"t": "field", "on": false}),
                    kweb::Event::TextField(Some(f)) => json!({"t": "field", "on": true, "id": f.id.to_string(), "kind": match f.kind {
                        kweb::FieldKind::Text => "text",
                        kweb::FieldKind::Email => "email",
                        kweb::FieldKind::Number => "number",
                        kweb::FieldKind::Password => "password",
                        kweb::FieldKind::Search => "search",
                        kweb::FieldKind::Tel => "tel",
                        kweb::FieldKind::Url => "url",
                    }, "multiline": f.multiline, "x": f.caret[0], "y": f.caret[1], "width": f.caret[2], "height": f.caret[3]}),
                    kweb::Event::ControlClosed(id) => json!({"t": "controlClosed", "id": id.to_string()}),
                    kweb::Event::Evaluated { id, result } => match result {
                        Ok(value) => json!({"t": "evaluated", "id": id.to_string(), "value": value}),
                        Err(error) => json!({"t": "evaluated", "id": id.to_string(), "error": error}),
                    },
                    kweb::Event::Crashed(reason) => json!({"t": "crashed", "reason": reason}),
                    // (`gone`: the view is of no more use, and another is to be made.)
                    kweb::Event::NoPageLeft => json!({"t": "gone"}),
                    kweb::Event::PaintingLost(reason) => json!({"t": "crashed", "reason": reason, "gone": true}),
                    kweb::Event::EngineEnded(reason) => json!({"t": "engineEnded", "reason": reason}),
                });
            }
            KiteBuf::from_vec(serde_json::to_vec(&out).unwrap_or_default())
        }
    })
}

/// A frame's pixels, with its size written to C++'s `width` and `height`.
///
/// # Safety
/// `width` and `height` point to C++'s `u32`s, writable for the call.
unsafe fn picture(frame: Option<kweb::Frame>, width: *mut u32, height: *mut u32) -> KiteBuf {
    let (w, h, pixels) = match frame {
        Some(frame) => (frame.width, frame.height, frame.pixels),
        None => (0, 0, Vec::new()),
    };
    // SAFETY: both writable for the call (the caller's promise).
    unsafe {
        *width = w;
        *height = h;
    }
    KiteBuf::from_vec(pixels)
}

/// The newest picture: `width` × `height` pixels of four bytes (red, green, blue, alpha).
/// Empty when there's none that wasn't taken. To be freed with `kite_buf_free`.
#[no_mangle]
pub unsafe extern "C" fn kweb_view_frame(h: *mut KwebHandle, width: *mut u32, height: *mut u32) -> KiteBuf {
    crate::ffi::guard("kweb_view_frame", || {
        // SAFETY: `h` is a live handle of C++'s (see `KwebHandle`); `width` points to C++'s
        // u32, written for the call; `height` points to C++'s u32, written for the call.
        unsafe { picture((*h).view.take_frame(), width, height) }
    })
}

/// The small window of the page's video is there, its picture so large (`scale`: the screen's
/// pixels in one of these).
#[no_mangle]
pub unsafe extern "C" fn kweb_view_small_window(h: *mut KwebHandle, width: c_int, height: c_int, scale: f32) {
    crate::ffi::guard("kweb_view_small_window", || {
        // SAFETY: `h` is a live handle of C++'s (see `KwebHandle`).
        unsafe { (*h).view.small_window_sized(width, height, scale) }
    })
}

/// It is closed (`pause`: and the video with it), or there can be none (`refused`: why).
#[no_mangle]
pub unsafe extern "C" fn kweb_view_small_window_over(h: *mut KwebHandle, pause: c_int, refused: *const c_char) {
    crate::ffi::guard("kweb_view_small_window_over", || {
        // SAFETY: `h` is a live handle of C++'s (see `KwebHandle`); `refused` is null or a
        // NUL-terminated string C++ keeps for the call.
        unsafe {
            if refused.is_null() {
                (*h).view.small_window_closed(pause != 0)
            } else {
                (*h).view.small_window_refused(text(&refused))
            }
        }
    })
}

/// What the user does with the video in it: 0 play, 1 pause, 2 mute, 3 unmute, 4 go `to` that
/// second.
#[no_mangle]
pub unsafe extern "C" fn kweb_view_video_command(h: *mut KwebHandle, what: c_int, to: f64) {
    crate::ffi::guard("kweb_view_video_command", || {
        let command = match what {
            0 => kweb::VideoCommand::Play,
            1 => kweb::VideoCommand::Pause,
            2 => kweb::VideoCommand::Mute(true),
            3 => kweb::VideoCommand::Mute(false),
            4 => kweb::VideoCommand::Seek(to),
            _ => return,
        };
        // SAFETY: `h` is a live handle of C++'s (see `KwebHandle`).
        unsafe { (*h).view.video_command(command) }
    })
}

/// The newest picture of that video, as `kweb_view_frame` but blue first.
#[no_mangle]
pub unsafe extern "C" fn kweb_view_video_picture(h: *mut KwebHandle, width: *mut u32, height: *mut u32) -> KiteBuf {
    crate::ffi::guard("kweb_view_video_picture", || {
        // SAFETY: `h` is a live handle of C++'s (see `KwebHandle`); `width` and `height` point
        // to C++'s u32s, written for the call.
        unsafe {
            let frame = (*h).view.take_video_picture().unwrap_or_default();
            *width = frame.width;
            *height = frame.height;
            KiteBuf::from_vec(frame.pixels)
        }
    })
}

/// The page's icon, as `kweb_view_frame`.
#[no_mangle]
pub unsafe extern "C" fn kweb_view_favicon(h: *mut KwebHandle, width: *mut u32, height: *mut u32) -> KiteBuf {
    crate::ffi::guard("kweb_view_favicon", || {
        // SAFETY: `h` is a live handle of C++'s (see `KwebHandle`); `width` points to C++'s
        // u32, written for the call; `height` points to C++'s u32, written for the call.
        unsafe { picture((*h).view.take_favicon(), width, height) }
    })
}

#[no_mangle]
pub unsafe extern "C" fn kweb_view_load(h: *mut KwebHandle, url: *const c_char) {
    crate::ffi::guard("kweb_view_load", || {
        // SAFETY: `h` is a live handle of C++'s (see `KwebHandle`); `url` is null or a
        // NUL-terminated string C++ keeps for the call.
        unsafe { (*h).view.load(text(&url)) }
    })
}

/// 0 reload, 1 back, 2 forward, 3 leave full screen, 4 copy, 5 cut, 6 paste, 11 reload past
/// the caches; the rest below.
#[no_mangle]
pub unsafe extern "C" fn kweb_view_do(h: *mut KwebHandle, what: c_int) {
    crate::ffi::guard("kweb_view_do", || {
        // SAFETY: `h` is a live handle of C++'s (see `KwebHandle`).
        unsafe {
            let view = &(*h).view;
            match what {
                0 => view.reload(),
                1 => view.go_back(),
                2 => view.go_forward(),
                3 => view.exit_full_screen(),
                4 => view.edit(kweb::Edit::Copy),
                5 => view.edit(kweb::Edit::Cut),
                6 => view.edit(kweb::Edit::Paste),
                7 => view.stop(),
                8 => view.edit(kweb::Edit::PasteAsText),
                9 => view.edit(kweb::Edit::Undo),
                10 => view.edit(kweb::Edit::Redo),
                11 => view.reload_anew(),
                _ => {}
            }
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn kweb_view_resize(h: *mut KwebHandle, width: u32, height: u32, scale: f32) {
    crate::ffi::guard("kweb_view_resize", || {
        // SAFETY: `h` is a live handle of C++'s (see `KwebHandle`).
        unsafe { (*h).view.resize(width, height, scale) }
    })
}

/// Calls a download off; its file goes.
#[no_mangle]
pub extern "C" fn kweb_download_cancel(id: u64) {
    crate::ffi::guard("kweb_download_cancel", || kweb::downloads::cancel(id))
}

/// The refresh rate of the screen the view is on, in hertz: its frame clock's.
#[no_mangle]
pub unsafe extern "C" fn kweb_view_set_frame_rate(h: *mut KwebHandle, hz: f64) {
    crate::ffi::guard("kweb_view_set_frame_rate", || {
        // SAFETY: `h` is a live handle of C++'s (see `KwebHandle`).
        unsafe {
            (*h).view.set_frame_rate(hz);
        }
    })
}

/// The screen the view is on and its window with the frame, in device pixels: `screen`
/// is width, height, available width, available height; `window` x, y, width, height,
/// and where the view is in the window, x and y.
#[no_mangle]
pub unsafe extern "C" fn kweb_view_set_screen(h: *mut KwebHandle, screen: *const i32, window: *const i32) {
    crate::ffi::guard("kweb_view_set_screen", || {
        // SAFETY: `h` is a live handle of C++'s (see `KwebHandle`); `screen` and `window` point
        // to its four and six numbers.
        unsafe {
            let s = std::slice::from_raw_parts(screen, 4);
            let w = std::slice::from_raw_parts(window, 6);
            (*h).view.set_screen(kweb::Screen {
                width: s[0],
                height: s[1],
                available_width: s[2],
                available_height: s[3],
                window_x: w[0],
                window_y: w[1],
                window_width: w[2],
                window_height: w[3],
                view_x: w[4],
                view_y: w[5],
            })
        }
    })
}

/// 0 focused, 1 visible, 2 dark, 3 smooth scrolling (of every view: whether a scroll
/// that a page asks to be smooth is), 4 muted, 5 the camera and the microphone closed, 6 forced
/// dark, 7 the focus comes with Tab (`on`: forwards).
#[no_mangle]
pub unsafe extern "C" fn kweb_view_set(h: *mut KwebHandle, what: c_int, on: c_int) {
    crate::ffi::guard("kweb_view_set", || {
        // SAFETY: `h` is a live handle of C++'s (see `KwebHandle`).
        unsafe {
            let view = &(*h).view;
            match what {
                0 => view.set_focused(on != 0),
                1 => {
                    view.set_visible(on != 0);
                    (*h).shown(on != 0);
                }
                2 => view.set_dark(on != 0),
                3 => kweb::set_smooth_scrolling(on != 0),
                4 => view.set_muted(on != 0),
                5 => view.stop_capturing(),
                6 => view.set_forced_dark(on != 0),
                7 => view.tab_into(on != 0),
                _ => {}
            }
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn kweb_view_zoom(h: *mut KwebHandle, zoom: f32) {
    crate::ffi::guard("kweb_view_zoom", || {
        // SAFETY: `h` is a live handle of C++'s (see `KwebHandle`).
        unsafe { (*h).view.set_zoom(zoom) }
    })
}

/// A device for the view to stand in for (the developer tools' device sizes): its user
/// agent ("" or null: the view's own) and whether it has a touch screen. Taken up by
/// the next page the view loads.
#[no_mangle]
pub unsafe extern "C" fn kweb_view_set_device(h: *mut KwebHandle, user_agent: *const c_char, touch: c_int) {
    crate::ffi::guard("kweb_view_set_device", || {
        // SAFETY: `h` is a live handle of C++'s (see `KwebHandle`); `user_agent` is null or a
        // NUL-terminated string C++ keeps for the call.
        unsafe {
            let user_agent = (!user_agent.is_null()).then(|| CStr::from_ptr(user_agent).to_string_lossy().into_owned()).filter(|ua| !ua.trim().is_empty());
            (*h).view.set_device(user_agent, touch != 0)
        }
    })
}

/// Whether the network's doings for the view are told (events of kind "net"): for the
/// developer tools, while they are open. Off: what was kept of answers is let go.
#[no_mangle]
pub unsafe extern "C" fn kweb_view_watch_network(h: *mut KwebHandle, on: c_int) {
    crate::ffi::guard("kweb_view_watch_network", || {
        // SAFETY: `h` is a live handle of C++'s (see `KwebHandle`).
        unsafe {
            let h = &*h;
            h.view.watch_network(on != 0);
            if on == 0 {
                if let Ok(mut net) = h.net.lock() {
                    net.clear()
                }
            }
        }
    })
}

/// What an answer held, as JSON: `{known, type, length, kept, text}` for what reads as
/// text (no more than a mebibyte of it), `{…, base64}` for a picture that was kept whole
/// (`kept` is as much as `length` then), and neither for anything else. `known` is false when nothing is kept for the number.
#[no_mangle]
pub unsafe extern "C" fn kweb_view_net_content(h: *mut KwebHandle, id: u64) -> KiteBuf {
    crate::ffi::guard("kweb_view_net_content", || {
        // SAFETY: `h` is a live handle of C++'s (see `KwebHandle`).
        unsafe {
            use base64::Engine as _;
            const MOST_TEXT: usize = 1024 * 1024;
            let h = &*h;
            let said = match h.net.lock() {
                Ok(net) => match net.contents.get(&id) {
                    Some((content, length)) => {
                        let content_type = net.types.get(&id).cloned().unwrap_or_default();
                        let essence = content_type.split(';').next().unwrap_or_default().trim().to_ascii_lowercase();
                        let mut said = json!({"known": true, "type": content_type, "length": length, "kept": content.len()});
                        let texty = essence.starts_with("text/")
                            || ["json", "javascript", "ecmascript", "xml", "x-www-form-urlencoded", "x-ndjson", "csv", "yaml", "graphql", "wasm-text"]
                                .iter()
                                .any(|kind| essence.contains(kind))
                            || (essence.is_empty() && std::str::from_utf8(&content[..content.len().min(4096)]).is_ok());
                        if essence.starts_with("image/") && !essence.contains("svg") {
                            // (What was kept of a larger one is a picture cut off.)
                            if content.len() >= *length {
                                said["base64"] = json!(base64::engine::general_purpose::STANDARD.encode(content));
                            }
                        } else if texty || essence.contains("svg") {
                            let shown = &content[..content.len().min(MOST_TEXT)];
                            // (In the encoding the answer names, or its first bytes; else UTF-8.)
                            let named = content_type.split(';').skip(1).find_map(|part| {
                                let (name, value) = part.split_once('=')?;
                                name.trim().eq_ignore_ascii_case("charset").then(|| value.trim().trim_matches('"').to_owned())
                            });
                            let encoding = named.and_then(|name| encoding_rs::Encoding::for_label(name.as_bytes())).unwrap_or(encoding_rs::UTF_8);
                            said["text"] = json!(encoding.decode(shown).0);
                            said["shown"] = json!(shown.len());
                        }
                        said
                    }
                    None => json!({"known": false}),
                },
                Err(_) => json!({"known": false}),
            };
            KiteBuf::from_vec(serde_json::to_vec(&said).unwrap_or_default())
        }
    })
}

/// What became of a context menu: 0 closed (or done by Kite), 1 cut, 2 copy, 3 paste, 4 select all,
/// of a video or sound 5 play or pause, 6 loop, 7 its controls, 11 picture-in-picture, and
/// 8 paste without the look, 9 undo, 10 redo.
#[no_mangle]
pub unsafe extern "C" fn kweb_view_answer_menu(h: *mut KwebHandle, id: u64, action: c_int) {
    crate::ffi::guard("kweb_view_answer_menu", || {
        // SAFETY: `h` is a live handle of C++'s (see `KwebHandle`).
        unsafe {
            let action = match action {
                1 => Some(kweb::MenuAction::Cut),
                2 => Some(kweb::MenuAction::Copy),
                3 => Some(kweb::MenuAction::Paste),
                4 => Some(kweb::MenuAction::SelectAll),
                5 => Some(kweb::MenuAction::MediaPlayPause),
                6 => Some(kweb::MenuAction::MediaLoop),
                7 => Some(kweb::MenuAction::MediaControls),
                8 => Some(kweb::MenuAction::PasteAsText),
                9 => Some(kweb::MenuAction::Undo),
                11 => Some(kweb::MenuAction::PictureInPicture),
                10 => Some(kweb::MenuAction::Redo),
                _ => None,
            };
            (*h).view.answer_menu(id, action)
        }
    })
}

/// Another word was chosen for the misspelled one a context menu was for (`text` of `len`
/// bytes, UTF-8; null: none was).
#[no_mangle]
pub unsafe extern "C" fn kweb_view_replace_misspelled(h: *mut KwebHandle, id: u64, text: *const u8, len: usize) {
    crate::ffi::guard("kweb_view_replace_misspelled", || {
        // SAFETY: `h` is a live handle of C++'s (see `KwebHandle`); `text` is null or `len`
        // bytes that C++ keeps for the call.
        unsafe {
            let word = (!text.is_null()).then(|| String::from_utf8_lossy(std::slice::from_raw_parts(text, len)).into_owned());
            (*h).view.answer_menu(id, word.map(kweb::MenuAction::Replace))
        }
    })
}

/// Whether the user lets the page read the clipboard (`clipboardRead`).
#[no_mangle]
pub unsafe extern "C" fn kweb_view_answer_clipboard_read(h: *mut KwebHandle, id: u64, allowed: c_int) {
    crate::ffi::guard("kweb_view_answer_clipboard_read", || {
        // SAFETY: `h` is a live handle of C++'s (see `KwebHandle`).
        unsafe { (*h).view.answer_clipboard_read(id, allowed != 0) }
    })
}

/// The files picked for a file input: `paths` a JSON list of paths, or null (or not a
/// list) when none were.
#[no_mangle]
pub unsafe extern "C" fn kweb_view_answer_files(h: *mut KwebHandle, id: u64, paths: *const c_char) {
    crate::ffi::guard("kweb_view_answer_files", || {
        // SAFETY: `h` is a live handle of C++'s (see `KwebHandle`); `paths` is null or a
        // NUL-terminated string C++ keeps for the call.
        unsafe {
            let paths = if paths.is_null() { "" } else { std::ffi::CStr::from_ptr(paths).to_str().unwrap_or("") };
            let paths = serde_json::from_str::<Vec<String>>(paths).ok().map(|paths| paths.into_iter().map(std::path::PathBuf::from).collect());
            (*h).view.answer_files(id, paths)
        }
    })
}

/// What is wrong with a server's certificate, for the user, from the TLS library's words.
fn certificate_words(reason: &str) -> &str {
    let says = |words: &str| reason.contains(words);
    if says("not valid for name") || says("NotValidForName") {
        "The certificate is for another server than this one."
    } else if says("expired") || says("Expired") {
        "The certificate has expired."
    } else if says("not valid yet") || says("NotValidYet") {
        "The certificate is not valid yet. (Is this computer's clock right?)"
    } else if says("Revoked") {
        "The certificate has been taken back by who issued it."
    } else if says("UnknownIssuer") || says("CaUsedAsEndEntity") {
        "The certificate was made by the server itself, or by somebody this computer doesn't know: nobody says whose it is."
    } else {
        reason
    }
}

/// Asks the page whether it may be left: 0 closed or for another page, 1 by a step back, 2
/// by one forward. The answer is an "evaluated" event with the number given back.
#[no_mangle]
pub unsafe extern "C" fn kweb_view_ask_to_leave(h: *mut KwebHandle, how: c_int) -> u64 {
    crate::ffi::guard("kweb_view_ask_to_leave", || {
        // SAFETY: `h` is a live handle of C++'s (see `KwebHandle`).
        unsafe {
            (*h).view.ask_to_leave(match how {
                1 => kweb::Leaving::Back,
                2 => kweb::Leaving::Forward,
                _ => kweb::Leaving::For,
            })
        }
    })
}

/// The name and password for a server that asks for them; a null name: none.
#[no_mangle]
pub unsafe extern "C" fn kweb_view_answer_sign_in(h: *mut KwebHandle, id: u64, name: *const c_char, password: *const c_char) {
    crate::ffi::guard("kweb_view_answer_sign_in", || {
        // SAFETY: `h` is a live handle of C++'s (see `KwebHandle`); `name` and `password` are
        // null or NUL-terminated strings C++ keeps for the call.
        unsafe {
            let login = (!name.is_null()).then(|| (text(&name).to_owned(), text(&password).to_owned()));
            (*h).view.answer_sign_in(id, login)
        }
    })
}

/// What an input method composes in the page's field is `words` now (empty: taken back),
/// with the caret at `caret` in it and the part from `target_start` to `target_end` being
/// converted (none where they are the same), in UTF-16 code units.
#[no_mangle]
pub unsafe extern "C" fn kweb_view_compose(h: *mut KwebHandle, words: *const c_char, caret: u32, target_start: u32, target_end: u32) {
    crate::ffi::guard("kweb_view_compose", || {
        // SAFETY: `h` is a live handle of C++'s (see `KwebHandle`); `words` is null or a
        // NUL-terminated string C++ keeps for the call.
        unsafe {
            let words = text(&words).to_owned();
            (*h).view.compose(words, caret, (target_start < target_end).then_some((target_start, target_end)))
        }
    })
}

/// Text of the input method's goes into the page's field for good; null: the input method
/// is gone, and what is composed stays as it is.
#[no_mangle]
pub unsafe extern "C" fn kweb_view_commit_text(h: *mut KwebHandle, words: *const c_char) {
    crate::ffi::guard("kweb_view_commit_text", || {
        // SAFETY: `h` is a live handle of C++'s (see `KwebHandle`); `words` is null or a
        // NUL-terminated string C++ keeps for the call.
        unsafe {
            if words.is_null() {
                (*h).view.finish_composing()
            } else {
                (*h).view.commit_text(text(&words).to_owned())
            }
        }
    })
}

/// What became of a page's dialog: `accepted` not 0 for OK, with the text of a `prompt`
/// (null: none); `no_more` not 0 when the page is to show no more of them.
#[no_mangle]
pub unsafe extern "C" fn kweb_view_answer_dialog(h: *mut KwebHandle, id: u64, accepted: c_int, text: *const c_char, no_more: c_int) {
    crate::ffi::guard("kweb_view_answer_dialog", || {
        // SAFETY: `h` is a live handle of C++'s (see `KwebHandle`); `text` is null or a
        // NUL-terminated string C++ keeps for the call.
        unsafe {
            let text = if text.is_null() { String::new() } else { std::ffi::CStr::from_ptr(text).to_string_lossy().into_owned() };
            (*h).view.answer_dialog(id, accepted != 0, text, no_more != 0)
        }
    })
}

/// The page written to `path` as a PDF, for the paper that `settings` says
/// (`kweb::PrintSettings` as JSON); `asked` is the page's own question (a dialog of the kind
/// "print"), or 0. The event "printed" says when it is done, also if it could not be written.
#[no_mangle]
pub unsafe extern "C" fn kweb_view_print(h: *mut KwebHandle, path: *const c_char, settings: *const c_char, asked: u64) {
    crate::ffi::guard("kweb_view_print", || {
        // SAFETY: `h` is a live handle of C++'s (see `KwebHandle`); the strings are null or
        // NUL-terminated, and kept by C++ for the call.
        unsafe {
            if path.is_null() || settings.is_null() {
                return;
            }
            let path = std::path::PathBuf::from(std::ffi::CStr::from_ptr(path).to_string_lossy().into_owned());
            match serde_json::from_slice(std::ffi::CStr::from_ptr(settings).to_bytes()) {
                Ok(settings) => (*h).view.print(settings, path, (asked != 0).then_some(asked)),
                Err(error) => log::error!("kweb: not the settings of a print: {error}"),
            }
        }
    })
}

/// What was picked for a colour, date or time input: the value, or null when the picker
/// was closed without one.
#[no_mangle]
pub unsafe extern "C" fn kweb_view_answer_pick(h: *mut KwebHandle, id: u64, value: *const c_char) {
    crate::ffi::guard("kweb_view_answer_pick", || {
        // SAFETY: `h` is a live handle of C++'s (see `KwebHandle`); `value` is null or a
        // NUL-terminated string C++ keeps for the call.
        unsafe {
            let value = (!value.is_null()).then(|| std::ffi::CStr::from_ptr(value).to_string_lossy().into_owned());
            (*h).view.answer_pick(id, value)
        }
    })
}

/// The font family that the desktop writes its windows in: `system-ui` in kweb's pages.
#[no_mangle]
pub unsafe extern "C" fn kweb_set_interface_font(family: *const c_char) {
    crate::ffi::guard("kweb_set_interface_font", || {
        if !family.is_null() {
            // SAFETY: `family` is a NUL-terminated string C++ keeps for the call.
            let family = unsafe { std::ffi::CStr::from_ptr(family) };
            kweb::set_interface_font(family.to_string_lossy().into_owned());
        }
    })
}

/// How dates and times are written here, for what date and time inputs show: Qt's
/// formats (`QLocale::dateFormat(ShortFormat)`, `timeFormat(ShortFormat)`), the months'
/// names separated by line feeds, and the words for before and after noon.
#[no_mangle]
pub unsafe extern "C" fn kweb_set_date_formats(
    date: *const c_char,
    time: *const c_char,
    months: *const c_char,
    am: *const c_char,
    pm: *const c_char,
    week: *const c_char,
) {
    crate::ffi::guard("kweb_set_date_formats", || {
        // SAFETY: `date` is null or a NUL-terminated string C++ keeps for the call; `time` is
        // null or a NUL-terminated string C++ keeps for the call; `months` is null or a
        // NUL-terminated string C++ keeps for the call; `am` is null or a NUL-terminated
        // string C++ keeps for the call; `pm` is null or a NUL-terminated string C++ keeps for
        // the call; `week` is null or a NUL-terminated string C++ keeps for the call.
        unsafe {
            let text = |p: *const c_char| if p.is_null() { String::new() } else { std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned() };
            let mut formats = kweb::DateFormats::default();
            if !text(date).is_empty() {
                formats.date = text(date);
            }
            if !text(time).is_empty() {
                formats.time = text(time);
            }
            let names: Vec<String> = text(months).split('\n').map(str::to_owned).filter(|name| !name.is_empty()).collect();
            if names.len() == 12 {
                formats.months = names;
            }
            if !text(am).is_empty() {
                formats.am = text(am);
            }
            if !text(pm).is_empty() {
                formats.pm = text(pm);
            }
            if !text(week).is_empty() {
                formats.week = text(week);
            }
            kweb::set_date_formats(formats);
        }
    })
}

/// What was chosen in a drop-down list: `count` option numbers, or `keep` to leave it as it was.
#[no_mangle]
pub unsafe extern "C" fn kweb_view_answer_select(h: *mut KwebHandle, id: u64, options: *const u32, count: usize, keep: c_int) {
    crate::ffi::guard("kweb_view_answer_select", || {
        // SAFETY: `h` is a live handle of C++'s (see `KwebHandle`); `options` is null or holds
        // `count` items C++ keeps for the call.
        unsafe {
            let chosen = if keep != 0 || (options.is_null() && count > 0) {
                None
            } else if count == 0 {
                Some(Vec::new())
            } else {
                Some(std::slice::from_raw_parts(options, count).iter().map(|&o| o as usize).collect())
            };
            (*h).view.answer_select(id, chosen)
        }
    })
}

/// Runs a script in one of the page's worlds (0: the page's own), with `frames` in the
/// page's frames as well; the answer is the "evaluated" event with the returned id.
#[no_mangle]
pub unsafe extern "C" fn kweb_view_evaluate(h: *mut KwebHandle, script: *const c_char, world: u32, frames: c_int) -> u64 {
    crate::ffi::guard("kweb_view_evaluate", || {
        // SAFETY: `h` is a live handle of C++'s (see `KwebHandle`); `script` is null or a
        // NUL-terminated string C++ keeps for the call.
        unsafe { (*h).view.evaluate_in(world, frames != 0, text(&script)) }
    })
}

/// Runs a script in one document of the page (as a "message" event names it), the page's
/// own or a frame's, and no other.
#[no_mangle]
pub unsafe extern "C" fn kweb_view_evaluate_in_document(h: *mut KwebHandle, script: *const c_char, world: u32, document: *const c_char) -> u64 {
    crate::ffi::guard("kweb_view_evaluate_in_document", || {
        // SAFETY: `h` is a live handle of C++'s (see `KwebHandle`); `script` and `document`
        // are null or NUL-terminated strings C++ keeps for the call.
        unsafe { (*h).view.evaluate_in_document(world, text(&document), text(&script)) }
    })
}

/// The scripts of this page wait no longer (see [`kweb::View::go_on`]).
#[no_mangle]
pub unsafe extern "C" fn kweb_view_go_on(h: *mut KwebHandle, document: *const c_char, except: *const c_char) {
    crate::ffi::guard("kweb_view_go_on", || {
        // SAFETY: `h` is a live handle of C++'s (see `KwebHandle`); `document` and `except` are
        // null or NUL-terminated strings C++ keeps for the call.
        unsafe { (*h).view.go_on(text(&document), text(&except)) }
    })
}

/// Which documents the view shows (see [`kweb::View::list_frames`]); the answer is the
/// "evaluated" event with the returned id.
#[no_mangle]
pub unsafe extern "C" fn kweb_view_list_frames(h: *mut KwebHandle) -> u64 {
    crate::ffi::guard("kweb_view_list_frames", || {
        // SAFETY: `h` is a live handle of C++'s (see `KwebHandle`).
        unsafe { (*h).view.list_frames() }
    })
}

/// Puts saved values into the fields of one document (see [`kweb::View::fill_fields`]); the
/// answer is the "evaluated" event with the returned id.
#[no_mangle]
pub unsafe extern "C" fn kweb_view_fill_fields(h: *mut KwebHandle, document: *const c_char, fields: *const c_char) -> u64 {
    crate::ffi::guard("kweb_view_fill_fields", || {
        // SAFETY: `h` is a live handle of C++'s (see `KwebHandle`); `document` and `fields`
        // are null or NUL-terminated strings C++ keeps for the call.
        unsafe { (*h).view.fill_fields(text(&document), text(&fields)) }
    })
}

/// Runs a script in the page's own world; what it evaluates to, or the error, goes
/// through `__kwebFormat` of the world `format`, whose answer is the answer.
#[no_mangle]
pub unsafe extern "C" fn kweb_view_evaluate_formatted(h: *mut KwebHandle, script: *const c_char, format: u32) -> u64 {
    crate::ffi::guard("kweb_view_evaluate_formatted", || {
        // SAFETY: `h` is a live handle of C++'s (see `KwebHandle`); `script` is null or a
        // NUL-terminated string C++ keeps for the call.
        unsafe { (*h).view.evaluate_formatted(format, text(&script)) }
    })
}

/// DNS over HTTPS for kweb's own connections ("privacy.dnsOverHttps", "privacy.dnsServer").
pub(crate) fn dns_changed(settings: &kite_core::settings::Settings) {
    let mode = settings.get_str("privacy.dnsOverHttps");
    let server = matches!(mode.as_str(), "auto" | "secure").then(|| settings.get_str("privacy.dnsServer"));
    kweb::set_dns_over_https(server, mode == "secure");
}

/// The scripts kweb runs in pages, as JSON lists of what Kite gives QtWebEngine's
/// profiles (`name`, `sourceCode`, `worldId`, `runsOnSubFrames`, `injectionPoint`: 0 at
/// the document's start, 1 when it is read, else after): extensions', plugins', Kite's
/// own. The content blocker's are `site_scripts`.
pub(crate) fn set_user_scripts(list: &str) {
    let Ok(serde_json::Value::Array(list)) = serde_json::from_str(list) else { return };
    let scripts = list
        .iter()
        .map(|s| kweb::UserScript {
            name: s["name"].as_str().unwrap_or("").to_owned(),
            source: s["sourceCode"].as_str().unwrap_or("").to_owned(),
            world: s["worldId"].as_u64().unwrap_or(0) as u32,
            all_frames: s["runsOnSubFrames"].as_bool().unwrap_or(false),
            // (Kite's own run in private windows' pages; an extension's only if allowed there.)
            in_private: s["inPrivate"].as_bool().unwrap_or(true),
            when: match s["injectionPoint"].as_u64() {
                Some(0) => kweb::When::Start,
                Some(1) => kweb::When::End,
                _ => kweb::When::Idle,
            },
        })
        .collect::<Vec<_>>();
    let scripts = test_script_filter(scripts);
    kweb::set_user_scripts(scripts);
}

/// The content blocker's scripts for a document that starts, a frame's as well as a page's:
/// its scriptlets, in the page's own world before any script of the page's, and what hides
/// things (js/adblock_content.js). An embedded YouTube player has YouTube's rules so,
/// wherever it is; its ads come from where its videos do, and nothing else stops them.
fn site_scripts(document: &kweb::StartingDocument) -> Option<kweb::ScriptSet> {
    if !(document.url.starts_with("http:") || document.url.starts_with("https:")) {
        return None;
    }
    let a = app();
    // (Cosmetic filters and scriptlets are the extension's job too, where one blocks.)
    if a.runtime().content_blocker_for(document.private).is_some() {
        return None;
    }
    let plan = a.adblock.plan_in_page(document.url, document.top_host)?;
    let host = kite_core::util::host_of(document.url);
    let script = |name: &str, world: u32, source: String| kweb::UserScript {
        name: format!("kite:ab:{name}:{host}"),
        source,
        world,
        all_frames: true,
        in_private: true,
        when: kweb::When::Start,
    };
    let mut scripts = Vec::new();
    if !plan.script.is_empty() {
        scripts.push(script("page", 0, plan.script));
    }
    // Nothing to hide here, and no generic rules to ask about (the lists turn those off for
    // some sites, such as github.com): no script, which would watch every change of the page
    // for nothing.
    if !(plan.generichide && plan.hide.is_empty() && plan.procedural.is_empty() && plan.html.is_empty()) {
        let given = json!({"host": host, "secret": *crate::browser::FRAME_SECRET, "plan": {"hide": plan.hide, "procedural": plan.procedural,
            "html": plan.html, "generichide": plan.generichide, "exceptions": plan.exceptions}});
        scripts.push(script("cosmetic", 1, format!("(() => {{\nconst KITE_AB = {given};\n{}\n}})();", include_str!("js/adblock_content.js"))));
    }
    let scripts = test_script_filter(scripts);
    (!scripts.is_empty()).then(|| kweb::ScriptSet::new(scripts))
}

/// For tests: `KITE_TEST_KWEB_SCRIPTS_DUMP=<file>` writes the scripts' names, worlds and
/// lengths to the file each time they are set; `KITE_TEST_KWEB_SCRIPTS_SKIP` leaves out
/// those whose name contains one of its comma-separated parts (`world:<n>`: all of a
/// world's).
fn test_script_filter(scripts: Vec<kweb::UserScript>) -> Vec<kweb::UserScript> {
    let skip: Vec<String> =
        std::env::var("KITE_TEST_KWEB_SCRIPTS_SKIP").map(|s| s.split(',').filter(|p| !p.is_empty()).map(str::to_owned).collect()).unwrap_or_default();
    let skipped = |s: &kweb::UserScript| {
        skip.iter().any(|p| match p.strip_prefix("world:") {
            Some(world) => world.parse() == Ok(s.world),
            None => s.name.contains(p.as_str()),
        })
    };
    if let Some(file) = std::env::var_os("KITE_TEST_KWEB_SCRIPTS_DUMP") {
        let mut out = String::from("--\n");
        for s in &scripts {
            out.push_str(&format!("{}{} world {} {} bytes\n", if skipped(s) { "SKIP " } else { "" }, s.name, s.world, s.source.len()));
        }
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(file) {
            let _ = f.write_all(out.as_bytes());
        }
    }
    scripts.into_iter().filter(|s| !skipped(s)).collect()
}

#[no_mangle]
pub unsafe extern "C" fn kweb_view_mouse_move(h: *mut KwebHandle, x: f32, y: f32) {
    crate::ffi::guard("kweb_view_mouse_move", || {
        // SAFETY: `h` is a live handle of C++'s (see `KwebHandle`).
        unsafe { (*h).view.mouse_move(x, y) }
    })
}

/// A desktop drop action as kweb names what a drop does (Qt's: 1 copy, 2 move, 4 link).
fn drop_action_name(action: c_int) -> &'static str {
    match action {
        1 => "copy",
        2 => "move",
        4 => "link",
        _ => "",
    }
}

fn drop_action_of(name: &str) -> c_int {
    match name {
        "copy" => 1,
        "move" => 2,
        "link" => 4,
        _ => 0,
    }
}

/// Something is dragged over the view (kwebview.cpp, `dragEnterEvent`). `source`: the
/// drag of a page of Kite's (the id of its `dragStart` event), or 0; `items`: for a drag
/// from elsewhere, a JSON list of `{"mime": …, "data": …}` and `{"path": …}` (a file of
/// the user's); `effect_allowed`: what the source allows, as a page's `effectAllowed`;
/// `proposed`: Qt's drop action the keys held ask for, or 0.
#[no_mangle]
pub unsafe extern "C" fn kweb_view_drag_enter(
    h: *mut KwebHandle,
    x: f32,
    y: f32,
    source: u64,
    items: *const c_char,
    effect_allowed: *const c_char,
    proposed: c_int,
) {
    crate::ffi::guard("kweb_view_drag_enter", || {
        // SAFETY: `h` is a live handle of C++'s (see `KwebHandle`); the strings are null
        // or NUL-terminated ones C++ keeps for the call.
        unsafe {
            let items: Vec<serde_json::Value> = serde_json::from_str(text(&items)).unwrap_or_default();
            let items = items
                .iter()
                .filter_map(|item| match (item["path"].as_str(), item["mime"].as_str(), item["data"].as_str()) {
                    (Some(path), ..) => Some(kweb::DragData::File(path.into())),
                    (None, Some(mime), Some(data)) => Some(kweb::DragData::Text { mime: mime.to_owned(), data: data.to_owned() }),
                    _ => None,
                })
                .collect();
            (*h).view.drag_enter(x, y, (source != 0).then_some(source), items, text(&effect_allowed), drop_action_name(proposed));
        }
    })
}

/// The drag over the view moved. What a drop there would do, as Qt's drop action (0:
/// nothing): the page is waited for a moment (`kweb::View::drag_move`).
#[no_mangle]
pub unsafe extern "C" fn kweb_view_drag_move(h: *mut KwebHandle, x: f32, y: f32, proposed: c_int, wait_ms: c_int) -> c_int {
    crate::ffi::guard("kweb_view_drag_move", || {
        // SAFETY: `h` is a live handle of C++'s (see `KwebHandle`).
        unsafe { drop_action_of((*h).view.drag_move(x, y, drop_action_name(proposed), std::time::Duration::from_millis(wait_ms.clamp(0, 100) as u64))) }
    })
}

#[no_mangle]
pub unsafe extern "C" fn kweb_view_drag_leave(h: *mut KwebHandle) {
    crate::ffi::guard("kweb_view_drag_leave", || {
        // SAFETY: `h` is a live handle of C++'s (see `KwebHandle`).
        unsafe { (*h).view.drag_leave() }
    })
}

#[no_mangle]
pub unsafe extern "C" fn kweb_view_drag_drop(h: *mut KwebHandle, x: f32, y: f32) {
    crate::ffi::guard("kweb_view_drag_drop", || {
        // SAFETY: `h` is a live handle of C++'s (see `KwebHandle`).
        unsafe { (*h).view.drag_drop(x, y) }
    })
}

/// The drag of a page of this view that Kite carried is over, with Qt's drop action
/// done (0: none).
#[no_mangle]
pub unsafe extern "C" fn kweb_view_drag_end(h: *mut KwebHandle, id: u64, action: c_int) {
    crate::ffi::guard("kweb_view_drag_end", || {
        // SAFETY: `h` is a live handle of C++'s (see `KwebHandle`).
        unsafe {
            let done = drop_action_name(action);
            (*h).view.drag_end(id, if done.is_empty() { "none" } else { done })
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn kweb_view_mouse_left(h: *mut KwebHandle) {
    crate::ffi::guard("kweb_view_mouse_left", || {
        // SAFETY: `h` is a live handle of C++'s (see `KwebHandle`).
        unsafe { (*h).view.mouse_left() }
    })
}

/// The modifier keys and mouse buttons (Qt's) held just before the next pointer event.
#[no_mangle]
pub unsafe extern "C" fn kweb_view_held(h: *mut KwebHandle, qt_modifiers: u32, buttons: u32) {
    crate::ffi::guard("kweb_view_held", || {
        // SAFETY: `h` is a live handle of C++'s (see `KwebHandle`).
        // (Qt's first five buttons are numbered as pages know them.)
        unsafe { (*h).view.held(modifiers_of(qt_modifiers), (buttons & 0x1f) as u16) }
    })
}

/// `button`: Qt's (1 left, 2 right, 4 middle, 8 back, 16 forward).
#[no_mangle]
pub unsafe extern "C" fn kweb_view_mouse_button(h: *mut KwebHandle, x: f32, y: f32, button: c_int, down: c_int) {
    crate::ffi::guard("kweb_view_mouse_button", || {
        // SAFETY: `h` is a live handle of C++'s (see `KwebHandle`).
        unsafe {
            let button = match button {
                1 => kweb::Button::Left,
                2 => kweb::Button::Right,
                4 => kweb::Button::Middle,
                8 => kweb::Button::Back,
                16 => kweb::Button::Forward,
                _ => return,
            };
            (*h).view.mouse_button(x, y, button, down != 0)
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn kweb_view_wheel(h: *mut KwebHandle, x: f32, y: f32, dx: f64, dy: f64) {
    crate::ffi::guard("kweb_view_wheel", || {
        // SAFETY: `h` is a live handle of C++'s (see `KwebHandle`).
        unsafe { (*h).view.wheel(x, y, dx, dy, false) }
    })
}

/// A finger on a touch screen. `phase`: 0 down, 1 moved, 2 up, 3 taken away.
#[no_mangle]
pub unsafe extern "C" fn kweb_view_touch(h: *mut KwebHandle, id: c_int, phase: c_int, x: f32, y: f32) {
    crate::ffi::guard("kweb_view_touch", || {
        // SAFETY: `h` is a live handle of C++'s (see `KwebHandle`).
        unsafe {
            let phase = match phase {
                0 => kweb::TouchPhase::Down,
                1 => kweb::TouchPhase::Move,
                2 => kweb::TouchPhase::Up,
                _ => kweb::TouchPhase::Cancel,
            };
            (*h).view.touch(id, phase, x, y)
        }
    })
}

/// A key as Qt has it: its `key()`, `text()`, `nativeScanCode()` and `modifiers()`.
#[no_mangle]
pub unsafe extern "C" fn kweb_view_key(
    h: *mut KwebHandle,
    down: c_int,
    qt_key: c_int,
    key_text: *const c_char,
    scan_code: u32,
    qt_modifiers: u32,
    repeat: c_int,
) {
    crate::ffi::guard("kweb_view_key", || {
        // SAFETY: `h` is a live handle of C++'s (see `KwebHandle`); `key_text` is null or a
        // NUL-terminated string C++ keeps for the call.
        unsafe {
            let keypad = qt_modifiers & 0x2000_0000 != 0;
            let code = code_of(scan_code);
            (*h).view.key(kweb::KeyInput {
                down: down != 0,
                key: key_of(qt_key as u32, text(&key_text), qt_modifiers & 0x0200_0000 != 0),
                code,
                location: location_of(code, keypad),
                modifiers: modifiers_of(qt_modifiers),
                repeat: repeat != 0,
            })
        }
    })
}

fn modifiers_of(qt: u32) -> Modifiers {
    let mut m = Modifiers::empty();
    if qt & 0x0200_0000 != 0 {
        m |= Modifiers::SHIFT
    }
    if qt & 0x0400_0000 != 0 {
        m |= Modifiers::CONTROL
    }
    if qt & 0x0800_0000 != 0 {
        m |= Modifiers::ALT
    }
    if qt & 0x1000_0000 != 0 {
        m |= Modifiers::META
    }
    m
}

fn location_of(code: Code, keypad: bool) -> Location {
    match code {
        Code::ShiftLeft | Code::ControlLeft | Code::AltLeft | Code::MetaLeft => Location::Left,
        Code::ShiftRight | Code::ControlRight | Code::AltRight | Code::MetaRight => Location::Right,
        _ if keypad => Location::Numpad,
        _ => Location::Standard,
    }
}

/// Qt's key to the DOM's: a named key, or the text it types.
fn key_of(qt: u32, text: &str, shift: bool) -> Key {
    use NamedKey as N;
    let named = match qt {
        0x0100_0000 => N::Escape,
        0x0100_0001 | 0x0100_0002 => N::Tab,
        0x0100_0003 => N::Backspace,
        0x0100_0004 | 0x0100_0005 => N::Enter,
        0x0100_0006 => N::Insert,
        0x0100_0007 => N::Delete,
        0x0100_0008 => N::Pause,
        0x0100_0009 => N::PrintScreen,
        0x0100_000b => N::Clear,
        0x0100_0010 => N::Home,
        0x0100_0011 => N::End,
        0x0100_0012 => N::ArrowLeft,
        0x0100_0013 => N::ArrowUp,
        0x0100_0014 => N::ArrowRight,
        0x0100_0015 => N::ArrowDown,
        0x0100_0016 => N::PageUp,
        0x0100_0017 => N::PageDown,
        0x0100_0020 => N::Shift,
        0x0100_0021 => N::Control,
        0x0100_0022 | 0x0100_0053 | 0x0100_0054 => N::Meta,
        0x0100_0023 => N::Alt,
        0x0100_1103 => N::AltGraph,
        0x0100_0024 => N::CapsLock,
        0x0100_0025 => N::NumLock,
        0x0100_0026 => N::ScrollLock,
        0x0100_0030 => N::F1,
        0x0100_0031 => N::F2,
        0x0100_0032 => N::F3,
        0x0100_0033 => N::F4,
        0x0100_0034 => N::F5,
        0x0100_0035 => N::F6,
        0x0100_0036 => N::F7,
        0x0100_0037 => N::F8,
        0x0100_0038 => N::F9,
        0x0100_0039 => N::F10,
        0x0100_003a => N::F11,
        0x0100_003b => N::F12,
        0x0100_003c => N::F13,
        0x0100_003d => N::F14,
        0x0100_003e => N::F15,
        0x0100_003f => N::F16,
        0x0100_0040 => N::F17,
        0x0100_0041 => N::F18,
        0x0100_0042 => N::F19,
        0x0100_0043 => N::F20,
        0x0100_0044 => N::F21,
        0x0100_0045 => N::F22,
        0x0100_0046 => N::F23,
        0x0100_0047 => N::F24,
        0x0100_0055 => N::ContextMenu,
        _ => {
            // What it types; with Ctrl held Qt gives a control character, so the key's own
            // letter then (Qt's key values of the printable keys are their characters).
            let typed = text.chars().next().filter(|c| !c.is_control());
            return match typed {
                Some(_) => Key::Character(text.to_owned()),
                None => match char::from_u32(qt).filter(|c| qt < 0x0100_0000 && !c.is_control()) {
                    Some(c) if shift => Key::Character(c.to_uppercase().collect()),
                    Some(c) => Key::Character(c.to_lowercase().collect()),
                    None => Key::Named(N::Unidentified),
                },
            };
        }
    };
    Key::Named(named)
}

/// The physical key, from the scan code X11 and Wayland report (the kernel's plus 8).
fn code_of(scan: u32) -> Code {
    const KEYS: &[(u32, Code)] = &[
        (1, Code::Escape),
        (2, Code::Digit1),
        (3, Code::Digit2),
        (4, Code::Digit3),
        (5, Code::Digit4),
        (6, Code::Digit5),
        (7, Code::Digit6),
        (8, Code::Digit7),
        (9, Code::Digit8),
        (10, Code::Digit9),
        (11, Code::Digit0),
        (12, Code::Minus),
        (13, Code::Equal),
        (14, Code::Backspace),
        (15, Code::Tab),
        (16, Code::KeyQ),
        (17, Code::KeyW),
        (18, Code::KeyE),
        (19, Code::KeyR),
        (20, Code::KeyT),
        (21, Code::KeyY),
        (22, Code::KeyU),
        (23, Code::KeyI),
        (24, Code::KeyO),
        (25, Code::KeyP),
        (26, Code::BracketLeft),
        (27, Code::BracketRight),
        (28, Code::Enter),
        (29, Code::ControlLeft),
        (30, Code::KeyA),
        (31, Code::KeyS),
        (32, Code::KeyD),
        (33, Code::KeyF),
        (34, Code::KeyG),
        (35, Code::KeyH),
        (36, Code::KeyJ),
        (37, Code::KeyK),
        (38, Code::KeyL),
        (39, Code::Semicolon),
        (40, Code::Quote),
        (41, Code::Backquote),
        (42, Code::ShiftLeft),
        (43, Code::Backslash),
        (44, Code::KeyZ),
        (45, Code::KeyX),
        (46, Code::KeyC),
        (47, Code::KeyV),
        (48, Code::KeyB),
        (49, Code::KeyN),
        (50, Code::KeyM),
        (51, Code::Comma),
        (52, Code::Period),
        (53, Code::Slash),
        (54, Code::ShiftRight),
        (55, Code::NumpadMultiply),
        (56, Code::AltLeft),
        (57, Code::Space),
        (58, Code::CapsLock),
        (59, Code::F1),
        (60, Code::F2),
        (61, Code::F3),
        (62, Code::F4),
        (63, Code::F5),
        (64, Code::F6),
        (65, Code::F7),
        (66, Code::F8),
        (67, Code::F9),
        (68, Code::F10),
        (69, Code::NumLock),
        (70, Code::ScrollLock),
        (71, Code::Numpad7),
        (72, Code::Numpad8),
        (73, Code::Numpad9),
        (74, Code::NumpadSubtract),
        (75, Code::Numpad4),
        (76, Code::Numpad5),
        (77, Code::Numpad6),
        (78, Code::NumpadAdd),
        (79, Code::Numpad1),
        (80, Code::Numpad2),
        (81, Code::Numpad3),
        (82, Code::Numpad0),
        (83, Code::NumpadDecimal),
        (85, Code::Lang5),
        (86, Code::IntlBackslash),
        (87, Code::F11),
        (88, Code::F12),
        (89, Code::IntlRo),
        (90, Code::Lang3),
        (91, Code::Lang4),
        (92, Code::Convert),
        (93, Code::KanaMode),
        (94, Code::NonConvert),
        (96, Code::NumpadEnter),
        (97, Code::ControlRight),
        (98, Code::NumpadDivide),
        (99, Code::PrintScreen),
        (100, Code::AltRight),
        (102, Code::Home),
        (103, Code::ArrowUp),
        (104, Code::PageUp),
        (105, Code::ArrowLeft),
        (106, Code::ArrowRight),
        (107, Code::End),
        (108, Code::ArrowDown),
        (109, Code::PageDown),
        (110, Code::Insert),
        (111, Code::Delete),
        (113, Code::AudioVolumeMute),
        (114, Code::AudioVolumeDown),
        (115, Code::AudioVolumeUp),
        (117, Code::NumpadEqual),
        (119, Code::Pause),
        (121, Code::NumpadComma),
        (122, Code::Lang1),
        (123, Code::Lang2),
        (124, Code::IntlYen),
        (125, Code::MetaLeft),
        (126, Code::MetaRight),
        (127, Code::ContextMenu),
        (163, Code::MediaTrackNext),
        (164, Code::MediaPlayPause),
        (165, Code::MediaTrackPrevious),
        (166, Code::MediaStop),
        (183, Code::F13),
        (184, Code::F14),
        (185, Code::F15),
        (186, Code::F16),
        (187, Code::F17),
        (188, Code::F18),
        (189, Code::F19),
        (190, Code::F20),
        (191, Code::F21),
        (192, Code::F22),
        (193, Code::F23),
        (194, Code::F24),
    ];
    let kernel = scan.wrapping_sub(8);
    KEYS.iter().find(|(k, _)| *k == kernel).map_or(Code::Unidentified, |(_, code)| *code)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The TLS library's words, as it writes them with and without the particulars.
    #[test]
    fn certificate_faults_in_plain_words() {
        for (reason, words) in [
            ("client error (Connect): invalid peer certificate: UnknownIssuer", "made by the server itself"),
            ("invalid peer certificate: certificate not valid for name \"a.example\"; certificate is only valid for DnsName(\"b.example\")", "another server"),
            ("invalid peer certificate: certificate expired: verification time 5 (UNIX), but certificate is not valid after 4 (1 seconds ago)", "has expired"),
            ("invalid peer certificate: certificate not valid yet: verification time 5 (UNIX)", "not valid yet"),
            ("invalid peer certificate: Revoked", "taken back"),
            ("something new", "something new"),
        ] {
            assert!(super::certificate_words(reason).contains(words), "{reason}: {}", super::certificate_words(reason));
        }
    }

    /// (What is given to those who may have it needs a Kite that runs: kwebt/homefiles.py.)
    #[test]
    fn a_start_page_of_ones_own_is_for_itself_only() {
        let page = "kite://startpage/home/";
        for (initiator, destination) in [
            ("https://a.example", "document"),
            ("https://a.example", "iframe"),
            ("https://a.example", "script"),
            ("moz-extension://startpage", "image"),
            ("kite://startpage.example", "script"),
            ("null", "iframe"),
            ("null", "image"),
            ("null", "script"),
            ("null", ""),
            ("", "image"),
        ] {
            let request = |url| kweb::SchemeRequest { url, method: "GET", initiator, destination, private: false };
            for url in [page, "kite://startpage/home/data.json"] {
                assert!(kite_page(&request(url)).is_none(), "{initiator} {destination} {url}");
            }
            if destination != "document" || initiator.starts_with("https") {
                assert!(kite_page(&request("kite:search?q=a.example")).is_none(), "{initiator} {destination}");
            }
        }
        assert!(kite_page(&kweb::SchemeRequest { url: page, method: "POST", initiator: "", destination: "document", private: false }).is_none());
    }

    #[test]
    fn keys_from_qt() {
        assert_eq!(key_of(0x0100_0004, "\r", false), Key::Named(NamedKey::Enter));
        assert_eq!(key_of(0x41, "a", false), Key::Character("a".into()));
        assert_eq!(key_of(0x41, "A", false), Key::Character("A".into()));
        // Ctrl+A: Qt's text is the control character.
        assert_eq!(key_of(0x41, "\u{1}", false), Key::Character("a".into()));
        assert_eq!(key_of(0xe4, "ä", false), Key::Character("ä".into()));
        assert_eq!(key_of(0x0100_0012, "", false), Key::Named(NamedKey::ArrowLeft));
        // Ctrl+Shift+P: the key's own letter, as it would be typed.
        assert_eq!(key_of(0x50, "\u{10}", true), Key::Character("P".into()));
        assert_eq!(key_of(0x0100_003c, "", false), Key::Named(NamedKey::F13));
        assert_eq!(code_of(38), Code::KeyA);
        assert_eq!(code_of(36), Code::Enter);
        assert_eq!(code_of(0), Code::Unidentified);
        assert_eq!(location_of(Code::ShiftRight, false), Location::Right);
        assert_eq!(location_of(Code::Numpad1, true), Location::Numpad);
        assert_eq!(modifiers_of(0x0600_0000), Modifiers::SHIFT | Modifiers::CONTROL);
    }
}

#[cfg(test)]
mod cookie_copy_tests {
    use super::set_cookie_line;

    #[test]
    fn cookies_keep_their_scope() {
        let domain = serde_json::json!({"name": "SID", "value": "abc", "domain": ".google.com", "path": "/", "secure": true,
            "httpOnly": true, "session": false, "expirationDate": 1893456000.0, "sameSite": "no_restriction"});
        let (url, line) = set_cookie_line(&domain).unwrap();
        assert_eq!(url, "https://google.com/");
        assert_eq!(line, "SID=abc; Path=/; Domain=google.com; Secure; HttpOnly; SameSite=None; Expires=Tue, 01 Jan 2030 00:00:00 GMT");
        let host = serde_json::json!({"name": "__Host-x", "value": "1", "domain": "accounts.google.com", "path": "/", "secure": true,
            "httpOnly": false, "session": true, "expirationDate": 0.0, "sameSite": "lax"});
        let (url, line) = set_cookie_line(&host).unwrap();
        assert_eq!(url, "https://accounts.google.com/");
        assert_eq!(line, "__Host-x=1; Path=/; Secure; SameSite=Lax");
        // (What a site did not say is not said for it: such a cookie goes everywhere.)
        let c = serde_json::json!({"name": "y", "value": "2", "domain": "example.com", "path": "/", "secure": false,
            "httpOnly": false, "session": true, "expirationDate": 0.0, "sameSite": "unspecified"});
        assert_eq!(set_cookie_line(&c).unwrap().1, "y=2; Path=/");
        let bad = serde_json::json!({"name": "a", "value": "x; Domain=evil.com", "domain": "example.com"});
        assert!(set_cookie_line(&bad).is_none());
    }
}

/// The user agent kweb sends to `url`'s host: the site's own (Site Settings), else the
/// one chosen for all sites (Kite's own: the Firefox identity). For what Kite fetches
/// for a kweb page itself (Copy Image, saving the page, a picture's preview), so that it
/// goes as the page's own requests do. `None`: the one for all sites.
pub(crate) fn kweb_user_agent(url: Option<&str>) -> String {
    let servo = kweb::servo_user_agent();
    if let Some(ua) = url.filter(|url| url.starts_with("http")).and_then(|url| app().privacy.site_user_agent_kweb(&kite_core::util::host_of(url), &servo)) {
        return ua;
    }
    kite_core::util::resolve_kweb_user_agent(&app().shared.settings().get_str("web.userAgent"), &servo)
}

// The C interface above, driven as C++ drives it (kwebview/ffi_tests.rs).
#[cfg(test)]
mod ffi_tests;
