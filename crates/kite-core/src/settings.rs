//! User preferences, stored as a flat JSON object with typed defaults.
//! Mirrors the most important groups of Falkon's preferences dialog.

use serde_json::{json, Map, Value};
use std::path::PathBuf;

pub struct Settings {
    path: PathBuf,
    values: Map<String, Value>,
}

pub fn defaults() -> Map<String, Value> {
    // (A home that has no such folders named, as a new one beside an AppImage: files went
    // loose into the home itself.)
    let downloads = directories::UserDirs::new().map(|u| u.download_dir().map_or_else(|| u.home_dir().join("Downloads"), |p| p.to_owned()));
    let downloads = downloads.map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    let v = json!({
        // General
        "general.homepage": "kite:start",
        "general.newTabPage": "kite:start",
        "general.startup": "restore",          // "homepage" | "blank" | "restore" | "speeddial"
        // Home and new tab page: an address ("url") or a local HTML file
        // ("file"), used in place or copied into the profile (startpage.rs).
        "general.homepageMode": "url",
        "general.newTabPageMode": "url",
        "startpage.home.file": "",
        "startpage.home.copy": false,
        "startpage.newtab.file": "",
        "startpage.newtab.copy": false,
        "general.searchEngine": "DuckDuckGo",
        // The first-launch page (kite:welcome): "pending" in a new profile until
        // it's finished or left; profiles from before it are "done".
        "general.welcome": "done",
        "general.searchFromLocationBar": true,
        "general.showSearchSuggestions": true,
        "general.doubleClickSelectsAll": true, // in the address bar, as in Falkon; off, a word
        "general.crashReportNotice": true,     // the crash report dialog at the start after a crash
        // Appearance
        "appearance.showBookmarksToolbar": true,
        "appearance.showStatusBar": true,
        "appearance.showMenuBar": false,
        // The sidebar and docked developer tools slide in and out; off, they are there or gone at once.
        "appearance.panelAnimations": true,
        // A crashed tab and a page that could not be loaded show a start-up screen of the
        // 1990s with what is known of it and a prompt (PostScreen.qml); off, the plain
        // message and the engine's own error page.
        "appearance.retroErrorScreens": true,
        // Navigation toolbar contents, in order (Customize Toolbar…).
        "toolbar.items": ["back", "forward", "reload", "home", "urlbar", "extensions", "downloads", "menu"],
        "appearance.defaultZoom": 100,
        "appearance.forceDarkMode": false,
        // Thin page scrollbars that widen on hover and hide while idle (needs a restart).
        "appearance.overlayScrollbars": true,
        // Tabs
        "tabs.position": "top",                // "top" | "belowToolbar" | "bottom" | "vertical" (left) | "verticalRight"
        "tabs.hideWhenSingle": false,
        "tabs.openPopupsInTabs": false,
        // What is opened from the current tab (its source, say) comes right after it. Not Ctrl+T or the + button.
        "tabs.newTabAfterActive": true,
        // Tabs opened from a link: "afterRelated" (after its tab and the tabs it
        // opened before, as Firefox does) | "afterOpener" (right after its tab) | "end".
        "tabs.linkTabPosition": "afterRelated",
        "tabs.closeWindowWithLastTab": false,
        "tabs.switchToNewTabFromLink": false,
        // Closing a tab opened from another goes back to that one.
        "tabs.selectOpenerOnClose": true,
        // Tabs sent to a saved session (the tab menu's "Send to Session") stay open here too.
        "tabs.keepWhenSentToSession": false,
        // Browsing
        "web.javascript": true,
        "web.autoloadImages": true,
        "web.localStorage": true,
        "web.autoplay": "silent",             // what plays of itself: "all" | "silent" (muted or without sound) | "none"
        "web.pointerLock": true,              // pages may lock the mouse pointer (games; cpp/pointerlock.cpp)
        "web.spatialNavigation": false,
        "web.smoothScrolling": true,
        "web.dnsPrefetch": false,             // looks up every link on a page (Settings → Privacy)
        "web.printBackgrounds": true,
        "web.pdfViewer": true,                // PDF documents open in the tab; off: they download
        "web.userAgent": "",
        "web.languages": "",                  // the languages pages are asked for ("de, en-US, en"); "" = the system's
        // Google's sign-in refuses Kite unless it appears as Firefox there.
        "web.googleSignIn": true,
        "web.ownNameOnYouTube": true,
        "devtools.place": "right",             // "right" | "bottom" | "window"
        "devtools.width": 520,
        "devtools.height": 320,
        "devtools.consoleTimes": true,        // when each line was written, beside it
        // Rulers and layout grids over the page (kweb's developer tools).
        "devtools.netColumns": {},            // the network list's column widths set by dragging (method, kind, state, time, line)
        "devtools.rulers": false,
        "devtools.columns": "off",            // "off" | "bootstrap" | "material" | "960-12" | "960-16" | "custom"
        "devtools.customColumns": "12 24 24 0", // columns, gutter, margin, widest (0: no limit)
        "devtools.squareGrid": 0,             // pixels, 0 for none
        "devtools.baseline": 0,               // pixels, 0 for none
        "devtools.gridColor": "#ff00c8",
        // The device last used: width, height (the page's pixels), pixel ratio, whose
        // user agent ("own" | "iphone" | "ipad" | "android") and "touch" or "mouse".
        "devtools.deviceSize": "375 667 2 iphone touch",
        "browsing.formFill": true,
        "tabs.fillWidth": false,
        // Horizontal tabs drawn by the application style (Breeze, Oxygen, …) instead of Kite.
        "tabs.styleDrawn": false,
        // Links open as children of their tab, in vertical tab lists.
        "tabs.tree": false,
        // Vertical tab lists show icons only, and the whole list while the pointer is on them.
        "tabs.autoCollapse": false,
        // Speed dial: tiles the user added ([{url, title}], shown first) and
        // most-visited sites the user removed ([url]).
        "speeddial.showTiles": true,
        "privacy.protocolHandlers": true,
        // In private windows, pages from the history: among the start page's
        // tiles, and among the address bar's suggestions.
        "privacy.privateHistoryTiles": false,
        "privacy.privateHistorySuggestions": false,
        "privacy.privateNotifications": false,  // from pages and downloads in private windows
        "privacy.privateWindowColor": true,     // purple chrome and titlebar, to tell them apart
        "privacy.privateWindowHideFromCapture": true, // KDE: kept out of screenshots and recordings (kwin.rs)
        "speeddial.pinned": [],
        // The tiles' order after dragging ([url]); others follow.
        "speeddial.order": [],
        "speeddial.hidden": [],
        // Scroll distance per mouse wheel notch on pages, in px; 0 = the system's.
        "web.wheelScrollPixels": 0,
        // How far a touchpad scrolls pages, in percent of the usual (QtWebEngine's) distance.
        "web.touchpadSpeed": 100,
        // Settings → Shortcuts: action id → key sequences, for the actions
        // whose keys the user changed (the defaults live in Main.qml).
        "shortcuts": {},
        "tabs.unloadInactive": true,
        // (As Firefox's browser.tabs.min_inactive_duration_before_unload.)
        "tabs.unloadAfterMinutes": 10,
        "tabs.releaseIdleVideos": true,
        "tabs.keepAnimationFrames": true,
        "tabs.unloadKeepPinned": true,
        "browsing.formFillSave": true,
        "browsing.fileFolder": "last",         // where a page's file picker opens: "home" | "last" | "custom"
        "browsing.fileFolderPath": "",         // the "custom" folder
        "browsing.safeBrowsing": "off",        // "off" | "google" | "open" (safebrowsing.rs)
        "browsing.safeBrowsingKey": "",        // Google Safe Browsing API key
        "web.unblockContextMenu": true,       // Kite's menu where a page cancels it without its own (js/context_menu.js)
        "web.unblockSelection": true,         // selecting and copying text where a page stops it (js/text_unblock.js)
        "web.doNotTrack": true,
        "web.spellcheck": true,
        "web.spellcheckLanguages": ["system"], // "system": those the system is set to (util::spell_languages)
        "web.spellcheckWords": [],            // the user's own words (kweb's pages)
        // Privacy
        "privacy.saveHistory": true,
        "privacy.cookies": "noThirdParty",    // "all" | "noThirdParty" | "none"
        "privacy.clearOnExit": false,
        // What "Clear Recent History" starts out with: as it was last used. (The range:
        // "hour" | "today" | "week" | "all".)
        "privacy.clearRecent": {"range": "hour", "history": true, "cookies": true, "cache": true, "downloads": false, "closedTabs": false},
        "privacy.sealCookies": true,          // cookies sealed on disk, the key in KDE Wallet (from the next start)
        "privacy.windowCookies": true,         // kweb: a site's window the user used has its cookies in the page that opened it
        "privacy.sendReferer": true,
        // Tracking protection (Settings → Privacy)
        "privacy.globalPrivacyControl": true,  // Sec-GPC header, navigator.globalPrivacyControl
        "privacy.stripTrackingParams": true,   // fbclid, gclid, utm_* … removed from page URLs
        "privacy.blockPings": true,            // <a ping> click beacons
        "privacy.httpsOnly": true,             // upgrade page loads to https
        "privacy.revokedCertificates": true,   // refuse those withdrawn by who issued them (revocation.rs; kweb only)
        "privacy.webrtc": true,                // calls and data between browsers (kweb only)
        "privacy.webrtcPublicOnly": true,      // WebRTC doesn't reveal local network addresses
        "privacy.speechRecognition": true,     // speech to text, on this computer (kweb only)
        "privacy.push": true,                  // push messages, by the desktop's push service (kweb only)
        "privacy.dnsOverHttps": "off",         // "off" | "auto" (fall back to system DNS) | "secure"
        "privacy.dnsServer": "https://cloudflare-dns.com/dns-query",
        "privacy.proxy": "system",             // "system" | "none" | "manual" (restart)
        "privacy.proxyType": "socks5",         // "socks5" | "http"
        "privacy.proxyHost": "",
        "privacy.proxyPort": 1080,
        "privacy.siteCookieRules": false,      // sites' own cookie rules (Site Settings)
        "privacy.containers": false,           // container tabs: separate cookies and storage
        "privacy.antiFingerprinting": false,   // fingerprint protection, turned on per site
        "privacy.containerList": [
            {"id": "personal", "name": "Personal", "color": "#3daee9"},
            {"id": "work", "name": "Work", "color": "#f67400"},
            {"id": "banking", "name": "Banking", "color": "#27ae60"},
            {"id": "shopping", "name": "Shopping", "color": "#da4453"}
        ],
        // Passwords
        "passwords.save": true,
        "passwords.autofill": true,
        "passwords.generator": true,
        "passwords.generatorLength": 20,
        "passwords.generatorSymbols": true,
        // Downloads
        "downloads.directory": downloads,
        "downloads.askWhereToSave": false,
        // Show web pages with kweb, Kite's own engine (experimental), instead of
        // QtWebEngine. A tab can be switched either way by hand.
        "engine.kweb": false,
        // Whether that was switched on for a child's profile (state.rs), which is done once.
        "engine.kwebSetForChild": false,
        // The pages of each site run in a process of their own, in a sandbox; off: all in
        // Kite's own. Read when the engine starts.
        "engine.kwebProcesses": true,
        // kweb follows the older rules that the Acid3 test checks, in the four places
        // where today's standards say otherwise (crates/kweb: Config::acid3_rules).
        "engine.kwebAcid3Rules": true,
        // kweb goes by its engine's own name on YouTube and in its players on other sites
        // (util::is_youtube), where it says it is Firefox elsewhere.
        "engine.kwebOwnNameOnYouTube": true,
        // Extensions' content scripts in the pages kweb shows. A choice of its own: kweb
        // keeps such scripts in a world apart from the page, but not behind a wall as
        // QtWebEngine does (docs/kweb.md).
        "engine.kwebExtensions": true,
        // How many pages back (and forward) a kweb tab keeps alive, for an instant Back;
        // the others load again. Each keeps all of its memory (Servo's own default, 20,
        // let one tab hold gigabytes). Read when the engine starts.
        "engine.kwebBackForwardPages": 3,
        // A tab that has gone to another site lets go of the pages it kept of the site
        // it left, this many seconds after (kweb::set_left_site_release).
        "engine.kwebReleaseLeftSites": true,
        "engine.kwebLeftSiteSeconds": 30,
        "engine.kwebServiceWorkers": true,    // service workers in kweb's pages (kweb::set_service_workers)
        "engine.kwebCrossOriginIsolation": true,
        // kweb's pages move at most 60 frames a second, whatever the screen's rate (off:
        // at the screen's, as Chromium and Firefox; kweb::set_frame_rate_cap).
        "engine.kwebFrameRate60": false,
        // kweb decodes video on the graphics card where it can (VA-API); off: on the
        // processor (kweb::set_hardware_video_decoding).
        "engine.kwebHardwareVideo": true,
        "engine.kwebWidevine": true,
        // A page that would play protected video and finds no Widevine: the user is offered
        // to download it from Google (kite_core::widevine).
        "engine.offerWidevine": true,
        // kweb paints on the graphics card (and, where Kite's window draws with OpenGL on
        // EGL, hands it the pictures without a copy); off: on the CPU, as at first. Read
        // when the engine starts.
        "engine.kwebGpu": true,
        // Pages may use the graphics card themselves, by WebGPU. Off, as in Firefox on Linux,
        // which kweb says it is. For pages loaded from then on; needs `engine.kwebProcesses`.
        "engine.kwebWebGpu": false,
        // Form controls in kweb's pages drawn as the desktop's are (Breeze), where a
        // page does not style them itself; and in the desktop's accent colour (off:
        // Breeze's blue, whatever the desktop's is; pages can read the colour).
        "engine.kwebDesktopControls": true,
        "engine.kwebDesktopAccent": true,
        // Where Save Page As was last pointed ("": the downloads folder) and the kind of
        // file picked there: "complete" | "html" | "mhtml". Save page (Ctrl+S) saves that kind.
        "downloads.saveAsFolder": "",
        "downloads.saveAsFormat": "complete",
        "downloads.notifications": true,       // "Download complete", "Download failed" (and Plasma's download jobs)
        "downloads.autoRetry": true,           // one that breaks off is tried again by itself, a few times
        "downloads.askOnQuit": true,           // ask before Kite closes with downloads under way
        // Seconds before each try in a row that brought nothing new; after the last, the
        // download has failed. (Not in Settings.)
        "downloads.autoRetryDelays": [2, 5, 15, 30, 60],
        "downloads.notificationTimeout": 0,    // seconds a notification stays; 0 = the desktop's default
        "downloads.external": false,           // hand downloads to another program (external.rs)
        "downloads.externalProgram": "",
        "downloads.externalArguments": "%d",   // %d the address, %f the file's name
        // Content blocking
        "adblock.enabled": true,
        "adblock.subscriptions": [
            {"title": "EasyList", "url": "https://easylist.to/easylist/easylist.txt", "enabled": true},
            {"title": "EasyPrivacy", "url": "https://easylist.to/easylist/easyprivacy.txt", "enabled": true},
            {"title": "uBlock filters", "url": "https://ublockorigin.github.io/uAssets/filters/filters.min.txt", "enabled": true},
            {"title": "uBlock filters: Quick fixes", "url": "https://ublockorigin.github.io/uAssets/filters/quick-fixes.min.txt", "enabled": true},
            {"title": "uBlock filters: Privacy", "url": "https://ublockorigin.github.io/uAssets/filters/privacy.min.txt", "enabled": true},
            {"title": "uBlock filters: Badware risks", "url": "https://ublockorigin.github.io/uAssets/filters/badware.min.txt", "enabled": true},
            {"title": "uBlock filters: Unbreak", "url": "https://ublockorigin.github.io/uAssets/filters/unbreak.min.txt", "enabled": true}
        ],
        "adblock.customRules": "",
        "adblock.allowlist": [],
        // Extensions
        "extensions.enabled": true,
        "extensions.amoSpoofFirefox": true,
        "extensions.firefoxUserAgent": true,
        "extensions.siteInstalls": true,
        "extensions.unpinned": [],
        // A new window (only kite:config sets these; one that is restored has its own size)
        "window.width": 1280,
        "window.height": 840,
        "window.maximized": false
    });
    v.as_object().cloned().unwrap()
}

