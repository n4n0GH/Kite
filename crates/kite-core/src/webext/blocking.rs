//! Blocking `webRequest` listeners.
//!
//! The network interceptor runs synchronously on Qt's UI thread, while
//! extension background pages live in renderer processes that normally talk
//! to Kite over QWebChannel — which is also served by the UI thread. So a
//! blocking listener can't be asked over the usual channel without
//! deadlocking.
//!
//! Instead, background pages with blocking listeners keep a WebSocket open to
//! this hub, a tiny localhost server running on its own threads. The
//! interceptor sends each request's details to the extensions that want it
//! and waits (with a timeout) for their verdicts; the replies are read by
//! the per-connection threads and never touch the UI thread.
//!
//! Protocol (JSON text frames):
//! * hub → page: `{"id": n, "event": "onBeforeRequest", "details": {...}}`
//! * page → hub: `{"id": n, "result": {"cancel": true} | {"redirectUrl": ...} | null}`
//!
//! A listener may need the API for its answer (Firefox Multi-Account Containers looks up
//! the tab, its settings and the container before it says). Over QWebChannel those calls
//! would wait for the very thread that waits for the answer. So while a page has a question
//! open, its calls come over this connection as well ([`BlockingHub::take_calls`]):
//! * page → hub: `{"call": {"ctx", "method", "args", "callId"}}`
//! * hub → page: the reply, as the page's transport takes it over QWebChannel, or
//!   `{"again": callId}` for a call that has to go the usual way.
//!
//! A connection is an extension page's (the `Origin` its browser sends, which
//! a web page can't choose), and its first message is the extension's
//! per-session token: `{"token": "…"}`. The token is never part of the
//! address: addresses are what other extensions' `webRequest` listeners and
//! rules are shown.

use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicU16, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tungstenite::protocol::Role;
use tungstenite::{Message, WebSocket};

struct Conn {
    id: u64,
    ws: Mutex<WebSocket<TcpStream>>,
}

/// A reply from one extension: (extension id, listener result).
pub type Verdict = (String, Value);

/// Makes an API call of a page's: (extension, the page's origin, the call) → what to send back.
pub type Calls = Box<dyn Fn(&str, &str, &Value) -> Vec<String> + Send + Sync>;

#[derive(Default)]
pub struct BlockingHub {
    calls: OnceLock<Calls>,
    port: AtomicU16,
    tokens: Mutex<HashMap<String, String>>,
    conns: Mutex<HashMap<String, Vec<Arc<Conn>>>>,
    pending: Mutex<HashMap<u64, (String, mpsc::Sender<Verdict>)>>,
    next: AtomicU64,
    /// Extensions that missed a deadline are skipped until then, so a busy
    /// background page (e.g. still loading its filter lists) doesn't stall
    /// every request by the full timeout.
    slow: Mutex<HashMap<String, Instant>>,
    /// Startup probes: question id -> extension. An extension is ready once
    /// it has answered its probe, which a listener like uBlock Origin's only
    /// does after its filter lists are loaded.
    probes: Mutex<HashMap<u64, String>>,
    ready: Mutex<HashSet<String>>,
}

/// Tab id of the startup probe: one that never exists. (uBlock Origin only
/// holds back requests that belong to a tab.)
const PROBE_TAB: i64 = i32::MAX as i64 - 1;

/// How long a new connection gets to say whose it is.
const HELLO_TIMEOUT: Duration = Duration::from_secs(10);

/// Answers that took longer than this are in the debug log.
const SLOW_ANSWER: Duration = Duration::from_millis(1);

/// How long an extension that timed out is left out.
const BACKOFF: Duration = Duration::from_secs(1);

