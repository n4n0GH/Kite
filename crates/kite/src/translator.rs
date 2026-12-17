//! `Translator` — offline translation for the Translate plugin, and all it can do is
//! translate (kite_core::translate). Narrowed on purpose, like `YtDownloader`: plugins
//! are fully trusted (docs/plugins.md), so this offers no way to fetch an address or
//! write a file of a plugin's choosing. It downloads only the models Mozilla's list
//! names for a pair of languages, from where the list says, checked against its hashes,
//! into Kite's own folder for them.
//!
//! The work happens on a thread of its own (models load and translate there, and are let
//! go after a few minutes unused); downloads each on another. Answers come as signals.

use cxx_qt::{CxxQtThread, CxxQtType, Threading};
use cxx_qt_lib::QString;
use kite_core::translate::{self, Catalog, Translators};
use std::collections::HashSet;
use std::pin::Pin;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
    }

    extern "RustQt" {
        #[qobject]
        #[qml_element]
        type Translator = super::TranslatorRust;

        /// Asks for the languages there are; `languages` follows.
        #[qinvokable]
        #[cxx_name = "listLanguages"]
        fn list_languages(self: Pin<&mut Translator>);
        /// Asks what translating `src` → `trg` still needs; `prepared` follows.
        #[qinvokable]
        fn prepare(self: Pin<&mut Translator>, src: &QString, trg: &QString);
        /// Downloads what `src` → `trg` still needs: `progress` as it goes, then
        /// `downloaded`.
        #[qinvokable]
        fn download(self: Pin<&mut Translator>, src: &QString, trg: &QString);
        /// Translates `text` (with the models on disk); `translated` follows with `id`.
        #[qinvokable]
        fn translate(self: Pin<&mut Translator>, id: i32, text: &QString, src: &QString, trg: &QString);
        /// The language of `text` as a model tag, or "" when it can't tell.
        #[qinvokable]
        fn detect(self: &Translator, text: &QString) -> QString;
        /// A language's name (`de` → German).
        #[qinvokable]
        #[cxx_name = "languageName"]
        fn language_name(self: &Translator, tag: &QString) -> QString;
        /// The models on disk, as JSON: `[{src, trg, bytes}]`.
        #[qinvokable]
        fn installed(self: &Translator) -> QString;
        /// Removes the model `src` → `trg` from disk.
        #[qinvokable]
        fn remove(self: Pin<&mut Translator>, src: &QString, trg: &QString) -> bool;
        /// Lets go of the models loaded (another translator removed one from disk).
        #[qinvokable]
        fn forget(self: Pin<&mut Translator>);

        /// The languages, as JSON `[{code, name}]` sorted by name, or `error` ("" when
        /// fine). `offline`: from the copy of the list kept last time.
        #[qsignal]
        fn languages(self: Pin<&mut Translator>, json: QString, offline: bool, error: QString);
        /// What `src` → `trg` still needs to download, in bytes (0: ready), or `error`.
        #[qsignal]
        fn prepared(self: Pin<&mut Translator>, src: QString, trg: QString, bytes: f64, error: QString);
        #[qsignal]
        fn progress(self: Pin<&mut Translator>, src: QString, trg: QString, done: f64, total: f64);
        /// The download for `src` → `trg` ended: `error` is "" when it worked.
        #[qsignal]
        fn downloaded(self: Pin<&mut Translator>, src: QString, trg: QString, error: QString);
        #[qsignal]
        fn translated(self: Pin<&mut Translator>, id: i32, text: QString, error: QString);
    }

    impl cxx_qt::Threading for Translator {}
}

/// The most text one request translates (a selection of a long page, say).
const MAX_TEXT: usize = 20_000;
/// How long a model stays loaded unused.
const IDLE: Duration = Duration::from_secs(5 * 60);

enum Job {
    Languages,
    Prepare(String, String),
    Translate(i32, String, String, String),
    Forget,
}

