//! Offline translation, for the Translate plugin: Firefox's own models, run by the
//! `fxtranslate` engine (a Rust implementation of the engine Firefox runs as WASM).
//!
//! Nothing is sent anywhere to translate. What goes over the network is the list of
//! models (Mozilla's Remote Settings collection Firefox reads) and, when the user says
//! so, the models for a pair of languages from Mozilla's CDN, each file checked against
//! the hash the list gives. Kite says who it is in those requests ([`USER_AGENT`]).
//!
//! The models are kept in `<data dir>/translation-models/<src>-<trg>/`, shared by all
//! profiles. Every model translates to or from English; other pairs go through it
//! (two models).

use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap};
use std::io::Read;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{anyhow, Context};
use fxtranslate::cache::{ensure_model, Cache, ModelFiles};
use fxtranslate::engine::{Engine, Translation};
use fxtranslate::fetch::{DownloadOutcome, Fetch, FetchError, Sink};
use fxtranslate::remote::{self, Record};
use fxtranslate::route::{self, Route};

/// How Kite introduces itself to Mozilla's servers: honestly, as itself.
pub const USER_AGENT: &str = concat!("Kite/", env!("CARGO_PKG_VERSION"), " (offline translations; fxtranslate)");

/// The language every model translates to or from.
pub const HUB: &str = route::PREFERRED_HUB;

/// Whether this computer's processor can run the engine. Its fast matrix code is built
/// for AVX2 (x86-64) or the i8mm instructions (64-bit ARM) and isn't chosen at run time,
/// so on a processor without them (older or low-end x86 ones, a Raspberry Pi) it would
/// end Kite: there, translating is refused with [`UNSUPPORTED`].
pub fn supported() -> bool {
    #[cfg(target_arch = "x86_64")]
    return std::arch::is_x86_feature_detected!("avx2");
    #[cfg(target_arch = "aarch64")]
    return std::arch::is_aarch64_feature_detected!("i8mm");
    #[allow(unreachable_code)]
    true
}

/// Why translating is refused where [`supported`] is false.
pub const UNSUPPORTED: &str = "This computer's processor lacks instructions the translation engine needs (AVX2 on x86-64, i8mm on ARM)";

/// Where the models are kept.
pub fn models_dir() -> anyhow::Result<PathBuf> {
    Ok(crate::paths::base_dir()?.join("translation-models"))
}

fn cache() -> anyhow::Result<Cache> {
    Ok(Cache::with_root(models_dir()?))
}

/// Whether a Remote Settings record is meant for a desktop Firefox on the release
/// channel. Others are Android's own models or ones still being tried in Nightly; with
/// both in the list, the engine's choice by version alone could take one of them.
fn for_desktop_release(filter_expression: &str) -> bool {
    matches!(filter_expression.trim(), "" | "env.appinfo.OS != 'Android'")
}

/// The models there are, from Mozilla's list.
pub struct Catalog {
    records: Vec<Record>,
    /// Download size by attachment location.
    sizes: HashMap<String, u64>,
}

impl Catalog {
    /// Reads a Remote Settings `records` response: desktop release records only, and
    /// for each pair only the files of its newest model version (so a model never meets
    /// another version's vocabulary).
    pub fn parse(body: &str) -> anyhow::Result<Catalog> {
        let mut json: serde_json::Value = serde_json::from_str(body).context("the model list isn't JSON")?;
        let data = json.get_mut("data").and_then(|d| d.as_array_mut()).ok_or_else(|| anyhow!("the model list has no data"))?;
        data.retain(|r| for_desktop_release(r.get("filter_expression").and_then(|f| f.as_str()).unwrap_or("")));
        let mut sizes = HashMap::new();
        for r in data.iter() {
            if let (Some(location), Some(size)) =
                (r.pointer("/attachment/location").and_then(|l| l.as_str()), r.pointer("/attachment/size").and_then(|s| s.as_u64()))
            {
                sizes.insert(location.to_owned(), size);
            }
        }
        let all = remote::parse_records(&json.to_string()).map_err(|e| anyhow!(e))?;
        // The version of each pair's model (as the engine picks it: the newest it supports).
        let versions: HashMap<(String, String), String> =
            remote::pairs(&all).into_iter().filter_map(|(s, t)| remote::pick(&all, "model", &s, &t).map(|m| ((s, t), m.version.clone()))).collect();
        let records = all.into_iter().filter(|r| versions.get(&(r.src.clone(), r.trg.clone())) == Some(&r.version)).collect();
        Ok(Catalog { records, sizes })
    }

