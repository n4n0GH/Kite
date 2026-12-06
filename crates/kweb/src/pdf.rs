//! PDF documents, shown with Mozilla's pdf.js viewer, as Firefox shows them.
//!
//! A response that is a PDF becomes a document of the user agent's (Servo's
//! `ServoParser::load_pdf_document`, kweb's patch): pdf.js's viewer page, in the PDF's own
//! origin, which then loads the PDF from the document's own address. The viewer's files are
//! embedded (build.rs, from third_party/pdfjs) and served at `kweb-pdfjs://<token>/…`, the
//! token a new random one each run, so that a page cannot load them, or find out that it is
//! in kweb, without being shown one.

use std::hash::BuildHasher;
use std::io::Read;
use std::sync::OnceLock;

mod embedded {
    include!(concat!(env!("OUT_DIR"), "/pdfjs.rs"));
}

pub(crate) const SCHEME: &str = "kweb-pdfjs";

/// Whether kweb was built with pdf.js.
pub fn available() -> bool {
    !embedded::FILES.is_empty()
}

/// The version of pdf.js kweb was built with ("" without it).
pub fn version() -> &'static str {
    embedded::VERSION
}

fn token() -> &'static str {
    static TOKEN: OnceLock<String> = OnceLock::new();
    TOKEN.get_or_init(|| {
        // (Seeded from the system's randomness, per process: what a page cannot guess.)
        let a = std::collections::hash_map::RandomState::new().hash_one(std::process::id());
        let b = std::collections::hash_map::RandomState::new().hash_one(std::time::SystemTime::now());
        format!("{a:016x}{b:016x}")
    })
}

/// The page shown for a PDF document.
pub(crate) fn viewer_page() -> String {
    embedded::VIEWER_TEMPLATE
        .replace("{{BASE}}", &format!("{SCHEME}://{}/", token()))
        .replace("{{ORIGIN}}", &format!("{SCHEME}://{}", token()))
}

/// One of the viewer's files, for `kweb-pdfjs://<token>/<path>`.
pub(crate) fn answer(request: &crate::SchemeRequest) -> Option<crate::SchemeAnswer> {
    if request.method != "GET" {
        return None;
    }
    let rest = request.url.strip_prefix(&format!("{SCHEME}://"))?;
    let (host, path) = rest.split_once('/')?;
    if host != token() {
        return None;
    }
    let path = path.split(['?', '#']).next().unwrap_or("");
    let (_, packed) = embedded::FILES.iter().find(|(name, _)| *name == path)?;
    let mut body = Vec::new();
    flate2::read::GzDecoder::new(*packed).read_to_end(&mut body).ok()?;
    let mime = match path.rsplit('.').next().unwrap_or("") {
        "mjs" | "js" => "text/javascript",
        "css" => "text/css",
        "html" => "text/html",
        "json" => "application/json",
        "ftl" => "text/plain; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "gif" => "image/gif",
        "wasm" => "application/wasm",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        _ => "application/octet-stream",
    }
    .to_owned();
    Some(crate::SchemeAnswer {
        mime,
        body,
        headers: vec![
            // (The viewer runs in the PDF's origin: its scripts, worker, fonts and maps are
            // all loaded across origins, and module scripts and fetches need this.)
            ("access-control-allow-origin".to_owned(), "*".to_owned()),
            ("cache-control".to_owned(), "max-age=86400".to_owned()),
        ],
    })
}
