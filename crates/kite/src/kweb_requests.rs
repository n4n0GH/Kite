//! What becomes of the requests of kweb's pages: Kite's own rules for page loads, what
//! extensions ask to be done with a request (`webRequest` listeners that may block,
//! `declarativeNetRequest` rules), and the content blocker. As `kite_intercept` (ffi.rs)
//! has it for QtWebEngine's, with two differences: an extension that is asked answers
//! while the engine goes on (a thread of kweb's waits for it, not the one that paints),
//! and kweb knows which tab and which document a request is from.

use crate::ffi::{ask_web_request_listeners, blocked_for_child, builtin_page_redirect, ListenersSay, PageRequest};
use crate::state::app;
use kite_core::webext::dnr::Outcome;
use kweb::Verdict;

/// A request, kept for the thread that finds out about it.
struct Asked {
    url: String,
    method: String,
    kind: &'static str,
    /// The page the request is for, as far as it can be told.
    page: String,
    /// The origin of the document that asks ("null", or "" if it isn't known).
    asked_by: String,
    /// The document that asks, or its origin if it sends no referrer.
    source: String,
    view: u64,
    private: bool,
}

/// A request's kind, named as QtWebEngine's are.
fn kind_of(request: &kweb::Request) -> &'static str {
    match request.destination {
        "document" if request.main_frame => "mainFrame",
        "document" | "iframe" | "frame" => "subFrame",
        "script" => "script",
        "style" | "xslt" => "stylesheet",
        "image" => "image",
        "font" => "fontResource",
        "audio" | "video" | "track" => "media",
        "object" | "embed" => "object",
        "worker" => "worker",
        "sharedworker" => "sharedWorker",
        "serviceworker" => "serviceWorker",
        "report" => "cspReport",
        "" if request.websocket => "websocket",
        "" if request.beacon => "ping",
        "" => "xhr",
        _ => "other",
    }
}

/// The page a request is for. A view tells its new address a moment after the page's
/// first requests, when the one before still counts as shown: what the page's own
/// document asks for (not a frame's) names its site by itself.
fn page_of(request: &kweb::Request, kind: &str) -> String {
    let known = !matches!(request.asked_by, "" | "null");
    if kind == "mainFrame" {
        request.url.to_owned()
    } else if !request.from_frame && known && kite_core::util::origin_of(request.page) != request.asked_by {
        format!("{}/", request.asked_by)
    } else {
        request.page.to_owned()
    }
}

/// Decides about a request: at once, or, where extensions have a say, on another thread.
pub(crate) fn decide(request: &kweb::Request) -> kweb::Decision {
    let kind = kind_of(request);
    // Pictures not loaded (Settings → Browsing, "Load images"), as QtWebEngine has it.
    if kind == "image" && !app().shared.settings().get_bool("web.autoloadImages") {
        return Verdict::Block.into();
    }
    if !(request.url.starts_with("http") || request.url.starts_with("ws")) {
        return Verdict::Allow.into();
    }
    // A child's profile that may not open private windows: nothing loads in one. (The
    // interface doesn't open them there; this holds if a way to was missed.)
    if request.private && !app().parental.allows(kite_core::parental::Permission::PrivateWindows) {
        return Verdict::Block.into();
    }
    // A child's profile: nothing is fetched from a site it is kept from, whatever asks. (A
    // page load is sent to the page that says so, below.)
    if kind != "mainFrame" && blocked_for_child(request.url).is_some() {
        return Verdict::Block.into();
    }
    let source = match request.referrer {
        Some(referrer) if !referrer.is_empty() => referrer,
        _ if request.asked_by == "null" => "",
        _ => request.asked_by,
    };
    let asked = Asked {
        url: request.url.to_owned(),
        method: request.method.to_owned(),
        kind,
        page: page_of(request, kind),
        asked_by: request.asked_by.to_owned(),
        source: source.to_owned(),
        view: request.view,
        private: request.private,
    };
    if app().extensions_judge_requests() {
        kweb::Decision::Later(Box::new(move || judge(&asked, true)))
    } else {
        judge(&asked, false).into()
    }
}

