//! SVG pictures' `<foreignObject>`s, laid out and painted as pages of their own.
//!
//! Servo's image cache draws SVG pictures with resvg, which has no HTML; for each
//! `<foreignObject>` it makes an XHTML document of the object's content (rebuilt without
//! anything that runs or loads: servo-net's `svg_foreign`) and asks the painter set here
//! (`pixels::foreign`). The painter shows the document in two views of the engine's own,
//! at the object's size: one on black, one on white. What differs between the two is how
//! transparent each pixel is, and the one on black is the colour premultiplied by it.
//!
//! The documents are served at `kweb-svgobject://<token>/…`, the token a new random one
//! each run, with a policy that runs no script and loads nothing but `data:`; the views
//! load nothing else either (`Delegate::load_web_resource`), take no focus and run none
//! of the browser's user scripts. As browsers draw a picture's `<foreignObject>`.

use std::collections::HashMap;
use std::hash::BuildHasher;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::{Cmd, Event, Load, SchemeAnswer, SchemeRequest};

pub(crate) const SCHEME: &str = "kweb-svgobject";

/// How long a picture's object may take to be painted.
const AT_MOST: Duration = Duration::from_secs(3);

/// How long the views go on painting once loaded (late pictures and fonts in them).
const SETTLE: Duration = Duration::from_millis(60);

/// The most objects painted at once (a picture in an object's content that has objects
/// of its own waits for a turn: not without end).
const MOST_AT_ONCE: usize = 3;

fn token() -> &'static str {
    static TOKEN: OnceLock<String> = OnceLock::new();
    TOKEN.get_or_init(|| {
        let a = std::collections::hash_map::RandomState::new().hash_one(std::process::id());
        let b = std::collections::hash_map::RandomState::new().hash_one(Instant::now());
        format!("{a:016x}{b:016x}")
    })
}

fn documents() -> &'static Mutex<HashMap<String, Vec<u8>>> {
    static DOCUMENTS: OnceLock<Mutex<HashMap<String, Vec<u8>>>> = OnceLock::new();
    DOCUMENTS.get_or_init(Default::default)
}

/// Whether `address` is one of this scheme's.
pub(crate) fn is_ours(address: &str) -> bool {
    address.starts_with(SCHEME) && address[SCHEME.len()..].starts_with(':')
}

/// Answers for the scheme: a document being painted, to a view going to it.
pub(crate) fn answer(request: &SchemeRequest) -> Option<SchemeAnswer> {
    let path = request.url.strip_prefix(&format!("{SCHEME}://{}/", token()))?;
    if request.destination != "document" {
        return None;
    }
    let body = documents().lock().unwrap_or_else(|e| e.into_inner()).get(path)?.clone();
    Some(SchemeAnswer {
        mime: "application/xhtml+xml".into(),
        body,
        headers: vec![(
            "content-security-policy".into(),
            "default-src data:; style-src data: 'unsafe-inline'; script-src 'none'; object-src 'none'; frame-src 'none'".into(),
        )],
    })
}

/// The painter the image cache calls (on its threads).
pub(crate) fn painter(tx: Sender<Cmd>) -> pixels::foreign::Painter {
    let tx = Mutex::new(tx);
    Arc::new(move |xhtml, width, height, scale| {
        let tx = tx.lock().unwrap_or_else(|e| e.into_inner()).clone();
        paint(&tx, xhtml, width, height, scale)
    })
}

/// What is being painted, and what was: the same document is often asked for again and
/// again (a polyfill that draws the page anew on each change, whether it changed or not).
#[derive(Default)]
struct Paintings {
    /// The keys being painted now.
    under_way: Vec<u64>,
    /// The last few painted: when, key, size, pixels.
    done: Vec<(Instant, u64, u32, u32, Arc<Vec<u8>>)>,
}

/// How many paintings are kept, of what size in all, and for how long.
const KEPT: usize = 8;
const KEPT_BYTES: usize = 64 * 1024 * 1024;
const KEPT_FOR: Duration = Duration::from_secs(60);

impl Paintings {
    fn keep(&mut self, key: u64, width: u32, height: u32, pixels: Vec<u8>) {
        self.done.push((Instant::now(), key, width, height, Arc::new(pixels)));
        self.tidy();
    }

