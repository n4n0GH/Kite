//! Process-wide application state shared by the QML singletons and the
//! C++ network hooks.

use kite_core::adblock::AdBlock;
use kite_core::shared::Shared;
use kite_core::webext::runtime::Runtime;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

pub struct App {
    pub shared: Shared,
    pub runtime: Mutex<Runtime>,
    pub passwords: Mutex<kite_core::passwords::PasswordStore>,
    /// Saved addresses for form autofill ("browsing.formFill").
    pub formfill: Mutex<kite_core::formfill::FormFillStore>,
    /// Screen kept on for tabs holding a Screen Wake Lock.
    pub screen: Mutex<kite_core::screensaver::ScreenInhibitor>,
    pub adblock: Arc<AdBlock>,
    /// "web.doNotTrack", read by the network interceptor on every request.
    pub do_not_track: std::sync::atomic::AtomicBool,
    /// "privacy.sendReferer", read by the network interceptor.
    pub send_referer: std::sync::atomic::AtomicBool,
    /// "privacy.cookies" as `cookie_policy()`, read by the cookie filter.
    pub cookie_policy: std::sync::atomic::AtomicU8,
    /// The privacy settings the network layer reads ("privacy.*").
    pub privacy: Privacy,
    /// Dangerous-site protection ("browsing.safeBrowsing").
    pub safe_browsing: Arc<kite_core::safebrowsing::SafeBrowsing>,
    /// Wakes the safe browsing updater (a setting changed).
    pub safe_browsing_wake: Arc<(Mutex<bool>, std::sync::Condvar)>,
    /// Certificates that were withdrawn ("privacy.revokedCertificates"); None without a folder
    /// to keep the lists in.
    pub revocations: Option<Arc<kite_core::revocation::Revocations>>,
    /// Parental controls, as this profile is held to them.
    pub parental: ParentalSession,
    pub qwebchannel_js: OnceLock<String>,
    /// URLs passed on the command line.
    pub initial_urls: Vec<String>,
    pub private: bool,
}

static APP: OnceLock<App> = OnceLock::new();

/// What the kite:config page's changes have to come with: only that page has it.
pub fn config_token() -> &'static str {
    static TOKEN: OnceLock<String> = OnceLock::new();
    TOKEN.get_or_init(kite_core::config::secret)
}

/// What kite:welcome's messages have to come with (WebTab hands them on).
pub fn welcome_token() -> &'static str {
    static TOKEN: OnceLock<String> = OnceLock::new();
    TOKEN.get_or_init(kite_core::config::secret)
}

/// The key the warning pages' "continue anyway" links carry. Web pages can
/// navigate to `kite:` addresses too, so without it any page could switch
/// off a warning for a site of its choosing.
pub fn warning_key() -> &'static str {
    static KEY: OnceLock<String> = OnceLock::new();
    KEY.get_or_init(kite_core::config::secret)
}

/// What `--factory` did, to say so in the first window.
pub static STARTUP_NOTICE: Mutex<String> = Mutex::new(String::new());

/// `--no-plugins`: nothing of any plugin runs in this session, and what's stored
/// about them stays as it is.
pub static NO_PLUGINS: AtomicBool = AtomicBool::new(false);

/// `--debug`: tools for looking into Kite (Settings → Browsing → Dangerous
/// Sites: the lists checked against).
pub static DEBUG: AtomicBool = AtomicBool::new(false);
/// Parental controls were changed outside Kite and put back as this Kite started.
pub static PARENTAL_RESTORED: AtomicBool = AtomicBool::new(false);

/// KNotification needs an event description file to show desktop notifications.
fn install_notifyrc() {
    let Some(base) = directories::BaseDirs::new() else { return };
    let path = base.data_dir().join("knotifications6").join("kite.notifyrc");
    if path.exists() {
        return;
    }
    if let Err(e) = kite_core::util::write_atomic(
        &path,
        b"[Global]\nIconName=internet-web-browser\nComment=Kite Web Browser\nName=Kite\n\n[Event/notification]\nName=Web notification\nComment=A website or extension sent a notification\nAction=Popup\n",
    ) {
        log::warn!("notifications: {} couldn't be written: {e}", path.display());
    }
}