/// What one look at an address came to.
enum Step {
    /// As it is.
    Send,
    /// This address instead, which is looked at in turn.
    To(String),
    Done(Verdict),
}

fn judge(asked: &Asked, extensions: bool) -> Verdict {
    let tab = if extensions { crate::kwebview::tab_of(asked.view) } else { None };
    let mut url = asked.url.clone();
    let mut headers = Vec::new();
    // (As many times as anything sends it on to somewhere else in earnest; more is two
    // extensions, or one, sending it back and forth.)
    for _ in 0..6 {
        match look_at(asked, &url, extensions.then_some(tab), &mut headers) {
            Step::To(to) if to != url => url = to,
            Step::To(_) | Step::Send => {
                let moved = url != asked.url;
                return match (moved, headers.is_empty()) {
                    (false, true) => Verdict::Allow,
                    (true, true) => Verdict::Rewrite(url),
                    _ => Verdict::Change { url: moved.then_some(url), headers },
                };
            }
            Step::Done(verdict) => return verdict,
        }
    }
    log::warn!("a request goes round between addresses and isn't sent: {}", &asked.url[..asked.url.floor_char_boundary(120)]);
    Verdict::Block
}

/// `extensions`: they are asked, and the tab it is from, if it is from one.
fn look_at(asked: &Asked, url: &str, extensions: Option<Option<i64>>, headers: &mut Vec<(String, String)>) -> Step {
    let a = app();
    let kind = asked.kind;
    // Never interfere with add-on installs from AMO.
    if kite_core::webext::amo::is_amo_download(url) {
        return Step::Send;
    }
    // A page load goes where Kite sends it: a warning about a dangerous site (a page of
    // Kite's, which QtWebEngine shows), without tracking parameters, over https.
    if kind == "mainFrame" {
        if let Some(to) = builtin_page_redirect(url) {
            return if to.starts_with("kite:") { Step::Done(Verdict::Divert(to)) } else { Step::To(to) };
        }
    } else if url != asked.url && blocked_for_child(url).is_some() {
        return Step::Done(Verdict::Block);
    }
    if let Some(tab) = extensions {
        // (A page load has no document that it is in.)
        let initiator = if asked.asked_by == "null" && kind == "mainFrame" { "" } else { &asked.asked_by };
        let said = ask_web_request_listeners(&PageRequest {
            url,
            first_party: if kind == "mainFrame" { url } else { &asked.page },
            initiator,
            rtype: kind,
            method: &asked.method,
            in_private: asked.private,
            tab,
            tab_is_certain: true,
            // (Not the user interface's thread: nothing is held up but the request.)
            wait: std::time::Duration::from_secs(2),
        });
        match said {
            ListenersSay::Block => return Step::Done(Verdict::Block),
            ListenersSay::Redirect(to) => return sent_to(to, asked),
            ListenersSay::Nothing => {}
        }
        let rt = a.runtime();
        match rt.dnr_check(url, if initiator.is_empty() { &asked.page } else { initiator }, &asked.method, kind, asked.private) {
            Outcome::Block => return Step::Done(Verdict::Block),
            Outcome::Redirect(to) => {
                drop(rt);
                return sent_to(to, asked);
            }
            Outcome::Headers(set) => *headers = set,
            Outcome::None => {}
        }
        // An extension like uBlock Origin does the content blocking.
        if rt.content_blocker_for(asked.private).is_some() {
            return Step::Send;
        }
    }
    match a.adblock.check_in_page(url, &asked.source, &asked.page, kind) {
        kite_core::adblock::Verdict::Allow => Step::Send,
        kite_core::adblock::Verdict::Block => Step::Done(Verdict::Block),
        kite_core::adblock::Verdict::Redirect(to) if to.starts_with("http") => Step::To(to),
        // A harmless stand-in for what was asked (a script that does nothing, a
        // transparent picture), as QtWebEngine's pages get it.
        kite_core::adblock::Verdict::Redirect(to) => Step::Done(match data_url(&to) {
            Some((mime, body)) if kind != "xhr" && kind != "subFrame" => Verdict::Respond { mime, body },
            _ => Verdict::Block,
        }),
    }
}