/// Settings that moved to a new key: (old, new). Stored values are carried
/// over on load (and written under the new key on the next save).
const RENAMED: &[(&str, &str)] = &[("appearance.tabPosition", "tabs.position")];

/// Kept in a profile that has been offered uBlock's lists, which older ones lacked.
const UBLOCK_LISTS_KNOWN: &str = "adblock.ublockLists";

/// Settings whose meaning moved elsewhere.
fn migrate(values: &mut Map<String, Value>) {
    // "Open links in background tabs" was the opposite of "Switch to tabs
    // opened from links"; only the latter is left.
    if let Some(Value::Bool(background)) = values.remove("tabs.openNewTabsInBackground") {
        if !background {
            values.insert("tabs.switchToNewTabFromLink".into(), Value::Bool(true));
        }
    }
    // Picture-in-picture and reader view became plugins: their actions have new names.
    if let Some(Value::Object(keys)) = values.get_mut("shortcuts") {
        if let Some(mine) = keys.remove("pictureInPicture") {
            keys.insert("pip.toggle".into(), mine);
        }
        if let Some(mine) = keys.remove("readerView") {
            keys.insert("reader-view.toggle".into(), mine);
        }
    }
    // And reader view's settings are the plugin's.
    for key in ["fontSize", "width", "font", "theme"] {
        if let Some(v) = values.remove(&format!("reader.{key}")) {
            values.entry(format!("{}{key}", crate::reader::PLUGIN_SETTINGS)).or_insert(v);
        }
    }
    // uBlock Origin's lists are in the defaults now, for profiles that chose their own lists too.
    // (Once: `set` marks a choice made since, and what's still the default has them anyway.)
    let wanted = defaults()["adblock.subscriptions"].clone();
    if !values.contains_key(UBLOCK_LISTS_KNOWN) && values.get("adblock.subscriptions") != Some(&wanted) {
        if let (Some(Value::Array(have)), Value::Array(wanted)) = (values.get_mut("adblock.subscriptions"), wanted) {
            for list in wanted {
                if !have.iter().any(|h| h["url"] == list["url"]) {
                    have.push(list);
                }
            }
        }
        values.insert(UBLOCK_LISTS_KNOWN.into(), Value::Bool(true));
    }
    // Settings nothing reads (web.pluginsEnabled: Pepper plugins, gone from Chromium).
    for old in ["tabs.showCloseButtons", "downloads.closeManagerOnFinish", "web.pluginsEnabled"] {
        values.remove(old);
    }
    // "In kweb, identify as Firefox" (engine.kwebFirefoxIdentity) became the user agent
    // choice's: Kite's own is the Firefox identity in kweb, and off was kweb naming Servo,
    // which is a choice there (2026-12-17).
    if let Some(identity) = values.remove("engine.kwebFirefoxIdentity") {
        let own = values.get("web.userAgent").and_then(Value::as_str).is_none_or(|ua| ua.trim().is_empty());
        if identity == Value::Bool(false) && own {
            values.insert("web.userAgent".into(), Value::String(crate::util::SERVO_USER_AGENT.into()));
        }
    }
    // "Use a common user agent" (privacy.genericUserAgent) became the user agent
    // choice's default: off, it was Kite naming QtWebEngine, which is a choice there.
    if let Some(generic) = values.remove("privacy.genericUserAgent") {
        let own = values.get("web.userAgent").and_then(Value::as_str).is_some_and(|ua| !ua.trim().is_empty());
        if generic == Value::Bool(false) && !own {
            values.insert("web.userAgent".into(), Value::String(crate::util::QTWEBENGINE_USER_AGENT.into()));
        }
    }
    // "Open a page's file picker in the last folder used" became a choice of folder.
    if let Some(Value::Bool(remember)) = values.remove("browsing.rememberFileFolder") {
        if !remember {
            values.insert("browsing.fileFolder".into(), Value::String("home".into()));
        }
    }
    // "Show home button" became the home item of the customizable toolbar.
    if let Some(Value::Bool(show)) = values.remove("appearance.showHomeButton") {
        if !show {
            if let Some(Value::Array(items)) = values.get_mut("toolbar.items") {
                items.retain(|i| i != "home");
            }
        }
    }
}