/// How the `Origin` of an extension page's connection starts.
const EXTENSION_ORIGIN: &str = "moz-extension://";

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl BlockingHub {
    pub fn new() -> Self {
        Self::default()
    }

    /// Port of the listening socket, 0 if not started.
    pub fn port(&self) -> u16 {
        self.port.load(Ordering::Relaxed)
    }

    /// Bind to a random localhost port and start accepting connections.
    pub fn start(self: &Arc<Self>) -> std::io::Result<u16> {
        if self.port() != 0 {
            return Ok(self.port());
        }
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        let port = listener.local_addr()?.port();
        self.port.store(port, Ordering::Relaxed);
        let hub = self.clone();
        std::thread::Builder::new().name("kite-webrequest".into()).spawn(move || {
            for stream in listener.incoming().flatten() {
                let hub = hub.clone();
                let _ = std::thread::Builder::new().name("kite-webrequest-conn".into()).spawn(move || hub.serve(stream));
            }
        })?;
        log::debug!("webRequest blocking hub listening on 127.0.0.1:{port}");
        Ok(port)
    }

    pub fn add_token(&self, token: &str, ext: &str) {
        lock(&self.tokens).insert(token.to_owned(), ext.to_owned());
    }

    /// Who makes the API calls that come over the connections (once, at start). Called from
    /// the connections' threads, in the order a page made them.
    pub fn take_calls(&self, calls: Calls) {
        let _ = self.calls.set(calls);
    }

    /// Has the extension answered its startup probe?
    pub fn is_ready(&self, ext: &str) -> bool {
        lock(&self.ready).contains(ext)
    }

    #[cfg(test)]
    fn is_connected(&self, ext: &str) -> bool {
        lock(&self.conns).get(ext).is_some_and(|v| !v.is_empty())
    }

    fn serve(&self, stream: TcpStream) {
        let _ = stream.set_nodelay(true);
        // (Nothing may hold a thread here by saying nothing.)
        let _ = stream.set_read_timeout(Some(HELLO_TIMEOUT));
        let mut origin = String::new();
        let accepted = tungstenite::accept_hdr(stream, |req: &Request, resp: Response| {
            // Only extension pages: a web page's connection says where it is from.
            origin = req.headers().get("origin").and_then(|o| o.to_str().ok()).unwrap_or_default().to_owned();
            if origin.starts_with(EXTENSION_ORIGIN) {
                Ok(resp)
            } else {
                let mut r = ErrorResponse::new(Some("forbidden".into()));
                *r.status_mut() = tungstenite::http::StatusCode::FORBIDDEN;
                Err(r)
            }
        })
        .ok();
        let Some(mut reader) = accepted else { return };
        // Whose it is: the token, first.
        let hello = match reader.read() {
            Ok(Message::Text(t)) => serde_json::from_str::<Value>(t.as_str()).ok(),
            _ => None,
        };
        let ext = hello.as_ref().and_then(|h| h["token"].as_str()).and_then(|token| lock(&self.tokens).get(token).cloned());
        let Some(ext) = ext else {
            let _ = reader.close(None);
            let _ = reader.flush();
            return;
        };
        let _ = reader.get_ref().set_read_timeout(None);
        // A second handle on the same socket for writing, so the interceptor
        // can send while this thread is blocked reading.
        let Ok(write_stream) = reader.get_ref().try_clone() else { return };
        let conn =
            Arc::new(Conn { id: self.next.fetch_add(1, Ordering::Relaxed), ws: Mutex::new(WebSocket::from_raw_socket(write_stream, Role::Server, None)) });
        lock(&self.conns).entry(ext.clone()).or_default().push(conn.clone());
        log::debug!("webRequest: {ext} connected for blocking listeners");
        // Probe with a request nobody blocks to learn when the listeners
        // are ready to answer.
        let probe = self.next.fetch_add(1, Ordering::Relaxed);
        lock(&self.probes).insert(probe, ext.clone());
        let details = json!({
            "requestId": format!("kite-probe-{probe}"), "url": format!("http://127.0.0.1:{}/kite-probe", self.port()), "method": "GET",
            "type": "xmlhttprequest", "tabId": PROBE_TAB, "frameId": 0, "parentFrameId": -1, "originUrl": "", "documentUrl": "",
            "timeStamp": crate::util::now_ms(), "thirdParty": false, "frameAncestors": [],
        });
        let _ = lock(&conn.ws).send(Message::Text(json!({"id": probe, "event": "onBeforeRequest", "details": details}).to_string().into()));
        let since = Instant::now();
        loop {
            match reader.read() {
                Ok(Message::Text(t)) => {
                    let Ok(v) = serde_json::from_str::<Value>(t.as_str()) else { continue };
                    if v["call"].is_object() {
                        let back = match self.calls.get() {
                            Some(calls) => calls(&ext, &origin, &v["call"]),
                            None => vec![json!({"again": v["call"]["callId"]}).to_string()],
                        };
                        for message in back {
                            let _ = lock(&conn.ws).send(Message::Text(message.into()));
                        }
                        continue;
                    }
                    let Some(id) = v["id"].as_u64() else { continue };
                    if lock(&self.probes).remove(&id).is_some() {
                        log::debug!("webRequest: {ext} ready after {:?}", since.elapsed());
                        lock(&self.ready).insert(ext.clone());
                        continue;
                    }
                    let mut pending = lock(&self.pending);
                    // Only the extension that was asked may answer.
                    if pending.get(&id).is_some_and(|(e, _)| *e == ext) {
                        let (_, tx) = pending.remove(&id).unwrap();
                        let _ = tx.send((ext.clone(), v["result"].clone()));
                    }
                }
                Ok(Message::Close(_)) | Err(_) => break,
                Ok(_) => {}
            }
        }
        let mut conns = lock(&self.conns);
        if let Some(v) = conns.get_mut(&ext) {
            v.retain(|c| c.id != conn.id);
            if v.is_empty() {
                conns.remove(&ext);
                lock(&self.ready).remove(&ext);
            }
        }
        log::debug!("webRequest: {ext} disconnected");
    }

    /// Ask the given extensions' blocking `event` listeners about a request
    /// and wait up to `timeout` for all of them. Extensions that aren't
    /// connected or don't answer in time are left out.
    pub fn ask(&self, exts: &[String], event: &str, details: &Value, timeout: Duration) -> Vec<Verdict> {
        let (tx, rx) = mpsc::channel();
        let mut ids = vec![];
        let now = Instant::now();
        lock(&self.slow).retain(|_, until| *until > now);
        for ext in exts {
            if lock(&self.slow).contains_key(ext) {
                continue;
            }
            let conns: Vec<Arc<Conn>> = lock(&self.conns).get(ext).cloned().unwrap_or_default();
            for c in conns {
                let id = self.next.fetch_add(1, Ordering::Relaxed);
                lock(&self.pending).insert(id, (ext.clone(), tx.clone()));
                let msg = json!({"id": id, "event": event, "details": details}).to_string();
                let ok = lock(&c.ws).send(Message::Text(msg.into())).is_ok();
                if ok {
                    ids.push((id, ext.clone()));
                } else {
                    lock(&self.pending).remove(&id);
                }
            }
        }
        drop(tx);
        let deadline = Instant::now() + timeout;
        let mut out = Vec::with_capacity(ids.len());
        while out.len() < ids.len() {
            match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(v) => out.push(v),
                Err(_) => {
                    log::debug!("webRequest: {event} timed out for {}", details["url"].as_str().unwrap_or_default());
                    break;
                }
            }
        }
        if out.len() == ids.len() && now.elapsed() > SLOW_ANSWER {
            log::debug!("webRequest: {event} answered after {:?} for {}", now.elapsed(), details["url"].as_str().unwrap_or_default());
        }
        // Forget unanswered questions and back off from those extensions.
        if out.len() < ids.len() {
            let mut pending = lock(&self.pending);
            let mut slow = lock(&self.slow);
            for (id, ext) in &ids {
                if pending.remove(id).is_some() {
                    slow.insert(ext.clone(), Instant::now() + BACKOFF);
                }
            }
        }
        out
    }
}

