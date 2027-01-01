//! `Browser` — QML singleton exposing browsing data and preferences
//! (history, bookmarks, sessions, downloads, search, site settings,
//! content blocking). Complex values cross the boundary as JSON strings.

use crate::state::app;
use cxx_qt::Threading;
use cxx_qt_lib::QString;
use kite_core::bookmarks::{Kind, Node};
use kite_core::search::{self, LoadAction};
use serde_json::{json, Value};
use std::pin::Pin;

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
        include!("cxx-qt-lib/qvariant.h");
        type QVariant = cxx_qt_lib::QVariant;
    }

    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qml_singleton]
        type Browser = super::BrowserRust;

        // settings
        #[qinvokable]
        fn setting(self: &Browser, key: &QString) -> QString;
        #[qinvokable]
        #[cxx_name = "setSetting"]
        fn set_setting(self: Pin<&mut Browser>, key: &QString, json: &QString);
        /// A setting changed (set or reset); `json` is its new value.
        #[qsignal]
        #[cxx_name = "settingChanged"]
        fn setting_changed(self: Pin<&mut Browser>, key: QString, json: QString);
        /// Something of the user's couldn't be written down (`why`: to say so).
        #[qsignal]
        #[cxx_name = "notSaved"]
        fn not_saved(self: Pin<&mut Browser>, why: QString);
        #[qinvokable]
        #[cxx_name = "webEnginePath"]
        fn web_engine_path(self: &Browser) -> QString;
        /// Where this profile's QtWebEngine profiles keep their disk caches (one folder
        /// each, `default` and `container-<id>`, inside it).
        #[qinvokable]
        #[cxx_name = "webEngineCachePath"]
        fn web_engine_cache_path(self: &Browser) -> QString;
        /// QtWebEngine's profiles keep cookies in memory only: Kite keeps them sealed
        /// (sealed.rs). Decided at start.
        #[qinvokable]
        #[cxx_name = "cookiesSealed"]
        fn cookies_sealed(self: &Browser) -> bool;
        /// QtWebEngine's cookies into kweb's jar (kwebview.rs copy_cookies): how many.
        #[qinvokable]
        #[cxx_name = "copyCookiesToKweb"]
        fn copy_cookies_to_kweb(self: &Browser) -> i32;
        /// A test switch: whether `KITE_TEST_<name>` is set (to anything but "" or "0").
        #[qinvokable]
        #[cxx_name = "testSwitch"]
        fn test_switch(self: &Browser, name: &QString) -> bool;
        #[qinvokable]
        #[cxx_name = "kwebAvailable"]
        fn kweb_available(self: &Browser) -> bool;
        /// How it stands with them, as JSON (crate::push::status).
        #[qinvokable]
        #[cxx_name = "pushStatus"]
        fn push_status(self: &Browser) -> QString;
        /// Opens the desktop's settings of its push service.
        #[qinvokable]
        #[cxx_name = "openPushSettings"]
        fn open_push_settings(self: &Browser);
        #[qinvokable]
        #[cxx_name = "setKwebScripts"]
        fn set_kweb_scripts(self: &Browser, list: &QString);
        #[qinvokable]
        #[cxx_name = "setKwebPrivacySignals"]
        fn set_kweb_privacy_signals(self: &Browser, do_not_track: bool, global_privacy_control: bool);
        #[qinvokable]
        #[cxx_name = "setKwebSmallWindow"]
        fn set_kweb_small_window(self: &Browser, available: bool);
        #[qinvokable]
        #[cxx_name = "setKwebFingerprintSites"]
        fn set_kweb_fingerprint_sites(self: &Browser, sites: &QString);
        #[qinvokable]
        #[cxx_name = "profileName"]
        fn profile_name(self: &Browser) -> QString;
        #[qinvokable]
        #[cxx_name = "initialUrls"]
        fn initial_urls(self: &Browser) -> QString;
        #[qinvokable]
        #[cxx_name = "isPrivate"]
        fn is_private(self: &Browser) -> bool;

        // location bar
        #[qinvokable]
        #[cxx_name = "resolveInput"]
        fn resolve_input_q(self: &Browser, text: &QString) -> QString;
        /// As `resolveInput`, for an address that is gone to now: where a name was typed alone
        /// and https doesn't come about, http is next (`insteadOfHttps`).
        #[qinvokable]
        #[cxx_name = "addressToLoad"]
        fn address_to_load_q(self: &Browser, text: &QString) -> QString;
        #[qinvokable]
        fn complete(self: &Browser, text: &QString, in_private: bool) -> QString;
        #[qinvokable]
        #[cxx_name = "requestSuggestions"]
        fn request_suggestions(self: Pin<&mut Browser>, text: &QString);
        #[qsignal]
        #[cxx_name = "suggestionsReady"]
        fn suggestions_ready(self: Pin<&mut Browser>, text: QString, json: QString);

        // history
        #[qinvokable]
        #[cxx_name = "recordVisit"]
        fn record_visit(self: Pin<&mut Browser>, url: &QString, title: &QString, in_private: bool);
        #[qinvokable]
        #[cxx_name = "updateTitle"]
        fn update_title(self: Pin<&mut Browser>, url: &QString, title: &QString, in_private: bool);
        #[qinvokable]
        fn history(self: &Browser, query: &QString, start: f64, end: f64, limit: i32) -> QString;
        #[qinvokable]
        #[cxx_name = "deleteHistory"]
        fn delete_history(self: &Browser, ids_json: &QString);
        #[qinvokable]
        #[cxx_name = "clearHistory"]
        fn clear_history(self: &Browser);
        #[qsignal]
        #[cxx_name = "historyChanged"]
        fn history_changed(self: Pin<&mut Browser>);

        // bookmarks
        #[qinvokable]
        #[cxx_name = "bookmarkTree"]
        fn bookmark_tree(self: &Browser, folder: &QString) -> QString;
        #[qinvokable]
        #[cxx_name = "bookmarkRoots"]
        fn bookmark_roots(self: &Browser) -> QString;
        #[qinvokable]
        #[cxx_name = "bookmarkFolders"]
        fn bookmark_folders(self: &Browser) -> QString;
        #[qinvokable]
        #[cxx_name = "searchBookmarks"]
        fn search_bookmarks(self: &Browser, text: &QString) -> QString;
        #[qinvokable]
        #[cxx_name = "bookmarkForUrl"]
        fn bookmark_for_url(self: &Browser, url: &QString) -> QString;
        #[qinvokable]
        #[cxx_name = "addBookmark"]
        fn add_bookmark(self: Pin<&mut Browser>, url: &QString, title: &QString, folder: &QString) -> QString;
        #[qinvokable]
        #[cxx_name = "addFolder"]
        fn add_folder(self: Pin<&mut Browser>, parent: &QString, name: &QString) -> QString;
        #[qinvokable]
        #[cxx_name = "addSeparator"]
        fn add_separator(self: Pin<&mut Browser>, parent: &QString);
        #[qinvokable]
        #[cxx_name = "updateBookmark"]
        fn update_bookmark(self: Pin<&mut Browser>, id: &QString, json: &QString);
        #[qinvokable]
        #[cxx_name = "moveBookmark"]
        fn move_bookmark(self: Pin<&mut Browser>, id: &QString, parent: &QString, index: i32);
        #[qinvokable]
        #[cxx_name = "removeBookmark"]
        fn remove_bookmark(self: Pin<&mut Browser>, id: &QString);
        #[qinvokable]
        #[cxx_name = "importBookmarks"]
        fn import_bookmarks(self: Pin<&mut Browser>, path: &QString) -> QString;
        #[qinvokable]
        #[cxx_name = "exportBookmarks"]
        fn export_bookmarks(self: &Browser, path: &QString) -> QString;
        #[qsignal]
        #[cxx_name = "bookmarksChanged"]
        fn bookmarks_changed(self: Pin<&mut Browser>);

        // session
        #[qinvokable]
        #[cxx_name = "saveSession"]
        fn save_session(self: Pin<&mut Browser>, json: &QString);
        #[qinvokable]
        #[cxx_name = "lastSession"]
        fn last_session(self: &Browser) -> QString;
        #[qinvokable]
        #[cxx_name = "setRunning"]
        fn set_running(self: Pin<&mut Browser>, running: bool);
        #[qinvokable]
        #[cxx_name = "crashedLastTime"]
        fn crashed_last_time(self: &Browser) -> bool;
        /// Hand a download to the external download manager (Settings →
        /// Downloads): {"name": the program} or {"error": why not}.
        #[qinvokable]
        #[cxx_name = "startExternalDownload"]
        fn start_external_download(self: &Browser, url: &QString, file_name: &QString) -> QString;
        /// The last crash's report (crash.rs), or "".
        #[qinvokable]
        #[cxx_name = "crashReport"]
        fn crash_report(self: &Browser) -> QString;
        /// Whether that report is new since the last start (true once).
        #[qinvokable]
        #[cxx_name = "takeNewCrashReport"]
        fn take_new_crash_report(self: &Browser) -> bool;
        /// A private window opened: from now on this run's log and crash report have
        /// every address scrambled (`crash::note_private_window`).
        #[qinvokable]
        #[cxx_name = "notePrivateWindow"]
        fn note_private_window(self: &Browser);
        /// The folder with the log and crash reports, as a file: URL.
        #[qinvokable]
        #[cxx_name = "logFolderUrl"]
        fn log_folder_url(self: &Browser) -> QString;
        /// Put Kite's crash handler back in front if QtWebEngine replaced it.
        #[qinvokable]
        #[cxx_name = "checkCrashHandler"]
        fn check_crash_handler(self: &Browser);
        #[qinvokable]
        #[cxx_name = "pushClosedTab"]
        fn push_closed_tab(self: Pin<&mut Browser>, json: &QString);
        #[qinvokable]
        #[cxx_name = "popClosedTab"]
        fn pop_closed_tab(self: Pin<&mut Browser>, index: i32) -> QString;
        #[qinvokable]
        #[cxx_name = "closedTabs"]
        fn closed_tabs(self: &Browser) -> QString;
        #[qinvokable]
        #[cxx_name = "pushClosedWindow"]
        fn push_closed_window(self: Pin<&mut Browser>, json: &QString);
        #[qinvokable]
        #[cxx_name = "popClosedWindow"]
        fn pop_closed_window(self: Pin<&mut Browser>, index: i32) -> QString;
        #[qinvokable]
        #[cxx_name = "closedWindows"]
        fn closed_windows(self: &Browser) -> QString;

        // downloads
        #[qinvokable]
        #[cxx_name = "downloadUpdate"]
        fn download_update(self: Pin<&mut Browser>, json: &QString) -> i32;
        /// What a site has been answered when it asked for its "geolocation" or
        /// "notifications": 0 nothing yet, 1 yes, 2 no. In private windows that is kept
        /// until the last of them is closed.
        #[qinvokable]
        #[cxx_name = "siteAnswer"]
        fn site_answer(self: &Browser, host: &QString, what: &QString, private_window: bool) -> i32;
        #[qinvokable]
        #[cxx_name = "keepSiteAnswer"]
        fn keep_site_answer(self: &Browser, host: &QString, what: &QString, private_window: bool, answer: i32);
        #[qinvokable]
        #[cxx_name = "forgetPrivateAnswers"]
        fn forget_private_answers(self: &Browser);
        /// The last private window closed: its finished downloads leave the list.
        #[qinvokable]
        #[cxx_name = "forgetPrivateDownloads"]
        fn forget_private_downloads(self: Pin<&mut Browser>);
        #[qinvokable]
        fn downloads(self: &Browser) -> QString;
        #[qinvokable]
        #[cxx_name = "removeDownload"]
        fn remove_download(self: Pin<&mut Browser>, id: i32);
        #[qinvokable]
        #[cxx_name = "clearDownloads"]
        fn clear_downloads(self: Pin<&mut Browser>);
        #[qinvokable]
        #[cxx_name = "uniqueDownloadPath"]
        fn unique_download_path(self: &Browser, dir: &QString, name: &QString) -> QString;
        /// What failed downloads of an earlier run left beside their files goes
        /// (kite_core::downloads::Downloads::remove_parts). Once, as Kite starts.
        #[qinvokable]
        #[cxx_name = "removeDownloadParts"]
        fn remove_download_parts(self: &Browser);
        /// A download of kweb's (kweb::downloads), by its number, whatever became of the
        /// page it is from. `what`: "accept" (`path`: where it goes; "1" if it could be),
        /// "retry" ("1" if it is on its way again), "cancel", "forget", and "state"
        /// ({received, total (-1: not known), state: "in_progress" | "complete" |
        /// "failed" | "failed_file" | "cancelled" | "unknown"}).
        #[qinvokable]
        #[cxx_name = "kwebDownload"]
        fn kweb_download(self: &Browser, what: &QString, id: &QString, path: &QString) -> QString;
        #[qsignal]
        #[cxx_name = "downloadsChanged"]
        fn downloads_changed(self: Pin<&mut Browser>);

        // search engines
        #[qinvokable]
        fn engines(self: &Browser) -> QString;
        #[qinvokable]
        #[cxx_name = "saveEngines"]
        fn save_engines(self: Pin<&mut Browser>, json: &QString);
        #[qinvokable]
        #[cxx_name = "searchUrl"]
        fn search_url(self: &Browser, engine: &QString, query: &QString) -> QString;

        // site settings
        #[qinvokable]
        #[cxx_name = "siteSettings"]
        fn site_settings(self: &Browser, host: &QString) -> QString;
        #[qinvokable]
        #[cxx_name = "setSiteSetting"]
        fn set_site_setting(self: Pin<&mut Browser>, host: &QString, key: &QString, value: i32);
        /// What a site was told when it asked to open links of a kind (mailto:,
        /// magnet:…), kept with its settings. `url`: its address for such links,
        /// as the request gave it. 0 = forget, 1 = allow, 2 = block.
        #[qinvokable]
        #[cxx_name = "setLinkHandler"]
        fn set_link_handler(self: Pin<&mut Browser>, scheme: &QString, url: &QString, decision: i32);
        /// Where a link goes that a site was allowed to open, "" if none was.
        #[qinvokable]
        #[cxx_name = "linkHandlerTarget"]
        fn link_handler_target(self: &Browser, url: &QString) -> QString;
        #[qinvokable]
        #[cxx_name = "allSiteSettings"]
        fn all_site_settings(self: &Browser) -> QString;
        #[qinvokable]
        #[cxx_name = "clearSiteSettings"]
        fn clear_site_settings(self: Pin<&mut Browser>, host: &QString);
        /// Where to go as no secure connection came about for a page load of `url`, or "": to
        /// http, or to the page that asks about it (state.rs, `instead_of_https`).
        #[qinvokable]
        #[cxx_name = "insteadOfHttps"]
        fn instead_of_https(self: &Browser, url: &QString) -> QString;
        /// Before that page (`asks`, its address) is shown: looks where the http address leads
        /// (kite_core::httpleads), if it may; `httpLeadsTo` says then where to go instead of it.
        #[qinvokable]
        #[cxx_name = "lookWhereHttpLeads"]
        fn look_where_http_leads(self: &Browser, asks: &QString) -> bool;
        #[qsignal]
        #[cxx_name = "httpLeadsTo"]
        fn http_leads_to(self: Pin<&mut Browser>, asks: QString, to: QString);
        /// Fingerprint protection for a site (js/fingerprint.js), with its
        /// noise seed.
        #[qinvokable]
        #[cxx_name = "fingerprintScript"]
        fn fingerprint_script(self: &Browser, seed: u32) -> QString;
        /// What makes a site light ("Always force light" in Site Settings).
        #[qinvokable]
        #[cxx_name = "forceLightScript"]
        fn force_light_script(self: &Browser) -> QString;
        /// Install the network hooks on new container profiles (Main.qml).
        #[qinvokable]
        #[cxx_name = "hookContainerProfiles"]
        fn hook_container_profiles(self: &Browser);
        /// Save a page kweb shows (`json`: its DOM and resources, KwebPage.qml savePage)
        /// to `path`: `format` 0 complete, 2 MHTML. The job's number, "" if not started.
        #[qinvokable]
        #[cxx_name = "savePageResources"]
        fn save_page_resources(self: &Browser, json: &QString, path: &QString, format: i32) -> QString;
        /// A page save's state, as JSON (pagesave.rs `state`).
        #[qinvokable]
        #[cxx_name = "pageSaveState"]
        fn page_save_state(self: &Browser, id: &QString) -> QString;
        #[qinvokable]
        #[cxx_name = "cancelPageSave"]
        fn cancel_page_save(self: &Browser, id: &QString);
        /// A `data:` address's content written to `path` (a picture a page made, saved
        /// from kweb's menu). Whether it was.
        #[qinvokable]
        #[cxx_name = "writeDataUrl"]
        fn write_data_url(self: &Browser, url: &QString, path: &QString) -> bool;
        /// Install the network hooks on the main and private profiles, made late in kweb
        /// mode (Main.qml ensureQt).
        #[qinvokable]
        #[cxx_name = "hookMainProfiles"]
        fn hook_main_profiles(self: &Browser);
        /// Delete the cookies of sites set to "until Kite closes" (at quit).
        #[qinvokable]
        #[cxx_name = "deleteSessionCookies"]
        fn delete_session_cookies(self: &Browser);
        /// Custom start page ("home" or "newtab"): copy `path` into the
        /// profile (kite:startpage/<target>/).
        #[qinvokable]
        #[cxx_name = "startPageImport"]
        fn start_page_import(self: &Browser, target: &QString, path: &QString) -> bool;
        /// Custom start page: a starter page as the target's copy (unless it
        /// has one); its path.
        #[qinvokable]
        #[cxx_name = "startPageCreate"]
        fn start_page_create(self: &Browser, target: &QString) -> QString;
        /// The path of a target's copy in the profile.
        #[qinvokable]
        #[cxx_name = "startPageCopyPath"]
        fn start_page_copy_path(self: &Browser, target: &QString) -> QString;
        /// A file's modification time in ms (0 if it doesn't exist).
        #[qinvokable]
        #[cxx_name = "fileModified"]
        fn file_modified(self: &Browser, path: &QString) -> f64;
        /// Dangerous-site protection: the threat `url` is known for
        /// ("phishing", "malware", "unwanted"), or "".
        #[qinvokable]
        #[cxx_name = "safeBrowsingCheck"]
        fn safe_browsing_check(self: &Browser, url: &QString) -> QString;
        /// A "continue anyway" link from the dangerous-site or HTTPS-only
        /// warning (`kite:dangerous-allow?url=…&key=…`, `kite:https-allow?…`):
        /// makes the exception and returns the page to load, or "" when the
        /// link didn't come from Kite's own warning page.
        #[qinvokable]
        #[cxx_name = "allowFromWarning"]
        fn allow_from_warning(self: &Browser, link: &QString) -> QString;
        /// The lists' state, for Settings.
        #[qinvokable]
        #[cxx_name = "safeBrowsingStatus"]
        fn safe_browsing_status(self: &Browser) -> QString;
        /// How up to date the lists of withdrawn certificates are, for Settings.
        #[qinvokable]
        #[cxx_name = "revocationsStatus"]
        fn revocations_status(self: &Browser) -> QString;
        /// Started with --debug (state.rs).
        #[qinvokable]
        #[cxx_name = "debugMode"]
        fn debug_mode(self: &Browser) -> bool;
        /// Dangerous Sites' stored entries, for --debug: {total, entries: [{list, entry, threat}]}.
        #[qinvokable]
        #[cxx_name = "safeBrowsingEntries"]
        fn safe_browsing_entries(self: &Browser, filter: &QString, offset: i32, limit: i32) -> QString;
        /// How Dangerous Sites would check an address, from what's stored (--debug).
        #[qinvokable]
        #[cxx_name = "safeBrowsingExplain"]
        fn safe_browsing_explain(self: &Browser, url: &QString) -> QString;
        /// Text settings: "css" or "js".
        #[qinvokable]
        #[cxx_name = "setSiteText"]
        fn set_site_text(self: Pin<&mut Browser>, host: &QString, key: &QString, value: &QString);
        /// Back to the defaults, keeping custom CSS and JavaScript.
        #[qinvokable]
        #[cxx_name = "resetSiteSettings"]
        fn reset_site_settings(self: Pin<&mut Browser>, host: &QString);
        /// The user agents a site can be given: [{name, userAgent}].
        #[qinvokable]
        #[cxx_name = "userAgentPresets"]
        fn user_agent_presets(self: &Browser) -> QString;
        /// A chosen user agent as it is kept today, for finding it among the presets.
        #[qinvokable]
        #[cxx_name = "keptUserAgent"]
        fn kept_user_agent(self: &Browser, chosen: &QString) -> QString;
        /// And as it is sent: with today's versions of the browser it names.
        #[qinvokable]
        #[cxx_name = "currentUserAgent"]
        fn current_user_agent(self: &Browser, chosen: &QString) -> QString;
        /// QtWebEngine's own user agent, which a site's "Kite (naming QtWebEngine)" stands for.
        #[qinvokable]
        #[cxx_name = "setQtWebEngineUserAgent"]
        fn set_qtwebengine_user_agent(self: &Browser, ua: &QString);
        /// The installed spelling dictionaries' languages, for either engine (as a JSON list).
        #[qinvokable]
        #[cxx_name = "spellDictionaries"]
        fn spell_dictionaries(self: &Browser) -> QString;
        /// Languages (a JSON list; "system" in it: the system's) as the installed dictionaries name them.
        #[qinvokable]
        #[cxx_name = "resolveSpellLanguages"]
        fn resolve_spell_languages(self: &Browser, languages: &QString) -> QString;
        /// "web.spellcheckLanguages", resolved so (for the profiles).
        #[qinvokable]
        #[cxx_name = "spellCheckLanguages"]
        fn spell_check_languages(self: &Browser) -> QString;
        /// The `Accept-Language` header for the profiles: "web.languages", or the system's.
        /// Asked for whenever the profiles are given it, and kept for the interceptor.
        #[qinvokable]
        #[cxx_name = "acceptLanguage"]
        fn accept_language(self: &Browser) -> QString;
        /// The system's languages as "web.languages" is written, for Settings to show.
        #[qinvokable]
        #[cxx_name = "systemLanguages"]
        fn system_languages(self: &Browser) -> QString;
        /// The page script making all pages see the user agent chosen for all
        /// sites, when it's another browser's ("" = none).
        #[qinvokable]
        #[cxx_name = "globalIdentityScript"]
        fn global_identity_script(self: &Browser) -> QString;
        /// The page script making a site's pages see its chosen user agent ("" = none).
        #[qinvokable]
        #[cxx_name = "siteIdentityScript"]
        fn site_identity_script(self: &Browser, host: &QString) -> QString;

        // content blocking
        #[qinvokable]
        #[cxx_name = "reloadAdblock"]
        fn reload_adblock(self: Pin<&mut Browser>, again: bool);
        /// The files in the folder at a file: URL, up to 10000 (more gives 10001).
        #[qinvokable]
        #[cxx_name = "folderFileCount"]
        fn folder_file_count(self: &Browser, folder: &QString) -> i32;
        /// The path of a file: URL, or "".
        #[qinvokable]
        #[cxx_name = "localPath"]
        fn local_path(self: &Browser, url: &QString) -> QString;
        /// Whether a file: URL is a folder.
        #[qinvokable]
        #[cxx_name = "folderExists"]
        fn folder_exists(self: &Browser, folder: &QString) -> bool;
        /// Name filters for a file dialog from what a page's file input accepts.
        #[qinvokable]
        #[cxx_name = "fileFilters"]
        fn file_filters(self: &Browser, accepted: &QString) -> QString;
        #[qinvokable]
        #[cxx_name = "refreshAdblock"]
        fn refresh_adblock(self: Pin<&mut Browser>);
        /// What was blocked on pages of a site, this session.
        #[qinvokable]
        #[cxx_name = "adblockBlockedOn"]
        fn adblock_blocked_on(self: &Browser, host: &QString, in_private: bool) -> i32;
        /// The latest of those, newest first: [{url, kind, at, replaced}].
        #[qinvokable]
        #[cxx_name = "adblockBlockedList"]
        fn adblock_blocked_list(self: &Browser, host: &QString, in_private: bool) -> QString;
        #[qinvokable]
        #[cxx_name = "adblockClearBlocked"]
        fn adblock_clear_blocked(self: &Browser, host: &QString, in_private: bool);
        #[qinvokable]
        #[cxx_name = "adblockAllow"]
        fn adblock_allow(self: Pin<&mut Browser>, host: &QString, allow: bool);
        #[qinvokable]
        #[cxx_name = "adblockAllowed"]
        fn adblock_allowed(self: &Browser, host: &QString) -> bool;
        /// What the content blocker has for a page, as it's about to be loaded: "" for
        /// nothing, when it's off for the page or an extension does the blocking.
        #[qinvokable]
        #[cxx_name = "adblockPagePlan"]
        fn adblock_page_plan(self: &Browser, url: &QString, in_private: bool) -> QString;
        /// What generic rules hide among a page's classes and ids: {c, i, x} to a list.
        #[qinvokable]
        #[cxx_name = "adblockGeneric"]
        fn adblock_generic(self: &Browser, found: &QString) -> QString;
        /// The page script for choosing an element to block (js/element_picker.js).
        #[qinvokable]
        #[cxx_name = "elementPickerScript"]
        fn element_picker_script(self: &Browser) -> QString;
        /// What the developer tools of a page kweb shows put into it while they are
        /// open (js/kweb_devtools.js, qml/KwebDevTools.qml). Empty in a Kite without kweb.
        #[qinvokable]
        #[cxx_name = "kwebDevToolsScript"]
        fn kweb_dev_tools_script(self: &Browser) -> QString;
        /// What tells Kite how far a page kweb shows is scrolled, for the scroll bars it
        /// draws over it (js/kweb_scroll.js, qml/KwebPage.qml). Empty in a Kite without kweb.
        #[qinvokable]
        #[cxx_name = "kwebScrollScript"]
        fn kweb_scroll_script(self: &Browser) -> QString;
        /// What tells Kite of typed, unsent text in a page kweb shows, which keeps its
        /// tab from being unloaded (js/kweb_keep.js,
        /// qml/KwebPage.qml). Empty in a Kite without kweb.
        #[qinvokable]
        #[cxx_name = "kwebKeepScript"]
        fn kweb_keep_script(self: &Browser) -> QString;
        /// Hands memory that was freed back to the system (Main.qml trimSoon, after a
        /// panel or a tab has closed or a page has loaded): the C library keeps what
        /// is freed for itself, in the main heap and in each thread's own, so what a
        /// panel or a page took stayed Kite's for good. Done on a thread of its own.
        #[qinvokable]
        #[cxx_name = "trimMemory"]
        fn trim_memory(self: &Browser);
        /// The page script applying a plan (js/adblock_content.js).
        #[qinvokable]
        #[cxx_name = "adblockContentScript"]
        fn adblock_content_script(self: &Browser) -> QString;
        /// Keep the screen on for a tab holding a Screen Wake Lock (or stop).
        #[qinvokable]
        #[cxx_name = "setWakeLock"]
        fn set_wake_lock(self: &Browser, tab_id: i32, on: bool, site: &QString) -> bool;
        /// Plasma Integration: what a frame of a tab is playing, or "null" for nothing.
        #[qinvokable]
        #[cxx_name = "plasmaMedia"]
        fn plasma_media(self: &Browser, tab_id: i32, frame: &QString, state: &QString);
        #[qinvokable]
        #[cxx_name = "plasmaForgetTab"]
        fn plasma_forget_tab(self: &Browser, tab_id: i32);
        /// What the desktop asks of what's playing (kite_core::plasma::mpris::Command).
        #[qsignal]
        #[cxx_name = "plasmaCommand"]
        fn plasma_command(self: Pin<&mut Browser>, command: QString);
        #[qinvokable]
        #[cxx_name = "plasmaJobStarted"]
        fn plasma_job_started(self: &Browser, id: i32, path: &QString, url: &QString);
        #[qinvokable]
        #[cxx_name = "plasmaJobProgress"]
        fn plasma_job_progress(self: &Browser, id: i32, received: f64, total: f64);
        #[qinvokable]
        #[cxx_name = "plasmaJobPaused"]
        fn plasma_job_paused(self: &Browser, id: i32, paused: bool);
        /// state: "complete", "cancelled" or "interrupted".
        #[qinvokable]
        #[cxx_name = "plasmaJobFinished"]
        fn plasma_job_finished(self: &Browser, id: i32, state: &QString, received: f64, error: &QString);
        #[qinvokable]
        #[cxx_name = "plasmaJobsForget"]
        fn plasma_jobs_forget(self: &Browser);
        /// What the desktop has to say about a download (kite_core::plasma::jobs::Event).
        #[qsignal]
        #[cxx_name = "plasmaJobEvent"]
        fn plasma_job_event(self: Pin<&mut Browser>, event: QString);
        #[qinvokable]
        #[cxx_name = "plasmaRunnerConfigure"]
        fn plasma_runner_configure(self: &Browser, config: &QString);
        #[qinvokable]
        #[cxx_name = "plasmaRunnerAnswerTabs"]
        fn plasma_runner_answer_tabs(self: &Browser, tabs: &QString);
        /// KRunner is searching: what tabs are there? (plasmaRunnerAnswerTabs)
        #[qsignal]
        #[cxx_name = "plasmaRunnerWantsTabs"]
        fn plasma_runner_wants_tabs(self: Pin<&mut Browser>);
        /// Something was picked in KRunner (kite_core::plasma::krunner::Picked).
        #[qsignal]
        #[cxx_name = "plasmaRunnerPicked"]
        fn plasma_runner_picked(self: Pin<&mut Browser>, picked: QString);
        /// From here on, a Kite started on this profile passes on what it was asked
        /// to open (startedAgain). Until then, it waits.
        #[qinvokable]
        #[cxx_name = "listenForStarts"]
        fn listen_for_starts(self: &Browser);
        /// A site's service worker opens a page in a new tab (the user clicked one of its
        /// notifications).
        #[qsignal]
        #[cxx_name = "serviceWorkerOpens"]
        fn service_worker_opens(self: Pin<&mut Browser>, url: QString, container: QString, in_private: bool);
        /// A site's service worker shows a notification: {origin, title, body, icon, stays,
        /// silent, buttons, private}. Empty: it is to be taken away.
        #[qsignal]
        #[cxx_name = "siteNotice"]
        fn site_notice(self: Pin<&mut Browser>, id: QString, notice: QString);
        /// What became of it: 0 it was clicked (this one of its buttons, or -1), 1 it is gone.
        #[qinvokable]
        #[cxx_name = "siteNoticeIs"]
        fn site_notice_is(self: &Browser, id: &QString, what: i32, button: i32);
        /// A Kite started on this profile: {urls, newWindow, token}.
        #[qsignal]
        #[cxx_name = "startedAgain"]
        fn started_again(self: Pin<&mut Browser>, request: QString);
        /// Web MIDI for a tab (kite_core::midi): the ports as JSON, or "" without MIDI
        /// here. Whether a site may have this is decided before asking (WebTab.qml).
        #[qinvokable]
        #[cxx_name = "midiStart"]
        fn midi_start(self: &Browser, tab_id: i32, site: &QString, sysex: bool) -> QString;
        #[qinvokable]
        #[cxx_name = "midiCommand"]
        fn midi_command(self: &Browser, tab_id: i32, command: &QString);
        #[qinvokable]
        #[cxx_name = "midiStop"]
        fn midi_stop(self: &Browser, tab_id: i32);
        #[qsignal]
        #[cxx_name = "midiEvent"]
        fn midi_event(self: Pin<&mut Browser>, tab_id: i32, event: QString);
        /// What the Page Info window asks a page (js/pageinfo.js), and what
        /// Kite itself knows of the page's site: {visits, pages, cookies}.
        #[qinvokable]
        #[cxx_name = "pageInfoScript"]
        fn page_info_script(self: &Browser) -> QString;
        #[qinvokable]
        #[cxx_name = "pageSiteFacts"]
        fn page_site_facts(self: &Browser, url: &QString) -> QString;
        /// Page-world script providing navigator.requestMIDIAccess (js/webmidi.js).
        #[qinvokable]
        #[cxx_name = "webMidiScript"]
        fn web_midi_script(self: &Browser) -> QString;
        /// Lets the next window raised take the focus, on Wayland.
        #[qinvokable]
        #[cxx_name = "useActivationToken"]
        fn use_activation_token(self: &Browser, token: &QString);
        /// KDE Connect devices as of the last refresh: [{id, name, icon}].
        #[qinvokable]
        #[cxx_name = "plasmaDevices"]
        fn plasma_devices(self: &Browser) -> QString;
        #[qinvokable]
        #[cxx_name = "plasmaRefreshDevices"]
        fn plasma_refresh_devices(self: &Browser);
        #[qinvokable]
        #[cxx_name = "plasmaCanSend"]
        fn plasma_can_send(self: &Browser, url: &QString) -> bool;
        #[qinvokable]
        #[cxx_name = "plasmaShare"]
        fn plasma_share(self: &Browser, device: &QString, url: &QString);
        /// What became of it: "", or what went wrong.
        #[qsignal]
        #[cxx_name = "plasmaShared"]
        fn plasma_shared(self: Pin<&mut Browser>, device: QString, url: QString, error: QString);
        /// Page-world script providing navigator.wakeLock (js/wakelock.js).
        #[qinvokable]
        #[cxx_name = "wakeLockScript"]
        fn wake_lock_script(self: &Browser) -> QString;
        /// "Line wrap" in a page's source without the tab dying (js/view_source.js).
        #[qinvokable]
        #[cxx_name = "viewSourceScript"]
        fn view_source_script(self: &Browser) -> QString;
        /// Page-world script providing pointer lock, in every frame (js/pointerlock.js).
        #[qinvokable]
        #[cxx_name = "pointerLockScript"]
        fn pointer_lock_script(self: &Browser) -> QString;
        /// Its isolated-world relay to Kite (js/pointerlock_relay.js).
        #[qinvokable]
        #[cxx_name = "pointerLockRelayScript"]
        fn pointer_lock_relay_script(self: &Browser) -> QString;
        /// Kite's right-click menu on pages that keep it from the user
        /// (js/context_menu.js; `unblock`: "web.unblockContextMenu").
        #[qinvokable]
        #[cxx_name = "contextMenuScript"]
        fn context_menu_script(self: &Browser, unblock: bool) -> QString;
        /// Its request: the user's last right-click again, past the page.
        #[qinvokable]
        #[cxx_name = "replayContextClick"]
        fn replay_context_click(self: &Browser);
        /// Selecting and copying text on pages that keep it from the user
        /// (js/text_unblock.js, "web.unblockSelection").
        #[qinvokable]
        #[cxx_name = "textUnblockScript"]
        fn text_unblock_script(self: &Browser) -> QString;
        /// Temporary storage for third-party frames that are refused it.
        #[qinvokable]
        #[cxx_name = "thirdPartyStorageScript"]
        fn third_party_storage_script(self: &Browser) -> QString;
        /// Script giving pages' custom scrollbars the overlay style
        /// (js/scrollbars.js), or "" without overlay scrollbars.
        #[qinvokable]
        #[cxx_name = "scrollbarScript"]
        fn scrollbar_script(self: &Browser) -> QString;
        /// Sessions kept under a name (session::NamedSessions). What changes one
        /// answers with an error message, or "". The windows are as saveSession's.
        #[qinvokable]
        #[cxx_name = "namedSessions"]
        fn named_sessions(self: &Browser) -> QString;
        #[qinvokable]
        #[cxx_name = "namedSession"]
        fn named_session(self: &Browser, name: &QString) -> QString;
        #[qinvokable]
        #[cxx_name = "saveNamedSession"]
        fn save_named_session(self: &Browser, name: &QString, windows: &QString) -> QString;
        /// Tabs sent to one from an open window (`SavedWindow::take_tabs`), with the
        /// groups that come with them; a session not there is made of them.
        #[qinvokable]
        #[cxx_name = "addToNamedSession"]
        fn add_to_named_session(self: &Browser, name: &QString, tabs: &QString, groups: &QString) -> QString;
        #[qinvokable]
        #[cxx_name = "renameNamedSession"]
        fn rename_named_session(self: &Browser, from: &QString, to: &QString) -> QString;
        #[qinvokable]
        #[cxx_name = "deleteNamedSession"]
        fn delete_named_session(self: &Browser, name: &QString) -> QString;
        /// An address for another program (search::is_external_url).
        #[qinvokable]
        #[cxx_name = "isExternalUrl"]
        fn is_external_url(self: &Browser, url: &QString) -> bool;
        /// What was pasted to be loaded at once (search::without_script).
        #[qinvokable]
        #[cxx_name = "withoutScript"]
        fn without_script(self: &Browser, text: &QString) -> QString;
        /// Forms in frames (webext::scripts::frame_forms_js): the script, and the
        /// random secret starting its console messages, for this run.
        #[qinvokable]
        #[cxx_name = "frameFormsScript"]
        fn frame_forms_script(self: &Browser) -> QString;
        #[qinvokable]
        #[cxx_name = "kwebFormsScript"]
        fn kweb_forms_script(self: &Browser) -> QString;
        #[qinvokable]
        #[cxx_name = "frameSecret"]
        fn frame_secret(self: &Browser) -> QString;
        #[qinvokable]
        #[cxx_name = "pluginSecret"]
        fn plugin_secret(self: &Browser, id: &QString) -> QString;
        #[qinvokable]
        #[cxx_name = "pluginOfSecret"]
        fn plugin_of_secret(self: &Browser, message: &QString) -> QString;

        /// Printing: Qt's dialog, answered by printChosen (JSON with where to
        /// put the PDF and for what paper, "" if cancelled).
        #[qinvokable]
        #[cxx_name = "printDialog"]
        fn print_dialog(self: Pin<&mut Browser>, title: &QString);
        #[qsignal]
        #[cxx_name = "printChosen"]
        fn print_chosen(self: Pin<&mut Browser>, json: QString);
        /// The PDF is there: on to the chosen printer or file; printDone says how it went.
        #[qinvokable]
        #[cxx_name = "printSubmit"]
        fn print_submit(self: &Browser);
        #[qinvokable]
        #[cxx_name = "printCancel"]
        fn print_cancel(self: &Browser);
        #[qsignal]
        #[cxx_name = "printDone"]
        fn print_done(self: Pin<&mut Browser>, ok: bool, message: QString);

        /// The profiles, as for the picker, and this one's name.
        #[qinvokable]
        fn profiles(self: &Browser) -> QString;
        /// Start Kite with that profile.
        #[qinvokable]
        #[cxx_name = "openProfile"]
        fn open_profile(self: &Browser, name: &QString);
        /// The profile picker, its choice starting another Kite.
        #[qinvokable]
        #[cxx_name = "manageProfiles"]
        fn manage_profiles(self: &Browser);

        // Parental controls (kite_core::parental, Settings → Parental Controls).
        /// All of it, for Settings and what's shown or hidden elsewhere: {hasPassword,
        /// child, unlocked, lockUnrestricted, profile, allows: {extensions, plugins,
        /// settings, privateWindows, clearHistory}, restrictions, profiles: [{name,
        /// child, inUse, restrictions}], lists: [{id, name, about, home, updated,
        /// error}], sites, minPassword}.
        #[qinvokable]
        fn parental(self: &Browser) -> QString;
        /// The part of it the windows follow: {child, unlocked, allows, restored}
        /// (`restored`: changed outside Kite and put back as this Kite started).
        #[qinvokable]
        #[cxx_name = "parentalSession"]
        fn parental_session(self: &Browser) -> QString;
        /// Whether this profile may change that setting (parental controls).
        #[qinvokable]
        #[cxx_name = "maySetSetting"]
        fn may_set_setting(self: &Browser, key: &QString) -> bool;
        /// The parent has seen that the parental controls were put back. An error, or "".
        #[qinvokable]
        #[cxx_name = "parentalDismissRestored"]
        fn parental_dismiss_restored(self: Pin<&mut Browser>) -> QString;
        /// The parent password, to change parental controls and, in a child's profile,
        /// to do there what it may not. An error, or "".
        #[qinvokable]
        #[cxx_name = "parentalUnlock"]
        fn parental_unlock(self: Pin<&mut Browser>, password: &QString) -> QString;
        #[qinvokable]
        #[cxx_name = "parentalLock"]
        fn parental_lock(self: Pin<&mut Browser>);
        /// Sets the parent password (`current`: the one set so far). An error, or "".
        #[qinvokable]
        #[cxx_name = "parentalSetPassword"]
        fn parental_set_password(self: Pin<&mut Browser>, current: &QString, password: &QString) -> QString;
        /// Whether profiles that aren't a child's open only with the password.
        #[qinvokable]
        #[cxx_name = "parentalSetLockUnrestricted"]
        fn parental_set_lock_unrestricted(self: Pin<&mut Browser>, on: bool) -> QString;
        /// What a profile is held to, as JSON; "" makes it an ordinary profile again.
        /// An error, or "".
        #[qinvokable]
        #[cxx_name = "parentalSetChild"]
        fn parental_set_child(self: Pin<&mut Browser>, profile: &QString, json: &QString) -> QString;
        /// "Allow this site…" on the page of a blocked site, with the parent
        /// password: {url} to load, or {error}.
        #[qinvokable]
        #[cxx_name = "parentalAllowSite"]
        fn parental_allow_site(self: Pin<&mut Browser>, link: &QString, password: &QString) -> QString;
        /// Fetches the lists of blocked sites anew.
        #[qinvokable]
        #[cxx_name = "parentalUpdateLists"]
        fn parental_update_lists(self: &Browser);
        #[qsignal]
        #[cxx_name = "parentalChanged"]
        fn parental_changed(self: Pin<&mut Browser>);

        /// Reader view (the reader-view plugin extracts articles; kite_core::reader
        /// shows them): keep an article; the kite:reader address showing it, or "".
        #[qinvokable]
        #[cxx_name = "readerOpen"]
        fn reader_open(self: &Browser, source: &QString, json: &QString, background: &QString, text: &QString, link: &QString) -> QString;
        /// The page a kite:reader address was extracted from, or "".
        #[qinvokable]
        #[cxx_name = "readerSource"]
        fn reader_source(self: &Browser, url: &QString) -> QString;
        /// The script bringing an open reader page in line with the settings.
        #[qinvokable]
        #[cxx_name = "readerApplyScript"]
        fn reader_apply_script(self: &Browser) -> QString;
        /// The cached favicon of `page_url`'s site as a data: URL, or "".
        #[qinvokable]
        #[cxx_name = "cachedFavicon"]
        fn cached_favicon(self: &Browser, page_url: &QString) -> QString;
        /// Cache the favicon `icon_url` (image://favicon/...) shown for `page_url`.
        #[qinvokable]
        #[cxx_name = "saveFavicon"]
        fn save_favicon(self: &Browser, page_url: &QString, icon_url: &QString, view_name: &QString);
        /// Cache a favicon a woken tab's page fetched itself (a PNG data: URL,
        /// see WebTab.qml fetchIcon).
        #[qinvokable]
        #[cxx_name = "saveFetchedFavicon"]
        fn save_fetched_favicon(self: &Browser, page_url: &QString, data_url: &QString);
        /// An unloaded tab's view leaves Qt's favicon provider (`track`
        /// false) until it is loaded again (see bootstrap.cpp).
        #[qinvokable]
        #[cxx_name = "faviconTrack"]
        fn favicon_track(self: &Browser, view_name: &QString, track: bool);
        /// A view was just given the page another page opened (`request.openIn`):
        /// keeps it from crashing once its opener is closed (see bootstrap.cpp).
        #[qinvokable]
        #[cxx_name = "adoptedView"]
        fn adopted_view(self: &Browser, view_name: &QString);
        /// Settings → Shortcuts: a pressed key as a portable key sequence,
        /// and a stored sequence as shown to the user.
        #[qinvokable]
        #[cxx_name = "keySequenceText"]
        fn key_sequence_text(self: &Browser, key: i32, modifiers: i32) -> QString;
        #[qinvokable]
        #[cxx_name = "keySequenceDisplay"]
        fn key_sequence_display(self: &Browser, sequence: &QString) -> QString;
        /// Kite's optional features (kite_core::plugins), as a JSON list.
        #[qinvokable]
        fn plugins(self: &Browser) -> QString;
        /// A file of a plugin's page script: from the list in this file, or installed.
        #[qinvokable]
        #[cxx_name = "pluginFile"]
        fn plugin_file(self: &Browser, path: &QString) -> QString;
        /// The user agent a page load in a tab goes by, "" for the profile's (ffi::page_user_agent).
        #[qinvokable]
        #[cxx_name = "pageUserAgent"]
        fn page_user_agent(self: &Browser, url: &QString) -> QString;
        /// Where a page load in a tab should go instead, "block", or "" (ffi::page_load_redirect).
        #[qinvokable]
        #[cxx_name = "pageLoadRedirect"]
        fn page_load_redirect(self: &Browser, url: &QString, in_private: bool, tab_id: i32, redirect_here: bool) -> QString;
        /// A message from kite:welcome (WebTab): its answer, as JSON, or "null".
        #[qinvokable]
        #[cxx_name = "welcomeCommand"]
        fn welcome_command(self: Pin<&mut Browser>, message: &QString) -> QString;
        /// This profile hasn't finished its welcome page (never in private mode).
        #[qinvokable]
        #[cxx_name = "welcomePending"]
        fn welcome_pending(self: &Browser) -> bool;
        /// Browsing started before the welcome page was finished: the default
        /// (High) level, nothing imported.
        #[qinvokable]
        #[cxx_name = "welcomeAbandon"]
        fn welcome_abandon(self: Pin<&mut Browser>);
        /// A change from the kite:config page (WebTab): its answer, as JSON.
        #[qinvokable]
        #[cxx_name = "configCommand"]
        fn config_command(self: Pin<&mut Browser>, message: &QString) -> QString;
        /// What to tell the user once a window is open, or "".
        #[qinvokable]
        #[cxx_name = "startupNotice"]
        fn startup_notice(self: &Browser) -> QString;
        /// Started with --no-plugins.
        #[qinvokable]
        #[cxx_name = "pluginsDisabled"]
        fn plugins_disabled(self: &Browser) -> bool;
        /// What the Settings window's pages say, for searching it: a JSON list of
        /// {page, text, kind, anchor} (kite_core::settings_index).
        #[qinvokable]
        #[cxx_name = "settingsIndex"]
        fn settings_index(self: &Browser) -> QString;
        /// What a plugin file is: {plugin, update} or {error}. Nothing of it runs.
        #[qinvokable]
        #[cxx_name = "inspectPlugin"]
        fn inspect_plugin(self: &Browser, path: &QString) -> QString;
        /// Installs the file last inspected, as it was then. An error, or "".
        #[qinvokable]
        #[cxx_name = "installInspectedPlugin"]
        fn install_inspected_plugin(self: &Browser) -> QString;
        /// Deletes an installed plugin. An error, or "".
        #[qinvokable]
        #[cxx_name = "removePlugin"]
        fn remove_plugin(self: &Browser, id: &QString) -> QString;
        // Stored cookies (Settings → Privacy): by site, as JSON. The main profile's.
        #[qinvokable]
        #[cxx_name = "cookiesBySite"]
        fn cookies_by_site(self: &Browser) -> QString;
        #[qinvokable]
        #[cxx_name = "removeCookie"]
        fn remove_cookie(self: &Browser, cookie: &QString);
        /// One of kweb's service workers, as `cookiesBySite` lists them.
        #[qinvokable]
        #[cxx_name = "removeServiceWorker"]
        fn remove_service_worker(self: &Browser, id: &QString);
        #[qinvokable]
        #[cxx_name = "removeSiteCookies"]
        fn remove_site_cookies(self: &Browser, site: &QString);
        #[qinvokable]
        #[cxx_name = "removeAllCookies"]
        fn remove_all_cookies(self: &Browser);
        // Private windows in purple (kite_core::privatecolors).
        #[qinvokable]
        #[cxx_name = "privateWindowColors"]
        fn private_window_colors(self: &Browser) -> QString;
        #[qinvokable]
        #[cxx_name = "colorSchemeForNewWindows"]
        fn color_scheme_for_new_windows(self: &Browser, purple: bool);
        // Certificate exceptions (kite_core::certs).
        #[qinvokable]
        #[cxx_name = "certFingerprint"]
        fn cert_fingerprint(self: &Browser, error: &QVariant) -> QString;
        #[qinvokable]
        #[cxx_name = "certAccepted"]
        fn cert_accepted(self: &Browser, host: &QString, fingerprint: &QString) -> bool;
        /// The same for a page of kweb's, until Kite ends.
        #[qinvokable]
        #[cxx_name = "acceptKwebCertificate"]
        fn accept_kweb_certificate(self: &Browser, host: &QString, fingerprint: &QString);
        /// Whether kweb reached this host with a certificate that is not in order.
        #[qinvokable]
        #[cxx_name = "kwebCertificatePassedOver"]
        fn kweb_certificate_passed_over(self: &Browser, host: &QString) -> bool;
        #[qinvokable]
        #[cxx_name = "addCertException"]
        fn add_cert_exception(self: &Browser, host: &QString, fingerprint: &QString, description: &QString);
        /// A site as typed, accepted with any certificate; false if it isn't a site.
        #[qinvokable]
        #[cxx_name = "addCertExceptionForSite"]
        fn add_cert_exception_for_site(self: &Browser, site: &QString) -> bool;
        #[qinvokable]
        #[cxx_name = "removeCertException"]
        fn remove_cert_exception(self: &Browser, host: &QString, fingerprint: &QString);
        #[qinvokable]
        #[cxx_name = "certExceptions"]
        fn cert_exceptions(self: &Browser) -> QString;
        /// For Google's sign-in: what its pages are told ("web.googleSignIn").
        #[qinvokable]
        #[cxx_name = "googleSignInScript"]
        fn google_sign_in_script(self: &Browser) -> QString;
        /// A private window that has just been shown is kept out of screenshots and
        /// screen recordings (KDE: see kite_core::kwin).
        #[qinvokable]
        #[cxx_name = "hideWindowFromCapture"]
        fn hide_window_from_capture(self: &Browser);
        /// Wayland: see kite_core::kwin.
        #[qinvokable]
        #[cxx_name = "placePipWindow"]
        fn place_pip_window(self: &Browser, title: &QString, min_width: i32, all_desktops: bool);
        // Settings file (Settings → General). Export answers with a message;
        // preview with what's in a file, or {error}; import with a message.
        #[qinvokable]
        #[cxx_name = "exportSettings"]
        fn export_settings(self: &Browser, path: &QString) -> QString;
        #[qinvokable]
        #[cxx_name = "previewSettings"]
        fn preview_settings(self: &Browser, path: &QString) -> QString;
        #[qinvokable]
        #[cxx_name = "importSettings"]
        fn import_settings(self: Pin<&mut Browser>, path: &QString) -> QString;
        // Bookmarks of other browsers on this machine.
        #[qinvokable]
        #[cxx_name = "bookmarkSources"]
        fn bookmark_sources(self: &Browser) -> QString;
        #[qinvokable]
        #[cxx_name = "importBookmarksFrom"]
        fn import_bookmarks_from(self: Pin<&mut Browser>, source: &QString) -> QString;
        /// The address selected text is written as, or "".
        #[qinvokable]
        #[cxx_name = "selectionUrl"]
        fn selection_url(self: &Browser, text: &QString) -> QString;
        #[qinvokable]
        #[cxx_name = "copyText"]
        fn copy_text(self: &Browser, text: &QString);
        /// For the start-up screen of a crashed tab or a failed page load (PostScreen.qml):
        /// what Kite, the engine that showed the page and the machine are (postscreen.rs).
        #[qinvokable]
        #[cxx_name = "postScreenInfo"]
        fn post_screen_info(self: &Browser, kweb: bool) -> QString;
        /// What copying an error page gives: a report of it for whoever looks into it
        /// (errorreport.rs), from what the page knows, as JSON.
        #[qinvokable]
        #[cxx_name = "errorReport"]
        fn error_report(self: &Browser, given: &QString) -> QString;
        /// The game behind that screen's prompt: started (`start`) or told a line.
        #[qinvokable]
        #[cxx_name = "postScreenGame"]
        fn post_screen_game(self: &Browser, session: &QString, line: &QString, start: bool) -> QString;
        #[qinvokable]
        #[cxx_name = "postScreenGameEnd"]
        fn post_screen_game_end(self: &Browser, session: &QString);
        /// For the performance part of kweb's developer tools: the processor time of
        /// the thread `thread` (a tab's script thread) and of Kite in all, and their memory, as
        /// JSON (devstats.rs).
        #[qinvokable]
        #[cxx_name = "devStats"]
        fn dev_stats(self: &Browser, thread: i32) -> QString;
        /// Copy Image for a page kweb shows: the picture at `url` fetched (with the page
        /// as referrer) and opened as kweb opens pictures, in a process of its own
        /// (`kweb::pictures`), onto the clipboard; `pictureCopied` says how it went.
        #[qinvokable]
        #[cxx_name = "copyImage"]
        fn copy_image(self: &Browser, url: &QString, referrer: &QString, user_agent: &QString);
        #[qsignal]
        #[cxx_name = "pictureCopied"]
        fn picture_copied(self: Pin<&mut Browser>, url: QString, ok: bool);
        /// For kweb's developer tools: the picture at `url` (a `data:` address, or fetched as
        /// for Copy Image, with the page as referrer), to be shown in them.
        /// `imagePreviewed`, with the same `key`, gives it as a `data:` address (a PNG of at
        /// most `most` pixels a side), with its type, its size in bytes and its own width
        /// and height; the address is empty when it is no picture or could not be fetched.
        /// (The picture itself is opened in a process of its own: `kweb::pictures`.)
        #[qinvokable]
        #[cxx_name = "previewImage"]
        fn preview_image(self: &Browser, key: &QString, url: &QString, referrer: &QString, most: i32);
        #[qsignal]
        #[cxx_name = "imagePreviewed"]
        fn image_previewed(self: Pin<&mut Browser>, key: QString, data_url: QString, mime: QString, bytes: i32, width: i32, height: i32);
        /// For kweb's developer tools: a few words in a page's font. `font` is its file as a
        /// `data:` address, `sample` says what is to be drawn, as JSON (`kweb::pictures::Sample`).
        /// `fontSampleDrawn`, with the same `key`, gives the picture as a `data:` address with
        /// its width and height; the address is empty when it is no font.
        #[qinvokable]
        #[cxx_name = "drawFontSample"]
        fn draw_font_sample(self: &Browser, key: &QString, font: &QString, sample: &QString);
        #[qsignal]
        #[cxx_name = "fontSampleDrawn"]
        fn font_sample_drawn(self: Pin<&mut Browser>, key: QString, data_url: QString, width: i32, height: i32);
        #[qinvokable]
        #[cxx_name = "engineInfo"]
        fn engine_info(self: &Browser) -> QString;
        /// The text of Kite's licence, for the About window.
        #[qinvokable]
        #[cxx_name = "licenseText"]
        fn license_text(self: &Browser) -> QString;
        /// Widevine, for protected video: what there is and what can be had, as JSON
        /// (widevine.rs, `state`). `widevineChanged` when that changes.
        #[qinvokable]
        #[cxx_name = "widevineState"]
        fn widevine_state(self: &Browser) -> QString;
        /// What Google says with it.
        #[qinvokable]
        #[cxx_name = "widevineLicense"]
        fn widevine_license(self: &Browser) -> QString;
        /// Downloads it from Google: the user was asked.
        #[qinvokable]
        #[cxx_name = "downloadWidevine"]
        fn download_widevine(self: Pin<&mut Browser>);
        #[qinvokable]
        #[cxx_name = "stopWidevineDownload"]
        fn stop_widevine_download(self: &Browser);
        /// Removes Kite's own copy; what went wrong, or "".
        #[qinvokable]
        #[cxx_name = "removeWidevine"]
        fn remove_widevine(self: Pin<&mut Browser>) -> QString;
        #[qsignal]
        #[cxx_name = "widevineChanged"]
        fn widevine_changed(self: Pin<&mut Browser>);
        /// Speech to text for pages: what models there are and what is being downloaded, as JSON
        /// (dictation.rs, `state`). `speechChanged` when that changes.
        #[qinvokable]
        #[cxx_name = "speechState"]
        fn speech_state(self: &Browser) -> QString;
        /// A page's wish for models (`KwebView::speechModelsWanted`; `models` with spaces between
        /// them): the user lets it have them, and they are downloaded.
        #[qinvokable]
        #[cxx_name = "allowSpeechModels"]
        fn allow_speech_models(self: Pin<&mut Browser>, id: &QString, models: &QString);
        #[qinvokable]
        #[cxx_name = "refuseSpeechModels"]
        fn refuse_speech_models(self: &Browser, id: &QString);
        /// The page doesn't wait for it any more.
        #[qinvokable]
        #[cxx_name = "forgetSpeechModels"]
        fn forget_speech_models(self: &Browser, id: &QString);
        /// Downloads a model: the user pressed for it.
        #[qinvokable]
        #[cxx_name = "downloadSpeechModel"]
        fn download_speech_model(self: Pin<&mut Browser>, model: &QString);
        #[qinvokable]
        #[cxx_name = "stopSpeechDownload"]
        fn stop_speech_download(self: &Browser, model: &QString);
        /// Removes a model; what went wrong, or "".
        #[qinvokable]
        #[cxx_name = "removeSpeechModel"]
        fn remove_speech_model(self: Pin<&mut Browser>, model: &QString) -> QString;
        #[qsignal]
        #[cxx_name = "speechChanged"]
        fn speech_changed(self: Pin<&mut Browser>);
        #[qinvokable]
        #[cxx_name = "systemWheelPixels"]
        fn system_wheel_pixels(self: &Browser) -> i32;
        /// Name of the extension doing content blocking instead of Kite, or "".
        #[qinvokable]
        #[cxx_name = "contentBlocker"]
        fn content_blocker(self: &Browser, in_private: bool) -> QString;
        #[qsignal]
        #[cxx_name = "adblockStatus"]
        fn adblock_status(self: Pin<&mut Browser>, message: QString);

        /// Show in Folder: ask the file manager for the file's folder with the
        /// file selected (kite_core::filemanager). `token`: a Wayland
        /// activation token for its window (WindowActivation.token()), or "".
        #[qinvokable]
        #[cxx_name = "showInFolder"]
        fn show_in_folder(self: Pin<&mut Browser>, path: &QString, token: &QString);
        /// Nothing took that request: the folder is all that can be opened.
        #[qsignal]
        #[cxx_name = "showInFolderFailed"]
        fn show_in_folder_failed(self: Pin<&mut Browser>, path: QString);

        // misc helpers
        #[qinvokable]
        #[cxx_name = "tempFile"]
        fn temp_file(self: &Browser, name: &QString) -> QString;
        /// What is in a file Kite made for the purpose, as a data: address; the file goes.
        #[qinvokable]
        #[cxx_name = "takeFileAsDataUrl"]
        fn take_file_as_data_url(self: &Browser, path: &QString) -> QString;
        #[qinvokable]
        #[cxx_name = "isRecordable"]
        fn is_recordable(self: &Browser, url: &QString) -> bool;
        #[qinvokable]
        #[cxx_name = "hostOf"]
        fn host_of(self: &Browser, url: &QString) -> QString;
        #[qinvokable]
        #[cxx_name = "displayUrl"]
        fn display_url(self: &Browser, url: &QString) -> QString;
        /// An address whole, as it is to be shown: a site's name that reads as another's in its
        /// true form ("xn--…"), nothing invisible, no name and password (kite_core::shown).
        #[qinvokable]
        #[cxx_name = "shownUrl"]
        fn shown_url(self: &Browser, url: &QString) -> QString;

        // privacy
        #[qinvokable]
        #[cxx_name = "clearPrivateData"]
        fn clear_private_data(self: Pin<&mut Browser>, json: &QString);
        /// Clears a container's cookies, site data and cache, in both engines.
        #[qinvokable]
        #[cxx_name = "clearContainerData"]
        fn clear_container_data(self: &Browser, id: &QString);
        /// The runtime changed this setting itself (Extensions.changed): settingChanged.
        #[qinvokable]
        #[cxx_name = "settingWasChanged"]
        fn setting_was_changed(self: Pin<&mut Browser>, key: &QString);
        /// The name of an extension that works with containers, or "": they stay on for it.
        #[qinvokable]
        #[cxx_name = "needsContainers"]
        fn needs_containers(self: &Browser) -> QString;
        /// What extensions know a container by (`cookieStoreId`); "" for ordinary tabs.
        #[qinvokable]
        #[cxx_name = "cookieStoreId"]
        fn cookie_store_id(self: &Browser, container: &QString) -> QString;
        /// A container was removed (Settings): its data is cleared, its folders go at the
        /// next start.
        #[qinvokable]
        #[cxx_name = "containerRemoved"]
        fn container_removed(self: &Browser, id: &QString);
    }

    impl cxx_qt::Threading for Browser {}
}

