//! Speech to text for pages (`SpeechRecognition`, crates/kweb-dictation), as far as it is
//! Kite's: the models on this computer (`kite_core::speech_models`), their download once the user
//! has said yes to it, what the windows show of that, and what pages that wait for it are told.
//!
//! A download begins with the user pressing "Download", in the bar over a page that wants to
//! listen (`qml/SpeechModelBar.qml`) or in Settings → Privacy, and with nothing else.

use kite_core::speech_models::{self as models, Here, Model, Store, MODELS};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

#[derive(Default)]
struct Download {
    model: &'static str,
    /// To end it; none for one that has ended.
    stop: Option<Arc<AtomicBool>>,
    done: u64,
    /// Why the last one failed ("": it didn't, or was stopped).
    error: String,
}

/// A page that waits, whose download the user has said yes to.
struct Waits {
    id: u64,
    models: Vec<&'static str>,
}

static DOWNLOADS: Mutex<Vec<Download>> = Mutex::new(Vec::new());
static WAITING: Mutex<Vec<Waits>> = Mutex::new(Vec::new());

fn lock<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(|e| e.into_inner())
}

fn has(model: &Model) -> Here {
    Store::of_kite().map(|store| store.has(model)).unwrap_or(Here::No)
}

/// What kweb asks about the models.
#[cfg(feature = "kweb")]
struct Known;

#[cfg(feature = "kweb")]
impl kweb::dictation::Models for Known {
    fn for_language(&self, language: &str) -> Option<kweb::dictation::Choice> {
        let (model, language) = models::for_language(language)?;
        Some(kweb::dictation::Choice { model: model.id.into(), language: language.into() })
    }
    fn is_here(&self, model: &str) -> bool {
        models::model(model).is_some_and(|model| has(model) == Here::Yes)
    }
    fn open(&self, model: &str) -> std::io::Result<std::fs::File> {
        let model = models::model(model).ok_or(std::io::ErrorKind::NotFound)?;
        Store::of_kite().map_err(std::io::Error::other)?.open(model)
    }
}

/// As the engine starts.
#[cfg(feature = "kweb")]
pub fn tell_engine() {
    kweb::dictation::set_models(Arc::new(Known));
    std::thread::spawn(|| Store::of_kite().map(|store| store.tidy()));
}

/// Whether this computer can do it: "", or why not.
fn cannot() -> &'static str {
    #[cfg(feature = "kweb")]
    return match kweb::dictation::supported() {
        Ok(()) => "",
        Err(kweb::dictation::Unsupported::Processor) => "processor",
        Err(kweb::dictation::Unsupported::NotBuilt) => "build",
    };
    #[cfg(not(feature = "kweb"))]
    "build"
}

/// What the windows show: whether it can be done here (`cannot`: "", "processor" for one that is
/// too old, "build" for a Kite made without it), and each model: its `size`, what `there` is of
/// it in bytes, whether that is all of it (`whole`), and its download.
pub fn state() -> Value {
    let downloads = lock(&DOWNLOADS);
    let of = |model: &'static Model| {
        let download = downloads.iter().find(|download| download.model == model.id);
        let running = download.is_some_and(|download| download.stop.is_some());
        let there = match has(model) {
            Here::Yes => model.size,
            Here::Part(size) => size,
            Here::No => 0,
        };
        json!({
            "id": model.id,
            "name": model.name,
            "size": model.size,
            "there": there,
            "whole": there == model.size,
            "running": running,
            "done": download.map_or(0, |download| download.done),
            "error": download.map_or("", |download| &download.error),
        })
    };
    json!({ "cannot": cannot(), "models": MODELS.iter().map(of).collect::<Vec<_>>() })
}

/// The user lets a page (`id`: its wish) have models: what isn't there is downloaded, and then
/// the page goes on.
pub fn allow(id: u64, wanted: &[String], changed: impl Fn() + Clone + Send + 'static) {
    let models: Vec<_> = wanted.iter().filter_map(|id| models::model(id)).collect();
    lock(&WAITING).push(Waits { id, models: models.iter().map(|model| model.id).collect() });
    for model in models {
        if has(model) != Here::Yes {
            download(model.id, changed.clone());
        }
    }
    tell_waiting();
}