    /// Fetches the list from Mozilla, and keeps a copy for when there's no network.
    pub fn fetch() -> anyhow::Result<Catalog> {
        let body = KiteFetch::new().get(&remote::records_url()).map_err(|e| anyhow!(e))?;
        let body = String::from_utf8(body).context("the model list isn't text")?;
        let catalog = Catalog::parse(&body)?;
        if let Ok(dir) = models_dir() {
            let _ = std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(dir.join("catalog.json"), &body));
        }
        Ok(catalog)
    }

    /// The copy kept by the last [`Catalog::fetch`], if any.
    pub fn saved() -> Option<Catalog> {
        let body = std::fs::read_to_string(models_dir().ok()?.join("catalog.json")).ok()?;
        Catalog::parse(&body).ok()
    }

    /// Every language some model translates from or to, as Mozilla tags them
    /// (`de`, `zh-Hans`…), sorted.
    pub fn languages(&self) -> Vec<String> {
        let mut set = BTreeSet::new();
        for (s, t) in remote::pairs(&self.records) {
            set.insert(s);
            set.insert(t);
        }
        set.into_iter().collect()
    }

    /// The models `src`→`trg` takes: one, or two through English.
    pub fn route(&self, src: &str, trg: &str) -> anyhow::Result<Vec<(String, String)>> {
        Ok(match route::resolve_route(&self.records, src, trg).map_err(|e| anyhow!(e))? {
            Route::Direct { src, trg } => vec![(src, trg)],
            Route::Pivot { src, pivot, trg } => vec![(src, pivot.clone()), (pivot, trg)],
        })
    }

    /// The download size of the model `src`→`trg` (all its files).
    fn model_bytes(&self, src: &str, trg: &str) -> u64 {
        ["model", "vocab", "srcvocab", "trgvocab", "lex"]
            .iter()
            .filter_map(|kind| remote::pick(&self.records, kind, src, trg))
            .map(|r| self.sizes.get(&r.location).copied().unwrap_or(0))
            .sum()
    }

    /// What `src`→`trg` still needs: the models not on disk, with their download sizes.
    pub fn missing(&self, src: &str, trg: &str) -> anyhow::Result<Vec<(String, String, u64)>> {
        if !supported() {
            anyhow::bail!(UNSUPPORTED);
        }
        let cache = cache()?;
        Ok(self
            .route(src, trg)?
            .into_iter()
            .filter(|(s, t)| cache.cached_model(s, t).is_none())
            .map(|(s, t)| {
                let bytes = self.model_bytes(&s, &t);
                (s, t, bytes)
            })
            .collect())
    }

    /// Downloads what `src`→`trg` still needs, each file checked against its hash;
    /// `progress(done, total)` in bytes as it goes.
    pub fn download(&self, src: &str, trg: &str, progress: &mut dyn FnMut(u64, u64)) -> anyhow::Result<()> {
        let missing = self.missing(src, trg)?;
        let total: u64 = missing.iter().map(|m| m.2).sum();
        let cache = cache()?;
        let fetch = KiteFetch::new();
        fetch.watch(total, Box::new(|done, total| progress(done, total)));
        for (s, t, _) in &missing {
            ensure_model(&fetch, &cache, &self.records, s, t).map_err(|e| anyhow!(e))?;
        }
        fetch.done();
        Ok(())
    }
}

/// A model on disk.
pub struct Installed {
    pub src: String,
    pub trg: String,
    pub bytes: u64,
}