/// What the interceptor should do with a request, combining the replies of
/// all extensions like Firefox: any cancel wins, then the first redirect,
/// then request header changes.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Decision {
    pub cancel: bool,
    pub redirect: Option<(String, String)>,
    pub request_headers: Option<Vec<(String, String)>>,
}

pub fn combine(replies: &[Verdict]) -> Decision {
    let mut d = Decision::default();
    for (ext, r) in replies {
        if r["cancel"].as_bool() == Some(true) {
            d.cancel = true;
        }
        if d.redirect.is_none() {
            if let Some(u) = r["redirectUrl"].as_str().filter(|u| !u.is_empty()) {
                d.redirect = Some((ext.clone(), u.to_owned()));
            }
        }
        if let Some(h) = r["requestHeaders"].as_array() {
            d.request_headers =
                Some(h.iter().filter_map(|h| Some((h["name"].as_str()?.to_owned(), h["value"].as_str().unwrap_or_default().to_owned()))).collect());
        }
    }
    d
}

/// Frame information for webRequest details. Qt doesn't say which frame a
/// request comes from, but a request whose initiator differs from the top
/// document comes from inside an iframe. Frames are identified by origin
/// (stable ids from a hash), so a frame's `sub_frame` load and its later
/// requests agree, and listeners like uBlock Origin judge them in the
/// iframe's own context (first/third party, `domain=` options).
#[derive(Debug, Clone, PartialEq)]
pub struct FrameContext {
    pub frame_id: i64,
    pub parent_frame_id: i64,
    /// The document the request belongs to (absent for main frames).
    pub document_url: Option<String>,
    pub frame_ancestors: Value,
}