impl Settings {
    pub fn load(path: PathBuf) -> Self {
        let mut values = defaults();
        // A new profile gets the welcome page: one with neither settings nor a
        // session (after --factory, the session is still there). It's written
        // down at once, so quitting halfway brings the page back next time.
        let new = !path.exists() && !path.with_file_name("session.json").exists();
        for (k, v) in crate::util::load_json::<Map<String, Value>>(&path).unwrap_or_default() {
            values.insert(RENAMED.iter().find(|(old, _)| *old == k).map_or(k, |(_, new)| (*new).to_owned()), v);
        }
        migrate(&mut values);
        let s = Self { path, values };
        if new {
            let mut s = s;
            s.values.insert("general.welcome".into(), Value::String("pending".into()));
            let _ = s.save();
            return s;
        }
        s
    }

    pub fn get(&self, key: &str) -> Value {
        self.values.get(key).cloned().unwrap_or(Value::Null)
    }
    pub fn get_bool(&self, key: &str) -> bool {
        self.get(key).as_bool().unwrap_or(false)
    }
    pub fn get_str(&self, key: &str) -> String {
        self.get(key).as_str().unwrap_or_default().to_owned()
    }
    pub fn get_i64(&self, key: &str) -> i64 {
        self.get(key).as_i64().unwrap_or(0)
    }