#[derive(Default)]
pub struct BrowserRust;

/// History was removed: what kweb takes for visited links follows (kwebview.rs). To be
/// called without the database held.
pub(crate) fn history_removed() {
    crate::kwebview::history_removed();
}

/// Takes a part out of the history, for the user or an extension; what follows the history
/// is told a moment later (`Effect::Changed`). Nothing in a profile that may not
/// (parental controls).
pub(crate) fn forget_history(what: &kite_core::history::Forget) {
    if !app().parental.allows(kite_core::parental::Permission::ClearHistory) {
        return;
    }
    let forgotten = app().runtime().forget_history(what);
    match forgotten {
        Ok(effects) => crate::extensions::apply_effects_async(effects),
        Err(e) => log::error!("history: {e:#}"),
    }
}

/// The history from a time on (ms since the epoch; 0: all of it).
pub(crate) fn since(start: i64) -> kite_core::history::Forget {
    match start {
        ..=0 => kite_core::history::Forget::All,
        start => kite_core::history::Forget::Between(start, i64::MAX),
    }
}

fn q(s: impl AsRef<str>) -> QString {
    QString::from(s.as_ref())
}
fn js(v: &Value) -> QString {
    q(v.to_string())
}

/// The page script making pages see `ua` as their user agent (identity.js).
/// `only`: whose pages, of those it is put into (see there), or "".
fn identity_script(ua: &str, only: &str) -> QString {
    let text = |s: &str| Value::String(s.to_owned()).to_string();
    q(include_str!("js/identity.js").replace("__KITE_UA__", &text(ua)).replace("__KITE_ONLY__", &text(only)))
}
fn parse(s: &QString) -> Value {
    serde_json::from_str(&s.to_string()).unwrap_or(Value::Null)
}