/// The user doesn't, or nobody can be asked.
pub fn refuse(id: u64) {
    tell(id, Outcome::Refused);
}

/// The page doesn't wait any more. (The download goes on: the user wanted it.)
pub fn forget(id: u64) {
    lock(&WAITING).retain(|waits| waits.id != id);
}

#[derive(Clone, Copy)]
enum Outcome {
    There,
    Refused,
    Failed,
}

#[allow(unused_variables)]
fn tell(id: u64, outcome: Outcome) {
    #[cfg(feature = "kweb")]
    kweb::dictation::answer(
        id,
        match outcome {
            Outcome::There => kweb::dictation::Installed::Yes,
            Outcome::Refused => kweb::dictation::Installed::Refused,
            Outcome::Failed => kweb::dictation::Installed::Failed,
        },
    );
}

/// Tells the pages whose models are all here, or won't come.
fn tell_waiting() {
    let mut told = Vec::new();
    {
        let (mut waiting, downloads) = (lock(&WAITING), lock(&DOWNLOADS));
        waiting.retain(|waits| {
            let of = |id: &&str| downloads.iter().find(|download| download.model == *id);
            let missing: Vec<_> = waits.models.iter().filter(|id| !models::model(id).is_some_and(|model| has(model) == Here::Yes)).collect();
            let outcome = if missing.is_empty() {
                Outcome::There
            } else if missing.iter().any(|id| of(id).is_none_or(|download| download.stop.is_none() && download.error.is_empty())) {
                // (Called off.)
                Outcome::Refused
            } else if missing.iter().any(|id| of(id).is_some_and(|download| download.stop.is_none())) {
                Outcome::Failed
            } else {
                return true;
            };
            told.push((waits.id, outcome));
            false
        });
    }
    for (id, outcome) in told {
        tell(id, outcome);
    }
}

/// Starts the download of a model, unless it runs. `changed` is called as it goes and as it ends.
pub fn download(id: &str, changed: impl Fn() + Send + 'static) {
    let Some(model) = models::model(id) else { return };
    let stop = Arc::new(AtomicBool::new(false));
    {
        let mut downloads = lock(&DOWNLOADS);
        if downloads.iter().any(|download| download.model == model.id && download.stop.is_some()) {
            return;
        }
        downloads.retain(|download| download.model != model.id);
        downloads.push(Download { model: model.id, stop: Some(stop.clone()), ..Default::default() });
    }
    changed();
    let run = move || {
        let mut told: Option<Instant> = None;
        let mut progress = |done, _| {
            if let Some(download) = lock(&DOWNLOADS).iter_mut().find(|download| download.model == model.id) {
                download.done = done;
            }
            if told.is_none_or(|told| told.elapsed() >= Duration::from_millis(150)) {
                told = Some(Instant::now());
                changed();
            }
        };
        let result = Store::of_kite().and_then(|store| store.download(model, &mut progress, &stop));
        let error = match result {
            Ok(()) => String::new(),
            Err(_) if stop.load(Ordering::Relaxed) => String::new(),
            Err(e) => {
                log::warn!("the speech model {} couldn't be downloaded: {e:#}", model.id);
                format!("{e:#}")
            }
        };
        over(model.id, error);
        changed();
    };
    if let Err(e) = std::thread::Builder::new().name("kite-speech-model".into()).spawn(run) {
        over(model.id, e.to_string());
    }
}

fn over(model: &str, error: String) {
    if let Some(download) = lock(&DOWNLOADS).iter_mut().find(|download| download.model == model) {
        (download.stop, download.done, download.error) = (None, 0, error);
    }
    tell_waiting();
}

/// Calls the download of a model off ("": all of them).
pub fn stop(id: &str) {
    for download in lock(&DOWNLOADS).iter().filter(|download| id.is_empty() || download.model == id) {
        if let Some(stop) = &download.stop {
            stop.store(true, Ordering::Relaxed);
        }
    }
}

/// Removes a model. What went wrong, or "".
pub fn remove(id: &str) -> String {
    let Some(model) = models::model(id) else { return String::new() };
    stop(id);
    lock(&DOWNLOADS).retain(|download| download.model != model.id || download.stop.is_some());
    Store::of_kite().and_then(|store| store.remove(model)).err().map(|e| format!("{e:#}")).unwrap_or_default()
}