/// The models on disk.
pub fn installed() -> Vec<Installed> {
    let Ok(cache) = cache() else { return Vec::new() };
    cache
        .list_cached()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|p| {
            let (src, trg) = split_pair(&p.name)?;
            cache.cached_model(&src, &trg)?;
            Some(Installed { src, trg, bytes: p.bytes })
        })
        .collect()
}

/// `de-en` → (`de`, `en`); `zh-Hans-en` → (`zh-Hans`, `en`).
fn split_pair(name: &str) -> Option<(String, String)> {
    let parts: Vec<&str> = name.split('-').collect();
    (1..parts.len()).map(|i| (parts[..i].join("-"), parts[i..].join("-"))).find(|(s, t)| valid_tag(s) && valid_tag(t))
}

/// A language tag as Mozilla writes them: `de`, `zh-Hans`.
pub fn valid_tag(tag: &str) -> bool {
    let mut parts = tag.split('-');
    let lang = parts.next().unwrap_or("");
    (2..=3).contains(&lang.len())
        && lang.bytes().all(|b| b.is_ascii_lowercase())
        && parts.all(|p| p.len() == 4 && p.bytes().all(|b| b.is_ascii_alphabetic()))
        && tag.split('-').count() <= 2
}

/// Removes the model `src`→`trg` from disk.
pub fn remove(src: &str, trg: &str) -> anyhow::Result<bool> {
    if !valid_tag(src) || !valid_tag(trg) {
        anyhow::bail!("not a language: {src} or {trg}");
    }
    cache()?.remove_pair(&format!("{src}-{trg}")).map_err(|e| anyhow!(e))
}

/// The language's name in English (`de` → `German`), or the tag when unknown.
pub fn language_name(tag: &str) -> String {
    fxtranslate::lang::display_name(tag).to_owned()
}

fn engine(files: &ModelFiles) -> anyhow::Result<Engine> {
    let engine = Engine::load_mmapped(&files.model, &files.src_vocab, &files.trg_vocab).map_err(|e| anyhow!(e))?;
    // The shortlist, as Firefox uses it: faster, and the same output Firefox gives.
    Ok(match &files.lex {
        Some(lex) => engine.with_shortlist_bytes(&std::fs::read(lex)?),
        None => engine,
    })
}

/// The engines for the pairs in use, loaded from disk only (no network here), and
/// let go when unused for a while.
#[derive(Default)]
pub struct Translators {
    loaded: HashMap<(String, String), (Instant, Translation)>,
}

impl Translators {
    /// Translates `text` from `src` to `trg` with the models on disk.
    pub fn translate(&mut self, src: &str, trg: &str, text: &str) -> anyhow::Result<String> {
        if src == trg {
            return Ok(text.to_owned());
        }
        let key = (src.to_owned(), trg.to_owned());
        if !self.loaded.contains_key(&key) {
            let translation = load(src, trg)?;
            self.loaded.insert(key.clone(), (Instant::now(), translation));
        }
        let entry = self.loaded.get_mut(&key).expect("just loaded");
        entry.0 = Instant::now();
        Ok(entry.1.translate_long(text))
    }

    /// Lets go of the engines not used for `idle`.
    pub fn drop_idle(&mut self, idle: Duration) {
        self.loaded.retain(|_, (used, _)| used.elapsed() < idle);
    }

    /// Lets go of all engines (models removed from disk, say).
    pub fn clear(&mut self) {
        self.loaded.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.loaded.is_empty()
    }
}

fn load(src: &str, trg: &str) -> anyhow::Result<Translation> {
    if !supported() {
        anyhow::bail!(UNSUPPORTED);
    }
    let cache = cache()?;
    if let Some(files) = cache.cached_model(src, trg) {
        return Ok(Translation::Direct(engine(&files)?));
    }
    if src != HUB && trg != HUB {
        if let (Some(first), Some(second)) = (cache.cached_model(src, HUB), cache.cached_model(HUB, trg)) {
            return Ok(Translation::Pivot { pivot: HUB.to_owned(), first: engine(&first)?, second: engine(&second)? });
        }
    }
    anyhow::bail!("the models for {src} to {trg} aren't downloaded")
}

