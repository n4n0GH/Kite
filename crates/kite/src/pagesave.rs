//! Saving a page kweb shows, as "Save Page As" does with QtWebEngine's: the page as it is
//! now, with its pictures, style sheets, scripts and fonts in a folder beside it
//! ("complete"), or in one MHTML file. ("HTML only" is the page's file as the site sent
//! it, a download of kweb's: KwebPage.qml.)
//!
//! The page itself (its DOM, serialized, with each resource's address put in place by a
//! mark: `\u{1}KITERES<n>\u{1}`) and the list of addresses come from a script of Kite's
//! in the page's isolated world (KwebPage.qml `savePage`). The resources are fetched here,
//! through Kite's own network settings (its proxy), with the page as the referrer and
//! kweb's user agent, but without the site's cookies: one only a logged-in user may fetch
//! keeps its web address in the saved page. A style sheet's own resources (`url(…)`,
//! `@import`) are saved too.
//!
//! Each save is a job that KwebPageSave.qml asks about (`state`) until it is done.

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// The most one resource may come to, and all of them.
const MAX_RESOURCE: u64 = 50 * 1024 * 1024;
const MAX_TOTAL: u64 = 500 * 1024 * 1024;
/// Fetched at once.
const WORKERS: usize = 6;

#[derive(Default)]
struct Job {
    done: AtomicBool,
    cancelled: AtomicBool,
    ok: AtomicBool,
    received: AtomicU64,
    /// Resources fetched and to fetch.
    fetched: AtomicU64,
    total: AtomicU64,
    error: Mutex<String>,
}

static JOBS: std::sync::LazyLock<Mutex<HashMap<u64, Arc<Job>>>> = std::sync::LazyLock::new(Default::default);

fn jobs() -> std::sync::MutexGuard<'static, HashMap<u64, Arc<Job>>> {
    JOBS.lock().unwrap_or_else(|e| e.into_inner())
}

/// What the page's script gave (KwebPage.qml `savePage`).
#[derive(serde::Deserialize)]
struct Page {
    html: String,
    url: String,
    resources: Vec<String>,
}

/// Starts saving: `format` 0 complete (the page and a `<name>_files` folder), 2 MHTML.
/// Returns the job's number (0 when the page's data couldn't be read).
pub(crate) fn start(page_json: &str, path: &str, format: i32, user_agent: String) -> u64 {
    let Ok(page) = serde_json::from_str::<Page>(page_json) else {
        return 0;
    };
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let job = Arc::new(Job::default());
    jobs().insert(id, job.clone());
    let path = PathBuf::from(path);
    let _ = std::thread::Builder::new().name("PageSave".into()).spawn(move || {
        // (Over however it ends: what waits for it has nothing else to go by.)
        struct Over<'a>(&'a Job);
        impl Drop for Over<'_> {
            fn drop(&mut self) {
                if std::thread::panicking() {
                    *self.0.error.lock().unwrap_or_else(|e| e.into_inner()) = "Kite made a mistake while saving it".into();
                }
                self.0.done.store(true, Ordering::Release);
            }
        }
        let _over = Over(&job);
        match save(&job, &page, &path, format, &user_agent) {
            Ok(()) => job.ok.store(true, Ordering::Release),
            Err(error) => *job.error.lock().unwrap_or_else(|e| e.into_inner()) = error,
        }
    });
    id
}

/// A job's state, as JSON: `{done, ok, received, fetched, total, error}`.
pub(crate) fn state(id: u64) -> String {
    let Some(job) = jobs().get(&id).cloned() else {
        return r#"{"done":true,"ok":false,"error":"no such save"}"#.into();
    };
    let done = job.done.load(Ordering::Acquire);
    let out = serde_json::json!({
        "done": done,
        "ok": job.ok.load(Ordering::Acquire),
        "received": job.received.load(Ordering::Relaxed),
        "fetched": job.fetched.load(Ordering::Relaxed),
        "total": job.total.load(Ordering::Relaxed),
        "error": job.error.lock().unwrap_or_else(|e| e.into_inner()).clone(),
    })
    .to_string();
    if done {
        jobs().remove(&id);
    }
    out
}