    fn tidy(&mut self) {
        self.done.retain(|(when, ..)| when.elapsed() < KEPT_FOR);
        while self.done.len() > KEPT || self.done.iter().map(|(.., pixels)| pixels.len()).sum::<usize>() > KEPT_BYTES {
            self.done.remove(0);
        }
    }
}

/// Drops what is kept: some of it may be a private page's.
pub(crate) fn forget() {
    paintings().0.lock().unwrap_or_else(|e| e.into_inner()).done.clear();
}

fn paintings() -> &'static (Mutex<Paintings>, Condvar) {
    static PAINTINGS: OnceLock<(Mutex<Paintings>, Condvar)> = OnceLock::new();
    PAINTINGS.get_or_init(Default::default)
}

/// The painting of `key` if it is kept, as a new copy.
fn kept(paintings: &Paintings, key: u64) -> Option<pixels::foreign::Painted> {
    paintings.done.iter().find(|(_, done, ..)| *done == key).map(|(_, _, width, height, pixels)| pixels::foreign::Painted {
        width: *width,
        height: *height,
        pixels: pixels.to_vec(),
    })
}

/// A painting under way, taken off the list when it ends (however it ends).
struct UnderWay(u64);

impl Drop for UnderWay {
    fn drop(&mut self) {
        let (lock, changed) = paintings();
        lock.lock().unwrap_or_else(|e| e.into_inner()).under_way.retain(|key| *key != self.0);
        changed.notify_all();
    }
}

fn paint(tx: &Sender<Cmd>, xhtml: &str, width: f32, height: f32, scale: f32) -> Option<pixels::foreign::Painted> {
    let started = Instant::now();
    let key = {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        std::hash::Hash::hash(&(xhtml, width.to_bits(), height.to_bits(), scale.to_bits()), &mut hasher);
        std::hash::Hasher::finish(&hasher)
    };
    // The same document painted already, or being painted: that one. Otherwise a turn
    // among those painted at once.
    let _under_way = {
        let (lock, changed) = paintings();
        let mut paintings = lock.lock().unwrap_or_else(|e| e.into_inner());
        paintings.tidy();
        let give_up = started + AT_MOST;
        loop {
            if let Some(painted) = kept(&paintings, key) {
                return Some(painted);
            }
            if !paintings.under_way.contains(&key) && paintings.under_way.len() < MOST_AT_ONCE {
                break;
            }
            let now = Instant::now();
            if now >= give_up {
                log::debug!("kweb: a <foreignObject> not painted: no turn in time");
                return None;
            }
            paintings = changed.wait_timeout(paintings, give_up - now).unwrap_or_else(|e| e.into_inner()).0;
        }
        paintings.under_way.push(key);
        UnderWay(key)
    };
    // (Test hook: KWEB_FOREIGN_DUMP=<folder> keeps each document painted there.)
    if let Some(folder) = std::env::var_os("KWEB_FOREIGN_DUMP") {
        let _ = std::fs::write(std::path::Path::new(&folder).join(format!("{}.xhtml", crate::next_id())), xhtml);
    }
    let device = |css: f32| (css * scale).ceil().clamp(1., 4096.) as u32;
    let (device_width, device_height) = (device(width), device(height));
    let id = crate::next_id();
    let paths: Vec<String> = ["black", "white"].iter().map(|background| format!("{id}-{background}.xhtml")).collect();
    {
        let mut documents = documents().lock().unwrap_or_else(|e| e.into_inner());
        for (path, background) in paths.iter().zip(["#000", "#fff"]) {
            documents.insert(path.clone(), xhtml.replace("{{background}}", background).into_bytes());
        }
    }
    let views: Vec<crate::View> =
        paths.iter().map(|path| crate::open_foreign_view(tx, device_width, device_height, scale, &format!("{SCHEME}://{}/{path}", token()))).collect();
    let deadline = Instant::now() + AT_MOST;
    let frames: Vec<Option<crate::Frame>> = views.iter().map(|view| painted(view, deadline)).collect();
    drop(views);
    {
        let mut documents = documents().lock().unwrap_or_else(|e| e.into_inner());
        for path in &paths {
            documents.remove(path);
        }
    }
    let [Some(black), Some(white)] = <[Option<crate::Frame>; 2]>::try_from(frames).ok()? else {
        log::debug!("kweb: a <foreignObject> was not painted in time ({:?})", started.elapsed());
        return None;
    };
    log::debug!("kweb: a <foreignObject> of {width}×{height} painted in {:?}", started.elapsed());
    if (black.width, black.height) != (white.width, white.height)
        || black.pixels.len() != white.pixels.len()
        || black.pixels.len() != black.width as usize * black.height as usize * 4
    {
        return None;
    }
    let mut pixels = black.pixels;
    for (on_black, on_white) in pixels.chunks_exact_mut(4).zip(white.pixels.chunks_exact(4)) {
        let difference = (0..3).map(|c| on_white[c].saturating_sub(on_black[c])).max().unwrap_or(0);
        let alpha = 255 - difference;
        for c in 0..3 {
            on_black[c] = on_black[c].min(alpha);
        }
        on_black[3] = alpha;
    }
    {
        let mut paintings = paintings().0.lock().unwrap_or_else(|e| e.into_inner());
        paintings.keep(key, black.width, black.height, pixels.clone());
    }
    Some(pixels::foreign::Painted { width: black.width, height: black.height, pixels })
}