#[derive(Default)]
pub struct TranslatorRust {
    jobs: Option<Sender<Job>>,
    catalog: Arc<Mutex<Option<Arc<Catalog>>>>,
    downloading: Arc<Mutex<HashSet<(String, String)>>>,
}

type Thread = CxxQtThread<qobject::Translator>;

/// The list of models: the one of this session; else the copy kept last time, while a
/// fresh one is fetched behind it (the panel needn't wait for the network); else fetched
/// now. `true`: offline, no list could be fetched and only the kept copy is there.
fn catalog(shared: &Arc<Mutex<Option<Arc<Catalog>>>>) -> Result<(Arc<Catalog>, bool), String> {
    if let Some(c) = shared.lock().unwrap_or_else(|e| e.into_inner()).clone() {
        return Ok((c, false));
    }
    if let Some(saved) = Catalog::saved() {
        let saved = Arc::new(saved);
        *shared.lock().unwrap_or_else(|e| e.into_inner()) = Some(saved.clone());
        let shared = shared.clone();
        std::thread::spawn(move || match Catalog::fetch() {
            Ok(fresh) => *shared.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(fresh)),
            Err(e) => log::info!("translation models: the list couldn't be fetched, the kept one is used: {e:#}"),
        });
        return Ok((saved, false));
    }
    match Catalog::fetch() {
        Ok(c) => {
            let c = Arc::new(c);
            *shared.lock().unwrap_or_else(|e| e.into_inner()) = Some(c.clone());
            Ok((c, false))
        }
        Err(e) => {
            log::info!("translation models: the list couldn't be fetched: {e:#}");
            Catalog::saved().map(|c| (Arc::new(c), true)).ok_or_else(|| format!("{e:#}"))
        }
    }
}

fn language_json(codes: Vec<String>) -> String {
    let mut list: Vec<(String, String)> = codes.into_iter().map(|c| (translate::language_name(&c), c)).collect();
    list.sort();
    serde_json::to_string(&list.into_iter().map(|(name, code)| serde_json::json!({"code": code, "name": name})).collect::<Vec<_>>()).unwrap_or_default()
}