pub fn init(profile: &str, initial_urls: Vec<String>, private: bool) -> anyhow::Result<()> {
    init_app(profile, initial_urls, private)
}

/// This Kite's hold on its profile, until `Browser.listenForStarts` puts it to work.
pub static INSTANCE: Mutex<Option<kite_core::instance::Instance>> = Mutex::new(None);

fn init_app(profile: &str, initial_urls: Vec<String>, private: bool) -> anyhow::Result<()> {
    install_notifyrc();
    let profile = if private { kite_core::Profile::open_private(profile)? } else { kite_core::Profile::open(profile)? };
    let shared = Shared::open(profile.clone())?;
    // What removed containers kept, before any container is in use (containers.rs).
    {
        let listed: Vec<String> = shared
            .settings()
            .get("privacy.containerList")
            .as_array()
            .map(|list| list.iter().filter_map(|c| c["id"].as_str().map(str::to_owned)).collect())
            .unwrap_or_default();
        if let Ok(profiles) = kite_core::profiles::Profiles::open() {
            profiles.adopt_old_cache(&profile.name);
        }
        let cache = crate::containers::profile_cache_dir(&profile.name);
        crate::containers::tidy(profile.root(), cache.as_deref(), &listed);
        crate::containers::remove_shared_caches();
    }
    // Cookies sealed on disk (sealed.rs): decided before any profile or engine is made.
    crate::sealed::init(profile.root(), shared.settings().get_bool("privacy.sealCookies"), private);
    {
        let mut trouble = crate::sealed::trouble();
        // (What couldn't be read of the profile's own files, kept beside the new ones.)
        let kept: Vec<String> = kite_core::util::take_set_aside().iter().map(|p| p.display().to_string()).collect();
        if !kept.is_empty() {
            trouble = format!("Some of this profile's files are damaged. Kite started without what is in them, and kept them: {}", kept.join(", "));
        }
        let mut notice = STARTUP_NOTICE.lock().unwrap_or_else(|e| e.into_inner());
        if !trouble.is_empty() && notice.is_empty() {
            *notice = trouble;
        }
    }
    let mut runtime = Runtime::new(shared.clone())?;
    runtime.may_clear_history = Box::new(|| app().parental.allows(kite_core::parental::Permission::ClearHistory));
    runtime.blocking.take_calls(Box::new(crate::extensions::call_while_asked));
    if let Err(e) = runtime.blocking.start() {
        log::warn!("blocking webRequest unavailable: {e}");
    }
    let passwords = Mutex::new(kite_core::passwords::PasswordStore::open(&shared.db())?);
    let formfill = Mutex::new(kite_core::formfill::FormFillStore::open(&shared.db())?);
    let adblock = Arc::new(AdBlock::new(profile.path("adblock")));
    {
        let s = shared.settings();
        adblock.set_enabled(s.get_bool("adblock.enabled"));
        adblock.set_allowlist(serde_json::from_value(s.get("adblock.allowlist")).unwrap_or_default());
    }
    adblock.load_cached();
    let (do_not_track, send_referer, cookie_policy) = {
        let s = shared.settings();
        (s.get_bool("web.doNotTrack").into(), s.get_bool("privacy.sendReferer").into(), cookie_policy(&s.get_str("privacy.cookies")).into())
    };
    let privacy = Privacy::default();
    for key in Privacy::KEYS {
        privacy.apply(key, &shared.settings().get(key));
    }
    // Ecosia joined the built-in engines: added once to profiles from before it.
    {
        const KNOWN: &str = "search.ecosiaOffered";
        if shared.settings().get(KNOWN).is_null() {
            let _ = kite_core::search::add_builtin_if_missing(&shared.db(), "Ecosia");
            let _ = shared.settings().set(KNOWN, serde_json::Value::Bool(true));
        }
    }
    // Zooms stored as a site's own though equal to the default (resetting used
    // to store them) aren't one.
    {
        let default_zoom = shared.settings().get_i64("appearance.defaultZoom");
        let _ = kite_core::sitesettings::forget_default_zoom(&shared.db(), default_zoom);
    }
    privacy.load_site_rules(&shared);
    let safe_browsing = Arc::new(kite_core::safebrowsing::SafeBrowsing::new(profile.path("safebrowsing")));
    {
        let s = shared.settings();
        safe_browsing.configure(kite_core::safebrowsing::Mode::parse(&s.get_str("browsing.safeBrowsing")), &s.get_str("browsing.safeBrowsingKey"));
    }
    safe_browsing.load_cached();
    let safe_browsing_wake = Arc::new((Mutex::new(false), std::sync::Condvar::new()));
    spawn_safe_browsing_updater(safe_browsing.clone(), safe_browsing_wake.clone());
    // (Downloads nothing before kweb runs, which is who asks: `kwebview.rs`.)
    let revocations = kite_core::revocation::Revocations::of_kite().ok().map(Arc::new);
    if let Some(revocations) = &revocations {
        revocations.set_on(shared.settings().get_bool("privacy.revokedCertificates"));
    }
    let parental = ParentalSession::start(&profile.name);
    parental.keep_search_engine_usable(&shared);
    if parental.is_child() {
        show_with_kweb_at_first(&shared);
    }
    APP.set(App {
        shared,
        runtime: Mutex::new(runtime),
        passwords,
        formfill,
        screen: Mutex::default(),
        adblock,
        do_not_track,
        send_referer,
        cookie_policy,
        privacy,
        safe_browsing,
        safe_browsing_wake,
        revocations,
        parental,
        qwebchannel_js: OnceLock::new(),
        initial_urls,
        private,
    })
    .map_err(|_| anyhow::anyhow!("already initialised"))?;
    Ok(())
}