/// The language of `text`, as a tag of Mozilla's models, if it can tell. Unreliable for
/// a word or two, so the panel lets the user change it.
pub fn detect(text: &str) -> Option<String> {
    let info = whatlang::detect(text)?;
    let tag = match info.lang().code() {
        "afr" => "af",
        "ara" => "ar",
        "aze" => "az",
        "bel" => "be",
        "ben" => "bn",
        "bul" => "bg",
        "cat" => "ca",
        "ces" => "cs",
        "dan" => "da",
        "deu" => "de",
        "ell" => "el",
        "eng" => "en",
        "est" => "et",
        "fin" => "fi",
        "fra" => "fr",
        "guj" => "gu",
        "heb" => "he",
        "hin" => "hi",
        "hrv" => "hr",
        "hun" => "hu",
        "ind" => "id",
        "ita" => "it",
        "jpn" => "ja",
        "kan" => "kn",
        "kor" => "ko",
        "lit" => "lt",
        "lav" => "lv",
        "mal" => "ml",
        "mar" => "mr",
        "nob" => "nb",
        "nld" => "nl",
        "pes" => "fa",
        "pol" => "pl",
        "por" => "pt",
        "ron" => "ro",
        "rus" => "ru",
        "slk" => "sk",
        "slv" => "sl",
        "spa" => "es",
        "srp" => "sr",
        "swe" => "sv",
        "tam" => "ta",
        "tel" => "te",
        "tgl" => "tl",
        "tha" => "th",
        "tur" => "tr",
        "ukr" => "uk",
        "urd" => "ur",
        "vie" => "vi",
        // Mandarin: whatlang can't tell the scripts apart; traditional characters can.
        "cmn" => {
            if text.chars().any(traditional_only) {
                "zh-Hant"
            } else {
                "zh-Hans"
            }
        }
        _ => return None,
    };
    Some(tag.to_owned())
}

/// A few common characters only traditional Chinese writes (their simplified forms differ).
fn traditional_only(c: char) -> bool {
    "這個們來時說會對國學過還後點樣麼見現為與發經問題開關門長東車書電話語讀寫愛買賣變體".contains(c)
}

/// Kite's requests for the list and the models: through the route set for Kite's own
/// requests (proxy, system certificates), as Kite, with progress over a whole download.
struct KiteFetch<'a> {
    agent: ureq::Agent,
    /// Bytes of the download as a whole, bytes of files finished, the file being
    /// fetched and how far it is, and where to tell.
    total: Cell<u64>,
    finished: Cell<u64>,
    current: RefCell<(String, u64)>,
    progress: RefCell<Option<Box<dyn FnMut(u64, u64) + 'a>>>,
}

impl<'a> KiteFetch<'a> {
    fn new() -> Self {
        KiteFetch {
            agent: crate::net::config().https_only(true).build().into(),
            total: Cell::new(0),
            finished: Cell::new(0),
            current: RefCell::new((String::new(), 0)),
            progress: RefCell::new(None),
        }
    }

    fn watch(&self, total: u64, progress: Box<dyn FnMut(u64, u64) + 'a>) {
        self.total.set(total);
        *self.progress.borrow_mut() = Some(progress);
    }

    fn done(&self) {
        let total = self.total.get();
        if let Some(progress) = self.progress.borrow_mut().as_mut() {
            progress(total, total);
        }
    }

    fn report(&self, url: &str, done: u64) {
        let mut current = self.current.borrow_mut();
        if current.0 != url {
            self.finished.set(self.finished.get() + current.1);
            *current = (url.to_owned(), 0);
        }
        current.1 = done;
        let total = self.total.get();
        if let Some(progress) = self.progress.borrow_mut().as_mut() {
            progress((self.finished.get() + done).min(total), total);
        }
    }
}