    pub fn set(&mut self, key: &str, value: Value) -> anyhow::Result<()> {
        if key == "adblock.subscriptions" {
            self.values.insert(UBLOCK_LISTS_KNOWN.into(), Value::Bool(true));
        }
        self.values.insert(key.to_owned(), value);
        self.save()
    }

    /// Several at once: all of them are written down, or none.
    pub fn set_all(&mut self, changes: &[(String, Value)]) -> anyhow::Result<()> {
        let before = self.values.clone();
        self.values.extend(changes.iter().cloned());
        if changes.iter().any(|(key, _)| key == "adblock.subscriptions") {
            self.values.insert(UBLOCK_LISTS_KNOWN.into(), Value::Bool(true));
        }
        let saved = self.save();
        if saved.is_err() {
            self.values = before;
        }
        saved
    }

    /// Back to its default, or forgotten if it has none.
    pub fn reset(&mut self, key: &str) -> anyhow::Result<()> {
        match defaults().get(key) {
            Some(v) => self.values.insert(key.to_owned(), v.clone()),
            None => self.values.remove(key),
        };
        self.save()
    }

    /// Forgets every setting starting with `prefix` (what a removed plugin stored;
    /// those have no defaults to go back to).
    pub fn remove_prefix(&mut self, prefix: &str) -> anyhow::Result<()> {
        self.values.retain(|k, _| !k.starts_with(prefix));
        self.save()
    }