/// The tabs using MIDI devices.
fn midi_sessions() -> std::sync::MutexGuard<'static, std::collections::HashMap<i32, kite_core::midi::Session>> {
    static SESSIONS: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<i32, kite_core::midi::Session>>> = std::sync::OnceLock::new();
    SESSIONS.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

/// Turn location-bar text into a URL to load (used by the start page too).
pub fn resolve_input(text: &str) -> String {
    address_of(action_for(text))
}

fn address_of(action: LoadAction) -> String {
    match action {
        LoadAction::Url(u) | LoadAction::Name(u) => u,
        LoadAction::Search { url, .. } => url,
        LoadAction::Invalid => String::new(),
    }
}

/// [`resolve_input`] for an address that is gone to now: a name typed alone is remembered as
/// one ([`crate::state::Privacy::instead_of_https`]).
pub fn address_to_load(text: &str) -> String {
    let action = action_for(text);
    if let LoadAction::Name(u) | LoadAction::Url(u) = &action {
        app().privacy.typed(u, matches!(action, LoadAction::Name(_)));
    }
    address_of(action)
}

fn action_for(text: &str) -> LoadAction {
    let a = app();
    let engines = search::load_engines(&a.shared.db()).unwrap_or_default();
    let (def, enabled) = {
        let s = a.shared.settings();
        (s.get_str("general.searchEngine"), s.get_bool("general.searchFromLocationBar"))
    };
    let bm = a.shared.bookmarks.clone();
    let kw = move |k: &str| bm.lock().ok().and_then(|b| b.find_by_keyword(k).map(|n| n.url.clone()));
    search::load_action(text, &engines, &def, enabled, &kw)
}

fn node_brief(n: &Node) -> Value {
    json!({"id": n.id.to_string(), "type": match n.kind { Kind::Folder => "folder", Kind::Url => "url", Kind::Separator => "separator" },
           "title": n.name, "url": n.url, "keyword": n.keyword, "description": n.description,
           "children": n.children.len()})
}

fn notify_bookmarks(fx: Value) {
    let effects = app().runtime().browser_event("bookmarkEvent", &fx);
    crate::extensions::apply_effects_async(effects);
}

/// Tells extensions of a bookmark, folder or separator that is new, and of all in it.
fn bookmark_created(id: u64) {
    fn walk(b: &kite_core::bookmarks::Bookmarks, n: &Node, out: &mut Vec<Value>) {
        out.push(json!({"name": "onCreated", "args": [n.id.to_string(), b.node_json(n.id, false)]}));
        n.children.iter().for_each(|c| walk(b, c, out));
    }
    let mut events = vec![];
    {
        let b = app().shared.bookmarks();
        if let Some(n) = b.find(id) {
            walk(&b, n, &mut events);
        }
    }
    events.into_iter().for_each(notify_bookmarks);
}

/// Puts one into the bookmarks (at the end of the folder); its id, "" if it can't be.
fn new_bookmark(folder: &QString, or_else: fn(&kite_core::bookmarks::Bookmarks) -> u64, node: Node) -> QString {
    let added = {
        let mut b = app().shared.bookmarks();
        let folder = folder.to_string().parse().unwrap_or_else(|_| or_else(&b));
        b.insert(folder, None, node)
    };
    match added {
        Ok(id) => {
            bookmark_created(id);
            q(id.to_string())
        }
        Err(e) => {
            log::warn!("bookmarks: {e:#}");
            QString::default()
        }
    }
}

/// Whether this profile may change that setting (parental controls). With settings
/// locked, what stays open is what makes the browser one's own: how it looks, its
/// tabs and its shortcuts (those pages of Settings, with Site Settings, whose settings
/// aren't among these), and what menus and toolbars change as one goes. Whether a
/// plugin is on goes with the plugins; the settings of one that is on stay open, as
/// its toolbar button leads to them. Whether history is kept goes with the clearing
/// of it.
fn may_change_setting(key: &str) -> bool {
    use kite_core::parental::Permission;
    const LOOKS: [&str; 6] = ["window.", "devtools.", "speeddial.", "toolbar.", "appearance.", "tabs."];
    // (The last two: what Save Page As notes of where it was used.)
    const OPEN: [&str; 11] = [
        "shortcuts",
        "extensions.unpinned",
        "general.crashReportNotice",
        "general.welcome",
        "adblock.customRules",
        "browsing.fileFolderPath",
        "web.spellcheck",
        "web.spellcheckLanguages",
        "web.spellcheckWords",
        "downloads.saveAsFolder",
        "downloads.saveAsFormat",
    ];
    let p = &app().parental;
    if let Some(rest) = key.strip_prefix("plugins.") {
        // ("plugins.<id>.<setting>": ids have no dots.)
        return p.allows(Permission::Plugins)
            || rest.split_once('.').is_some_and(|(id, setting)| !matches!(setting, "enabled" | "installation") && plugin_is_on(id));
    }
    if matches!(key, "privacy.saveHistory" | "privacy.clearOnExit") && !p.allows(Permission::ClearHistory) {
        return false;
    }
    p.allows(Permission::Settings) || LOOKS.iter().any(|l| key.starts_with(l)) || OPEN.contains(&key)
}

/// Whether that plugin runs in this profile: as set, or as it starts out.
fn plugin_is_on(id: &str) -> bool {
    if crate::state::NO_PLUGINS.load(std::sync::atomic::Ordering::Relaxed) {
        return false;
    }
    let (on, installation) = {
        let settings = app().shared.settings();
        (settings.get(&format!("plugins.{id}.enabled")).as_bool(), settings.get(&format!("plugins.{id}.installation")))
    };
    let plugins = all_plugins();
    let Some(plugin) = plugins.iter().find(|p| p.id == id) else { return false };
    // (As Main.qml, `pluginEnabled`.)
    on.map_or(plugin.default_enabled, |on| on && installation.as_str().unwrap_or_default() == plugin.installation)
}

const PLUGINS_LOCKED: &str = "Plugins can't be installed or removed in this profile (parental controls).";
const SETTINGS_LOCKED: &str = "Settings are locked in this profile (parental controls).";

/// Parental controls are changed by the parent: with the password given, once one is set.
fn parent_is_here() -> Result<kite_core::parental::Parental, String> {
    let store = kite_core::parental::Parental::open().map_err(|e| e.to_string())?;
    let unlocked = app().parental.unlocked.load(std::sync::atomic::Ordering::Relaxed);
    // (A child's profile is one whatever the file says by now: with the file gone while
    // Kite runs there is no password to ask for, and this profile is still not the parent's.)
    if (store.has_password() || app().parental.is_child()) && !unlocked {
        return Err("Unlock Parental Controls with the parent password first.".into());
    }
    Ok(store)
}

/// What this profile may do right now (parental controls), for the windows.
fn parental_allows() -> Value {
    use kite_core::parental::Permission;
    let allows = |p| app().parental.allows(p);
    json!({"extensions": allows(Permission::Extensions), "plugins": allows(Permission::Plugins), "settings": allows(Permission::Settings),
           "privateWindows": app().parental.allows_private_windows(), "clearHistory": allows(Permission::ClearHistory)})
}

/// A Kite started from a profile that isn't a child's opens any profile: the parent
/// is at it already. (From a child's profile, the Kite started asks.)
fn parent_pass(start: &mut std::process::Command) {
    if app().parental.is_child() {
        return;
    }
    if let Some(pass) = kite_core::parental::Parental::open().ok().filter(|p| p.has_password()).and_then(|p| p.grant_pass()) {
        start.env(kite_core::parental::PASS_VARIABLE, pass);
    }
}

/// Settings the Rust side acts on itself (QML follows settingChanged).
fn apply_setting(key: &str, v: &serde_json::Value) {
    let a = app();
    match key {
        // (Extensions that work with containers hear of it.)
        kite_core::webext::identities::LIST => {
            let fx = a.runtime().containers_changed();
            crate::extensions::apply_effects_async(fx);
        }
        "extensions.enabled" => {
            let fx = a.runtime().set_on(v.as_bool().unwrap_or(true));
            crate::extensions::apply_effects_async(fx);
        }
        "adblock.enabled" => a.adblock.set_enabled(v.as_bool().unwrap_or(true)),
        "adblock.allowlist" => a.adblock.set_allowlist(serde_json::from_value(v.clone()).unwrap_or_default()),
        "web.doNotTrack" => a.do_not_track.store(v.as_bool().unwrap_or(false), std::sync::atomic::Ordering::Relaxed),
        "privacy.sendReferer" => {
            a.send_referer.store(v.as_bool().unwrap_or(true), std::sync::atomic::Ordering::Relaxed);
            kweb::set_send_referer(v.as_bool().unwrap_or(true));
        }
        "privacy.windowCookies" => kweb::set_window_cookies(v.as_bool().unwrap_or(true)),
        "privacy.cookies" => a.cookie_policy.store(crate::state::cookie_policy(v.as_str().unwrap_or("all")), std::sync::atomic::Ordering::Relaxed),
        "privacy.dnsOverHttps" | "privacy.dnsServer" => crate::ffi::apply_dns(),
        "browsing.safeBrowsing" | "browsing.safeBrowsingKey" => crate::state::safe_browsing_changed(),
        "privacy.revokedCertificates" => {
            if let Some(revocations) = &a.revocations {
                revocations.set_on(v.as_bool().unwrap_or(true));
            }
        }
        "web.wheelScrollPixels" => crate::ffi::set_wheel_pixels(v.as_i64().unwrap_or(0)),
        "web.touchpadSpeed" => crate::ffi::set_touchpad_speed(v.as_i64().unwrap_or(100)),
        "web.languages" => crate::kwebview::languages_changed(),
        "web.javascript" => kweb::set_scripts_enabled(v.as_bool().unwrap_or(true)),
        "web.localStorage" => kweb::set_local_storage(v.as_bool().unwrap_or(true)),
        "engine.kwebServiceWorkers" => {
            kweb::set_service_workers(v.as_bool().unwrap_or(true));
            crate::push::setting_changed();
        }
        "tabs.releaseIdleVideos" => kweb::set_idle_video_release(v.as_bool().unwrap_or(true).then_some(15)),
        "tabs.keepAnimationFrames" => kweb::set_keep_animation_frames(v.as_bool().unwrap_or(true)),
        "engine.kwebReleaseLeftSites" | "engine.kwebLeftSiteSeconds" => crate::kwebview::left_site_release_changed(),
        "engine.kwebFrameRate60" => crate::kwebview::frame_rate_cap_changed(),
        "web.spellcheck" | "web.spellcheckLanguages" | "web.spellcheckWords" => crate::kwebview::spelling_changed(),
        "engine.kwebHardwareVideo" => kweb::set_hardware_video_decoding(v.as_bool().unwrap_or(true)),
        "engine.kwebWebGpu" => kweb::set_webgpu(v.as_bool().unwrap_or(false)),
        "engine.kwebWidevine" => kweb::set_widevine(v.as_bool().unwrap_or(true)),
        "engine.kwebCrossOriginIsolation" => crate::kwebview::cross_origin_isolation_changed(),
        "privacy.webrtc" | "privacy.webrtcPublicOnly" => crate::kwebview::web_rtc_changed(),
        "privacy.speechRecognition" => crate::kwebview::speech_recognition_changed(),
        "privacy.push" => crate::push::setting_changed(),
        // ("web.userAgent" counts in kweb from the next start, and so for this as well.)
        k if k.starts_with("privacy.") || matches!(k, "engine.kwebOwnNameOnYouTube" | "web.ownNameOnYouTube" | "web.autoplay") => a.privacy.apply(k, v),
        _ => {}
    }
}