/// "web.autoplay" value → what may play of itself: 1 = all, 2 = what is silent, 3 = nothing.
pub fn autoplay_rule(setting: &str) -> u8 {
    match setting {
        "all" => 1,
        "none" => 3,
        _ => 2,
    }
}

/// "privacy.cookies" value → policy for the cookie filter (glue.cpp).
pub fn cookie_policy(setting: &str) -> u8 {
    match setting {
        "none" => 2,
        "noThirdParty" => 1,
        _ => 0,
    }
}

pub fn app() -> &'static App {
    APP.get().expect("state::init must run first")
}

impl App {
    /// Whether an extension has a say in what becomes of pages' requests: a listener for
    /// them, or rules. Never waits: while the runtime is busy the answer is yes, and who
    /// asks finds out where waiting holds nothing up.
    pub fn extensions_judge_requests(&self) -> bool {
        match self.runtime.try_lock() {
            Ok(runtime) => runtime.judges_requests(),
            Err(std::sync::TryLockError::Poisoned(runtime)) => runtime.into_inner().judges_requests(),
            Err(std::sync::TryLockError::WouldBlock) => true,
        }
    }

    pub fn runtime(&self) -> MutexGuard<'_, Runtime> {
        self.runtime.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn adblock_inputs(&self) -> kite_core::adblock::Inputs {
        let s = self.shared.settings();
        (serde_json::from_value(s.get("adblock.subscriptions")).unwrap_or_default(), s.get_str("adblock.customRules"))
    }

    /// Rebuild the content blocker from settings on a worker thread (`AdBlock::rebuild`).
    pub fn reload_adblock(&self, again: bool, done: impl FnOnce(anyhow::Result<(usize, Vec<String>)>) + Send + 'static) {
        std::thread::spawn(move || done(app().adblock.rebuild(|| app().adblock_inputs(), again)));
    }

    /// At start: update the lists on a worker thread, and rebuild the content
    /// blocker only if the cached engine is out of date (`done` isn't called if not).
    pub fn refresh_adblock(&self, done: impl FnOnce(anyhow::Result<(usize, Vec<String>)>) + Send + 'static) {
        std::thread::spawn(move || match app().adblock.refresh(|| app().adblock_inputs()) {
            Ok(None) => {}
            Ok(Some(lines)) => done(Ok((lines, vec![]))),
            Err(e) => done(Err(e)),
        });
    }
}