pub fn frame_id_for_origin(origin: &str) -> i64 {
    let h = origin.bytes().fold(0x811c9dc5u32, |h, b| (h ^ b as u32).wrapping_mul(0x01000193));
    // Positive, non-zero (0 is the main frame).
    ((h & 0x3fff_ffff) | 1) as i64
}

fn origin_of(url: &str) -> Option<String> {
    let u = url::Url::parse(url).ok()?;
    let o = u.origin();
    o.is_tuple().then(|| o.ascii_serialization())
}

pub fn frame_context(url: &str, qt_type: &str, first_party: &str, initiator: &str) -> FrameContext {
    let top = origin_of(first_party);
    // The document a request comes from: its initiator, unless that is the
    // top document (or unknown).
    let from_frame = origin_of(initiator).filter(|o| Some(o) != top.as_ref());
    let ancestors = |doc: &Option<String>| {
        let mut a = vec![];
        if let Some(d) = doc {
            a.push(json!({"url": format!("{d}/"), "frameId": frame_id_for_origin(d)}));
        }
        a.push(json!({"url": first_party, "frameId": 0}));
        Value::Array(a)
    };
    match qt_type {
        "mainFrame" => FrameContext { frame_id: 0, parent_frame_id: -1, document_url: None, frame_ancestors: json!([]) },
        "subFrame" => FrameContext {
            frame_id: origin_of(url).map_or(1, |o| frame_id_for_origin(&o)),
            parent_frame_id: from_frame.as_deref().map_or(0, frame_id_for_origin),
            document_url: Some(from_frame.as_ref().map_or_else(|| first_party.to_owned(), |o| format!("{o}/"))),
            frame_ancestors: ancestors(&from_frame),
        },
        _ => match &from_frame {
            Some(o) => FrameContext {
                frame_id: frame_id_for_origin(o),
                parent_frame_id: 0,
                document_url: Some(format!("{o}/")),
                frame_ancestors: json!([{"url": first_party, "frameId": 0}]),
            },
            None => FrameContext { frame_id: 0, parent_frame_id: -1, document_url: Some(first_party.to_owned()), frame_ancestors: json!([]) },
        },
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn frame_context_tells_iframes_apart() {
        let top = "https://news.example/article";
        // Main frame and the top document's own requests.
        assert_eq!(frame_context(top, "mainFrame", top, "").frame_id, 0);
        let own = frame_context("https://cdn.example/a.js", "script", top, "https://news.example");
        assert_eq!((own.frame_id, own.document_url.as_deref()), (0, Some(top)));
        // An ad iframe and a request made from inside it share a frame id.
        let frame = frame_context("https://ads.example/slot.html", "subFrame", top, "https://news.example");
        assert_eq!((frame.parent_frame_id, frame.document_url.as_deref()), (0, Some(top)));
        let inner = frame_context("https://tracker.example/p.gif", "image", top, "https://ads.example");
        assert_eq!(inner.frame_id, frame.frame_id);
        assert_eq!(inner.document_url.as_deref(), Some("https://ads.example/"));
        assert_ne!(inner.frame_id, 0);
        // Nested iframe: its parent is the ad frame.
        let nested = frame_context("https://video.example/player", "subFrame", top, "https://ads.example");
        assert_eq!(nested.parent_frame_id, frame.frame_id);
        assert_eq!(nested.frame_ancestors[1]["frameId"], 0);
        // Opaque initiators (sandboxed frames) count as the top document.
        assert_eq!(frame_context("https://x.example/", "image", top, "null").frame_id, 0);
    }

    use super::*;
    use std::io::{Read, Write};

    #[test]
    fn combine_prefers_cancel_then_first_redirect() {
        let d = combine(&[("a".into(), json!({"redirectUrl": "https://x/"})), ("b".into(), json!({"redirectUrl": "https://y/"})), ("c".into(), Value::Null)]);
        assert!(!d.cancel);
        assert_eq!(d.redirect, Some(("a".into(), "https://x/".into())));
        assert!(combine(&[("a".into(), json!({"cancel": true}))]).cancel);
        assert_eq!(combine(&[]), Decision::default());
    }

    /// An extension page's connection, saying `token` first.
    fn client(port: u16, token: &str) -> WebSocket<TcpStream> {
        use tungstenite::client::IntoClientRequest;
        let s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let mut request = format!("ws://127.0.0.1:{port}/").into_client_request().unwrap();
        request.headers_mut().insert("Origin", "moz-extension://0000".parse().unwrap());
        let mut c = tungstenite::client(request, s).unwrap().0;
        c.send(Message::Text(json!({"token": token}).to_string().into())).unwrap();
        c
    }

    /// The first line of what a connection from `origin` to `path` is answered.
    fn handshake(port: u16, path: &str, origin: &str) -> String {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.write_all(format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n{origin}Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n").as_bytes()).unwrap();
        let mut buf = [0u8; 12];
        s.read_exact(&mut buf).unwrap();
        String::from_utf8_lossy(&buf).into_owned()
    }

    #[test]
    fn asks_connected_extension_and_times_out_otherwise() {
        let hub = Arc::new(BlockingHub::new());
        hub.add_token("tok", "ext@x");
        let port = hub.start().unwrap();

        // A web page's connection is refused, and one that doesn't say where it's
        // from; the token in the address, as it once was, gets nowhere either.
        assert_eq!(handshake(port, "/", "Origin: https://evil.example\r\n"), "HTTP/1.1 403");
        assert_eq!(handshake(port, "/tok", ""), "HTTP/1.1 403");
        assert_eq!(handshake(port, "/", "Origin: moz-extension://0000\r\n"), "HTTP/1.1 101");
        // An extension page with a token that is nobody's: closed, and nothing is asked of it.
        let mut wrong = client(port, "nope");
        assert!(!matches!(wrong.read(), Ok(Message::Text(_))));
        let mut in_address = {
            use tungstenite::client::IntoClientRequest;
            let s = TcpStream::connect(("127.0.0.1", port)).unwrap();
            let mut request = format!("ws://127.0.0.1:{port}/tok").into_client_request().unwrap();
            request.headers_mut().insert("Origin", "moz-extension://0000".parse().unwrap());
            let mut c = tungstenite::client(request, s).unwrap().0;
            c.send(Message::Text("{}".into())).unwrap();
            c
        };
        assert!(!matches!(in_address.read(), Ok(Message::Text(_))));
        assert!(!hub.is_connected("ext@x"));

        // Not connected: nothing asked, no wait.
        let t = Instant::now();
        assert!(hub.ask(&["ext@x".into()], "onBeforeRequest", &json!({}), Duration::from_secs(5)).is_empty());
        assert!(t.elapsed() < Duration::from_secs(1));

        let mut c = client(port, "tok");
        let start = Instant::now();
        while !hub.is_connected("ext@x") && start.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(5));
        }
        // The probe comes first; answering it makes the extension ready.
        let probe: Value = serde_json::from_str(c.read().unwrap().to_text().unwrap()).unwrap();
        assert_eq!(probe["details"]["tabId"], PROBE_TAB);
        assert!(!hub.is_ready("ext@x"));
        c.send(Message::Text(json!({"id": probe["id"], "result": null}).to_string().into())).unwrap();
        let start = Instant::now();
        while !hub.is_ready("ext@x") && start.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(hub.is_ready("ext@x"));
        // The page asks something back before it answers, and is answered while the asker
        // waits: with whose call it is, and from where.
        hub.take_calls(Box::new(|ext, origin, call| vec![json!({"callId": call["callId"], "value": [ext, origin, call["method"]]}).to_string()]));
        let page = std::thread::spawn(move || {
            let m = c.read().unwrap();
            let v: Value = serde_json::from_str(m.to_text().unwrap()).unwrap();
            assert_eq!(v["details"]["url"], "https://ads.example/");
            c.send(Message::Text(json!({"call": {"ctx": "bg", "method": "tabs.get", "args": [1], "callId": 7}}).to_string().into())).unwrap();
            let back: Value = serde_json::from_str(c.read().unwrap().to_text().unwrap()).unwrap();
            assert_eq!(back, json!({"callId": 7, "value": ["ext@x", "moz-extension://0000", "tabs.get"]}));
            c.send(Message::Text(json!({"id": v["id"], "result": {"cancel": true}}).to_string().into())).unwrap();
            c
        });
        let r = hub.ask(&["ext@x".into()], "onBeforeRequest", &json!({"url": "https://ads.example/"}), Duration::from_secs(5));
        assert_eq!(r, vec![("ext@x".to_owned(), json!({"cancel": true}))]);
        let _c = page.join().unwrap();

        // Connected but silent: times out.
        let t = Instant::now();
        assert!(hub.ask(&["ext@x".into()], "onBeforeRequest", &json!({}), Duration::from_millis(50)).is_empty());
        assert!(t.elapsed() >= Duration::from_millis(50));
        // ...and is skipped right after.
        let t = Instant::now();
        assert!(hub.ask(&["ext@x".into()], "onBeforeRequest", &json!({}), Duration::from_millis(50)).is_empty());
        assert!(t.elapsed() < Duration::from_millis(20));
    }
}