/// Those that any of Kite's engines has one for: kweb takes the system's Hunspell ones.
fn all_spell_dictionaries() -> Vec<String> {
    #[allow(unused_mut)]
    let mut names = crate::spelldicts::names();
    names.extend(kweb::spelling::dictionaries::installed().into_keys());
    names.sort();
    names.dedup();
    names
}

/// Bookmarks from another browser's profile (`source`: a browser_import::Source),
/// into a new folder in the Bookmarks Menu; what's there already stays out, so
/// that importing again only brings what's new. Says how it went.
fn import_bookmarks(source: &Value) -> String {
    use kite_core::browser_import as import;
    let result = (|| -> anyhow::Result<String> {
        let source: import::Source = serde_json::from_value(source.clone())?;
        let nodes = import::read(&source)?;
        let mut b = app().shared.bookmarks();
        let mut known = std::collections::HashSet::new();
        import::urls_in(&b.root.children, &mut known);
        let (nodes, new, already) = import::select(nodes, &known);
        let also = if already > 0 { format!(" ({already} you already had stayed out)") } else { String::new() };
        if new == 0 {
            return Ok(format!("Nothing new in {}{also}.", source.label()));
        }
        let name = format!("Imported from {}", source.label());
        let mut folder = Node::folder(&name);
        folder.children = nodes;
        let menu = b.menu_id();
        b.insert(menu, None, folder)?;
        let what = if new == 1 { "1 bookmark".to_owned() } else { format!("{new} bookmarks") };
        Ok(format!("Imported {what} into \"{name}\" in the Bookmarks Menu{also}."))
    })();
    result.unwrap_or_else(|e| format!("Import failed: {e}"))
}

/// The browsers found to import bookmarks from: [{label, source}].
pub fn import_sources() -> Value {
    let Some(dirs) = directories::BaseDirs::new() else { return json!([]) };
    let sources = kite_core::browser_import::detect(dirs.home_dir(), dirs.config_dir());
    json!(sources.iter().map(|s| json!({"label": s.label(), "source": s})).collect::<Vec<_>>())
}

fn local_folder(url: &QString) -> Option<std::path::PathBuf> {
    url::Url::parse(&url.to_string()).ok()?.to_file_path().ok()
}

fn report_adblock(thread: cxx_qt::CxxQtThread<qobject::Browser>, built: anyhow::Result<(usize, Vec<String>)>) {
    let msg = match built {
        Ok((n, failed)) if failed.is_empty() => format!("Content blocker ready ({n} filter lines)"),
        Ok((n, failed)) => format!("Couldn't be downloaded: {}. The rest is ready ({n} filter lines)", failed.join(", ")),
        Err(e) => format!("Content blocker error: {e}"),
    };
    let _ = thread.queue(move |o| o.adblock_status(q(msg)));
}

impl qobject::Browser {
    // ---- settings ---------------------------------------------------------
    fn setting(&self, key: &QString) -> QString {
        js(&app().shared.settings().get(&key.to_string()))
    }
    fn set_setting(mut self: Pin<&mut Self>, key: &QString, json: &QString) {
        let key = key.to_string();
        let v = parse(json);
        let a = app();
        if !may_change_setting(&key) {
            // (What asked shows the value that stays.)
            let stays = a.shared.settings().get(&key);
            self.setting_changed(q(&key), js(&stays));
            return;
        }
        let saved = a.shared.settings().set(&key, v.clone());
        apply_setting(&key, &v);
        self.as_mut().setting_changed(q(&key), js(&v));
        if let Err(e) = saved {
            log::error!("settings: {key} couldn't be saved: {e:#}");
            self.not_saved(q(format!("Settings can't be saved: {e}")));
        }
    }
    fn setting_was_changed(self: Pin<&mut Self>, key: &QString) {
        let v = app().shared.settings().get(&key.to_string());
        self.setting_changed(key.clone(), js(&v));
    }
    fn needs_containers(&self) -> QString {
        q(app().runtime().needs_containers().unwrap_or_default())
    }
    fn cookie_store_id(&self, container: &QString) -> QString {
        q(kite_core::webext::identities::store_id(&container.to_string()))
    }
    fn cookies_sealed(&self) -> bool {
        crate::sealed::sealed()
    }
    fn copy_cookies_to_kweb(&self) -> i32 {
        {
            let n = crate::kwebview::copy_cookies(&crate::ffi::all_cookies());
            log::info!("cookies: {n} of QtWebEngine's handed to kweb");
            return n as i32;
        }
        #[allow(unreachable_code)]
        0
    }
    fn test_switch(&self, name: &QString) -> bool {
        std::env::var(format!("KITE_TEST_{}", name)).is_ok_and(|v| !v.is_empty() && v != "0")
    }
    fn web_engine_cache_path(&self) -> QString {
        q(crate::containers::profile_cache_dir(&app().shared.profile.name).map(|d| d.to_string_lossy().into_owned()).unwrap_or_default())
    }
    fn web_engine_path(&self) -> QString {
        q(app().shared.profile.webengine_dir().to_string_lossy())
    }
    /// Whether pages can be shown with kweb here: a Kite built with it, whose kweb has not
    /// ended by a fault.
    fn kweb_available(&self) -> bool {
        !kweb::ended()
    }
    /// The scripts kweb runs in the pages it loads from now on: a JSON list of what Kite
    /// gives QtWebEngine's profiles ({name, sourceCode, worldId, runsOnSubFrames,
    /// injectionPoint}). See Main.installKwebScripts. (The content blocker's are asked for
    /// as each document starts: kwebview.rs, `site_scripts`.)
    #[allow(unused_variables)]
    fn set_kweb_scripts(&self, list: &QString) {
        crate::kwebview::set_user_scripts(&list.to_string());
    }
    /// Whether there is a small window for a page's video (the picture-in-picture plugin):
    /// kweb's pages are told, `document.pictureInPictureEnabled`.
    #[allow(unused_variables)]
    fn set_kweb_small_window(&self, available: bool) {
        kweb::set_small_window(available);
    }
    /// Do Not Track and Global Privacy Control for kweb's pages: built into kweb
    /// (`navigator` and the request headers), not a page script, which bot checks see.
    #[allow(unused_variables)]
    fn set_kweb_privacy_signals(&self, do_not_track: bool, global_privacy_control: bool) {
        kweb::set_privacy_signals(do_not_track, global_privacy_control);
    }
    /// The sites with fingerprint protection in kweb's pages, a JSON object of host → seed
    /// (Main.qml fingerprintSeed): built into kweb, not js/fingerprint.js, whose replaced
    /// functions checks for tampering see.
    #[allow(unused_variables)]
    fn set_kweb_fingerprint_sites(&self, sites: &QString) {
        {
            let sites: std::collections::HashMap<String, u32> = serde_json::from_str(&sites.to_string()).unwrap_or_default();
            kweb::set_fingerprint_sites(sites);
        }
    }
    fn profile_name(&self) -> QString {
        q(&app().shared.profile.name)
    }
    fn initial_urls(&self) -> QString {
        let urls: Vec<String> = app().initial_urls.iter().map(|u| address_to_load(u)).collect();
        js(&json!(urls))
    }
    fn is_private(&self) -> bool {
        app().private
    }

    // ---- location bar -----------------------------------------------------
    fn resolve_input_q(&self, text: &QString) -> QString {
        q(resolve_input(&text.to_string()))
    }
    fn address_to_load_q(&self, text: &QString) -> QString {
        q(address_to_load(&text.to_string()))
    }

    /// History + bookmark completions for the location bar popup.
    /// (`in_private`: for a private window, where the history only shows if
    /// "privacy.privateHistorySuggestions" says so; bookmarks always do.)
    fn complete(&self, text: &QString, in_private: bool) -> QString {
        let text = text.to_string();
        let a = app();
        let needle = text.trim().to_lowercase();
        let rank = |url: &str| kite_core::history::match_rank(url, &text);
        // What fits the address best first, bookmarks before the history among equals.
        // (A bookmark's keyword is the address it stands for.)
        let mut bookmarks: Vec<(u8, String, String)> = a
            .shared
            .bookmarks()
            .search(&text)
            .into_iter()
            .map(|b| (if b.keyword.to_lowercase() == needle { 0 } else { rank(&b.url) }, b.url.clone(), b.name.clone()))
            .collect();
        bookmarks.sort_by_key(|b| b.0);
        bookmarks.truncate(4);
        let mut found: Vec<(u8, u8, String, String)> = bookmarks.into_iter().map(|(r, url, title)| (r, 0, url, title)).collect();
        let from_history = !in_private || a.shared.settings().get_bool("privacy.privateHistorySuggestions");
        let history = if from_history { kite_core::history::complete(&a.shared.db(), &text, 10).unwrap_or_default() } else { vec![] };
        found.extend(history.into_iter().map(|h| (rank(&h.url), 1, h.url, h.title)));
        found.sort_by_key(|f| (f.0, f.1));
        let mut seen = std::collections::HashSet::new();
        let out: Vec<Value> = found
            .into_iter()
            .filter(|f| seen.insert(f.2.clone()))
            .take(10)
            .map(|(_, source, url, title)| json!({"type": if source == 0 { "bookmark" } else { "history" }, "url": url, "title": title}))
            .collect();
        js(&Value::Array(out))
    }

    fn request_suggestions(self: Pin<&mut Self>, text: &QString) {
        let text = text.to_string();
        let a = app();
        if !a.shared.settings().get_bool("general.showSearchSuggestions") || text.trim().is_empty() || a.private {
            return;
        }
        // (An address isn't the search engine's business: it can have a password in it, or
        // name a machine at home. Nor is what won't be searched for.)
        if !matches!(action_for(&text), LoadAction::Search { .. }) {
            return;
        }
        // A child's profile with safe search: none. Kite asks the search engine for
        // these itself, not by the address that keeps the engine to safe search, and
        // what an engine suggests for a few letters isn't filtered by anything.
        if a.parental.restrictions().is_some_and(|r| r.safe_search) {
            return;
        }
        let def = a.shared.settings().get_str("general.searchEngine");
        let engine = search::load_engines(&a.shared.db()).unwrap_or_default().into_iter().find(|e| e.name == def);
        let Some(engine) = engine.filter(|e| !e.suggestions_url.is_empty()) else { return };
        let thread = self.qt_thread();
        std::thread::spawn(move || {
            let url = engine.suggestions_url.replace("%s", &percent_encoding::utf8_percent_encode(&text, percent_encoding::NON_ALPHANUMERIC).to_string());
            let body = ureq_get(&url);
            let list = search::parse_suggestions(&body);
            let _ = thread.queue(move |o| o.suggestions_ready(q(&text), js(&json!(list.into_iter().take(6).collect::<Vec<_>>()))));
        });
    }

    // ---- history ----------------------------------------------------------
    // (`a.private` is the whole of Kite started with --private; `in_private` a
    // private window of a normal run.)
    fn record_visit(self: Pin<&mut Self>, url: &QString, title: &QString, in_private: bool) {
        let a = app();
        if in_private || a.private || !a.shared.settings().get_bool("privacy.saveHistory") {
            return;
        }
        let (url, title) = (url.to_string(), title.to_string());
        let added = kite_core::history::add_visit(&a.shared.db(), &url, &title).ok().flatten();
        if added.is_some() {
            crate::kwebview::add_visited_link(&url);
        }
        if let Some(id) = added {
            let entry = kite_core::history::get(&a.shared.db(), &url).ok().flatten();
            if let Some(e) = entry {
                let fx = a.runtime().browser_event(
                    "historyVisited",
                    &json!({"entry": {"id": id.to_string(), "url": e.url, "title": e.title, "lastVisitTime": e.date, "visitCount": e.count, "typedCount": 0}}),
                );
                crate::extensions::apply_effects_async(fx);
            }
            self.history_changed();
        }
    }
    fn update_title(self: Pin<&mut Self>, url: &QString, title: &QString, in_private: bool) {
        let a = app();
        if in_private || a.private {
            return;
        }
        let _ = kite_core::history::update_title(&a.shared.db(), &url.to_string(), &title.to_string());
    }
    fn history(&self, query: &QString, start: f64, end: f64, limit: i32) -> QString {
        let query = query.to_string();
        // Searching is looking for a page; without it, it's what happened, in order.
        let find = if query.trim().is_empty() { kite_core::history::search } else { kite_core::history::search_ranked };
        let list = find(&app().shared.db(), &query, start as i64, end as i64, limit.max(1) as usize).unwrap_or_default();
        js(&serde_json::to_value(list).unwrap_or_default())
    }
    fn delete_history(&self, ids_json: &QString) {
        let ids: Vec<i64> = serde_json::from_str(&ids_json.to_string()).unwrap_or_default();
        forget_history(&kite_core::history::Forget::Entries(ids));
    }
    fn clear_history(&self) {
        forget_history(&kite_core::history::Forget::All);
    }

    // ---- bookmarks --------------------------------------------------------
    fn bookmark_tree(&self, folder: &QString) -> QString {
        let b = app().shared.bookmarks();
        let id: u64 = folder.to_string().parse().unwrap_or(b.toolbar_id());
        let Some(n) = b.find(id) else { return q("[]") };
        js(&Value::Array(n.children.iter().map(node_brief).collect()))
    }
    fn bookmark_roots(&self) -> QString {
        let b = app().shared.bookmarks();
        js(&json!({"toolbar": b.toolbar_id().to_string(), "menu": b.menu_id().to_string(), "unsorted": b.unsorted_id().to_string(),
                   "roots": b.root.children.iter().map(node_brief).collect::<Vec<_>>()}))
    }
    fn bookmark_folders(&self) -> QString {
        let b = app().shared.bookmarks();
        let mut out = vec![];
        fn walk(n: &Node, depth: usize, out: &mut Vec<Value>) {
            for c in n.children.iter().filter(|c| c.kind == Kind::Folder) {
                out.push(json!({"id": c.id.to_string(), "title": c.name, "depth": depth}));
                walk(c, depth + 1, out);
            }
        }
        walk(&b.root, 0, &mut out);
        js(&Value::Array(out))
    }
    fn search_bookmarks(&self, text: &QString) -> QString {
        let b = app().shared.bookmarks();
        js(&Value::Array(b.search(&text.to_string()).into_iter().map(node_brief).collect()))
    }
    fn bookmark_for_url(&self, url: &QString) -> QString {
        let b = app().shared.bookmarks();
        let url = url.to_string();
        match b.find_by_url(&url).first() {
            Some(n) => {
                let parent = b.parent_of(n.id).map(|(p, _)| p.to_string()).unwrap_or_default();
                let mut v = node_brief(n);
                v["parent"] = parent.into();
                js(&v)
            }
            None => q("null"),
        }
    }
    fn add_bookmark(mut self: Pin<&mut Self>, url: &QString, title: &QString, folder: &QString) -> QString {
        let id = new_bookmark(folder, |b| b.unsorted_id(), Node::url(&title.to_string(), &url.to_string()));
        self.as_mut().bookmarks_changed();
        id
    }
    fn add_folder(mut self: Pin<&mut Self>, parent: &QString, name: &QString) -> QString {
        let id = new_bookmark(parent, |b| b.unsorted_id(), Node::folder(&name.to_string()));
        self.as_mut().bookmarks_changed();
        id
    }
    fn add_separator(self: Pin<&mut Self>, parent: &QString) {
        new_bookmark(parent, |b| b.toolbar_id(), Node::separator());
        self.bookmarks_changed();
    }
    fn update_bookmark(self: Pin<&mut Self>, id: &QString, json: &QString) {
        let v = parse(json);
        let id_s = id.to_string();
        if let Ok(id) = id_s.parse::<u64>() {
            let updated = app().shared.bookmarks().update(id, v["title"].as_str(), v["url"].as_str(), v["keyword"].as_str(), v["description"].as_str());
            if updated.is_ok() {
                notify_bookmarks(json!({"name": "onChanged", "args": [id_s, {"title": v["title"], "url": v["url"]}]}));
            }
        }
        self.bookmarks_changed();
    }
    fn move_bookmark(self: Pin<&mut Self>, id: &QString, parent: &QString, index: i32) {
        if let (Ok(id), Ok(parent)) = (id.to_string().parse::<u64>(), parent.to_string().parse::<u64>()) {
            let moved = {
                let mut b = app().shared.bookmarks();
                let was = b.parent_of(id);
                let moved = b.move_to(id, parent, (index >= 0).then_some(index as usize));
                was.filter(|_| moved.is_ok()).zip(b.parent_of(id))
            };
            if let Some(((old_parent, old_index), (parent, index))) = moved.filter(|(was, is)| was != is) {
                let info = json!({"parentId": parent.to_string(), "index": index, "oldParentId": old_parent.to_string(), "oldIndex": old_index});
                notify_bookmarks(json!({"name": "onMoved", "args": [id.to_string(), info]}));
            }
        }
        self.bookmarks_changed();
    }
    fn remove_bookmark(self: Pin<&mut Self>, id: &QString) {
        let id_s = id.to_string();
        if let Ok(id) = id_s.parse::<u64>() {
            let info = {
                let b = app().shared.bookmarks();
                b.parent_of(id).map(|(p, i)| json!({"parentId": p.to_string(), "index": i, "node": b.node_json(id, true)}))
            };
            if app().shared.bookmarks().remove(id).is_ok() {
                notify_bookmarks(json!({"name": "onRemoved", "args": [id_s, info]}));
            }
        }
        self.bookmarks_changed();
    }

    /// Import Falkon `bookmarks.json` or a Netscape bookmarks HTML file
    /// (exported by Firefox, Chrome, ...). Imported items go to a new folder.
    fn import_bookmarks(self: Pin<&mut Self>, path: &QString) -> QString {
        let path = kite_core::util::local_path(&path.to_string());
        let result = (|| -> anyhow::Result<usize> {
            let text = std::fs::read_to_string(&path)?;
            let mut folder = Node::folder("Imported");
            if text.trim_start().starts_with('{') {
                folder.children = kite_core::bookmarks::parse(text.as_bytes())?.0;
            } else {
                folder.children = parse_netscape(&text);
            }
            // A keyword is what is typed in the address bar to get its bookmark, and goes
            // before anything else the words could mean. One from a file that reads as
            // an address ("bank.example") would take that address over.
            fn tame(n: &mut Node) {
                if n.keyword.contains(['.', ':', '/']) {
                    n.keyword.clear();
                }
                n.children.iter_mut().for_each(tame);
            }
            tame(&mut folder);
            fn count(n: &Node) -> usize {
                n.children.iter().map(|c| if c.kind == Kind::Url { 1 } else { count(c) }).sum()
            }
            let n = count(&folder);
            let id = {
                let mut b = app().shared.bookmarks();
                let menu = b.menu_id();
                b.insert(menu, None, folder)?
            };
            bookmark_created(id);
            Ok(n)
        })();
        self.bookmarks_changed();
        match result {
            Ok(n) => q(format!("Imported {n} bookmarks into \"Imported\" in the Bookmarks Menu.")),
            Err(e) => q(format!("Import failed: {e}")),
        }
    }

    /// Export as Netscape bookmarks HTML (importable by every browser).
    fn export_bookmarks(&self, path: &QString) -> QString {
        let path = kite_core::util::local_path(&path.to_string()).to_string_lossy().into_owned();
        let b = app().shared.bookmarks();
        fn esc(s: &str) -> String {
            s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
        }
        fn walk(n: &Node, ind: usize, out: &mut String) {
            let pad = "    ".repeat(ind);
            for c in &n.children {
                match c.kind {
                    Kind::Folder => {
                        out.push_str(&format!("{pad}<DT><H3>{}</H3>\n{pad}<DL><p>\n", esc(&c.name)));
                        walk(c, ind + 1, out);
                        out.push_str(&format!("{pad}</DL><p>\n"));
                    }
                    Kind::Url => out.push_str(&format!("{pad}<DT><A HREF=\"{}\" SHORTCUTURL=\"{}\">{}</A>\n", esc(&c.url), esc(&c.keyword), esc(&c.name))),
                    Kind::Separator => out.push_str(&format!("{pad}<HR>\n")),
                }
            }
        }
        let mut out = String::from("<!DOCTYPE NETSCAPE-Bookmark-file-1>\n<META HTTP-EQUIV=\"Content-Type\" CONTENT=\"text/html; charset=UTF-8\">\n<TITLE>Bookmarks</TITLE>\n<H1>Bookmarks</H1>\n<DL><p>\n");
        walk(&b.root, 1, &mut out);
        out.push_str("</DL>\n");
        match std::fs::write(&path, out) {
            Ok(_) => q(format!("Bookmarks exported to {path}")),
            Err(e) => q(format!("Export failed: {e}")),
        }
    }

    // ---- session ----------------------------------------------------------
    fn save_session(self: Pin<&mut Self>, json: &QString) {
        let a = app();
        if a.private {
            return;
        }
        if let Ok(windows) = serde_json::from_str(&json.to_string()) {
            let _ = a.shared.session().set_windows(windows);
        }
    }
    fn last_session(&self) -> QString {
        js(&serde_json::to_value(&app().shared.session().data.windows).unwrap_or_default())
    }
    fn set_running(self: Pin<&mut Self>, running: bool) {
        let mut s = app().shared.session();
        s.data.running = running;
        let _ = s.save();
    }
    fn crashed_last_time(&self) -> bool {
        app().shared.session().crashed_last_time()
    }
    fn start_external_download(&self, url: &QString, file_name: &QString) -> QString {
        let (on, program, arguments) = {
            let s = app().shared.settings();
            (s.get_bool("downloads.external"), s.get_str("downloads.externalProgram"), s.get_str("downloads.externalArguments"))
        };
        // (Only with the setting on, and for an address on the web: this starts a program.)
        let url_text = url.to_string();
        if !on || !(url_text.starts_with("https://") || url_text.starts_with("http://")) {
            return js(&json!({"error": "no external download manager is set up"}));
        }
        js(&match kite_core::external::start_download_manager(&program, &arguments, &url.to_string(), &file_name.to_string()) {
            Ok(name) => json!({"name": name}),
            Err(e) => {
                log::warn!("external download manager: {e}");
                json!({"error": e})
            }
        })
    }
    fn crash_report(&self) -> QString {
        q(crate::crash::report().unwrap_or_default())
    }
    fn take_new_crash_report(&self) -> bool {
        crate::crash::take_new_report()
    }
    fn note_private_window(&self) {
        crate::crash::note_private_window();
    }
    fn log_folder_url(&self) -> QString {
        q(crate::crash::dir().and_then(|d| url::Url::from_directory_path(d).ok()).map(|u| u.to_string()).unwrap_or_default())
    }
    fn check_crash_handler(&self) {
        crate::crash::install_signal_handlers();
    }
    fn push_closed_tab(self: Pin<&mut Self>, json: &QString) {
        if let Ok(t) = serde_json::from_str(&json.to_string()) {
            app().shared.session().push_closed_tab(t);
        }
    }
    fn pop_closed_tab(self: Pin<&mut Self>, index: i32) -> QString {
        let t = app().shared.session().pop_closed_tab(index.max(0) as usize);
        js(&serde_json::to_value(t).unwrap_or_default())
    }
    fn closed_tabs(&self) -> QString {
        js(&serde_json::to_value(&app().shared.session().data.closed_tabs).unwrap_or_default())
    }
    fn push_closed_window(self: Pin<&mut Self>, json: &QString) {
        if let Ok(w) = serde_json::from_str(&json.to_string()) {
            app().shared.session().push_closed_window(w);
        }
    }
    fn pop_closed_window(self: Pin<&mut Self>, index: i32) -> QString {
        let w = app().shared.session().pop_closed_window(index.max(0) as usize);
        js(&serde_json::to_value(w).unwrap_or_default())
    }
    fn closed_windows(&self) -> QString {
        js(&serde_json::to_value(&app().shared.session().data.closed_windows).unwrap_or_default())
    }