/// The page that asks whether `http` will do, as there is no https. `to`: the other site it
/// leads on to.
pub fn https_only_question(http: &url::Url, to: Option<&url::Url>) -> String {
    let mut query = url::form_urlencoded::Serializer::new(String::new());
    query.append_pair("url", http.as_str());
    if let Some(to) = to {
        query.append_pair("to", to.as_str());
    }
    format!("kite:https-only?{}", query.finish())
}

/// A host whose https address was Kite's idea.
pub struct Upgraded {
    at: std::time::Instant,
    /// The https address of a name that was typed alone; else HTTPS-only made https of an http
    /// address there.
    typed: Option<url::Url>,
}

impl Upgraded {
    /// For how long a load that fails is taken for that one.
    const HOLDS: std::time::Duration = std::time::Duration::from_secs(60);
}

/// Privacy settings read on every request (the interceptor runs on the UI
/// thread, so these are atomics), and HTTPS-only's session state.
#[derive(Default)]
pub struct Privacy {
    /// "privacy.globalPrivacyControl": the Sec-GPC header.
    pub gpc: AtomicBool,
    /// "privacy.stripTrackingParams": remove click/campaign IDs from page URLs.
    pub strip_params: AtomicBool,
    /// "privacy.httpsOnly": upgrade page loads to https.
    pub https_only: AtomicBool,
    /// Hosts the user chose to visit over plain http this session.
    pub http_allowed: Mutex<std::collections::HashSet<String>>,
    /// Hosts recently upgraded or typed as a name alone, so that a failed https load can go
    /// back to http ([`Privacy::instead_of_https`]).
    pub upgraded: Mutex<std::collections::HashMap<String, Upgraded>>,
    /// "privacy.siteCookieRules": the sites' cookie rules (Site Settings) apply.
    pub site_cookie_rules: AtomicBool,
    /// Host → rule (1 = allow, 2 = block, 3 = allow until Kite closes), read
    /// by the cookie filter on Chromium's network thread.
    pub cookie_rules: std::sync::RwLock<std::collections::HashMap<String, u8>>,
    /// "web.autoplay" as [`autoplay_rule`], and host → the site's own (Site Settings).
    pub autoplay: AtomicU8,
    pub autoplay_rules: std::sync::RwLock<std::collections::HashMap<String, u8>>,
    /// Host → the user agent chosen for it (Site Settings), as stored.
    pub site_user_agents: std::sync::RwLock<std::collections::HashMap<String, String>>,
    /// "engine.kwebOwnNameOnYouTube": kweb goes by its engine's name on YouTube.
    pub own_name_on_youtube: AtomicBool,
    /// "web.ownNameOnYouTube": QtWebEngine does.
    pub qtwebengine_on_youtube: AtomicBool,
    /// "web.userAgent" is Kite's own, so that kweb says it is Firefox.
    pub own_user_agent: AtomicBool,
    /// QtWebEngine's own user agent, naming it (set from QML once known).
    pub qtwebengine_user_agent: std::sync::RwLock<String>,
    /// The `Accept-Language` header the profiles were last given (browser.rs,
    /// `accept_language`), for the interceptor to send as well.
    pub accept_language: std::sync::RwLock<String>,
}

impl Privacy {
    pub const KEYS: [&'static str; 8] = [
        "privacy.globalPrivacyControl",
        "privacy.stripTrackingParams",
        "privacy.httpsOnly",
        "privacy.siteCookieRules",
        "engine.kwebOwnNameOnYouTube",
        "web.ownNameOnYouTube",
        "web.userAgent",
        "web.autoplay",
    ];