/// An extension sends a request somewhere else: to another web address, or to a stand-in,
/// which the request is answered with (a `data:` address, a file of its own).
fn sent_to(to: String, asked: &Asked) -> Step {
    let own = to.starts_with("moz-extension:");
    if asked.kind == "mainFrame" {
        // Its own page (a notice that the page is blocked, say) QtWebEngine shows.
        return if own { Step::Done(Verdict::Divert(to)) } else { Step::To(to) };
    }
    if to.starts_with("http") || to.starts_with("ws") {
        return Step::To(to);
    }
    let answer = if own {
        // (By the rules for a page that asks for the file itself.)
        let initiator = if asked.asked_by.is_empty() { "null" } else { &asked.asked_by };
        let (status, mime, body) = crate::ffi::serve(&to, initiator, asked.private);
        (status == 200).then_some((mime, body))
    } else {
        data_url(&to)
    };
    Step::Done(match answer {
        // A page of an extension's works only as one, which a frame in kweb can't be: the
        // frame is empty.
        Some((mime, _)) if own && mime == "text/html" => Verdict::Respond { mime, body: b"<!DOCTYPE html>".to_vec() },
        Some((mime, body)) => Verdict::Respond { mime, body },
        None => Verdict::Block,
    })
}

/// What a `data:` address holds: its type and its bytes.
fn data_url(url: &str) -> Option<(String, Vec<u8>)> {
    use base64::Engine as _;
    let (head, payload) = url.strip_prefix("data:")?.split_once(',')?;
    let (mime, base64) = match head.strip_suffix(";base64") {
        Some(mime) => (mime, true),
        None => (head, false),
    };
    let mime = if mime.is_empty() { "text/plain".to_owned() } else { mime.to_owned() };
    let body =
        if base64 { base64::engine::general_purpose::STANDARD.decode(payload.trim()).ok()? } else { percent_encoding::percent_decode_str(payload).collect() };
    Some((mime, body))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request<'a>(url: &'a str, page: &'a str, asked_by: &'a str, destination: &'a str) -> kweb::Request<'a> {
        kweb::Request {
            url,
            method: "GET",
            referrer: None,
            page,
            destination,
            main_frame: destination == "document",
            asked_by,
            from_frame: false,
            websocket: false,
            beacon: false,
            view: 1,
            private: false,
        }
    }

    #[test]
    fn the_page_a_request_is_for() {
        let mut r = request("https://cdn.example/a.js", "https://news.example/article", "https://news.example", "script");
        assert_eq!(page_of(&r, "script"), "https://news.example/article");
        // The view still names the page before.
        r.asked_by = "https://other.example";
        assert_eq!(page_of(&r, "script"), "https://other.example/");
        // A frame of another site's is in the page that is shown.
        r.from_frame = true;
        assert_eq!(page_of(&r, "script"), "https://news.example/article");
        // A sandboxed document doesn't say whose it is.
        (r.from_frame, r.asked_by) = (false, "null");
        assert_eq!(page_of(&r, "script"), "https://news.example/article");
        let r = request("https://next.example/", "https://news.example/article", "null", "document");
        assert_eq!(page_of(&r, "mainFrame"), "https://next.example/");
    }

    #[test]
    fn kinds() {
        let mut r = request("wss://x.example/", "https://x.example/", "https://x.example", "");
        assert_eq!(kind_of(&r), "xhr");
        r.websocket = true;
        assert_eq!(kind_of(&r), "websocket");
        (r.websocket, r.beacon) = (false, true);
        assert_eq!(kind_of(&r), "ping");
        assert_eq!(kind_of(&request("https://x.example/", "", "null", "document")), "mainFrame");
        assert_eq!(kind_of(&request("https://x.example/", "", "https://x.example", "iframe")), "subFrame");
    }

    #[test]
    fn data_addresses() {
        assert_eq!(data_url("data:text/javascript;base64,KCkgPT4ge30="), Some(("text/javascript".into(), b"() => {}".to_vec())));
        assert_eq!(data_url("data:,a%20b"), Some(("text/plain".into(), b"a b".to_vec())));
        assert_eq!(data_url("https://x.example/"), None);
    }
}