pub(crate) fn cancel(id: u64) {
    if let Some(job) = jobs().get(&id) {
        job.cancelled.store(true, Ordering::Release);
    }
}

/// A resource fetched: its bytes and type.
struct Fetched {
    body: Vec<u8>,
    mime: String,
}

/// What `url` is told of the page it is fetched for, as browsers do where the page says
/// nothing else ("strict-origin-when-cross-origin"): its own site the address, another only
/// which site it is, and an unencrypted one nothing of an encrypted page.
fn referrer_for(page: &str, url: &str) -> Option<String> {
    let (mut page, url) = (url::Url::parse(page).ok()?, url::Url::parse(url).ok()?);
    if !matches!(page.scheme(), "http" | "https") || (page.scheme() == "https" && url.scheme() != "https") {
        return None;
    }
    if page.origin() != url.origin() {
        return Some(format!("{}/", page.origin().ascii_serialization()));
    }
    page.set_fragment(None);
    let _ = page.set_username("");
    let _ = page.set_password(None);
    Some(page.into())
}

fn fetch(url: &str, referrer: &str, user_agent: &str, job: &Job) -> Option<Fetched> {
    if job.cancelled.load(Ordering::Acquire) || job.received.load(Ordering::Relaxed) > MAX_TOTAL {
        return None;
    }
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return None;
    }
    // (Redirects are followed here: a child's profile is kept from the same sites as in
    // pages, wherever an address leads. Kite's own requests don't pass where pages' are held to it.)
    let agent: ureq::Agent = kite_core::net::config_for(url).max_redirects(0).build().into();
    let mut url = url.to_owned();
    let mut hops = 0;
    let response = loop {
        if crate::ffi::blocked_for_child(&url).is_some() {
            return None;
        }
        let mut request = agent.get(&url).header("User-Agent", user_agent);
        if let Some(referrer) = referrer_for(referrer, &url) {
            request = request.header("Referer", referrer);
        }
        let response = request.call().ok()?;
        let location = response.headers().get("location").and_then(|l| l.to_str().ok());
        let Some((to, _)) = crate::extensions::fetch_sent_on(&url, response.status().as_u16(), location) else { break response };
        hops += 1;
        if hops > 10 {
            return None;
        }
        url = to;
    };
    let mime = response
        .headers()
        .get("content-type")
        .and_then(|value| value.to_str().ok())
        .map(|value| value.split(';').next().unwrap_or("").trim().to_ascii_lowercase())
        .unwrap_or_default();
    let mut body = Vec::new();
    response.into_body().into_reader().take(MAX_RESOURCE + 1).read_to_end(&mut body).ok()?;
    job.received.fetch_add(body.len() as u64, Ordering::Relaxed);
    // (Too large a one stays on the web, rather than being saved cut off.)
    if body.len() as u64 > MAX_RESOURCE {
        return None;
    }
    Some(Fetched { body, mime })
}

/// One resource's bytes, as a page's resources are fetched for saving: for Copy Image in
/// kweb (`Browser::copy_image`). None when it can't be had.
pub fn fetch_bytes(url: &str, referrer: &str, user_agent: &str) -> Option<Vec<u8>> {
    let job = Job::default();
    fetch(url, referrer, user_agent, &job).map(|fetched| fetched.body)
}