    /// Follow a setting change (unknown keys are ignored).
    pub fn apply(&self, key: &str, v: &serde_json::Value) {
        let on = v.as_bool().unwrap_or(false);
        match key {
            "privacy.globalPrivacyControl" => self.gpc.store(on, Relaxed),
            "privacy.stripTrackingParams" => self.strip_params.store(on, Relaxed),
            "privacy.httpsOnly" => self.https_only.store(on, Relaxed),
            "privacy.siteCookieRules" => self.site_cookie_rules.store(on, Relaxed),
            "engine.kwebOwnNameOnYouTube" => self.own_name_on_youtube.store(on, Relaxed),
            "web.ownNameOnYouTube" => self.qtwebengine_on_youtube.store(on, Relaxed),
            "web.autoplay" => self.autoplay.store(autoplay_rule(v.as_str().unwrap_or("")), Relaxed),
            "web.userAgent" => {
                let chosen = v.as_str().unwrap_or("").trim();
                self.own_user_agent.store(chosen.is_empty() || chosen == kite_core::util::QTWEBENGINE_USER_AGENT, Relaxed);
            }
            _ => {}
        }
    }

    /// The https URL a page load of `url` goes to instead, if HTTPS-only
    /// upgrades it.
    pub fn upgrade(&self, url: &str) -> Option<String> {
        if !self.https_only.load(Relaxed) {
            return None;
        }
        let host = kite_core::util::host_of(url);
        if self.http_allowed.lock().unwrap_or_else(|e| e.into_inner()).contains(&host) {
            return None;
        }
        let to = kite_core::privacy::https_upgrade(url)?;
        self.upgraded.lock().unwrap_or_else(|e| e.into_inner()).insert(host, Upgraded { at: std::time::Instant::now(), typed: None });
        Some(to)
    }

    /// The user typed an address, and `url` is loaded: that of a name with no scheme (`alone`),
    /// or what they typed.
    pub fn typed(&self, url: &str, alone: bool) {
        let host = kite_core::util::host_of(url);
        let mut upgraded = self.upgraded.lock().unwrap_or_else(|e| e.into_inner());
        match url::Url::parse(url) {
            Ok(url) if alone => {
                upgraded.insert(host, Upgraded { at: std::time::Instant::now(), typed: Some(url) });
            }
            // (Now https is their word.)
            _ if upgraded.get(&host).is_some_and(|u| u.typed.is_some()) => {
                upgraded.remove(&host);
            }
            _ => {}
        }
    }

    /// No secure connection came about for a page load of `url` (nobody answered; not: with a
    /// certificate that isn't trusted). Where to go instead, if https was Kite's idea and not
    /// the user's or the link's: with HTTPS-only to the page that asks whether http will do,
    /// else to the http address at once, for a name that was typed.
    pub fn instead_of_https(&self, url: &str) -> Option<String> {
        let https = url::Url::parse(url).ok().filter(|u| u.scheme() == "https")?;
        let mut http = https.clone();
        http.set_scheme("http").ok()?;
        let host = kite_core::util::host_of(url);
        let mut upgraded = self.upgraded.lock().unwrap_or_else(|e| e.into_inner());
        let known = upgraded.get(&host).filter(|u| u.at.elapsed() < Upgraded::HOLDS && u.typed.as_ref().is_none_or(|typed| *typed == https))?;
        let typed = known.typed.is_some();
        let https_only = self.https_only.load(Relaxed);
        if https_only && !self.http_allowed.lock().unwrap_or_else(|e| e.into_inner()).contains(&host) {
            return Some(https_only_question(&http, None));
        }
        // (Once: a site whose http address leads back to the https one would go round for ever.)
        (typed && upgraded.remove(&host).is_some()).then(|| http.into())
    }

    /// Reload the sites' cookie rules and user agents (after a site setting changed).
    pub fn load_site_rules(&self, shared: &Shared) {
        *self.site_user_agents.write().unwrap_or_else(|e| e.into_inner()) = kite_core::sitesettings::user_agents(&shared.db()).unwrap_or_default();
        let sites = kite_core::sitesettings::all(&shared.db()).unwrap_or_default();
        let of = |rule: fn(&kite_core::sitesettings::SiteSettings) -> i64| {
            sites.iter().map(|(host, s)| (host.clone(), rule(s))).filter(|(_, rule)| (1..=3).contains(rule)).map(|(host, rule)| (host, rule as u8)).collect()
        };
        *self.cookie_rules.write().unwrap_or_else(|e| e.into_inner()) = of(|s| s.cookies);
        *self.autoplay_rules.write().unwrap_or_else(|e| e.into_inner()) = of(|s| s.autoplay);
    }