fn work(jobs: mpsc::Receiver<Job>, thread: Thread, shared: Arc<Mutex<Option<Arc<Catalog>>>>) {
    let mut translators = Translators::default();
    loop {
        let job = match jobs.recv_timeout(Duration::from_secs(60)) {
            Ok(job) => job,
            Err(RecvTimeoutError::Timeout) => {
                translators.drop_idle(IDLE);
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => return,
        };
        match job {
            Job::Languages => {
                let (json, offline, error) = match catalog(&shared) {
                    Ok((c, offline)) => (language_json(c.languages()), offline, String::new()),
                    Err(e) => (String::from("[]"), true, e),
                };
                let _ = thread.queue(move |o| o.languages(QString::from(&json), offline, QString::from(&error)));
            }
            Job::Prepare(src, trg) => {
                let answer = match catalog(&shared) {
                    Ok((c, _)) => c.missing(&src, &trg).map(|m| m.iter().map(|x| x.2).sum::<u64>() as f64).map_err(|e| format!("{e:#}")),
                    Err(e) => Err(e),
                };
                let (bytes, error) = match answer {
                    Ok(bytes) => (bytes, String::new()),
                    Err(e) => (0.0, e),
                };
                let _ = thread.queue(move |o| o.prepared(QString::from(&src), QString::from(&trg), bytes, QString::from(&error)));
            }
            Job::Translate(id, text, src, trg) => {
                let (out, error) = match translators.translate(&src, &trg, &text) {
                    Ok(out) => (out, String::new()),
                    Err(e) => (String::new(), format!("{e:#}")),
                };
                let _ = thread.queue(move |o| o.translated(id, QString::from(&out), QString::from(&error)));
            }
            Job::Forget => translators.clear(),
        }
    }
}

impl qobject::Translator {
    fn send(mut self: Pin<&mut Self>, job: Job) {
        if self.jobs.is_none() {
            let (sender, receiver) = mpsc::channel();
            let thread = self.qt_thread();
            let shared = self.catalog.clone();
            std::thread::Builder::new().name("kite-translate".into()).spawn(move || work(receiver, thread, shared)).ok();
            self.as_mut().rust_mut().jobs = Some(sender);
        }
        if let Some(jobs) = &self.jobs {
            let _ = jobs.send(job);
        }
    }

    fn list_languages(self: Pin<&mut Self>) {
        self.send(Job::Languages);
    }

    fn prepare(self: Pin<&mut Self>, src: &QString, trg: &QString) {
        let (src, trg) = (src.to_string(), trg.to_string());
        if !translate::valid_tag(&src) || !translate::valid_tag(&trg) {
            return;
        }
        self.send(Job::Prepare(src, trg));
    }

    fn download(self: Pin<&mut Self>, src: &QString, trg: &QString) {
        let (src, trg) = (src.to_string(), trg.to_string());
        if !translate::valid_tag(&src) || !translate::valid_tag(&trg) {
            return;
        }
        let key = (src.clone(), trg.clone());
        if !self.downloading.lock().unwrap_or_else(|e| e.into_inner()).insert(key.clone()) {
            return; // already under way
        }
        let thread = self.qt_thread();
        let shared = self.catalog.clone();
        let downloading = self.downloading.clone();
        std::thread::spawn(move || {
            let mut shown = -1i64;
            let result = catalog(&shared).and_then(|(c, offline)| {
                if offline {
                    return Err("Mozilla's list of models can't be reached".to_owned());
                }
                c.download(&src, &trg, &mut |done, total| {
                    // (Told in whole percents, not for every block.)
                    let percent = (done * 100).checked_div(total).unwrap_or(0) as i64;
                    if percent != shown {
                        shown = percent;
                        let (src, trg) = (src.clone(), trg.clone());
                        let _ = thread.queue(move |o| o.progress(QString::from(&src), QString::from(&trg), done as f64, total as f64));
                    }
                })
                .map_err(|e| format!("{e:#}"))
            });
            downloading.lock().unwrap_or_else(|e| e.into_inner()).remove(&key);
            let error = result.err().unwrap_or_default();
            if !error.is_empty() {
                log::warn!("translation models for {src} to {trg}: {error}");
            }
            let _ = thread.queue(move |o| o.downloaded(QString::from(&src), QString::from(&trg), QString::from(&error)));
        });
    }

    fn translate(self: Pin<&mut Self>, id: i32, text: &QString, src: &QString, trg: &QString) {
        let (src, trg) = (src.to_string(), trg.to_string());
        if !translate::valid_tag(&src) || !translate::valid_tag(&trg) {
            return;
        }
        let text: String = text.to_string().chars().take(MAX_TEXT).collect();
        self.send(Job::Translate(id, text, src, trg));
    }

    fn detect(&self, text: &QString) -> QString {
        let text: String = text.to_string().chars().take(2000).collect();
        QString::from(&translate::detect(&text).unwrap_or_default())
    }

    fn language_name(&self, tag: &QString) -> QString {
        QString::from(&translate::language_name(&tag.to_string()))
    }

    fn installed(&self) -> QString {
        let list: Vec<_> = translate::installed().into_iter().map(|m| serde_json::json!({"src": m.src, "trg": m.trg, "bytes": m.bytes})).collect();
        QString::from(&serde_json::to_string(&list).unwrap_or_default())
    }

    fn forget(self: Pin<&mut Self>) {
        if self.jobs.is_some() {
            self.send(Job::Forget);
        }
    }

    fn remove(self: Pin<&mut Self>, src: &QString, trg: &QString) -> bool {
        let removed = translate::remove(&src.to_string(), &trg.to_string()).unwrap_or(false);
        // (Models in use read the files mapped: let go of them too.)
        self.send(Job::Forget);
        removed
    }
}