    // ---- downloads --------------------------------------------------------
    /// Create (id <= 0) or update a download record; returns its id.
    fn download_update(self: Pin<&mut Self>, json: &QString) -> i32 {
        let v = parse(json);
        let a = app();
        let (id, created, rec) = {
            let mut d = a.shared.downloads();
            let mut id = v["id"].as_u64().unwrap_or(0);
            let created = id == 0;
            if created {
                id = d.next_id();
            }
            let old = d.items.iter().find(|i| i.id == id).cloned();
            let rec = kite_core::downloads::DownloadRecord {
                id,
                url: v["url"].as_str().map(str::to_owned).or(old.as_ref().map(|o| o.url.clone())).unwrap_or_default(),
                path: v["path"].as_str().map(str::to_owned).or(old.as_ref().map(|o| o.path.clone())).unwrap_or_default(),
                mime: v["mime"].as_str().map(str::to_owned).or(old.as_ref().map(|o| o.mime.clone())).unwrap_or_default(),
                total: v["total"].as_i64().unwrap_or(old.as_ref().map(|o| o.total).unwrap_or(0)),
                received: v["received"].as_i64().unwrap_or(old.as_ref().map(|o| o.received).unwrap_or(0)),
                state: v["state"].as_str().map(str::to_owned).or(old.as_ref().map(|o| o.state.clone())).unwrap_or_else(|| "in_progress".into()),
                started: old.as_ref().map(|o| o.started).unwrap_or_else(kite_core::util::now_ms),
                // (All of a private run are: listed while it lasts, and not written down.)
                private: a.private || v["private"].as_bool().or(old.as_ref().map(|o| o.private)).unwrap_or(false),
                finished: if v["state"].as_str().is_some_and(|s| s != "in_progress") {
                    kite_core::util::now_ms()
                } else {
                    old.as_ref().map(|o| o.finished).unwrap_or(0)
                },
                by: v["by"].as_str().map(str::to_owned).or(old.as_ref().map(|o| o.by.clone())).unwrap_or_default(),
                how: v["how"].as_str().map(str::to_owned).or(old.as_ref().map(|o| o.how.clone())).unwrap_or_default(),
            };
            d.upsert(rec.clone());
            (id, created, rec)
        };
        let j = kite_core::webext::runtime::download_json(&rec);
        let fx = if rec.private {
            vec![]
        } else if created {
            a.runtime().browser_event("downloadCreated", &json!({"args": [j]}))
        } else if v["state"].is_string() {
            a.runtime().browser_event("downloadChanged", &json!({"args": [{"id": id, "state": {"current": rec.state}}]}))
        } else {
            vec![]
        };
        crate::extensions::apply_effects_async(fx);
        self.downloads_changed();
        id as i32
    }
    fn site_answer(&self, host: &QString, what: &QString, private_window: bool) -> i32 {
        crate::siteanswers::site_answer(&host.to_string(), &what.to_string(), private_window)
    }
    fn keep_site_answer(&self, host: &QString, what: &QString, private_window: bool, answer: i32) {
        crate::siteanswers::keep_site_answer(&host.to_string(), &what.to_string(), private_window, answer)
    }
    fn forget_private_answers(&self) {
        crate::siteanswers::forget_private_answers();
        app().adblock.forget_private();
    }
    fn forget_private_downloads(self: Pin<&mut Self>) {
        app().shared.downloads().forget_private();
        self.downloads_changed();
    }
    fn downloads(&self) -> QString {
        js(&serde_json::to_value(&app().shared.downloads().items).unwrap_or_default())
    }
    fn remove_download(self: Pin<&mut Self>, id: i32) {
        app().shared.downloads().remove(&[id as u64]);
        self.downloads_changed();
    }
    fn clear_downloads(self: Pin<&mut Self>) {
        app().shared.downloads().clear_finished(0);
        self.downloads_changed();
    }
    fn unique_download_path(&self, dir: &QString, name: &QString) -> QString {
        let dir = std::path::PathBuf::from(dir.to_string());
        // (Named by the site, mostly: see util::download_file_name.)
        let name = kite_core::util::download_file_name(&name.to_string());
        let mut p = dir.join(&name);
        let (stem, ext) = match name.rsplit_once('.') {
            Some((s, e)) if !s.is_empty() => (s.to_owned(), format!(".{e}")),
            _ => (name.clone(), String::new()),
        };
        // (Taken too: the name of a file still coming, which is there with `.part`
        // (kweb) or `.download` (QtWebEngine) after it until it is whole.)
        let taken = |p: &std::path::Path| {
            p.exists() || [".part", ".download"].iter().any(|ending| std::path::Path::new(&format!("{}{ending}", p.to_string_lossy())).exists())
        };
        let mut i = 1;
        while taken(&p) {
            p = dir.join(format!("{stem} ({i}){ext}"));
            i += 1;
        }
        q(p.to_string_lossy())
    }
    fn remove_download_parts(&self) {
        app().shared.downloads().remove_parts();
    }
    #[allow(unused_variables)]
    fn kweb_download(&self, what: &QString, id: &QString, path: &QString) -> QString {
        {
            let id = id.to_string().parse::<u64>().unwrap_or(0);
            let yes = |b: bool| q(if b { "1" } else { "" });
            match what.to_string().as_str() {
                "accept" => return yes(kweb::downloads::accept(id, std::path::Path::new(&path.to_string()))),
                "retry" => return yes(kweb::downloads::retry(id)),
                "cancel" => kweb::downloads::cancel(id),
                "forget" => kweb::downloads::forget(id),
                "state" => {
                    use kweb::downloads::State;
                    let (received, total, state) = match kweb::downloads::state(id) {
                        Some((received, total, state)) => (
                            received,
                            total.map_or(-1, |total| total as i64),
                            match state {
                                State::InProgress => "in_progress",
                                State::Complete => "complete",
                                State::Failed => "failed",
                                State::Cancelled => "cancelled",
                                State::FailedToWrite => "failed_file",
                            },
                        ),
                        None => (0, -1, "unknown"),
                    };
                    return js(&serde_json::json!({"received": received, "total": total, "state": state}));
                }
                _ => {}
            }
        }
        QString::default()
    }

    // ---- search engines -----------------------------------------------------
    fn engines(&self) -> QString {
        js(&serde_json::to_value(search::load_engines(&app().shared.db()).unwrap_or_default()).unwrap_or_default())
    }
    fn save_engines(self: Pin<&mut Self>, json: &QString) {
        if !app().parental.allows(kite_core::parental::Permission::Settings) {
            return;
        }
        if let Ok(list) = serde_json::from_str::<Vec<search::SearchEngine>>(&json.to_string()) {
            let _ = search::save_engines(&app().shared.db(), &list);
        }
    }
    fn search_url(&self, engine: &QString, query: &QString) -> QString {
        let engines = search::load_engines(&app().shared.db()).unwrap_or_default();
        let name = engine.to_string();
        let e = engines.iter().find(|e| e.name == name).or_else(|| engines.first());
        q(e.map(|e| search::search_url(e, &query.to_string())).unwrap_or_default())
    }

