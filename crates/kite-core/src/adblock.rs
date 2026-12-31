//! Content blocking (Falkon's AdBlock), backed by Brave's `adblock` engine.
//!
//! Subscriptions are plain ABP/uBO filter lists downloaded into
//! `<profile>/adblock/`. The engine is rebuilt on a worker thread and swapped
//! in atomically, so lookups from the network interceptor never wait on I/O.

use crate::filter_syntax;
use crate::html_filters::HtmlFilters;
use adblock::lists::{FilterSet, ParseOptions};
use adblock::request::Request;
use adblock::resources::{PermissionMask, Resource};
use adblock::Engine;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Subscription {
    pub title: String,
    pub url: String,
    #[serde(default = "yes")]
    pub enabled: bool,
}
fn yes() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq)]
pub enum Verdict {
    Allow,
    Block,
    Redirect(String),
}

/// Refresh downloaded lists older than this.
const MAX_AGE: std::time::Duration = std::time::Duration::from_secs(4 * 24 * 3600);
/// Sooner for uBO's quick fixes: what sites change to get around blockers is answered there.
const QUICK_MAX_AGE: std::time::Duration = std::time::Duration::from_secs(8 * 3600);

/// Starts `engine.dat`, followed by the fingerprint of what the engine was built
/// from, the rules Kite reads itself (their length, four bytes, and their text) and the
/// serialized engine. In one file, so they can't disagree after a crash.
const CACHE_MAGIC: &[u8] = b"KITEAB2\n";
/// Before there were rules of the second kind: the fingerprint and the engine.
const CACHE_MAGIC_1: &[u8] = b"KITEAB1\n";

/// uBlock Origin's scriptlets and redirect resources, which its lists rely on
/// (packaging/update-adblock-resources.py makes this file).
const RESOURCES: &str = include_str!("../resources/ublock-resources.json");

/// What scriptlets marked as needing trust (they can rewrite what pages receive) ask of a list.
const TRUSTED: u8 = 1;

/// uBO only lets its own lists use those, and what the user writes is theirs.
fn trusted_list(url: &str) -> bool {
    url.starts_with("https://ublockorigin.github.io/uAssets/") || url.starts_with("https://raw.githubusercontent.com/uBlockOrigin/uAssets/")
}

fn parse_options(trusted: bool) -> ParseOptions {
    ParseOptions { permissions: PermissionMask::from_bits(if trusted { TRUSTED } else { 0 }), ..Default::default() }
}

fn load_resources(engine: &mut Engine) {
    #[derive(Deserialize)]
    struct Bundle {
        resources: Vec<Resource>,
    }
    match serde_json::from_str::<Bundle>(RESOURCES) {
        Ok(bundle) => engine.use_resources(bundle.resources),
        Err(e) => log::warn!("adblock: no scriptlets: {e}"),
    }
}

/// Is this `!#if` condition true here? Kite counts as uBO on Chromium, and what isn't
/// known is false, as in uBO. But it has the HTML filters, which uBO has only in Firefox:
/// for hundreds of sites the lists' other answer looks for words in scripts that aren't
/// there any more (gutefrage.net, 2026-12-26), or there is none.
fn condition_holds(text: &str) -> bool {
    fn token_holds(name: &str) -> bool {
        matches!(name, "ext_ublock" | "env_chromium" | "cap_user_stylesheet" | "cap_html_filtering" | "true")
    }
    // (Lowest first: or, and, not, with parentheses.)
    fn or(tokens: &[String], at: &mut usize) -> bool {
        let mut value = and(tokens, at);
        while tokens.get(*at).is_some_and(|t| t == "||") {
            *at += 1;
            let right = and(tokens, at);
            value = value || right;
        }
        value
    }
    fn and(tokens: &[String], at: &mut usize) -> bool {
        let mut value = not(tokens, at);
        while tokens.get(*at).is_some_and(|t| t == "&&") {
            *at += 1;
            let right = not(tokens, at);
            value = value && right;
        }
        value
    }
    fn not(tokens: &[String], at: &mut usize) -> bool {
        match tokens.get(*at).map(String::as_str) {
            Some("!") => {
                *at += 1;
                !not(tokens, at)
            }
            Some("(") => {
                *at += 1;
                let value = or(tokens, at);
                *at += 1;
                value
            }
            Some(name) => {
                *at += 1;
                token_holds(name)
            }
            None => false,
        }
    }
    let mut tokens = Vec::new();
    let mut rest = text.trim();
    while !rest.is_empty() {
        let len = if rest.starts_with("&&") || rest.starts_with("||") {
            2
        } else if rest.starts_with(['!', '(', ')']) {
            1
        } else {
            match rest.find(|c: char| !(c.is_alphanumeric() || c == '_')) {
                None => rest.len(),
                // (What belongs to no name: one character, of however many bytes.)
                Some(0) => rest.chars().next().map_or(1, char::len_utf8),
                Some(n) => n,
            }
        };
        tokens.push(rest[..len].to_owned());
        rest = rest[len..].trim_start();
    }
    or(&tokens, &mut 0)
}