/// The view's picture once its document has loaded and it has painted (and gone on a
/// moment, for what comes late), or `None` past `deadline`.
/// (A moment after the first picture: a page that never stops painting, its caret
/// blinking or something moving, has no quiet moment to wait for.)
fn painted(view: &crate::View, deadline: Instant) -> Option<crate::Frame> {
    let mut loaded = false;
    let mut first_frame: Option<Instant> = None;
    loop {
        for event in view.take_events() {
            match event {
                Event::Load(Load::Finished) => loaded = true,
                Event::Frame if loaded && first_frame.is_none() => first_frame = Some(Instant::now()),
                Event::Crashed(_) => return None,
                _ => {}
            }
        }
        let now = Instant::now();
        if first_frame.is_some_and(|at| now.duration_since(at) >= SETTLE) {
            return view.take_frame();
        }
        if now >= deadline {
            return first_frame.and_then(|_| view.take_frame());
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request<'a>(url: &'a str, destination: &'a str) -> SchemeRequest<'a> {
        SchemeRequest { url, method: "GET", initiator: "null", destination, private: false }
    }

    #[test]
    fn only_this_scheme_is_ours() {
        assert!(is_ours("kweb-svgobject://abc/1-black.xhtml"));
        assert!(is_ours("kweb-svgobject:x"));
        assert!(!is_ours("kweb-svgobjects://abc/"), "a longer scheme name");
        assert!(!is_ours("https://kweb-svgobject/"));
        assert!(!is_ours(""));
    }

    #[test]
    fn a_document_is_given_only_to_a_view_going_to_it_and_runs_nothing() {
        let path = "test-only-1-black.xhtml";
        documents().lock().unwrap().insert(path.into(), b"<html xmlns=\"http://www.w3.org/1999/xhtml\"/>".to_vec());
        let url = format!("{SCHEME}://{}/{path}", token());

        let answer = answer(&request(&url, "document")).expect("the document");
        assert_eq!(answer.mime, "application/xhtml+xml");
        assert_eq!(answer.body, b"<html xmlns=\"http://www.w3.org/1999/xhtml\"/>");
        let policy = answer.headers.iter().find(|(name, _)| name == "content-security-policy").map(|(_, v)| v.as_str()).unwrap_or("");
        for rule in ["default-src data:", "script-src 'none'", "object-src 'none'", "frame-src 'none'"] {
            assert!(policy.contains(rule), "{rule} in {policy:?}");
        }

        // Not to a page's script or picture asking for it, which would read it.
        for destination in ["script", "image", "", "iframe"] {
            assert!(answer_is_none(&url, destination), "for {destination:?}");
        }
        // Not without this run's token, nor under another one.
        assert!(answer_is_none(&format!("{SCHEME}://{path}"), "document"));
        assert!(answer_is_none(&format!("{SCHEME}://0000000000000000/{path}"), "document"));
        assert!(answer_is_none(&format!("{SCHEME}://{}x/{path}", token()), "document"));
        // Not one that isn't being painted.
        assert!(answer_is_none(&format!("{SCHEME}://{}/other.xhtml", token()), "document"));

        documents().lock().unwrap().remove(path);
        assert!(answer_is_none(&url, "document"), "gone once painted");
    }

    fn answer_is_none(url: &str, destination: &str) -> bool {
        answer(&request(url, destination)).is_none()
    }

    #[test]
    fn the_token_is_long_and_the_same_for_the_run() {
        assert_eq!(token().len(), 32);
        assert!(token().chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(token(), token());
    }
}