    // ---- site settings ------------------------------------------------------
    fn site_settings(&self, host: &QString) -> QString {
        js(&serde_json::to_value(kite_core::sitesettings::get(&app().shared.db(), &host.to_string()).unwrap_or_default()).unwrap_or_default())
    }
    fn set_site_setting(self: Pin<&mut Self>, host: &QString, key: &QString, value: i32) {
        let a = app();
        if a.private && key.to_string() == "zoom" {
            return;
        }
        let db = a.shared.db();
        let _ = kite_core::sitesettings::set(&db, &host.to_string(), &key.to_string(), value as i64);
        // (A site left with nothing of its own isn't one with settings.)
        let _ = kite_core::sitesettings::clear_if_empty(&db, &host.to_string());
        drop(db);
        app().privacy.load_site_rules(&app().shared);
        if key.to_string() == "notifications" {
            crate::push::permissions_changed();
        }
    }
    fn set_link_handler(self: Pin<&mut Self>, scheme: &QString, url: &QString, decision: i32) {
        let a = app();
        if a.private {
            return;
        }
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        if let Err(e) = kite_core::sitesettings::set_handler(&a.shared.db(), &scheme.to_string(), &url.to_string(), decision as i64, now) {
            log::warn!("A site's answer about links wasn't kept: {e}");
        }
    }
    fn link_handler_target(&self, url: &QString) -> QString {
        let url = url.to_string();
        // (Asked for every address a tab goes to: for most, nothing to look up.)
        if !url.split_once(':').is_some_and(|(scheme, _)| kite_core::sitesettings::link_scheme_allowed(&scheme.to_ascii_lowercase())) {
            return QString::default();
        }
        q(kite_core::sitesettings::link_target(&app().shared.db(), &url).ok().flatten().unwrap_or_default())
    }
    fn all_site_settings(&self) -> QString {
        let list = kite_core::sitesettings::all(&app().shared.db()).unwrap_or_default();
        js(&Value::Array(list.into_iter().map(|(h, s)| json!({"host": h, "settings": s})).collect()))
    }
    fn clear_site_settings(self: Pin<&mut Self>, host: &QString) {
        let _ = kite_core::sitesettings::clear(&app().shared.db(), &host.to_string());
        app().privacy.load_site_rules(&app().shared);
        crate::push::permissions_changed();
    }
    fn instead_of_https(&self, url: &QString) -> QString {
        q(app().privacy.instead_of_https(&url.to_string()).unwrap_or_default())
    }
    fn look_where_http_leads(&self, asks: &QString) -> bool {
        use kite_core::httpleads::{can_be_asked, look, Leads};
        let asks = asks.to_string();
        let Some(query) = asks.strip_prefix("kite:https-only?") else { return false };
        let http = url::form_urlencoded::parse(query.as_bytes()).find(|(k, _)| k == "url").and_then(|(_, v)| url::Url::parse(&v).ok());
        let Some(http) = http.filter(can_be_asked) else { return false };
        let a = app();
        let own = a.privacy.qtwebengine_user_agent.read().unwrap_or_else(|e| e.into_inner()).clone();
        // (As a page's request would say it, but for what is chosen for single sites.)
        let user_agent = match kite_core::util::resolve_user_agent(&a.shared.settings().get_str("web.userAgent"), &own) {
            none if none.is_empty() => kite_core::util::firefox_user_agent_now(),
            chosen => chosen,
        };
        let mut headers = vec![("User-Agent", user_agent), ("Accept", "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8".to_owned())];
        let languages = self.accept_language().to_string();
        if !languages.is_empty() {
            headers.push(("Accept-Language", languages));
        }
        let thread = self.qt_thread();
        std::thread::spawn(move || {
            // (The way the page would take.)
            let to = match look(&http, kite_core::net::config_for(http.as_str()), &headers) {
                Leads::Home(to) => to.into(),
                Leads::Elsewhere(to) => crate::state::https_only_question(&http, Some(&to)),
                Leads::Nowhere => asks.clone(),
            };
            let _ = thread.queue(move |o| o.http_leads_to(q(&asks), q(&to)));
        });
        true
    }
    fn fingerprint_script(&self, seed: u32) -> QString {
        q(include_str!("js/fingerprint.js").replace("__KITE_SEED__", &seed.to_string()))
    }
    fn force_light_script(&self) -> QString {
        q(include_str!("js/force_light.js"))
    }
    fn hook_container_profiles(&self) {
        crate::ffi::hook_container_profiles();
    }
    fn hook_main_profiles(&self) {
        crate::ffi::hook_main_profiles();
    }
    fn save_page_resources(&self, json: &QString, path: &QString, format: i32) -> QString {
        // (kweb's user agent for the page's site: the one its page was fetched with.)
        let page = serde_json::from_str::<Value>(&json.to_string()).ok().and_then(|page| page["url"].as_str().map(str::to_owned));
        let user_agent = kweb_user_agent_for(page.as_deref());
        match crate::pagesave::start(&json.to_string(), &path.to_string(), format, user_agent) {
            0 => QString::default(),
            id => q(id.to_string()),
        }
    }
    fn page_save_state(&self, id: &QString) -> QString {
        q(crate::pagesave::state(id.to_string().parse().unwrap_or(0)))
    }
    fn cancel_page_save(&self, id: &QString) {
        crate::pagesave::cancel(id.to_string().parse().unwrap_or(0));
    }
    fn write_data_url(&self, url: &QString, path: &QString) -> bool {
        crate::pagesave::data_url_bytes(&url.to_string()).is_some_and(|bytes| std::fs::write(path.to_string(), bytes).is_ok())
    }
    fn delete_session_cookies(&self) {
        crate::ffi::delete_session_cookies();
    }
    fn start_page_import(&self, target: &QString, path: &QString) -> bool {
        let root = app().shared.profile.root().to_owned();
        match kite_core::startpage::import(&root, &target.to_string(), std::path::Path::new(&path.to_string())) {
            Ok(()) => true,
            Err(e) => {
                log::warn!("start page: cannot copy {path}: {e}");
                false
            }
        }
    }
    fn start_page_create(&self, target: &QString) -> QString {
        let root = app().shared.profile.root().to_owned();
        q(kite_core::startpage::create(&root, &target.to_string()).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default())
    }
    fn start_page_copy_path(&self, target: &QString) -> QString {
        q(kite_core::startpage::index(app().shared.profile.root(), &target.to_string()).to_string_lossy())
    }
    fn file_modified(&self, path: &QString) -> f64 {
        std::fs::metadata(path.to_string())
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as f64)
            .unwrap_or(0.0)
    }
    fn safe_browsing_check(&self, url: &QString) -> QString {
        q(app().safe_browsing.check(&url.to_string()).map(|t| t.as_str()).unwrap_or(""))
    }
    fn allow_from_warning(&self, link: &QString) -> QString {
        let link = link.to_string();
        let Some(rest) = link.strip_prefix("kite:") else { return q("") };
        let (page, query) = rest.split_once('?').unwrap_or((rest, ""));
        let param = |name: &str| url::form_urlencoded::parse(query.as_bytes()).find(|(k, _)| k == name).map(|(_, v)| v.into_owned()).unwrap_or_default();
        if param("key") != crate::state::warning_key() {
            return q("");
        }
        let target = param("url");
        let Ok(u) = url::Url::parse(&target) else { return q("") };
        let Some(host) = u.host_str() else { return q("") };
        match (page, u.scheme()) {
            ("dangerous-allow", "http" | "https") => app().safe_browsing.allow(host),
            ("https-allow", "http") => app().privacy.allow_http(host),
            // (The other site it leads to: nothing to allow, only gone to.)
            ("https-go", "https") => {}
            _ => return q(""),
        }
        q(&target)
    }
    fn safe_browsing_status(&self) -> QString {
        q(app().safe_browsing.status())
    }
    fn revocations_status(&self) -> QString {
        q(app().revocations.as_ref().map(|revocations| revocations.status()).unwrap_or_default())
    }
    fn debug_mode(&self) -> bool {
        crate::state::DEBUG.load(std::sync::atomic::Ordering::Relaxed)
    }
    fn safe_browsing_entries(&self, filter: &QString, offset: i32, limit: i32) -> QString {
        if !self.debug_mode() {
            return q("{}");
        }
        let (total, page) = app().safe_browsing.debug_entries(&filter.to_string(), offset.max(0) as usize, limit.clamp(0, 5000) as usize);
        js(
            &json!({"total": total, "entries": page.into_iter().map(|(list, entry, threat)| json!({"list": list, "entry": entry, "threat": threat})).collect::<Vec<_>>()}),
        )
    }
    fn safe_browsing_explain(&self, url: &QString) -> QString {
        if !self.debug_mode() {
            return q("{}");
        }
        js(&app().safe_browsing.debug_explain(&url.to_string()))
    }
    fn set_site_text(self: Pin<&mut Self>, host: &QString, key: &QString, value: &QString) {
        {
            let db = app().shared.db();
            let _ = kite_core::sitesettings::set_text(&db, &host.to_string(), &key.to_string(), &value.to_string());
            let _ = kite_core::sitesettings::clear_if_empty(&db, &host.to_string());
        }
        app().privacy.load_site_rules(&app().shared);
    }
    fn user_agent_presets(&self) -> QString {
        let mut list = vec![json!({"name": "Kite, naming QtWebEngine", "userAgent": kite_core::util::QTWEBENGINE_USER_AGENT})];
        // (kweb by its engine's own name; Kite's own in QtWebEngine.)
        list.push(json!({"name": "kweb, naming Servo", "userAgent": kite_core::util::SERVO_USER_AGENT}));
        list.extend(kite_core::util::USER_AGENT_PRESETS.iter().map(|(name, ua)| json!({"name": name, "userAgent": ua})));
        js(&Value::Array(list))
    }
    fn kept_user_agent(&self, chosen: &QString) -> QString {
        q(kite_core::util::kept_user_agent(&chosen.to_string()))
    }
    fn current_user_agent(&self, chosen: &QString) -> QString {
        q(kite_core::util::current_user_agent(&chosen.to_string()))
    }
    fn set_qtwebengine_user_agent(&self, ua: &QString) {
        *app().privacy.qtwebengine_user_agent.write().unwrap_or_else(|e| e.into_inner()) = ua.to_string();
    }
    fn spell_dictionaries(&self) -> QString {
        js(&json!(all_spell_dictionaries()))
    }
    fn resolve_spell_languages(&self, languages: &QString) -> QString {
        let wanted: Vec<String> = serde_json::from_str(&languages.to_string()).unwrap_or_default();
        js(&json!(kite_core::util::spell_languages(&wanted, &all_spell_dictionaries())))
    }
    fn spell_check_languages(&self) -> QString {
        const KEY: &str = "web.spellcheckLanguages";
        let chosen = || app().shared.settings().get(KEY);
        let on = app().shared.settings().get_bool("web.spellcheck");
        let wanted: Vec<String> = serde_json::from_value(chosen()).unwrap_or_default();
        let languages = kite_core::util::spell_languages(&wanted, &crate::spelldicts::names());
        // (With one more made, the profiles are given them anew, as after a change in Settings.)
        let thread = self.qt_thread();
        let made = move || drop(thread.queue(move |o| o.setting_changed(q(KEY), js(&chosen()))));
        js(&json!(crate::spelldicts::ready(languages, on, made)))
    }
    fn accept_language(&self) -> QString {
        let languages = kite_core::util::page_languages(&app().shared.settings().get_str("web.languages"));
        let header = kite_core::util::accept_language_header(&languages);
        *app().privacy.accept_language.write().unwrap_or_else(|e| e.into_inner()) = header.clone();
        q(header)
    }
    fn system_languages(&self) -> QString {
        q(kite_core::util::system_languages().join(", "))
    }
    fn global_identity_script(&self) -> QString {
        crate::ffi::global_user_agent()
            .map(|ua| identity_script(&ua, ""))
            .or_else(|| app().privacy.youtube_user_agent().map(|ua| identity_script(&ua, "YOUTUBE")))
            .unwrap_or_default()
    }
    fn site_identity_script(&self, host: &QString) -> QString {
        match app().privacy.site_user_agent(&host.to_string()) {
            Some(ua) => identity_script(&ua, ""),
            None => QString::default(),
        }
    }
    fn reset_site_settings(self: Pin<&mut Self>, host: &QString) {
        let _ = kite_core::sitesettings::reset(&app().shared.db(), &host.to_string());
        app().privacy.load_site_rules(&app().shared);
        crate::push::permissions_changed();
    }

    // ---- content blocking ---------------------------------------------------
    fn reload_adblock(self: Pin<&mut Self>, again: bool) {
        let thread = self.qt_thread();
        app().reload_adblock(again, move |r| report_adblock(thread, r));
    }
    fn folder_file_count(&self, folder: &QString) -> i32 {
        local_folder(folder).map_or(0, |f| kite_core::util::count_files(&f, 10000) as i32)
    }
    fn local_path(&self, url: &QString) -> QString {
        q(local_folder(url).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default())
    }
    fn folder_exists(&self, folder: &QString) -> bool {
        local_folder(folder).is_some_and(|f| f.is_dir())
    }
    fn file_filters(&self, accepted: &QString) -> QString {
        q(crate::ffi::file_name_filters(&accepted.to_string()))
    }
    fn refresh_adblock(self: Pin<&mut Self>) {
        let thread = self.qt_thread();
        app().refresh_adblock(move |r| report_adblock(thread, r));
    }
    fn adblock_blocked_on(&self, host: &QString, in_private: bool) -> i32 {
        app().adblock.blocked_on(&host.to_string(), in_private) as i32
    }
    fn adblock_blocked_list(&self, host: &QString, in_private: bool) -> QString {
        js(&json!(app().adblock.blocked_list(&host.to_string(), in_private)))
    }
    fn adblock_clear_blocked(&self, host: &QString, in_private: bool) {
        app().adblock.clear_blocked(&host.to_string(), in_private);
    }
    fn adblock_allow(self: Pin<&mut Self>, host: &QString, allow: bool) {
        let a = app();
        let host = host.to_string();
        let host = host.trim_start_matches("www.");
        let mut list: Vec<String> = serde_json::from_value(a.shared.settings().get("adblock.allowlist")).unwrap_or_default();
        // (Blocking again takes the exceptions it is under with it: the one for
        // example.com holds on shop.example.com.)
        list.retain(|entry| if allow { entry != host } else { !kite_core::adblock::covers(entry, host) });
        if allow {
            list.push(host.to_owned());
        }
        let value = json!(list);
        let _ = a.shared.settings().set("adblock.allowlist", value.clone());
        a.adblock.set_allowlist(list);
        self.setting_changed(q("adblock.allowlist"), js(&value));
    }
    fn set_wake_lock(&self, tab_id: i32, on: bool, site: &QString) -> bool {
        let mut screen = app().screen.lock().unwrap_or_else(|e| e.into_inner());
        // (Without a site's name for a private window's tab: the reason goes to the
        // desktop, which shows and may keep it.)
        let reason = if site.is_empty() { "A page is keeping the screen on".to_owned() } else { format!("{site} is keeping the screen on") };
        match screen.set(tab_id as i64, on, &reason) {
            Ok(()) => true,
            Err(e) => {
                log::warn!("screen wake lock for tab {tab_id}: {e}");
                false
            }
        }
    }

    fn wake_lock_script(&self) -> QString {
        q(include_str!("js/wakelock.js"))
    }
    fn view_source_script(&self) -> QString {
        q(include_str!("js/view_source.js"))
    }
    fn pointer_lock_script(&self) -> QString {
        q(include_str!("js/pointerlock.js"))
    }
    fn context_menu_script(&self, unblock: bool) -> QString {
        q(include_str!("js/context_menu.js").replace("__KITE_FRAME_SECRET__", &FRAME_SECRET).replace("__KITE_AUTO__", if unblock { "true" } else { "false" }))
    }
    fn replay_context_click(&self) {
        crate::ffi::replay_context_click();
    }
    fn text_unblock_script(&self) -> QString {
        q(include_str!("js/text_unblock.js"))
    }
    fn pointer_lock_relay_script(&self) -> QString {
        q(include_str!("js/pointerlock_relay.js").replace("__KITE_FRAME_SECRET__", &FRAME_SECRET))
    }
    fn third_party_storage_script(&self) -> QString {
        q(include_str!("js/third_party_storage.js"))
    }

    fn scrollbar_script(&self) -> QString {
        // Whether Chromium was started with overlay scrollbars (main.rs, or
        // the user's own flags): the setting may have changed since.
        let on = std::env::var("QTWEBENGINE_CHROMIUM_FLAGS").is_ok_and(|f| f.contains("FluentOverlayScrollbar"));
        q(if on { include_str!("js/scrollbars.js") } else { "" })
    }

    fn named_sessions(&self) -> QString {
        js(&json!(named_sessions().list()))
    }

    fn named_session(&self, name: &QString) -> QString {
        js(&named_sessions().get(&name.to_string()).map_or(json!([]), |s| json!(s.windows)))
    }

    fn save_named_session(&self, name: &QString, windows: &QString) -> QString {
        // (A Kite started with --private keeps nothing.)
        if app().private {
            return q("A private Kite doesn't keep sessions.");
        }
        let result = serde_json::from_str(&windows.to_string())
            .map_err(anyhow::Error::from)
            .and_then(|w| named_sessions().save(&name.to_string(), w, kite_core::util::now_ms()));
        q(result.err().map(|e| e.to_string()).unwrap_or_default())
    }

    fn add_to_named_session(&self, name: &QString, tabs: &QString, groups: &QString) -> QString {
        if app().private {
            return q("A private Kite doesn't keep sessions.");
        }
        let result = (|| {
            let tabs = serde_json::from_str(&tabs.to_string())?;
            let groups = serde_json::from_str(&groups.to_string())?;
            named_sessions().add_tabs(&name.to_string(), tabs, &groups, kite_core::util::now_ms())
        })();
        q(result.err().map(|e: anyhow::Error| e.to_string()).unwrap_or_default())
    }

    fn rename_named_session(&self, from: &QString, to: &QString) -> QString {
        q(named_sessions().rename(&from.to_string(), &to.to_string()).err().map(|e| e.to_string()).unwrap_or_default())
    }

    fn delete_named_session(&self, name: &QString) -> QString {
        q(named_sessions().delete(&name.to_string()).err().map(|e| e.to_string()).unwrap_or_default())
    }

    fn is_external_url(&self, url: &QString) -> bool {
        search::is_external_url(&url.to_string())
    }

    fn without_script(&self, text: &QString) -> QString {
        q(search::without_script(&text.to_string()))
    }

    fn kweb_forms_script(&self) -> QString {
        q(kite_core::webext::scripts::kweb_forms_js())
    }

    fn frame_forms_script(&self) -> QString {
        q(kite_core::webext::scripts::frame_forms_js(&FRAME_SECRET))
    }

    fn frame_secret(&self) -> QString {
        q(&*FRAME_SECRET)
    }

    fn plugin_secret(&self, id: &QString) -> QString {
        q(plugin_secret(&id.to_string()))
    }

    fn plugin_of_secret(&self, message: &QString) -> QString {
        q(plugin_of_secret(&message.to_string()).unwrap_or_default())
    }

    fn print_dialog(self: Pin<&mut Self>, title: &QString) {
        *PRINT_THREAD.lock().unwrap_or_else(|e| e.into_inner()) = Some(self.qt_thread());
        let Ok(title) = std::ffi::CString::new(title.to_string()) else { return };
        // SAFETY: a function of Kite's C++ (`cpp/`), with the C signature declared above; `title`
        // is a NUL-terminated CString that lives through the call.
        unsafe { crate::ffi::kite_cpp_print_dialog(title.as_ptr()) }
    }

    fn print_submit(&self) {
        // SAFETY: a function of Kite's C++ (`cpp/`), with the C signature declared above.
        unsafe { crate::ffi::kite_cpp_print_submit() }
    }

    fn print_cancel(&self) {
        // SAFETY: a function of Kite's C++ (`cpp/`), with the C signature declared above.
        unsafe { crate::ffi::kite_cpp_print_cancel() }
    }

    fn profiles(&self) -> QString {
        js(&json!(kite_core::profiles::Profiles::open().map(|p| p.list()).unwrap_or_default()))
    }

    fn open_profile(&self, name: &QString) {
        if let Some(mut start) = crate::another_kite(&["--profile", &name.to_string()]) {
            parent_pass(&mut start);
            crate::let_run(start);
        }
    }

    fn manage_profiles(&self) {
        if let Some(mut start) = crate::another_kite(&["--pick-profile-open"]) {
            parent_pass(&mut start);
            crate::let_run(start);
        }
    }

    // ---- parental controls ---------------------------------------------------
    fn parental_session(&self) -> QString {
        let p = &app().parental;
        js(&json!({"child": p.is_child(), "unlocked": p.unlocked.load(std::sync::atomic::Ordering::Relaxed), "allows": parental_allows(),
                   "restored": crate::state::PARENTAL_RESTORED.load(std::sync::atomic::Ordering::Relaxed)}))
    }

    fn may_set_setting(&self, key: &QString) -> bool {
        may_change_setting(&key.to_string())
    }

    fn parental_dismiss_restored(self: Pin<&mut Self>) -> QString {
        let done = parent_is_here().and_then(|store| store.dismiss_restored().map_err(|e| e.to_string()));
        self.parental_changed();
        q(done.err().unwrap_or_default())
    }

    fn parental(&self) -> QString {
        use kite_core::parental::LISTS;
        let a = app();
        let store = kite_core::parental::Parental::open().ok();
        let children = store.as_ref().map(|p| p.children()).unwrap_or_default();
        // (Sites as they are shown: "bücher.example", which is kept as "xn--…".)
        let shown = |r: &kite_core::parental::Restrictions| {
            let sites = |list: &[String]| list.iter().map(|site| kite_core::shown::shown_host(site)).collect();
            kite_core::parental::Restrictions { blocked: sites(&r.blocked), allowed: sites(&r.allowed), ..r.clone() }
        };
        let profiles: Vec<Value> = kite_core::profiles::Profiles::open()
            .map(|p| p.list())
            .unwrap_or_default()
            .into_iter()
            .map(|p| json!({"name": p.name, "child": p.child, "inUse": p.in_use, "isDefault": p.is_default, "restrictions": children.get(&p.name).map(shown)}))
            .collect();
        let status = a.parental.filter.status();
        let lists: Vec<Value> = LISTS
            .iter()
            .zip(status)
            .map(|(l, s)| json!({"id": l.id, "name": l.name, "about": l.about, "home": l.home, "updated": s.updated, "error": s.error}))
            .collect();
        js(&json!({
            "hasPassword": store.as_ref().is_some_and(|p| p.has_password()),
            "child": a.parental.is_child(),
            "unlocked": a.parental.unlocked.load(std::sync::atomic::Ordering::Relaxed),
            "lockUnrestricted": store.as_ref().is_none_or(|p| p.lock_unrestricted()),
            "profile": a.shared.profile.name,
            "private": a.private,
            "allows": parental_allows(),
            "restrictions": a.parental.restrictions().as_ref().map(shown),
            "defaults": kite_core::parental::Restrictions::default(),
            "profiles": profiles,
            "lists": lists,
            "sites": a.parental.filter.len(),
            // When they were changed outside Kite and put back (ms), until the parent has seen it.
            "restored": store.as_ref().map_or(0, |p| p.restored()),
            "minPassword": kite_core::parental::MIN_PASSWORD,
        }))
    }

    fn parental_unlock(self: Pin<&mut Self>, password: &QString) -> QString {
        let checked = kite_core::parental::Parental::open().and_then(|p| p.verify(&password.to_string()));
        match checked {
            Ok(()) => {
                app().parental.unlocked.store(true, std::sync::atomic::Ordering::Relaxed);
                self.parental_changed();
                QString::default()
            }
            Err(e) => q(e.to_string()),
        }
    }

    fn parental_lock(self: Pin<&mut Self>) {
        if app().parental.unlocked.swap(false, std::sync::atomic::Ordering::Relaxed) {
            self.parental_changed();
        }
    }

    fn parental_set_password(self: Pin<&mut Self>, current: &QString, password: &QString) -> QString {
        // (A child's profile never sets the first one: it has one, or the file was tampered with.)
        if app().parental.is_child() && !app().parental.unlocked.load(std::sync::atomic::Ordering::Relaxed) {
            return q("Unlock Parental Controls with the parent password first.");
        }
        match kite_core::parental::Parental::open().and_then(|p| p.set_password(&current.to_string(), &password.to_string())) {
            Ok(()) => {
                // The one who set it is the parent, here and now.
                app().parental.unlocked.store(true, std::sync::atomic::Ordering::Relaxed);
                self.parental_changed();
                QString::default()
            }
            Err(e) => q(e.to_string()),
        }
    }

    fn parental_set_lock_unrestricted(self: Pin<&mut Self>, on: bool) -> QString {
        let done = parent_is_here().and_then(|store| store.set_lock_unrestricted(on).map_err(|e| e.to_string()));
        self.parental_changed();
        q(done.err().unwrap_or_default())
    }

    fn parental_set_child(mut self: Pin<&mut Self>, profile: &QString, json: &QString) -> QString {
        let (profile, json) = (profile.to_string(), json.to_string());
        let mut engine = None;
        let done = (|| -> Result<(), String> {
            let store = parent_is_here()?;
            let restrictions =
                if json.is_empty() { None } else { Some(serde_json::from_str::<kite_core::parental::Restrictions>(&json).map_err(|e| e.to_string())?) };
            let unknown = store.set_child(&profile, restrictions).map_err(|e| e.to_string())?;
            // This profile's own: followed from here on. (Another's that's open follows
            // when it's opened next.)
            if profile == app().shared.profile.name && !app().private {
                app().parental.set(store.restrictions(&profile));
                engine = app().parental.keep_search_engine_usable(&app().shared);
                crate::kwebview::safe_search_changed();
            }
            if unknown.is_empty() {
                Ok(())
            } else {
                Err(format!("Saved, but this isn't a site: {}", unknown.join(", ")))
            }
        })();
        if let Some(engine) = engine {
            let engine = json!(engine);
            apply_setting("general.searchEngine", &engine);
            self.as_mut().setting_changed(q("general.searchEngine"), js(&engine));
        }
        self.parental_changed();
        q(done.err().unwrap_or_default())
    }

    fn parental_allow_site(self: Pin<&mut Self>, link: &QString, password: &QString) -> QString {
        let link = link.to_string();
        let done = (|| -> Result<String, String> {
            let query = link.strip_prefix("kite:blocked-allow?").ok_or("")?;
            let param = |name: &str| url::form_urlencoded::parse(query.as_bytes()).find(|(k, _)| k == name).map(|(_, v)| v.into_owned()).unwrap_or_default();
            if param("key") != crate::state::warning_key() {
                return Err(String::new());
            }
            let target = param("url");
            let site = kite_core::parental::site_name(&kite_core::util::host_of(&target)).ok_or("")?;
            let a = app();
            let store = kite_core::parental::Parental::open().map_err(|e| e.to_string())?;
            store.verify(&password.to_string()).map_err(|e| e.to_string())?;
            store.allow_site(&a.shared.profile.name, &site).map_err(|e| e.to_string())?;
            a.parental.set(store.restrictions(&a.shared.profile.name));
            log::info!("parental controls: {site} allowed by the parent");
            Ok(target)
        })();
        self.parental_changed();
        js(&match done {
            Ok(url) => json!({"url": url}),
            Err(e) => json!({"error": e}),
        })
    }

    fn parental_update_lists(&self) {
        app().parental.update_lists(true);
    }

    fn reader_open(&self, source: &QString, json: &QString, background: &QString, text: &QString, link: &QString) -> QString {
        let colors = kite_core::reader::Colors { background: background.to_string(), text: text.to_string(), link: link.to_string() };
        q(kite_core::reader::open(&source.to_string(), &json.to_string(), colors).unwrap_or_default())
    }

    fn reader_source(&self, url: &QString) -> QString {
        q(kite_core::reader::source_of(&url.to_string()).unwrap_or_default())
    }

    fn reader_apply_script(&self) -> QString {
        q(kite_core::reader::Prefs::from_settings(&app().shared.settings()).apply_script())
    }

    fn cached_favicon(&self, page_url: &QString) -> QString {
        use base64::Engine;
        match kite_core::favicons::for_url(&app().shared.db(), &page_url.to_string()) {
            Ok(Some(png)) => q(format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(png))),
            _ => QString::default(),
        }
    }

    fn save_favicon(&self, page_url: &QString, icon_url: &QString, view_name: &QString) {
        crate::ffi::save_favicon(&page_url.to_string(), &icon_url.to_string(), &view_name.to_string());
    }

    fn save_fetched_favicon(&self, page_url: &QString, data_url: &QString) {
        use base64::Engine;
        let data_url = data_url.to_string();
        let Some(b64) = data_url.strip_prefix("data:image/png;base64,") else { return };
        // (Small: it was scaled to 64 px in the page.)
        if b64.len() > 512 * 1024 {
            return;
        }
        let Ok(png) = base64::engine::general_purpose::STANDARD.decode(b64) else { return };
        if !png.starts_with(b"\x89PNG\r\n\x1a\n") {
            return;
        }
        if let Err(e) = app().shared.save_icon(&page_url.to_string(), &png) {
            log::warn!("saving favicon for {page_url}: {e}");
        }
    }

    fn favicon_track(&self, view_name: &QString, track: bool) {
        crate::ffi::favicon_track(&view_name.to_string(), track);
    }

    fn adopted_view(&self, view_name: &QString) {
        crate::ffi::adopted_view(&view_name.to_string());
    }

    fn key_sequence_text(&self, key: i32, modifiers: i32) -> QString {
        q(crate::ffi::key_text(key, modifiers))
    }

    fn key_sequence_display(&self, sequence: &QString) -> QString {
        q(crate::ffi::key_native(&sequence.to_string()))
    }

    // ---- Plasma Integration (plugins/plasma-integration) --------------------
    fn plasma_mpris(&self) -> &'static kite_core::plasma::mpris::Mpris {
        static MPRIS: std::sync::OnceLock<kite_core::plasma::mpris::Mpris> = std::sync::OnceLock::new();
        MPRIS.get_or_init(|| {
            let thread = self.qt_thread();
            kite_core::plasma::mpris::Mpris::start(move |command| {
                let _ = thread.queue(move |o| o.plasma_command(js(&json!(command))));
            })
        })
    }
    fn plasma_media(&self, tab_id: i32, frame: &QString, state: &QString) {
        // (From the page: anything that doesn't fit counts as nothing being there.)
        let report = serde_json::from_str(&state.to_string()).unwrap_or(None);
        self.plasma_mpris().report(tab_id, frame.to_string(), report);
    }
    fn plasma_forget_tab(&self, tab_id: i32) {
        self.plasma_mpris().forget_tab(tab_id);
    }
    fn plasma_jobs(&self) -> &'static kite_core::plasma::jobs::Jobs {
        static JOBS: std::sync::OnceLock<kite_core::plasma::jobs::Jobs> = std::sync::OnceLock::new();
        JOBS.get_or_init(|| {
            let thread = self.qt_thread();
            kite_core::plasma::jobs::Jobs::start(move |event| {
                let _ = thread.queue(move |o| o.plasma_job_event(js(&json!(event))));
            })
        })
    }
    fn plasma_job_started(&self, id: i32, path: &QString, url: &QString) {
        self.plasma_jobs().started(id, path.to_string(), url.to_string());
    }
    fn plasma_job_progress(&self, id: i32, received: f64, total: f64) {
        self.plasma_jobs().progress(id, received as i64, total as i64);
    }
    fn plasma_job_paused(&self, id: i32, paused: bool) {
        self.plasma_jobs().paused(id, paused);
    }
    fn plasma_job_finished(&self, id: i32, state: &QString, received: f64, error: &QString) {
        use kite_core::plasma::jobs::End;
        let end = match state.to_string().as_str() {
            "complete" => End::Complete,
            "cancelled" => End::Cancelled,
            _ => End::Failed,
        };
        self.plasma_jobs().finished(id, end, received as i64, error.to_string());
    }
    fn plasma_jobs_forget(&self) {
        self.plasma_jobs().forget_all();
    }
    fn plasma_runner(&self) -> &'static kite_core::plasma::krunner::Runner {
        use kite_core::plasma::krunner::{Browser as RunnerBrowser, Picked, Runner};
        static RUNNER: std::sync::OnceLock<Runner> = std::sync::OnceLock::new();
        struct Link(cxx_qt::CxxQtThread<qobject::Browser>);
        // (Only ever queueing onto the interface's thread.)
        impl RunnerBrowser for Link {
            fn wants_tabs(&self) {
                let _ = self.0.queue(|o| o.plasma_runner_wants_tabs());
            }
            fn picked(&self, picked: Picked) {
                let _ = self.0.queue(move |o| o.plasma_runner_picked(js(&json!(picked))));
            }
        }
        RUNNER.get_or_init(|| Runner::start(app().shared.clone(), Link(self.qt_thread())))
    }
    fn plasma_runner_configure(&self, config: &QString) {
        // (From the plugin's own QML: it always fits.)
        self.plasma_runner().configure(serde_json::from_str(&config.to_string()).unwrap_or_default());
    }
    fn plasma_runner_answer_tabs(&self, tabs: &QString) {
        self.plasma_runner().answer_tabs(serde_json::from_str(&tabs.to_string()).unwrap_or_default());
    }
    fn listen_for_starts(&self) {
        let qt = self.qt_thread();
        crate::kwebview::set_tab_opener(move |url, container, private| {
            let (url, container) = (url.to_owned(), container.to_owned());
            let _ = qt.queue(move |o| o.service_worker_opens(QString::from(&url), QString::from(&container), private));
        });
        let qt = self.qt_thread();
        crate::kwebview::set_notice_shower(move |id, notice| {
            let _ = qt.queue(move |o| {
                let notice = notice.map(|notice| js(&notice)).unwrap_or_default();
                o.site_notice(QString::from(&id.to_string()), notice)
            });
        });
        let qt = self.qt_thread();
        crate::push::begin(move || {
            let _ = qt.queue(|_| crate::kwebview::start_engine());
        });
        let Some(instance) = crate::state::INSTANCE.lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
        let qt = self.qt_thread();
        std::thread::spawn(move || {
            instance.serve(move |r| {
                let _ = qt.queue(move |o| {
                    let urls: Vec<String> = r.urls.iter().map(|u| address_to_load(u)).filter(|u| !u.is_empty()).collect();
                    o.started_again(js(&json!({"urls": urls, "newWindow": r.urls.is_empty(), "token": r.token})));
                });
            });
        });
    }
    fn site_notice_is(&self, id: &QString, what: i32, button: i32) {
        if let Ok(id) = id.to_string().parse() {
            crate::kwebview::site_notice_is(id, what, button);
        }
    }
    fn midi_start(&self, tab_id: i32, site: &QString, sysex: bool) -> QString {
        let qt = self.qt_thread();
        let on_event = move |event: kite_core::midi::Event| {
            let _ = qt.queue(move |o| o.midi_event(tab_id, js(&json!(event))));
        };
        match kite_core::midi::Session::open(&site.to_string(), sysex, on_event) {
            Ok((session, ports)) => {
                midi_sessions().insert(tab_id, session);
                js(&json!(ports))
            }
            Err(e) => {
                log::info!("Web MIDI: {e}");
                QString::default()
            }
        }
    }
    fn midi_command(&self, tab_id: i32, command: &QString) {
        let sessions = midi_sessions();
        let Some(session) = sessions.get(&tab_id) else { return };
        let Ok(command) = serde_json::from_str::<Value>(&command.to_string()) else { return };
        let id = command["id"].as_str().unwrap_or_default();
        match command["op"].as_str() {
            Some("open") => session.open_port(id),
            Some("close") => session.close_port(id),
            Some("allowSysex") => session.allow_sysex(),
            Some("send") => {
                let Some(data) = command["data"].as_array() else { return };
                let bytes: Option<Vec<u8>> = data.iter().map(|b| b.as_u64().and_then(|b| u8::try_from(b).ok())).collect();
                if let Some(bytes) = bytes {
                    session.send(id, bytes);
                }
            }
            _ => {}
        }
    }
    fn show_in_folder(self: Pin<&mut Self>, path: &QString, token: &QString) {
        let (path, token) = (path.to_string(), token.to_string());
        let thread = self.qt_thread();
        // (It waits for the file manager, which may have to start.)
        std::thread::spawn(move || {
            if let Err(e) = kite_core::filemanager::show_item(std::path::Path::new(&path), &token) {
                log::info!("Show in Folder, opening the folder instead: {e}");
                let _ = thread.queue(move |o| o.show_in_folder_failed(q(&path)));
            }
        });
    }
    fn midi_stop(&self, tab_id: i32) {
        midi_sessions().remove(&tab_id);
    }
    fn page_info_script(&self) -> QString {
        q(include_str!("js/pageinfo.js"))
    }
    fn page_site_facts(&self, url: &QString) -> QString {
        let host = kite_core::util::host_of(&url.to_string());
        let a = app();
        let (visits, pages) = kite_core::history::site_visits(&a.shared.db(), &host).unwrap_or_default();
        let site = crate::ffi::site_of(&host);
        let site = if site.is_empty() { host.clone() } else { site };
        // (Both engines', as Settings lists them.)
        #[allow(unused_mut)]
        let mut cookies = crate::cookies::of_webengine("");
        cookies.extend(crate::kwebview::cookies(None));
        let cookies =
            kite_core::shared::cookies_by_site(&cookies, &crate::ffi::site_of).into_iter().find(|(s, _)| *s == site).map_or(0, |(_, list)| list.len());
        js(&json!({"host": host, "site": site, "visits": visits, "pages": pages, "cookies": cookies}))
    }
    fn web_midi_script(&self) -> QString {
        q(include_str!("js/webmidi.js"))
    }
    fn use_activation_token(&self, token: &QString) {
        // Qt's Wayland code takes it from there when a window asks to be activated.
        // (As such tokens are. It comes from whatever started Kite with an address: a
        // NUL in it would stop Kite, set_var takes none.)
        let token = token.to_string();
        if !token.is_empty() && token.len() <= 512 && token.chars().all(|c| c.is_ascii_graphic()) {
            std::env::set_var("XDG_ACTIVATION_TOKEN", token);
        }
    }
    fn plasma_devices(&self) -> QString {
        js(&json!(*PLASMA_DEVICES.lock().unwrap_or_else(|e| e.into_inner())))
    }
    fn plasma_refresh_devices(&self) {
        use std::sync::atomic::{AtomicBool, Ordering};
        // Only one at a time: a stuck daemon shouldn't collect threads.
        static ASKING: AtomicBool = AtomicBool::new(false);
        if ASKING.swap(true, Ordering::SeqCst) {
            return;
        }
        std::thread::spawn(|| {
            let devices = kite_core::plasma::kdeconnect::devices().unwrap_or_else(|e| {
                log::debug!("KDE Connect: {e}");
                Vec::new()
            });
            *PLASMA_DEVICES.lock().unwrap_or_else(|e| e.into_inner()) = devices;
            ASKING.store(false, Ordering::SeqCst);
        });
    }
    fn plasma_can_send(&self, url: &QString) -> bool {
        kite_core::plasma::kdeconnect::can_send(&url.to_string())
    }
    fn plasma_share(&self, device: &QString, url: &QString) {
        let (device, url) = (device.to_string(), url.to_string());
        let thread = self.qt_thread();
        std::thread::spawn(move || {
            let error = kite_core::plasma::kdeconnect::share(&device, &url).err().map(|e| e.to_string()).unwrap_or_default();
            if !error.is_empty() {
                log::warn!("KDE Connect: {error}");
            }
            let _ = thread.queue(move |o| o.plasma_shared(q(&device), q(&url), q(&error)));
        });
    }

    fn plugins(&self) -> QString {
        q(serde_json::to_string(&all_plugins()).unwrap_or_else(|_| "[]".into()))
    }

    fn plugin_file(&self, path: &QString) -> QString {
        let path = path.to_string();
        if let Some((_, text)) = PLUGIN_FILES.iter().find(|(p, _)| *p == path) {
            return q(*text);
        }
        let Some(dir) = installed_plugins_dir() else { return q("") };
        q(kite_core::plugins::read_installed_file(&dir, &path).unwrap_or_else(|e| {
            log::warn!("plugin: {e}");
            String::new()
        }))
    }

    fn page_user_agent(&self, url: &QString) -> QString {
        q(crate::ffi::page_user_agent(&url.to_string()))
    }
    fn page_load_redirect(&self, url: &QString, in_private: bool, tab_id: i32, redirect_here: bool) -> QString {
        q(crate::ffi::page_load_redirect(&url.to_string(), in_private, tab_id as i64, redirect_here))
    }

    fn config_command(mut self: Pin<&mut Self>, message: &QString) -> QString {
        let m: Value = serde_json::from_str(&message.to_string()).unwrap_or(Value::Null);
        // Only that page has this.
        if m["token"].as_str() != Some(crate::state::config_token()) {
            log::warn!("kite:config: a change without its token");
            return q("null");
        }
        let key = m["key"].as_str().unwrap_or("").to_owned();
        let Some(before) = config_entries().into_iter().find(|e| e.key == key) else {
            return js(&json!({"key": key, "error": "There is no such setting."}));
        };
        let a = app();
        if !may_change_setting(&key) {
            return js(&json!({"key": key, "error": SETTINGS_LOCKED}));
        }
        match m["op"].as_str() {
            Some("set") => match kite_core::config::parse_value(before.kind, m["value"].as_str().unwrap_or("")) {
                Ok(value) => {
                    if let Err(e) = a.shared.settings().set(&key, value) {
                        return js(&json!({"key": key, "error": e.to_string()}));
                    }
                }
                Err(error) => return js(&json!({"key": key, "error": error})),
            },
            Some("reset") => {
                if let Err(e) = a.shared.settings().reset(&key) {
                    return js(&json!({"key": key, "error": e.to_string()}));
                }
            }
            _ => return q("null"),
        }
        let value = a.shared.settings().get(&key);
        apply_setting(&key, &value);
        self.as_mut().setting_changed(q(&key), js(&value));
        js(&json!({"key": key, "entry": config_entries().into_iter().find(|e| e.key == key)}))
    }

    fn startup_notice(&self) -> QString {
        q(std::mem::take(&mut *crate::state::STARTUP_NOTICE.lock().unwrap_or_else(|e| e.into_inner())))
    }

    fn push_status(&self) -> QString {
        js(&crate::push::status())
    }
    fn open_push_settings(&self) {
        crate::push::open_settings();
    }

    fn settings_index(&self) -> QString {
        static INDEX: std::sync::OnceLock<String> = std::sync::OnceLock::new();
        QString::from(INDEX.get_or_init(|| serde_json::to_string(&settings_index_entries()).unwrap_or_else(|_| "[]".into())).as_str())
    }
    fn plugins_disabled(&self) -> bool {
        crate::state::NO_PLUGINS.load(std::sync::atomic::Ordering::Relaxed)
    }

    fn inspect_plugin(&self, path: &QString) -> QString {
        let path = kite_core::util::local_path(&path.to_string());
        let inspected = (|| -> anyhow::Result<(kite_core::plugins::Plugin, Vec<u8>)> {
            anyhow::ensure!(std::fs::metadata(&path)?.len() <= kite_core::plugins::MAX_PACKAGE, "the file is too large for a plugin");
            let bytes = std::fs::read(&path)?;
            Ok((kite_core::plugins::inspect(&bytes, &builtin_plugin_ids())?, bytes))
        })();
        let mut pending = PENDING_PLUGIN.lock().unwrap_or_else(|e| e.into_inner());
        *pending = None;
        match inspected {
            Ok((plugin, bytes)) => {
                *pending = Some(bytes);
                let update = installed_plugins().iter().any(|p| p.id == plugin.id);
                js(&json!({"plugin": plugin, "update": update}))
            }
            Err(e) => js(&json!({"error": e.to_string()})),
        }
    }

    fn install_inspected_plugin(&self) -> QString {
        if !app().parental.allows(kite_core::parental::Permission::Plugins) {
            return q(PLUGINS_LOCKED);
        }
        let bytes = PENDING_PLUGIN.lock().unwrap_or_else(|e| e.into_inner()).take();
        let (Some(bytes), Some(dir)) = (bytes, installed_plugins_dir()) else { return q("There is no plugin file to install") };
        match kite_core::plugins::install(&bytes, &builtin_plugin_ids(), &dir) {
            Ok(_) => QString::default(),
            Err(e) => q(e.to_string()),
        }
    }

    fn remove_plugin(&self, id: &QString) -> QString {
        if !app().parental.allows(kite_core::parental::Permission::Plugins) {
            return q(PLUGINS_LOCKED);
        }
        let id = id.to_string();
        let Some(dir) = installed_plugins_dir() else { return q("There is no plugins folder") };
        match kite_core::plugins::remove(&dir, &id) {
            Ok(()) => {
                // What was set for it goes, in this profile. (Its being on doesn't outlive it in
                // the others either: that is for this installation, `Plugin::installation`.)
                let _ = app().shared.settings().remove_prefix(&format!("plugins.{id}."));
                QString::default()
            }
            Err(e) => q(e.to_string()),
        }
    }

    fn google_sign_in_script(&self) -> QString {
        identity_script(&kite_core::util::firefox_user_agent_now(), "SIGN_IN")
    }

    fn hide_window_from_capture(&self) {
        kite_core::kwin::hide_private_window_from_capture();
    }

    fn place_pip_window(&self, title: &QString, min_width: i32, all_desktops: bool) {
        kite_core::kwin::place_pip_window(&title.to_string(), min_width, all_desktops);
    }

    /// The cookies of both engines, by site; each says whose it is (`engine`: "qt" or
    /// "kweb"), as the two keep them apart. And what service workers the sites have in kweb.
    fn cookies_by_site(&self) -> QString {
        let mut cookies: Vec<(kite_core::shared::Cookie, &str)> = crate::cookies::of_webengine("").into_iter().map(|c| (c, "qt")).collect();
        cookies.extend(crate::kwebview::cookies(None).into_iter().map(|c| (c, "kweb")));
        // (As kite_core::shared::cookies_by_site groups them, each with its engine.)
        let mut sites: std::collections::BTreeMap<String, Vec<(kite_core::shared::Cookie, &str)>> = Default::default();
        for (c, engine) in cookies {
            let domain = c.domain.trim_start_matches('.').to_owned();
            let site = crate::ffi::site_of(&domain);
            sites.entry(if site.is_empty() { domain } else { site }).or_default().push((c, engine));
        }
        #[allow(unused_mut)]
        let mut workers: std::collections::BTreeMap<String, Vec<serde_json::Value>> = Default::default();
        for worker in crate::kwebview::service_workers() {
            let site = crate::ffi::site_of(&worker.host);
            let site = if site.is_empty() { worker.host } else { site };
            sites.entry(site.clone()).or_default();
            // (Its number as text: it is more than a script's numbers are exact to.)
            workers.entry(site).or_default().push(json!({"id": worker.id.to_string(), "scope": worker.scope, "size": worker.size}));
        }
        let sites: Vec<(String, Vec<serde_json::Value>)> = sites
            .into_iter()
            .map(|(site, mut list)| {
                list.sort_by(|(a, x), (b, y)| (&a.domain, &a.path, &a.name, x).cmp(&(&b.domain, &b.path, &b.name, y)));
                let list = list
                    .into_iter()
                    .map(|(c, engine)| {
                        let mut v = serde_json::to_value(&c).unwrap_or_default();
                        v["engine"] = json!(engine);
                        v
                    })
                    .collect();
                (site, list)
            })
            .collect();
        let with_workers = |(site, cookies): (String, Vec<serde_json::Value>)| {
            let workers = workers.get(&site).cloned().unwrap_or_default();
            json!({"site": site, "cookies": cookies, "workers": workers})
        };
        js(&json!(sites.into_iter().map(with_workers).collect::<Vec<_>>()))
    }

    fn remove_cookie(&self, cookie: &QString) {
        let parsed: serde_json::Value = serde_json::from_str(&cookie.to_string()).unwrap_or_default();
        if parsed["engine"] == "kweb" {
            crate::kwebview::forget_cookie(
                None,
                parsed["domain"].as_str().unwrap_or(""),
                parsed["path"].as_str().unwrap_or("/"),
                parsed["name"].as_str().unwrap_or(""),
                Some(parsed["partition"].as_str().map(str::to_owned)),
            );
            return;
        }
        if let Ok(cookie) = serde_json::from_value(parsed) {
            crate::cookies::remove_from_webengine("", &cookie);
        }
    }

    fn remove_service_worker(&self, id: &QString) {
        if let Ok(id) = id.to_string().parse() {
            crate::kwebview::forget_service_worker(id);
        }
    }

    fn remove_site_cookies(&self, site: &QString) {
        crate::ffi::delete_cookies_of(&[site.to_string()]);
    }

    fn remove_all_cookies(&self) {
        // (With what else the sites stored, as Firefox clears them. Not the containers'.)
        crate::containers::clear("", true, false);
    }

    fn private_window_colors(&self) -> QString {
        q(kite_core::privatecolors::colors_json())
    }

    fn color_scheme_for_new_windows(&self, purple: bool) {
        let path = if purple {
            match kite_core::privatecolors::scheme_path() {
                Ok(p) => p.to_string_lossy().into_owned(),
                Err(e) => {
                    log::warn!("private window color scheme: {e}");
                    String::new()
                }
            }
        } else {
            String::new()
        };
        crate::ffi::set_color_scheme_for_new_windows(&path);
    }

    fn cert_fingerprint(&self, error: &cxx_qt_lib::QVariant) -> QString {
        q(crate::ffi::cert_fingerprint(error as *const cxx_qt_lib::QVariant as *const std::ffi::c_void))
    }

    fn cert_accepted(&self, host: &QString, fingerprint: &QString) -> bool {
        kite_core::certs::accepted(&app().shared.db(), &host.to_string(), &fingerprint.to_string(), kite_core::util::now_ms() / 1000)
    }

    fn accept_kweb_certificate(&self, host: &QString, fingerprint: &QString) {
        kweb::accept_certificate(&host.to_string(), &fingerprint.to_string());
    }

    fn kweb_certificate_passed_over(&self, host: &QString) -> bool {
        kweb::certificate_passed_over(&host.to_string())
    }

    fn add_cert_exception(&self, host: &QString, fingerprint: &QString, description: &QString) {
        // (Without a fingerprint this would take any certificate: that's asked for
        // by name, below.)
        if fingerprint.to_string().is_empty() {
            return;
        }
        let now = kite_core::util::now_ms() / 1000;
        let _ = kite_core::certs::add(&app().shared.db(), &host.to_string(), &fingerprint.to_string(), &description.to_string(), now);
    }

    fn add_cert_exception_for_site(&self, site: &QString) -> bool {
        let Some(host) = kite_core::certs::host_of_input(&site.to_string()) else { return false };
        let now = kite_core::util::now_ms() / 1000;
        kite_core::certs::add(&app().shared.db(), &host, "", "", now).is_ok()
    }

    fn remove_cert_exception(&self, host: &QString, fingerprint: &QString) {
        let _ = kite_core::certs::remove(&app().shared.db(), &host.to_string(), &fingerprint.to_string());
    }

    fn cert_exceptions(&self) -> QString {
        js(&json!(kite_core::certs::list(&app().shared.db(), kite_core::util::now_ms() / 1000).unwrap_or_default()))
    }

    fn export_settings(&self, path: &QString) -> QString {
        let path = kite_core::util::local_path(&path.to_string());
        let a = app();
        let result = (|| -> anyhow::Result<()> {
            let backup = kite_core::backup::export(&a.shared.settings(), &a.shared.db())?;
            std::fs::write(&path, serde_json::to_string_pretty(&backup)?)?;
            Ok(())
        })();
        q(match result {
            Ok(()) => format!("Settings exported to {}", path.display()),
            Err(e) => format!("Export failed: {e}"),
        })
    }

    fn preview_settings(&self, path: &QString) -> QString {
        let path = kite_core::util::local_path(&path.to_string());
        let result = std::fs::read_to_string(&path).map_err(anyhow::Error::from).and_then(|t| kite_core::backup::parse(&t));
        js(&match result {
            Ok(b) => json!({
                "settings": b.settings.len(), "engines": b.search_engines.len(), "sites": b.site_settings.len(),
                // What it would do that somebody else's file could use against you.
                "cautions": kite_core::backup::cautions(&b),
            }),
            Err(e) => json!({"error": e.to_string()}),
        })
    }

    fn import_settings(mut self: Pin<&mut Self>, path: &QString) -> QString {
        let path = kite_core::util::local_path(&path.to_string());
        let a = app();
        if !a.parental.allows(kite_core::parental::Permission::Settings) {
            return q(SETTINGS_LOCKED);
        }
        let result = (|| -> anyhow::Result<_> {
            let backup = kite_core::backup::parse(&std::fs::read_to_string(&path)?)?;
            // A way back.
            let before = kite_core::backup::save_before_import(&a.shared.profile, &a.shared.settings(), &a.shared.db())?;
            kite_core::backup::apply_to_db(&a.shared.db(), &backup)?;
            // (In a statement of its own: may_change_setting reads the settings too.)
            let changes = kite_core::backup::changes(a.shared.settings().all(), &backup);
            // (What a child's profile may not change stays, whatever way it would come.)
            let (mut changes, refused): (Vec<_>, Vec<_>) = changes.into_iter().partition(|(key, _)| may_change_setting(key));
            // A plugin the file turns on is the one installed here, as the user was told
            // (`backup::cautions`).
            for plugin in installed_plugins() {
                if changes.iter().any(|(key, on)| *on == true && *key == format!("plugins.{}.enabled", plugin.id)) {
                    changes.push((format!("plugins.{}.installation", plugin.id), plugin.installation.into()));
                }
            }
            a.shared.settings().set_all(&changes)?;
            Ok((changes, refused.len(), before))
        })();
        match result {
            Ok((changes, refused, before)) => {
                for (key, value) in &changes {
                    apply_setting(key, value);
                    self.as_mut().setting_changed(q(key), js(value));
                }
                // (The rules for sites, which are no settings of that kind.)
                a.privacy.load_site_rules(&a.shared);
                crate::push::permissions_changed();
                let left_out = match refused {
                    0 => String::new(),
                    1 => " One that this profile may not change (parental controls) was left out.".to_owned(),
                    n => format!(" {n} that this profile may not change (parental controls) were left out."),
                };
                q(format!("Settings imported.{left_out} The ones from before are in {}", before.display()))
            }
            Err(e) => q(format!("Import failed: {e}")),
        }
    }

    fn bookmark_sources(&self) -> QString {
        js(&import_sources())
    }

    /// Into a new folder in the Bookmarks Menu; what's there already stays out, so
    /// that importing again only brings what's new.
    fn import_bookmarks_from(self: Pin<&mut Self>, source: &QString) -> QString {
        let message = import_bookmarks(&serde_json::from_str(&source.to_string()).unwrap_or(Value::Null));
        self.bookmarks_changed();
        q(message)
    }

    fn welcome_command(mut self: Pin<&mut Self>, message: &QString) -> QString {
        let m: Value = serde_json::from_str(&message.to_string()).unwrap_or(Value::Null);
        // Only that page has this.
        if m["token"].as_str() != Some(crate::state::welcome_token()) {
            log::warn!("kite:welcome: a message without its token");
            return q("null");
        }
        match m["op"].as_str() {
            Some("finish") => {
                // (It changes settings, a child's profile may not.)
                if !app().parental.allows(kite_core::parental::Permission::Settings) {
                    return q("null");
                }
                let Some(level) = m["level"].as_str().and_then(kite_core::welcome::Level::parse) else { return q("null") };
                let imported = if m["source"].is_object() {
                    let message = import_bookmarks(&m["source"]);
                    self.as_mut().bookmarks_changed();
                    message
                } else {
                    String::new()
                };
                // The search engine chosen (one this profile has).
                if let Some(engine) = m["engine"].as_str() {
                    let known = search::load_engines(&app().shared.db()).unwrap_or_default().iter().any(|e| e.name == engine);
                    if known && app().shared.settings().get_str("general.searchEngine") != engine {
                        let value = json!(engine);
                        let _ = app().shared.settings().set("general.searchEngine", value.clone());
                        apply_setting("general.searchEngine", &value);
                        self.as_mut().setting_changed(q("general.searchEngine"), js(&value));
                    }
                }
                self.as_mut().apply_welcome(level);
                js(&json!({"imported": imported}))
            }
            // Done showing "All done": on to the start page.
            Some("go") => js(&json!({"go": true})),
            _ => q("null"),
        }
    }

    fn welcome_pending(&self) -> bool {
        !app().private && app().shared.settings().get_str("general.welcome") == "pending"
    }

    fn welcome_abandon(mut self: Pin<&mut Self>) {
        if self.welcome_pending() {
            log::info!("welcome: browsing started first, so the default level it is");
            self.as_mut().apply_welcome(kite_core::welcome::Level::High);
        }
    }

    /// A privacy level's settings, applied as if each were changed in Settings,
    /// and the welcome page marked as done.
    fn apply_welcome(mut self: Pin<&mut Self>, level: kite_core::welcome::Level) {
        let a = app();
        let mut changed = vec![];
        for (key, value) in kite_core::welcome::settings_for(level) {
            if a.shared.settings().get(key) != value {
                let _ = a.shared.settings().set(key, value.clone());
                changed.push((key, value));
            }
        }
        // From High up, the search engines aren't told it's Kite searching.
        if kite_core::welcome::hides_kite_from_search(level) {
            let db = a.shared.db();
            if let Ok(engines) = search::load_engines(&db) {
                let plain: Vec<search::SearchEngine> = engines
                    .iter()
                    .cloned()
                    .map(|mut e| {
                        e.url = search::without_kite_params(&e.url);
                        e
                    })
                    .collect();
                if plain != engines {
                    let _ = search::save_engines(&db, &plain);
                }
            }
        }
        let _ = a.shared.settings().set("general.welcome", json!("done"));
        for (key, value) in changed {
            apply_setting(key, &value);
            self.as_mut().setting_changed(q(key), js(&value));
        }
    }

    fn selection_url(&self, text: &QString) -> QString {
        q(search::selection_url(&text.to_string()).unwrap_or_default())
    }

    fn copy_text(&self, text: &QString) {
        crate::ffi::copy_text(&text.to_string());
    }

    fn post_screen_info(&self, kweb: bool) -> QString {
        q(crate::postscreen::info(kweb).to_string())
    }
    fn error_report(&self, given: &QString) -> QString {
        q(crate::errorreport::text(&serde_json::from_str(&given.to_string()).unwrap_or_default()))
    }
    fn dev_stats(&self, thread: i32) -> QString {
        q(crate::devstats::stats(thread).to_string())
    }
    fn post_screen_game(&self, session: &QString, line: &QString, start: bool) -> QString {
        q(crate::postscreen::game(&session.to_string(), &line.to_string(), start).to_string())
    }
    fn post_screen_game_end(&self, session: &QString) {
        crate::postscreen::end_game(&session.to_string());
    }

    fn copy_image(&self, url: &QString, referrer: &QString, user_agent: &QString) {
        let (url, referrer, mut user_agent) = (url.to_string(), referrer.to_string(), user_agent.to_string());
        // (By default the one kweb sends to the page's site, which is the referrer.)
        if user_agent.is_empty() {
            user_agent = kweb_user_agent_for(Some(&referrer));
        }
        let thread = self.qt_thread();
        std::thread::spawn(move || {
            // (A `data:` picture is in its address; others are fetched.)
            let bytes =
                if url.starts_with("data:") { crate::pagesave::data_url_bytes(&url) } else { crate::pagesave::fetch_bytes(&url, &referrer, &user_agent) };
            let picture = bytes.and_then(|bytes| kweb::pictures::picture(&bytes, i32::MAX as u32));
            let _ = thread.queue(move |o| {
                // (The clipboard is the GUI thread's.)
                let ok = picture.is_some_and(|picture| crate::ffi::copy_image(&picture));
                o.picture_copied(q(&url), ok);
            });
        });
    }

    fn preview_image(&self, key: &QString, url: &QString, referrer: &QString, most: i32) {
        let (key, url, referrer) = (key.to_string(), url.to_string(), referrer.to_string());
        let user_agent = kweb_user_agent_for(Some(&referrer));
        // (A preview: a picture of more than this is not shown.)
        const LIMIT: usize = 20 * 1024 * 1024;
        let thread = self.qt_thread();
        std::thread::spawn(move || {
            let picture = if url.starts_with("data:") {
                // (A picture in its address: the type it names.)
                let mime = url[5..].split([';', ',']).next().unwrap_or("").to_ascii_lowercase();
                crate::pagesave::data_url_bytes(&url).filter(|bytes| bytes.len() <= LIMIT).and_then(|bytes| {
                    let mime = if mime.starts_with("image/") { mime } else { crate::pagesave::sniff_picture(&bytes)?.to_string() };
                    Some((bytes, mime))
                })
            } else {
                crate::pagesave::fetch_picture(&url, &referrer, &user_agent, LIMIT)
            };
            let preview = picture.and_then(|(bytes, mime)| {
                let drawn = kweb::pictures::picture(&bytes, most.max(1) as u32)?;
                let (width, height) = drawn.natural;
                Some((crate::ffi::png_address(&drawn, most.max(1))?, mime, bytes.len() as i32, width as i32, height as i32))
            });
            let (data_url, mime, size, width, height) = preview.unwrap_or_default();
            let _ = thread.queue(move |o| o.image_previewed(q(&key), q(&data_url), q(&mime), size, width, height));
        });
    }

    fn draw_font_sample(&self, key: &QString, font: &QString, sample: &QString) {
        let (key, font, sample) = (key.to_string(), font.to_string(), sample.to_string());
        let thread = self.qt_thread();
        std::thread::spawn(move || {
            let drawn = || {
                let sample: kweb::pictures::Sample = serde_json::from_str(&sample).inspect_err(|e| log::error!("font sample: {e}")).ok()?;
                let drawn = kweb::pictures::font_sample(&crate::pagesave::data_url_bytes(&font)?, &sample)?;
                Some((crate::ffi::png_address(&drawn, i32::MAX)?, drawn.width as i32, drawn.height as i32))
            };
            let (data_url, width, height) = drawn().unwrap_or_default();
            let _ = thread.queue(move |o| o.font_sample_drawn(q(&key), q(&data_url), width, height));
        });
    }

    fn engine_info(&self) -> QString {
        q(crate::ffi::engine_info())
    }

    fn license_text(&self) -> QString {
        q(include_str!("../../../LICENSE"))
    }

    fn widevine_state(&self) -> QString {
        js(&crate::widevine::state())
    }

    fn widevine_license(&self) -> QString {
        q(kite_core::widevine::LICENSE)
    }

    fn download_widevine(self: Pin<&mut Self>) {
        // (As for the settings: not in a child's profile whose settings are locked.)
        if !app().parental.allows(kite_core::parental::Permission::Settings) {
            return;
        }
        let thread = self.qt_thread();
        crate::widevine::download(move || {
            let _ = thread.queue(|o| o.widevine_changed());
        });
    }

    fn stop_widevine_download(&self) {
        crate::widevine::stop();
    }

    fn remove_widevine(self: Pin<&mut Self>) -> QString {
        if !app().parental.allows(kite_core::parental::Permission::Settings) {
            return q(SETTINGS_LOCKED);
        }
        let error = crate::widevine::remove();
        self.widevine_changed();
        q(error)
    }

    fn speech_state(&self) -> QString {
        js(&crate::dictation::state())
    }

    fn allow_speech_models(self: Pin<&mut Self>, id: &QString, models: &QString) {
        let Ok(id) = id.to_string().parse() else { return };
        // (As for the settings: not in a child's profile whose settings are locked.)
        if !app().parental.allows(kite_core::parental::Permission::Settings) {
            return crate::dictation::refuse(id);
        }
        let models: Vec<String> = models.to_string().split_whitespace().map(str::to_owned).collect();
        let thread = self.qt_thread();
        crate::dictation::allow(id, &models, move || {
            let _ = thread.queue(|o| o.speech_changed());
        });
    }

    fn refuse_speech_models(&self, id: &QString) {
        if let Ok(id) = id.to_string().parse() {
            crate::dictation::refuse(id);
        }
    }

    fn forget_speech_models(&self, id: &QString) {
        if let Ok(id) = id.to_string().parse() {
            crate::dictation::forget(id);
        }
    }

    fn download_speech_model(self: Pin<&mut Self>, model: &QString) {
        if !app().parental.allows(kite_core::parental::Permission::Settings) {
            return;
        }
        let thread = self.qt_thread();
        crate::dictation::download(&model.to_string(), move || {
            let _ = thread.queue(|o| o.speech_changed());
        });
    }

    fn stop_speech_download(&self, model: &QString) {
        crate::dictation::stop(&model.to_string());
    }

    fn remove_speech_model(self: Pin<&mut Self>, model: &QString) -> QString {
        if !app().parental.allows(kite_core::parental::Permission::Settings) {
            return q(SETTINGS_LOCKED);
        }
        let error = crate::dictation::remove(&model.to_string());
        self.speech_changed();
        q(error)
    }

    fn system_wheel_pixels(&self) -> i32 {
        crate::ffi::system_wheel_pixels()
    }

    fn content_blocker(&self, in_private: bool) -> QString {
        q(app().runtime().content_blocker_for(in_private).unwrap_or_default())
    }

    fn adblock_allowed(&self, host: &QString) -> bool {
        app().adblock.host_allowlisted(&host.to_string())
    }
    fn adblock_page_plan(&self, url: &QString, in_private: bool) -> QString {
        // Cosmetic filters and scriptlets are the extension's job too.
        if app().runtime().content_blocker_for(in_private).is_some() {
            return QString::default();
        }
        match app().adblock.page_plan(&url.to_string()) {
            Some(plan) => js(&json!(plan)),
            None => QString::default(),
        }
    }
    fn adblock_generic(&self, found: &QString) -> QString {
        let Ok(found) = serde_json::from_str::<Value>(&found.to_string()) else { return q("[]") };
        let list =
            |key: &str| -> Vec<String> { found[key].as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect()).unwrap_or_default() };
        js(&json!(app().adblock.generic_selectors(&list("c"), &list("i"), &list("x"))))
    }
    fn element_picker_script(&self) -> QString {
        q(include_str!("js/element_picker.js"))
    }
    fn kweb_dev_tools_script(&self) -> QString {
        q(include_str!("js/kweb_devtools.js"))
    }
    fn kweb_scroll_script(&self) -> QString {
        q(include_str!("js/kweb_scroll.js"))
    }
    fn kweb_keep_script(&self) -> QString {
        q(include_str!("js/kweb_keep.js"))
    }
    fn trim_memory(&self) {
        // (glibc only: its malloc_trim goes through every arena and gives back the
        // pages that are free in each. One at a time: a second ask while one runs is
        // dropped.)
        extern "C" {
            fn kite_cpp_release_qml();
        }
        // (Test hook, KITE_TEST_NO_TRIM: nothing is given back, to measure against.)
        if std::env::var_os("KITE_TEST_NO_TRIM").is_some() {
            return;
        }
        // (First what the QML engine holds of panels that are gone: this is the GUI thread.)
        // SAFETY: a function of Kite's C++ (`cpp/`), with the C signature declared above.
        unsafe { kite_cpp_release_qml() };
        kweb::page_process::give_back_memory();
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        {
            use std::sync::atomic::{AtomicBool, Ordering};
            static RUNNING: AtomicBool = AtomicBool::new(false);
            if RUNNING.swap(true, Ordering::SeqCst) {
                return;
            }
            let _ = std::thread::Builder::new().name("kite-trim".into()).spawn(|| {
                // SAFETY: only hands free memory back to the system.
                unsafe { libc::malloc_trim(0) };
                // (Test hook, KITE_TEST_MALLOC_INFO=<file>: glibc's own account of every
                // arena after that, what it holds of the system and what of it is free.)
                if let Some(path) = std::env::var_os("KITE_TEST_MALLOC_INFO") {
                    use std::os::unix::ffi::OsStrExt;
                    extern "C" {
                        fn malloc_info(options: libc::c_int, stream: *mut libc::FILE) -> libc::c_int;
                    }
                    if let Ok(path) = std::ffi::CString::new(path.as_bytes()) {
                        // SAFETY: two NUL-terminated strings that live through the call.
                        let file = unsafe { libc::fopen(path.as_ptr(), c"w".as_ptr()) };
                        if !file.is_null() {
                            // SAFETY: the stream just opened, closed once after glibc wrote to it.
                            unsafe {
                                malloc_info(0, file);
                                libc::fclose(file);
                            }
                        }
                    }
                }
                RUNNING.store(false, Ordering::SeqCst);
            });
        }
    }
    fn adblock_content_script(&self) -> QString {
        q(include_str!("js/adblock_content.js"))
    }

    // ---- misc -----------------------------------------------------------------
    fn temp_file(&self, name: &QString) -> QString {
        match kite_core::util::private_temp_dir() {
            Ok(dir) => q(dir.join(name.to_string().replace('/', "_")).to_string_lossy()),
            Err(_) => q(""),
        }
    }
    fn take_file_as_data_url(&self, path: &QString) -> QString {
        use base64::Engine;
        let p = path.to_string();
        let p = p.strip_prefix("file://").unwrap_or(&p).to_owned();
        let mime = mime_guess::from_path(&p).first_or_octet_stream().essence_str().to_owned();
        match std::fs::read(&p) {
            Ok(b) => {
                let _ = std::fs::remove_file(&p);
                q(format!("data:{mime};base64,{}", base64::engine::general_purpose::STANDARD.encode(b)))
            }
            Err(_) => q(""),
        }
    }
    fn display_url(&self, url: &QString) -> QString {
        q(kite_core::util::display_url(&url.to_string()))
    }
    fn shown_url(&self, url: &QString) -> QString {
        q(kite_core::shown::shown_url(&url.to_string()))
    }
    fn is_recordable(&self, url: &QString) -> bool {
        kite_core::history::is_recordable(&url.to_string())
    }
    fn host_of(&self, url: &QString) -> QString {
        q(kite_core::util::host_of(&url.to_string()))
    }

    // ---- privacy ------------------------------------------------------------
    fn clear_container_data(&self, id: &QString) {
        crate::containers::clear(&id.to_string(), true, true);
    }
    fn container_removed(&self, id: &QString) {
        crate::containers::removed(&id.to_string());
    }
    /// {history, cookies, cache, downloads, closedTabs: whether to clear them; since: from
    /// when on, in ms (cookies, site data and cache know no time, and go whole); atEnd: Kite
    /// is closing}
    fn clear_private_data(self: Pin<&mut Self>, json: &QString) {
        let v = parse(json);
        let a = app();
        let from = v["since"].as_f64().unwrap_or(0.0) as i64;
        // (A child's profile that may not clear its history keeps what tells where it went.)
        let keep_traces = !a.parental.allows(kite_core::parental::Permission::ClearHistory);
        if v["history"] == true {
            forget_history(&since(from));
        }
        let (cookies, cache) = (v["cookies"] == true, v["cache"] == true);
        crate::containers::clear_all(cookies, cookies, cache);
        if v["atEnd"] == true && cookies && cache {
            crate::containers::clear_at_end();
        }
        if v["downloads"] == true && !keep_traces {
            a.shared.downloads().clear_finished(from);
        }
        if v["closedTabs"] == true && !keep_traces {
            a.shared.session().clear_closed(from);
        }
        self.downloads_changed();
    }
}