impl Fetch for KiteFetch<'_> {
    fn get(&self, url: &str) -> Result<Vec<u8>, String> {
        let mut response = self.agent.get(url).header("User-Agent", USER_AGENT).call().map_err(|e| format!("GET {url}: {e}"))?;
        let mut body = Vec::new();
        response.body_mut().as_reader().read_to_end(&mut body).map_err(|e| format!("reading {url}: {e}"))?;
        Ok(body)
    }

    fn get_to(&self, url: &str, range_from: u64, sink: &mut dyn Sink, on_progress: &mut dyn FnMut(u64, Option<u64>)) -> Result<DownloadOutcome, FetchError> {
        let mut request = self.agent.get(url).header("User-Agent", USER_AGENT);
        if range_from > 0 {
            request = request.header("Range", &format!("bytes={range_from}-"));
        }
        let retryable = |e: &ureq::Error| match e {
            ureq::Error::StatusCode(code) => fxtranslate::fetch::status_is_retryable(*code),
            _ => true,
        };
        let mut response = request.call().map_err(|e| FetchError { retryable: retryable(&e), message: format!("GET {url}: {e}") })?;
        let resumed = response.status().as_u16() == 206;
        let header = |name: &str| response.headers().get(name).and_then(|v| v.to_str().ok()).map(str::to_owned);
        let total = if resumed {
            header("Content-Range").and_then(|r| r.rsplit('/').next().and_then(|t| t.trim().parse().ok()))
        } else {
            header("Content-Length").and_then(|l| l.parse().ok())
        };
        let mut done = if resumed { range_from } else { 0 };
        sink.seek(std::io::SeekFrom::Start(done)).map_err(|e| FetchError { message: format!("seek {url}: {e}"), retryable: false })?;
        on_progress(done, total);
        self.report(url, done);
        let mut reader = response.body_mut().with_config().limit(u64::MAX).reader();
        let mut buffer = vec![0u8; 64 * 1024];
        loop {
            let n = reader.read(&mut buffer).map_err(|e| FetchError { message: format!("reading {url}: {e}"), retryable: true })?;
            if n == 0 {
                break;
            }
            sink.write_all(&buffer[..n]).map_err(|e| FetchError { message: format!("writing {url}: {e}"), retryable: false })?;
            done += n as u64;
            on_progress(done, total);
            self.report(url, done);
        }
        Ok(DownloadOutcome { resumed, total })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(file_type: &str, src: &str, trg: &str, version: &str, filter: &str, size: u64) -> serde_json::Value {
        serde_json::json!({
            "name": format!("{file_type}.{src}{trg}.{version}.bin"), "fileType": file_type,
            "sourceLanguage": src, "targetLanguage": trg, "version": version,
            "filter_expression": filter, "decompressedHash": "00",
            "attachment": {"location": format!("main/{file_type}-{src}-{trg}-{version}"), "size": size},
        })
    }

    fn catalog(records: Vec<serde_json::Value>) -> Catalog {
        Catalog::parse(&serde_json::json!({"data": records}).to_string()).unwrap()
    }

    #[test]
    fn keeps_desktop_release_records_of_each_pairs_newest_model() {
        let c = catalog(vec![
            record("model", "de", "en", "3.1", "", 20),
            record("vocab", "de", "en", "3.1", "", 2),
            record("lex", "de", "en", "3.1", "", 1),
            // older files of the same pair, and ones for Android or Nightly only
            record("model", "de", "en", "3.0", "", 99),
            record("vocab", "de", "en", "3.0", "", 99),
            record("model", "en", "de", "3.2", "env.appinfo.OS == 'Android'", 99),
            record("model", "en", "de", "3.1", "env.appinfo.OS != 'Android'", 30),
            record("vocab", "en", "de", "3.1", "", 3),
            record("model", "be", "en", "3.0a1", "env.channel == 'default' || env.channel == 'nightly'", 9),
        ]);
        assert_eq!(c.languages(), ["de", "en"]);
        assert_eq!(c.model_bytes("de", "en"), 23);
        assert_eq!(c.model_bytes("en", "de"), 33);
        assert!(c.route("be", "en").is_err());
    }

    #[test]
    fn pairs_without_english_go_through_it() {
        let c = catalog(vec![
            record("model", "de", "en", "3.1", "", 1),
            record("vocab", "de", "en", "3.1", "", 1),
            record("model", "en", "fr", "3.1", "", 1),
            record("vocab", "en", "fr", "3.1", "", 1),
        ]);
        assert_eq!(c.route("de", "fr").unwrap(), [("de".to_owned(), "en".to_owned()), ("en".to_owned(), "fr".to_owned())]);
        assert_eq!(c.route("de", "en").unwrap(), [("de".to_owned(), "en".to_owned())]);
    }

    #[test]
    fn pair_names_and_tags() {
        assert_eq!(split_pair("de-en"), Some(("de".into(), "en".into())));
        assert_eq!(split_pair("zh-Hans-en"), Some(("zh-Hans".into(), "en".into())));
        assert_eq!(split_pair("en-zh-Hant"), Some(("en".into(), "zh-Hant".into())));
        assert_eq!(split_pair("catalog.json"), None);
        for bad in ["", "../x", "de/en", "EN", "de-", "zh-Hans-x", "deutsch"] {
            assert!(!valid_tag(bad), "{bad}");
        }
        assert!(remove("..", "en").is_err());
    }

    #[test]
    fn detects_sentences() {
        assert_eq!(detect("The weather is nice today, and we are going for a walk.").as_deref(), Some("en"));
        assert_eq!(detect("Das Wetter ist heute schön, und wir gehen spazieren.").as_deref(), Some("de"));
        assert_eq!(detect("Il fait beau aujourd'hui, et nous allons nous promener.").as_deref(), Some("fr"));
        assert_eq!(detect("今天天气很好，我们去散步吧。").as_deref(), Some("zh-Hans"));
        assert_eq!(detect("這個時候我們會去學校。").as_deref(), Some("zh-Hant"));
    }
}