    pub fn all(&self) -> &Map<String, Value> {
        &self.values
    }

    pub fn save(&self) -> anyhow::Result<()> {
        // Only persist values that differ from defaults so new defaults apply.
        let defs = defaults();
        let changed: Map<String, Value> = self.values.iter().filter(|(k, v)| defs.get(*k) != Some(*v)).map(|(k, v)| (k.clone(), v.clone())).collect();
        crate::util::write_atomic(&self.path, serde_json::to_string_pretty(&changed)?.as_bytes())?;
        Ok(())
    }
}

#[cfg(test)]
mod pip_shortcut {
    use super::*;

    #[test]
    fn a_changed_key_for_picture_in_picture_survives_its_new_name() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("settings.json");
        std::fs::write(&p, r#"{"shortcuts": {"pictureInPicture": ["Ctrl+Y"], "newTab": ["Ctrl+U"]}}"#).unwrap();
        let s = Settings::load(p);
        assert_eq!(s.get("shortcuts"), json!({"pip.toggle": ["Ctrl+Y"], "newTab": ["Ctrl+U"]}));
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_file_that_cant_be_read_is_kept() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("settings.json");
        for (n, broken) in ["{\"general.startup\": \"blank\",}", "[1, 2]"].iter().enumerate() {
            std::fs::write(&path, broken).unwrap();
            let mut s = Settings::load(path.clone());
            // (Not a new profile, for having no settings that can be read.)
            assert_eq!((s.get_str("general.startup").as_str(), s.get_str("general.welcome").as_str()), ("restore", "done"));
            s.set("general.startup", serde_json::json!("speeddial")).unwrap();
            let kept = path.with_file_name(["settings.json.damaged", "settings.json.damaged-2"][n]);
            assert_eq!(std::fs::read_to_string(kept).unwrap(), *broken);
        }
        assert_eq!(Settings::load(path).get_str("general.startup"), "speeddial");
    }

