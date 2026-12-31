//! Dangerous-site protection ("browsing.safeBrowsing"): page loads and
//! downloads are checked against lists of phishing and malware addresses.
//!
//! * "open": the malware-filter project's phishing and malware (URLhaus)
//!   lists, downloaded once a day; checks are local.
//! * "google": Google Safe Browsing's Update API (v4) with the user's API
//!   key. Kite keeps the lists of 4-byte SHA-256 prefixes locally (updated as
//!   often as Google allows, at least every 30 minutes); only when an
//!   address's hash starts with one of them does Kite ask Google for the full
//!   hashes with that prefix, to confirm. Full addresses are never sent.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU8, Ordering::Relaxed};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use serde_json::{json, Value};

use crate::webext::amo::sha256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Off = 0,
    Google = 1,
    Open = 2,
}

impl Mode {
    pub fn parse(s: &str) -> Mode {
        match s {
            "google" => Mode::Google,
            "open" => Mode::Open,
            _ => Mode::Off,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Threat {
    Phishing,
    Malware,
    Unwanted,
}

impl Threat {
    pub fn as_str(self) -> &'static str {
        match self {
            Threat::Phishing => "phishing",
            Threat::Malware => "malware",
            Threat::Unwanted => "unwanted",
        }
    }
    fn from_google(t: &str) -> Option<Threat> {
        match t {
            "SOCIAL_ENGINEERING" => Some(Threat::Phishing),
            "MALWARE" | "POTENTIALLY_HARMFUL_APPLICATION" => Some(Threat::Malware),
            "UNWANTED_SOFTWARE" => Some(Threat::Unwanted),
            _ => None,
        }
    }
}

// ---- open lists ---------------------------------------------------------------

pub const OPEN_LISTS: [(&str, Threat); 2] = [
    ("https://malware-filter.gitlab.io/malware-filter/phishing-filter.txt", Threat::Phishing),
    ("https://malware-filter.gitlab.io/malware-filter/urlhaus-filter-online.txt", Threat::Malware),
];
const OPEN_MAX_AGE: Duration = Duration::from_secs(24 * 3600);

/// Entries of the open lists: whole hosts (and their subdomains), or
/// addresses under a host (`host/path…`).
#[derive(Default)]
pub struct OpenLists {
    hosts: HashMap<String, Threat>,
    paths: HashMap<String, Vec<(String, Threat)>>,
}

impl OpenLists {
    /// Add a list in the malware-filter format: comments start with `!`;
    /// entries are `host`, `host/path` or `||host/path^$all`.
    pub fn add(&mut self, text: &str, threat: Threat) {
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('!') || line.starts_with('#') {
                continue;
            }
            // (The phishing list has addresses with "&amp;" for "&", as taken
            // from web pages: an address never has it, so they'd never match.)
            let line = line.replace("&amp;", "&");
            let entry = line.trim_start_matches("||");
            let entry = entry.split('$').next().unwrap_or("").trim_end_matches('^');
            if entry.is_empty() {
                continue;
            }
            match entry.split_once('/') {
                None => {
                    self.hosts.insert(entry.to_ascii_lowercase(), threat);
                }
                Some((host, path)) => self.paths.entry(host.to_ascii_lowercase()).or_default().push((format!("/{path}"), threat)),
            }
        }
    }

    pub fn len(&self) -> usize {
        self.hosts.len() + self.paths.values().map(Vec::len).sum::<usize>()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn check(&self, url: &url::Url) -> Option<Threat> {
        self.matching_entry(url).map(|(_, t)| t)
    }

    /// The entry an address matches (as listed: `host` or `host/path`).
    pub fn matching_entry(&self, url: &url::Url) -> Option<(String, Threat)> {
        let host = url.host_str()?.trim_end_matches('.').to_ascii_lowercase();
        // The host and its parent domains.
        let mut h = host.as_str();
        loop {
            if let Some(t) = self.hosts.get(h) {
                return Some((h.to_owned(), *t));
            }
            match h.split_once('.') {
                Some((_, parent)) if parent.contains('.') => h = parent,
                _ => break,
            }
        }
        let rest = match url.query() {
            Some(q) => format!("{}?{q}", url.path()),
            None => url.path().to_owned(),
        };
        self.paths.get(&host)?.iter().find(|(p, _)| rest.starts_with(p.as_str())).map(|(p, t)| (format!("{host}{p}"), *t))
    }

    /// All entries, sorted (for debugging, `kite --debug`).
    pub fn entries(&self) -> Vec<(String, Threat)> {
        let mut out: Vec<(String, Threat)> = self.hosts.iter().map(|(h, t)| (h.clone(), *t)).collect();
        for (host, paths) in &self.paths {
            out.extend(paths.iter().map(|(p, t)| (format!("{host}{p}"), *t)));
        }
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }
}

// ---- Google Safe Browsing (Update API v4) ------------------------------------

const GOOGLE_API: &str = "https://safebrowsing.googleapis.com/v4";
const GOOGLE_LISTS: [&str; 3] = ["MALWARE", "SOCIAL_ENGINEERING", "UNWANTED_SOFTWARE"];
const GOOGLE_MIN_WAIT: Duration = Duration::from_secs(30 * 60);

/// One of Google's lists: its client state and sorted hash prefixes.
#[derive(Default, Clone)]
struct PrefixList {
    state: String,
    prefixes: Vec<Vec<u8>>,
}

impl PrefixList {
    fn sizes(&self) -> Vec<usize> {
        let mut s: Vec<usize> = self.prefixes.iter().map(Vec::len).collect();
        s.sort_unstable();
        s.dedup();
        s
    }
    fn matching(&self, hash: &[u8; 32]) -> Vec<Vec<u8>> {
        let mut out = vec![];
        for n in self.sizes() {
            let p = &hash[..n];
            if self.prefixes.binary_search_by(|x| x.as_slice().cmp(p)).is_ok() {
                out.push(p.to_vec());
            }
        }
        out
    }
    /// (The usual prefixes are 4 bytes long, a few longer: "more" has those of each other size.)
    fn to_json(&self) -> Value {
        let of = |size: usize| {
            let bytes: Vec<u8> = self.prefixes.iter().filter(|p| p.len() == size).flatten().copied().collect();
            base64::engine::general_purpose::STANDARD.encode(bytes)
        };
        let sizes = self.sizes();
        let first = sizes.first().copied().unwrap_or(4);
        let more: Vec<Value> = sizes.iter().skip(1).map(|size| json!({"prefixSize": size, "prefixes": of(*size)})).collect();
        json!({"state": self.state, "prefixSize": first, "prefixes": of(first), "more": more})
    }

    fn from_json(v: &Value) -> Self {
        let mut prefixes = vec![];
        for part in std::iter::once(v).chain(v["more"].as_array().into_iter().flatten()) {
            let size = part["prefixSize"].as_u64().unwrap_or(4) as usize;
            let bytes = base64::engine::general_purpose::STANDARD.decode(part["prefixes"].as_str().unwrap_or("")).unwrap_or_default();
            if size > 0 {
                prefixes.extend(bytes.chunks_exact(size).map(<[u8]>::to_vec));
            }
        }
        prefixes.sort_unstable();
        PrefixList { state: v["state"].as_str().unwrap_or("").to_owned(), prefixes }
    }

    /// Apply one list update from the API; false if its checksum didn't
    /// match (the list then starts over with a full update).
    fn apply(&mut self, update: &Value) -> bool {
        if update["responseType"].as_str() == Some("FULL_UPDATE") {
            self.prefixes.clear();
        }
        // Removals are indices into the list before this update's additions.
        let mut remove: Vec<usize> = vec![];
        for r in update["removals"].as_array().into_iter().flatten() {
            for i in r["rawIndices"]["indices"].as_array().into_iter().flatten() {
                if let Some(i) = i.as_u64() {
                    remove.push(i as usize);
                }
            }
        }
        if !remove.is_empty() {
            let remove: HashSet<usize> = remove.into_iter().collect();
            self.prefixes = std::mem::take(&mut self.prefixes).into_iter().enumerate().filter(|(i, _)| !remove.contains(i)).map(|(_, p)| p).collect();
        }
        for a in update["additions"].as_array().into_iter().flatten() {
            let size = a["rawHashes"]["prefixSize"].as_u64().unwrap_or(4) as usize;
            let Some(raw) = a["rawHashes"]["rawHashes"].as_str() else { continue };
            let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(raw) else { continue };
            if size == 0 {
                continue;
            }
            self.prefixes.extend(bytes.chunks_exact(size).map(<[u8]>::to_vec));
        }
        self.prefixes.sort_unstable();
        self.prefixes.dedup();
        self.state = update["newClientState"].as_str().unwrap_or_default().to_owned();
        if let Some(expected) = update["checksum"]["sha256"].as_str() {
            let all: Vec<u8> = self.prefixes.concat();
            let got = base64::engine::general_purpose::STANDARD.encode(sha256(&all));
            if got != expected {
                log::warn!("safebrowsing: checksum mismatch, the list starts over");
                self.prefixes.clear();
                self.state.clear();
                return false;
            }
        }
        true
    }
}

/// Google's canonical form of an address: (host, path, query), as the
/// Safe Browsing API specifies (fragment dropped, repeatedly unescaped,
/// host lowercased without stray dots, path with `.`/`..` and `//` resolved).
pub fn canonicalize(url: &str) -> Option<(String, String, Option<String>)> {
    let cleaned: String = url.trim().chars().filter(|c| !matches!(c, '\t' | '\r' | '\n')).collect();
    let cleaned = cleaned.split('#').next().unwrap_or("");
    // (Taken apart first, and each part unescaped by itself: of an address unescaped as a
    // whole, "%23" would begin its fragment, and what the parser escapes would be escaped
    // once more.)
    let parsed = url::Url::parse(cleaned).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    let unescape = |s: &str| -> Vec<u8> {
        let mut bytes = s.as_bytes().to_vec();
        for _ in 0..10 {
            let next: Vec<u8> = percent_encoding::percent_decode(&bytes).collect();
            if next == bytes {
                break;
            }
            bytes = next;
        }
        bytes
    };
    let escape = |s: &[u8]| -> String {
        s.iter().map(|b| if *b <= 32 || *b >= 127 || matches!(b, b'#' | b'%') { format!("%{b:02X}") } else { (*b as char).to_string() }).collect()
    };
    let mut host = parsed.host_str()?.to_ascii_lowercase();
    while host.contains("..") {
        host = host.replace("..", ".");
    }
    let path = unescape(parsed.path());
    let mut kept: Vec<&[u8]> = vec![];
    let steps: Vec<&[u8]> = path.split(|b| *b == b'/').collect();
    for step in &steps {
        match *step {
            b"" | b"." => {}
            b".." => {
                kept.pop();
            }
            name => kept.push(name),
        }
    }
    let mut path = b"/".to_vec();
    path.extend(kept.join(&b'/'));
    if !kept.is_empty() && steps.last().is_some_and(|last| matches!(*last, b"" | b"." | b"..")) {
        path.push(b'/');
    }
    Some((escape(host.trim_matches('.').as_bytes()), escape(&path), parsed.query().map(|q| escape(&unescape(q)))))
}

/// The host/path combinations of an address that Safe Browsing hashes: the
/// host and up to four parent domains, times the path with and without its
/// query and up to four of its leading directories.
pub fn expressions(url: &str) -> Vec<String> {
    let Some((host, path, query)) = canonicalize(url) else { return vec![] };
    let mut hosts = vec![host.clone()];
    if host.parse::<std::net::IpAddr>().is_err() && !host.starts_with('[') {
        let parts: Vec<&str> = host.split('.').collect();
        let start = parts.len().saturating_sub(5).max(1);
        for i in start..parts.len().saturating_sub(1) {
            hosts.push(parts[i..].join("."));
        }
    }
    let mut paths = vec![];
    if let Some(q) = &query {
        paths.push(format!("{path}?{q}"));
    }
    paths.push(path.clone());
    paths.push("/".to_owned());
    let dirs: Vec<&str> = path.trim_start_matches('/').split('/').collect();
    let mut prefix = String::from("/");
    for d in dirs.iter().take(dirs.len().saturating_sub(1)).take(3) {
        prefix.push_str(d);
        prefix.push('/');
        paths.push(prefix.clone());
    }
    let mut seen = HashSet::new();
    let mut out = vec![];
    for h in &hosts {
        for p in &paths {
            let e = format!("{h}{p}");
            if seen.insert(e.clone()) {
                out.push(e);
            }
        }
    }
    out
}

type GoogleLists = HashMap<String, PrefixList>;

#[derive(Default)]
struct Cache {
    /// Confirmed full hashes, until they expire.
    positive: HashMap<[u8; 32], (Threat, Instant)>,
    /// Prefixes Google said are clean, until they expire.
    negative: HashMap<Vec<u8>, Instant>,
}

// ---- the checker ----------------------------------------------------------------

pub struct SafeBrowsing {
    dir: PathBuf,
    mode: AtomicU8,
    key: RwLock<String>,
    open: RwLock<OpenLists>,
    /// (Put in place whole: an update takes a while, and page loads are checked meanwhile.)
    google: RwLock<Arc<GoogleLists>>,
    /// When Google lets Kite ask for updates again.
    next_update: Mutex<Option<SystemTime>>,
    cache: Mutex<Cache>,
    /// Hosts the user chose to visit anyway this session.
    allowed: Mutex<HashSet<String>>,
    /// The last update's outcome, for Settings.
    status: Mutex<String>,
}

impl SafeBrowsing {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            mode: AtomicU8::new(0),
            key: RwLock::default(),
            open: RwLock::default(),
            google: RwLock::default(),
            next_update: Mutex::default(),
            cache: Mutex::default(),
            allowed: Mutex::default(),
            status: Mutex::new(String::new()),
        }
    }