/// Against Mozilla's servers: the list, two downloads (about 50 MB), and translations
/// direct and through English. `KITE_DATA_DIR=<scratch> cargo test -p kite-core
/// translate::online -- --ignored --nocapture`
#[cfg(test)]
mod online {
    use super::*;

    #[test]
    #[ignore]
    fn downloads_and_translates() {
        let catalog = Catalog::fetch().expect("the list");
        assert!(catalog.languages().len() > 40, "{:?}", catalog.languages());
        for (s, t) in [("de", "en"), ("en", "fr")] {
            let missing = catalog.missing(s, t).unwrap();
            eprintln!("{s}-{t}: missing {missing:?}");
            let mut last = (0, 0);
            catalog.download(s, t, &mut |d, t| last = (d, t)).expect("download");
            eprintln!("{s}-{t}: progress ended at {last:?}");
            assert!(last.0 == last.1 && (missing.is_empty() || last.1 > 1_000_000));
            assert!(catalog.missing(s, t).unwrap().is_empty());
        }
        assert!(Catalog::saved().is_some());
        let mut translators = Translators::default();
        let start = Instant::now();
        let en = translators.translate("de", "en", "Das Wetter ist heute schön. Wir gehen im Park spazieren.").unwrap();
        eprintln!("de→en ({:?}): {en}", start.elapsed());
        assert!(en.to_lowercase().contains("weather") && en.to_lowercase().contains("park"), "{en}");
        let start = Instant::now();
        let fr = translators.translate("de", "fr", "Ich möchte bitte eine Tasse Kaffee.").unwrap();
        eprintln!("de→fr ({:?}): {fr}", start.elapsed());
        assert!(fr.to_lowercase().contains("café"), "{fr}");
        assert!(translators.translate("fr", "de", "Bonjour").is_err());
        let installed = installed();
        eprintln!("installed: {:?}", installed.iter().map(|m| (&m.src, &m.trg, m.bytes)).collect::<Vec<_>>());
        assert_eq!(installed.len(), 2);
        assert!(remove("en", "fr").unwrap());
        assert_eq!(super::installed().len(), 1);
    }
}