/// The ids of the containers in Settings ("privacy.containerList").
pub(crate) fn container_ids() -> Vec<String> {
    app()
        .shared
        .settings()
        .get("privacy.containerList")
        .as_array()
        .map(|list| list.iter().filter_map(|c| c["id"].as_str().map(str::to_owned)).collect())
        .unwrap_or_default()
}

fn ureq_get(url: &str) -> String {
    let agent: ureq::Agent = kite_core::net::config().timeout_global(Some(std::time::Duration::from_secs(4))).build().into();
    agent
        .get(url)
        .header("User-Agent", kite_core::webext::amo::USER_AGENT.as_str())
        .call()
        .ok()
        .and_then(|mut r| r.body_mut().read_to_string().ok())
        .unwrap_or_default()
}

/// Minimal Netscape bookmark-file parser.
pub fn parse_netscape(html: &str) -> Vec<Node> {
    let re = regex::Regex::new(r#"(?is)<DT>\s*<H3[^>]*>(.*?)</H3>|<DT>\s*<A\s+([^>]*)>(.*?)</A>|<DL>|</DL>|<HR>"#).unwrap();
    let attr = regex::Regex::new(r#"(?i)(HREF|SHORTCUTURL)\s*=\s*"([^"]*)""#).unwrap();
    let unesc = |s: &str| s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&amp;", "&");
    let mut stack: Vec<Node> = vec![Node::folder("root")];
    let mut pending: Option<Node> = None;
    let mut depth = 0;
    for c in re.captures_iter(html) {
        let m = c.get(0).unwrap().as_str();
        if let Some(t) = c.get(1) {
            pending = Some(Node::folder(&unesc(t.as_str().trim())));
        } else if let Some(a) = c.get(2) {
            let mut url = String::new();
            let mut kw = String::new();
            for x in attr.captures_iter(a.as_str()) {
                match x[1].to_ascii_uppercase().as_str() {
                    "HREF" => url = unesc(&x[2]),
                    _ => kw = unesc(&x[2]),
                }
            }
            if !url.is_empty() && !url.starts_with("place:") {
                let mut n = Node::url(&unesc(c.get(3).map(|t| t.as_str().trim()).unwrap_or("")), &url);
                n.keyword = kw;
                stack.last_mut().unwrap().children.push(n);
            }
        } else if m.eq_ignore_ascii_case("<DL>") {
            depth += 1;
            if depth > 1 {
                stack.push(pending.take().unwrap_or_else(|| Node::folder("Folder")));
            }
        } else if m.eq_ignore_ascii_case("</DL>") {
            if depth > 1 {
                if let Some(done) = stack.pop() {
                    stack.last_mut().unwrap().children.push(done);
                }
            }
            depth -= 1;
        } else if m.eq_ignore_ascii_case("<HR>") {
            stack.last_mut().unwrap().children.push(Node::separator());
        }
    }
    while stack.len() > 1 {
        let done = stack.pop().unwrap();
        stack.last_mut().unwrap().children.push(done);
    }
    stack.pop().map(|r| r.children).unwrap_or_default()
}

/// Every setting for kite:config: those with defaults, those stored, and what plugins
/// declare.
pub(crate) fn config_entries() -> Vec<kite_core::config::Entry> {
    let mut defaults = kite_core::settings::defaults();
    for p in all_plugins() {
        defaults.insert(format!("plugins.{}.enabled", p.id), Value::Bool(p.default_enabled));
        for (key, value) in p.settings {
            defaults.insert(format!("plugins.{}.{key}", p.id), value);
        }
    }
    let settings = app().shared.settings();
    let stored: serde_json::Map<String, Value> = settings.all().iter().filter(|(_, v)| !v.is_null()).map(|(k, v)| (k.clone(), v.clone())).collect();
    kite_core::config::entries(&stored, &defaults)
}

/// A plugin file being asked about, kept as it was read: what's installed is what
/// the user was shown, even if the file has changed since.
static PENDING_PLUGIN: std::sync::Mutex<Option<Vec<u8>>> = std::sync::Mutex::new(None);

/// Where plugins installed from a file are, for all profiles.
fn installed_plugins_dir() -> Option<std::path::PathBuf> {
    kite_core::paths::base_dir().ok().map(|d| d.join("plugins"))
}

fn builtin_plugin_ids() -> Vec<String> {
    builtin_plugins().into_iter().map(|p| p.id).collect()
}

/// The plugins installed from a file. Their manifests name "plugins/<id>/…", so
/// addresses of their files start from the folder above that.
fn installed_plugins() -> Vec<kite_core::plugins::Plugin> {
    let Some(dir) = installed_plugins_dir() else { return vec![] };
    let (mut list, broken) = kite_core::plugins::list_installed(&dir, &builtin_plugin_ids());
    for b in broken {
        log::warn!("plugin not loaded: {b}");
    }
    let base = dir.parent().and_then(|d| url::Url::from_directory_path(d).ok()).map(String::from).unwrap_or_default();
    for p in &mut list {
        p.base_url = base.clone();
    }
    list
}

fn all_plugins() -> Vec<kite_core::plugins::Plugin> {
    let mut all = builtin_plugins();
    all.extend(installed_plugins());
    all
}

/// The plugins' settings pages, by plugin name, for the Settings window's search (a test
/// below checks that every built-in plugin with one is here).
const PLUGIN_SETTINGS_PAGES: &[(&str, &str, &str)] = &[
    ("gestures", "Mouse Gestures", include_str!("../plugins/gestures/GesturesSettings.qml")),
    ("vim-keys", "Vim Keys", include_str!("../plugins/vim-keys/VimKeysSettings.qml")),
    ("pip", "Picture-in-Picture", include_str!("../plugins/pip/PipSettings.qml")),
    ("plasma-integration", "Plasma Integration", include_str!("../plugins/plasma-integration/PlasmaSettings.qml")),
    ("reader-view", "Reader View", include_str!("../plugins/reader-view/ReaderViewSettings.qml")),
    ("youtube-download", "Video Download", include_str!("../plugins/youtube-download/YouTubeDownloadSettings.qml")),
    ("translate", "Translate", include_str!("../plugins/translate/TranslateSettings.qml")),
];

/// What the Settings window's pages say (kite_core::settings_index), from their QML as
/// Kite has it.
fn settings_index_entries() -> Vec<kite_core::settings_index::Entry> {
    let plugins: Vec<(&str, &str)> = PLUGIN_SETTINGS_PAGES.iter().map(|(_, name, qml)| (*name, *qml)).collect();
    kite_core::settings_index::build(include_str!("../qml/PreferencesWindow.qml"), &[], &[("parental", include_str!("../qml/ParentalPage.qml"))], &plugins)
}

/// Each plugin of crates/kite/plugins/. They are checked by a test below, so a
/// mistake can't get this far.
fn builtin_plugins() -> Vec<kite_core::plugins::Plugin> {
    let mut plugins = kite_core::plugins::parse_all(&[
        include_str!("../plugins/gestures/plugin.json"),
        include_str!("../plugins/vim-keys/plugin.json"),
        include_str!("../plugins/pip/plugin.json"),
        include_str!("../plugins/plasma-integration/plugin.json"),
        include_str!("../plugins/reader-view/plugin.json"),
        include_str!("../plugins/youtube-download/plugin.json"),
        include_str!("../plugins/translate/plugin.json"),
        include_str!("../plugins/site-code/plugin.json"),
    ])
    .expect("plugin.json");
    for p in &mut plugins {
        p.base_url = "qrc:/qt/qml/org/kde/kite/".into();
    }
    plugins
}

static PLASMA_DEVICES: std::sync::Mutex<Vec<kite_core::plasma::kdeconnect::Device>> = std::sync::Mutex::new(Vec::new());

/// The files of plugins' page scripts (see the same test).
const PLUGIN_FILES: &[(&str, &str)] = &[
    ("plugins/vim-keys/keys.js", include_str!("../plugins/vim-keys/keys.js")),
    ("plugins/vim-keys/page.js", include_str!("../plugins/vim-keys/page.js")),
    ("plugins/pip/page.js", include_str!("../plugins/pip/page.js")),
    ("plugins/pip/kweb.js", include_str!("../plugins/pip/kweb.js")),
    ("plugins/plasma-integration/page-world.js", include_str!("../plugins/plasma-integration/page-world.js")),
    ("plugins/plasma-integration/page-share-world.js", include_str!("../plugins/plasma-integration/page-share-world.js")),
    ("plugins/plasma-integration/page-share.js", include_str!("../plugins/plasma-integration/page-share.js")),
    ("plugins/plasma-integration/page.js", include_str!("../plugins/plasma-integration/page.js")),
    // (Run in pages by its window item, when needed.)
    ("plugins/reader-view/readability/Readability.js", include_str!("../plugins/reader-view/readability/Readability.js")),
    ("plugins/reader-view/readability/Readability-readerable.js", include_str!("../plugins/reader-view/readability/Readability-readerable.js")),
    ("plugins/reader-view/extract.js", include_str!("../plugins/reader-view/extract.js")),
];

fn named_sessions() -> kite_core::session::NamedSessions {
    kite_core::session::NamedSessions::load(app().shared.profile.path("sessions.json"))
}

/// What a plugin's page scripts start their messages to the window with: a secret of
/// the plugin's own, by which the message is known to be that plugin's. A plugin's
/// script can read what it is given (the function that sends holds it), so given the
/// secret Kite's own page scripts share, it could have spoken as any of them, or as
/// another plugin.
static PLUGIN_SECRETS: std::sync::Mutex<Vec<(String, String)>> = std::sync::Mutex::new(Vec::new());
const PLUGIN_SECRET_START: &str = "kiteplugin";
/// (The start, 48 letters and digits, a colon.)
const PLUGIN_SECRET_LENGTH: usize = PLUGIN_SECRET_START.len() + 48 + 1;

fn plugin_secret(id: &str) -> String {
    let mut secrets = PLUGIN_SECRETS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, secret)) = secrets.iter().find(|(plugin, _)| plugin == id) {
        return secret.clone();
    }
    let mut bytes = [0u8; 24];
    getrandom::getrandom(&mut bytes).expect("random bytes for a plugin's secret");
    let secret = format!("{PLUGIN_SECRET_START}{}:", bytes.iter().map(|b| format!("{b:02x}")).collect::<String>());
    secrets.push((id.to_owned(), secret.clone()));
    secret
}