/// Applies a list's `!#if` directives, which the engine doesn't know: without this, what's
/// meant for other browsers applies as well. Lines left out keep the others' numbers apart.
fn preprocess(list: &str) -> String {
    // For each open `!#if`: is this part being kept, and was what's around it?
    let mut open: Vec<(bool, bool)> = Vec::new();
    let mut out = String::with_capacity(list.len());
    for line in list.lines() {
        if let Some(condition) = line.strip_prefix("!#if ") {
            let around = open.last().is_none_or(|o| o.0);
            open.push((around && condition_holds(condition), around));
        } else if line.starts_with("!#else") {
            if let Some(o) = open.last_mut() {
                o.0 = o.1 && !o.0;
            }
        } else if line.starts_with("!#endif") {
            open.pop();
        } else if open.last().is_none_or(|o| o.0) {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// The rules of a list that come to nothing here, each with why: the engine can't read them,
/// or they name a scriptlet or a stand-in there isn't. For the developer tool `adblock-check`.
pub fn left_out(list: &str, trusted: bool) -> Vec<(String, String)> {
    #[derive(Deserialize)]
    struct Bundle {
        resources: Vec<Resource>,
    }
    let bundle = serde_json::from_str::<Bundle>(RESOURCES).map(|b| b.resources).unwrap_or_default();
    let known: std::collections::HashMap<&str, bool> = bundle
        .iter()
        .flat_map(|r| {
            std::iter::once(&r.name).chain(&r.aliases).map(|n| (n.trim_end_matches(".js"), n.starts_with("trusted-") || r.name.starts_with("trusted-")))
        })
        .collect();
    let mut out = Vec::new();
    let list = preprocess(list);
    let unhidden = filter_syntax::unhidden_everywhere(std::iter::once(list.as_str()));
    for line in filter_syntax::for_engine(&list, &unhidden).lines() {
        let line = line.trim();
        // (These take effect in how the others are read.)
        if line.strip_prefix("#@#").is_some_and(|s| unhidden.contains(s)) {
            continue;
        }
        let without = filter_syntax::without_denyallow(line).map(|(rule, _)| rule);
        let line = without.as_deref().unwrap_or(line);
        if line.is_empty() || line.starts_with(['!', '[']) {
            continue;
        }
        if line.contains("##^") || line.contains("#@#^") {
            let mut html = HtmlFilters::default();
            html.read(line);
            if html.is_empty() {
                out.push(("an HTML filter that isn't read".into(), line.to_owned()));
            }
            continue;
        }
        if let Err(e) = adblock::lists::parse_filter(line, false, parse_options(trusted)) {
            out.push((e.to_string(), line.to_owned()));
            continue;
        }
        if let Some((_, call)) = line.split_once("##+js(") {
            let name = call.trim_end_matches(')').split(',').next().unwrap_or("").trim().trim_end_matches(".js");
            match known.get(name) {
                None if !name.is_empty() => out.push(("no such scriptlet".into(), line.to_owned())),
                Some(true) if !trusted => out.push(("a scriptlet that needs a trusted list".into(), line.to_owned())),
                _ => {}
            }
        } else if let Some((_, options)) = line.rsplit_once('$').filter(|_| !line.contains("##")) {
            for option in options.split(',') {
                if let Some(name) = option.strip_prefix("redirect=").or_else(|| option.strip_prefix("redirect-rule=")) {
                    let name = name.split(':').next().unwrap_or("").trim_end_matches(".js");
                    if !known.contains_key(name) {
                        out.push(("no such stand-in".into(), line.to_owned()));
                    }
                }
            }
        }
    }
    out
}

/// The lists (preprocessed, each with whether it is trusted) as what pages are judged by.
fn compile(lists: Vec<(String, bool)>) -> Rules {
    let unhidden = filter_syntax::unhidden_everywhere(lists.iter().map(|(list, _)| list.as_str()));
    let mut set = FilterSet::new(false);
    let mut own = String::new();
    for (list, trusted) in lists {
        for line in list.lines().filter(|l| !l.starts_with('!') && (l.contains("#^") || l.contains("denyallow="))) {
            own.push_str(line);
            own.push('\n');
        }
        set.add_filter_list(filter_syntax::for_engine(&list, &unhidden), parse_options(trusted));
    }
    Rules::new(Engine::new_with_filter_set(set), own)
}

/// The parts of `engine.dat`: the fingerprint, the text of the rules Kite reads itself, the
/// engine.
fn read_cache(bytes: &[u8]) -> Option<(Fingerprint, &str, &[u8])> {
    let (fingerprint, rest) = bytes.strip_prefix(CACHE_MAGIC)?.split_at_checked(32)?;
    let (length, rest) = rest.split_at_checked(4)?;
    let (own, engine) = rest.split_at_checked(u32::from_le_bytes(length.try_into().ok()?) as usize)?;
    Some((fingerprint.try_into().ok()?, std::str::from_utf8(own).ok()?, engine))
}

/// A request blocked on a page.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Blocked {
    pub url: String,
    pub kind: &'static str,
    /// When, in ms since the epoch.
    pub at: i64,
    /// Given something harmless instead (a `redirect=` rule), rather than nothing.
    pub replaced: bool,
}

/// How many requests of a site's pages were blocked, and the latest of them. Bounded, as a
/// session can be long: some sites, some entries each.
#[derive(Default)]
struct BlockedLog {
    sites: std::collections::HashMap<String, SiteBlocked>,
    uses: u64,
}
#[derive(Default)]
struct SiteBlocked {
    count: u64,
    latest: std::collections::VecDeque<Blocked>,
    used: u64,
}
const BLOCKED_KEPT_PER_SITE: usize = 200;
const BLOCKED_SITES_KEPT: usize = 100;

impl BlockedLog {
    fn note(&mut self, site: String, blocked: Blocked) {
        self.uses += 1;
        let uses = self.uses;
        if !self.sites.contains_key(&site) && self.sites.len() >= BLOCKED_SITES_KEPT {
            if let Some(oldest) = self.sites.iter().min_by_key(|(_, s)| s.used).map(|(h, _)| h.clone()) {
                self.sites.remove(&oldest);
            }
        }
        let s = self.sites.entry(site).or_default();
        s.count += 1;
        s.used = uses;
        if s.latest.len() == BLOCKED_KEPT_PER_SITE {
            s.latest.pop_front();
        }
        s.latest.push_back(blocked);
    }
}

/// What a page gets from the lists, before it exists (Main.prepareAdblock, and for kweb
/// `site_scripts` in kite's kwebview.rs).
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct PagePlan {
    /// Selectors to hide. Some aren't CSS but uBO's own: js/adblock_content.js sorts that out.
    pub hide: Vec<String>,
    /// Filters with an action, in the engine's JSON form.
    pub procedural: Vec<String>,
    /// What is taken out of the page as it is read (uBO's HTML filters), selectors as in `hide`.
    pub html: Vec<String>,
    /// Scriptlets, to run in the page's world before its own scripts.
    pub script: String,
    /// Generic rules don't apply here.
    pub generichide: bool,
    /// Classes and ids generic rules aren't to hide, for `generic_selectors`.
    pub exceptions: Vec<String>,
}

type Fingerprint = [u8; 32];

/// What the lists come to.
struct Rules {
    engine: Engine,
    /// Those the engine doesn't know, which Kite reads itself, as the lists have them.
    own: String,
    html: HtmlFilters,
    /// Rules with `denyallow=`, and by their text the hosts each lets through.
    but_not: Option<(Engine, std::collections::HashMap<String, Vec<String>>)>,
}

impl Rules {
    fn new(mut engine: Engine, own: String) -> Self {
        load_resources(&mut engine);
        let mut html = HtmlFilters::default();
        html.read(&own);
        let mut let_through = std::collections::HashMap::<String, Vec<String>>::new();
        for (rule, hosts) in own.lines().filter_map(filter_syntax::without_denyallow) {
            // (Two that differ only in this: what either lets through is let through.)
            let_through.entry(rule).or_default().extend(hosts);
        }
        let but_not = (!let_through.is_empty()).then(|| {
            // (With each rule's text, to know which it was.)
            let mut set = FilterSet::new(true);
            set.add_filter_list(let_through.keys().map(|r| format!("{r}\n")).collect(), parse_options(false));
            let mut engine = Engine::new_with_filter_set_no_optimize(set);
            load_resources(&mut engine);
            (engine, let_through)
        });
        Self { engine, own, html, but_not }
    }

    /// Does one of the `denyallow` rules block this, which the others didn't? (The engine
    /// names one rule that fits: when that one lets the host through, the request goes
    /// through, though another might not.)
    fn blocked_but_for(&self, req: &Request) -> bool {
        let Some((engine, let_through)) = &self.but_not else { return false };
        let Some(rule) = engine.check_network_request(req).filter.and_then(|f| f.raw_line) else { return false };
        let host = &req.hostname;
        let through = |h: &String| host == h || host.strip_suffix(h.as_str()).is_some_and(|sub| sub.ends_with('.'));
        !let_through.get(rule.as_str()).is_some_and(|hosts| hosts.iter().any(through))
            // (The exceptions are with the other rules.)
            && self.engine.check_network_request_subset(req, true, true).exception.is_none()
    }
}

pub struct AdBlock {
    dir: PathBuf,
    rules: RwLock<Option<Arc<Rules>>>,
    /// What the current engine was built from, if known.
    built_from: Mutex<Option<Fingerprint>>,
    allowlist: RwLock<Vec<String>>,
    enabled: std::sync::atomic::AtomicBool,
    /// Held while an engine is built and put in place: one after the other.
    building: Mutex<()>,
    /// What was blocked on each site this session (by the host of the page, without "www."),
    /// and the same in private windows.
    blocked_on: Mutex<BlockedLog>,
    blocked_in_private: Mutex<BlockedLog>,
}

/// What an engine is built from, as the settings have it: the lists subscribed to and the
/// user's own rules.
pub type Inputs = (Vec<Subscription>, String);

pub fn list_path(dir: &Path, url: &str) -> PathBuf {
    let name: String = url.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
    dir.join(format!("{}.txt", &name[name.len().saturating_sub(80)..]))
}

/// Map Qt's resource types to the adblock crate's request types.
pub fn request_type(qt: &str) -> &'static str {
    match qt {
        "mainFrame" => "document",
        "subFrame" => "subdocument",
        "stylesheet" => "stylesheet",
        "script" | "serviceWorker" | "sharedWorker" | "worker" => "script",
        "image" | "favicon" => "image",
        "fontResource" => "font",
        "media" => "media",
        "object" | "pluginResource" => "object",
        "xhr" => "xmlhttprequest",
        "ping" | "cspReport" => "ping",
        "websocket" => "websocket",
        _ => "other",
    }
}

/// Which lists to download.
#[derive(Clone, Copy, PartialEq)]
enum Fetch {
    All,
    /// Those not there yet.
    Missing,
    /// And those that are some days old.
    Stale,
}

impl AdBlock {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            rules: RwLock::new(None),
            built_from: Mutex::new(None),
            allowlist: RwLock::new(vec![]),
            enabled: true.into(),
            building: Mutex::default(),
            blocked_on: Mutex::default(),
            blocked_in_private: Mutex::default(),
        }
    }

    pub fn set_enabled(&self, on: bool) {
        self.enabled.store(on, std::sync::atomic::Ordering::Relaxed);
    }
    pub fn is_enabled(&self) -> bool {
        self.enabled.load(std::sync::atomic::Ordering::Relaxed)
    }
    pub fn set_allowlist(&self, hosts: Vec<String>) {
        *self.allowlist.write().unwrap_or_else(|e| e.into_inner()) = hosts;
    }

    fn allowlisted(&self, first_party: &str) -> bool {
        self.host_allowlisted(&crate::util::host_of(first_party))
    }

    /// Whether blocking is turned off for a host: by its own name or one it is under.
    pub fn host_allowlisted(&self, host: &str) -> bool {
        self.allowlist.read().unwrap_or_else(|e| e.into_inner()).iter().any(|entry| covers(entry, host))
    }

    fn rules(&self) -> Option<Arc<Rules>> {
        self.rules.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Builds a new engine from the lists and the custom rules: with `again`, once all
    /// lists have been downloaded anew; else at once from those that are there, and again
    /// if some had to be fetched first. The filter lines, and the lists that couldn't be
    /// had. Blocking; call off the UI thread.
    /// `inputs` is asked again once the lists are there, which may take minutes: a rule
    /// added meanwhile is in what is built last.
    pub fn rebuild(&self, inputs: impl Fn() -> Inputs, again: bool) -> anyhow::Result<(usize, Vec<String>)> {
        let build = || {
            let _one_at_a_time = self.building.lock().unwrap_or_else(|e| e.into_inner());
            let (subs, custom_rules) = inputs();
            self.build(&subs, &custom_rules)
        };
        if again {
            let failed = self.download(&inputs().0, Fetch::All);
            return Ok((build()?, failed));
        }
        let mut lines = build()?;
        let missing = inputs().0.iter().filter(|s| s.enabled && !list_path(&self.dir, &s.url).exists()).count();
        let failed = self.download(&inputs().0, Fetch::Missing);
        if missing > failed.len() {
            lines = build()?;
        }
        Ok((lines, failed))
    }

    /// What a start does: download missing/stale lists, then build a new engine only
    /// if the one loaded by `load_cached` wasn't built from these lists and rules.
    /// Returns the filter lines if it built one. Blocking; call off the UI thread.
    pub fn refresh(&self, inputs: impl Fn() -> Inputs) -> anyhow::Result<Option<usize>> {
        self.download(&inputs().0, Fetch::Stale);
        let _one_at_a_time = self.building.lock().unwrap_or_else(|e| e.into_inner());
        let (subs, custom_rules) = inputs();
        if *self.built_from.lock().unwrap_or_else(|e| e.into_inner()) == Some(self.fingerprint(&subs, &custom_rules)) {
            return Ok(None);
        }
        self.build(&subs, &custom_rules).map(Some)
    }

    /// Fetches these lists; the titles of those that couldn't be. (What is there of them
    /// stays.)
    fn download(&self, subs: &[Subscription], which: Fetch) -> Vec<String> {
        let mut failed = vec![];
        for s in subs.iter().filter(|s| s.enabled) {
            let path = list_path(&self.dir, &s.url);
            let age = std::fs::metadata(&path).and_then(|m| m.modified()).ok().map(|t| t.elapsed().unwrap_or_default());
            let wanted = match (which, age) {
                (Fetch::All, _) | (_, None) => true,
                (Fetch::Missing, Some(_)) => false,
                (Fetch::Stale, Some(age)) => age > if s.url.contains("quick-fixes") { QUICK_MAX_AGE } else { MAX_AGE },
            };
            if !wanted {
                continue;
            }
            if let Err(e) = fetch_list(&s.url).and_then(|body| Ok(crate::util::write_atomic(&path, body.as_bytes())?)) {
                log::warn!("adblock: failed to fetch {}: {e}", s.url);
                failed.push(if s.title.is_empty() { s.url.clone() } else { s.title.clone() });
            }
        }
        failed
    }

    /// Changes when anything an engine is built from does: which lists are enabled,
    /// their files, the custom rules, and Kite itself (which may bring a new engine).
    fn fingerprint(&self, subs: &[Subscription], custom_rules: &str) -> Fingerprint {
        // (The version of how lists are read, as Kite's own isn't always bumped in between.)
        let mut input = format!("{}\n3\n", env!("CARGO_PKG_VERSION"));
        for s in subs.iter().filter(|s| s.enabled) {
            let file = std::fs::metadata(list_path(&self.dir, &s.url)).ok();
            let modified = file.as_ref().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
            input += &format!("{}\0{:?}\0{:?}\n", s.url, file.map(|m| m.len()), modified);
        }
        input += custom_rules;
        crate::webext::amo::sha256(input.as_bytes())
    }

    fn build(&self, subs: &[Subscription], custom_rules: &str) -> anyhow::Result<usize> {
        // (Before reading the lists: if one changes meanwhile, the next start notices.)
        let fingerprint = self.fingerprint(subs, custom_rules);
        let mut lists = Vec::new();
        let mut lines = 0usize;
        for s in subs.iter().filter(|s| s.enabled) {
            if let Ok(text) = std::fs::read_to_string(list_path(&self.dir, &s.url)) {
                lines += text.lines().count();
                lists.push((preprocess(&text), trusted_list(&s.url)));
            }
        }
        lists.push((preprocess(custom_rules), true));
        let rules = compile(lists);
        // Cache the compiled engine so the next start blocks from the first request.
        let own = rules.own.as_bytes();
        let length = u32::try_from(own.len()).unwrap_or(0).to_le_bytes();
        let cache = [CACHE_MAGIC, &fingerprint[..], &length[..], own, &rules.engine.serialize()].concat();
        let _ = crate::util::write_atomic(&self.dir.join("engine.dat"), &cache);
        *self.rules.write().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(rules));
        *self.built_from.lock().unwrap_or_else(|e| e.into_inner()) = Some(fingerprint);
        Ok(lines)
    }

    /// Load the engine compiled by a previous run (fast; call at startup).
    pub fn load_cached(&self) -> bool {
        let Ok(bytes) = std::fs::read(self.dir.join("engine.dat")) else { return false };
        // (A file of an earlier Kite's still blocks until `refresh` replaces it.)
        let (fingerprint, own, data) = match read_cache(&bytes) {
            Some((fingerprint, own, data)) => (Some(fingerprint), own, data),
            None => (None, "", bytes.strip_prefix(CACHE_MAGIC_1).and_then(|rest| rest.get(32..)).unwrap_or(&bytes)),
        };
        let mut engine = Engine::default();
        if engine.deserialize(data).is_err() {
            return false;
        }
        let rules = Rules::new(engine, own.to_owned());
        *self.rules.write().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(rules));
        *self.built_from.lock().unwrap_or_else(|e| e.into_inner()) = fingerprint;
        true
    }

    /// A request of a page itself (the tests, and the developer tool `adblock-check`).
    pub fn check(&self, url: &str, first_party: &str, qt_type: &str) -> Verdict {
        self.check_in_page(url, first_party, first_party, qt_type, false)
    }

    /// A request that may come from a frame: the rules are for what asks (`first_party`,
    /// the frame's document), while the page in the address bar is the one blocking is
    /// turned off for, and the one the request is counted on.
    pub fn check_in_page(&self, url: &str, first_party: &str, page: &str, qt_type: &str, in_private: bool) -> Verdict {
        if !self.is_enabled() || !(url.starts_with("http:") || url.starts_with("https:") || url.starts_with("ws")) {
            return Verdict::Allow;
        }
        if qt_type == "mainFrame" || self.allowlisted(first_party) || self.allowlisted(page) {
            return Verdict::Allow;
        }
        let Some(rules) = self.rules() else { return Verdict::Allow };
        // (What asks may be left unsaid: a page that sends no referrer.)
        let source = [first_party, page].into_iter().find(|s| !s.is_empty()).unwrap_or(url);
        let Ok(req) = Request::new(url, source, request_type(qt_type), "GET") else { return Verdict::Allow };
        let r = rules.engine.check_network_request(&req);
        if r.should_block() || (r.exception.is_none() && rules.blocked_but_for(&req)) {
            let site = crate::util::host_of(if page.is_empty() { source } else { page }).trim_start_matches("www.").to_owned();
            self.blocked_log(in_private)
                .note(site, Blocked { url: url.to_owned(), kind: request_type(qt_type), at: crate::util::now_ms(), replaced: r.redirect.is_some() });
            if let Some(redirect) = r.redirect {
                return Verdict::Redirect(redirect);
            }
            return Verdict::Block;
        }
        if let Some(rewritten) = r.rewritten_url {
            return Verdict::Redirect(rewritten);
        }
        Verdict::Allow
    }

    fn blocked_log(&self, in_private: bool) -> std::sync::MutexGuard<'_, BlockedLog> {
        let log = if in_private { &self.blocked_in_private } else { &self.blocked_on };
        log.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// How many requests were blocked on pages of this site, this session: in ordinary
    /// windows or in private ones.
    pub fn blocked_on(&self, host: &str, in_private: bool) -> u64 {
        self.blocked_log(in_private).sites.get(host.trim_start_matches("www.")).map_or(0, |s| s.count)
    }

    /// The latest of them, newest first.
    pub fn blocked_list(&self, host: &str, in_private: bool) -> Vec<Blocked> {
        self.blocked_log(in_private).sites.get(host.trim_start_matches("www.")).map_or_else(Vec::new, |s| s.latest.iter().rev().cloned().collect())
    }

    pub fn clear_blocked(&self, host: &str, in_private: bool) {
        self.blocked_log(in_private).sites.remove(host.trim_start_matches("www."));
    }

    /// The last private window closed.
    pub fn forget_private(&self) {
        *self.blocked_log(true) = BlockedLog::default();
    }

    /// As `page_plan`, for a document that may be a frame's: `page` is the host of the page
    /// in the address bar, which may be one blocking is turned off for.
    pub fn plan_in_page(&self, url: &str, page: &str) -> Option<PagePlan> {
        if !page.is_empty() && self.allowlisted(&format!("https://{page}/")) {
            return None;
        }
        self.page_plan(url)
    }

    /// What a page at this address gets, or None if blocking is off for it.
    pub fn page_plan(&self, url: &str) -> Option<PagePlan> {
        if !self.is_enabled() || self.allowlisted(url) {
            return None;
        }
        let rules = self.rules()?;
        let res = rules.engine.url_cosmetic_resources(url);
        let place = adblock::url_parser::parse_url(url);
        let script = if res.injected_script.is_empty() {
            String::new()
        } else {
            // (What uBO's scriptlets expect around them. Inside a function, for the page not to see them.)
            format!("(function(){{const scriptletGlobals={{}};\n{}\n}})();", res.injected_script)
        };
        Some(PagePlan {
            hide: res.hide_selectors.into_iter().collect(),
            procedural: res.procedural_actions.into_iter().collect(),
            html: place.map(|p| rules.html.for_host(p.hostname(), p.domain())).unwrap_or_default(),
            script,
            generichide: res.generichide,
            exceptions: res.exceptions.into_iter().collect(),
        })
    }

    /// What generic rules hide among these classes and ids.
    pub fn generic_selectors(&self, classes: &[String], ids: &[String], exceptions: &[String]) -> Vec<String> {
        let Some(rules) = self.rules() else { return Vec::new() };
        let exceptions: std::collections::HashSet<String> = exceptions.iter().cloned().collect();
        rules.engine.hidden_class_id_selectors(classes, ids, &exceptions)
    }
}