    /// The user agent kweb has for `host` alone, if any: the one chosen for it, else its
    /// engine's own name on YouTube (see `kite_core::util::is_youtube` and
    /// `kite_core::util::resolve_kweb_user_agent`; `servo`: Servo's own).
    pub fn site_user_agent_kweb(&self, host: &str, servo: &str) -> Option<String> {
        let chosen = self.site_user_agents.read().unwrap_or_else(|e| e.into_inner()).get(host).cloned().unwrap_or_default();
        if !chosen.trim().is_empty() {
            return Some(kite_core::util::resolve_kweb_user_agent(&chosen, servo));
        }
        // (Under its own name on YouTube, unless the user chose one for all sites.)
        let own_name = self.own_name_on_youtube.load(Relaxed) && self.own_user_agent.load(Relaxed) && kite_core::util::is_youtube(host);
        own_name.then(|| servo.to_owned())
    }

    /// The user agent chosen for `host` (exactly that host, as the rest of
    /// its site settings), if any, in QtWebEngine.
    pub fn site_user_agent(&self, host: &str) -> Option<String> {
        let chosen = self.site_user_agents.read().unwrap_or_else(|e| e.into_inner()).get(host)?.clone();
        let ua = kite_core::util::resolve_user_agent(&chosen, &self.qtwebengine_user_agent.read().unwrap_or_else(|e| e.into_inner()));
        (!ua.is_empty()).then_some(ua)
    }

    /// QtWebEngine's own name, if that is what YouTube is to hear (see `kite_core::util::is_youtube`).
    pub fn youtube_user_agent(&self) -> Option<String> {
        let own = self.qtwebengine_user_agent.read().unwrap_or_else(|e| e.into_inner()).clone();
        (self.qtwebengine_on_youtube.load(Relaxed) && !own.is_empty()).then_some(own)
    }

    /// The cookie rule for `host` (or the closest parent domain with one):
    /// 0 = none (the global policy applies).
    pub fn cookie_rule(&self, host: &str) -> u8 {
        if !self.site_cookie_rules.load(Relaxed) {
            return 0;
        }
        let rules = self.cookie_rules.read().unwrap_or_else(|e| e.into_inner());
        let mut h = host.trim_start_matches('.');
        loop {
            if let Some(r) = rules.get(h) {
                return *r;
            }
            match h.split_once('.') {
                Some((_, parent)) if parent.contains('.') => h = parent,
                _ => return 0,
            }
        }
    }

    /// Hosts whose cookies go when Kite closes (rule 3).
    pub fn session_cookie_hosts(&self) -> Vec<String> {
        if !self.site_cookie_rules.load(Relaxed) {
            return vec![];
        }
        self.cookie_rules.read().unwrap_or_else(|e| e.into_inner()).iter().filter(|(_, r)| **r == 3).map(|(h, _)| h.clone()).collect()
    }

    pub fn allow_http(&self, host: &str) {
        self.http_allowed.lock().unwrap_or_else(|e| e.into_inner()).insert(host.to_owned());
    }
}

/// Keeps the safe browsing lists up to date: an update now, then when the
/// lists are due (or when the setting changes).
fn spawn_safe_browsing_updater(sb: Arc<kite_core::safebrowsing::SafeBrowsing>, wake: Arc<(Mutex<bool>, std::sync::Condvar)>) {
    std::thread::Builder::new()
        .name("safebrowsing".into())
        .spawn(move || loop {
            let wait = sb.update().min(std::time::Duration::from_secs(3600));
            let (lock, cvar) = &*wake;
            let mut woken = lock.lock().unwrap_or_else(|e| e.into_inner());
            if !*woken {
                woken = cvar.wait_timeout(woken, wait).unwrap_or_else(|e| e.into_inner()).0;
            }
            *woken = false;
        })
        .ok();
}