/// The plugin whose secret a console message starts with, if it does with one.
fn plugin_of_secret(message: &str) -> Option<String> {
    let start = message.get(..PLUGIN_SECRET_LENGTH).filter(|s| s.starts_with(PLUGIN_SECRET_START))?;
    PLUGIN_SECRETS.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|(_, secret)| secret == start).map(|(plugin, _)| plugin.clone())
}

pub(crate) static FRAME_SECRET: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
    // (Random letters and digits: the script holds it in a string.)
    let mut bytes = [0u8; 24];
    // (No secret, no Kite: with the zeros left there, any page could speak as Kite's own scripts.)
    getrandom::getrandom(&mut bytes).expect("random bytes for the frame secret");
    format!("kiteframe{}:", bytes.iter().map(|b| format!("{b:02x}")).collect::<String>())
});

// Answers from the print dialog and lp (cpp/print.cpp), on the GUI thread.
static PRINT_THREAD: std::sync::Mutex<Option<cxx_qt::CxxQtThread<qobject::Browser>>> = std::sync::Mutex::new(None);

#[no_mangle]
pub unsafe extern "C" fn kite_print_chosen(json: *const std::os::raw::c_char) {
    crate::ffi::guard("kite_print_chosen", || {
        // SAFETY: `json` is a NUL-terminated string C++ keeps for the call; it is copied.
        unsafe {
            let json = crate::ffi::owned_text(json);
            if let Some(t) = PRINT_THREAD.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
                let _ = t.queue(move |o| o.print_chosen(q(json)));
            }
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn kite_print_done(ok: i32, message: *const std::os::raw::c_char) {
    crate::ffi::guard("kite_print_done", || {
        // SAFETY: `message` is a NUL-terminated string C++ keeps for the call; it is copied.
        unsafe {
            let message = crate::ffi::owned_text(message);
            if let Some(t) = PRINT_THREAD.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
                let _ = t.queue(move |o| o.print_done(ok != 0, q(message)));
            }
        }
    })
}

/// The user agent kweb sends to `url`'s site (see `kwebview::kweb_user_agent`); without
/// kweb, the Firefox identity.
fn kweb_user_agent_for(url: Option<&str>) -> String {
    {
        crate::kwebview::kweb_user_agent(url)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_settings_search_knows_the_pages() {
        let index = super::settings_index_entries();
        if std::env::var_os("KITE_DUMP_SETTINGS_INDEX").is_some() {
            println!("{}", serde_json::to_string(&index).unwrap());
        }
        let on = |page: &str, text: &str| index.iter().any(|e| e.page == page && e.text == text);
        assert!(on("engine", "Decode video with the graphics card"), "a check box");
        assert!(!index.iter().any(|e| e.text == "In kweb, identify as Firefox"), "the user agent list took its place");
        assert!(on("general", "General") || index.iter().any(|e| e.page == "general"), "the general page");
        for page in [
            "general",
            "appearance",
            "tabs",
            "browsing",
            "engine",
            "search",
            "privacy",
            "passwords",
            "adblock",
            "downloads",
            "sites",
            "extensions",
            "shortcuts",
            "parental",
        ] {
            assert!(index.iter().any(|e| e.page == page), "nothing found on {page}");
        }
        // Every built-in plugin with a settings page is in the search.
        for p in super::builtin_plugins() {
            if p.settings_page.is_some() {
                assert!(super::PLUGIN_SETTINGS_PAGES.iter().any(|(id, name, _)| *id == p.id && *name == p.name), "{} is not in PLUGIN_SETTINGS_PAGES", p.id);
            }
        }
        assert!(index.iter().any(|e| e.page == "extensions" && e.anchor == "Vim Keys"), "a plugin's settings");
    }

    #[test]
    fn a_plugin_is_known_by_its_own_secret() {
        use super::{plugin_of_secret, plugin_secret, FRAME_SECRET, PLUGIN_SECRET_LENGTH, PLUGIN_SECRET_START};
        let (a, b) = (plugin_secret("a-plugin"), plugin_secret("b-plugin"));
        assert_ne!(a, b);
        assert_eq!(a, plugin_secret("a-plugin"), "the same while Kite runs");
        assert_eq!(a.len(), PLUGIN_SECRET_LENGTH);
        assert_eq!(plugin_of_secret(&format!("{a}{{\"m\":1}}")).as_deref(), Some("a-plugin"));
        assert_eq!(plugin_of_secret(&format!("{b}{{\"plugin\":\"a-plugin\",\"m\":1}}")).as_deref(), Some("b-plugin"), "whatever it says it is");
        // Not Kite's own scripts' secret, nor a made-up one, nor a short one.
        for other in [FRAME_SECRET.clone() + "plugin:{}", format!("{PLUGIN_SECRET_START}{}:{{}}", "0".repeat(48)), "kiteplugin".into(), String::new()] {
            assert_eq!(plugin_of_secret(&other), None, "{other}");
        }
        assert!(!a.starts_with(FRAME_SECRET.as_str()) && !FRAME_SECRET.starts_with(PLUGIN_SECRET_START));
    }

    #[test]
    fn plugins_are_valid_and_complete() {
        let plugins = super::builtin_plugins();
        assert!(!plugins.is_empty());
        let here = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        for p in &plugins {
            for f in p.files() {
                assert!(here.join(f).is_file(), "{}: {f}", p.id);
            }
        }
        // Every page script's file can be had.
        for p in &plugins {
            for f in p.page_scripts.iter().flat_map(|s| s.files.iter()) {
                assert!(super::PLUGIN_FILES.iter().any(|(path, _)| path == f), "{}: {f} isn't in PLUGIN_FILES", p.id);
            }
        }
        // Reader view's defaults are the same in its manifest and where Kite reads them.
        let reader = plugins.iter().find(|p| p.id == "reader-view").unwrap();
        // (Nothing stored: loading a file that isn't there doesn't make it.)
        let none = std::env::temp_dir().join(format!("kite-test-{}-none/settings.json", std::process::id()));
        let prefs = kite_core::reader::Prefs::from_settings(&kite_core::settings::Settings::load(none));
        assert_eq!(reader.settings["fontSize"], prefs.font_size);
        assert_eq!(reader.settings["width"], prefs.width);
        assert_eq!(reader.settings["font"], prefs.font);
        assert_eq!(reader.settings["theme"], prefs.theme);
        // Every folder is on the list.
        let folders = std::fs::read_dir(here.join("plugins")).unwrap().count();
        assert_eq!(folders, plugins.len());
    }

    #[test]
    fn netscape() {
        let html = r#"<!DOCTYPE NETSCAPE-Bookmark-file-1><DL><p>
            <DT><H3>Toolbar</H3><DL><p><DT><A HREF="https://kde.org/" SHORTCUTURL="kde">KDE &amp; co</A></DL><p>
            <HR><DT><A HREF="https://rust-lang.org/">Rust</A></DL>"#;
        let nodes = super::parse_netscape(html);
        assert_eq!(nodes.len(), 3);
        assert_eq!(nodes[0].name, "Toolbar");
        assert_eq!(nodes[0].children[0].name, "KDE & co");
        assert_eq!(nodes[0].children[0].keyword, "kde");
        assert_eq!(nodes[2].url, "https://rust-lang.org/");
    }
}