    #[test]
    fn resets_to_the_default_or_forgets() {
        let d = tempfile::tempdir().unwrap();
        let mut s = Settings::load(d.path().join("settings.json"));
        s.set("general.startup", serde_json::json!("blank")).unwrap();
        s.set("plugins.a.enabled", serde_json::json!(true)).unwrap();
        s.reset("general.startup").unwrap();
        s.reset("plugins.a.enabled").unwrap();
        assert_eq!(s.get("general.startup"), defaults()["general.startup"]);
        assert_eq!(s.get("plugins.a.enabled"), Value::Null);
        assert_eq!(Settings::load(d.path().join("settings.json")).get("plugins.a.enabled"), Value::Null);
    }

    #[test]
    fn many_are_set_at_once() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("settings.json");
        let mut s = Settings::load(path.clone());
        s.set_all(&[("general.startup".into(), serde_json::json!("blank")), ("appearance.defaultZoom".into(), serde_json::json!(125))]).unwrap();
        let again = Settings::load(path);
        assert_eq!((again.get_str("general.startup").as_str(), again.get_i64("appearance.defaultZoom")), ("blank", 125));
    }

    #[test]
    fn forgets_what_a_plugin_stored() {
        let d = tempfile::tempdir().unwrap();
        let mut s = Settings::load(d.path().join("settings.json"));
        s.set("plugins.a.enabled", serde_json::json!(true)).unwrap();
        s.set("plugins.a.undeclared", serde_json::json!(1)).unwrap();
        s.set("plugins.a-b.enabled", serde_json::json!(true)).unwrap();
        s.remove_prefix("plugins.a.").unwrap();
        assert_eq!(s.get("plugins.a.enabled"), Value::Null);
        assert_eq!(s.get("plugins.a.undeclared"), Value::Null);
        assert_eq!(s.get("plugins.a-b.enabled"), serde_json::json!(true), "another plugin's");
        let again = Settings::load(d.path().join("settings.json"));
        assert_eq!(again.get("plugins.a.enabled"), Value::Null, "for good");
    }

    use super::*;

    #[test]
    fn profiles_that_chose_their_lists_get_ublocks_too_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, r#"{"adblock.subscriptions": [{"title": "Mine", "url": "https://mine.example/list.txt", "enabled": true}, {"title": "Off", "url": "https://easylist.to/easylist/easylist.txt", "enabled": false}]}"#).unwrap();
        let mut s = Settings::load(path.clone());
        let lists = s.get("adblock.subscriptions");
        let urls: Vec<&str> = lists.as_array().unwrap().iter().map(|l| l["url"].as_str().unwrap()).collect();
        assert_eq!(urls[0], "https://mine.example/list.txt", "theirs stay first");
        assert!(urls.iter().any(|u| u.contains("quick-fixes")));
        assert_eq!(urls.iter().filter(|u| u.contains("easylist.txt")).count(), 1, "not twice");
        assert_eq!(lists[1]["enabled"], false, "what they turned off stays off");
        // Removing one afterwards sticks.
        s.set("adblock.subscriptions", serde_json::json!([])).unwrap();
        s.save().unwrap();
        assert_eq!(Settings::load(path).get("adblock.subscriptions"), serde_json::json!([]));
    }

    #[test]
    fn a_new_profile_choosing_fewer_lists_keeps_that() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let mut s = Settings::load(path.clone());
        s.set("adblock.subscriptions", serde_json::json!([])).unwrap();
        s.save().unwrap();
        assert_eq!(Settings::load(path).get("adblock.subscriptions"), serde_json::json!([]));
    }
    #[test]
    fn background_tabs_setting_migrates() {
        let dir = std::env::temp_dir().join(format!("kite-settings-bg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("settings.json");
        std::fs::write(&p, r#"{"tabs.openNewTabsInBackground": false, "tabs.showCloseButtons": false}"#).unwrap();
        let s = Settings::load(p.clone());
        assert!(s.get_bool("tabs.switchToNewTabFromLink"));
        assert_eq!(s.get("tabs.openNewTabsInBackground"), Value::Null);
        assert_eq!(s.get("tabs.showCloseButtons"), Value::Null);
        std::fs::write(&p, r#"{"tabs.openNewTabsInBackground": true}"#).unwrap();
        assert!(!Settings::load(p).get_bool("tabs.switchToNewTabFromLink"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_common_user_agent_switch_becomes_the_user_agent_choice() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("settings.json");
        std::fs::write(&p, r#"{"privacy.genericUserAgent": false}"#).unwrap();
        let s = Settings::load(p.clone());
        assert_eq!(s.get_str("web.userAgent"), "kite:qtwebengine", "off meant Kite naming QtWebEngine");
        assert_eq!(s.get("privacy.genericUserAgent"), Value::Null);
        std::fs::write(&p, r#"{"privacy.genericUserAgent": false, "web.userAgent": "Test/1.0"}"#).unwrap();
        assert_eq!(Settings::load(p.clone()).get_str("web.userAgent"), "Test/1.0", "a chosen one stays");
        std::fs::write(&p, r#"{"privacy.genericUserAgent": true}"#).unwrap();
        assert_eq!(Settings::load(p).get_str("web.userAgent"), "", "on was the default");
    }

    #[test]
    fn remembering_the_file_folder_becomes_a_choice() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("settings.json");
        // Reader view became a plugin: its settings and its shortcut are the plugin's.
        std::fs::write(&p, r#"{"reader.fontSize": 26, "reader.theme": "sepia", "shortcuts": {"readerView": ["F9"]}}"#).unwrap();
        let s = Settings::load(p.clone());
        assert_eq!(s.get("plugins.reader-view.fontSize"), serde_json::json!(26));
        assert_eq!(s.get("plugins.reader-view.theme"), serde_json::json!("sepia"));
        assert_eq!(s.get("reader.fontSize"), Value::Null);
        assert_eq!(s.get("shortcuts")["reader-view.toggle"], serde_json::json!(["F9"]));
        std::fs::write(&p, r#"{"browsing.rememberFileFolder": false}"#).unwrap();
        let s = Settings::load(p.clone());
        assert_eq!(s.get_str("browsing.fileFolder"), "home");
        assert_eq!(s.get("browsing.rememberFileFolder"), Value::Null);
        std::fs::write(&p, r#"{"browsing.rememberFileFolder": true}"#).unwrap();
        assert_eq!(Settings::load(p).get_str("browsing.fileFolder"), "last", "on was the default");
    }

    #[test]
    fn hidden_home_button_moves_into_toolbar_items() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("settings.json");
        std::fs::write(&p, r#"{"appearance.showHomeButton": false}"#).unwrap();
        let s = Settings::load(p.clone());
        assert!(!s.get("toolbar.items").as_array().unwrap().iter().any(|i| i == "home"));
        assert_eq!(s.get("appearance.showHomeButton"), Value::Null);
        std::fs::write(&p, r#"{"appearance.showHomeButton": true}"#).unwrap();
        assert!(Settings::load(p).get("toolbar.items").as_array().unwrap().iter().any(|i| i == "home"));
    }

    #[test]
    fn renamed_settings_carry_over() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("settings.json");
        std::fs::write(&p, r#"{"appearance.tabPosition": "vertical"}"#).unwrap();
        let mut s = Settings::load(p.clone());
        assert_eq!(s.get_str("tabs.position"), "vertical");
        s.set("tabs.hideWhenSingle", true.into()).unwrap();
        let saved = std::fs::read_to_string(&p).unwrap();
        assert!(saved.contains("tabs.position") && !saved.contains("appearance.tabPosition"));
    }

    #[test]
    fn roundtrip_only_changed() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("s.json");
        let mut s = Settings::load(p.clone());
        assert_eq!(s.get_str("general.searchEngine"), "DuckDuckGo");
        s.set("general.searchEngine", "Wikipedia".into()).unwrap();
        let stored: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        // (And that this new profile hasn't been through its welcome page.)
        let mut keys: Vec<_> = stored.as_object().unwrap().keys().cloned().collect();
        keys.sort();
        assert_eq!(keys, ["general.searchEngine", "general.welcome"]);
        assert_eq!(Settings::load(p).get_str("general.searchEngine"), "Wikipedia");
    }

    #[test]
    fn only_new_profiles_get_the_welcome_page() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("settings.json");
        assert_eq!(Settings::load(p.clone()).get_str("general.welcome"), "pending");
        // Quitting halfway: still pending.
        assert_eq!(Settings::load(p.clone()).get_str("general.welcome"), "pending");
        Settings::load(p.clone()).set("general.welcome", "done".into()).unwrap();
        assert_eq!(Settings::load(p.clone()).get_str("general.welcome"), "done");
        // A profile from before the welcome page, or after --factory (its session stays).
        let old = dir.path().join("old");
        std::fs::create_dir(&old).unwrap();
        std::fs::write(old.join("settings.json"), "{}").unwrap();
        assert_eq!(Settings::load(old.join("settings.json")).get_str("general.welcome"), "done");
        let reset = dir.path().join("reset");
        std::fs::create_dir(&reset).unwrap();
        std::fs::write(reset.join("session.json"), "{}").unwrap();
        assert_eq!(Settings::load(reset.join("settings.json")).get_str("general.welcome"), "done");
    }
}