/// A picture's bytes and type, for the preview of an address in kweb's developer tools
/// (`Browser::preview_image`): fetched as `fetch_bytes` is. The type is the one the
/// server gave if it is a picture's, else what the bytes look like; None when they are
/// no picture (or more than `limit` bytes).
pub fn fetch_picture(url: &str, referrer: &str, user_agent: &str, limit: usize) -> Option<(Vec<u8>, String)> {
    let job = Job::default();
    let fetched = fetch(url, referrer, user_agent, &job)?;
    if fetched.body.len() > limit {
        return None;
    }
    let mime = if fetched.mime.starts_with("image/") { fetched.mime } else { sniff_picture(&fetched.body)?.to_string() };
    Some((fetched.body, mime))
}

/// What kind of picture these bytes are, by their first bytes; None if none Kite knows.
pub fn sniff_picture(bytes: &[u8]) -> Option<&'static str> {
    let starts = |magic: &[u8]| bytes.starts_with(magic);
    if starts(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if starts(b"\xff\xd8\xff") {
        Some("image/jpeg")
    } else if starts(b"GIF87a") || starts(b"GIF89a") {
        Some("image/gif")
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else if bytes.len() >= 12 && &bytes[4..8] == b"ftyp" && (&bytes[8..12] == b"avif" || &bytes[8..12] == b"avis") {
        Some("image/avif")
    } else if starts(b"BM") {
        Some("image/bmp")
    } else if starts(b"\x00\x00\x01\x00") {
        Some("image/x-icon")
    } else {
        let head = String::from_utf8_lossy(&bytes[..bytes.len().min(1024)]).to_ascii_lowercase();
        head.contains("<svg").then_some("image/svg+xml")
    }
}

/// Fetches all of `urls` on a few threads; the results in the same order.
fn fetch_all(urls: &[String], referrer: &str, user_agent: &str, job: &Job) -> Vec<Option<Fetched>> {
    let next = AtomicU64::new(0);
    let results: Vec<Mutex<Option<Fetched>>> = urls.iter().map(|_| Mutex::new(None)).collect();
    std::thread::scope(|scope| {
        for _ in 0..WORKERS.min(urls.len().max(1)) {
            scope.spawn(|| loop {
                let at = next.fetch_add(1, Ordering::Relaxed) as usize;
                let Some(url) = urls.get(at) else { break };
                let got = fetch(url, referrer, user_agent, job);
                job.fetched.fetch_add(1, Ordering::Relaxed);
                *results[at].lock().unwrap_or_else(|e| e.into_inner()) = got;
            });
        }
    });
    results.into_iter().map(|cell| cell.into_inner().unwrap_or_else(|e| e.into_inner())).collect()
}

/// The addresses a style sheet refers to (`url(…)`, `@import "…"`), resolved against its
/// own, with where each is in the text.
fn css_references(css: &str, base: &str) -> Vec<(std::ops::Range<usize>, String)> {
    let Ok(base) = url::Url::parse(base) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let bytes = css.as_bytes();
    let mut at = 0;
    while let Some(found) = css[at..].find("url(") {
        let start = at + found + 4;
        let from = start + (css[start..].len() - css[start..].trim_start().len());
        // (In quotes it ends with them, whatever brackets it has.)
        let quote = css[from..].chars().next().filter(|c| matches!(c, '"' | '\''));
        let (from, end) = match quote {
            Some(quote) => (from + 1, css[from + 1..].find(quote).map(|e| from + 1 + e)),
            None => (from, css[from..].find(')').map(|e| from + e)),
        };
        let Some(end) = end else { break };
        let inner = css[from..end].trim_end();
        if !inner.starts_with("data:") && !inner.is_empty() && !inner.starts_with('#') {
            if let Ok(resolved) = base.join(inner) {
                out.push((from..from + inner.len(), resolved.to_string()));
            }
        }
        at = end;
    }
    // @import "x.css" (without url()).
    let mut at = 0;
    while let Some(found) = css[at..].find("@import") {
        let mut i = at + found + 7;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i < bytes.len() && (bytes[i] == b'"' || bytes[i] == b'\'') {
            let quote = bytes[i];
            if let Some(end) = css[i + 1..].find(quote as char).map(|e| i + 1 + e) {
                if let Ok(resolved) = base.join(&css[i + 1..end]) {
                    out.push((i + 1..end, resolved.to_string()));
                }
            }
        }
        at = i.max(at + found + 7);
    }
    out.sort_by_key(|(range, _)| range.start);
    out
}

/// A file name for a resource in the `_files` folder: its address's last part, tidied,
/// unique among `taken`.
fn file_name(url: &str, mime: &str, taken: &mut std::collections::HashSet<String>) -> String {
    let last = url::Url::parse(url).ok().and_then(|u| u.path_segments().and_then(|mut s| s.next_back().map(str::to_owned))).unwrap_or_default();
    let decoded = percent_encoding::percent_decode_str(&last).decode_utf8_lossy().into_owned();
    let mut name: String = decoded.chars().map(|c| if c.is_alphanumeric() || matches!(c, '.' | '-' | '_') { c } else { '_' }).take(80).collect();
    if name.trim_matches(['.', '_']).is_empty() {
        name = "file".into();
    }
    if !name.contains('.') {
        let ext = match mime {
            "text/css" => "css",
            "text/javascript" | "application/javascript" | "application/x-javascript" => "js",
            "image/png" => "png",
            "image/jpeg" => "jpg",
            "image/gif" => "gif",
            "image/webp" => "webp",
            "image/avif" => "avif",
            "image/svg+xml" => "svg",
            "image/x-icon" | "image/vnd.microsoft.icon" => "ico",
            "font/woff2" => "woff2",
            "font/woff" => "woff",
            _ => "",
        };
        if !ext.is_empty() {
            name = format!("{name}.{ext}");
        }
    }
    let mut candidate = name.clone();
    let mut n = 1;
    while !taken.insert(candidate.to_lowercase()) {
        n += 1;
        candidate = match name.rsplit_once('.') {
            Some((stem, ext)) => format!("{stem}({n}).{ext}"),
            None => format!("{name}({n})"),
        };
    }
    candidate
}

/// The mark the page's script put where resource `n`'s address was.
fn mark(n: usize) -> String {
    format!("\u{1}KITERES{n}\u{1}")
}

/// Puts back each resource's mark: with `place(n)`.
fn replace_marks(html: &str, count: usize, place: impl Fn(usize) -> String) -> String {
    let mut out = html.to_owned();
    for n in (0..count).rev() {
        out = out.replace(&mark(n), &place(n));
    }
    out
}

fn save(job: &Job, page: &Page, path: &Path, format: i32, user_agent: &str) -> Result<(), String> {
    // The page's resources, then a style sheet's own (one level deeper, for @import's).
    let mut urls = page.resources.clone();
    job.total.store(urls.len() as u64, Ordering::Relaxed);
    let mut fetched = fetch_all(&urls, &page.url, user_agent, job);
    let mut css_refs: HashMap<usize, Vec<(std::ops::Range<usize>, usize)>> = HashMap::new();
    for _depth in 0..2 {
        let mut more = Vec::new();
        for (at, got) in fetched.iter().enumerate() {
            let Some(got) = got else { continue };
            if got.mime != "text/css" || css_refs.contains_key(&at) {
                continue;
            }
            let text = String::from_utf8_lossy(&got.body);
            let mut refs = Vec::new();
            for (range, url) in css_references(&text, &urls[at]) {
                let index = match urls.iter().position(|u| *u == url) {
                    Some(index) => index,
                    None => {
                        urls.push(url.clone());
                        more.push(url);
                        urls.len() - 1
                    }
                };
                refs.push((range, index));
            }
            css_refs.insert(at, refs);
        }
        if more.is_empty() {
            break;
        }
        job.total.fetch_add(more.len() as u64, Ordering::Relaxed);
        fetched.extend(fetch_all(&more, &page.url, user_agent, job));
    }
    if job.cancelled.load(Ordering::Acquire) {
        return Err("cancelled".into());
    }
    match format {
        2 => write_mhtml(page, &urls, &fetched, path),
        _ => write_complete(page, &urls, &fetched, &css_refs, path),
    }
}

/// The page, and its resources in `<name>_files` beside it, its marks made into
/// addresses of those files (the web address for one that couldn't be fetched).
fn write_complete(
    page: &Page,
    urls: &[String],
    fetched: &[Option<Fetched>],
    css_refs: &HashMap<usize, Vec<(std::ops::Range<usize>, usize)>>,
    path: &Path,
) -> Result<(), String> {
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("page").to_owned();
    let folder_name = format!("{stem}_files");
    let folder = path.with_file_name(&folder_name);
    let mut taken = std::collections::HashSet::new();
    let names: Vec<Option<String>> = urls.iter().zip(fetched).map(|(url, got)| got.as_ref().map(|got| file_name(url, &got.mime, &mut taken))).collect();
    if names.iter().any(Option::is_some) {
        std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    }
    let encode = |name: &str| {
        percent_encoding::utf8_percent_encode(name, percent_encoding::NON_ALPHANUMERIC).to_string().replace("%2E", ".").replace("%2D", "-").replace("%5F", "_")
    };
    for (at, got) in fetched.iter().enumerate() {
        let (Some(got), Some(name)) = (got, &names[at]) else { continue };
        let body = match css_refs.get(&at) {
            // A style sheet: its own resources are its neighbours in the folder.
            Some(refs) if !refs.is_empty() => {
                let text = String::from_utf8_lossy(&got.body).into_owned();
                let mut out = String::with_capacity(text.len());
                let mut last = 0;
                for (range, index) in refs {
                    out.push_str(&text[last..range.start]);
                    match &names[*index] {
                        Some(name) => out.push_str(&encode(name)),
                        None => out.push_str(&urls[*index]),
                    }
                    last = range.end;
                }
                out.push_str(&text[last..]);
                out.into_bytes()
            }
            _ => got.body.clone(),
        };
        std::fs::write(folder.join(name), body).map_err(|e| e.to_string())?;
    }
    let html = replace_marks(&page.html, page.resources.len(), |n| match &names[n] {
        Some(name) => format!("{}/{}", encode(&folder_name), encode(name)),
        None => html_attr(&urls[n]),
    });
    std::fs::write(path, html).map_err(|e| e.to_string())
}

/// An address as it goes into an attribute's value (`&` and quotes escaped).
fn html_attr(url: &str) -> String {
    url.replace('&', "&amp;").replace('"', "&quot;")
}

/// The page and its resources in one MHTML file (RFC 2557): each by its web address.
fn write_mhtml(page: &Page, urls: &[String], fetched: &[Option<Fetched>], path: &Path) -> Result<(), String> {
    use base64::Engine as _;
    let boundary =
        format!("----MultipartBoundary--{:x}----", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
    let html = replace_marks(&page.html, page.resources.len(), |n| html_attr(&urls[n]));
    let mut out = String::new();
    out += "From: <Saved by Kite>\r\n";
    out += &format!("Snapshot-Content-Location: {}\r\n", page.url);
    out += "MIME-Version: 1.0\r\n";
    out += &format!("Content-Type: multipart/related;\r\n\ttype=\"text/html\";\r\n\tboundary=\"{boundary}\"\r\n\r\n");
    let b64 = |bytes: &[u8]| {
        let text = base64::engine::general_purpose::STANDARD.encode(bytes);
        text.as_bytes().chunks(76).map(|c| String::from_utf8_lossy(c).into_owned()).collect::<Vec<_>>().join("\r\n")
    };
    out += &format!(
        "--{boundary}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Transfer-Encoding: base64\r\nContent-Location: {}\r\n\r\n{}\r\n\r\n",
        page.url,
        b64(html.as_bytes())
    );
    for (url, got) in urls.iter().zip(fetched) {
        let Some(got) = got else { continue };
        let mime = if got.mime.is_empty() { "application/octet-stream" } else { &got.mime };
        out +=
            &format!("--{boundary}\r\nContent-Type: {mime}\r\nContent-Transfer-Encoding: base64\r\nContent-Location: {url}\r\n\r\n{}\r\n\r\n", b64(&got.body));
    }
    out += &format!("--{boundary}--\r\n");
    std::fs::write(path, out).map_err(|e| e.to_string())
}

/// A `data:` address's content: base64 or percent-encoded.
pub(crate) fn data_url_bytes(url: &str) -> Option<Vec<u8>> {
    use base64::Engine as _;
    let rest = url.get(..5).filter(|p| p.eq_ignore_ascii_case("data:")).map(|_| &url[5..])?;
    let (meta, data) = rest.split_once(',')?;
    if meta.split(';').any(|part| part.trim().eq_ignore_ascii_case("base64")) {
        let clean: String = percent_encoding::percent_decode_str(data).decode_utf8_lossy().chars().filter(|c| !c.is_whitespace()).collect();
        base64::engine::general_purpose::STANDARD
            .decode(clean.trim_end_matches('=').to_owned() + &"=".repeat((4 - clean.trim_end_matches('=').len() % 4) % 4))
            .ok()
    } else {
        Some(percent_encoding::percent_decode_str(data).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn style_sheet_references() {
        let css = r#"a{background:url("img/a.png")} b{background:url( 'b.gif' )} c{x:url(data:image/png;base64,AA)} @import "more.css"; d{y:url(#frag)}"#;
        let refs = css_references(css, "https://example.org/css/site.css");
        let found: Vec<(&str, &str)> = refs.iter().map(|(r, u)| (&css[r.clone()], u.as_str())).collect();
        assert_eq!(
            found,
            [("img/a.png", "https://example.org/css/img/a.png"), ("b.gif", "https://example.org/css/b.gif"), ("more.css", "https://example.org/css/more.css"),]
        );
    }

    #[test]
    fn an_address_in_quotes_ends_with_them() {
        let css = "a{b:url(\"Foto (groß).jpg\")} c{d:url('ü)')} e{f:url( ä )} g{h:url(\"open";
        let found: Vec<&str> = css_references(css, "https://example.org/").iter().map(|(r, _)| &css[r.clone()]).collect();
        assert_eq!(found, ["Foto (groß).jpg", "ü)", "ä"]);
    }

    #[test]
    fn file_names_are_tidy_and_unique() {
        let mut taken = Default::default();
        assert_eq!(file_name("https://x.org/a/pic.png?v=2", "image/png", &mut taken), "pic.png");
        assert_eq!(file_name("https://y.org/pic.png", "image/png", &mut taken), "pic(2).png");
        assert_eq!(file_name("https://x.org/", "text/css", &mut taken), "file.css");
        assert_eq!(file_name("https://x.org/../../etc/passwd", "", &mut taken), "passwd");
        assert_eq!(file_name("https://x.org/a%2F..%2Fb.js", "text/javascript", &mut taken), "a_.._b.js");
    }

    #[test]
    fn data_addresses() {
        assert_eq!(data_url_bytes("data:image/png;base64,aGk=").as_deref(), Some(&b"hi"[..]));
        assert_eq!(data_url_bytes("data:image/png;base64,aGk").as_deref(), Some(&b"hi"[..]));
        assert_eq!(data_url_bytes("data:text/plain,a%20b").as_deref(), Some(&b"a b"[..]));
        assert_eq!(data_url_bytes("https://x.org/"), None);
    }

    #[test]
    fn marks_become_places() {
        let html = format!("<img src=\"{}\"><link href=\"{}\">", mark(0), mark(1));
        let out = replace_marks(&html, 2, |n| format!("f/{n}"));
        assert_eq!(out, "<img src=\"f/0\"><link href=\"f/1\">");
    }
}