/// After "browsing.safeBrowsing*" changed.
pub fn safe_browsing_changed() {
    let a = app();
    {
        let s = a.shared.settings();
        a.safe_browsing.configure(kite_core::safebrowsing::Mode::parse(&s.get_str("browsing.safeBrowsing")), &s.get_str("browsing.safeBrowsingKey"));
    }
    let (lock, cvar) = &*a.safe_browsing_wake;
    *lock.lock().unwrap_or_else(|e| e.into_inner()) = true;
    cvar.notify_one();
}

/// A child's profile starts out with kweb showing its pages (since
/// 2026-12-20): once, so that the parent can have it otherwise in Settings. (A setting that
/// is as it would be by itself isn't stored, so that it was chosen can't be told later.)
fn show_with_kweb_at_first(shared: &Shared) {
    let mut settings = shared.settings();
    if !settings.get_bool("engine.kwebSetForChild") {
        let _ = settings.set("engine.kwebSetForChild", true.into());
        let _ = settings.set("engine.kweb", true.into());
    }
}

/// Parental controls as this Kite follows them (`kite_core::parental`).
pub struct ParentalSession {
    /// What this profile is held to; None for one that isn't a child's.
    child: Arc<std::sync::RwLock<Option<kite_core::parental::Restrictions>>>,
    /// The parent gave the password in Settings: until it's locked again, the limits
    /// on what may be done here are lifted. (The site filter stays.)
    pub unlocked: AtomicBool,
    pub filter: Arc<kite_core::parental::SiteFilter>,
    /// Wakes the lists' updater: 1 to look again, 2 to fetch them all anew.
    wake: Arc<(Mutex<u8>, std::sync::Condvar)>,
}

impl ParentalSession {
    /// For the profile of that name. (A private session, `private-<pid>`, is nobody's.)
    fn start(profile: &str) -> Self {
        let store = kite_core::parental::Parental::open().ok();
        let restrictions = store.as_ref().and_then(|p| p.restrictions(profile));
        let filter = Arc::new(match store {
            Some(store) => kite_core::parental::SiteFilter::of(store),
            // (A folder of Kite's own making, not a name in /tmp anybody could have put there first.)
            None => kite_core::parental::SiteFilter::new(
                kite_core::util::private_temp_dir()
                    .map(|d| d.join("sitefilter"))
                    .unwrap_or_else(|_| std::env::temp_dir().join(format!("kite-sitefilter-{}", std::process::id()))),
            ),
        });
        filter.configure(restrictions.as_ref());
        if let Some(r) = &restrictions {
            filter.load_cached(&r.lists);
        }
        let child = Arc::new(std::sync::RwLock::new(restrictions));
        let wake = Arc::new((Mutex::new(0u8), std::sync::Condvar::new()));
        let (lists_of, filter2, wake2) = (child.clone(), filter.clone(), wake.clone());
        // The lists: fetched when missing or old, now and twice a day while Kite runs.
        std::thread::Builder::new()
            .name("sitefilter".into())
            .spawn(move || loop {
                let (lock, cvar) = &*wake2;
                let force = std::mem::take(&mut *lock.lock().unwrap_or_else(|e| e.into_inner())) == 2;
                let lists = lists_of.read().unwrap_or_else(|e| e.into_inner()).as_ref().filter(|r| r.block_adult).map(|r| r.lists.clone());
                if let Some(lists) = lists {
                    filter2.refresh(&lists, force);
                }
                let asked = lock.lock().unwrap_or_else(|e| e.into_inner());
                if *asked == 0 {
                    let _ = cvar.wait_timeout(asked, std::time::Duration::from_secs(12 * 3600));
                }
            })
            .ok();
        Self { child, unlocked: AtomicBool::new(false), filter, wake }
    }

    pub fn is_child(&self) -> bool {
        self.child.read().unwrap_or_else(|e| e.into_inner()).is_some()
    }