    pub fn mode(&self) -> Mode {
        match self.mode.load(Relaxed) {
            1 => Mode::Google,
            2 => Mode::Open,
            _ => Mode::Off,
        }
    }

    pub fn configure(&self, mode: Mode, key: &str) {
        self.mode.store(mode as u8, Relaxed);
        let mut held = self.key.write().unwrap_or_else(|e| e.into_inner());
        if *held != key.trim() {
            *held = key.trim().to_owned();
            // (Another key is tried at once, however long the last one was to wait.)
            *self.next_update.lock().unwrap_or_else(|e| e.into_inner()) = None;
        }
    }

    fn google(&self) -> Arc<GoogleLists> {
        self.google.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn status(&self) -> String {
        self.status.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn set_status(&self, s: String) {
        *self.status.lock().unwrap_or_else(|e| e.into_inner()) = s;
    }

    /// Load the lists saved by earlier runs (fast; at startup).
    pub fn load_cached(&self) {
        let _ = std::fs::create_dir_all(&self.dir);
        let mut open = OpenLists::default();
        for (url, threat) in OPEN_LISTS {
            if let Ok(text) = std::fs::read_to_string(crate::adblock::list_path(&self.dir, url)) {
                open.add(&text, threat);
            }
        }
        *self.open.write().unwrap_or_else(|e| e.into_inner()) = open;
        if let Ok(text) = std::fs::read_to_string(self.dir.join("google.json")) {
            if let Ok(v) = serde_json::from_str::<Value>(&text) {
                let lists = v["lists"].as_object().into_iter().flatten().map(|(name, l)| (name.clone(), PrefixList::from_json(l))).collect();
                *self.google.write().unwrap_or_else(|e| e.into_inner()) = Arc::new(lists);
                *self.next_update.lock().unwrap_or_else(|e| e.into_inner()) = v["nextUpdate"].as_u64().map(|s| UNIX_EPOCH + Duration::from_secs(s));
            }
        }
    }

    fn save_google(&self, lists: &GoogleLists, next: SystemTime) {
        let lists: serde_json::Map<String, Value> = lists.iter().map(|(name, l)| (name.clone(), l.to_json())).collect();
        let next = next.duration_since(UNIX_EPOCH).ok().map(|d| d.as_secs());
        let _ = crate::util::write_atomic(&self.dir.join("google.json"), json!({"lists": lists, "nextUpdate": next}).to_string().as_bytes());
    }

    /// Bring the lists of the current mode up to date (blocking: on a worker
    /// thread). Returns how long until the next update is due.
    pub fn update(&self) -> Duration {
        match self.mode() {
            Mode::Off => Duration::from_secs(3600),
            Mode::Open => self.update_open(),
            Mode::Google => self.update_google(),
        }
    }

    fn update_open(&self) -> Duration {
        let mut open = OpenLists::default();
        let mut errors = vec![];
        let mut news = false;
        for (url, _) in OPEN_LISTS {
            let path = crate::adblock::list_path(&self.dir, url);
            let stale = std::fs::metadata(&path).and_then(|m| m.modified()).map(|t| t.elapsed().unwrap_or_default() > OPEN_MAX_AGE).unwrap_or(true);
            if stale {
                match crate::adblock::fetch_list(url) {
                    Ok(body) => {
                        let _ = crate::util::write_atomic(&path, body.as_bytes());
                        news = true;
                    }
                    Err(e) => errors.push(format!("{url}: {e}")),
                }
            }
        }
        let mut n = self.open.read().unwrap_or_else(|e| e.into_inner()).len();
        // (Read when there is something new to read, not each hour.)
        if news || n == 0 {
            for (url, threat) in OPEN_LISTS {
                if let Ok(text) = std::fs::read_to_string(crate::adblock::list_path(&self.dir, url)) {
                    open.add(&text, threat);
                }
            }
            n = open.len();
            *self.open.write().unwrap_or_else(|e| e.into_inner()) = open;
        }
        self.set_status(if errors.is_empty() { format!("{n} dangerous addresses known") } else { format!("Update failed: {}", errors.join("; ")) });
        Duration::from_secs(3600)
    }

    fn update_google(&self) -> Duration {
        let key = self.key.read().unwrap_or_else(|e| e.into_inner()).clone();
        if key.is_empty() {
            self.set_status("An API key is needed".into());
            return Duration::from_secs(3600);
        }
        let next = *self.next_update.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(wait) = next.and_then(|t| t.duration_since(SystemTime::now()).ok()) {
            return wait;
        }
        let mut lists = (*self.google()).clone();
        let states: Vec<(String, String)> = GOOGLE_LISTS.iter().map(|l| (l.to_string(), lists.get(*l).map(|x| x.state.clone()).unwrap_or_default())).collect();
        let body = json!({
            "client": {"clientId": "kite", "clientVersion": env!("CARGO_PKG_VERSION")},
            "listUpdateRequests": states.iter().map(|(l, state)| json!({
                "threatType": l, "platformType": "ANY_PLATFORM", "threatEntryType": "URL", "state": state,
                "constraints": {"supportedCompressions": ["RAW"]},
            })).collect::<Vec<_>>(),
        });
        let reply = post(&format!("{GOOGLE_API}/threatListUpdates:fetch?key={key}"), &body, Duration::from_secs(30));
        let wait = match reply {
            Ok(v) => {
                for u in v["listUpdateResponses"].as_array().into_iter().flatten() {
                    let name = u["threatType"].as_str().unwrap_or("").to_owned();
                    lists.entry(name).or_default().apply(u);
                }
                let wait = parse_duration(v["minimumWaitDuration"].as_str()).unwrap_or(GOOGLE_MIN_WAIT).max(GOOGLE_MIN_WAIT);
                let n: usize = lists.values().map(|l| l.prefixes.len()).sum();
                self.set_status(format!("{n} hash prefixes"));
                wait
            }
            Err(e) => {
                self.set_status(format!("Update failed: {e}"));
                GOOGLE_MIN_WAIT
            }
        };
        let next = SystemTime::now() + wait;
        self.save_google(&lists, next);
        *self.google.write().unwrap_or_else(|e| e.into_inner()) = Arc::new(lists);
        // (Not if the key was changed meanwhile: what this one is to wait isn't the new one's.)
        if *self.key.read().unwrap_or_else(|e| e.into_inner()) == key {
            *self.next_update.lock().unwrap_or_else(|e| e.into_inner()) = Some(next);
        }
        wait
    }

    pub fn allow(&self, host: &str) {
        self.allowed.lock().unwrap_or_else(|e| e.into_inner()).insert(host.to_ascii_lowercase());
    }

    /// The threat a page load or download of `url` is known for, if any.
    /// (Google mode asks Google only when a hash prefix matches; that call
    /// waits at most 1.5 s.)
    pub fn check(&self, url: &str) -> Option<Threat> {
        let mode = self.mode();
        if mode == Mode::Off || !(url.starts_with("http:") || url.starts_with("https:")) {
            return None;
        }
        let parsed = url::Url::parse(url).ok()?;
        if self.allowed.lock().unwrap_or_else(|e| e.into_inner()).contains(&parsed.host_str()?.to_ascii_lowercase()) {
            return None;
        }
        match mode {
            Mode::Open => self.open.read().unwrap_or_else(|e| e.into_inner()).check(&parsed),
            Mode::Google => self.check_google(url),
            Mode::Off => None,
        }
    }

    /// What the active mode checks against, for debugging (`kite --debug`):
    /// entries containing `filter` (no case), `limit` of them from `offset`, and
    /// how many there are. Each is (list, entry, threat if the list says):
    /// open lists' hosts and addresses, Google's hash prefixes in hex.
    pub fn debug_entries(&self, filter: &str, offset: usize, limit: usize) -> (usize, Vec<(String, String, String)>) {
        let filter = filter.trim().to_ascii_lowercase();
        let mut total = 0;
        let mut page = vec![];
        let mut take = |list: &str, entry: String, threat: &str| {
            if total >= offset && page.len() < limit {
                page.push((list.to_owned(), entry, threat.to_owned()));
            }
            total += 1;
        };
        match self.mode() {
            Mode::Off => {}
            Mode::Open => {
                for (entry, threat) in self.open.read().unwrap_or_else(|e| e.into_inner()).entries() {
                    if filter.is_empty() || entry.contains(&filter) {
                        take("open lists", entry, threat.as_str());
                    }
                }
            }
            Mode::Google => {
                let lists = self.google();
                let mut names: Vec<&String> = lists.keys().collect();
                names.sort();
                for name in names {
                    let threat = Threat::from_google(name).map(|t| t.as_str()).unwrap_or("");
                    for p in &lists[name].prefixes {
                        let hex: String = p.iter().map(|b| format!("{b:02x}")).collect();
                        if filter.is_empty() || hex.contains(&filter) {
                            take(name, hex, threat);
                        }
                    }
                }
            }
        }
        (total, page)
    }

    /// How an address would be checked, from what's stored here only (Google
    /// isn't asked): for debugging, `kite --debug`.
    pub fn debug_explain(&self, url: &str) -> Value {
        let parsed = url::Url::parse(url.trim()).ok().filter(|u| matches!(u.scheme(), "http" | "https"));
        let Some(parsed) = parsed else { return json!({"error": "not an http(s) address"}) };
        let host = parsed.host_str().unwrap_or("").to_ascii_lowercase();
        let allowed = self.allowed.lock().unwrap_or_else(|e| e.into_inner()).contains(&host);
        match self.mode() {
            Mode::Off => json!({"mode": "off"}),
            Mode::Open => {
                let found = self.open.read().unwrap_or_else(|e| e.into_inner()).matching_entry(&parsed);
                json!({"mode": "open", "allowed": allowed, "entry": found.as_ref().map(|(e, _)| e), "threat": found.map(|(_, t)| t.as_str())})
            }
            Mode::Google => {
                let lists = self.google();
                let cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
                let now = Instant::now();
                let hex = |b: &[u8]| b.iter().map(|b| format!("{b:02x}")).collect::<String>();
                let exprs: Vec<Value> = expressions(url.trim())
                    .into_iter()
                    .map(|e| {
                        let h = sha256(e.as_bytes());
                        let mut matches = vec![];
                        let mut names: Vec<&String> = lists.keys().collect();
                        names.sort();
                        for name in names {
                            for p in lists[name].matching(&h) {
                                let clean = cache.negative.get(&p).is_some_and(|until| *until > now);
                                matches.push(json!({"list": name, "prefix": hex(&p), "knownClean": clean}));
                            }
                        }
                        let confirmed = cache.positive.get(&h).filter(|(_, until)| *until > now).map(|(t, _)| t.as_str());
                        json!({"expression": e, "hash": hex(&h), "matches": matches, "confirmed": confirmed})
                    })
                    .collect();
                json!({"mode": "google", "allowed": allowed, "expressions": exprs})
            }
        }
    }

    fn check_google(&self, url: &str) -> Option<Threat> {
        let hashes: Vec<[u8; 32]> = expressions(url).iter().map(|e| sha256(e.as_bytes())).collect();
        // Local prefix matches, and what the cache already knows.
        let mut ask: Vec<Vec<u8>> = vec![];
        let lists = self.google();
        {
            let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
            let now = Instant::now();
            cache.positive.retain(|_, (_, until)| *until > now);
            cache.negative.retain(|_, until| *until > now);
            for h in &hashes {
                if let Some((t, _)) = cache.positive.get(h) {
                    return Some(*t);
                }
                for l in lists.values() {
                    for p in l.matching(h) {
                        if !cache.negative.contains_key(&p) && !ask.contains(&p) {
                            ask.push(p);
                        }
                    }
                }
            }
        }
        if ask.is_empty() {
            return None;
        }
        let key = self.key.read().unwrap_or_else(|e| e.into_inner()).clone();
        let states: Vec<String> = lists.values().map(|l| l.state.clone()).collect();
        let body = json!({
            "client": {"clientId": "kite", "clientVersion": env!("CARGO_PKG_VERSION")},
            "clientStates": states,
            "threatInfo": {
                "threatTypes": GOOGLE_LISTS, "platformTypes": ["ANY_PLATFORM"], "threatEntryTypes": ["URL"],
                "threatEntries": ask.iter().map(|p| json!({"hash": base64::engine::general_purpose::STANDARD.encode(p)})).collect::<Vec<_>>(),
            },
        });
        let reply = match post(&format!("{GOOGLE_API}/fullHashes:find?key={key}"), &body, Duration::from_millis(1500)) {
            Ok(v) => v,
            Err(e) => {
                log::warn!("safebrowsing: full hash lookup failed: {e}");
                return None;
            }
        };
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        let mut found = None;
        for m in reply["matches"].as_array().into_iter().flatten() {
            let Some(threat) = Threat::from_google(m["threatType"].as_str().unwrap_or("")) else { continue };
            let Ok(full) = base64::engine::general_purpose::STANDARD.decode(m["threat"]["hash"].as_str().unwrap_or("")) else { continue };
            let Ok(full): Result<[u8; 32], _> = full.try_into() else { continue };
            let ttl = parse_duration(m["cacheDuration"].as_str()).unwrap_or(Duration::from_secs(300));
            cache.positive.insert(full, (threat, now + ttl));
            if hashes.contains(&full) && found.is_none() {
                found = Some(threat);
            }
        }
        if found.is_none() {
            let ttl = parse_duration(reply["negativeCacheDuration"].as_str()).unwrap_or(Duration::from_secs(300));
            for p in ask {
                cache.negative.insert(p, now + ttl);
            }
        }
        found
    }
}

/// Google's durations: "1800.5s". At most a day: a reply's "inf", NaN or a
/// huge number would panic in Duration or overflow `Instant + ttl`.
fn parse_duration(s: Option<&str>) -> Option<Duration> {
    let secs: f64 = s?.trim_end_matches('s').parse().ok()?;
    if !secs.is_finite() {
        return None;
    }
    Some(Duration::from_secs_f64(secs.clamp(0.0, 86_400.0)))
}

fn post(url: &str, body: &Value, timeout: Duration) -> anyhow::Result<Value> {
    let agent: ureq::Agent = crate::net::config().timeout_global(Some(timeout)).http_status_as_error(false).build().into();
    let mut resp = agent.post(url).header("Content-Type", "application/json").send(body.to_string())?;
    let status = resp.status();
    let text = resp.body_mut().with_config().limit(64 * 1024 * 1024).read_to_string()?;
    if !status.is_success() {
        let msg =
            serde_json::from_str::<Value>(&text).ok().and_then(|v| v["error"]["message"].as_str().map(str::to_owned)).unwrap_or_else(|| status.to_string());
        anyhow::bail!("{msg}");
    }
    Ok(serde_json::from_str(&text)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escaped_ampersands_in_a_list_match_real_addresses() {
        let mut l = OpenLists::default();
        l.add("||0.gravatar.example/avatar/abc?s=96&amp;d=identicon&amp;r=G^$all\n", Threat::Phishing);
        let u = url::Url::parse("https://0.gravatar.example/avatar/abc?s=96&d=identicon&r=G").unwrap();
        assert_eq!(l.check(&u), Some(Threat::Phishing));
    }

    #[test]
    fn debugging_lists_entries_and_explains_a_check() {
        let sb = SafeBrowsing::new(std::env::temp_dir());
        assert_eq!(sb.debug_entries("", 0, 10).0, 0, "off: nothing");
        sb.mode.store(2, Relaxed);
        sb.open.write().unwrap_or_else(|e| e.into_inner()).add(
            "evil.example
files.example.org/bad/tool.exe
phish.test
",
            Threat::Malware,
        );
        let (total, page) = sb.debug_entries("", 0, 2);
        assert_eq!(total, 3);
        assert_eq!(page.iter().map(|e| e.1.as_str()).collect::<Vec<_>>(), ["evil.example", "files.example.org/bad/tool.exe"], "sorted, paged");
        assert_eq!(sb.debug_entries("PHISH", 0, 10).1[0].1, "phish.test", "filtered, any case");
        assert_eq!(sb.debug_entries("", 2, 10).1.len(), 1, "from an offset");
        let e = sb.debug_explain("https://www.evil.example/login");
        assert_eq!((e["entry"].as_str(), e["threat"].as_str()), (Some("evil.example"), Some("malware")));
        assert_eq!(sb.debug_explain("https://files.example.org/bad/tool.exe?x")["entry"], "files.example.org/bad/tool.exe");
        assert!(sb.debug_explain("https://fine.example/")["entry"].is_null());
        assert!(sb.debug_explain("ftp://x")["error"].is_string());

        sb.mode.store(1, Relaxed);
        let h = sha256(b"evil.example/");
        // (Kept sorted, as updates leave them.)
        let mut prefixes = vec![h[..4].to_vec(), vec![0, 1, 2, 3]];
        prefixes.sort();
        *sb.google.write().unwrap_or_else(|e| e.into_inner()) = Arc::new([("MALWARE".into(), PrefixList { state: String::new(), prefixes })].into());
        let (total, page) = sb.debug_entries("", 0, 10);
        assert_eq!(total, 2);
        assert_eq!(page[0], ("MALWARE".to_owned(), "00010203".to_owned(), "malware".to_owned()));
        let e = sb.debug_explain("https://evil.example/");
        let hit = e["expressions"].as_array().unwrap().iter().find(|x| x["expression"] == "evil.example/").unwrap();
        assert_eq!(hit["matches"][0]["list"], "MALWARE");
        assert_eq!(hit["matches"][0]["prefix"].as_str().unwrap().len(), 8);
    }

    #[test]
    fn open_lists_match_hosts_and_paths() {
        let mut l = OpenLists::default();
        l.add("! Title: test\nevil.example\n1.2.3.4\n||files.example.org/bad/tool.exe^$all\n", Threat::Malware);
        l.add("phish.test\n", Threat::Phishing);
        let u = |s: &str| url::Url::parse(s).unwrap();
        assert_eq!(l.check(&u("https://evil.example/login")), Some(Threat::Malware));
        assert_eq!(l.check(&u("https://www.evil.example/")), Some(Threat::Malware));
        assert_eq!(l.check(&u("http://1.2.3.4/x")), Some(Threat::Malware));
        assert_eq!(l.check(&u("https://files.example.org/bad/tool.exe")), Some(Threat::Malware));
        assert_eq!(l.check(&u("https://files.example.org/good.exe")), None);
        assert_eq!(l.check(&u("https://phish.test/")), Some(Threat::Phishing));
        assert_eq!(l.check(&u("https://example.org/")), None);
        assert_eq!(l.len(), 4);
    }

    // Examples from Google's Safe Browsing API documentation.
    #[test]
    fn canonical_forms() {
        let c = |u: &str| canonicalize(u).map(|(h, p, q)| format!("{h}{p}{}", q.map(|q| format!("?{q}")).unwrap_or_default()));
        assert_eq!(c("http://host/%25%32%35").as_deref(), Some("host/%25"));
        assert_eq!(c("http://host/%25%32%35%25%32%35").as_deref(), Some("host/%25%25"));
        assert_eq!(c("http://www.google.com/blah/..").as_deref(), Some("www.google.com/"));
        assert_eq!(c("http://www.GOOgle.com/").as_deref(), Some("www.google.com/"));
        assert_eq!(c("http://www.google.com.../").as_deref(), Some("www.google.com/"));
        assert_eq!(c("http://www.google.com/foo\tbar\rbaz\n2").as_deref(), Some("www.google.com/foobarbaz2"));
        assert_eq!(c("http://www.google.com/q?r?").as_deref(), Some("www.google.com/q?r?"));
        assert_eq!(c("http://www.evil.com/blah#frag").as_deref(), Some("www.evil.com/blah"));
        assert_eq!(c("http://3279880203/blah").as_deref(), Some("195.127.0.11/blah"));
        assert_eq!(c("http://host.com//twoslashes?more//slashes").as_deref(), Some("host.com/twoslashes?more//slashes"));
        assert_eq!(c("http://host.com/ab%23cd").as_deref(), Some("host.com/ab%23cd"));
        assert_eq!(c("http://host/%2525252525252525").as_deref(), Some("host/%25"));
        assert_eq!(c("http://host/asdf%25%32%35asd").as_deref(), Some("host/asdf%25asd"));
        assert_eq!(c("http://195.127.0.11/uploads/%20%20/.verify/").as_deref(), Some("195.127.0.11/uploads/%20%20/.verify/"));
        assert_eq!(c("http://host/caf%C3%A9?q=%C3%A9").as_deref(), Some("host/caf%C3%A9?q=%C3%A9"));
        assert_eq!(c("http://host/café%22").as_deref(), Some("host/caf%C3%A9\""));
        assert_eq!(c("http://host/a/%252e%252e/b/").as_deref(), Some("host/b/"));
        assert_eq!(c("http://www.google.com/q?").as_deref(), Some("www.google.com/q?"));
        assert_eq!(c("  http://notrailingslash.com ").as_deref(), Some("notrailingslash.com/"));
    }

    #[test]
    fn expressions_like_the_spec() {
        let e = expressions("http://a.b.c/1/2.html?param=1");
        for want in ["a.b.c/1/2.html?param=1", "a.b.c/1/2.html", "a.b.c/", "a.b.c/1/", "b.c/1/2.html?param=1", "b.c/1/2.html", "b.c/", "b.c/1/"] {
            assert!(e.contains(&want.to_owned()), "{want} missing in {e:?}");
        }
        assert_eq!(e.len(), 8);
        let e = expressions("http://a.b.c.d.e.f.g/1.html");
        assert!(e.contains(&"a.b.c.d.e.f.g/1.html".to_owned()) && e.contains(&"c.d.e.f.g/1.html".to_owned()) && !e.contains(&"b.c.d.e.f.g/1.html".to_owned()));
        assert!(expressions("http://1.2.3.4/1/").contains(&"1.2.3.4/1/".to_owned()));
    }

    #[test]
    fn prefix_updates_removals_and_checksum() {
        let b64 = |b: &[u8]| base64::engine::general_purpose::STANDARD.encode(b);
        let mut l = PrefixList::default();
        let raw: Vec<u8> = [&b"aaaa"[..], b"cccc", b"bbbb"].concat();
        let sorted: Vec<u8> = [&b"aaaa"[..], b"bbbb", b"cccc"].concat();
        assert!(l.apply(&json!({"responseType": "FULL_UPDATE", "additions": [{"compressionType": "RAW", "rawHashes": {"prefixSize": 4, "rawHashes": b64(&raw)}}], "newClientState": "s1", "checksum": {"sha256": b64(&sha256(&sorted))}})));
        assert_eq!(l.prefixes.len(), 3);
        // Remove "bbbb" (index 1), add "dddd".
        let after: Vec<u8> = [&b"aaaa"[..], b"cccc", b"dddd"].concat();
        assert!(l.apply(&json!({"responseType": "PARTIAL_UPDATE", "removals": [{"rawIndices": {"indices": [1]}}], "additions": [{"rawHashes": {"prefixSize": 4, "rawHashes": b64(b"dddd")}}], "newClientState": "s2", "checksum": {"sha256": b64(&sha256(&after))}})));
        assert_eq!(l.prefixes, vec![b"aaaa".to_vec(), b"cccc".to_vec(), b"dddd".to_vec()]);
        assert_eq!(l.state, "s2");
        let mut h = [0u8; 32];
        h[..4].copy_from_slice(b"cccc");
        assert_eq!(l.matching(&h), vec![b"cccc".to_vec()]);
        // A wrong checksum: the list starts over.
        assert!(!l.apply(&json!({"responseType": "PARTIAL_UPDATE", "newClientState": "s3", "checksum": {"sha256": b64(&[0u8; 32])}})));
        assert!(l.prefixes.is_empty() && l.state.is_empty());
    }

    #[test]
    fn prefixes_of_every_size_are_kept() {
        let mut prefixes = vec![b"bbbb".to_vec(), b"aaaaaa".to_vec(), b"cccc".to_vec(), vec![7; 32]];
        prefixes.sort();
        let l = PrefixList { state: "s".into(), prefixes };
        let back = PrefixList::from_json(&l.to_json());
        assert_eq!((back.state, back.prefixes), (l.state.clone(), l.prefixes.clone()));
        // (As an earlier Kite wrote it.)
        assert_eq!(PrefixList::from_json(&json!({"state": "s", "prefixSize": 4, "prefixes": "YWFhYQ=="})).prefixes, [b"aaaa".to_vec()]);
    }

    #[test]
    fn another_key_is_tried_at_once() {
        let sb = SafeBrowsing::new(std::env::temp_dir());
        let soon = Some(SystemTime::now() + Duration::from_secs(1800));
        sb.configure(Mode::Google, "wrong");
        *sb.next_update.lock().unwrap() = soon;
        sb.configure(Mode::Google, " wrong ");
        assert_eq!(*sb.next_update.lock().unwrap(), soon, "the same one");
        sb.configure(Mode::Google, "right");
        assert_eq!(*sb.next_update.lock().unwrap(), None);
    }

    #[test]
    fn durations() {
        assert_eq!(parse_duration(Some("1800s")), Some(Duration::from_secs(1800)));
        assert_eq!(parse_duration(Some("300.5s")), Some(Duration::from_secs_f64(300.5)));
        assert_eq!(parse_duration(None), None);
        assert_eq!(parse_duration(Some("infs")), None);
        assert_eq!(parse_duration(Some("NaNs")), None);
        assert_eq!(parse_duration(Some("1e300s")), Some(Duration::from_secs(86_400)));
        assert_eq!(parse_duration(Some("-5s")), Some(Duration::ZERO));
    }
}