/// Whether an exception for `entry` is one for `host`.
pub fn covers(entry: &str, host: &str) -> bool {
    host == entry || host.strip_suffix(entry).is_some_and(|sub| sub.ends_with('.'))
}

/// Downloads a list of filters or addresses. An error for what can't be one: the page of a
/// hotel's network that wants a sign-in, or nothing, would else take a good list's place.
pub(crate) fn fetch_list(url: &str) -> anyhow::Result<String> {
    let mut resp = crate::net::agent().get(url).header("User-Agent", crate::webext::amo::USER_AGENT.as_str()).call()?;
    let text = resp.body_mut().with_config().limit(64 * 1024 * 1024).read_to_string()?;
    anyhow::ensure!(looks_like_a_list(&text), "what came isn't a list");
    Ok(text)
}

fn looks_like_a_list(text: &str) -> bool {
    let start = text.trim_start_matches('\u{feff}').trim_start();
    !start.is_empty() && !start.starts_with('<')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_trusted_scriptlet_is_marked_as_one() {
        // What only uBlock Origin's own lists and the user's rules may use (they decide
        // what a page's requests are answered with, or set cookies and storage): each
        // has to carry the permission, or any list has it.
        let bundle: serde_json::Value = serde_json::from_str(RESOURCES).unwrap();
        let resources = bundle["resources"].as_array().unwrap();
        let trusted: Vec<&serde_json::Value> = resources.iter().filter(|r| r["name"].as_str().is_some_and(|n| n.starts_with("trusted-"))).collect();
        assert!(trusted.len() >= 30, "the bundle has its trusted scriptlets");
        for r in trusted {
            assert_eq!(r["permission"], serde_json::json!(TRUSTED), "{}", r["name"]);
        }
    }

    fn engine_with(rules: &str, trusted: bool) -> AdBlock {
        let ab = AdBlock::new(std::path::PathBuf::from("/nonexistent"));
        *ab.rules.write().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(compile(vec![(preprocess(rules), trusted)])));
        ab
    }

    #[test]
    fn conditions_like_ubo() {
        for yes in [
            "env_chromium",
            "!env_firefox",
            "ext_ublock && !ext_ubol",
            "env_firefox || env_chromium",
            "!(env_firefox || env_safari)",
            "cap_user_stylesheet",
            "cap_html_filtering",
            "!unknown_thing",
        ] {
            assert!(condition_holds(yes), "{yes}");
        }
        for no in ["env_firefox", "env_safari", "!cap_html_filtering", "ext_ubol", "!env_chromium", "env_chromium && env_mobile", "unknown_thing"] {
            assert!(!condition_holds(no), "{no}");
        }
    }

    #[test]
    fn a_condition_that_is_none_holds_nothing_up() {
        for odd in ["“env_chromium”", "é&&", "!", "(", "))", "&& ||", "…"] {
            condition_holds(odd);
        }
        assert_eq!(preprocess("a\n!#if “env_firefox”\nb\n!#endif\nc\n"), "a\nc\n");
    }

    #[test]
    fn what_is_built_last_has_what_was_set_last() {
        // (Asked for the lists to download, and again when it is built.)
        let dir = tempfile::tempdir().unwrap();
        let ab = AdBlock::new(dir.path().into());
        let asked = std::cell::Cell::new(0);
        ab.rebuild(
            || {
                asked.set(asked.get() + 1);
                (vec![], if asked.get() == 1 { String::new() } else { "||added.example^".into() })
            },
            true,
        )
        .unwrap();
        assert_eq!(ab.check("https://added.example/x.js", "https://news.test/", "script"), Verdict::Block);
    }

    #[test]
    fn only_a_list_takes_a_lists_place() {
        assert!(looks_like_a_list("[Adblock Plus 2.0]\n||ads.example^\n") && looks_like_a_list("\u{feff}! Title: x\n"));
        assert!(!looks_like_a_list("") && !looks_like_a_list(" \n") && !looks_like_a_list("\n<!DOCTYPE html><title>Sign in</title>"));
    }

    #[test]
    fn private_windows_have_their_own_record() {
        let ab = engine_with("||ads.example^\n", false);
        let block = |private| ab.check_in_page("https://ads.example/x.js", "https://news.test/", "https://news.test/", "script", private);
        assert_eq!((block(true), block(true), block(false)), (Verdict::Block, Verdict::Block, Verdict::Block));
        assert_eq!((ab.blocked_on("news.test", true), ab.blocked_on("news.test", false)), (2, 1));
        assert_eq!((ab.blocked_list("news.test", true).len(), ab.blocked_list("news.test", false).len()), (2, 1));
        ab.forget_private();
        assert_eq!((ab.blocked_on("news.test", true), ab.blocked_on("news.test", false)), (0, 1));
    }

    #[test]
    fn an_exception_is_for_a_host_and_all_under_it() {
        let ab = engine_with("||ads.example^\n", false);
        ab.set_allowlist(vec!["example.com".into()]);
        for (host, allowed) in [("example.com", true), ("shop.example.com", true), ("notexample.com", false), ("com", false)] {
            assert_eq!(ab.host_allowlisted(host), allowed, "{host}");
        }
    }

    #[test]
    fn directives_leave_out_what_is_for_others() {
        let list = "a\n!#if env_firefox\nb\n!#else\nc\n!#endif\n!#if env_chromium\nd\n!#if env_mobile\ne\n!#else\nf\n!#endif\n!#else\ng\n!#endif\n!#if env_safari\n!#if env_chromium\nh\n!#else\ni\n!#endif\n!#endif\nj\n";
        assert_eq!(preprocess(list), "a\nc\nd\nf\nj\n");
    }

    #[test]
    fn every_scriptlet_loads_with_what_it_depends_on() {
        #[derive(Deserialize)]
        struct Bundle {
            resources: Vec<Resource>,
        }
        let bundle: Bundle = serde_json::from_str(RESOURCES).unwrap();
        assert!(bundle.resources.len() > 150);
        let trusted = engine_with(
            "example.org##+js(trusted-replace-xhr-response, a, b, c)\nexample.net##+js(json-prune-fetch-response, adPlacements)\nexample.com##+js(acs, x, y)\n",
            true,
        );
        for (host, wants) in [("example.org", "function "), ("example.net", "adPlacements"), ("example.com", "abortCurrentScript")] {
            let plan = trusted.page_plan(&format!("https://{host}/")).unwrap();
            assert!(plan.script.contains(wants), "{host}: {}", &plan.script[..plan.script.len().min(300)]);
            assert!(plan.script.starts_with("(function(){const scriptletGlobals={};"), "wrapped");
        }
    }

    #[test]
    fn trusted_scriptlets_need_a_trusted_list() {
        let rule = "example.org##+js(trusted-replace-xhr-response, a, b, c)\n";
        assert!(!engine_with(rule, true).page_plan("https://example.org/").unwrap().script.is_empty());
        assert!(engine_with(rule, false).page_plan("https://example.org/").unwrap().script.is_empty());
        // (The one that was any list's until the bundle marked it: it chooses what a
        // page's requests are answered with.)
        let rule = "example.org##+js(trusted-prevent-xhr, /api, a:b)\n";
        assert!(!engine_with(rule, true).page_plan("https://example.org/").unwrap().script.is_empty());
        assert!(engine_with(rule, false).page_plan("https://example.org/").unwrap().script.is_empty());
        assert!(trusted_list("https://ublockorigin.github.io/uAssets/filters/filters.min.txt"));
        assert!(!trusted_list("https://easylist.to/easylist/easylist.txt"));
        assert!(!trusted_list("https://ublockorigin.github.io.evil.example/uAssets/x.txt"));
    }

    #[test]
    fn redirects_give_something_harmless_instead() {
        let ab = engine_with("||ads.example/a.js^$script,redirect=noopjs\n||ads.example/b.png^$image,redirect=1x1.gif\n", true);
        for (url, kind, wanted) in
            [("https://ads.example/a.js", "script", "data:application/javascript"), ("https://ads.example/b.png", "image", "data:image/gif")]
        {
            match ab.check(url, "https://news.test/", kind) {
                Verdict::Redirect(to) => assert!(to.starts_with(wanted), "{to}"),
                other => panic!("{url}: {other:?}"),
            }
        }
    }

    #[test]
    fn a_page_gets_its_plan_and_generic_rules_on_asking() {
        let ab = engine_with("##.generic-ad\n###generic-id\n##div[data-ad]\nnews.test##.site-only\nnews.test##div:has-text(Sponsored)\nnews.test##.popup:style(color: red)\nkept.test#@#.generic-ad\nnews.test##+js(set, a, 1)\n", true);
        let plan = ab.page_plan("https://news.test/x").unwrap();
        assert!(plan.hide.contains(&".site-only".to_string()), "{:?}", plan.hide);
        assert!(plan.hide.contains(&"div[data-ad]".to_string()));
        assert!(plan.hide.contains(&"div:has-text(Sponsored)".to_string()));
        assert_eq!(plan.procedural.len(), 1, "{:?}", plan.procedural);
        assert!(plan.script.contains("setConstant"));
        assert_eq!(ab.generic_selectors(&["generic-ad".into(), "other".into()], &["generic-id".into()], &[]).len(), 2);
        let kept = ab.page_plan("https://kept.test/").unwrap();
        assert!(ab.generic_selectors(&["generic-ad".into()], &[], &kept.exceptions).is_empty(), "the exception holds");
    }

    #[test]
    fn what_a_page_brings_is_taken_out_by_the_lists() {
        let ab = engine_with("!#if cap_html_filtering\nwall.test##^script[data-wall]\nwall.*##^script:has-text(adblock)\n!#else\nwall.test##+js(rmnt, script, adblock)\n!#endif\n", true);
        let plan = ab.page_plan("https://www.wall.test/x").unwrap();
        assert_eq!(plan.html, ["script[data-wall]", "script:has-text(adblock)"]);
        assert_eq!(plan.script, "", "one or the other");
        assert!(ab.page_plan("https://news.test/").unwrap().html.is_empty());
    }

    #[test]
    fn denyallow_blocks_all_but_those() {
        let ab = engine_with("*$script,3p,denyallow=cdn.test,domain=news.test\n@@||fine.test/ok.js$script\n", true);
        let check = |url: &str, page: &str, kind: &str| ab.check(url, page, kind);
        assert_eq!(check("https://ads.test/a.js", "https://www.news.test/", "script"), Verdict::Block);
        assert_eq!(check("https://a.cdn.test/a.js", "https://www.news.test/", "script"), Verdict::Allow);
        assert_eq!(check("https://notcdn.test/a.js", "https://www.news.test/", "script"), Verdict::Block);
        assert_eq!(check("https://ads.test/a.png", "https://www.news.test/", "image"), Verdict::Allow);
        assert_eq!(check("https://ads.test/a.js", "https://other.test/", "script"), Verdict::Allow);
        assert_eq!(check("https://fine.test/ok.js", "https://www.news.test/", "script"), Verdict::Allow, "an exception holds");
    }

    #[test]
    fn rules_the_engine_has_other_words_for() {
        // A regex as a whole address.
        let ab = engine_with("/^https:\\/\\/ads\\d+\\.test\\//$script\n", true);
        assert_eq!(ab.check("https://ads12.test/x", "https://news.test/", "script"), Verdict::Block);
        assert_eq!(ab.check("https://ads.test/x", "https://news.test/", "script"), Verdict::Allow);
        // An exception for all pages.
        let ab = engine_with("##.ad-slot\n##.ad-box\n#@#.ad-slot\nnews.test##.ad-slot\n", true);
        let plan = ab.page_plan("https://news.test/").unwrap();
        assert!(!plan.hide.iter().any(|s| s == ".ad-slot"), "{:?}", plan.hide);
        assert_eq!(ab.generic_selectors(&["ad-slot".into(), "ad-box".into()], &[], &[]).len(), 1);
        // Arguments with quotes of their own.
        let ab = engine_with("news.test##+js(rpnt, script, \"wall\":true, \"wall\":false)\n", true);
        let script = ab.page_plan("https://news.test/").unwrap().script;
        assert!(script.contains(r#"("script", "\"wall\":true", "\"wall\":false")"#), "{}", &script[script.len().saturating_sub(300)..]);
    }

    #[test]
    fn counts_what_was_blocked_by_site() {
        let ab = engine_with("||ads.example^\n", true);
        ab.check("https://ads.example/a.js", "https://www.news.test/x", "script");
        ab.check("https://ads.example/b.js", "https://news.test/y", "script");
        ab.check("https://ads.example/c.js", "https://other.test/", "image");
        ab.check("https://fine.example/d.js", "https://quiet.test/", "script");
        assert_eq!(ab.blocked_on("news.test", false), 2);
        assert_eq!(ab.blocked_on("www.news.test", false), 2, "with or without www");
        assert_eq!(ab.blocked_on("other.test", false), 1);
        assert_eq!(ab.blocked_on("quiet.test", false), 0);
        let list = ab.blocked_list("news.test", false);
        assert_eq!(list.iter().map(|b| b.url.as_str()).collect::<Vec<_>>(), ["https://ads.example/b.js", "https://ads.example/a.js"], "newest first");
        assert_eq!(list[0].kind, "script");
        ab.clear_blocked("www.news.test", false);
        assert!(ab.blocked_list("news.test", false).is_empty());
        assert_eq!(ab.blocked_on("news.test", false), 0);
    }

    #[test]
    fn what_is_kept_of_it_is_bounded() {
        let mut log = BlockedLog::default();
        let one = |n: usize| Blocked { url: format!("https://ads.example/{n}"), kind: "script", at: 0, replaced: false };
        for n in 0..BLOCKED_KEPT_PER_SITE + 5 {
            log.note("busy.test".into(), one(n));
        }
        let busy = &log.sites["busy.test"];
        assert_eq!(busy.count as usize, BLOCKED_KEPT_PER_SITE + 5, "all counted");
        assert_eq!(busy.latest.len(), BLOCKED_KEPT_PER_SITE, "the latest kept");
        assert_eq!(busy.latest.front().unwrap().url, "https://ads.example/5");
        for n in 0..BLOCKED_SITES_KEPT + 3 {
            log.note(format!("site{n}.test"), one(n));
        }
        assert_eq!(log.sites.len(), BLOCKED_SITES_KEPT);
        assert!(!log.sites.contains_key("busy.test"), "the least recent went first");
        assert!(log.sites.contains_key(&format!("site{}.test", BLOCKED_SITES_KEPT + 2)));
    }

    #[test]
    fn nothing_for_a_page_blocking_is_off_for() {
        let ab = engine_with("news.test##.x\n", true);
        ab.set_allowlist(vec!["news.test".into()]);
        assert_eq!(ab.page_plan("https://news.test/"), None);
        let ab = engine_with("news.test##.x\n", true);
        ab.set_enabled(false);
        assert_eq!(ab.page_plan("https://news.test/"), None);
    }
    #[test]
    fn in_a_frame_the_rules_are_the_frames_and_the_page_has_the_say() {
        let ab = engine_with("||ads.example^$domain=player.test\nplayer.test##.ad\n||stats.example^$third-party\n", true);
        let (frame, page) = ("https://player.test/embed/1", "https://news.test/a");
        assert_eq!(ab.check_in_page("https://ads.example/x.js", frame, page, "script", false), Verdict::Block);
        assert_eq!(ab.check_in_page("https://ads.example/x.js", page, page, "script", false), Verdict::Allow, "not the page's rule");
        assert_eq!(ab.check_in_page("https://stats.example/x.js", "", page, "script", false), Verdict::Block, "asked for without a referrer");
        assert_eq!((ab.blocked_on("news.test", false), ab.blocked_on("player.test", false)), (2, 0), "counted on the page");
        assert!(ab.plan_in_page(frame, "news.test").is_some());
        ab.set_allowlist(vec!["news.test".into()]);
        assert_eq!(ab.check_in_page("https://ads.example/x.js", frame, page, "script", false), Verdict::Allow);
        assert_eq!(ab.plan_in_page(frame, "news.test"), None);
        assert!(ab.plan_in_page(frame, "other.test").is_some());
    }
    #[test]
    fn blocks_and_hides() {
        let dir = tempfile::tempdir().unwrap();
        let ab = AdBlock::new(dir.path().into());
        let rules =
            "||ads.example.com^\nexample.org##.banner\n@@||ads.example.com/ok^\nexample.org##^script.wall\n*$image,denyallow=cdn.test,domain=example.org";
        ab.rebuild(|| (vec![], rules.into()), false).unwrap();
        assert_eq!(ab.check("https://ads.example.com/x.js", "https://news.test/", "script"), Verdict::Block);
        assert_eq!(ab.check("https://ads.example.com/ok/x.js", "https://news.test/", "script"), Verdict::Allow);
        assert_eq!(ab.check("https://ads.example.com/", "", "mainFrame"), Verdict::Allow);
        assert!(ab.page_plan("https://example.org/").unwrap().hide.contains(&".banner".to_string()));
        ab.set_allowlist(vec!["news.test".into()]);
        assert_eq!(ab.check("https://ads.example.com/x.js", "https://www.news.test/", "script"), Verdict::Allow);
        let cached = AdBlock::new(dir.path().into());
        assert!(cached.load_cached());
        assert_eq!(cached.check("https://ads.example.com/x.js", "https://news.test/", "script"), Verdict::Block);
        assert_eq!(cached.page_plan("https://example.org/").unwrap().html, ["script.wall"]);
        assert_eq!(cached.check("https://ads.test/x.png", "https://example.org/", "image"), Verdict::Block);
        assert_eq!(cached.check("https://cdn.test/x.png", "https://example.org/", "image"), Verdict::Allow);
    }

    // A list already on disk, so `refresh` has nothing to download.
    fn sub(dir: &Path, name: &str, rules: &str) -> Subscription {
        let url = format!("http://127.0.0.1:9/{name}");
        std::fs::write(list_path(dir, &url), rules).unwrap();
        Subscription { title: name.into(), url, enabled: true }
    }

    fn started(dir: &Path) -> AdBlock {
        let ab = AdBlock::new(dir.into());
        ab.load_cached();
        ab
    }

    #[test]
    fn a_start_with_nothing_changed_builds_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let subs = [sub(dir.path(), "a", "||ads.example.com^")];
        assert_eq!(started(dir.path()).refresh(|| (subs.to_vec(), "".into())).unwrap(), Some(1), "nothing cached yet");
        let ab = started(dir.path());
        assert_eq!(ab.refresh(|| (subs.to_vec(), "".into())).unwrap(), None);
        assert_eq!(ab.check("https://ads.example.com/x.js", "https://news.test/", "script"), Verdict::Block);
    }

    #[test]
    fn a_start_builds_when_what_the_engine_came_from_changed() {
        let dir = tempfile::tempdir().unwrap();
        let (a, mut b) = (sub(dir.path(), "a", "||ads.example.com^"), sub(dir.path(), "b", "||other.example.com^"));
        started(dir.path()).refresh(|| ([a.clone(), b.clone()].to_vec(), "".into())).unwrap();

        // A list switched off in Settings, which only sets the setting.
        b.enabled = false;
        let ab = started(dir.path());
        assert!(ab.refresh(|| ([a.clone(), b.clone()].to_vec(), "".into())).unwrap().is_some());
        assert_eq!(ab.check("https://other.example.com/x.js", "https://news.test/", "script"), Verdict::Allow);

        // The custom rules changed (Settings, or kite:config).
        let ab = started(dir.path());
        assert!(ab.refresh(|| ([a.clone(), b.clone()].to_vec(), "||custom.example.com^".into())).unwrap().is_some());
        assert_eq!(ab.check("https://custom.example.com/x.js", "https://news.test/", "script"), Verdict::Block);

        // A list file changed.
        std::fs::write(list_path(dir.path(), &a.url), "||new.example.com^\n||newer.example.com^").unwrap();
        let ab = started(dir.path());
        assert!(ab.refresh(|| ([a.clone(), b.clone()].to_vec(), "||custom.example.com^".into())).unwrap().is_some());
        assert_eq!(ab.check("https://new.example.com/x.js", "https://news.test/", "script"), Verdict::Block);
    }

    #[test]
    fn a_stale_list_that_cant_be_downloaded_builds_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let subs = [sub(dir.path(), "a", "||ads.example.com^")];
        let old = std::time::SystemTime::now() - 2 * MAX_AGE;
        std::fs::File::options().write(true).open(list_path(dir.path(), &subs[0].url)).unwrap().set_modified(old).unwrap();
        started(dir.path()).refresh(|| (subs.to_vec(), "".into())).unwrap();
        assert_eq!(started(dir.path()).refresh(|| (subs.to_vec(), "".into())).unwrap(), None);
    }

    #[test]
    fn a_cache_from_before_the_fingerprint_blocks_until_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let subs = [sub(dir.path(), "a", "||ads.example.com^")];
        let mut set = FilterSet::new(false);
        set.add_filter_list("||old.example.com^".to_owned(), ParseOptions::default());
        std::fs::write(dir.path().join("engine.dat"), Engine::new_with_filter_set(set).serialize()).unwrap();

        let ab = AdBlock::new(dir.path().into());
        assert!(ab.load_cached());
        assert_eq!(ab.check("https://old.example.com/x.js", "https://news.test/", "script"), Verdict::Block);
        assert_eq!(ab.refresh(|| (subs.to_vec(), "".into())).unwrap(), Some(1));
        assert_eq!(ab.check("https://ads.example.com/x.js", "https://news.test/", "script"), Verdict::Block);
        assert_eq!(started(dir.path()).refresh(|| (subs.to_vec(), "".into())).unwrap(), None);
    }
}