    pub fn restrictions(&self) -> Option<kite_core::parental::Restrictions> {
        self.child.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Whether that may be done in this profile right now.
    pub fn allows(&self, what: kite_core::parental::Permission) -> bool {
        self.unlocked.load(Relaxed) || self.child.read().unwrap_or_else(|e| e.into_inner()).as_ref().is_none_or(|r| r.allows(what))
    }

    /// Private windows: never in a child's profile, whatever the parent unlocked.
    pub fn allows_private_windows(&self) -> bool {
        !self.is_child()
    }

    /// What this profile is held to changed (Settings): followed from here on.
    pub fn set(&self, restrictions: Option<kite_core::parental::Restrictions>) {
        self.filter.configure(restrictions.as_ref());
        *self.child.write().unwrap_or_else(|e| e.into_inner()) = restrictions;
        self.update_lists(false);
    }

    /// Has the updater look at the lists now (`force`: fetch them all anew).
    pub fn update_lists(&self, force: bool) {
        let (lock, cvar) = &*self.wake;
        let mut asked = lock.lock().unwrap_or_else(|e| e.into_inner());
        *asked = (*asked).max(if force { 2 } else { 1 });
        cvar.notify_one();
    }

    /// With safe search on, a search engine that can't be held to it is blocked: if
    /// that's the one the address bar searches with, DuckDuckGo takes its place. Gives
    /// its name then.
    pub fn keep_search_engine_usable(&self, shared: &Shared) -> Option<&'static str> {
        const INSTEAD: &str = "DuckDuckGo";
        if !self.restrictions().is_some_and(|r| r.safe_search) {
            return None;
        }
        let name = shared.settings().get_str("general.searchEngine");
        let engines = kite_core::search::load_engines(&shared.db()).unwrap_or_default();
        let blocked = |e: &kite_core::search::SearchEngine| {
            self.filter.check(&kite_core::util::host_of(&e.url.replace("%s", "x"))) == Some(kite_core::parental::Blocked::Search)
        };
        engines.iter().find(|e| e.name == name).filter(|e| blocked(e))?;
        log::info!("parental controls: {name} can't be held to safe search; searching with {INSTEAD}");
        let _ = shared.settings().set("general.searchEngine", INSTEAD.into());
        Some(INSTEAD)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn where_to_go_when_https_does_not_work() {
        let p = Privacy::default();
        let instead = |url: &str| p.instead_of_https(url);
        // An address given as https stays that.
        assert_eq!(instead("https://a.example/x"), None);
        // A name typed alone: http, once.
        p.typed("https://a.example/x?y", true);
        assert_eq!(instead("https://a.example/z"), None, "a link of the page's");
        assert_eq!(instead("https://b.example/x?y"), None, "another site");
        assert_eq!(instead("http://a.example/x?y"), None, "it was http that failed");
        assert_eq!(instead("https://a.example/x?y").as_deref(), Some("http://a.example/x?y"));
        assert_eq!(instead("https://a.example/x?y"), None, "the http address led back to https");
        p.typed("https://a.example/x?y", true);
        p.typed("https://a.example/x?y", false);
        assert_eq!(instead("https://a.example/x?y"), None, "typed with https now");
        p.typed("https://a.example:8080/", true);
        assert_eq!(instead("https://a.example:8080/").as_deref(), Some("http://a.example:8080/"));
        // With HTTPS-only the user is asked, for a link as well, as often as it comes to that.
        p.https_only.store(true, Relaxed);
        let asks = Some("kite:https-only?url=http%3A%2F%2Fa.example%2Fx".to_owned());
        p.typed("https://a.example/x", true);
        assert_eq!((instead("https://a.example/x"), instead("https://a.example/x")), (asks.clone(), asks));
        assert_eq!(p.upgrade("http://c.example/").as_deref(), Some("https://c.example/"));
        assert_eq!(instead("https://c.example/").as_deref(), Some("kite:https-only?url=http%3A%2F%2Fc.example%2F"));
        // Told that http will do: not again this time.
        p.allow_http("a.example");
        assert_eq!(p.upgrade("http://a.example/x"), None);
        assert_eq!(instead("https://a.example/x").as_deref(), Some("http://a.example/x"));
        assert_eq!(instead("https://a.example/x"), None);
    }
}
