//! Getting Widevine, Google's module for protected video, for the user who wants it
//! (`kite_core::widevine` has the download): the one download there can be, what the
//! windows show of it, and the engines' knowing where it is.
//!
//! It begins with the user pressing "Download" in the dialog that says what it is and on
//! whose terms (`qml/WidevineDialog.qml`), and with nothing else.

use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Default)]
struct Download {
    running: bool,
    done: u64,
    total: u64,
    /// Why the last one failed ("": it didn't, or was stopped).
    error: String,
}

static DOWNLOAD: Mutex<Download> = Mutex::new(Download { running: false, done: 0, total: 0, error: String::new() });
static STOP: AtomicBool = AtomicBool::new(false);

fn download_state() -> std::sync::MutexGuard<'static, Download> {
    DOWNLOAD.lock().unwrap_or_else(|e| e.into_inner())
}

/// The module that is used, wherever it is from. (Looked for anew: another Kite may have
/// got one, or another browser.)
fn used() -> Option<PathBuf> {
    #[cfg(feature = "kweb")]
    {
        tell_engine();
        kweb::widevine_library()
    }
    #[cfg(not(feature = "kweb"))]
    kite_core::widevine::installed().map(|(_, library)| library)
}

/// kweb looks into Kite's own folder too, and anew.
#[cfg(feature = "kweb")]
pub fn tell_engine() {
    match kite_core::widevine::folder() {
        Ok(folder) => kweb::set_widevine_folder(folder),
        Err(e) => log::warn!("no folder for Widevine: {e:#}"),
    }
}

/// Whose copy it is, for people.
fn owner(library: &Path) -> &'static str {
    let path = library.to_string_lossy();
    if kite_core::widevine::folder().is_ok_and(|folder| library.starts_with(folder)) {
        "Kite"
    } else if path.contains("/chromium/") {
        "Chromium"
    } else if path.contains("/google-chrome/") || path.starts_with("/opt/google/") {
        "Google Chrome"
    } else if path.contains("/firefox/") {
        "Firefox"
    } else {
        "elsewhere"
    }
}

/// What the windows show: what there is (`from`: whose, "" for none; `own`: the version of
/// Kite's copy; `old`: a newer one can be had), what can be downloaded (`offered`: its version,
/// "" for nothing; `size`), and the download.
pub fn state() -> Value {
    let offered = kite_core::widevine::offered();
    let own = kite_core::widevine::installed().map(|(version, _)| version).unwrap_or_default();
    let download = download_state();
    json!({
        "from": used().as_deref().map(owner).unwrap_or_default(),
        "old": !own.is_empty() && kite_core::widevine::is_old(&own),
        "own": own,
        "offered": offered.map(|release| release.version.as_str()).unwrap_or_default(),
        "size": offered.map(|release| release.size).unwrap_or_default(),
        "running": download.running,
        "done": download.done,
        "total": download.total,
        "error": download.error,
    })
}

/// Starts the download, unless one runs. `changed` is called as it goes and as it ends.
pub fn download(changed: impl Fn() + Send + 'static) {
    {
        let mut download = download_state();
        if download.running {
            return;
        }
        *download = Download { running: true, ..Default::default() };
        STOP.store(false, Ordering::Relaxed);
    }
    changed();
    let run = move || {
        let mut told = Instant::now();
        let result = kite_core::widevine::download(
            &mut |done, total| {
                {
                    let mut download = download_state();
                    (download.done, download.total) = (done, total);
                }
                if told.elapsed() >= Duration::from_millis(150) {
                    told = Instant::now();
                    changed();
                }
            },
            &STOP,
        );
        #[cfg(feature = "kweb")]
        tell_engine();
        let error = match result {
            Ok(()) => String::new(),
            Err(_) if STOP.load(Ordering::Relaxed) => String::new(),
            Err(e) => {
                log::warn!("Widevine couldn't be downloaded: {e:#}");
                format!("{e:#}")
            }
        };
        *download_state() = Download { error, ..Default::default() };
        changed();
    };
    if let Err(e) = std::thread::Builder::new().name("kite-widevine".into()).spawn(run) {
        *download_state() = Download { error: e.to_string(), ..Default::default() };
    }
}

pub fn stop() {
    STOP.store(true, Ordering::Relaxed);
}

/// Removes Kite's copy. What went wrong, or "".
pub fn remove() -> String {
    let removed = kite_core::widevine::remove();
    *download_state() = Download::default();
    #[cfg(feature = "kweb")]
    tell_engine();
    removed.err().map(|e| format!("{e:#}")).unwrap_or_default()
}

/// The path to hand QtWebEngine as it starts: Kite's own copy, where QtWebEngine finds none
/// by itself (it looks for Chromium's and Chrome's, and no further once it is told a path).
pub fn path_for_qtwebengine() -> Option<PathBuf> {
    let borrowed = directories::BaseDirs::new().is_some_and(|dirs| {
        let config = dirs.home_dir().join(".config");
        ["chromium", "google-chrome"].iter().any(|browser| config.join(browser).join("WidevineCdm").is_dir())
    });
    if borrowed || Path::new("/opt/google/chrome/WidevineCdm").is_dir() {
        return None;
    }
    kite_core::widevine::installed().map(|(_, library)| library)
}
