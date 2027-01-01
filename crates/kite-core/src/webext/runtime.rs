//! WebExtension API backend.
//!
//! The runtime is a synchronous state machine: the GUI layer feeds it API
//! calls from extension contexts ([`Runtime::call`]), replies to UI requests
//! ([`Runtime::ui_reply`]) and browser events ([`Runtime::browser_event`]),
//! and executes the returned [`Effect`]s (reply to a page, deliver events,
//! ask the UI to open a tab, refresh toolbar buttons, ...).
//!
//! Identity: every extension gets a random per-session token which is only
//! embedded in scripts running with that extension's privileges (its pages and
//! its content-script world). Calls carry the token, so a web page or another
//! extension cannot impersonate it.
//!
//! The token says which extension, not which part of it: content scripts hold
//! it too, inside the processes of the web pages they run in. What a caller
//! is comes from where the call arrived ([`Origin::document`]), and a content
//! script may call only what [`content_may_call`] lists, so a web page's
//! process that got hold of a token has a content script's reach, not the
//! extension's.

use super::blocking::BlockingHub;
use super::dnr::{self, RuleSet};
use super::identities;
use super::matchpattern::{MatchPattern, MatchSet};
use super::native::NativeOp;
use super::registry::{Extension, Registry};
use super::storage::Storage;
use crate::shared::Shared;
use crate::util::now_ms;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

/// Where a call came from (filled in by the GUI layer, not by page JS).
#[derive(Debug, Clone, Default)]
pub struct Origin {
    /// Identifies the WebEngineView ("tab:12", "bg:<ext>", "popup:<window>:<ext>", ...).
    pub view: String,
    /// Tab id if the view is a browser tab, else -1.
    pub tab_id: i64,
    pub window_id: i64,
    /// The document the call came through, as the engine has it: the page the
    /// view shows, or the origin a request was made from. Only one of the
    /// extension's own (`moz-extension://<its uuid>/…`) is one of its pages;
    /// from anything else, or with none, the caller is a content script,
    /// whatever it says of itself.
    pub document: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    /// Resolve/reject a pending API call in a page.
    Reply { view: String, ctx: String, call_id: i64, result: Result<Value, String> },
    /// Deliver an event/message payload to contexts living in `view`.
    Deliver { view: String, ctxs: Vec<String>, payload: Value },
    /// Ask the GUI to perform `method`; it must answer via `Runtime::ui_reply`.
    Ui { view: String, ctx: String, call_id: i64, ext: String, method: String, args: Value },
    /// Start, write to or end a native messaging host. It answers through
    /// `Runtime::native_message` and `Runtime::native_closed`.
    Native(super::native::NativeOp),
    /// Some UI-visible state changed: "actions", "menus", "scripts",
    /// "extensions", "commands", "background", "bookmarks", "history".
    Changed(String),
}

/// A document of a tab (`Runtime::frames_in`).
#[derive(Debug)]
struct Frame {
    id: i64,
    /// The number it has where there is no better one, by its place in the list. It holds on
    /// once the frame has a better one, which the extension's first script there brings.
    place: i64,
    parent: i64,
    url: String,
    /// The address its permissions go by.
    whose: String,
}

impl Frame {
    fn is(&self, id: i64) -> bool {
        self.id == id || self.place == id
    }
}

#[derive(Debug, Clone)]
struct Context {
    ext: String,
    /// "background" | "popup" | "options" | "sidebar" | "tab" | "content"
    kind: String,
    view: String,
    tab_id: i64,
    window_id: i64,
    frame_id: i64,
    url: String,
    registered: std::time::Instant,
    /// A content script of a page its tab has since left for another site's, without the
    /// page having said so (`tabUpdated`).
    left: bool,
    /// Events of `LISTENED_EVENTS` this context has listeners for, and `COMMITTED`.
    listens: std::collections::HashSet<String>,
}

/// Events only delivered to contexts that listen for them: their payloads
/// can be large (storage changes carry old and new values, megabytes for
/// uBlock Origin's caches), and every delivery has to cross into the view.
const LISTENED_EVENTS: [&str; 5] =
    ["storage.onChanged", "storage.local.onChanged", "storage.sync.onChanged", "storage.session.onChanged", "storage.managed.onChanged"];

/// A page is there. Contexts say that they listen for it, too, and a page that comes waits for
/// those that do (`hears_of_pages`); it goes to all, as one may have a listener already and its
/// word of that be still on its way.
const COMMITTED: &str = "webNavigation.onCommitted";

/// How long an extension's page may take to have heard of a page before no other waits for it,
/// until it has.
const HEARD_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(1);

/// A page that has come and lets its own scripts wait until the extensions' pages have heard of it.
struct Held {
    tab: i64,
    /// It, as the engine names it.
    document: Value,
    /// Who has not heard yet.
    by: std::collections::HashSet<String>,
    /// The scripts an extension had registered (their names) when it began to hear of the page.
    /// One of these that the page began without is for it still; one that the extension
    /// registers on hearing of it is for later pages, as in Firefox.
    had: HashMap<String, Vec<String>>,
    since: std::time::Instant,
}

struct PendingMsg {
    reply_view: String,
    reply_ctx: String,
    call_id: i64,
    remaining: usize,
    targets: Vec<String>,
}

struct Port {
    opener: String,
    others: Vec<String>,
    /// The other end is a native messaging host (`others` is empty).
    native: bool,
}

#[derive(Debug, Clone, Default)]
pub struct ActionState {
    pub title: Option<String>,
    pub popup: Option<String>,
    pub badge_text: Option<String>,
    pub badge_bg: Option<String>,
    pub badge_fg: Option<String>,
    pub icon: Option<String>,
    pub enabled: Option<bool>,
    /// pageAction visibility
    pub shown: Option<bool>,
}

impl ActionState {
    fn merged(&self, over: Option<&ActionState>) -> ActionState {
        let Some(o) = over else { return self.clone() };
        ActionState {
            title: o.title.clone().or_else(|| self.title.clone()),
            popup: o.popup.clone().or_else(|| self.popup.clone()),
            badge_text: o.badge_text.clone().or_else(|| self.badge_text.clone()),
            badge_bg: o.badge_bg.clone().or_else(|| self.badge_bg.clone()),
            badge_fg: o.badge_fg.clone().or_else(|| self.badge_fg.clone()),
            icon: o.icon.clone().or_else(|| self.icon.clone()),
            enabled: o.enabled.or(self.enabled),
            shown: o.shown.or(self.shown),
        }
    }
}

#[derive(Default)]
struct Actions {
    global: ActionState,
    per_tab: HashMap<i64, ActionState>,
    /// What was set for the page a tab is leaving: until the next one is there, which it may
    /// never be (a link to a download).
    leaving: HashMap<i64, ActionState>,
}

impl Actions {
    /// As the tab has it.
    fn of_tab(&self, tab: i64) -> ActionState {
        let left = self.leaving.get(&tab).cloned().unwrap_or_default();
        left.merged(self.per_tab.get(&tab))
    }
}

#[derive(Debug, Clone)]
struct MenuItem {
    ext: String,
    id: String,
    parent: Option<String>,
    title: String,
    kind: String,
    contexts: Vec<String>,
    checked: bool,
    enabled: bool,
    visible: bool,
    document_patterns: Option<MatchSet>,
    target_patterns: Option<MatchSet>,
    icon: Option<String>,
}

#[derive(Debug, Clone)]
struct Alarm {
    scheduled: f64,
    period: Option<f64>,
}

#[derive(Debug, Clone)]
struct WebRequestListener {
    event: String,
    urls: MatchSet,
    types: Vec<String>,
    tab_id: Option<i64>,
    /// Registered with "blocking": answered over the [`BlockingHub`]
    /// instead of being delivered as an event.
    blocking: bool,
}

pub struct Runtime {
    pub registry: Registry,
    pub storage: Storage,
    pub shared: Shared,
    tokens: HashMap<String, String>,
    ext_tokens: HashMap<String, String>,
    worlds: HashMap<String, u32>,
    next_world: u32,
    ctxs: HashMap<String, Context>,
    /// `_.listen` calls that came before the context registered.
    early_listens: HashMap<String, std::collections::HashSet<String>>,
    /// The regular windows and their tabs. Private ones are kept apart, so
    /// that nothing reaches them by accident: only code working for an
    /// extension allowed in private windows sees them here too
    /// (`with_private_view`, and `browser_event` for their own events).
    tabs: BTreeMap<i64, Value>,
    windows: BTreeMap<i64, Value>,
    focused_window: i64,
    private_tabs: BTreeMap<i64, Value>,
    private_windows: BTreeMap<i64, Value>,
    private_focused_window: i64,
    /// The windows that have had the focus, private ones too, the last at the end.
    focused_before: Vec<i64>,
    /// The focused window is a private one.
    private_has_focus: bool,
    /// Handling an event of a private window: only allowed extensions hear it.
    private_event: bool,
    msgs: HashMap<u64, PendingMsg>,
    next_msg: u64,
    ports: HashMap<String, Port>,
    actions: HashMap<String, Actions>,
    page_actions: HashMap<String, Actions>,
    /// Pages that wait for extensions, by a number that these say when they have heard.
    held: HashMap<u64, Held>,
    next_held: u64,
    sidebars: HashMap<String, Actions>,
    menus: Vec<MenuItem>,
    alarms: HashMap<(String, String), Alarm>,
    web_request: HashMap<String, Vec<WebRequestListener>>,
    pub blocking: Arc<BlockingHub>,
    pub dnr: HashMap<String, RuleSet>,
    dynamic_scripts: HashMap<String, Vec<Value>>,
    /// Whether extensions run at all ("extensions.enabled").
    on: bool,
    /// How often each extension was begun anew: another number is another background page.
    runs: HashMap<String, u32>,
    /// `sessions.setTabValue` and `setWindowValue`: (extension, which) → value.
    session_values: HashMap<(String, String), Value>,
    /// Extensions that let their content scripts use `storage.session`
    /// (`setAccessLevel`). Without that it is for their pages only, as in
    /// Chrome: it is where a password manager keeps what unlocks its vault.
    session_storage_open: std::collections::HashSet<String>,
    /// activeTab: (extension, tab) → the origin the user invoked the
    /// extension on (its button, a menu entry, a shortcut). It lasts until
    /// the tab shows another origin.
    active_grants: HashMap<(String, i64), String>,
    pending_startup: HashMap<String, Value>,
    uninstall_urls: HashMap<String, String>,
    /// Whether history and what else tells where someone went may be cleared (not in a
    /// child's profile whose parent said so). Kite sets it.
    pub may_clear_history: Box<dyn Fn() -> bool + Send>,
    /// The containers as extensions last heard of them (`containers_changed`).
    containers_told: Vec<Value>,
    notifications: HashMap<String, Vec<String>>,
    /// Background contexts that called `_ready`.
    ready: HashMap<String, String>,
    /// Messages/connections sent before the extension's background page
    /// finished loading; replayed on `_ready` (Firefox semantics).
    waiting_for_background: HashMap<String, Vec<QueuedCall>>,
}

struct QueuedCall {
    origin: Origin,
    ctx: String,
    method: String,
    args: Vec<Value>,
    call_id: i64,
    since: std::time::Instant,
}

/// How long callers wait for a starting background page.
const BACKGROUND_STARTUP_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);

const NO_RECEIVER: &str = "Could not establish connection. Receiving end does not exist.";
/// The last of the engine's script worlds; extensions' start at 10.
const LAST_WORLD: u32 = 255;
const NO_WORLD: &str = "Too many extensions were loaded in this session to run another's scripts in pages; restart Kite";

fn arg(args: &[Value], i: usize) -> Value {
    args.get(i).cloned().unwrap_or(Value::Null)
}
fn arg_str(args: &[Value], i: usize) -> String {
    args.get(i).and_then(Value::as_str).unwrap_or_default().to_owned()
}
fn arg_i64(args: &[Value], i: usize) -> Option<i64> {
    args.get(i).and_then(Value::as_i64)
}
fn obj(v: &Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap_or_default()
}
fn token() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

/// Is `document` (an address or an origin) one of the extension's own pages?
fn own_document(ext: &Extension, document: &str) -> bool {
    url::Url::parse(document).is_ok_and(|u| u.scheme() == super::SCHEME && u.host_str().is_some_and(|h| h.eq_ignore_ascii_case(&ext.info.uuid)))
}

/// What a content script may call: messaging, storage and what says where it
/// runs, as in Firefox. Everything else is for the extension's pages, which
/// content scripts ask through messages.
pub fn content_may_call(method: &str) -> bool {
    if let Some(rest) = method.strip_prefix("storage.") {
        let op = rest.rsplit('.').next().unwrap_or(rest);
        return matches!(op, "get" | "set" | "remove" | "clear" | "getBytesInUse" | "getKeys");
    }
    matches!(
        method,
        "_.register"
            | "_.unregister"
            | "_.listen"
            | "_.respond"
            | "_.portPost"
            | "_.portDisconnect"
            | "runtime.sendMessage"
            | "extension.sendMessage"
            | "runtime.connect"
            | "runtime.getPlatformInfo"
            | "runtime.getBrowserInfo"
            | "extension.isAllowedIncognitoAccess"
            | "extension.isAllowedFileSchemeAccess"
            | "i18n.getAcceptLanguages"
            | "i18n.detectLanguage"
    )
}

type R = Result<Value, String>;

/// Result of handling a call: either an immediate value, or effects only
/// (the reply is produced later, e.g. by the UI or a message response).
enum Handled {
    Now(R),
    Later(Vec<Effect>),
    /// Reply now and also emit effects.
    With(R, Vec<Effect>),
}

impl Runtime {
    pub fn new(shared: Shared) -> anyhow::Result<Self> {
        let dir = shared.profile.extensions_dir();
        let registry = Registry::open(dir.clone());
        let storage = Storage::open(&dir.join("storage.db"))?;
        let on = shared.settings().get_bool("extensions.enabled");
        let mut rt = Runtime {
            registry,
            storage,
            shared,
            tokens: HashMap::new(),
            ext_tokens: HashMap::new(),
            worlds: HashMap::new(),
            next_world: 10,
            ctxs: HashMap::new(),
            early_listens: HashMap::new(),
            tabs: BTreeMap::new(),
            windows: BTreeMap::new(),
            focused_window: -1,
            private_tabs: BTreeMap::new(),
            private_windows: BTreeMap::new(),
            private_focused_window: -1,
            focused_before: vec![],
            private_has_focus: false,
            private_event: false,
            may_clear_history: Box::new(|| true),
            msgs: HashMap::new(),
            next_msg: 1,
            ports: HashMap::new(),
            actions: HashMap::new(),
            page_actions: HashMap::new(),
            held: HashMap::new(),
            next_held: 1,
            sidebars: HashMap::new(),
            menus: vec![],
            alarms: HashMap::new(),
            web_request: HashMap::new(),
            blocking: Arc::new(BlockingHub::new()),
            dnr: HashMap::new(),
            dynamic_scripts: HashMap::new(),
            on,
            runs: HashMap::new(),
            session_values: HashMap::new(),
            session_storage_open: Default::default(),
            active_grants: HashMap::new(),
            pending_startup: HashMap::new(),
            uninstall_urls: HashMap::new(),
            containers_told: vec![],
            notifications: HashMap::new(),
            ready: HashMap::new(),
            waiting_for_background: HashMap::new(),
        };
        let ids: Vec<String> = rt.registry.extensions.iter().map(|e| e.info.id.clone()).collect();
        for id in ids {
            rt.prepare_extension(&id);
            rt.pending_startup.insert(id, json!({"event": "runtime.onStartup", "args": []}));
        }
        rt.turn_containers_on();
        rt.containers_told = rt.containers();
        Ok(rt)
    }

    /// Per-session state for an (re)loaded extension.
    fn prepare_extension(&mut self, id: &str) {
        if !self.ext_tokens.contains_key(id) {
            let t = token();
            self.tokens.insert(t.clone(), id.to_owned());
            self.blocking.add_token(&t, id);
            self.ext_tokens.insert(id.to_owned(), t);
        }
        // A world of its own for its content scripts, where its token is. The engine
        // has no more than these: an extension past the last gets none (and runs no
        // scripts in pages) rather than another's.
        if !self.worlds.contains_key(id) {
            if self.next_world <= LAST_WORLD {
                self.worlds.insert(id.to_owned(), self.next_world);
                self.next_world += 1;
            } else {
                log::warn!("{id}: no world left for its content scripts; restart Kite to free those of removed extensions");
            }
        }
        self.load_dnr(id);
        // The scripts it registered for good. (Only for sites that are still its.)
        if let (Some(kept), Some(e)) = (self.storage.own(id, SCRIPTS), self.registry.get(id)) {
            let kept = kept.as_array().into_iter().flatten().filter(|s| script_matches_refused(e, s).is_none()).cloned().collect();
            self.dynamic_scripts.insert(id.to_owned(), kept);
        }
    }

    /// Writes down the scripts an extension registered for longer than until Kite ends.
    fn keep_scripts(&mut self, id: &str) {
        let kept: Vec<Value> = self.dynamic_scripts(id).into_iter().filter(|s| s["persistAcrossSessions"] != false).collect();
        let kept = if kept.is_empty() { Value::Null } else { kept.into() };
        if let Err(e) = self.storage.set_own(id, SCRIPTS, &kept) {
            log::error!("{id}: its content scripts can't be kept: {e:#}");
        }
    }

    /// Which of its rulesets the extension turned off ("id") or on ("+id").
    fn rulesets_chosen(&self, id: &str) -> Vec<String> {
        self.storage.own(id, RULESETS).and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default()
    }

    fn load_dnr(&mut self, id: &str) {
        let Some(ext) = self.registry.get(id) else { return };
        let chosen = self.rulesets_chosen(id);
        let mut set = self.dnr.remove(id).unwrap_or_default();
        set.ext_base_url = ext.base_url();
        set.static_rules.clear();
        for (rid, enabled, path) in &ext.manifest.dnr_rulesets {
            if !ruleset_on(&chosen, rid, *enabled) {
                continue;
            }
            if let Some(text) = ext.resolve(path).and_then(|p| std::fs::read_to_string(p).ok()) {
                if let Ok(v) = serde_json::from_str::<Value>(&text) {
                    set.static_rules.extend(dnr::parse_rules(&v).0);
                }
            }
        }
        // (Until 1.1.17 they lay in the extension's own storage.)
        if let Some(old) = self.storage.get(id, "local", &json!(DYNAMIC_ONCE)).ok().and_then(|v| v.get(DYNAMIC_ONCE).cloned()) {
            if self.storage.own(id, DYNAMIC_RULES).is_some() || self.storage.set_own(id, DYNAMIC_RULES, &old).is_ok() {
                let _ = self.storage.remove(id, "local", &json!(DYNAMIC_ONCE));
            }
        }
        set.dynamic_json = self.storage.own(id, DYNAMIC_RULES).and_then(|rules| rules.as_array().cloned()).unwrap_or_default();
        set.dynamic_rules = dnr::parse_rules(&set.dynamic_json.clone().into()).0;
        self.dnr.insert(id.to_owned(), set);
    }

    pub fn token_of(&self, ext: &str) -> Option<&str> {
        self.ext_tokens.get(ext).map(String::as_str)
    }
    /// The world the extension's content scripts run in; none if the engine's ran out.
    pub fn world_of(&self, ext: &str) -> Option<u32> {
        self.worlds.get(ext).copied()
    }
    pub fn ext_for_token(&self, token: &str) -> Option<&str> {
        self.tokens.get(token).map(String::as_str)
    }
    /// The extensions that run: those enabled, unless extensions are off as a whole.
    /// The extension whose pages are at that host, if it runs (there, for a private window).
    pub fn running_at(&self, uuid: &str, in_private: bool) -> Option<&Extension> {
        self.registry.by_uuid(uuid).filter(|e| self.on && e.info.enabled && (!in_private || e.runs_in_private()))
    }
    pub fn running(&self) -> impl Iterator<Item = &Extension> {
        self.registry.enabled().filter(|_| self.on)
    }
    /// The number of the extension's background page: another one, after an update or a
    /// restart of the extension, is to be loaded anew.
    pub fn run_of(&self, ext: &str) -> u32 {
        self.runs.get(ext).copied().unwrap_or(0)
    }
    pub fn dynamic_scripts(&self, ext: &str) -> Vec<Value> {
        self.dynamic_scripts.get(ext).cloned().unwrap_or_default()
    }

    // ------------------------------------------------------------------
    // Extension lifecycle (driven by the GUI's add-on manager)
    // ------------------------------------------------------------------

    pub fn on_installed(&mut self, id: &str, updated: bool, previous_version: &str, temporary: bool) -> Vec<Effect> {
        let mut fx = self.drop_ext_state(id);
        // (What it registered was for the version before.)
        for kept in [SCRIPTS, RULESETS] {
            let _ = self.storage.set_own(id, kept, &Value::Null);
        }
        self.prepare_extension(id);
        let mut details = json!({"reason": if updated { "update" } else { "install" }, "temporary": temporary});
        if updated {
            details["previousVersion"] = previous_version.into();
        }
        self.pending_startup.insert(id.to_owned(), json!({"event": "runtime.onInstalled", "args": [details]}));
        fx.extend(self.extensions_changed());
        fx
    }

    /// Enabled or disabled; or, enabled again while it runs, begun anew (`runtime.reload`).
    pub fn on_enabled_changed(&mut self, id: &str, enabled: bool) -> Vec<Effect> {
        let mut fx = self.drop_ext_state(id);
        if enabled {
            self.start_again(id);
        }
        fx.extend(self.extensions_changed());
        fx
    }

    /// Extensions as a whole were turned on or off ("extensions.enabled").
    pub fn set_on(&mut self, on: bool) -> Vec<Effect> {
        if self.on == on {
            return vec![];
        }
        self.on = on;
        let mut fx = vec![];
        for id in self.registry.enabled().map(|e| e.info.id.clone()).collect::<Vec<_>>() {
            fx.extend(self.drop_ext_state(&id));
            if on {
                self.start_again(&id);
            }
        }
        fx.extend(self.extensions_changed());
        fx
    }

    fn start_again(&mut self, id: &str) {
        self.prepare_extension(id);
        // (`onInstalled` comes first, if it hasn't been told yet.)
        self.pending_startup.entry(id.to_owned()).or_insert_with(|| json!({"event": "runtime.onStartup", "args": []}));
    }

    /// What follows from other extensions running than before.
    fn extensions_changed(&mut self) -> Vec<Effect> {
        let mut fx: Vec<Effect> = ["extensions", "scripts", "background", "actions", "menus"].map(|what| Effect::Changed(what.into())).into();
        fx.extend(self.turn_containers_on());
        fx
    }

    // ------------------------------------------------------------------
    // Containers (`identities`)
    // ------------------------------------------------------------------

    /// The name of an extension that works with containers, if there is one: container
    /// tabs are on as long as it is.
    pub fn needs_containers(&self) -> Option<&str> {
        self.running().find(|e| e.has_permission(identities::PERMISSION)).map(|e| e.manifest.name.as_str())
    }

    /// Turns container tabs on for an extension that works with them, as Firefox does. (They
    /// stay on without it: there may be tabs in containers by then.)
    fn turn_containers_on(&mut self) -> Vec<Effect> {
        if self.needs_containers().is_none() || self.containers_on() {
            return vec![];
        }
        if let Err(e) = self.shared.settings().set(identities::ENABLED, true.into()) {
            log::warn!("container tabs couldn't be turned on for an extension: {e}");
            return vec![];
        }
        vec![Effect::Changed(identities::ENABLED.into())]
    }

    fn containers_on(&self) -> bool {
        self.shared.settings().get_bool(identities::ENABLED)
    }

    fn containers(&self) -> Vec<Value> {
        self.shared.settings().get(identities::LIST).as_array().cloned().unwrap_or_default()
    }

    /// Containers may have been made, changed or removed (in Settings, or by an extension):
    /// the extensions that work with them hear of it.
    pub fn containers_changed(&mut self) -> Vec<Effect> {
        let after = self.containers();
        let before = std::mem::replace(&mut self.containers_told, after.clone());
        identities::changes(&before, &after)
            .into_iter()
            .flat_map(|(event, identity)| {
                self.fire_all(&format!("contextualIdentities.{event}"), |e| {
                    e.has_permission(identities::PERMISSION).then(|| json!([{"contextualIdentity": identity}]))
                })
            })
            .collect()
    }

    fn identities_call(&mut self, name: &str, args: &[Value]) -> Handled {
        match name {
            "getSupportedColors" => return Handled::Now(Ok(identities::supported_colors())),
            "getSupportedIcons" => return Handled::Now(Ok(identities::supported_icons())),
            "get" | "query" | "create" | "update" | "move" | "remove" => {}
            _ => return Handled::Now(Err(format!("contextualIdentities.{name} is not supported"))),
        }
        if !self.containers_on() {
            return Handled::Now(Err("Contextual identities are currently disabled".into()));
        }
        let mut list = self.containers();
        let store = arg_str(args, 0);
        let mut fx = vec![];
        let result = match name {
            "get" => return Handled::Now(identities::get(&list, &store)),
            "query" => {
                let wanted = arg(args, 0)["name"].as_str().map(str::to_owned);
                return Handled::Now(Ok(list
                    .iter()
                    .filter(|c| wanted.is_none() || c["name"].as_str() == wanted.as_deref())
                    .map(identities::identity)
                    .collect()));
            }
            "create" => identities::create(&mut list, &arg(args, 0), (0..20).map(|_| format!("c{}", &token()[..12]))),
            "update" => identities::update(&mut list, &store, &arg(args, 1)),
            "move" => {
                let stores: Vec<String> = match arg(args, 0) {
                    Value::Array(a) => a.iter().map(|s| s.as_str().unwrap_or_default().to_owned()).collect(),
                    _ => vec![store],
                };
                identities::reorder(&mut list, &stores, arg_i64(args, 1).unwrap_or(-1)).map(|()| Value::Null)
            }
            _ => identities::remove(&mut list, &store).map(|(identity, id)| {
                // (What it kept goes, as when it is removed in Settings.)
                fx.push(Effect::Ui {
                    view: String::new(),
                    ctx: String::new(),
                    call_id: 0,
                    ext: String::new(),
                    method: "containers.removed".into(),
                    args: id.into(),
                });
                identity
            }),
        };
        if result.is_ok() {
            if let Err(e) = self.shared.settings().set(identities::LIST, Value::Array(list)) {
                return Handled::Now(Err(format!("The containers couldn't be saved: {e}")));
            }
            fx.push(Effect::Changed(identities::LIST.into()));
            fx.extend(self.containers_changed());
        }
        Handled::With(result, fx)
    }

    /// `browsingData`: what is to be cleared, `{clear: [what], since, container, hostnames}`
    /// (in small letters; since when in ms, 0 for all; the container, null for none), or why
    /// it can't be. What can't be done, or not kept to the limits asked for (`since`,
    /// `cookieStoreId`, `hostnames`), is left out: "the last hour's", "this container's" or
    /// "this site's" must never become everything. The rest is cleared, as in Firefox, and
    /// what wasn't is told of by an error (`refused`, null for none), as nobody is to believe
    /// that something is gone that isn't.
    fn what_to_clear(&self, name: &str, options: &Value, types: &Value) -> Result<Value, String> {
        let asked: Vec<String> = match name {
            "remove" => types.as_object().map(|t| t.iter().filter(|(_, on)| **on == true).map(|(k, _)| k.clone()).collect()).unwrap_or_default(),
            _ => vec![name.trim_start_matches("remove").to_owned()],
        };
        let store = options["cookieStoreId"].as_str();
        let by_host = !options["hostnames"].is_null();
        let container = match store {
            None | Some(identities::DEFAULT_STORE) => Value::Null,
            Some(store) => identities::container_of(&self.containers(), store).ok_or_else(|| format!("No cookie store exists with ID {store}"))?.into(),
        };
        let since = match &options["since"] {
            Value::Null => 0,
            since => time_ms(since).ok_or("browsingData: since is no time")?,
        };
        let (mut clear, mut refused) = (vec![], vec![]);
        for what in asked {
            let what_is_it = what.to_ascii_lowercase();
            let storage = matches!(what_is_it.as_str(), "localstorage" | "indexeddb");
            let limit = match what_is_it.as_str() {
                // (Kite keeps nothing of the kind.)
                "formdata" | "plugindata" => continue,
                "cookies" | "localstorage" | "indexeddb" | "cache" | "history" | "downloads" => {
                    if by_host && what_is_it != "cookies" {
                        Some(" with hostnames")
                    } else if store.is_some() && !(what_is_it == "cookies" || storage && !container.is_null()) {
                        Some(" with cookieStoreId")
                    } else if since > 0 && (what_is_it == "cookies" || storage) {
                        // (The cache goes whole whatever was asked for, as in Firefox.)
                        Some(" with since")
                    } else if matches!(what_is_it.as_str(), "history" | "downloads") && !(self.may_clear_history)() {
                        Some(" in this profile (parental controls)")
                    } else {
                        None
                    }
                }
                _ => Some(""),
            };
            match limit {
                Some(limit) => refused.push(format!("{what}{limit}")),
                None => clear.push(what_is_it),
            }
        }
        let refused = (!refused.is_empty()).then(|| format!("Kite does not support clearing {}.", refused.join(", ")));
        if let Some(why) = refused.as_ref().filter(|_| clear.is_empty()) {
            return Err(why.clone());
        }
        Ok(json!({"clear": clear, "since": since, "container": container, "hostnames": options["hostnames"], "refused": refused}))
    }

    /// The container (its id, or "" for none) of a `cookieStoreId` an extension opens a tab
    /// or window with, or why it can't. `in_private`: in a private window.
    fn container_to_open(&self, e: &Extension, store: &str, in_private: bool) -> Result<String, String> {
        if !e.has_permission("cookies") {
            return Err(format!("No permission for cookieStoreId: {store}"));
        }
        match store {
            identities::PRIVATE_STORE if in_private => return Ok(String::new()),
            identities::PRIVATE_STORE => return Err("Illegal to set private cookieStoreId in a non-private window".into()),
            _ if store != identities::DEFAULT_STORE && !identities::is_container_store(store) => return Err(format!("Illegal cookieStoreId: {store}")),
            _ if in_private => return Err("Illegal to set non-private cookieStoreId in a private window".into()),
            identities::DEFAULT_STORE => return Ok(String::new()),
            _ => {}
        }
        if !self.containers_on() {
            return Err("Contextual identities are currently disabled".into());
        }
        identities::container_of(&self.containers(), store).ok_or_else(|| format!("No cookie store exists with ID {store}"))
    }

    /// Takes an extension away. The address it wants opened then, if it set one, and what
    /// follows from its end.
    pub fn uninstall(&mut self, id: &str) -> (Option<String>, Vec<Effect>) {
        let mut fx = self.drop_ext_state(id);
        self.dnr.remove(id);
        self.pending_startup.remove(id);
        self.session_values.retain(|(e, _), _| e != id);
        let mut url = self.uninstall_urls.remove(id);
        if let Err(e) = self.registry.uninstall(id) {
            log::error!("{id} can't be removed: {e:#}");
        }
        if self.registry.get(id).is_some_and(|e| e.info.enabled) {
            // (A temporary one: the installed one it stood in for is back, with what it keeps.)
            url = None;
            self.start_again(id);
        } else if self.registry.get(id).is_none() {
            let _ = self.storage.wipe(id);
        }
        fx.extend(self.extensions_changed());
        (url, fx)
    }

    /// Lets go of all that a running extension has: before it is disabled, taken away or
    /// begun anew. Its contexts end as if their pages had been closed, and with them its
    /// ports (another program at the end of one ends too) and what others wait for from it.
    fn drop_ext_state(&mut self, id: &str) -> Vec<Effect> {
        *self.runs.entry(id.to_owned()).or_default() += 1;
        let mut fx = vec![];
        for ctx in self.ctxs.iter().filter(|(_, c)| c.ext == id).map(|(k, _)| k.clone()).collect::<Vec<_>>() {
            fx.extend(self.unregister(&ctx));
        }
        self.waiting_for_background.remove(id);
        self.dynamic_scripts.remove(id);
        self.notifications.remove(id);
        self.active_grants.retain(|(e, _), _| e != id);
        // (Where a password manager keeps the key of the vault that is open.)
        let _ = self.storage.clear(id, "session");
        self.menus.retain(|m| m.ext != id);
        self.alarms.retain(|(e, _), _| e != id);
        self.web_request.remove(id);
        self.actions.remove(id);
        self.page_actions.remove(id);
        self.sidebars.remove(id);
        self.ready.remove(id);
        self.session_storage_open.remove(id);
        if let Some(set) = self.dnr.get_mut(id) {
            set.session_rules.clear();
            set.session_json.clear();
        }
        fx
    }

    // ------------------------------------------------------------------
    // Entry points
    // ------------------------------------------------------------------

    /// Handle an API call. `token` authenticates the extension.
    pub fn call(&mut self, origin: &Origin, token: &str, ctx: &str, method: &str, args: Value, call_id: i64) -> Vec<Effect> {
        let ext = self.ext_for_token(token).unwrap_or_default().to_owned();
        self.with_private_view(&ext, |rt| rt.call_inner(origin, token, ctx, method, args, call_id))
    }

    /// A call from a page of an extension that is answering a question of the interceptor's
    /// (`BlockingHub`), by the connection it was asked over: from the view its context is in.
    /// None if there is no such context: it has not said yet that it is there.
    pub fn call_while_asked(&mut self, ext: &str, document: &str, ctx: &str, method: &str, args: Value, call_id: i64) -> Option<Vec<Effect>> {
        let c = self.ctxs.get(ctx).filter(|c| c.ext == ext && c.kind != "content")?;
        let origin = Origin { view: c.view.clone(), tab_id: c.tab_id, window_id: c.window_id, document: document.to_owned() };
        let token = self.token_of(ext)?.to_owned();
        Some(self.call(&origin, &token, ctx, method, args, call_id))
    }

    /// Whether the extension runs in private windows.
    pub fn runs_in_private(&self, ext: &str) -> bool {
        self.registry.get(ext).is_some_and(|e| e.runs_in_private())
    }

    /// Run `f` for an extension: if it is allowed in private windows, it finds
    /// their windows and tabs among the others.
    fn with_private_view<R>(&mut self, ext: &str, f: impl FnOnce(&mut Self) -> R) -> R {
        if !self.runs_in_private(ext) {
            return f(self);
        }
        let regular_focus = self.focused_window;
        if self.private_has_focus {
            self.focused_window = self.private_focused_window;
        }
        self.tabs.append(&mut self.private_tabs);
        self.windows.append(&mut self.private_windows);
        let out = f(self);
        // (Whether a tab or window is private never changes.)
        let is_private = |v: &Value| v["incognito"] == true;
        let (private_tabs, tabs) = std::mem::take(&mut self.tabs).into_iter().partition(|(_, t)| is_private(t));
        let (private_windows, windows) = std::mem::take(&mut self.windows).into_iter().partition(|(_, w)| is_private(w));
        (self.tabs, self.private_tabs, self.windows, self.private_windows) = (tabs, private_tabs, windows, private_windows);
        self.focused_window = regular_focus;
        out
    }

    /// `tab_id` is private and the extension isn't allowed there.
    fn private_tab_hidden_from(&self, ext: &str, tab_id: i64) -> bool {
        self.private_tabs.contains_key(&tab_id) && !self.runs_in_private(ext)
    }

    fn call_inner(&mut self, origin: &Origin, token: &str, ctx: &str, method: &str, args: Value, call_id: i64) -> Vec<Effect> {
        let Some(ext_id) = self.tokens.get(token).cloned() else {
            return vec![Effect::Reply { view: origin.view.clone(), ctx: ctx.into(), call_id, result: Err("invalid extension token".into()) }];
        };
        if !self.on || !self.registry.get(&ext_id).is_some_and(|e| e.info.enabled) {
            return vec![Effect::Reply { view: origin.view.clone(), ctx: ctx.into(), call_id, result: Err("extension is disabled".into()) }];
        }
        if log::log_enabled!(log::Level::Trace) {
            let a = args.to_string();
            log::trace!("call {method} from {ctx} ({}): {}", origin.view, a.chars().take(300).collect::<String>());
        }
        let args: Vec<Value> = match args {
            Value::Array(a) => a,
            Value::Null => vec![],
            v => vec![v],
        };
        let reply = |result: R| Effect::Reply { view: origin.view.clone(), ctx: ctx.into(), call_id, result };
        if let Err(why) = self.may_call(origin, &ext_id, ctx, method) {
            log::warn!("{ext_id}: {method} refused for {ctx} in {}: {why}", origin.view);
            return vec![reply(Err(why))];
        }
        let handled = self.dispatch(origin, &ext_id, ctx, method, &args, call_id);
        match handled {
            Handled::Now(r) => vec![reply(r)],
            Handled::Later(e) => e,
            Handled::With(r, mut e) => {
                e.insert(0, reply(r));
                e
            }
        }
    }

    /// Did the call come from a content script? Decided by where it arrived
    /// from, never by what the caller says it is.
    fn from_content(&self, origin: &Origin, ext_id: &str) -> bool {
        !self.registry.get(ext_id).is_some_and(|e| own_document(e, &origin.document))
    }

    /// May this caller call `method`, as the context it names?
    fn may_call(&self, origin: &Origin, ext_id: &str, ctx: &str, method: &str) -> Result<(), String> {
        let content = self.from_content(origin, ext_id);
        if content && !content_may_call(method) {
            return Err(format!("{method} isn't available to content scripts"));
        }
        // A context is its extension's, and a page's context isn't a content script's to speak for.
        if self.ctxs.get(ctx).is_some_and(|c| c.ext != ext_id || (content && c.kind != "content")) {
            return Err("That context is another's".into());
        }
        Ok(())
    }

    /// The GUI finished a [`Effect::Ui`] request.
    pub fn ui_reply(&mut self, view: &str, ctx: &str, call_id: i64, result: R) -> Vec<Effect> {
        if ctx.is_empty() {
            return vec![];
        }
        let result = result.map(|v| self.tabs_told(ctx, v));
        vec![Effect::Reply { view: view.into(), ctx: ctx.into(), call_id, result }]
    }

    /// An answer of the windows' (`tabs.create`, `windows.create` …) with its tabs as this
    /// extension is told of them.
    fn tabs_told(&self, ctx: &str, mut answer: Value) -> Value {
        let Some(ext) = self.ctxs.get(ctx).and_then(|c| self.registry.get(&c.ext)) else { return answer };
        let one = |v: &mut Value| {
            if v.get("cookieStoreId").is_some() && v.get("windowId").is_some() {
                *v = self.tab_for(ext, v);
            }
        };
        if let Some(list) = answer.as_array_mut() {
            list.iter_mut().for_each(one);
        } else if let Some(list) = answer.get_mut("tabs").and_then(Value::as_array_mut) {
            list.iter_mut().for_each(one);
        } else {
            one(&mut answer);
        }
        answer
    }

    /// A WebEngineView went away: drop its contexts.
    pub fn view_closed(&mut self, view: &str) -> Vec<Effect> {
        let gone: Vec<String> = self.ctxs.iter().filter(|(_, c)| c.view == view).map(|(k, _)| k.clone()).collect();
        let mut fx = vec![];
        for c in gone {
            fx.extend(self.unregister(&c));
        }
        fx
    }

    fn unregister(&mut self, ctx: &str) -> Vec<Effect> {
        self.early_listens.remove(ctx);
        let Some(c) = self.ctxs.remove(ctx) else { return vec![] };
        if self.ready.get(&c.ext).is_some_and(|r| r == ctx) {
            self.ready.remove(&c.ext);
        }
        let mut fx = vec![];
        // Pending messages waiting on this context: count as "no response".
        let ids: Vec<u64> = self.msgs.iter().filter(|(_, m)| m.targets.iter().any(|t| t == ctx)).map(|(k, _)| *k).collect();
        for id in ids {
            fx.extend(self.respond(id, ctx, Value::Null, false));
        }
        // Ports
        let port_ids: Vec<String> = self.ports.iter().filter(|(_, p)| p.opener == ctx || p.others.iter().any(|o| o == ctx)).map(|(k, _)| k.clone()).collect();
        for p in port_ids {
            fx.extend(self.port_disconnect_from(&p, ctx, None));
        }
        let waiting: Vec<u64> = self.held.iter().filter(|(_, held)| held.by.contains(ctx)).map(|(number, _)| *number).collect();
        for number in waiting {
            fx.extend(self.heard(number, ctx));
        }
        fx
    }

    // ------------------------------------------------------------------
    // Pages that wait for extensions
    // ------------------------------------------------------------------

    /// Whether a page that comes is to let its own scripts wait until extensions have heard that
    /// it is there (`webNavigation.onCommitted`): one listens, and puts scripts into it then
    /// that are to run first. Not for one that is still busy with a page before.
    pub fn hears_of_pages(&self, private: bool) -> bool {
        let busy = |ctx: &String| self.held.values().any(|held| held.by.contains(ctx) && held.since.elapsed() > HEARD_TIMEOUT);
        self.ctxs.iter().filter(|(_, c)| c.listens.contains(COMMITTED)).any(|(ctx, c)| {
            let hears = self.running().any(|e| e.info.id == c.ext && e.has_permission("webNavigation") && (!private || e.runs_in_private()));
            hears && !busy(ctx)
        })
    }

    /// This page waits until those that `told` go to have heard: each says the number it is told.
    fn hold(&mut self, tab: i64, document: Value, told: &mut [Effect]) -> Option<Effect> {
        let mut by = std::collections::HashSet::new();
        for effect in told {
            if let Effect::Deliver { ctxs, payload, .. } = effect {
                by.extend(ctxs.iter().cloned());
                payload["heard"] = self.next_held.into();
            }
        }
        if by.is_empty() {
            return Some(Self::go_on(tab, document, vec![]));
        }
        self.held.insert(self.next_held, Held { tab, document, by, had: HashMap::new(), since: std::time::Instant::now() });
        self.next_held += 1;
        None
    }

    /// A page of an extension's has heard of the page with this number, or is gone.
    fn heard(&mut self, number: u64, ctx: &str) -> Option<Effect> {
        let held = self.held.get_mut(&number)?;
        held.by.remove(ctx);
        if !held.by.is_empty() {
            return None;
        }
        let held = self.held.remove(&number)?;
        let news = |(ext, had): (&String, &Vec<String>)| self.dynamic_names(ext).into_iter().filter(|name| !had.contains(name)).collect::<Vec<_>>();
        let except = held.had.iter().flat_map(news).collect();
        Some(Self::go_on(held.tab, held.document, except))
    }

    fn dynamic_names(&self, ext: &str) -> Vec<String> {
        self.dynamic_scripts.get(ext).into_iter().flatten().map(|script| super::scripts::dynamic_name(ext, script)).collect()
    }

    /// The page's own scripts may run. (The windows': in its turn after the scripts that the
    /// extensions have just put into it, which go the same way. `except`: see `Held::had`.)
    fn go_on(tab: i64, document: Value, except: Vec<String>) -> Effect {
        Effect::Ui {
            view: String::new(),
            ctx: String::new(),
            call_id: 0,
            ext: String::new(),
            method: "tabs.goOn".into(),
            args: json!({"tabId": tab, "document": document, "except": except}),
        }
    }

    // ------------------------------------------------------------------
    // Delivery helpers
    // ------------------------------------------------------------------

    fn deliver(&self, ctxs: &[String], payload: Value) -> Vec<Effect> {
        let mut by_view: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for c in ctxs {
            if let Some(ctx) = self.ctxs.get(c) {
                by_view.entry(ctx.view.clone()).or_default().push(c.clone());
            }
        }
        by_view.into_iter().map(|(view, ctxs)| Effect::Deliver { view, ctxs, payload: payload.clone() }).collect()
    }

    /// Fire `name(args)` on every context of `ext` matching `filter`.
    fn fire(&self, ext: &str, name: &str, args: Value, include_content: bool) -> Vec<Effect> {
        let targets: Vec<String> = self
            .ctxs
            .iter()
            .filter(|(_, c)| c.ext == ext && (include_content || c.kind != "content"))
            .filter(|(_, c)| !LISTENED_EVENTS.contains(&name) || c.listens.contains(name))
            .map(|(k, _)| k.clone())
            .collect();
        if targets.is_empty() {
            return vec![];
        }
        self.deliver(&targets, json!({"type": "event", "name": name, "args": args}))
    }

    /// Fire an event on all enabled extensions (pages only), optionally
    /// requiring a permission.
    fn fire_all(&self, name: &str, args_for: impl Fn(&Extension) -> Option<Value>) -> Vec<Effect> {
        let mut fx = vec![];
        for e in self.running() {
            if self.private_event && !e.runs_in_private() {
                continue;
            }
            if let Some(args) = args_for(e) {
                fx.extend(self.fire(&e.info.id, name, args, false));
            }
        }
        fx
    }

    /// Who sent a message or opened a port, for the extension `to` that hears of it. The
    /// tab comes as that extension may see it (a popup's or sidebar's is the window's
    /// current tab, whose address isn't every extension's to know).
    fn sender(&self, ctx: &Context, ext: &str, to: &str) -> Value {
        let mut s = json!({"id": ext, "url": ctx.url, "frameId": ctx.frame_id, "envType": if ctx.kind == "content" { "content_child" } else { "addon_child" }});
        if let Some(o) = origin_of(&ctx.url) {
            s["origin"] = o.into();
        }
        if ctx.tab_id >= 0 {
            if let (Some(t), Some(e)) = (self.tabs.get(&ctx.tab_id), self.registry.get(to)) {
                s["tab"] = self.tab_for(e, t);
            }
        }
        s
    }

    // ------------------------------------------------------------------
    // Tabs / windows mirror
    // ------------------------------------------------------------------

    fn can_see_tab_details(&self, ext: &Extension, url: &str) -> bool {
        ext.has_permission("tabs") || MatchSet::parse(ext.host_patterns().iter().map(String::as_str)).matches(url)
    }

    /// Record an activeTab grant: the user just invoked `ext` on `tab_id`.
    fn grant_active_tab(&mut self, ext: &str, tab_id: i64) {
        let has = self.registry.get(ext).is_some_and(|e| e.has_permission("activeTab"));
        let url = self.tabs.get(&tab_id).or_else(|| self.private_tabs.get(&tab_id)).and_then(|t| t["url"].as_str()).unwrap_or_default();
        match origin_of(url) {
            Some(o) if has => {
                self.active_grants.insert((ext.to_owned(), tab_id), o);
            }
            _ => {}
        }
    }

    /// Whether `ext` holds an activeTab grant for `tab_id` while it shows `url`.
    fn active_granted(&self, ext: &Extension, tab_id: i64, url: &str) -> bool {
        ext.has_permission("activeTab") && self.active_grants.get(&(ext.info.id.clone(), tab_id)).is_some_and(|o| Some(o) == origin_of(url).as_ref())
    }

    fn tab_for(&self, ext: &Extension, tab: &Value) -> Value {
        let mut t = tab.clone();
        let url = tab.get("url").and_then(Value::as_str).unwrap_or_default();
        if is_new_tab_page(url) {
            t["url"] = NEW_TAB_PAGE.into();
        } else if url.is_empty() {
            t["url"] = "about:blank".into();
        }
        let granted = tab.get("id").and_then(Value::as_i64).is_some_and(|id| self.active_granted(ext, id, url));
        if !granted && !self.can_see_tab_details(ext, url) {
            if let Some(o) = t.as_object_mut() {
                o.remove("url");
                o.remove("title");
                o.remove("favIconUrl");
            }
        }
        t
    }

    /// The window an extension takes for the current one where it has none itself, and the one
    /// "last focused": the focused one, and where none is (Kite has only just started, the
    /// focused one was closed, another program is in front) the last that was, as in Firefox.
    /// `tabs.query({active: true, currentWindow: true})` found nothing then.
    fn last_focused_window(&self) -> i64 {
        if self.windows.contains_key(&self.focused_window) {
            return self.focused_window;
        }
        let when = |id: &i64| self.focused_before.iter().position(|before| before == id);
        self.windows.keys().copied().max_by_key(|id| (when(id), *id)).unwrap_or(-1)
    }

    /// (tab id, window id) of the active tab in the focused window.
    pub fn active_tab(&self) -> (i64, i64) {
        self.tabs
            .values()
            .find(|t| t["active"] == true && t["windowId"].as_i64() == Some(self.last_focused_window()))
            .or_else(|| self.tabs.values().find(|t| t["active"] == true))
            .map(|t| (t["id"].as_i64().unwrap_or(-1), t["windowId"].as_i64().unwrap_or(-1)))
            .unwrap_or((-1, self.focused_window))
    }

    /// (tab, window) showing a page of `origin` (e.g. "https://kde.org"),
    /// preferring the active tab, then the most recently used one.
    /// (`in_private`: for an extension allowed there, which may be in either.)
    pub fn tab_for_origin(&self, origin: &str, in_private: bool) -> (i64, i64) {
        let mut id = self.tab_for_first_party(origin, false);
        if id < 0 && in_private {
            id = self.tab_for_first_party(origin, true);
        }
        let window =
            self.tabs.get(&id).or_else(|| if in_private { self.private_tabs.get(&id) } else { None }).and_then(|t| t["windowId"].as_i64()).unwrap_or(-1);
        (id, window)
    }

    /// (`in_private`: the request is from a private window. It only belongs
    /// among those tabs, even if a regular tab shows the same site.)
    pub fn tab_for_first_party(&self, first_party: &str, in_private: bool) -> i64 {
        let origin = |u: &str| url::Url::parse(u).map(|u| u.origin().ascii_serialization()).unwrap_or_default();
        let fp = origin(first_party);
        let tabs = if in_private { &self.private_tabs } else { &self.tabs };
        tabs.values()
            .filter(|t| origin(t["url"].as_str().unwrap_or("")) == fp)
            .max_by_key(|t| (t["active"] == true, t["lastAccessed"].as_i64().unwrap_or(0)))
            .and_then(|t| t["id"].as_i64())
            .unwrap_or(-1)
    }

    /// Is `id` a tab of that kind (of a private window, or not)?
    pub fn knows_tab(&self, id: i64, in_private: bool) -> bool {
        if in_private {
            self.private_tabs.contains_key(&id)
        } else {
            self.tabs.contains_key(&id)
        }
    }

    pub fn tab(&self, id: i64) -> Option<&Value> {
        self.tabs.get(&id)
    }

    fn query_tabs(&self, ext: &Extension, q: &Value, origin: &Origin) -> Vec<Value> {
        let q = obj(q);
        let last_focused = self.last_focused_window();
        let current_window = if origin.window_id >= 0 { origin.window_id } else { last_focused };
        let url_set = match q.get("url") {
            Some(Value::String(s)) => Some(MatchSet::parse([s.as_str()])),
            Some(Value::Array(a)) => Some(MatchSet::parse(a.iter().filter_map(Value::as_str))),
            _ => None,
        };
        let title_re = q.get("title").and_then(Value::as_str).and_then(|t| regex::Regex::new(&super::matchpattern::glob_to_regex(t)).ok());
        self.tabs
            .values()
            .filter(|t| {
                let wid = t["windowId"].as_i64().unwrap_or(-1);
                for (k, v) in &q {
                    let ok = match k.as_str() {
                        "active" | "pinned" | "audible" | "muted" | "highlighted" | "discarded" | "hidden" => {
                            let actual = if k == "muted" {
                                t["mutedInfo"]["muted"].clone()
                            } else if k == "highlighted" {
                                t["active"].clone()
                            } else {
                                t.get(k).cloned().unwrap_or(json!(false))
                            };
                            actual.as_bool().unwrap_or(false) == v.as_bool().unwrap_or(false)
                        }
                        "currentWindow" => (wid == current_window) == v.as_bool().unwrap_or(true),
                        "lastFocusedWindow" => (wid == last_focused) == v.as_bool().unwrap_or(true),
                        "windowId" => v.as_i64().map(|w| if w == -2 { wid == current_window } else { wid == w }).unwrap_or(true),
                        "index" => t["index"] == *v,
                        "status" => t["status"] == *v,
                        "windowType" => v == "normal",
                        // Only over tabs it may see the address of: otherwise
                        // the filter answers what tabs.get leaves out.
                        "url" => {
                            self.can_see_tab_details(ext, t["url"].as_str().unwrap_or(""))
                                && url_set.as_ref().map(|s| s.matches(t["url"].as_str().unwrap_or(""))).unwrap_or(true)
                        }
                        "title" => {
                            self.can_see_tab_details(ext, t["url"].as_str().unwrap_or(""))
                                && title_re.as_ref().map(|r| r.is_match(t["title"].as_str().unwrap_or(""))).unwrap_or(true)
                        }
                        "incognito" => t["incognito"].as_bool().unwrap_or(false) == v.as_bool().unwrap_or(false),
                        "cookieStoreId" => v.as_array().map_or(t["cookieStoreId"] == *v, |any| any.contains(&t["cookieStoreId"])),
                        _ => true,
                    };
                    if !ok {
                        return false;
                    }
                }
                true
            })
            .map(|t| self.tab_for(ext, t))
            .collect()
    }

    fn window_json(&self, w: &Value, populate: bool, ext: &Extension) -> Value {
        let mut w = w.clone();
        let id = w["id"].as_i64().unwrap_or(-1);
        w["focused"] = (id == self.focused_window).into();
        if populate {
            w["tabs"] = Value::Array(self.tabs.values().filter(|t| t["windowId"].as_i64() == Some(id)).map(|t| self.tab_for(ext, t)).collect());
        }
        w
    }

    /// Browser → extensions events and mirror updates.
    ///
    /// * `tabCreated` {tab}, `tabUpdated` {tab, changes}, `tabRemoved` {tabId, windowId, windowClosing},
    ///   and for one that goes on in another window `tabDetached` {tabId, windowId, oldPosition}, `tabAttached` {tab},
    ///   `tabActivated` {tabId, windowId, previousTabId}, `tabMoved` {tabId, windowId, fromIndex, toIndex}
    /// * `windowCreated` {window}, `windowRemoved` {windowId}, `windowFocused` {windowId}
    /// * `navigation` {event, tabId, url, frameId, ...} (webNavigation)
    /// * `historyVisited` {entry}, `bookmarkEvent` {...}, `downloadCreated`/`downloadChanged`
    /// * `cookieChanged` {cookie, removed, cause}
    pub fn browser_event(&mut self, name: &str, d: &Value) -> Vec<Effect> {
        let private = d["tab"]["incognito"] == true
            || d["window"]["incognito"] == true
            || d["tabId"].as_i64().is_some_and(|t| self.private_tabs.contains_key(&t))
            || d["windowId"].as_i64().is_some_and(|w| self.private_windows.contains_key(&w));
        if name == "windowFocused" {
            self.private_has_focus = private;
        }
        if !private {
            return self.browser_event_inner(name, d);
        }
        // The private windows' turn, with the same code as for the others.
        let swap = |rt: &mut Self| {
            std::mem::swap(&mut rt.tabs, &mut rt.private_tabs);
            std::mem::swap(&mut rt.windows, &mut rt.private_windows);
            std::mem::swap(&mut rt.focused_window, &mut rt.private_focused_window);
        };
        swap(self);
        self.private_event = true;
        let fx = self.browser_event_inner(name, d);
        self.private_event = false;
        swap(self);
        fx
    }

    fn browser_event_inner(&mut self, name: &str, d: &Value) -> Vec<Effect> {
        let mut fx = vec![];
        match name {
            "tabCreated" => {
                let tab = d["tab"].clone();
                if let Some(id) = tab["id"].as_i64() {
                    self.tabs.insert(id, tab.clone());
                    fx.extend(self.fire_all("tabs.onCreated", |e| Some(json!([self.tab_for(e, &tab)]))));
                }
            }
            // (It is the same tab for them, by its id: what is kept of it for them stays.)
            "tabDetached" => {
                let id = d["tabId"].as_i64().unwrap_or(-1);
                let info = json!({"oldWindowId": d["windowId"], "oldPosition": d["oldPosition"]});
                fx.extend(self.fire_all("tabs.onDetached", |_| Some(json!([id, info]))));
            }
            "tabAttached" => {
                let tab = d["tab"].clone();
                if let Some(id) = tab["id"].as_i64() {
                    let info = json!({"newWindowId": tab["windowId"], "newPosition": tab["index"]});
                    self.tabs.insert(id, tab);
                    fx.extend(self.fire_all("tabs.onAttached", |_| Some(json!([id, info]))));
                }
            }
            "tabUpdated" => {
                let mut tab = d["tab"].clone();
                // (What changed is so from now on, even if the view says otherwise until it
                // has told everyone: it is "loading" while it says that it has loaded.)
                for (what, now) in d["changes"].as_object().into_iter().flatten() {
                    tab[what] = now.clone();
                }
                // (Of a tab that is gone, its view may still tell that its load was ended: it
                // isn't back with that.)
                let Some(id) = tab["id"].as_i64().filter(|id| self.tabs.contains_key(id)) else { return fx };
                self.tabs.insert(id, tab.clone());
                let changes = d["changes"].clone();
                if changes.as_object().is_some_and(|c| !c.is_empty()) {
                    // keep content-script sender info current
                    let site = origin_of(tab["url"].as_str().unwrap_or_default());
                    for c in self.ctxs.values_mut() {
                        if c.tab_id == id && c.frame_id == 0 && changes.get("url").is_some() && c.kind == "content" {
                            c.left = origin_of(&c.url) != site;
                        }
                        if c.tab_id == id && c.frame_id == 0 && changes.get("url").is_some() && c.kind != "content" {
                            c.url = tab["url"].as_str().unwrap_or_default().to_owned();
                        }
                    }
                    fx.extend(self.fire_all("tabs.onUpdated", |e| {
                        let mut ch = changes.clone();
                        let url = tab["url"].as_str().unwrap_or_default();
                        if ch["url"].as_str().is_some_and(is_new_tab_page) {
                            ch["url"] = NEW_TAB_PAGE.into();
                        }
                        if !self.can_see_tab_details(e, url) {
                            if let Some(o) = ch.as_object_mut() {
                                o.remove("url");
                                o.remove("title");
                                o.remove("favIconUrl");
                                if o.is_empty() {
                                    return None;
                                }
                            }
                        }
                        Some(json!([id, ch, self.tab_for(e, &tab)]))
                    }));
                }
            }
            // Another page is there: what was set for the one before it is over.
            "pageCame" => {
                // (`anew`: nothing was set for it yet.)
                let id = d["tabId"].as_i64().unwrap_or(-1);
                let anew = d["anew"] == true;
                let mut had = false;
                for a in self.actions.values_mut().chain(self.page_actions.values_mut()) {
                    had |= a.leaving.remove(&id).is_some();
                    had |= anew && a.per_tab.remove(&id).is_some();
                }
                if had {
                    fx.push(Effect::Changed("actions".into()));
                }
            }
            "tabRemoved" => {
                let id = d["tabId"].as_i64().unwrap_or(-1);
                self.tabs.remove(&id);
                for a in self.actions.values_mut().chain(self.page_actions.values_mut()) {
                    a.per_tab.remove(&id);
                    a.leaving.remove(&id);
                }
                let info = json!({"windowId": d["windowId"], "isWindowClosing": d["windowClosing"].as_bool().unwrap_or(false)});
                fx.extend(self.fire_all("tabs.onRemoved", |_| Some(json!([id, info]))));
            }
            "tabActivated" => {
                let id = d["tabId"].as_i64().unwrap_or(-1);
                let wid = d["windowId"].as_i64().unwrap_or(-1);
                for t in self.tabs.values_mut() {
                    if t["windowId"].as_i64() == Some(wid) {
                        let active = t["id"].as_i64() == Some(id);
                        t["active"] = active.into();
                        t["highlighted"] = active.into();
                        if active {
                            t["lastAccessed"] = now_ms().into();
                        }
                    }
                }
                let info = json!({"tabId": id, "windowId": wid, "previousTabId": d["previousTabId"]});
                fx.extend(self.fire_all("tabs.onActivated", |_| Some(json!([info]))));
                fx.extend(self.fire_all("tabs.onHighlighted", |_| Some(json!([{"windowId": wid, "tabIds": [id]}]))));
                fx.push(Effect::Changed("actions".into()));
            }
            "tabMoved" => {
                let id = d["tabId"].as_i64().unwrap_or(-1);
                if let Some(t) = self.tabs.get_mut(&id) {
                    t["index"] = d["toIndex"].clone();
                }
                let info = json!({"windowId": d["windowId"], "fromIndex": d["fromIndex"], "toIndex": d["toIndex"]});
                fx.extend(self.fire_all("tabs.onMoved", |_| Some(json!([id, info]))));
            }
            "tabsReindexed" => {
                // {windowId, order: [tabId...]}
                if let Some(order) = d["order"].as_array() {
                    for (i, tid) in order.iter().enumerate() {
                        if let Some(t) = tid.as_i64().and_then(|id| self.tabs.get_mut(&id)) {
                            t["index"] = (i as i64).into();
                        }
                    }
                }
            }
            "windowCreated" => {
                let w = d["window"].clone();
                if let Some(id) = w["id"].as_i64() {
                    self.windows.insert(id, w.clone());
                    fx.extend(self.fire_all("windows.onCreated", |e| Some(json!([self.window_json(&w, false, e)]))));
                }
            }
            "windowRemoved" => {
                let id = d["windowId"].as_i64().unwrap_or(-1);
                self.windows.remove(&id);
                self.focused_before.retain(|before| *before != id);
                fx.extend(self.fire_all("windows.onRemoved", |_| Some(json!([id]))));
            }
            "windowFocused" => {
                let id = d["windowId"].as_i64().unwrap_or(-1);
                if id != self.focused_window {
                    self.focused_window = id;
                    self.focused_before.retain(|before| *before != id);
                    self.focused_before.push(id);
                    fx.extend(self.fire_all("windows.onFocusChanged", |_| Some(json!([id]))));
                }
            }
            "navigation" => {
                let ev = d["event"].as_str().unwrap_or_default();
                let url = d["url"].as_str().unwrap_or_default().to_owned();
                // What was set for the tab alone (badge, title, icon …) is for the page before.
                // (Not for a step within one, by `#…` or `history.pushState`: no other is loaded.)
                let committed = ev == "onCommitted";
                if let Some(id) = d["tabId"].as_i64().filter(|_| committed) {
                    for a in self.actions.values_mut().chain(self.page_actions.values_mut()) {
                        let state = a.of_tab(id);
                        if a.per_tab.remove(&id).is_some() {
                            a.leaving.insert(id, state);
                        }
                    }
                }
                // (kweb's, which is there already: an extension's scripts in the page before
                // have not all said yet that they are gone, and what it puts into the tab now
                // is not for that one.)
                if let Some(scripts) = d["scripts"].as_array() {
                    let tab = d["tabId"].as_i64();
                    for (ctx, c) in self.ctxs.iter_mut().filter(|(_, c)| c.kind == "content" && Some(c.tab_id) == tab && c.frame_id == 0) {
                        c.left |= !scripts.iter().any(|here| here.as_str() == Some(ctx));
                    }
                }
                let mut details = d.clone();
                if let Some(o) = details.as_object_mut() {
                    for own in ["event", "document", "waits", "scripts"] {
                        o.remove(own);
                    }
                    o.insert("timeStamp".into(), now_ms().into());
                    o.entry("frameId").or_insert(json!(0));
                    o.entry("parentFrameId").or_insert(json!(-1));
                    o.entry("processId").or_insert(json!(-1));
                }
                let mut told = self
                    .fire_all(&format!("webNavigation.{ev}"), |e| (e.has_permission("webNavigation") && !url.starts_with("kite:")).then(|| json!([details])));
                let goes_on =
                    if committed && d["waits"] == true { self.hold(d["tabId"].as_i64().unwrap_or(-1), d["document"].clone(), &mut told) } else { None };
                fx.extend(told);
                fx.extend(goes_on);
            }
            "historyVisited" => {
                let entry = d["entry"].clone();
                fx.extend(self.fire_all("history.onVisited", |e| e.has_permission("history").then(|| json!([entry]))));
                fx.extend(self.fire_all("history.onTitleChanged", |e| {
                    (e.has_permission("history") && d["titleChanged"].as_bool() == Some(true)).then(|| json!([{"url": entry["url"], "title": entry["title"]}]))
                }));
            }
            "historyRemoved" => {
                let info = json!({"allHistory": d["allHistory"].as_bool().unwrap_or(false), "urls": d["urls"]});
                fx.extend(self.fire_all("history.onVisitRemoved", |e| e.has_permission("history").then(|| json!([info]))));
            }
            "bookmarkEvent" => {
                // {name: "onCreated"|"onRemoved"|"onChanged"|"onMoved", args: [...]}
                let ev = format!("bookmarks.{}", d["name"].as_str().unwrap_or_default());
                let args = d["args"].clone();
                fx.extend(self.fire_all(&ev, |e| e.has_permission("bookmarks").then(|| args.clone())));
            }
            "downloadCreated" | "downloadChanged" | "downloadErased" => {
                let ev = format!("downloads.on{}", &name["download".len()..]);
                let args = d["args"].clone();
                fx.extend(self.fire_all(&ev, |e| e.has_permission("downloads").then(|| args.clone())));
            }
            "cookieChanged" => {
                let c: Option<crate::shared::Cookie> = serde_json::from_value(d["cookie"].clone()).ok();
                if let Some(c) = c {
                    let removed = d["removed"].as_bool().unwrap_or(false);
                    // (kweb keeps its own; `shared.cookies` is what QtWebEngine has.)
                    if d["engine"] != "kweb" {
                        let mut jar = self.shared.cookies();
                        jar.retain(|x| !(x.name == c.name && x.domain == c.domain && x.path == c.path));
                        if !removed {
                            jar.push(c.clone());
                        }
                    }
                    let mut cookie = c.to_api();
                    cookie["storeId"] = d["store"].as_str().unwrap_or(identities::DEFAULT_STORE).into();
                    let info = json!({"removed": removed, "cookie": cookie, "cause": d["cause"].as_str().unwrap_or("explicit")});
                    if d["initial"].as_bool() != Some(true) {
                        fx.extend(
                            self.fire_all("cookies.onChanged", |e| (e.has_permission("cookies") && cookie_shown(&hosts_of(e), &c)).then(|| json!([info]))),
                        );
                    }
                }
            }
            "notificationClicked" | "notificationClosed" | "notificationButtonClicked" => {
                let ext = d["ext"].as_str().unwrap_or_default().to_owned();
                let ev = format!("notifications.on{}", &name["notification".len()..]);
                let mut args = vec![d["id"].clone()];
                if name == "notificationClosed" {
                    args.push(json!(d["byUser"].as_bool().unwrap_or(true)));
                    if let Some(list) = self.notifications.get_mut(&ext) {
                        list.retain(|n| Some(n.as_str()) != d["id"].as_str());
                    }
                }
                if name == "notificationButtonClicked" {
                    args.push(d["buttonIndex"].clone());
                }
                fx.extend(self.fire(&ext, &ev, Value::Array(args), false));
            }
            "omniboxInputEntered" | "omniboxInputChanged" | "omniboxInputStarted" | "omniboxInputCancelled" => {
                let ext = d["ext"].as_str().unwrap_or_default().to_owned();
                let ev = format!("omnibox.onInput{}", &name["omniboxInput".len()..]);
                fx.extend(self.fire(&ext, &ev, d["args"].clone(), false));
            }
            _ => {}
        }
        fx
    }

    // ------------------------------------------------------------------
    // Periodic work
    // ------------------------------------------------------------------

    /// Fire due alarms. Call about once per second.
    pub fn tick(&mut self) -> Vec<Effect> {
        let now = now_ms() as f64;
        let mut fx = vec![];
        // Give up on background pages that never finished loading.
        for queue in self.waiting_for_background.values_mut() {
            queue.retain(|q| {
                if q.since.elapsed() < BACKGROUND_STARTUP_TIMEOUT {
                    return true;
                }
                if q.method.ends_with("connect") {
                    let port = q.args.first().and_then(Value::as_str).unwrap_or_default();
                    fx.push(Effect::Deliver {
                        view: q.origin.view.clone(),
                        ctxs: vec![q.ctx.clone()],
                        payload: json!({"type": "portDisconnect", "portId": port, "error": NO_RECEIVER}),
                    });
                } else if !q.method.starts_with("_.port") {
                    fx.push(Effect::Reply { view: q.origin.view.clone(), ctx: q.ctx.clone(), call_id: q.call_id, result: Err(NO_RECEIVER.into()) });
                }
                false
            });
        }
        self.waiting_for_background.retain(|_, q| !q.is_empty());
        let due: Vec<(String, String)> = self.alarms.iter().filter(|(_, a)| a.scheduled <= now).map(|(k, _)| k.clone()).collect();
        for key in due {
            let Some(a) = self.alarms.get(&key).cloned() else { continue };
            let info = json!({"name": key.1, "scheduledTime": a.scheduled, "periodInMinutes": a.period});
            fx.extend(self.fire(&key.0, "alarms.onAlarm", json!([info]), false));
            match a.period {
                Some(p) => {
                    if let Some(alarm) = self.alarms.get_mut(&key) {
                        alarm.scheduled = now + p * 60_000.0;
                    }
                }
                None => {
                    self.alarms.remove(&key);
                }
            }
        }
        fx
    }

    // ------------------------------------------------------------------
    // Messaging
    // ------------------------------------------------------------------

    fn respond(&mut self, msg_id: u64, from: &str, value: Value, handled: bool) -> Vec<Effect> {
        let Some(m) = self.msgs.get_mut(&msg_id) else { return vec![] };
        if !m.targets.iter().any(|t| t == from) {
            return vec![];
        }
        m.targets.retain(|t| t != from);
        if handled {
            let Some(m) = self.msgs.remove(&msg_id) else { return vec![] };
            return vec![Effect::Reply { view: m.reply_view, ctx: m.reply_ctx, call_id: m.call_id, result: Ok(value) }];
        }
        m.remaining = m.remaining.saturating_sub(1);
        if m.remaining == 0 {
            let Some(m) = self.msgs.remove(&msg_id) else { return vec![] };
            return vec![Effect::Reply { view: m.reply_view, ctx: m.reply_ctx, call_id: m.call_id, result: Ok(Value::Null) }];
        }
        vec![]
    }

    /// Contexts of `ext` (other than `except`) that receive runtime messages:
    /// extension pages, but a background page only once it finished loading.
    fn page_targets(&self, ext: &str, except: &str) -> Vec<String> {
        self.ctxs
            .iter()
            .filter(|(k, c)| c.ext == ext && c.kind != "content" && *k != except)
            .filter(|(k, c)| c.kind != "background" || self.ready.get(ext).is_some_and(|r| r == *k))
            .map(|(k, _)| k.clone())
            .collect()
    }

    /// The extension has a background page that has not finished loading.
    fn background_starting(&self, ext: &str) -> bool {
        self.on && !self.ready.contains_key(ext) && self.registry.get(ext).is_some_and(|e| e.info.enabled && e.manifest.background.is_some())
    }

    /// Whether this port's connection is still held for the background page: what is sent
    /// on it has to wait as well.
    fn port_waits(&self, ext: &str, ctx: &str, port: &str) -> bool {
        self.waiting_for_background
            .get(ext)
            .is_some_and(|queue| queue.iter().any(|q| q.ctx == ctx && q.method == "runtime.connect" && q.args.first().and_then(Value::as_str) == Some(port)))
    }

    fn queue_for_background(&mut self, ext: &str, origin: &Origin, ctx: &str, method: &str, args: &[Value], call_id: i64) {
        log::debug!("{ext}: background not ready, queueing {method} from {ctx}");
        self.waiting_for_background.entry(ext.to_owned()).or_default().push(QueuedCall {
            origin: origin.clone(),
            ctx: ctx.to_owned(),
            method: method.to_owned(),
            args: args.to_vec(),
            call_id,
            since: std::time::Instant::now(),
        });
    }

    fn send_message(&mut self, origin: &Origin, from_ctx: &str, call_id: i64, ext: &str, targets: Vec<String>, message: Value, kind: &str) -> Handled {
        let Some(c) = self.ctxs.get(from_ctx).cloned() else { return Handled::Now(Err("context not registered".into())) };
        if targets.is_empty() {
            return Handled::Now(Err(NO_RECEIVER.into()));
        }
        let id = self.next_msg;
        self.next_msg += 1;
        self.msgs.insert(
            id,
            PendingMsg { reply_view: origin.view.clone(), reply_ctx: from_ctx.into(), call_id, remaining: targets.len(), targets: targets.clone() },
        );
        let to = self.ctxs.get(&targets[0]).map_or_else(|| ext.to_owned(), |t| t.ext.clone());
        let sender = self.sender(&c, ext, &to);
        Handled::Later(self.deliver(&targets, json!({"type": kind, "msgId": id, "message": message, "sender": sender})))
    }

    /// A native messaging host's message for its port.
    pub fn native_message(&mut self, port: &str, message: Value) -> Vec<Effect> {
        let Some(p) = self.ports.get(port).filter(|p| p.native) else { return vec![] };
        let opener = p.opener.clone();
        self.deliver(&[opener], json!({"type": "portMessage", "portId": port, "message": message}))
    }

    /// A native messaging host is gone. (Not after its port closed: nobody's left to tell.)
    pub fn native_closed(&mut self, port: &str, error: Option<String>) -> Vec<Effect> {
        let Some(p) = self.ports.get(port).filter(|p| p.native) else { return vec![] };
        let opener = p.opener.clone();
        self.ports.remove(port);
        self.deliver(&[opener], json!({"type": "portDisconnect", "portId": port, "error": error}))
    }

    fn port_disconnect_from(&mut self, port: &str, from: &str, error: Option<String>) -> Vec<Effect> {
        let Some(p) = self.ports.get_mut(port) else { return vec![] };
        log::debug!("port {port}: disconnect from {from} (opener {}, others {:?})", p.opener, p.others);
        let payload = json!({"type": "portDisconnect", "portId": port, "error": error});
        // (Only an end of the port closes it, or leaves it.)
        if p.opener != from && !p.others.iter().any(|o| o == from) {
            return vec![];
        }
        if p.native {
            self.ports.remove(port);
            return vec![Effect::Native(NativeOp::Close { port: port.to_owned() })];
        }
        if p.opener == from {
            let others = p.others.clone();
            self.ports.remove(port);
            return self.deliver(&others, payload);
        }
        p.others.retain(|o| o != from);
        if p.others.is_empty() {
            let opener = p.opener.clone();
            self.ports.remove(port);
            return self.deliver(&[opener], payload);
        }
        vec![]
    }

    // ------------------------------------------------------------------
    // Toolbar actions
    // ------------------------------------------------------------------

    fn action_map(&mut self, ns: &str) -> &mut HashMap<String, Actions> {
        match ns {
            "pageAction" => &mut self.page_actions,
            "sidebarAction" => &mut self.sidebars,
            _ => &mut self.actions,
        }
    }

    fn action_set(&mut self, ns: &str, ext: &str, details: &Value, f: impl FnOnce(&mut ActionState, &Value)) -> Vec<Effect> {
        let tab = details.get("tabId").and_then(Value::as_i64);
        let a = self.action_map(ns).entry(ext.to_owned()).or_default();
        let st = match tab {
            Some(t) => a.per_tab.entry(t).or_default(),
            None => &mut a.global,
        };
        f(st, details);
        vec![Effect::Changed("actions".into())]
    }

    fn action_state(&self, ns: &str, ext: &Extension, tab: Option<i64>) -> ActionState {
        let man = match ns {
            "pageAction" => ext.manifest.page_action.as_ref(),
            "sidebarAction" => ext.manifest.sidebar_action.as_ref(),
            _ => ext.manifest.action.as_ref(),
        };
        let base = ActionState {
            title: Some(man.map(|m| m.default_title.clone()).filter(|t| !t.is_empty()).unwrap_or_else(|| ext.manifest.name.clone())),
            popup: Some(man.map(|m| m.default_popup.clone()).unwrap_or_default()),
            badge_text: Some(String::new()),
            badge_bg: Some("#d92626".into()),
            badge_fg: Some("#ffffff".into()),
            icon: man
                .and_then(|m| super::manifest::Manifest::icon_for(&m.default_icon, 32))
                .or_else(|| super::manifest::Manifest::icon_for(&ext.manifest.icons, 32))
                .map(|p| ext.url(&p)),
            enabled: Some(true),
            shown: Some(
                ns != "pageAction"
                    || man.is_some_and(|m| {
                        !m.show_matches.is_empty()
                            && tab
                                .and_then(|t| self.tabs.get(&t).or_else(|| self.private_tabs.get(&t)))
                                .is_some_and(|t| MatchSet::parse(m.show_matches.iter().map(String::as_str)).matches(t["url"].as_str().unwrap_or("")))
                    }),
            ),
        };
        let map = match ns {
            "pageAction" => &self.page_actions,
            "sidebarAction" => &self.sidebars,
            _ => &self.actions,
        };
        let Some(a) = map.get(&ext.info.id) else { return base };
        let g = base.merged(Some(&a.global));
        g.merged(tab.map(|t| a.of_tab(t)).as_ref())
    }

    /// Toolbar buttons for the active tab, for the GUI.
    /// (`in_private`, here and below: for a private window, so only what
    /// extensions allowed there offer.)
    pub fn toolbar_json(&self, tab: i64, in_private: bool) -> Value {
        let tab = (tab >= 0).then_some(tab);
        let mut out = vec![];
        for e in self.running().filter(|e| !in_private || e.runs_in_private()) {
            for (ns, has) in [("browserAction", e.manifest.action.is_some()), ("pageAction", e.manifest.page_action.is_some())] {
                if !has {
                    continue;
                }
                let s = self.action_state(ns, e, tab);
                if ns == "pageAction" && s.shown != Some(true) {
                    continue;
                }
                out.push(json!({
                    "ext": e.info.id, "kind": ns, "name": e.manifest.name,
                    "title": s.title, "popup": s.popup.filter(|p| !p.is_empty()).map(|p| if p.contains("://") { p } else { e.url(&p) }),
                    "badgeText": s.badge_text, "badgeBg": s.badge_bg, "badgeFg": s.badge_fg,
                    "icon": s.icon, "enabled": s.enabled,
                }));
            }
        }
        Value::Array(out)
    }

    pub fn sidebars_json(&self, in_private: bool) -> Value {
        Value::Array(
            self.running()
                .filter(|e| !in_private || e.runs_in_private())
                .filter(|e| e.manifest.sidebar_action.is_some())
                .map(|e| {
                    let s = self.action_state("sidebarAction", e, None);
                    json!({"ext": e.info.id, "title": s.title, "icon": s.icon, "panel": s.popup.map(|p| if p.contains("://") { p } else { e.url(&p) })})
                })
                .collect(),
        )
    }

    /// The user clicked an extension's toolbar button without a popup.
    pub fn action_clicked(&mut self, ext: &str, kind: &str, tab_id: i64) -> Vec<Effect> {
        if self.private_tab_hidden_from(ext, tab_id) {
            return vec![];
        }
        self.with_private_view(ext, |rt| rt.action_clicked_inner(ext, kind, tab_id))
    }

    fn action_clicked_inner(&mut self, ext: &str, kind: &str, tab_id: i64) -> Vec<Effect> {
        self.grant_active_tab(ext, tab_id);
        let Some(tab) = self.tabs.get(&tab_id).cloned() else { return vec![] };
        let Some(e) = self.registry.get(ext) else { return vec![] };
        let t = self.tab_for(e, &tab);
        let mut fx = self.fire(ext, &format!("{kind}.onClicked"), json!([t, {"button": 0, "modifiers": []}]), false);
        if kind == "browserAction" {
            fx.extend(self.fire(ext, "action.onClicked", json!([t, {"button": 0, "modifiers": []}]), false));
        }
        fx
    }

    // ------------------------------------------------------------------
    // Context menus
    // ------------------------------------------------------------------

    /// Menu entries matching a context-menu invocation.
    /// `info`: {contexts: [...], pageUrl, linkUrl, srcUrl, frameUrl, selectionText, editable, mediaType}
    pub fn menus_json(&self, info: &Value) -> Value {
        let contexts: Vec<String> = info["contexts"].as_array().map(|a| a.iter().filter_map(|c| c.as_str().map(str::to_owned)).collect()).unwrap_or_default();
        let page_url = info["pageUrl"].as_str().unwrap_or_default();
        let targets: Vec<&str> = [&info["linkUrl"], &info["srcUrl"]].into_iter().filter_map(Value::as_str).filter(|t| !t.is_empty()).collect();
        let visible = |m: &MenuItem| -> bool {
            if !m.visible {
                return false;
            }
            let ctx_ok = m.contexts.iter().any(|c| c == "all" || contexts.contains(c) || (c == "page" && contexts.len() == 1 && contexts[0] == "page"));
            let doc_ok = m.document_patterns.as_ref().map(|p| p.matches(page_url)).unwrap_or(true);
            let tgt_ok = m.target_patterns.as_ref().map(|p| targets.iter().any(|t| p.matches(t))).unwrap_or(true);
            ctx_ok && doc_ok && tgt_ok
        };
        let in_private = info["incognito"] == true;
        let mut out = vec![];
        for e in self.running().filter(|e| !in_private || e.runs_in_private()) {
            let items: Vec<&MenuItem> = self.menus.iter().filter(|m| m.ext == e.info.id).collect();
            fn build(items: &[&MenuItem], parent: Option<&str>, visible: &dyn Fn(&MenuItem) -> bool, sel: &str) -> Vec<Value> {
                items
                    .iter()
                    .filter(|m| m.parent.as_deref() == parent && visible(m))
                    .map(|m| {
                        // (The extension's icon marks its one entry in the menu, not each of that entry's.)
                        json!({
                            "id": m.id, "ext": m.ext, "type": m.kind, "checked": m.checked, "enabled": m.enabled, "icon": if parent.is_none() && items.iter().filter(|o| o.parent.is_none() && visible(o)).count() == 1 { json!(m.icon) } else { Value::Null },
                            "title": m.title.replace("%s", &sel.chars().take(40).collect::<String>()),
                            "children": build(items, Some(&m.id), visible, sel),
                        })
                    })
                    .collect()
            }
            let sel = info["selectionText"].as_str().unwrap_or_default();
            let top = build(&items, None, &visible, sel);
            if top.is_empty() {
                continue;
            }
            // Firefox groups multiple top-level items under the extension name.
            if top.len() > 1 {
                out.push(
                    json!({"id": "", "ext": e.info.id, "type": "normal", "enabled": true, "title": e.manifest.name, "icon": e.icon_url(16), "children": top}),
                );
            } else {
                out.extend(top);
            }
        }
        Value::Array(out)
    }

    pub fn menu_clicked(&mut self, ext: &str, item: &str, info: &Value, tab_id: i64) -> Vec<Effect> {
        if self.private_tab_hidden_from(ext, tab_id) {
            return vec![];
        }
        self.with_private_view(ext, |rt| rt.menu_clicked_inner(ext, item, info, tab_id))
    }

    fn menu_clicked_inner(&mut self, ext: &str, item: &str, info: &Value, tab_id: i64) -> Vec<Effect> {
        self.grant_active_tab(ext, tab_id);
        let Some(m) = self.menus.iter_mut().find(|m| m.ext == ext && m.id == item) else { return vec![] };
        let mut was_checked = None;
        if m.kind == "checkbox" {
            was_checked = Some(m.checked);
            m.checked = !m.checked;
        }
        if m.kind == "radio" {
            was_checked = Some(m.checked);
            self.choose_radio(ext, item);
        }
        let mut data = info.clone();
        data["menuItemId"] = item.into();
        if let Some(p) = self.menus.iter().find(|m| m.ext == ext && m.id == item).and_then(|m| m.parent.clone()) {
            data["parentMenuItemId"] = p.into();
        }
        if let Some(w) = was_checked {
            data["wasChecked"] = w.into();
            data["checked"] = self.menus.iter().find(|m| m.ext == ext && m.id == item).map(|m| m.checked).into();
        }
        data["modifiers"] = json!([]);
        data["button"] = json!(0);
        let tab = self.tabs.get(&tab_id).cloned();
        let tab = match (tab, self.registry.get(ext)) {
            (Some(t), Some(e)) => self.tab_for(e, &t),
            _ => Value::Null,
        };
        let mut fx = self.fire(ext, "menus.onClicked", json!([data, tab]), false);
        fx.extend(self.fire(ext, "contextMenus.onClicked", json!([data, tab]), false));
        fx
    }

    /// That entry is the one chosen among the radio entries beside it.
    fn choose_radio(&mut self, ext: &str, item: &str) {
        let Some(parent) = self.menus.iter().find(|m| m.ext == ext && m.id == item && m.kind == "radio").map(|m| m.parent.clone()) else { return };
        for o in self.menus.iter_mut().filter(|o| o.ext == ext && o.kind == "radio" && o.parent == parent) {
            o.checked = o.id == item;
        }
    }

    pub fn command(&mut self, ext: &str, name: &str, tab_id: i64) -> Vec<Effect> {
        if self.private_tab_hidden_from(ext, tab_id) {
            return vec![];
        }
        self.grant_active_tab(ext, tab_id);
        let tab = self.tabs.get(&tab_id).or_else(|| self.private_tabs.get(&tab_id).filter(|_| self.runs_in_private(ext)));
        let tab = tab.zip(self.registry.get(ext)).map_or(Value::Null, |(t, e)| self.tab_for(e, t));
        self.fire(ext, "commands.onCommand", json!([name, tab]), false)
    }

    pub fn commands_json(&self, in_private: bool) -> Value {
        Value::Array(
            self.running()
                .filter(|e| !in_private || e.runs_in_private())
                .flat_map(|e| {
                    e.manifest
                        .commands
                        .iter()
                        .filter(|c| !c.shortcut.is_empty())
                        .map(move |c| json!({"ext": e.info.id, "name": c.name, "shortcut": c.shortcut, "description": c.description}))
                })
                .collect(),
        )
    }

    // ------------------------------------------------------------------
    // Network hooks (called synchronously from the request interceptor)
    // ------------------------------------------------------------------

    /// Whether `ext_id` may have Kite fetch `url` for it (`_.fetch`: one of its pages
    /// reading across origins): the web, on one of its hosts. Asked again for each
    /// address a fetch is sent on to.
    pub fn may_fetch(&self, ext_id: &str, url: &str) -> bool {
        (url.starts_with("http://") || url.starts_with("https://"))
            && self.registry.get(ext_id).is_some_and(|e| MatchSet::parse(e.host_patterns().iter().map(String::as_str)).matches(url))
    }

    /// Whether `ext_id` may send a request to `to` (see [`redirect_target_allowed`]).
    pub fn redirect_allowed(&self, ext_id: &str, to: &str, page_load: bool) -> bool {
        self.registry.get(ext_id).is_some_and(|e| redirect_target_allowed(e, to, page_load))
    }

    /// `page`: the address of the page the request is for (the tab's).
    pub fn dnr_check(&self, url: &str, page: &str, initiator: &str, method: &str, qt_type: &str, in_private: bool) -> dnr::Outcome {
        if self.dnr.is_empty() || !self.on {
            return dnr::Outcome::None;
        }
        let req = dnr::Request::new(url, if initiator.is_empty() { page } else { initiator }, method, qt_type).on_page(page);
        dnr::combine(
            self.dnr
                .iter()
                .filter_map(|(id, set)| {
                    Some((self.registry.get(id).filter(|e| e.info.enabled && (!in_private || e.runs_in_private()) && has_dnr_permission(e))?, set))
                })
                .map(|(e, set)| match set.evaluate(&req) {
                    // Blocking and upgrading need no more; redirecting or
                    // changing headers needs the request's host (Chrome's rule).
                    o @ (dnr::Outcome::Redirect(_) | dnr::Outcome::Headers(_)) if !dnr_may_modify(e, url, &o) => dnr::Outcome::None,
                    dnr::Outcome::Redirect(to) if !redirect_target_allowed(e, &to, qt_type == "mainFrame") => {
                        log::warn!(
                            "{}: a rule's redirect of {url} to {} is not followed: not an address an extension may send a request to",
                            e.info.id,
                            &to[..to.floor_char_boundary(80)]
                        );
                        dnr::Outcome::None
                    }
                    o => o,
                }),
        )
    }

    /// Fire webRequest events for a request. Non-blocking listeners get
    /// them as events; the returned extensions have blocking
    /// `onBeforeRequest` listeners for it and must be asked through
    /// [`Runtime::blocking`] (outside the runtime lock).
    ///
    /// `owner`: the request is an extension's own (made by one of its pages,
    /// or inside one), given by [`Runtime::request_owner`]. Only that
    /// extension hears of it, as in Firefox: to another, it would give away
    /// what the first one's pages ask for and where.
    pub fn web_request(&mut self, details: &Value, in_private: bool, owner: Option<&str>) -> (Vec<Effect>, Vec<String>) {
        if self.web_request.is_empty() {
            return (vec![], vec![]);
        }
        let url = details["url"].as_str().unwrap_or_default();
        let ty = details["type"].as_str().unwrap_or_default();
        let tab = details["tabId"].as_i64();
        let mut fx = vec![];
        let mut ask = vec![];
        for (ext, listeners) in &self.web_request {
            let Some(e) = self.registry.get(ext) else { continue };
            if !e.info.enabled || (in_private && !e.runs_in_private()) {
                continue;
            }
            if owner.is_some_and(|o| o != ext) {
                continue;
            }
            let hosts = MatchSet::parse(e.host_patterns().iter().map(String::as_str));
            if !hosts.matches(url) {
                continue;
            }
            let matching = listeners
                .iter()
                .filter(|l| l.urls.matches(url) && (l.types.is_empty() || l.types.iter().any(|t| t == ty)) && l.tab_id.map(|t| Some(t) == tab).unwrap_or(true));
            let mut events: Vec<&str> = vec![];
            for l in matching {
                if !l.blocking {
                    events.push(l.event.as_str());
                } else if l.event == "onBeforeRequest" && !ask.contains(ext) {
                    ask.push(ext.clone());
                }
            }
            events.sort();
            events.dedup();
            for ev in events {
                fx.extend(self.fire(ext, &format!("webRequest.{ev}"), json!([details]), false));
            }
        }
        (fx, ask)
    }

    /// The extension a request belongs to, if it is one's own: made by one of
    /// its pages (`initiator`) or inside one (`first_party`). `Some("")` for
    /// an extension page that is no longer anyone's.
    pub fn request_owner(&self, initiator: &str, first_party: &str) -> Option<String> {
        let prefix = format!("{}:", super::SCHEME);
        let of = |u: &str| {
            u.starts_with(&prefix).then(|| self.registry.extensions.iter().find(|e| own_document(e, u)).map(|e| e.info.id.clone()).unwrap_or_default())
        };
        of(initiator).or_else(|| of(first_party))
    }

    /// May tabs start loading? Extensions that can block requests
    /// (`webRequestBlocking`) get to finish starting up first, like Firefox
    /// holding network requests until e.g. uBlock Origin's filters are
    /// loaded. Ready means: answered the [`BlockingHub`] probe, or the
    /// background page is up without any blocking listener.
    pub fn network_ready(&self) -> bool {
        self.running().all(|e| {
            let id = &e.info.id;
            !e.has_permission("webRequestBlocking")
                || e.manifest.background.is_none()
                || self.blocking.is_ready(id)
                || (self.ready.contains_key(id) && !self.web_request.get(id).is_some_and(|v| v.iter().any(|l| l.blocking)))
        })
    }

    /// Name of an enabled extension that blocks content itself (uBlock
    /// Origin, AdGuard, uBO Lite, ...), if any. Kite's built-in blocker
    /// stands down while one is active, so pages aren't filtered twice.
    ///
    /// A content blocker either has a blocking `onBeforeRequest` listener
    /// for all web URLs, or a large declarativeNetRequest ruleset.
    pub fn content_blocker(&self) -> Option<&str> {
        self.content_blocker_for(false)
    }

    /// (`in_private`: for a private window, where the built-in blocker works
    /// unless the extension is allowed there too.)
    pub fn content_blocker_for(&self, in_private: bool) -> Option<&str> {
        const PROBES: [&str; 2] = ["https://kite.invalid/ad.js", "http://kite.invalid/ad.js"];
        const MIN_DNR_RULES: usize = 1000;
        self.running().filter(|e| !in_private || e.runs_in_private()).find_map(|e| {
            let id = &e.info.id;
            let listens = self.web_request.get(id).is_some_and(|v| {
                v.iter().any(|l| l.blocking && l.event == "onBeforeRequest" && l.tab_id.is_none() && PROBES.iter().all(|u| l.urls.matches(u)))
            });
            let rules = self.dnr.get(id).map_or(0, |s| s.static_rules.len() + s.dynamic_rules.len());
            (listens || rules >= MIN_DNR_RULES).then_some(e.manifest.name.as_str())
        })
    }

    /// Does any extension listen for requests, or have rules for them?
    pub fn judges_requests(&self) -> bool {
        // (There is a set for each extension, most without a rule.)
        !self.web_request.is_empty() || self.dnr.values().any(|set| !set.is_empty())
    }

    pub fn has_web_request_listeners(&self) -> bool {
        !self.web_request.is_empty()
    }

    // ------------------------------------------------------------------
    // The API dispatcher
    // ------------------------------------------------------------------

    fn ui(&self, origin: &Origin, ctx: &str, call_id: i64, ext: &str, method: &str, args: Value) -> Handled {
        Handled::Later(vec![Effect::Ui { view: origin.view.clone(), ctx: ctx.into(), call_id, ext: ext.into(), method: method.into(), args }])
    }

    fn require(&self, e: &Extension, perm: &str) -> Result<(), String> {
        if e.has_permission(perm) {
            Ok(())
        } else {
            Err(format!("Missing \"{perm}\" permission"))
        }
    }

    /// The tab a call is about: the one it names, or without one the caller's
    /// own, or the active tab. (A negative id names no tab, `TAB_ID_NONE`: that
    /// is refused as in Firefox, not taken for "the active one". An add-on that
    /// sends a request's tab elsewhere would send whatever tab is in front.)
    fn resolve_tab(&self, origin: &Origin, ctx: &str, tab: Option<i64>) -> Result<i64, String> {
        if let Some(t) = tab {
            return if self.tabs.contains_key(&t) { Ok(t) } else { Err(format!("Invalid tab ID: {t}")) };
        }
        if let Some(c) = self.ctxs.get(ctx) {
            if c.tab_id >= 0 && !matches!(c.kind.as_str(), "popup" | "sidebar" | "background") {
                return Ok(c.tab_id);
            }
        }
        let wid = if origin.window_id >= 0 { origin.window_id } else { self.last_focused_window() };
        self.tabs
            .values()
            .find(|t| t["active"] == true && t["windowId"].as_i64() == Some(wid))
            .or_else(|| self.tabs.values().find(|t| t["active"] == true))
            .and_then(|t| t["id"].as_i64())
            .ok_or_else(|| "No active tab".into())
    }

    /// The address an extension wants shown: whole, or from the page of its that asks (as in
    /// Firefox); an error for one it may not open.
    fn tab_url(&self, e: &Extension, ctx: &str, given: &str) -> Result<String, String> {
        let base = e.base_url();
        // (Its background scripts are at its root, whatever page Kite has them in.)
        let is_its_page = |url: &&str| url.strip_prefix(&base).is_some_and(|path| path != super::scripts::BACKGROUND_PAGE);
        let from = self.ctxs.get(ctx).map(|c| c.url.as_str()).filter(is_its_page).unwrap_or(&base);
        let url = url::Url::parse(from).and_then(|from| from.join(given)).map_err(|_| format!("Illegal URL: {given}"))?.to_string();
        if tab_url_allowed(e, &url) {
            Ok(url)
        } else {
            Err(format!("Illegal URL: {url}"))
        }
    }

    /// JS run inside the extension's content world in a tab: the API shim
    /// prelude (so `browser` exists there) followed by `code`.
    fn world_code(&self, ext: &Extension, tab: i64, code: &str) -> String {
        let in_private = self.tabs.get(&tab).is_some_and(|t| t["incognito"] == true);
        format!("{}\n;{}", super::scripts::content_prelude(ext, self.token_of(&ext.info.id).unwrap_or(""), in_private), code)
    }

    fn read_ext_files(ext: &Extension, files: &[Value]) -> Result<Vec<String>, String> {
        files
            .iter()
            .filter_map(Value::as_str)
            .map(|f| ext.resolve(f).and_then(|p| std::fs::read_to_string(p).ok()).ok_or_else(|| format!("Unable to load file {f}")))
            .collect()
    }

    fn css_code(css: &str, key: &str, remove: bool) -> String {
        let key = serde_json::to_string(key).unwrap_or_default();
        if remove {
            format!("(function(){{for(const s of document.querySelectorAll('style[data-kite-css]'))if(s.dataset.kiteCss==={key})s.remove();}})();")
        } else {
            format!(
                "(function(){{const s=document.createElement('style');s.dataset.kiteCss={key};s.textContent={};(document.head||document.documentElement).appendChild(s);}})();",
                serde_json::to_string(css).unwrap_or_default()
            )
        }
    }

    fn dispatch(&mut self, origin: &Origin, ext_id: &str, ctx: &str, method: &str, args: &[Value], call_id: i64) -> Handled {
        // (Checked before a call is first taken; one queued while the background page
        // loaded may come after the extension was removed.)
        let Some(ext) = self.registry.get(ext_id).cloned() else {
            return Handled::Now(Err("The extension is no longer installed".into()));
        };
        let e = &ext;
        let (ns, name) = method.split_once('.').unwrap_or((method, ""));
        // Aliases: Firefox `menus` == `contextMenus`, MV3 `action` == `browserAction`.
        let ns = match ns {
            "contextMenus" => "menus",
            "action" => "browserAction",
            n => n,
        };
        macro_rules! now {
            ($e:expr) => {
                Handled::Now($e)
            };
        }
        // What an extension only has with a permission for it (in Firefox the API isn't
        // there without). The other calls check theirs where they are handled.
        if let Some(permissions) = namespace_permissions(ns) {
            if !permissions.iter().any(|p| e.has_permission(p)) {
                return now!(Err(format!("Missing \"{}\" permission", permissions[0])));
            }
        }
        match (ns, name) {
            // ---------------- internal ----------------
            // A context started (true) or stopped listening to an event of
            // LISTENED_EVENTS, or COMMITTED.
            ("_", "listen") => {
                let ev = arg_str(args, 0).to_owned();
                let on = arg(args, 1).as_bool().unwrap_or(false);
                let set = match self.ctxs.get_mut(ctx) {
                    Some(c) => &mut c.listens,
                    None => self.early_listens.entry(ctx.into()).or_default(),
                };
                if on {
                    set.insert(ev);
                } else {
                    set.remove(&ev);
                }
                now!(Ok(Value::Null))
            }
            // A page of the extension's begins to hear that a page is there (`hold`),
            ("_", "hears") => {
                let names = self.dynamic_names(ext_id);
                if let Some(held) = self.held.get_mut(&arg(args, 0).as_u64().unwrap_or(0)).filter(|held| held.by.contains(ctx)) {
                    held.had.entry(ext_id.into()).or_insert(names);
                }
                now!(Ok(Value::Null))
            }
            // and has.
            ("_", "heard") => {
                let number = arg(args, 0).as_u64().unwrap_or(0);
                Handled::With(Ok(Value::Null), self.heard(number, ctx).into_iter().collect())
            }
            ("_", "register") => {
                let info = arg(args, 0);
                log::debug!("context {ctx} registered: {} in {} (tab {}, frame {})", info["kind"], origin.view, origin.tab_id, info["frameId"]);
                // (A content script is one whatever it calls itself: `from_content`.)
                let kind = if self.from_content(origin, ext_id) { "content".to_owned() } else { info["kind"].as_str().unwrap_or("content").to_owned() };
                let url = context_url(info["url"].as_str().unwrap_or_default(), &origin.document, kind == "content");
                let frame_id = info["frameId"].as_i64().unwrap_or(0);
                let parent_frame_id = info["parentFrameId"].as_i64().unwrap_or(0);
                let committed = (kind == "content" && frame_id != 0).then(|| url.clone());
                self.ctxs.insert(
                    ctx.into(),
                    Context {
                        ext: ext_id.into(),
                        kind: kind.clone(),
                        view: origin.view.clone(),
                        tab_id: origin.tab_id,
                        window_id: origin.window_id,
                        frame_id,
                        url,
                        registered: std::time::Instant::now(),
                        left: false,
                        listens: self.early_listens.remove(ctx).unwrap_or_default(),
                    },
                );
                // (As the extension may see that tab: for a popup or sidebar it is the window's
                // current one, whatever it shows.)
                let tab = (origin.tab_id >= 0).then(|| self.tabs.get(&origin.tab_id).map(|t| self.tab_for(e, t))).flatten();
                // Neither engine says when a frame's document is there, and the page's alone is
                // told of as it loads (`navigation`). An extension with a content script in
                // the frame hears of it by that: what it then puts into the frame (by this
                // id) finds the script there. uBlock Origin brings its scriptlets so.
                let mut fx = vec![];
                if let Some(url) = committed.filter(|_| e.has_permission("webNavigation")) {
                    for event in ["onBeforeNavigate", "onCommitted"] {
                        let mut details = json!({"tabId": origin.tab_id, "url": url, "frameId": frame_id, "parentFrameId": parent_frame_id, "processId": -1, "timeStamp": now_ms()});
                        if event == "onCommitted" {
                            details["transitionType"] = "auto_subframe".into();
                            details["transitionQualifiers"] = json!([]);
                        }
                        fx.extend(self.fire(ext_id, &format!("webNavigation.{event}"), json!([details]), false));
                    }
                }
                Handled::With(Ok(json!({"tabId": origin.tab_id, "windowId": origin.window_id, "tab": tab})), fx)
            }
            ("_", "unregister") => {
                log::debug!("context {ctx} unregistered by page");
                Handled::With(Ok(Value::Null), self.unregister(ctx))
            }
            ("_", "ready") => {
                self.ready.insert(ext_id.into(), ctx.into());
                let mut fx = vec![];
                if let Some(ev) = self.pending_startup.remove(ext_id) {
                    let payload = json!({"type": "event", "name": ev["event"], "args": ev["args"]});
                    fx.extend(self.deliver(&[ctx.to_owned()], payload));
                }
                // Deliver what was sent while the background page was loading.
                for q in self.waiting_for_background.remove(ext_id).unwrap_or_default() {
                    if !self.ctxs.contains_key(&q.ctx) {
                        continue;
                    }
                    let replay = match self.dispatch(&q.origin, ext_id, &q.ctx, &q.method, &q.args, q.call_id) {
                        Handled::Now(r) => vec![Effect::Reply { view: q.origin.view.clone(), ctx: q.ctx.clone(), call_id: q.call_id, result: r }],
                        Handled::Later(e) => e,
                        Handled::With(r, mut e) => {
                            e.insert(0, Effect::Reply { view: q.origin.view.clone(), ctx: q.ctx.clone(), call_id: q.call_id, result: r });
                            e
                        }
                    };
                    fx.extend(replay);
                }
                Handled::With(Ok(Value::Null), fx)
            }
            ("_", "respond") => {
                let id = arg_i64(args, 0).unwrap_or(0) as u64;
                Handled::With(Ok(Value::Null), self.respond(id, ctx, arg(args, 1), args.get(2).and_then(Value::as_bool).unwrap_or(true)))
            }
            ("_", "portPost") => {
                let port = arg_str(args, 0);
                if self.port_waits(ext_id, ctx, &port) {
                    self.queue_for_background(ext_id, origin, ctx, method, args, call_id);
                    return now!(Ok(Value::Null));
                }
                log::debug!("port {port}: post from {ctx} (known: {})", self.ports.contains_key(&port));
                let Some(p) = self.ports.get(&port) else { return now!(Err("Attempt to postMessage on disconnected port".into())) };
                // (One of its ends: a port's name is its opener's to choose, and may be known to others.)
                if p.opener != ctx && !p.others.iter().any(|o| o == ctx) {
                    return now!(Err("Attempt to postMessage on disconnected port".into()));
                }
                if p.native {
                    if p.opener != ctx {
                        return now!(Err("Attempt to postMessage on disconnected port".into()));
                    }
                    return Handled::With(Ok(Value::Null), vec![Effect::Native(NativeOp::Post { port, message: arg(args, 1) })]);
                }
                let targets = if p.opener == ctx { p.others.clone() } else { vec![p.opener.clone()] };
                Handled::With(Ok(Value::Null), self.deliver(&targets, json!({"type": "portMessage", "portId": port, "message": arg(args, 1)})))
            }
            ("_", "portDisconnect") => {
                if self.port_waits(ext_id, ctx, &arg_str(args, 0)) {
                    self.queue_for_background(ext_id, origin, ctx, method, args, call_id);
                    return now!(Ok(Value::Null));
                }
                Handled::With(Ok(Value::Null), self.port_disconnect_from(&arg_str(args, 0), ctx, None))
            }
            ("_", "cosmetic") => now!(Ok(Value::Null)),
            // window.close() in one of the extension's pages (page_transport.js): its popup,
            // sidebar, options window or tab closes. Not what holds a page in a frame, and a
            // background page stays.
            ("_", "close") => {
                let kind = self.ctxs.get(ctx).map(|c| c.kind.clone()).unwrap_or_default();
                if !matches!(kind.as_str(), "popup" | "sidebar" | "options" | "tab") {
                    return now!(Ok(Value::Null));
                }
                self.ui(origin, ctx, call_id, ext_id, "view.close", json!({"kind": kind, "tabId": origin.tab_id}))
            }
            // Cross-origin requests from extension pages with host permission
            // (Firefox exempts these from CORS). Performed natively by the GUI layer.
            ("_", "fetch") => {
                let d = arg(args, 0);
                let url = d["url"].as_str().unwrap_or_default();
                if !(url.starts_with("http://") || url.starts_with("https://")) {
                    return now!(Err("Only http(s) URLs can be fetched".into()));
                }
                if !MatchSet::parse(e.host_patterns().iter().map(String::as_str)).matches(url) {
                    return now!(Err(format!("Missing host permission for {url}")));
                }
                self.ui(origin, ctx, call_id, ext_id, "net.fetch", d)
            }

            // ---------------- runtime ----------------
            ("runtime", "sendMessage") | ("extension", "sendMessage") => {
                let target_ext = arg_str(args, 0);
                let message = arg(args, 1);
                if !target_ext.is_empty() && target_ext != ext_id {
                    if self.from_content(origin, ext_id) {
                        return now!(Err("runtime.sendMessage to another extension isn't available to content scripts".into()));
                    }
                    // runtime.onMessageExternal of another extension
                    let targets: Vec<String> = self.ctxs.iter().filter(|(_, c)| c.ext == target_ext && c.kind != "content").map(|(k, _)| k.clone()).collect();
                    return self.send_message(origin, ctx, call_id, ext_id, targets, message, "messageExternal");
                }
                let targets = self.page_targets(ext_id, ctx);
                // The background page is the usual receiver: wait for it.
                if self.background_starting(ext_id) {
                    self.queue_for_background(ext_id, origin, ctx, method, args, call_id);
                    return Handled::Later(vec![]);
                }
                self.send_message(origin, ctx, call_id, ext_id, targets, message, "message")
            }
            ("tabs", "sendMessage") => {
                let tab = arg_i64(args, 0).unwrap_or(-1);
                let frame = args.get(2).and_then(|o| o.get("frameId")).and_then(Value::as_i64);
                let targets: Vec<String> = self
                    .ctxs
                    .iter()
                    .filter(|(k, c)| c.ext == ext_id && in_tab(c, tab, frame) && *k != ctx)
                    .map(|(k, _)| k.clone())
                    .collect();
                self.send_message(origin, ctx, call_id, ext_id, targets, arg(args, 1), "message")
            }
            ("runtime", "connect") | ("tabs", "connect") => {
                let port = arg_str(args, 0);
                let (targets, info) = if ns == "tabs" {
                    let tab = arg_i64(args, 1).unwrap_or(-1);
                    let info = arg(args, 2);
                    let frame = info.get("frameId").and_then(Value::as_i64);
                    (
                        self.ctxs
                            .iter()
                            .filter(|(k, c)| c.ext == ext_id && in_tab(c, tab, frame) && *k != ctx)
                            .map(|(k, _)| k.clone())
                            .collect::<Vec<_>>(),
                        info,
                    )
                } else {
                    let target_ext = arg_str(args, 1);
                    let te = if target_ext.is_empty() { ext_id.to_owned() } else { target_ext };
                    // (To another extension: from one of this one's pages, as its messages are.)
                    if te != ext_id && self.from_content(origin, ext_id) {
                        return now!(Err("runtime.connect to another extension isn't available to content scripts".into()));
                    }
                    let targets = self.page_targets(&te, ctx);
                    if te == ext_id && self.background_starting(ext_id) {
                        self.queue_for_background(ext_id, origin, ctx, method, args, call_id);
                        return Handled::Now(Ok(Value::Null));
                    }
                    (targets, arg(args, 2))
                };
                let Some(c) = self.ctxs.get(ctx).cloned() else { return now!(Err("context not registered".into())) };
                if targets.is_empty() {
                    let fx = self.deliver(&[ctx.to_owned()], json!({"type": "portDisconnect", "portId": port, "error": NO_RECEIVER}));
                    return Handled::With(Ok(Value::Null), fx);
                }
                // (A name already taken stays its port's: connecting under it again would
                // put this caller in place of the one that opened it.)
                if self.ports.contains_key(&port) {
                    return now!(Err("That port exists already".into()));
                }
                log::debug!("port {port}: {ctx} connected to {targets:?}");
                self.ports.insert(port.clone(), Port { opener: ctx.into(), others: targets.clone(), native: false });
                // Another extension's connection is told as that (runtime.onConnectExternal),
                // never as one of the extension's own (onConnect): what listens there takes
                // its callers for its own pages and content scripts.
                let external = self.ctxs.get(&targets[0]).is_some_and(|t| t.ext != ext_id);
                let kind = if external { "connectExternal" } else { "connect" };
                let to = self.ctxs.get(&targets[0]).map_or_else(|| ext_id.to_owned(), |t| t.ext.clone());
                let fx = self.deliver(&targets, json!({"type": kind, "portId": port, "name": info["name"].as_str().unwrap_or(""), "sender": self.sender(&c, ext_id, &to)}));
                Handled::With(Ok(Value::Null), fx)
            }
            ("runtime", "getPlatformInfo") => now!(Ok(json!({"os": "linux", "arch": std::env::consts::ARCH.replace("x86_64", "x86-64").replace("aarch64", "arm")}))),
            ("runtime", "getBrowserInfo") => now!(Ok(json!({"name": "Kite", "vendor": "KDE", "version": env!("CARGO_PKG_VERSION"), "buildID": "0"}))),
            ("runtime", "openOptionsPage") => match &e.manifest.options_page {
                Some(p) => {
                    let url = e.url(p);
                    let in_tab = e.manifest.options_open_in_tab;
                    self.ui(origin, ctx, call_id, ext_id, "openOptions", json!({"url": url, "inTab": in_tab, "name": e.manifest.name}))
                }
                None => now!(Err("No options page".into())),
            },
            ("runtime", "setUninstallURL") => {
                let u = arg_str(args, 0);
                if u.is_empty() {
                    self.uninstall_urls.remove(ext_id);
                } else if u.starts_with("http:") || u.starts_with("https:") {
                    self.uninstall_urls.insert(ext_id.into(), u);
                } else {
                    return now!(Err("Invalid URL".into()));
                }
                now!(Ok(Value::Null))
            }
            ("runtime", "reload") => {
                Handled::With(Ok(Value::Null), self.on_enabled_changed(ext_id, true))
            }
            ("runtime", "requestUpdateCheck") => now!(Ok(json!(["no_update", {}]))),
            ("runtime", "getBackgroundPage") | ("extension", "getBackgroundPage") => {
                now!(Err("getBackgroundPage() is not supported in Kite; use runtime.sendMessage".into()))
            }
            // (Content scripts have to ask their background page, as in Firefox.)
            ("runtime", "connectNative") | ("runtime", "sendNativeMessage") if self.ctxs.get(ctx).is_none_or(|c| c.kind == "content") => {
                now!(Err("Native messaging isn't available to content scripts".into()))
            }
            ("runtime", "connectNative") => {
                if let Err(err) = self.require(e, "nativeMessaging") {
                    return now!(Err(err));
                }
                let port = arg_str(args, 0);
                if self.ports.contains_key(&port) {
                    return now!(Err("That port is in use".into()));
                }
                self.ports.insert(port.clone(), Port { opener: ctx.into(), others: vec![], native: true });
                Handled::With(Ok(Value::Null), vec![Effect::Native(NativeOp::Connect { port, ext: ext_id.to_owned(), host: arg_str(args, 1) })])
            }
            ("runtime", "sendNativeMessage") => {
                if let Err(err) = self.require(e, "nativeMessaging") {
                    return now!(Err(err));
                }
                self.ui(origin, ctx, call_id, ext_id, "native.send", json!({"host": arg_str(args, 0), "message": arg(args, 1)}))
            }
            ("runtime", "getContexts") => now!(Ok(Value::Array(
                self.ctxs
                    .values()
                    .filter(|c| c.ext == ext_id && c.kind != "content")
                    .map(|c| json!({"contextType": c.kind.to_uppercase(), "documentUrl": c.url, "tabId": c.tab_id, "windowId": c.window_id, "frameId": c.frame_id, "incognito": false}))
                    .collect()
            ))),
            ("extension", "isAllowedIncognitoAccess") => now!(Ok(json!(e.runs_in_private()))),
            ("extension", "isAllowedFileSchemeAccess") => now!(Ok(json!(true))),

            // ---------------- i18n ----------------
            // (What pages are asked for too: Settings → Browsing, or the system's.)
            ("i18n", "getAcceptLanguages") => now!(Ok(json!(crate::util::page_languages(&self.shared.settings().get_str("web.languages"))))),
            ("i18n", "detectLanguage") => now!(Ok(json!({"isReliable": false, "languages": []}))),

            // ---------------- storage ----------------
            ("storage", _) => {
                let (area, op) = name.split_once('.').unwrap_or(("local", name));
                if !e.has_permission("storage") && !e.has_permission("unlimitedStorage") {
                    return now!(Err("Missing \"storage\" permission".into()));
                }
                // The session area is for the extension's pages, unless it opened it.
                let session_open = self.session_storage_open.contains(ext_id);
                if area == "session" && !session_open && self.from_content(origin, ext_id) {
                    return now!(Err("Access to storage is not allowed from this context.".into()));
                }
                let r = match op {
                    "get" => self.storage.get(ext_id, area, &arg(args, 0)).map_err(|e| e.to_string()),
                    "getBytesInUse" => self.storage.bytes_in_use(ext_id, area, &arg(args, 0)).map(|n| json!(n)).map_err(|e| e.to_string()),
                    "getKeys" => self.storage.get(ext_id, area, &Value::Null).map(|v| json!(v.as_object().map(|o| o.keys().cloned().collect::<Vec<_>>()))).map_err(|e| e.to_string()),
                    "set" | "remove" | "clear" => {
                        let changes = match op {
                            "set" => self.storage.set(ext_id, area, &arg(args, 0)),
                            "remove" => self.storage.remove(ext_id, area, &arg(args, 0)),
                            _ => self.storage.clear(ext_id, area),
                        };
                        return match changes {
                            Ok(ch) if ch.is_empty() => now!(Ok(Value::Null)),
                            Ok(ch) => {
                                let ch = Value::Object(ch);
                                // (Content scripts hear of the session area only when it's open to them.)
                                let to_content = area != "session" || session_open;
                                let mut fx = self.fire(ext_id, "storage.onChanged", json!([ch, area]), to_content);
                                fx.extend(self.fire(ext_id, &format!("storage.{area}.onChanged"), json!([ch]), to_content));
                                Handled::With(Ok(Value::Null), fx)
                            }
                            Err(err) => now!(Err(err.to_string())),
                        };
                    }
                    "setAccessLevel" => {
                        if area == "session" {
                            if arg(args, 0)["accessLevel"] == "TRUSTED_AND_UNTRUSTED_CONTEXTS" {
                                self.session_storage_open.insert(ext_id.to_owned());
                            } else {
                                self.session_storage_open.remove(ext_id);
                            }
                        }
                        Ok(Value::Null)
                    }
                    _ => Err(format!("storage.{name} is not supported")),
                };
                now!(r)
            }

            // ---------------- tabs ----------------
            ("tabs", "query") => now!(Ok(Value::Array(self.query_tabs(e, &arg(args, 0), origin)))),
            ("tabs", "get") => {
                let id = arg_i64(args, 0).unwrap_or(-1);
                now!(self.tabs.get(&id).map(|t| self.tab_for(e, t)).ok_or_else(|| format!("Invalid tab ID: {id}")))
            }
            ("tabs", "getCurrent") => {
                let c = self.ctxs.get(ctx);
                now!(Ok(c.filter(|c| c.tab_id >= 0 && c.kind == "tab").and_then(|c| self.tabs.get(&c.tab_id)).map(|t| self.tab_for(e, t)).unwrap_or(Value::Null)))
            }
            ("tabs", "create") => {
                let mut p = without_nulls(arg(args, 0));
                if let Some(u) = p["url"].as_str() {
                    p["url"] = match self.tab_url(e, ctx, u) {
                        Ok(url) => url.into(),
                        Err(err) => return now!(Err(err)),
                    };
                }
                let window = p["windowId"].as_i64().filter(|w| *w >= 0).unwrap_or_else(|| self.last_focused_window());
                let in_private = self.windows.get(&window).is_some_and(|w| w["incognito"] == true);
                match p["cookieStoreId"].as_str() {
                    Some(store) => match self.container_to_open(e, store, in_private) {
                        Ok(container) => p["container"] = container.into(),
                        Err(err) => return now!(Err(err)),
                    },
                    // (Without one, as Firefox has it: in its opener's.)
                    None => {
                        let opener = p["openerTabId"].as_i64().and_then(|t| self.tabs.get(&t)).and_then(|t| t["cookieStoreId"].as_str());
                        if let Some(container) = opener.filter(|_| !in_private).and_then(|store| identities::container_of(&self.containers(), store)) {
                            p["container"] = container.into();
                        }
                    }
                }
                // A tab that isn't loaded until it is looked at.
                if p["discarded"] == true {
                    if !p["url"].as_str().is_some_and(|u| !u.starts_with("about:")) {
                        return now!(Err("Cannot create a discarded new tab or \"about\" urls.".into()));
                    }
                    p["active"] = false.into();
                }
                self.ui(origin, ctx, call_id, ext_id, "tabs.create", p)
            }
            ("tabs", "update") => {
                let (tab, mut props) = if args.len() >= 2 { (arg_i64(args, 0), arg(args, 1)) } else { (None, arg(args, 0)) };
                props = without_nulls(props);
                let tab = match self.resolve_tab(origin, ctx, tab) {
                    Ok(t) => t,
                    Err(err) => return now!(Err(err)),
                };
                if let Some(u) = props["url"].as_str() {
                    let abs = if u.contains(':') { u.to_owned() } else { e.url(u) };
                    if !tab_url_allowed(e, &abs) {
                        return now!(Err(format!("Illegal URL: {abs}")));
                    }
                    props["url"] = abs.into();
                }
                self.ui(origin, ctx, call_id, ext_id, "tabs.update", json!({"tabId": tab, "props": props}))
            }
            ("tabs", "remove") => {
                let ids: Vec<Value> = match arg(args, 0) {
                    Value::Array(a) => a,
                    v => vec![v],
                };
                self.ui(origin, ctx, call_id, ext_id, "tabs.remove", json!({"tabIds": ids}))
            }
            ("tabs", "reload") | ("tabs", "goBack") | ("tabs", "goForward") | ("tabs", "duplicate") | ("tabs", "discard") | ("tabs", "getZoom") | ("tabs", "print") | ("tabs", "saveAsPDF") | ("tabs", "toggleReaderMode") => {
                let tab = match self.resolve_tab(origin, ctx, arg_i64(args, 0)) {
                    Ok(t) => t,
                    Err(err) => return now!(Err(err)),
                };
                self.ui(origin, ctx, call_id, ext_id, method, json!({"tabId": tab, "props": arg(args, 1)}))
            }
            ("tabs", "setZoom") => {
                let (tab, z) = if args.len() >= 2 { (arg_i64(args, 0), arg(args, 1)) } else { (None, arg(args, 0)) };
                match self.resolve_tab(origin, ctx, tab) {
                    Ok(t) => self.ui(origin, ctx, call_id, ext_id, "tabs.setZoom", json!({"tabId": t, "zoom": z})),
                    Err(err) => now!(Err(err)),
                }
            }
            ("tabs", "getZoomSettings") => now!(Ok(json!({"mode": "automatic", "scope": "per-origin", "defaultZoomFactor": 1.0}))),
            ("tabs", "setZoomSettings") => now!(Ok(Value::Null)),
            ("tabs", "move") => {
                let ids: Vec<Value> = match arg(args, 0) {
                    Value::Array(a) => a,
                    v => vec![v],
                };
                self.ui(origin, ctx, call_id, ext_id, "tabs.move", json!({"tabIds": ids, "props": arg(args, 1)}))
            }
            ("tabs", "highlight") => {
                let p = arg(args, 0);
                let first = match &p["tabs"] {
                    Value::Array(a) => a.first().and_then(Value::as_i64),
                    v => v.as_i64(),
                };
                let wid = p["windowId"].as_i64().filter(|w| *w >= 0).unwrap_or_else(|| if origin.window_id >= 0 { origin.window_id } else { self.last_focused_window() });
                let tab = first.and_then(|idx| self.tabs.values().find(|t| t["index"].as_i64() == Some(idx) && t["windowId"].as_i64() == Some(wid)).and_then(|t| t["id"].as_i64()));
                match tab {
                    Some(t) => self.ui(origin, ctx, call_id, ext_id, "tabs.update", json!({"tabId": t, "props": {"active": true}})),
                    None => now!(Err("No tab at index".into())),
                }
            }
            ("tabs", "captureVisibleTab") | ("tabs", "captureTab") => {
                let tab = match arg_i64(args, 0) {
                    Some(window) if name == "captureVisibleTab" && window >= 0 => {
                        let shown = self.tabs.values().find(|t| t["active"] == true && t["windowId"].as_i64() == Some(window));
                        match shown.and_then(|t| t["id"].as_i64()) {
                            Some(tab) => Some(tab),
                            None => return now!(Err(format!("Invalid window ID: {window}"))),
                        }
                    }
                    given => given.filter(|_| name == "captureTab"),
                };
                match self.resolve_tab(origin, ctx, tab) {
                    // Firefox: <all_urls>, or activeTab on the tab.
                    Ok(t) if !(e.host_patterns().iter().any(|p| p == "<all_urls>") || self.active_granted(e, t, self.tabs.get(&t).and_then(|x| x["url"].as_str()).unwrap_or_default())) => {
                        now!(Err("Missing activeTab permission".into()))
                    }
                    Ok(t) => {
                        let opts = if name == "captureTab" { arg(args, 1) } else { args.iter().find(|a| a.is_object()).cloned().unwrap_or(Value::Null) };
                        // Allowed by activeTab, it is for the page that was checked: the tab
                        // may only be on its way there, still showing another (`checkedUrl`).
                        let checked = if e.host_patterns().iter().any(|p| p == "<all_urls>") { Value::Null } else { json!(self.tabs.get(&t).and_then(|x| x["url"].as_str()).unwrap_or_default()) };
                        self.ui(origin, ctx, call_id, ext_id, "tabs.capture", json!({"tabId": t, "options": opts, "checkedUrl": checked}))
                    }
                    Err(err) => now!(Err(err)),
                }
            }
            ("tabs", "detectLanguage") => now!(Ok(json!("und"))),
            ("tabs", "executeScript") | ("tabs", "insertCSS") | ("tabs", "removeCSS") => {
                let (tab, details) = if args.len() >= 2 { (arg_i64(args, 0), arg(args, 1)) } else { (None, arg(args, 0)) };
                let tab = match self.resolve_tab(origin, ctx, tab) {
                    Ok(t) => t,
                    Err(err) => return now!(Err(err)),
                };
                let (page, url) = self.page_to_inject(ext_id, tab);
                let frames = match self.frames_aimed_at(e, tab, details["frameId"].as_i64().as_slice(), &details["allFrames"], details["matchAboutBlank"] == true) {
                    Ok(frames) => frames,
                    Err(err) => return now!(Err(err)),
                };
                // (For frames each is looked at.)
                if frames.is_null() && !self.can_inject(e, tab, &url) {
                    return now!(Err("Missing host permission for the tab".into()));
                }
                let src = if let Some(f) = details["file"].as_str() {
                    match Self::read_ext_files(e, &[json!(f)]) {
                        Ok(v) => v.join("\n"),
                        Err(err) => return now!(Err(err)),
                    }
                } else {
                    details["code"].as_str().unwrap_or_default().to_owned()
                };
                // uBO's scriptlets must run in the page's world (see compat).
                if name == "executeScript" {
                    if let Some(inj) = super::compat::split_main_world_injector(&src) {
                        let Some(world) = self.world_of(ext_id) else { return now!(Err(NO_WORLD.into())) };
                        let isolated = self.world_code(e, tab, &inj.isolated);
                        return self.ui(origin, ctx, call_id, ext_id, "tabs.runInWorld", json!({"tabId": tab, "world": 0, "ownWorld": world, "code": inj.main, "isolated": isolated, "wrapResult": true, "frames": frames, "page": page, "checkedUrl": url}));
                    }
                }
                let code = match name {
                    "executeScript" => self.world_code(e, tab, &src),
                    _ => Self::css_code(&src, &src, name == "removeCSS"),
                };
                let Some(world) = self.world_of(ext_id) else { return now!(Err(NO_WORLD.into())) };
                self.ui(origin, ctx, call_id, ext_id, "tabs.runInWorld", json!({"tabId": tab, "world": world, "ownWorld": world, "code": code, "wrapResult": name == "executeScript", "frames": frames, "page": page, "checkedUrl": url}))
            }

            // ---------------- scripting (MV3) ----------------
            ("scripting", "executeScript") | ("scripting", "insertCSS") | ("scripting", "removeCSS") => {
                let d = arg(args, 0);
                let tab = d["target"]["tabId"].as_i64().unwrap_or(-1);
                let (page, url) = self.page_to_inject(ext_id, tab);
                if !self.tabs.contains_key(&tab) {
                    return now!(Err(format!("Invalid tab ID: {tab}")));
                }
                let ids: Vec<i64> = d["target"]["frameIds"].as_array().map(|ids| ids.iter().filter_map(Value::as_i64).collect()).unwrap_or_default();
                let frames = match self.frames_aimed_at(e, tab, &ids, &d["target"]["allFrames"], true) {
                    Ok(frames) => frames,
                    Err(err) => return now!(Err(err)),
                };
                if frames.is_null() && !self.can_inject(e, tab, &url) {
                    return now!(Err("Missing host permission for the tab".into()));
                }
                let files: Vec<Value> = d["files"].as_array().cloned().unwrap_or_default();
                let file_src = match Self::read_ext_files(e, &files) {
                    Ok(v) => v.join("\n"),
                    Err(err) => return now!(Err(err)),
                };
                let Some(own_world) = self.world_of(ext_id) else { return now!(Err(NO_WORLD.into())) };
                let (code, world) = if name == "executeScript" {
                    let body = if let Some(func) = d["func"].as_str() {
                        format!("({func})(...{})", serde_json::to_string(&d["args"].as_array().cloned().unwrap_or_default()).unwrap_or_default())
                    } else {
                        file_src
                    };
                    if d["world"] == "MAIN" {
                        (body, 0)
                    } else {
                        (self.world_code(e, tab, &body), own_world)
                    }
                } else {
                    let css = d["css"].as_str().map(str::to_owned).unwrap_or(file_src);
                    (Self::css_code(&css, &css, name == "removeCSS"), own_world)
                };
                self.ui(origin, ctx, call_id, ext_id, "tabs.runInWorld", json!({"tabId": tab, "world": world, "ownWorld": own_world, "code": code, "wrapResult": name == "executeScript", "scripting": true, "frames": frames, "page": page, "checkedUrl": url}))
            }
            ("scripting", "registerContentScripts") | ("contentScripts", "register") => {
                let list = if ns == "contentScripts" { vec![arg(args, 0)] } else { arg(args, 0).as_array().cloned().unwrap_or_default() };
                if ns == "scripting" && !e.has_permission("scripting") {
                    return now!(Err("Missing scripting permission".into()));
                }
                // Each page it matches must be one of its hosts.
                if let Some(refused) = list.iter().find_map(|s| script_matches_refused(e, s)) {
                    return now!(Err(refused));
                }
                let entry = self.dynamic_scripts.entry(ext_id.into()).or_default();
                let mut ids = vec![];
                for mut s in list {
                    if s["id"].is_null() {
                        s["id"] = format!("kite-dyn-{}", token()).into();
                    }
                    // (Those of contentScripts are for as long as the page that registered them.)
                    if ns == "contentScripts" {
                        s["persistAcrossSessions"] = false.into();
                    }
                    // contentScripts.register uses {js:[{file|code}]}
                    ids.push(s["id"].clone());
                    entry.retain(|x| x["id"] != s["id"] && x["kiteParent"] != s["id"]);
                    // uBO's scriptlets go to a companion main-world script (see compat).
                    let mut main = vec![];
                    for item in s["js"].as_array_mut().into_iter().flatten() {
                        if let Some(inj) = item["code"].as_str().and_then(super::compat::split_main_world_injector) {
                            item["code"] = inj.isolated.into();
                            main.push(json!({"code": inj.main}));
                        }
                    }
                    if !main.is_empty() {
                        let mut m = s.clone();
                        m["id"] = format!("{}:main", s["id"].as_str().unwrap_or_default()).into();
                        m["kiteParent"] = s["id"].clone();
                        m["world"] = "MAIN".into();
                        m["js"] = main.into();
                        m.as_object_mut().map(|o| o.remove("css"));
                        entry.push(m);
                    }
                    entry.push(s);
                }
                self.keep_scripts(ext_id);
                Handled::With(Ok(if ns == "contentScripts" { json!({"id": ids[0]}) } else { Value::Null }), vec![Effect::Changed("scripts".into())])
            }
            ("scripting", "unregisterContentScripts") | ("contentScripts", "unregister") => {
                let f = arg(args, 0);
                let ids: Option<Vec<Value>> = if ns == "contentScripts" { Some(vec![arg(args, 0)]) } else { f["ids"].as_array().cloned() };
                if let Some(list) = self.dynamic_scripts.get_mut(ext_id) {
                    match ids {
                        Some(ids) => list.retain(|s| !ids.contains(&s["id"]) && !ids.contains(&s["kiteParent"])),
                        None => list.clear(),
                    }
                }
                self.keep_scripts(ext_id);
                Handled::With(Ok(Value::Null), vec![Effect::Changed("scripts".into())])
            }
            ("scripting", "getRegisteredContentScripts") => now!(Ok(Value::Array(self.dynamic_scripts(ext_id).into_iter().filter(|s| s["kiteParent"].is_null()).collect()))),
            ("scripting", "updateContentScripts") => {
                let list = arg(args, 0).as_array().cloned().unwrap_or_default();
                if !e.has_permission("scripting") {
                    return now!(Err("Missing scripting permission".into()));
                }
                // As when it was registered: the pages a script is moved to must be the
                // extension's hosts too, or one registered for a single site could then
                // be given every site.
                if let Some(refused) = list.iter().find_map(|s| script_matches_refused(e, s)) {
                    return now!(Err(refused));
                }
                if let Some(cur) = self.dynamic_scripts.get_mut(ext_id) {
                    for upd in list {
                        if let Some(s) = cur.iter_mut().find(|s| s["id"] == upd["id"]) {
                            if let (Some(o), Some(u)) = (s.as_object_mut(), upd.as_object()) {
                                o.extend(u.clone());
                            }
                        }
                    }
                }
                self.keep_scripts(ext_id);
                Handled::With(Ok(Value::Null), vec![Effect::Changed("scripts".into())])
            }

            // ---------------- windows ----------------
            ("windows", "getAll") => {
                let populate = arg(args, 0)["populate"].as_bool().unwrap_or(false);
                now!(Ok(Value::Array(self.windows.values().map(|w| self.window_json(w, populate, e)).collect())))
            }
            ("windows", "get") | ("windows", "getCurrent") | ("windows", "getLastFocused") => {
                let (id, opts) = if name == "get" { (arg_i64(args, 0).unwrap_or(-1), arg(args, 1)) } else { (-2, arg(args, 0)) };
                let id = match (name, id) {
                    ("getLastFocused", _) => self.last_focused_window(),
                    (_, -2) => {
                        if origin.window_id >= 0 {
                            origin.window_id
                        } else {
                            self.last_focused_window()
                        }
                    }
                    (_, id) => id,
                };
                let populate = opts["populate"].as_bool().unwrap_or(false);
                // (There is always a current one; one asked for by its number may be gone.)
                let any = || self.windows.values().next().filter(|_| name != "get");
                now!(self.windows.get(&id).or_else(any).map(|w| self.window_json(w, populate, e)).ok_or_else(|| format!("Invalid window ID: {id}")))
            }
            ("windows", "create") => {
                let mut args = args.to_vec();
                if let Some(d) = args.get_mut(0) {
                    *d = without_nulls(d.take());
                    let urls: Vec<Value> = match &d["url"] {
                        Value::String(u) => vec![u.as_str().into()],
                        Value::Array(a) => a.clone(),
                        _ => vec![],
                    };
                    let mut abs = vec![];
                    for u in urls.iter().filter_map(Value::as_str) {
                        match self.tab_url(e, ctx, u) {
                            Ok(url) => abs.push(Value::String(url)),
                            Err(err) => return now!(Err(err)),
                        }
                    }
                    if !d["url"].is_null() {
                        d["url"] = abs.into();
                    }
                    if let Some(store) = d["cookieStoreId"].as_str() {
                        match self.container_to_open(e, store, d["incognito"] == true) {
                            Ok(container) => d["container"] = container.into(),
                            Err(err) => return now!(Err(err)),
                        }
                    }
                }
                self.ui(origin, ctx, call_id, ext_id, method, Value::Array(args))
            }
            ("windows", "update") | ("windows", "remove") => self.ui(origin, ctx, call_id, ext_id, method, Value::Array(args.to_vec())),

            // ---------------- browserAction / pageAction / sidebarAction ----------------
            ("browserAction" | "pageAction" | "sidebarAction", _) => {
                let d = arg(args, 0);
                let tab = d.get("tabId").and_then(Value::as_i64).or_else(|| d.as_i64());
                let st = self.action_state(ns, e, tab);
                let ns_owned = ns.to_owned();
                match name {
                    "setTitle" => Handled::With(Ok(Value::Null), self.action_set(&ns_owned, ext_id, &d, |s, d| s.title = d["title"].as_str().map(str::to_owned))),
                    "getTitle" => now!(Ok(json!(st.title))),
                    "setPopup" | "setPanel" => {
                        let base = e.base_url();
                        // One of the extension's own pages (or none): the popup and the
                        // sidebar are views with the extension's reach, not for a web page.
                        let p = d["popup"].as_str().or(d["panel"].as_str()).unwrap_or_default();
                        if p.contains("://") && !p.starts_with(&base) {
                            return now!(Err("That isn't one of the extension's pages".into()));
                        }
                        Handled::With(
                            Ok(Value::Null),
                            self.action_set(&ns_owned, ext_id, &d, move |s, d| {
                                let p = d["popup"].as_str().or(d["panel"].as_str()).unwrap_or_default();
                                // (null: the manifest's again; "": none.)
                                if d["popup"].is_null() && d["panel"].is_null() {
                                    s.popup = None;
                                    return;
                                }
                                s.popup = Some(if p.is_empty() || p.contains("://") { p.to_owned() } else { format!("{base}{}", p.trim_start_matches('/')) });
                            }),
                        )
                    }
                    "getPopup" | "getPanel" => now!(Ok(json!(st.popup.map(|p| if p.is_empty() || p.contains("://") { p } else { e.url(&p) })))),
                    "setBadgeText" => Handled::With(Ok(Value::Null), self.action_set(&ns_owned, ext_id, &d, |s, d| s.badge_text = d["text"].as_str().map(str::to_owned))),
                    "getBadgeText" => now!(Ok(json!(st.badge_text))),
                    "setBadgeBackgroundColor" | "setBadgeTextColor" => {
                        let fg = name == "setBadgeTextColor";
                        Handled::With(
                            Ok(Value::Null),
                            self.action_set(&ns_owned, ext_id, &d, move |s, d| {
                                let c = super::color::given(&d["color"]);
                                if fg {
                                    s.badge_fg = c
                                } else {
                                    s.badge_bg = c
                                }
                            }),
                        )
                    }
                    "getBadgeBackgroundColor" | "getBadgeTextColor" => now!(Ok(super::color::told(if name == "getBadgeTextColor" { &st.badge_fg } else { &st.badge_bg }))),
                    "setIcon" => {
                        let base = e.base_url();
                        Handled::With(
                            Ok(Value::Null),
                            self.action_set(&ns_owned, ext_id, &d, move |s, d| {
                                // JS converts imageData to a data: URL in `_dataUrl`.
                                let icon = if let Some(u) = d["_dataUrl"].as_str() {
                                    Some(u.to_owned()).filter(|u| u.starts_with("data:image/"))
                                } else {
                                    match &d["path"] {
                                        Value::String(p) => Some(p.clone()),
                                        Value::Object(m) => m.iter().filter_map(|(k, v)| Some((k.parse::<u32>().ok()?, v.as_str()?.to_owned()))).filter(|(k, _)| *k >= 16).min_by_key(|(k, _)| *k).map(|(_, v)| v),
                                        _ => None,
                                    }
                                    // (A file of the extension's, or a picture given as data: not an
                                    // address the interface would fetch itself, past the page's network
                                    // settings, nor a file on this machine.)
                                    .filter(|p| !p.contains(':') || p.starts_with(&base) || p.starts_with("data:image/"))
                                    .map(|p| if p.contains(':') { p } else { format!("{base}{}", p.trim_start_matches('/')) })
                                };
                                s.icon = icon;
                            }),
                        )
                    }
                    "enable" | "disable" => {
                        let on = name == "enable";
                        let d = if d.is_i64() { json!({"tabId": d}) } else { d };
                        Handled::With(Ok(Value::Null), self.action_set(&ns_owned, ext_id, &d, move |s, _| s.enabled = Some(on)))
                    }
                    "isEnabled" => now!(Ok(json!(st.enabled.unwrap_or(true)))),
                    "show" | "hide" => {
                        let on = name == "show";
                        let d = json!({"tabId": d.as_i64().unwrap_or(-1)});
                        Handled::With(Ok(Value::Null), self.action_set(&ns_owned, ext_id, &d, move |s, _| s.shown = Some(on)))
                    }
                    "isShown" => now!(Ok(json!(st.shown.unwrap_or(false)))),
                    "openPopup" => self.ui(origin, ctx, call_id, ext_id, "action.openPopup", json!({"kind": ns_owned})),
                    "open" | "close" | "toggle" | "isOpen" => self.ui(origin, ctx, call_id, ext_id, &format!("sidebar.{name}"), Value::Null),
                    "getUserSettings" => now!(Ok(json!({"isOnToolbar": true}))),
                    _ => now!(Err(format!("{method} is not supported"))),
                }
            }

            // ---------------- menus ----------------
            ("menus", "create") => {
                let p = arg(args, 0);
                let id = menu_id(&p["id"]).unwrap_or_else(|| format!("kite-menu-{}", token()));
                if self.menus.iter().any(|m| m.ext == ext_id && m.id == id) {
                    return now!(Err(format!("ID already exists: {id}")));
                }
                let item = MenuItem {
                    ext: ext_id.into(),
                    id: id.clone(),
                    parent: menu_id(&p["parentId"]),
                    title: p["title"].as_str().unwrap_or_default().into(),
                    kind: p["type"].as_str().unwrap_or("normal").into(),
                    // (None given: those of the entry it is in.)
                    contexts: p["contexts"]
                        .as_array()
                        .map(|a| a.iter().filter_map(|c| c.as_str().map(str::to_owned)).collect())
                        .or_else(|| {
                            let parent = menu_id(&p["parentId"])?;
                            self.menus.iter().find(|m| m.ext == ext_id && m.id == parent).map(|m| m.contexts.clone())
                        })
                        .unwrap_or_else(|| vec!["page".into()]),
                    checked: p["checked"].as_bool().unwrap_or(false),
                    enabled: p["enabled"].as_bool().unwrap_or(true),
                    visible: p["visible"].as_bool().unwrap_or(true),
                    document_patterns: p["documentUrlPatterns"].as_array().map(|a| MatchSet::parse(a.iter().filter_map(Value::as_str))),
                    target_patterns: p["targetUrlPatterns"].as_array().map(|a| MatchSet::parse(a.iter().filter_map(Value::as_str))),
                    icon: e.icon_url(16),
                };
                let chosen = item.checked;
                self.menus.push(item);
                if chosen {
                    self.choose_radio(ext_id, &id);
                }
                Handled::With(Ok(json!(id)), vec![Effect::Changed("menus".into())])
            }
            ("menus", "update") => {
                let id = menu_id(&arg(args, 0)).unwrap_or_default();
                let p = arg(args, 1);
                let Some(m) = self.menus.iter_mut().find(|m| m.ext == ext_id && m.id == id) else { return now!(Err(format!("Cannot find menu item with id {id}"))) };
                if let Some(t) = p["title"].as_str() {
                    m.title = t.into();
                }
                if let Some(c) = p["checked"].as_bool() {
                    m.checked = c;
                }
                if let Some(c) = p["enabled"].as_bool() {
                    m.enabled = c;
                }
                if let Some(c) = p["visible"].as_bool() {
                    m.visible = c;
                }
                if let Some(c) = p["contexts"].as_array() {
                    m.contexts = c.iter().filter_map(|c| c.as_str().map(str::to_owned)).collect();
                }
                if let Some(a) = p["documentUrlPatterns"].as_array() {
                    m.document_patterns = Some(MatchSet::parse(a.iter().filter_map(Value::as_str)));
                }
                if let Some(a) = p["targetUrlPatterns"].as_array() {
                    m.target_patterns = Some(MatchSet::parse(a.iter().filter_map(Value::as_str)));
                }
                if let Some(kind) = p["type"].as_str() {
                    m.kind = kind.into();
                }
                // (Not into itself, or what is in it.)
                if let Some(parent) = menu_id(&p["parentId"]) {
                    let mut above = Some(parent.clone());
                    while let Some(at) = above.filter(|at| *at != id) {
                        above = self.menus.iter().find(|m| m.ext == ext_id && m.id == at).and_then(|m| m.parent.clone());
                        if above.is_none() {
                            self.menus.iter_mut().filter(|m| m.ext == ext_id && m.id == id).for_each(|m| m.parent = Some(parent.clone()));
                        }
                    }
                }
                if p["checked"] == true {
                    self.choose_radio(ext_id, &id);
                }
                Handled::With(Ok(Value::Null), vec![Effect::Changed("menus".into())])
            }
            ("menus", "remove") => {
                let id = menu_id(&arg(args, 0)).unwrap_or_default();
                // remove item and its descendants
                let mut doomed = vec![id];
                let mut i = 0;
                while i < doomed.len() {
                    let p = doomed[i].clone();
                    doomed.extend(self.menus.iter().filter(|m| m.ext == ext_id && m.parent.as_deref() == Some(&p)).map(|m| m.id.clone()));
                    i += 1;
                }
                self.menus.retain(|m| !(m.ext == ext_id && doomed.contains(&m.id)));
                Handled::With(Ok(Value::Null), vec![Effect::Changed("menus".into())])
            }
            ("menus", "removeAll") => {
                self.menus.retain(|m| m.ext != ext_id);
                Handled::With(Ok(Value::Null), vec![Effect::Changed("menus".into())])
            }
            ("menus", "refresh") | ("menus", "overrideContext") => now!(Ok(Value::Null)),
            ("menus", "getTargetElement") => now!(Ok(Value::Null)),

            // ---------------- alarms ----------------
            ("alarms", "create") => {
                let (name_, info) = match (args.first(), args.get(1)) {
                    (Some(Value::String(n)), Some(i)) => (n.clone(), i.clone()),
                    (Some(Value::String(n)), None) => (n.clone(), json!({})),
                    (Some(i), _) => (String::new(), i.clone()),
                    _ => (String::new(), json!({})),
                };
                let now = now_ms() as f64;
                let period = info["periodInMinutes"].as_f64();
                let scheduled = info["when"].as_f64().or_else(|| info["delayInMinutes"].as_f64().map(|d| now + d * 60_000.0)).or_else(|| period.map(|p| now + p * 60_000.0)).unwrap_or(now);
                self.alarms.insert((ext_id.into(), name_), Alarm { scheduled, period });
                now!(Ok(Value::Null))
            }
            ("alarms", "get") => {
                let n = arg_str(args, 0);
                now!(Ok(self.alarms.get(&(ext_id.to_owned(), n.clone())).map(|a| json!({"name": n, "scheduledTime": a.scheduled, "periodInMinutes": a.period})).unwrap_or(Value::Null)))
            }
            ("alarms", "getAll") => now!(Ok(Value::Array(
                self.alarms.iter().filter(|((e, _), _)| e == ext_id).map(|((_, n), a)| json!({"name": n, "scheduledTime": a.scheduled, "periodInMinutes": a.period})).collect()
            ))),
            ("alarms", "clear") => {
                let n = arg_str(args, 0);
                now!(Ok(json!(self.alarms.remove(&(ext_id.to_owned(), n)).is_some())))
            }
            ("alarms", "clearAll") => {
                let before = self.alarms.len();
                self.alarms.retain(|(e, _), _| e != ext_id);
                now!(Ok(json!(before != self.alarms.len())))
            }

            // ---------------- permissions ----------------
            ("permissions", "getAll") => {
                let mut perms = e.manifest.permissions.clone();
                perms.extend(e.info.granted_optional.iter().filter(|p| !super::matchpattern::is_host_pattern(p)).cloned());
                now!(Ok(json!({"permissions": perms, "origins": e.host_patterns()})))
            }
            ("permissions", "contains") => {
                let p = arg(args, 0);
                let perms_ok = p["permissions"].as_array().map(|a| a.iter().filter_map(Value::as_str).all(|x| e.has_permission(x))).unwrap_or(true);
                let hosts = hosts_of(e);
                let origins_ok = p["origins"].as_array().map(|a| a.iter().filter_map(Value::as_str).all(|o| hosts.covers(o))).unwrap_or(true);
                now!(Ok(json!(perms_ok && origins_ok)))
            }
            ("permissions", "request") => {
                let p = arg(args, 0);
                let mut wanted: Vec<String> = p["permissions"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect()).unwrap_or_default();
                wanted.extend(p["origins"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect::<Vec<_>>()).unwrap_or_default());
                let declared: Vec<&String> = e.manifest.optional_permissions.iter().chain(&e.manifest.permissions).chain(&e.manifest.host_permissions).collect();
                // (One site of all those that may be asked for is asked for by itself.)
                let sites = MatchSet::parse(declared.iter().map(|d| d.as_str()));
                if let Some(bad) = wanted.iter().find(|w| !declared.contains(w) && !sites.covers(w)) {
                    return now!(Err(format!("Cannot request permission {bad} since it was not declared in optional_permissions")));
                }
                let hosts = hosts_of(e);
                let missing: Vec<String> = wanted.into_iter().filter(|w| !e.has_permission(w) && !hosts.covers(w)).collect();
                if missing.is_empty() {
                    return now!(Ok(json!(true)));
                }
                // (All or nothing, as ever: with others, those aren't asked for either.)
                if let Some(refused) = missing.iter().find(|m| super::manifest::REFUSED.contains(&m.as_str())) {
                    return self.ui(origin, ctx, call_id, ext_id, "permissions.refused", json!({"name": e.manifest.name, "refused": refused}));
                }
                let warnings = super::manifest::permission_warnings(
                    &missing.iter().filter(|m| !super::matchpattern::is_host_pattern(m)).cloned().collect::<Vec<_>>(),
                    &missing.iter().filter(|m| super::matchpattern::is_host_pattern(m)).cloned().collect::<Vec<_>>(),
                );
                self.ui(origin, ctx, call_id, ext_id, "permissions.request", json!({"name": e.manifest.name, "permissions": missing, "warnings": warnings}))
            }
            ("permissions", "remove") => {
                let p = arg(args, 0);
                let mut list: Vec<String> = p["permissions"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect()).unwrap_or_default();
                list.extend(p["origins"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect::<Vec<_>>()).unwrap_or_default());
                if let Err(err) = self.registry.grant_optional(ext_id, &list, false) {
                    return now!(Err(err.to_string()));
                }
                let mut fx = self.fire(ext_id, "permissions.onRemoved", json!([p]), false);
                // (Scripts registered for a site that isn't its any more go.)
                if let Some(e) = self.registry.get(ext_id) {
                    if let Some(scripts) = self.dynamic_scripts.get_mut(ext_id) {
                        scripts.retain(|s| script_matches_refused(e, s).is_none());
                    }
                }
                self.keep_scripts(ext_id);
                fx.push(Effect::Changed("scripts".into()));
                Handled::With(Ok(json!(true)), fx)
            }

            // ---------------- management ----------------
            ("management", "getSelf") => now!(Ok(self.ext_info(e))),
            ("management", "getAll") => {
                if let Err(err) = self.require(e, "management") {
                    return now!(Err(err));
                }
                now!(Ok(Value::Array(self.registry.extensions.iter().map(|x| self.ext_info(x)).collect())))
            }
            ("management", "get") => {
                let id = arg_str(args, 0);
                if id != ext_id {
                    if let Err(err) = self.require(e, "management") {
                        return now!(Err(err));
                    }
                }
                now!(self.registry.get(&id).map(|x| self.ext_info(x)).ok_or_else(|| format!("No such addon {id}")))
            }
            ("management", "uninstallSelf") => self.ui(origin, ctx, call_id, ext_id, "management.uninstallSelf", arg(args, 0)),
            ("management", "getPermissionWarningsByManifest") => now!(Ok(json!(super::manifest::Manifest::parse(&arg_str(args, 0), None).map(|m| m.permission_warnings()).unwrap_or_default()))),

            // ---------------- commands ----------------
            ("commands", "getAll") => now!(Ok(Value::Array(e.manifest.commands.iter().map(|c| json!({"name": c.name, "description": c.description, "shortcut": c.shortcut})).collect()))),
            ("commands", "update") | ("commands", "reset") => now!(Err(format!("{method} is not supported"))),

            // ---------------- cookies ----------------
            ("cookies", _) => {
                if let Err(err) = self.require(e, "cookies") {
                    return now!(Err(err));
                }
                let d = arg(args, 0);
                let hosts = MatchSet::parse(e.host_patterns().iter().map(String::as_str));
                match name {
                    "getAllCookieStores" => {
                        // (Those of the open tabs, as in Firefox, and always the ordinary one.)
                        let mut stores: BTreeMap<&str, Vec<i64>> = BTreeMap::from([(identities::DEFAULT_STORE, vec![])]);
                        for (id, t) in &self.tabs {
                            stores.entry(t["cookieStoreId"].as_str().unwrap_or(identities::DEFAULT_STORE)).or_default().push(*id);
                        }
                        now!(Ok(stores.iter().map(|(id, tabs)| json!({"id": id, "incognito": *id == identities::PRIVATE_STORE, "tabIds": tabs})).collect()))
                    }
                    "get" | "getAll" => {
                        let none = if name == "get" { Value::Null } else { json!([]) };
                        if d["url"].as_str().is_some_and(|u| !hosts.matches(u)) {
                            return now!(Ok(none));
                        }
                        let store = d["storeId"].as_str().unwrap_or(identities::DEFAULT_STORE).to_owned();
                        let container = if store == identities::DEFAULT_STORE { Some(String::new()) } else { identities::container_of(&self.containers(), &store) };
                        // (Of a store that isn't there, there are none.)
                        let Some(container) = container else { return now!(Ok(none)) };
                        // (Not here: the engines are asked for them.)
                        let args = json!({"name": name, "details": d, "store": store, "container": container, "hosts": e.host_patterns()});
                        self.ui(origin, ctx, call_id, ext_id, method, args)
                    }
                    "set" | "remove" => {
                        let url = d["url"].as_str().unwrap_or_default();
                        if !hosts.matches(url) {
                            return now!(Err(format!("Permission denied to set cookie for {url}")));
                        }
                        let mut d = d;
                        if let Some(store) = d["storeId"].as_str().filter(|s| *s != identities::DEFAULT_STORE) {
                            match identities::container_of(&self.containers(), store) {
                                Some(id) => d["container"] = id.into(),
                                None => return now!(Err(format!("Invalid cookie store id: \"{store}\""))),
                            }
                        }
                        self.ui(origin, ctx, call_id, ext_id, method, d)
                    }
                    _ => now!(Err(format!("{method} is not supported"))),
                }
            }

            // ---------------- contextualIdentities ----------------
            ("contextualIdentities", _) => self.identities_call(name, args),

            // ---------------- webRequest ----------------
            ("webRequest", "_listen") => {
                let ev = arg_str(args, 0);
                let filter = arg(args, 1);
                if !e.has_permission("webRequest") {
                    return now!(Err("Missing webRequest permission".into()));
                }
                if arg(args, 2).as_array().is_some_and(|a| a.iter().any(|x| x == "blocking")) && !e.has_permission("webRequestBlocking") {
                    return now!(Err("Missing webRequestBlocking permission".into()));
                }
                let urls = MatchSet::parse(filter["urls"].as_array().map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>()).unwrap_or_default());
                let types = filter["types"].as_array().map(|a| a.iter().filter_map(|t| t.as_str().map(str::to_owned)).collect()).unwrap_or_default();
                let blocking = arg(args, 2).as_array().is_some_and(|a| a.iter().any(|x| x == "blocking"));
                let l = WebRequestListener { event: ev, urls, types, tab_id: filter["tabId"].as_i64(), blocking };
                self.web_request.entry(ext_id.into()).or_default().push(l);
                now!(Ok(Value::Null))
            }
            ("webRequest", "_unlisten") => {
                let ev = arg_str(args, 0);
                let blocking = arg(args, 1).as_bool().unwrap_or(false);
                if let Some(v) = self.web_request.get_mut(ext_id) {
                    if let Some(i) = v.iter().position(|l| l.event == ev && l.blocking == blocking) {
                        v.remove(i);
                    }
                    if v.is_empty() {
                        self.web_request.remove(ext_id);
                    }
                }
                now!(Ok(Value::Null))
            }
            ("webRequest", "handlerBehaviorChanged") => now!(Ok(Value::Null)),
            ("webRequest", "filterResponseData") | ("webRequest", "getSecurityInfo") => now!(Err(format!("webRequest.{name} is not supported"))),

            // ---------------- webNavigation ----------------
            ("webNavigation", "getFrame" | "getAllFrames") if !e.has_permission("webNavigation") => now!(Err("Missing webNavigation permission".into())),
            ("webNavigation", "getFrame") => {
                let d = arg(args, 0);
                match (self.resolve_tab(origin, ctx, Some(d["tabId"].as_i64().unwrap_or(-1))), d["frameId"].as_i64()) {
                    (Err(err), _) => now!(Err(err)),
                    (Ok(tab), Some(0)) => now!(Ok(self.tabs.get(&tab).map_or(Value::Null, |t| json!({"errorOccurred": false, "url": t["url"], "parentFrameId": -1, "frameId": 0, "tabId": tab})))),
                    (Ok(tab), id) => self.ui(origin, ctx, call_id, ext_id, "tabs.frames", json!({"tabId": tab, "ownWorld": self.world_of(ext_id), "frameId": id.unwrap_or(-1)})),
                }
            }
            ("webNavigation", "getAllFrames") => {
                let d = arg(args, 0);
                match self.resolve_tab(origin, ctx, Some(d["tabId"].as_i64().unwrap_or(-1))) {
                    Ok(tab) => self.ui(origin, ctx, call_id, ext_id, "tabs.frames", json!({"tabId": tab, "ownWorld": self.world_of(ext_id), "frameId": null})),
                    Err(err) => now!(Err(err)),
                }
            }

            // ---------------- declarativeNetRequest ----------------
            ("declarativeNetRequest", _) if !has_dnr_permission(e) => now!(Err("Missing declarativeNetRequest permission".into())),
            ("declarativeNetRequest", _) => self.dnr_call(ext_id, name, args),

            // ---------------- history ----------------
            ("history", _) => {
                if let Err(err) = self.require(e, "history") {
                    return now!(Err(err));
                }
                self.history_call(name, args)
            }

            // ---------------- bookmarks ----------------
            ("bookmarks", _) => {
                if let Err(err) = self.require(e, "bookmarks") {
                    return now!(Err(err));
                }
                self.bookmarks_call(name, args)
            }

            // ---------------- topSites / sessions / search ----------------
            ("topSites", "get") => {
                if let Err(err) = self.require(e, "topSites") {
                    return now!(Err(err));
                }
                let n = arg(args, 0)["limit"].as_u64().unwrap_or(12) as usize;
                let sites = crate::history::top_sites(&self.shared.db(), n).unwrap_or_default();
                now!(Ok(Value::Array(sites.into_iter().map(|s| json!({"url": s.url, "title": s.title, "type": "url"})).collect())))
            }
            ("sessions", "getRecentlyClosed") => {
                if let Err(err) = self.require(e, "sessions") {
                    return now!(Err(err));
                }
                let s = self.shared.session();
                let mut out: Vec<Value> = s
                    .data
                    .closed_tabs
                    .iter()
                    .enumerate()
                    .map(|(i, t)| json!({"lastModified": t.closed_at, "tab": {"id": -1, "index": 0, "windowId": -1, "url": t.url, "title": t.title, "sessionId": closed_id('t', i, &s.data.closed_tabs, |t| t.closed_at), "active": false, "pinned": t.pinned, "highlighted": false, "incognito": false}}))
                    .collect();
                out.extend(s.data.closed_windows.iter().enumerate().map(|(i, w)| json!({"lastModified": w.closed_at, "window": {"id": -1, "sessionId": closed_id('w', i, &s.data.closed_windows, |w| w.closed_at), "tabs": w.tabs.iter().map(|t| json!({"url": t.url, "title": t.title})).collect::<Vec<_>>()}})));
                // (The one closed last first.)
                out.sort_by_key(|closed| std::cmp::Reverse(closed["lastModified"].as_i64()));
                let max = arg(args, 0)["maxResults"].as_u64().unwrap_or(25) as usize;
                out.truncate(max);
                now!(Ok(Value::Array(out)))
            }
            ("sessions", "restore") => {
                if let Err(err) = self.require(e, "sessions") {
                    return now!(Err(err));
                }
                let which = {
                    let s = self.shared.session();
                    let (tabs, windows) = (&s.data.closed_tabs, &s.data.closed_windows);
                    match arg(args, 0).as_str() {
                        Some(id) => (0..tabs.len())
                            .find(|i| closed_id('t', *i, tabs, |t| t.closed_at) == id)
                            .map(|i| (json!({"tab": i}), tabs[i].closed_at))
                            .or_else(|| (0..windows.len()).find(|i| closed_id('w', *i, windows, |w| w.closed_at) == id).map(|i| (json!({"window": i}), windows[i].closed_at))),
                        // (The one closed last. The lists have it first.)
                        None => match (tabs.first(), windows.first()) {
                            (Some(t), w) if w.is_none_or(|w| t.closed_at >= w.closed_at) => Some((json!({"tab": 0}), t.closed_at)),
                            (_, Some(w)) => Some((json!({"window": 0}), w.closed_at)),
                            _ => None,
                        },
                    }
                };
                let Some((mut which, closed_at)) = which else { return now!(Err("Could not restore object using ID".into())) };
                which["lastModified"] = closed_at.into();
                self.ui(origin, ctx, call_id, ext_id, "sessions.restore", which)
            }
            ("sessions", "setTabValue" | "setWindowValue" | "getTabValue" | "getWindowValue" | "removeTabValue" | "removeWindowValue") => {
                let of = if name.ends_with("TabValue") { "tab" } else { "window" };
                let key = (ext_id.to_owned(), format!("{of} {} {}", arg(args, 0), arg_str(args, 1)));
                let value = match &name[..3] {
                    "get" => self.session_values.get(&key).cloned(),
                    "set" => self.session_values.insert(key, arg(args, 2)).and(None),
                    _ => self.session_values.remove(&key).and(None),
                };
                now!(Ok(value.unwrap_or(Value::Null)))
            }
            ("search", "get") => {
                let engines = crate::search::load_engines(&self.shared.db()).unwrap_or_default();
                let def = self.shared.settings().get_str("general.searchEngine");
                now!(Ok(Value::Array(engines.into_iter().map(|en| json!({"name": en.name, "isDefault": en.name == def, "alias": en.shortcut})).collect())))
            }
            ("search", "search") | ("search", "query") => self.ui(origin, ctx, call_id, ext_id, "search.search", arg(args, 0)),

            // ---------------- notifications ----------------
            ("notifications", "create") => {
                let (id, opts) = match (args.first(), args.get(1)) {
                    (Some(Value::String(id)), Some(o)) => (id.clone(), o.clone()),
                    (Some(o), _) if o.is_object() => (token(), o.clone()),
                    (_, Some(o)) => (token(), o.clone()),
                    _ => (token(), json!({})),
                };
                let mut opts = opts;
                if let Some(icon) = opts["iconUrl"].as_str() {
                    if !icon.contains(':') {
                        opts["iconUrl"] = e.url(icon).into();
                    }
                } else {
                    opts["iconUrl"] = json!(e.icon_url(64));
                }
                let told = self.notifications.entry(ext_id.into()).or_default();
                told.retain(|other| *other != id);
                told.push(id.clone());
                self.ui(origin, ctx, call_id, ext_id, "notifications.create", json!({"id": id, "options": opts, "name": e.manifest.name}))
            }
            ("notifications", "clear") => {
                let id = arg_str(args, 0);
                if !self.notifications.get(ext_id).is_some_and(|there| there.contains(&id)) {
                    return now!(Ok(json!(false)));
                }
                // (It leaves the list as it closes: "notificationClosed".)
                self.ui(origin, ctx, call_id, ext_id, "notifications.clear", json!({"id": id}))
            }
            ("notifications", "getAll") => now!(Ok(Value::Object(self.notifications.get(ext_id).map(|l| l.iter().map(|i| (i.clone(), json!({}))).collect()).unwrap_or_default()))),
            ("notifications", "update") => now!(Ok(json!(false))),

            // ---------------- downloads ----------------
            ("downloads", _) => {
                if let Err(err) = self.require(e, "downloads") {
                    return now!(Err(err));
                }
                match name {
                    "search" => {
                        now!(find_downloads(&self.shared.downloads().items, &arg(args, 0)).map(Value::Array))
                    }
                    "erase" => {
                        let ids: Vec<u64> = {
                            let mut d = self.shared.downloads();
                            let found = match find_downloads(&d.items, &arg(args, 0)) {
                                Ok(found) => found,
                                Err(err) => return now!(Err(err)),
                            };
                            let ids: Vec<u64> = found.iter().filter(|i| i["state"] != "in_progress").filter_map(|i| i["id"].as_u64()).collect();
                            d.remove(&ids);
                            ids
                        };
                        let fx: Vec<Effect> = ids.iter().flat_map(|id| self.fire_all("downloads.onErased", |e| e.has_permission("downloads").then(|| json!([id])))).collect();
                        Handled::With(Ok(json!(ids)), fx)
                    }
                    "getFileIcon" => now!(Ok(Value::Null)),
                    "download" if arg(args, 0)["incognito"] == true && !e.runs_in_private() => {
                        now!(Err("private browsing access not allowed".into()))
                    }
                    // What acts on one download: one the extension is told of at all (not a
                    // private window's). And opening it, with the program the desktop has
                    // for such a file, takes the permission of its own, as in Firefox: with
                    // "downloads" alone an extension could fetch a file and have it opened.
                    "open" | "show" | "pause" | "resume" | "cancel" => {
                        if name == "open" {
                            if let Err(err) = self.require(e, "downloads.open") {
                                return now!(Err(err));
                            }
                        }
                        let id = arg(args, 0).as_u64();
                        if !self.shared.downloads().items.iter().any(|i| Some(i.id) == id && !i.private) {
                            return now!(Err("Invalid download id".into()));
                        }
                        self.ui(origin, ctx, call_id, ext_id, method, Value::Array(args.to_vec()))
                    }
                    _ => self.ui(origin, ctx, call_id, ext_id, method, Value::Array(args.to_vec())),
                }
            }

            // ---------------- misc ----------------
            ("idle", "queryState") => now!(Ok(json!("active"))),
            ("idle", "setDetectionInterval") => now!(Ok(Value::Null)),
            ("theme", "getCurrent") => now!(Ok(json!({"colors": null, "images": null, "properties": null}))),
            ("theme", "update") | ("theme", "reset") => now!(Ok(Value::Null)),
            ("browserSettings" | "privacy" | "proxy", _) => now!(Ok(json!({"value": Value::Null, "levelOfControl": "not_controllable"}))),
            ("omnibox", "setDefaultSuggestion") => now!(Ok(Value::Null)),
            ("clipboard", "setImageData") => self.ui(origin, ctx, call_id, ext_id, "clipboard.setImageData", Value::Array(args.to_vec())),
            ("browsingData", _) => {
                if let Err(err) = self.require(e, "browsingData") {
                    return now!(Err(err));
                }
                if name == "settings" {
                    return now!(Ok(json!({"options": {"since": 0}, "dataToRemove": {"history": true, "cookies": true, "cache": true, "downloads": true}, "dataRemovalPermitted": {"history": true, "cookies": true, "cache": true, "downloads": true}})));
                }
                match self.what_to_clear(name, &arg(args, 0), &arg(args, 1)) {
                    Ok(what) => self.ui(origin, ctx, call_id, ext_id, "browsingData.clear", what),
                    Err(err) => now!(Err(err)),
                }
            }
            ("identity", "launchWebAuthFlow") => {
                // A sign-in page on the web: the window for it is Kite's own load, which
                // would get a local file or one of Kite's pages.
                let url = arg(args, 0)["url"].as_str().unwrap_or_default().trim_start().to_ascii_lowercase();
                if !(url.starts_with("https://") || url.starts_with("http://")) {
                    return now!(Err("launchWebAuthFlow takes the address of a web page".into()));
                }
                // It ends at the extension's own address, not at another's.
                let mut details = arg(args, 0);
                details["redirectHost"] = super::scripts::redirect_host(ext_id).into();
                self.ui(origin, ctx, call_id, ext_id, method, details)
            }
            ("tabs", "warmup") | ("tabs", "hide") | ("tabs", "show") => now!(Ok(Value::Null)),
            _ => now!(Err(format!("{method} is not supported by Kite yet"))),
        }
    }

    /// The page a script or style sheet for a tab goes into: the extension's content script
    /// in it, if there is one, and its address. Such a script may be ahead of what is known
    /// of the tab, which still has the address of the page before for a moment; it asks
    /// for styles as its page begins.
    fn page_to_inject(&self, ext: &str, tab: i64) -> (Option<String>, String) {
        let script = self
            .ctxs
            .iter()
            .filter(|(_, c)| c.ext == ext && c.kind == "content" && c.tab_id == tab && c.frame_id == 0 && !c.left)
            .max_by_key(|(_, c)| c.registered);
        match script {
            Some((ctx, c)) => (Some(ctx.clone()), c.url.clone()),
            None => (None, self.tabs.get(&tab).and_then(|t| t["url"].as_str()).unwrap_or_default().to_owned()),
        }
    }

    /// The documents a script or style sheet is aimed at by frame ids: for each, the
    /// extension's own content script in it, which says where it is ("" for the page
    /// itself). Null for the page alone, as without any ids. A frame is the extension's to
    /// reach as a page of its address would be.
    ///
    /// With `all_frames`, or an id that no content script of the extension's has, it is
    /// `{"listed": …}`: what the tab has is then looked through (`frames_to_inject`).
    /// (`blank`: also frames without an address of their own.)
    fn frames_aimed_at(&self, e: &Extension, tab: i64, ids: &[i64], all_frames: &Value, blank: bool) -> Result<Value, String> {
        if all_frames == true {
            return Ok(json!({"listed": {"ids": null, "blank": blank}}));
        }
        if ids.iter().all(|id| *id == 0) {
            return Ok(Value::Null);
        }
        let mut out = vec![];
        for id in ids {
            if *id == 0 {
                out.push(json!({"frameId": 0, "ctx": ""}));
                continue;
            }
            // (The last to come: the page before in the same frame may not have said yet that it went.)
            let there = self
                .ctxs
                .iter()
                .filter(|(_, c)| c.ext == e.info.id && c.kind == "content" && c.tab_id == tab && c.frame_id == *id)
                .max_by_key(|(_, c)| c.registered);
            let Some((ctx, context)) = there else { return Ok(json!({"listed": {"ids": ids, "blank": true}})) };
            // (One without an address of its own, about:blank, is its page's.)
            if !context.url.starts_with("about:") && !self.can_inject(e, tab, &context.url) {
                return Err("Missing host permission for the frame".into());
            }
            out.push(json!({"frameId": id, "ctx": ctx}));
        }
        Ok(out.into())
    }

    /// The documents of a tab as an extension knows them. `listed` is what the tab says of them
    /// (WebTab.extFrames), the page's first: `[{url, frame, parent}]` with kweb's numbers, or
    /// `[{url, parentAt, ctx}]` from QtWebEngine, which has none: there a frame is known by the
    /// number the extension's content script in it chose, else by its place in the list.
    fn frames_in(&self, listed: &Value) -> Vec<Frame> {
        let mut frames: Vec<Frame> = vec![];
        for (at, f) in listed.as_array().into_iter().flatten().enumerate() {
            let url = f["url"].as_str().unwrap_or_default().to_owned();
            let own = || f["ctx"].as_str().and_then(|ctx| self.ctxs.get(ctx)).map(|c| c.frame_id);
            let given = f["frame"].as_i64().or_else(|| (at == 0).then_some(0));
            // (Larger than any that a content script chooses.)
            let place = given.unwrap_or(0x4000_0000 + at as i64);
            let id = given.or_else(own).unwrap_or(place);
            let above = match f["parentAt"].as_u64() {
                Some(parent) => frames.get(parent as usize),
                None => frames.iter().find(|frame| Some(frame.id) == f["parent"].as_i64()),
            };
            // (One without an address of its own, about:blank or srcdoc, is its page's.)
            let whose = above.filter(|_| url.starts_with("about:")).map_or_else(|| url.clone(), |above| above.whose.clone());
            let parent = above.map_or(-1, |above| above.id);
            frames.push(Frame { id, place, parent, url, whose });
        }
        frames
    }

    /// Which of a tab's documents (`listed`, see `frames_in`) a script of the extension's is to
    /// run in, for what `frames_aimed_at` has said: `[{at, frameId}]`, `at` being the place in the
    /// list, or `{error}`. Those it has no permission for are left out, as in Firefox.
    pub fn frames_to_inject(&mut self, ext: &str, tab: i64, listed: &Value, asked: &Value) -> Value {
        self.with_private_view(ext, |rt| {
            let Some(e) = rt.registry.get(ext).cloned() else { return json!({"error": "Unknown extension"}) };
            let frames = rt.frames_in(listed);
            let ids: Option<Vec<i64>> = asked["ids"].as_array().map(|ids| ids.iter().filter_map(Value::as_i64).collect());
            let missing: Vec<String> = ids.iter().flatten().filter(|id| !frames.iter().any(|f| f.is(**id))).map(i64::to_string).collect();
            if !missing.is_empty() {
                return json!({"error": format!("Invalid frame IDs: [{}].", missing.join(", "))});
            }
            let aimed = |f: &Frame| match &ids {
                Some(ids) => ids.iter().any(|id| f.is(*id)),
                None => asked["blank"] == true || f.id == 0 || !f.url.starts_with("about:"),
            };
            let out: Vec<Value> = frames
                .iter()
                .enumerate()
                .filter(|(_, f)| aimed(f) && rt.can_inject(&e, tab, &f.whose))
                .map(|(at, f)| json!({"at": at, "frameId": ids.iter().flatten().find(|id| f.is(**id)).unwrap_or(&f.id)}))
                .collect();
            if out.is_empty() {
                return json!({"error": "Missing host permission for the tab or frames"});
            }
            out.into()
        })
    }

    /// A tab's documents (`listed`, see `frames_in`) for webNavigation.getAllFrames; with a
    /// number, for getFrame, the one that has it or `{error}`.
    pub fn frames_told(&mut self, ext: &str, tab: i64, listed: &Value, only: Option<i64>) -> Value {
        self.with_private_view(ext, |rt| {
            let mut frames = rt.frames_in(listed);
            if frames.is_empty() {
                // (Not loaded: the page it will show.)
                let url = rt.tabs.get(&tab).and_then(|t| t["url"].as_str()).unwrap_or_default().to_owned();
                frames.push(Frame { id: 0, place: 0, parent: -1, whose: url.clone(), url });
            }
            let told = |f: &Frame| json!({"errorOccurred": false, "frameId": f.id, "parentFrameId": f.parent, "tabId": tab, "url": f.url});
            match only {
                Some(id) => frames.iter().find(|f| f.is(id)).map_or_else(|| json!({"error": format!("No frame found with frameId: {id}")}), told),
                None => frames.iter().map(told).collect(),
            }
        })
    }

    fn can_inject(&self, e: &Extension, tab_id: i64, url: &str) -> bool {
        if url.starts_with(&e.base_url()) {
            return true;
        }
        if !(url.starts_with("http:") || url.starts_with("https:") || url.starts_with("file:") || url.starts_with("ftp:")) || is_restricted_host(url) {
            return false;
        }
        self.active_granted(e, tab_id, url) || MatchSet::parse(e.host_patterns().iter().map(String::as_str)).matches(url)
    }

    /// The user granted an extension optional permissions.
    pub fn grant(&mut self, ext: &str, list: &[String]) -> Vec<Effect> {
        if let Err(e) = self.registry.grant_optional(ext, list, true) {
            log::error!("{ext}: what it was granted can't be kept: {e:#}");
        }
        let (origins, permissions): (Vec<&String>, Vec<&String>) = list.iter().partition(|p| super::matchpattern::is_host_pattern(p));
        let mut fx = self.fire(ext, "permissions.onAdded", json!([{"permissions": permissions, "origins": origins}]), false);
        fx.push(Effect::Changed("scripts".into()));
        fx
    }

    fn ext_info(&self, x: &Extension) -> Value {
        json!({
            "id": x.info.id, "name": x.manifest.name, "shortName": x.manifest.short_name, "description": x.manifest.description,
            "version": x.manifest.version, "enabled": x.info.enabled, "type": "extension", "mayDisable": true,
            "installType": if x.info.source == "temporary" { "development" } else { "normal" },
            "homepageUrl": x.manifest.homepage_url, "optionsUrl": x.manifest.options_page.as_ref().map(|p| x.url(p)).unwrap_or_default(),
            "permissions": x.manifest.permissions, "hostPermissions": x.host_patterns(),
            "icons": x.manifest.icons.iter().map(|(s, p)| json!({"size": s, "url": x.url(p)})).collect::<Vec<_>>(),
        })
    }

    fn dnr_call(&mut self, ext_id: &str, name: &str, args: &[Value]) -> Handled {
        let d = arg(args, 0);
        let set = self.dnr.entry(ext_id.into()).or_default();
        match name {
            "updateDynamicRules" | "updateSessionRules" => {
                let dynamic = name == "updateDynamicRules";
                let remove: Vec<i64> = d["removeRuleIds"].as_array().map(|a| a.iter().filter_map(Value::as_i64).collect()).unwrap_or_default();
                let (add, errors) = dnr::parse_rules(d.get("addRules").unwrap_or(&json!([])));
                if !errors.is_empty() {
                    return Handled::Now(Err(errors.join("; ")));
                }
                let (list, raw) = if dynamic { (&mut set.dynamic_rules, &mut set.dynamic_json) } else { (&mut set.session_rules, &mut set.session_json) };
                // (All or nothing.)
                let twice = |r: &dnr::Rule, i: usize| list.iter().any(|x| x.id == r.id && !remove.contains(&x.id)) || add[..i].iter().any(|x| x.id == r.id);
                if let Some((_, dup)) = add.iter().enumerate().find(|(i, r)| twice(r, *i)) {
                    return Handled::Now(Err(format!("Duplicate rule ID: {}", dup.id)));
                }
                list.retain(|r| !remove.contains(&r.id));
                list.extend(add);
                raw.retain(|r| !r["id"].as_i64().is_some_and(|id| remove.contains(&id)));
                raw.extend(d["addRules"].as_array().cloned().unwrap_or_default());
                if dynamic {
                    // For the next session.
                    let raw = Value::Array(raw.clone());
                    if let Err(e) = self.storage.set_own(ext_id, DYNAMIC_RULES, &raw) {
                        return Handled::Now(Err(e.to_string()));
                    }
                }
                Handled::Now(Ok(Value::Null))
            }
            "getDynamicRules" => Handled::Now(Ok(set.dynamic_json.clone().into())),
            "getSessionRules" => Handled::Now(Ok(set.session_json.clone().into())),
            "updateEnabledRulesets" => {
                let mut chosen = self.rulesets_chosen(ext_id);
                for (key, mark) in [("disableRulesetIds", ""), ("enableRulesetIds", "+")] {
                    for id in d[key].as_array().into_iter().flatten().filter_map(Value::as_str) {
                        chosen.retain(|x| x.trim_start_matches('+') != id);
                        chosen.push(format!("{mark}{id}"));
                    }
                }
                if let Err(e) = self.storage.set_own(ext_id, RULESETS, &json!(chosen)) {
                    return Handled::Now(Err(e.to_string()));
                }
                self.load_dnr(ext_id);
                Handled::Now(Ok(Value::Null))
            }
            "getEnabledRulesets" => {
                let chosen = self.rulesets_chosen(ext_id);
                let ids: Vec<String> = self
                    .registry
                    .get(ext_id)
                    .map(|e| e.manifest.dnr_rulesets.iter().filter(|(id, on, _)| ruleset_on(&chosen, id, *on)).map(|(id, _, _)| id.clone()).collect())
                    .unwrap_or_default();
                Handled::Now(Ok(json!(ids)))
            }
            "isRegexSupported" => Handled::Now(Ok(json!({"isSupported": regex::Regex::new(d["regex"].as_str().unwrap_or("")).is_ok()}))),
            "getAvailableStaticRuleCount" => Handled::Now(Ok(json!(330_000))),
            "setExtensionActionOptions" | "getMatchedRules" => Handled::Now(Ok(json!({"rulesMatchedInfo": []}))),
            "testMatchOutcome" => {
                let req = dnr::Request::new(
                    d["url"].as_str().unwrap_or(""),
                    d["initiator"].as_str().unwrap_or(""),
                    d["method"].as_str().unwrap_or("get"),
                    d["type"].as_str().unwrap_or("other"),
                );
                let o = set.evaluate(&req);
                Handled::Now(Ok(json!({"matchedRules": if o == dnr::Outcome::None { json!([]) } else { json!([{"ruleId": 0, "rulesetId": "_dynamic"}]) }})))
            }
            _ => Handled::Now(Err(format!("declarativeNetRequest.{name} is not supported"))),
        }
    }

    fn history_call(&mut self, name: &str, args: &[Value]) -> Handled {
        let db = self.shared.db();
        let d = arg(args, 0);
        let r: R = match name {
            "search" => {
                let max = d["maxResults"].as_u64().unwrap_or(100) as usize;
                let start =
                    time_ms(&d["startTime"]).unwrap_or_else(|| if d["text"].as_str().unwrap_or("").is_empty() { now_ms() - 24 * 3600 * 1000 } else { 0 });
                let end = time_ms(&d["endTime"]).unwrap_or(0);
                crate::history::search(&db, d["text"].as_str().unwrap_or(""), start, end, max)
                    .map(|v| Value::Array(v.into_iter().map(|h| json!({"id": h.id.to_string(), "url": h.url, "title": h.title, "lastVisitTime": h.date, "visitCount": h.count, "typedCount": 0})).collect()))
                    .map_err(|e| e.to_string())
            }
            "getVisits" => Ok(crate::history::get(&db, d["url"].as_str().unwrap_or(""))
                .ok()
                .flatten()
                .map(|h| json!([{"id": h.id.to_string(), "visitId": h.id.to_string(), "visitTime": h.date, "referringVisitId": "-1", "transition": "link"}]))
                .unwrap_or(json!([]))),
            "addUrl" => crate::history::add_visit(&db, d["url"].as_str().unwrap_or(""), d["title"].as_str().unwrap_or(""))
                .map(|_| Value::Null)
                .map_err(|e| e.to_string()),
            "deleteUrl" | "deleteRange" | "deleteAll" => {
                drop(db);
                use crate::history::Forget;
                let what = match name {
                    "deleteUrl" => d["url"].as_str().map(|u| Forget::Address(u.to_owned())),
                    "deleteRange" => time_ms(&d["startTime"]).zip(time_ms(&d["endTime"])).map(|(start, end)| Forget::Between(start, end)),
                    _ => Some(Forget::All),
                };
                if !(self.may_clear_history)() {
                    return Handled::Now(Err("The history can't be cleared in this profile (parental controls)".into()));
                }
                let Some(what) = what else { return Handled::Now(Err(format!("history.{name}: what to delete isn't given"))) };
                return match self.forget_history(&what) {
                    Ok(fx) => Handled::With(Ok(Value::Null), fx),
                    Err(e) => Handled::Now(Err(e.to_string())),
                };
            }
            _ => Err(format!("history.{name} is not supported")),
        };
        Handled::Now(r)
    }

    /// Forgets a part of the history, and tells the extensions that follow it.
    pub fn forget_history(&mut self, what: &crate::history::Forget) -> anyhow::Result<Vec<Effect>> {
        let urls = self.shared.forget_history(what)?;
        let all = *what == crate::history::Forget::All;
        let mut fx = if all || !urls.is_empty() {
            self.browser_event("historyRemoved", &json!({"allHistory": all, "urls": if all { vec![] } else { urls }}))
        } else {
            vec![]
        };
        fx.push(Effect::Changed("history".into()));
        Ok(fx)
    }

    fn bookmarks_call(&mut self, name: &str, args: &[Value]) -> Handled {
        use crate::bookmarks::{Kind, Node};
        let id_of = |v: &Value| -> Option<u64> {
            match v {
                Value::String(s) => s.parse().ok(),
                Value::Number(n) => n.as_u64(),
                _ => None,
            }
        };
        let mut b = self.shared.bookmarks();
        let r: Result<(Value, Option<Value>), String> = (|| match name {
            "getTree" => Ok((json!([b.to_json(&b.root, None, 0, true)]), None)),
            "get" => {
                let ids: Vec<Value> = match arg(args, 0) {
                    Value::Array(a) => a,
                    v => vec![v],
                };
                let out: Option<Vec<Value>> = ids
                    .iter()
                    .map(|i| id_of(i).and_then(|i| b.node_json(i, false)))
                    .map(|v| {
                        v.map(|mut v| {
                            v.as_object_mut().map(|o| o.remove("children"));
                            v
                        })
                    })
                    .collect();
                out.map(|o| (Value::Array(o), None)).ok_or_else(|| "Bookmark not found".into())
            }
            "getChildren" => {
                let id = id_of(&arg(args, 0)).ok_or("invalid id")?;
                let n = b.node_json(id, true).ok_or("Bookmark not found")?;
                let children = n["children"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
                    .into_iter()
                    .map(|mut c| {
                        c.as_object_mut().map(|o| o.insert("children".into(), json!([])));
                        if c["type"] != "folder" {
                            c.as_object_mut().map(|o| o.remove("children"));
                        }
                        c
                    })
                    .collect();
                Ok((Value::Array(children), None))
            }
            "getSubTree" => {
                let id = id_of(&arg(args, 0)).ok_or("invalid id")?;
                Ok((json!([b.node_json(id, true).ok_or("Bookmark not found")?]), None))
            }
            "getRecent" => {
                let n = arg_i64(args, 0).unwrap_or(10) as usize;
                let mut all: Vec<Value> = vec![];
                fn walk(b: &crate::bookmarks::Bookmarks, n: &Node, out: &mut Vec<Value>) {
                    if n.kind == Kind::Url {
                        if let Some(v) = b.node_json(n.id, false) {
                            out.push(v);
                        }
                    }
                    for c in &n.children {
                        walk(b, c, out);
                    }
                }
                walk(&b, &b.root, &mut all);
                all.sort_by_key(|v| std::cmp::Reverse(v["dateAdded"].as_i64().unwrap_or(0)));
                all.truncate(n);
                Ok((Value::Array(all), None))
            }
            "search" => {
                let q = arg(args, 0);
                let text = q.as_str().or(q["query"].as_str());
                // (`url` and `title` as they are, `query` anywhere in them.)
                let same_url = |a: &str, b: &str| a == b || url::Url::parse(a).is_ok_and(|a| url::Url::parse(b).is_ok_and(|b| a == b));
                let ids: Vec<u64> = b
                    .search(text.unwrap_or(""))
                    .iter()
                    .filter(|n| q["url"].as_str().is_none_or(|url| same_url(&n.url, url)) && q["title"].as_str().is_none_or(|title| n.name == title))
                    .map(|n| n.id)
                    .collect();
                Ok((Value::Array(ids.into_iter().filter_map(|i| b.node_json(i, false)).collect()), None))
            }
            "create" => {
                let d = arg(args, 0);
                let parent = d.get("parentId").and_then(id_of).unwrap_or(b.unsorted_id());
                let node = match (d["type"].as_str(), d["url"].as_str()) {
                    (Some("separator"), _) => Node::separator(),
                    (Some("folder"), _) | (None, None) => Node::folder(d["title"].as_str().unwrap_or("")),
                    (_, Some(u)) => Node::url(d["title"].as_str().unwrap_or(""), u),
                    _ => Node::folder(d["title"].as_str().unwrap_or("")),
                };
                let id = b.insert(parent, d["index"].as_u64().map(|i| i as usize), node).map_err(|e| e.to_string())?;
                let j = b.node_json(id, false).ok_or("Bookmark not found")?;
                Ok((j.clone(), Some(json!({"name": "onCreated", "args": [id.to_string(), j]}))))
            }
            "update" => {
                let id = id_of(&arg(args, 0)).ok_or("invalid id")?;
                let ch = arg(args, 1);
                b.update(id, ch["title"].as_str(), ch["url"].as_str(), None, None).map_err(|e| e.to_string())?;
                let j = b.node_json(id, false).ok_or("Bookmark not found")?;
                Ok((j, Some(json!({"name": "onChanged", "args": [id.to_string(), ch]}))))
            }
            "move" => {
                let id = id_of(&arg(args, 0)).ok_or("invalid id")?;
                let dest = arg(args, 1);
                let (old_parent, old_index) = b.parent_of(id).ok_or("Bookmark not found")?;
                let parent = dest.get("parentId").and_then(id_of).unwrap_or(old_parent);
                b.move_to(id, parent, dest["index"].as_u64().map(|i| i as usize)).map_err(|e| e.to_string())?;
                let j = b.node_json(id, false).ok_or("Bookmark not found")?;
                let info = json!({"parentId": parent.to_string(), "index": j["index"], "oldParentId": old_parent.to_string(), "oldIndex": old_index});
                Ok((j, Some(json!({"name": "onMoved", "args": [id.to_string(), info]}))))
            }
            "remove" | "removeTree" => {
                let id = id_of(&arg(args, 0)).ok_or("invalid id")?;
                let (parent, index) = b.parent_of(id).ok_or("Bookmark not found")?;
                if name == "remove" && b.find(id).is_some_and(|n| n.kind == Kind::Folder && !n.children.is_empty()) {
                    return Err("Cannot remove a non-empty folder".into());
                }
                let node = b.node_json(id, true).ok_or("Bookmark not found")?;
                b.remove(id).map_err(|e| e.to_string())?;
                Ok((Value::Null, Some(json!({"name": "onRemoved", "args": [id.to_string(), {"parentId": parent.to_string(), "index": index, "node": node}]}))))
            }
            _ => Err(format!("bookmarks.{name} is not supported")),
        })();
        drop(b);
        match r {
            Ok((v, Some(ev))) => {
                let mut fx = self.browser_event("bookmarkEvent", &ev);
                fx.push(Effect::Changed("bookmarks".into()));
                Handled::With(Ok(v), fx)
            }
            Ok((v, None)) => Handled::Now(Ok(v)),
            Err(e) => Handled::Now(Err(e)),
        }
    }
}

/// The address a context goes by (`sender.url`, and `sender.origin` from it): the one
/// it gives, as long as the document the engine has for its calls doesn't say
/// otherwise. That one is a whole address for a page or a tab's own document and
/// only a site for a frame, so it can't simply be used instead. Where the engine
/// names no site (a sandboxed frame, a file), the given one stands, except that a
/// content script is never at one of an extension's pages.
fn context_url(given: &str, document: &str, content: bool) -> String {
    let site = |u: &str| origin_of(u.strip_prefix("blob:").unwrap_or(u));
    match (site(given), site(document)) {
        (Some(g), Some(d)) if g != d => document.to_owned(),
        (Some(_), None) if content && given.starts_with(&format!("{}:", super::SCHEME)) => document.to_owned(),
        _ if given.is_empty() => document.to_owned(),
        _ => given.to_owned(),
    }
}

/// Origin as browsers report it in `MessageSender.origin`. The WHATWG URL
/// spec gives non-special schemes (like moz-extension:) an opaque "null"
/// origin, but Firefox reports `moz-extension://<uuid>`, and extensions such
/// as uBlock Origin rely on that to recognise their own pages.
pub fn origin_of(url: &str) -> Option<String> {
    let u = url::Url::parse(url).ok()?;
    let host = u.host_str()?;
    Some(match u.port() {
        Some(p) => format!("{}://{host}:{p}", u.scheme()),
        None => format!("{}://{host}", u.scheme()),
    })
}

pub fn download_json(i: &crate::downloads::DownloadRecord) -> Value {
    json!({
        "id": i.id, "url": i.url, "filename": i.path, "mime": i.mime, "totalBytes": i.total, "bytesReceived": i.received,
        "fileSize": i.total, "state": i.state, "paused": false, "canResume": false, "exists": std::path::Path::new(&i.path).exists(),
        "startTime": iso_time(i.started), "endTime": if i.finished > 0 { json!(iso_time(i.finished)) } else { Value::Null },
        "incognito": false, "danger": "safe",
    })
}

/// The downloads an extension asks for (`downloads.search` and `erase`; a private window's
/// are none of its business), as Firefox's `DownloadQuery` picks and sorts them. An error
/// for something it doesn't know: passed over, it would find, and erase, too many.
fn find_downloads(items: &[crate::downloads::DownloadRecord], query: &Value) -> Result<Vec<Value>, String> {
    let empty = Map::new();
    let query = query.as_object().unwrap_or(&empty);
    let mut found: Vec<Value> = items.iter().filter(|i| !i.private).map(download_json).collect();
    for (key, wanted) in query.iter().filter(|(_, wanted)| !wanted.is_null()) {
        let time = || time_ms(wanted).ok_or_else(|| format!("downloads: {key} is no time"));
        let pattern = || {
            let made = regex::RegexBuilder::new(wanted.as_str().unwrap_or_default()).case_insensitive(true).build();
            made.map_err(|e| format!("downloads: {key}: {e}"))
        };
        let at = |i: &Value, field: &str| time_ms(&i[field]);
        match key.as_str() {
            "id" | "url" | "filename" | "mime" | "state" | "paused" | "exists" | "danger" | "bytesReceived" | "totalBytes" | "fileSize" | "incognito" => {
                found.retain(|i| i[key] == *wanted)
            }
            "startTime" | "endTime" => {
                let time = time()?;
                found.retain(|i| at(i, key) == Some(time));
            }
            "startedBefore" | "endedBefore" => {
                let (time, field) = (time()?, if key == "startedBefore" { "startTime" } else { "endTime" });
                found.retain(|i| at(i, field).is_some_and(|t| t < time));
            }
            "startedAfter" | "endedAfter" => {
                let (time, field) = (time()?, if key == "startedAfter" { "startTime" } else { "endTime" });
                found.retain(|i| at(i, field).is_some_and(|t| t > time));
            }
            "totalBytesGreater" => found.retain(|i| i["totalBytes"].as_f64() > wanted.as_f64()),
            "totalBytesLess" => found.retain(|i| i["totalBytes"].as_f64() < wanted.as_f64()),
            "urlRegex" | "filenameRegex" => {
                let pattern = pattern()?;
                found.retain(|i| i[key.trim_end_matches("Regex")].as_str().is_some_and(|text| pattern.is_match(text)));
            }
            // Every word in the address or the file's name; one with "-" in front, in neither.
            "query" => {
                let words: Vec<String> = match wanted {
                    Value::Array(words) => words.iter().filter_map(|w| Some(w.as_str()?.to_lowercase())).collect(),
                    one => one.as_str().unwrap_or_default().split_whitespace().map(str::to_lowercase).collect(),
                };
                found.retain(|i| {
                    let has = |word: &str| ["url", "filename"].iter().any(|f| i[f].as_str().is_some_and(|text| text.to_lowercase().contains(word)));
                    words.iter().all(|w| w.strip_prefix('-').map_or_else(|| has(w), |not| !has(not)))
                });
            }
            "orderBy" | "limit" => {}
            _ => return Err(format!("downloads: Kite does not know {key}")),
        }
    }
    let order: Vec<&str> = match query.get("orderBy") {
        Some(Value::Array(keys)) => keys.iter().filter_map(Value::as_str).collect(),
        Some(Value::String(key)) => vec![key],
        _ => vec![],
    };
    // (By the last first, as a sort leaves what it finds equal in its order.)
    for key in order.iter().rev() {
        let (field, backwards) = key.strip_prefix('-').map_or((*key, false), |field| (field, true));
        found.sort_by(|a, b| {
            let (a, b) = (&a[field], &b[field]);
            let by = match (a.as_f64(), b.as_f64()) {
                (Some(a), Some(b)) => a.total_cmp(&b),
                _ => a.as_str().cmp(&b.as_str()),
            };
            if backwards {
                by.reverse()
            } else {
                by
            }
        });
    }
    if let Some(limit) = query.get("limit").and_then(Value::as_u64) {
        found.truncate(limit as usize);
    }
    Ok(found)
}

/// A time as extensions give one (Firefox's `ExtensionTypes.Date`): in ms since the epoch,
/// as a number or its digits, or as ISO 8601 text, which is what a `Date` arrives as.
fn time_ms(time: &Value) -> Option<i64> {
    let text = match time {
        Value::Number(n) => return n.as_f64().map(|n| n as i64),
        Value::String(text) => text.trim(),
        _ => return None,
    };
    if let Ok(ms) = text.parse() {
        return Some(ms);
    }
    let parts =
        regex::Regex::new(r"^(\d{4})-(\d{2})(?:-(\d{2})(?:[Tt ](\d{2}):(\d{2})(?::(\d{2})(?:\.(\d{1,9}))?)?(?:[Zz]|([+-])(\d{2}):?(\d{2}))?)?)?$").ok()?;
    let found = parts.captures(text)?;
    let n = |i: usize| found.get(i).and_then(|m| m.as_str().parse::<i64>().ok());
    let (year, month, day) = (n(1)?, n(2)?, n(3).unwrap_or(1));
    let (hour, minute, second) = (n(4).unwrap_or(0), n(5).unwrap_or(0), n(6).unwrap_or(0));
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 24 || minute > 59 || second > 60 {
        return None;
    }
    // days-from-civil (Howard Hinnant)
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    let ahead = (n(9).unwrap_or(0) * 60 + n(10).unwrap_or(0)) * if found.get(8).is_some_and(|s| s.as_str() == "-") { -1 } else { 1 };
    let ms = found.get(7).map_or(0, |f| format!("{:0<3}", f.as_str())[..3].parse().unwrap_or(0));
    Some((days * 86400 + hour * 3600 + (minute - ahead) * 60 + second) * 1000 + ms)
}

/// ISO-8601 UTC time for an epoch-ms timestamp.
pub fn iso_time(ms: i64) -> String {
    let secs = ms.div_euclid(1000);
    let days = secs.div_euclid(86400);
    let rem = secs.rem_euclid(86400);
    // civil-from-days (Howard Hinnant)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{:03}Z", rem / 3600, rem % 3600 / 60, rem % 60, ms.rem_euclid(1000))
}

/// What extensions are told a tab with Kite's start page shows: they know Firefox's address
/// for a tab nothing was opened in yet (one may close it for the tab that takes its place).
const NEW_TAB_PAGE: &str = "about:newtab";

/// Options without those that are null: to Firefox they aren't there.
fn without_nulls(mut options: Value) -> Value {
    if let Some(o) = options.as_object_mut() {
        o.retain(|_, v| !v.is_null());
    }
    options
}

/// A menu entry's id, a text or a number.
fn menu_id(given: &Value) -> Option<String> {
    match given {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// Whether that is a content script or page of an extension's in this tab (and frame).
fn in_tab(c: &Context, tab: i64, frame: Option<i64>) -> bool {
    matches!(c.kind.as_str(), "content" | "tab") && c.tab_id == tab && frame.is_none_or(|f| f == c.frame_id)
}

/// The `sessionId` of a closed tab or window: by when it was closed, and among those closed
/// at once by their order. (Not by its place, which changes with each one closed after it.)
fn closed_id<T>(kind: char, i: usize, all: &[T], closed_at: impl Fn(&T) -> i64) -> String {
    let at = closed_at(&all[i]);
    let after = all[i + 1..].iter().filter(|other| closed_at(other) == at).count();
    format!("{kind}{at}.{after}")
}

/// What Kite keeps for an extension (`Storage::own`): the content scripts it registered for
/// good, which rulesets it turned on or off, its dynamic rules.
const SCRIPTS: &str = "scripts";
const RULESETS: &str = "rulesets";
const DYNAMIC_RULES: &str = "dynamicRules";
/// Where the last were before.
const DYNAMIC_ONCE: &str = "__kite_dnr_dynamic";

fn is_new_tab_page(url: &str) -> bool {
    url == "kite:start" || url.starts_with("kite:start?") || url.starts_with("kite:start#")
}

/// The sites an extension has access to.
fn hosts_of(e: &Extension) -> MatchSet {
    MatchSet::parse(e.host_patterns().iter().map(String::as_str))
}

/// Whether an extension with access to these sites may see that cookie.
fn cookie_shown(hosts: &MatchSet, c: &crate::shared::Cookie) -> bool {
    hosts.0.iter().any(|p| p.takes_cookie(&c.domain, c.secure))
}

/// Whether a ruleset is on: as the extension chose (`rulesets_chosen`), else as its manifest has it.
fn ruleset_on(chosen: &[String], id: &str, by_default: bool) -> bool {
    !chosen.iter().any(|c| c == id) && (by_default || chosen.iter().any(|c| c.strip_prefix('+') == Some(id)))
}

/// `cookies.get` and `getAll`: those of a store's cookies that `details` asks for and the
/// extension may see.
pub fn cookies_answer(name: &str, details: &Value, hosts: &MatchSet, jar: &[crate::shared::Cookie], store: &str) -> Value {
    let d = details;
    let mut list: Vec<Value> = jar
        .iter()
        .filter(|c| {
            d["url"].as_str().map(|u| c.matches_url(u)).unwrap_or_else(|| cookie_shown(hosts, c))
                && d["name"].as_str().map(|n| n == c.name).unwrap_or(true)
                && d["domain"]
                    .as_str()
                    .map(|dm| {
                        let cd = c.domain.trim_start_matches('.');
                        let dm = dm.trim_start_matches('.');
                        cd == dm || cd.ends_with(&format!(".{dm}"))
                    })
                    .unwrap_or(true)
                && d["path"].as_str().map(|p| p == c.path).unwrap_or(true)
                && d["secure"].as_bool().map(|s| s == c.secure).unwrap_or(true)
                && d["session"].as_bool().map(|s| s == c.session).unwrap_or(true)
                && c.is_of_partition(&d["partitionKey"])
        })
        .map(|c| {
            let mut c = c.to_api();
            c["storeId"] = store.into();
            c
        })
        .collect();
    if name != "get" {
        return Value::Array(list);
    }
    list.sort_by_key(|c| std::cmp::Reverse(c["path"].as_str().map(str::len).unwrap_or(0)));
    list.into_iter().next().unwrap_or(Value::Null)
}

/// Pages no extension may script (Firefox keeps the add-on site too).
fn is_restricted_host(url: &str) -> bool {
    url::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
        .is_some_and(|h| h == "addons.mozilla.org" || h.ends_with(".addons.mozilla.org"))
}

/// Where an extension may send a tab or window: the web, its own pages, or
/// about:blank. Not scripts, data: documents, local files or Kite's pages,
/// which a load from the browser side would otherwise get into.
fn tab_url_allowed(e: &Extension, url: &str) -> bool {
    let lower = url.trim_start().to_ascii_lowercase();
    lower.starts_with("http:") || lower.starts_with("https:") || lower == "about:blank" || url.starts_with(&e.base_url())
}

/// Why a content script registered or changed at runtime is refused, if it is. Each
/// page it names must be one of the extension's hosts. And a pattern is one line: they
/// are written into the script's header a line each, where a line break in one would
/// add a line of the extension's own making (another `@match`).
fn script_matches_refused(e: &Extension, script: &Value) -> Option<String> {
    let strings = |key: &str| script[key].as_array().into_iter().flatten().filter_map(Value::as_str);
    for key in ["matches", "excludeMatches", "exclude_matches", "includeGlobs", "include_globs", "excludeGlobs", "exclude_globs"] {
        if strings(key).any(|s| s.chars().any(char::is_control)) {
            return Some(format!("Invalid pattern in {key}"));
        }
    }
    let hosts: Vec<MatchPattern> = e.host_patterns().iter().filter_map(|p| MatchPattern::parse(p).ok()).collect();
    let uncovered = strings("matches").find(|m| !MatchPattern::parse(m).is_ok_and(|p| hosts.iter().any(|h| h.covers(&p))));
    uncovered.map(|m| format!("Missing host permission for {m}"))
}

/// Where an extension may send a request (a webRequest listener's `redirectUrl`, a
/// declarativeNetRequest rule's): the web and its own files, and for what a page loads
/// into itself, a `data:` stand-in. Never Kite's pages, local files, scripts or another
/// extension's pages. A redirected page load is started by Kite itself, so it would be
/// served as Kite's own (`kite:` pages go by who asks), and a file opened is one the
/// extension's script could then read.
pub fn redirect_target_allowed(e: &Extension, to: &str, page_load: bool) -> bool {
    let lower = to.trim_start().to_ascii_lowercase();
    lower.starts_with("http:") || lower.starts_with("https:") || (!page_load && lower.starts_with("data:")) || to.starts_with(&e.base_url())
}

/// The permission (any one of them) that a whole API takes, for those that are checked in
/// one place: each of these shows or does something outside the extension's own pages
/// (a notification, an entry in the user's menus, a window, a closed tab reopened, a
/// search, the clipboard, a script in a page).
fn namespace_permissions(ns: &str) -> Option<&'static [&'static str]> {
    Some(match ns {
        "scripting" => &["scripting"],
        "sessions" => &["sessions"],
        "notifications" => &["notifications"],
        "search" => &["search"],
        "identity" => &["identity"],
        "clipboard" => &["clipboardWrite"],
        "alarms" => &["alarms"],
        "contextualIdentities" => &[identities::PERMISSION],
        // (After the alias: `contextMenus` is `menus` here.)
        "menus" => &["menus", "contextMenus"],
        _ => return None,
    })
}

fn has_dnr_permission(e: &Extension) -> bool {
    e.has_permission("declarativeNetRequest") || e.has_permission("declarativeNetRequestWithHostAccess")
}

fn dnr_may_modify(e: &Extension, url: &str, outcome: &dnr::Outcome) -> bool {
    if let dnr::Outcome::Redirect(to) = outcome {
        // upgradeScheme: the same address over https.
        if url.strip_prefix("http:").is_some_and(|rest| to.strip_prefix("https:") == Some(rest)) {
            return true;
        }
    }
    MatchSet::parse(e.host_patterns().iter().map(String::as_str)).matches(url)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::webext::xpi::make_xpi;

    fn setup() -> (tempfile::TempDir, Runtime, String) {
        let dir = tempfile::tempdir().unwrap();
        let shared = Shared::temporary(dir.path()).unwrap();
        let mut rt = Runtime::new(shared).unwrap();
        let xpi = make_xpi(&[(
            "manifest.json",
            r#"{"manifest_version":2,"name":"T","version":"1","browser_specific_settings":{"gecko":{"id":"t@x"}},
               "permissions":["storage","tabs","menus","alarms","webRequest","webRequestBlocking","<all_urls>"],"browser_action":{"default_title":"Tee"},
               "background":{"scripts":["bg.js"]}}"#,
        )]);
        rt.registry.install_xpi(&xpi, "file", "").unwrap();
        rt.on_installed("t@x", false, "", false);
        let tok = rt.token_of("t@x").unwrap().to_owned();
        (dir, rt, tok)
    }

    /// A call from one of the extension's own pages, shown by `view`.
    fn page(rt: &Runtime, ext: &str, view: &str, window_id: i64) -> Origin {
        Origin { view: view.into(), tab_id: -1, window_id, document: rt.registry.get(ext).unwrap().url("page.html") }
    }

    fn reply(fx: &[Effect]) -> Result<Value, String> {
        fx.iter()
            .find_map(|e| match e {
                Effect::Reply { result, .. } => Some(result.clone()),
                _ => None,
            })
            .expect("a reply")
    }

    /// The names of the events that go out, in order.
    fn told(fx: &[Effect]) -> Vec<String> {
        fx.iter().filter_map(|e| if let Effect::Deliver { payload, .. } = e { payload["name"].as_str().map(str::to_owned) } else { None }).collect()
    }

    /// Its background page, begun and done loading.
    fn begin(rt: &mut Runtime, ext: &str) -> (Origin, String, Vec<Effect>) {
        let (bg, tok) = (page(rt, ext, &format!("bg:{ext}"), -1), rt.token_of(ext).unwrap().to_owned());
        let mut fx = rt.call(&bg, &tok, "bg", "_.register", json!([{"kind": "background"}]), 1);
        fx.extend(rt.call(&bg, &tok, "bg", "_.ready", json!([]), 1));
        (bg, tok, fx)
    }

    #[test]
    fn cookies_are_told_of_by_site() {
        let (_d, mut rt, _) = with_permissions(r#"["cookies", "https://*.mine.example/*"]"#);
        let (bg, tok, _) = begin(&mut rt, "one@x");
        rt.call(&bg, &tok, "bg", "_.listen", json!(["cookies.onChanged"]), 2);
        let mut changed = |domain: &str| {
            let cookie =
                json!({"name": "a", "value": "b", "domain": domain, "path": "/", "secure": true, "httpOnly": true, "session": true, "expirationDate": 0});
            told(&rt.browser_event("cookieChanged", &json!({"cookie": cookie, "removed": false, "cause": "explicit"})))
        };
        assert_eq!(changed("www.mine.example"), ["cookies.onChanged"]);
        assert_eq!(changed(".mine.example"), ["cookies.onChanged"]);
        assert!(changed("bank.example").is_empty());
        // One of kweb's, in a container: told of with its store, and not among QtWebEngine's.
        let cookie = json!({"name": "k", "value": "b", "domain": "mine.example", "path": "/", "secure": true, "httpOnly": true, "session": true, "expirationDate": 0,
                            "partition": "top.example"});
        let fx = rt
            .browser_event("cookieChanged", &json!({"cookie": cookie, "removed": true, "cause": "expired", "engine": "kweb", "store": "firefox-container-3"}));
        let told = fx.iter().find_map(|e| if let Effect::Deliver { payload, .. } = e { Some(payload["args"][0].clone()) } else { None }).unwrap();
        assert_eq!((&told["cookie"]["storeId"], &told["cause"], &told["removed"]), (&json!("firefox-container-3"), &json!("expired"), &json!(true)));
        assert_eq!(told["cookie"]["partitionKey"], json!({"topLevelSite": "https://top.example", "hasCrossSiteAncestor": true}));
        assert!(rt.shared.cookies().iter().all(|c| c.name == "a"));
        // Which engine has a cookie is not asked here: each store's are asked for outside.
        let ask = |rt: &mut Runtime, details: Value| rt.call(&bg, &tok, "bg", "cookies.getAll", json!([details]), 3);
        let container = |fx: &[Effect]| {
            fx.iter().find_map(|e| if let Effect::Ui { method, args, .. } = e { Some((method.clone(), args["container"].clone())) } else { None })
        };
        assert_eq!(container(&ask(&mut rt, json!({}))), Some(("cookies.getAll".into(), json!(""))));
        assert_eq!(reply(&ask(&mut rt, json!({"url": "https://bank.example/"}))), Ok(json!([])));
        assert_eq!(reply(&ask(&mut rt, json!({"storeId": "firefox-container-99"}))), Ok(json!([])));
    }

    #[test]
    fn partitioned_cookies_are_for_those_who_ask() {
        let cookie = |name: &str, partition: Option<&str>| crate::shared::Cookie {
            name: name.into(),
            value: "1".into(),
            domain: "in.example".into(),
            path: "/".into(),
            secure: true,
            http_only: false,
            session: true,
            expiration_date: 0.0,
            same_site: "no_restriction".into(),
            partition: partition.map(str::to_owned),
        };
        let jar = [cookie("plain", None), cookie("top", Some("top.example")), cookie("own", Some("in.example^"))];
        let hosts = MatchSet::parse(["<all_urls>"]);
        let names = |key: Value| {
            let list = cookies_answer("getAll", &json!({"url": "https://in.example/", "partitionKey": key}), &hosts, &jar, "firefox-default");
            list.as_array().unwrap().iter().map(|c| c["name"].as_str().unwrap().to_owned()).collect::<Vec<_>>()
        };
        assert_eq!(names(Value::Null), ["plain"]);
        assert_eq!(names(json!({})), ["plain", "top", "own"]);
        assert_eq!(names(json!({"topLevelSite": "https://www.top.example"})), ["top"]);
        assert!(names(json!({"topLevelSite": "https://in.example"})).is_empty());
        assert_eq!(names(json!({"topLevelSite": "https://in.example", "hasCrossSiteAncestor": true})), ["own"]);
        assert!(names(json!({"topLevelSite": "https://other.example"})).is_empty());
    }

    #[test]
    fn off_and_on_again_begins_anew() {
        let (_d, mut rt, _) = setup();
        let (bg, tok, fx) = begin(&mut rt, "t@x");
        assert_eq!(told(&fx), ["runtime.onInstalled"]);
        let set = |rt: &mut Runtime, area: &str| rt.call(&bg, &tok, "bg", &format!("storage.{area}.set"), json!([{"k": 1}]), 2);
        set(&mut rt, "local");
        set(&mut rt, "session");
        let run = rt.run_of("t@x");
        // Extensions as a whole, and this one: the page of before is no longer there to anybody.
        rt.set_on(false);
        assert!(rt.running().next().is_none() && rt.ctxs.is_empty());
        assert!(reply(&rt.call(&bg, &tok, "bg", "tabs.query", json!([{}]), 3)).is_err());
        assert!(rt.set_on(false).is_empty());
        let fx = rt.set_on(true);
        assert!(fx.iter().any(|e| matches!(e, Effect::Changed(what) if what == "background")));
        assert!(rt.run_of("t@x") > run);
        let (bg, tok, fx) = begin(&mut rt, "t@x");
        assert_eq!(told(&fx), ["runtime.onStartup"]);
        assert_eq!(reply(&rt.call(&bg, &tok, "bg", "storage.local.get", json!(["k"]), 4)), Ok(json!({"k": 1})));
        // (What a password manager keeps of the open vault: gone.)
        assert_eq!(reply(&rt.call(&bg, &tok, "bg", "storage.session.get", json!(["k"]), 5)), Ok(json!({})));
        // Turned off before it heard that it was installed: it hears of that, not of a start.
        let (_d, mut rt, _) = setup();
        rt.registry.set_enabled("t@x", false).unwrap();
        rt.on_enabled_changed("t@x", false);
        rt.registry.set_enabled("t@x", true).unwrap();
        rt.on_enabled_changed("t@x", true);
        assert_eq!(told(&begin(&mut rt, "t@x").2), ["runtime.onInstalled"]);
    }

    #[test]
    fn what_is_granted_is_told() {
        let (_d, mut rt, _) = with_permissions(r#"["storage"]"#);
        let (bg, tok, _) = begin(&mut rt, "one@x");
        rt.call(&bg, &tok, "bg", "_.listen", json!(["permissions.onAdded"]), 2);
        assert_eq!(told(&rt.grant("one@x", &["bookmarks".into(), "https://a.example/*".into()])), ["permissions.onAdded"]);
        assert!(rt.registry.get("one@x").unwrap().has_permission("bookmarks"));
    }

    #[test]
    fn a_temporary_one_gives_the_installed_one_back() {
        let (dir, mut rt, _) = setup();
        let (bg, tok, _) = begin(&mut rt, "t@x");
        rt.call(&bg, &tok, "bg", "storage.local.set", json!([{"k": 1}]), 2);
        let folder = dir.path().join("mine");
        std::fs::create_dir(&folder).unwrap();
        let manifest = r#"{"manifest_version":2,"name":"T","version":"2","browser_specific_settings":{"gecko":{"id":"t@x"}},"permissions":["storage"]}"#;
        std::fs::write(folder.join("manifest.json"), manifest).unwrap();
        rt.registry.load_temporary(&folder).unwrap();
        rt.on_installed("t@x", false, "", true);
        assert_eq!(rt.registry.get("t@x").unwrap().manifest.version, "2");
        // Whatever is saved meanwhile, the installed one is on the list for the next start.
        rt.registry.set_allow_private("t@x", true).unwrap();
        let listed = std::fs::read_to_string(rt.registry.dir().join("registry.json")).unwrap();
        assert!(listed.contains("t@x") && !listed.contains("temporary"));
        let (url, _) = rt.uninstall("t@x");
        assert_eq!((url, rt.registry.get("t@x").unwrap().manifest.version.as_str()), (None, "1"));
        let (bg, tok, _) = begin(&mut rt, "t@x");
        assert_eq!(reply(&rt.call(&bg, &tok, "bg", "storage.local.get", json!(["k"]), 3)), Ok(json!({"k": 1})));
        // That one itself, taken away: gone with what it kept.
        rt.uninstall("t@x");
        assert!(rt.registry.get("t@x").is_none());
        assert_eq!(rt.storage.get("t@x", "local", &Value::Null).unwrap(), json!({}));
        assert!(folder.join("manifest.json").exists());
    }

    #[test]
    fn a_closed_tab_is_found_by_its_id() {
        let closed = |at: i64| at;
        let before = [30, 20, 20, 10];
        let ids: Vec<String> = (0..4).map(|i| closed_id('t', i, &before, |a| closed(*a))).collect();
        // One more closed since: each still has the id it had.
        let after = [40, 30, 20, 20, 10];
        assert_eq!((1..5).map(|i| closed_id('t', i, &after, |a| closed(*a))).collect::<Vec<_>>(), ids);
        assert_eq!(ids.iter().collect::<std::collections::HashSet<_>>().len(), 4);
    }

    #[test]
    fn a_caller_is_what_its_document_makes_it() {
        let (_d, mut rt, tok) = setup();
        let bg = page(&rt, "t@x", "bg:t@x", -1);
        rt.call(&bg, &tok, "bg", "_.register", json!([{"kind": "background"}]), 1);
        rt.call(&bg, &tok, "bg", "_.ready", json!([]), 1);
        // With the extension's token, from a web page's document (its content
        // script, or the page's process having read the token there).
        let web = Origin { view: "tab:5".into(), tab_id: 5, window_id: 1, document: "https://evil.example/".into() };
        // Calling itself a page doesn't make it one.
        assert!(reply(&rt.call(&web, &tok, "cs", "_.register", json!([{"kind": "background", "url": "https://evil.example/"}]), 1)).is_ok());
        assert_eq!(reply(&rt.call(&bg, &tok, "bg", "runtime.getContexts", json!([{}]), 2)).unwrap().as_array().unwrap().len(), 1);
        for method in [
            "tabs.query",
            "tabs.executeScript",
            "cookies.getAll",
            "history.search",
            "runtime.getContexts",
            "runtime.reload",
            "_.ready",
            "_.fetch",
            "webRequest._listen",
            "storage.local.setAccessLevel",
            "storage.session.setAccessLevel",
        ] {
            assert!(reply(&rt.call(&web, &tok, "cs", method, json!([{}]), 3)).unwrap_err().contains("content scripts"), "{method}");
        }
        // What content scripts are for still works.
        assert!(reply(&rt.call(&web, &tok, "cs", "storage.local.set", json!([{"k": 1}]), 4)).is_ok());
        assert_eq!(reply(&rt.call(&web, &tok, "cs", "storage.local.get", json!(["k"]), 5)), Ok(json!({"k": 1})));
        assert!(rt
            .call(&web, &tok, "cs", "runtime.sendMessage", json!(["", "hi"]), 6)
            .iter()
            .any(|e| matches!(e, Effect::Deliver { view, .. } if view == "bg:t@x")));
        // Nor can it speak as the background page's context.
        assert!(reply(&rt.call(&web, &tok, "bg", "runtime.sendMessage", json!(["", "hi"]), 7)).is_err());
        assert!(reply(&rt.call(&web, &tok, "bg", "_.unregister", json!([]), 8)).is_err());
        // The same from an opaque origin, another extension's page, or with no document at all.
        let other = "moz-extension://00000000-0000-4000-8000-000000000000/page.html";
        for document in ["", "null", "about:blank", other] {
            let o = Origin { view: "tab:6".into(), tab_id: 6, window_id: 1, document: document.into() };
            assert!(reply(&rt.call(&o, &tok, "x", "tabs.query", json!([{}]), 9)).is_err(), "{document:?}");
        }
        // The extension's page in a tab is a page.
        let tab_page = Origin { view: "tab:7".into(), tab_id: 7, window_id: 1, document: rt.registry.get("t@x").unwrap().url("options.html") };
        assert!(reply(&rt.call(&tab_page, &tok, "p", "tabs.query", json!([{}]), 10)).is_ok());
    }

    #[test]
    fn containers_as_firefox_has_them() {
        let events = |fx: &[Effect]| -> Vec<Value> {
            fx.iter().filter_map(|e| if let Effect::Deliver { payload, .. } = e { Some(payload.clone()) } else { None }).collect()
        };
        // Without the permission there is nothing, and containers stay as they are.
        let (_d, mut rt, tok) = with_permissions(r#"["cookies"]"#);
        let bg = page(&rt, "one@x", "bg:one@x", -1);
        assert!(reply(&rt.call(&bg, &tok, "bg", "contextualIdentities.query", json!([{}]), 1)).is_err());
        assert!(rt.needs_containers().is_none() && !rt.containers_on());
        // With it they are on from when it is installed.
        let (_d, mut rt, tok) = with_permissions(r#"["contextualIdentities", "cookies", "tabs", "browsingData"]"#);
        assert!(rt.needs_containers() == Some("One") && rt.containers_on());
        let bg = page(&rt, "one@x", "bg:one@x", -1);
        rt.call(&bg, &tok, "bg", "_.register", json!([{"kind": "background"}]), 1);
        rt.call(&bg, &tok, "bg", "_.ready", json!([]), 1);
        let fx = rt.call(&bg, &tok, "bg", "contextualIdentities.create", json!([{"name": "Travel", "color": "pink", "icon": "vacation"}]), 2);
        let made = reply(&fx).unwrap();
        assert_eq!((&made["name"], &made["color"], &made["icon"]), (&json!("Travel"), &json!("pink"), &json!("vacation")));
        assert!(fx.iter().any(|e| matches!(e, Effect::Changed(what) if what == identities::LIST)));
        assert!(events(&fx).iter().any(|e| e.to_string().contains("contextualIdentities.onCreated")), "{fx:?}");
        // One change is told of once.
        assert!(rt.containers_changed().is_empty());
        // A tab in it: the windows are asked with Kite's own name for it.
        let store = made["cookieStoreId"].as_str().unwrap().to_owned();
        let id = rt.containers().last().unwrap()["id"].as_str().unwrap().to_owned();
        let mut asked = |method: &str, args: Value| {
            rt.call(&bg, &tok, "bg", method, args, 3).into_iter().find_map(|e| match e {
                Effect::Ui { args, .. } => Some(Ok(args)),
                Effect::Reply { result: Err(e), .. } => Some(Err(e)),
                _ => None,
            })
        };
        assert_eq!(asked("tabs.create", json!([{"cookieStoreId": store, "index": null}])).unwrap().unwrap(), json!({"cookieStoreId": store, "container": id}));
        assert_eq!(
            asked("tabs.create", json!([{"cookieStoreId": "firefox-container-99"}])).unwrap().unwrap_err(),
            "No cookie store exists with ID firefox-container-99"
        );
        assert_eq!(asked("windows.create", json!([{"cookieStoreId": store}])).unwrap().unwrap()[0]["container"], json!(id));
        // Clearing keeps to what was asked for, or doesn't happen.
        let clear =
            |what: Value, since: i64, container: Value| json!({"clear": what, "since": since, "container": container, "hostnames": null, "refused": null});
        assert_eq!(asked("browsingData.removeCookies", json!([{"cookieStoreId": store}])).unwrap().unwrap(), clear(json!(["cookies"]), 0, json!(id)));
        assert_eq!(asked("browsingData.removeCookies", json!([])).unwrap().unwrap(), clear(json!(["cookies"]), 0, Value::Null));
        let everything = json!([{"since": "1970-01-01T00:00:01.500Z"}, {"history": true, "cache": true, "cookies": false, "formData": true}]);
        assert_eq!(asked("browsingData.remove", everything).unwrap().unwrap(), clear(json!(["history", "cache"]), 1500, Value::Null));
        // What can't be cleared, or not within the limits, is told of; the rest is.
        let mut some = clear(json!(["cookies"]), 0, Value::Null);
        some["refused"] = json!("Kite does not support clearing serviceWorkers.");
        assert_eq!(asked("browsingData.remove", json!([{}, {"cookies": true, "serviceWorkers": true}])).unwrap().unwrap(), some);
        let mut some = clear(json!(["history"]), 1500, Value::Null);
        some["refused"] = json!("Kite does not support clearing cookies with since.");
        assert_eq!(asked("browsingData.remove", json!([{"since": 1500}, {"cookies": true, "history": true}])).unwrap().unwrap(), some);
        for (method, args) in [
            ("browsingData.removeCookies", json!([{"since": 1500}])),
            ("browsingData.removeLocalStorage", json!([{"since": 1500}])),
            ("browsingData.removeHistory", json!([{"since": "yesterday"}])),
            ("browsingData.removePasswords", json!([{}])),
            ("browsingData.remove", json!([{}, {"passwords": true, "serviceWorkers": true}])),
            ("browsingData.removeCookies", json!([{"cookieStoreId": "firefox-container-99"}])),
            ("browsingData.removeHistory", json!([{"cookieStoreId": store}])),
            ("browsingData.removeLocalStorage", json!([{"hostnames": ["a.example"]}])),
            ("browsingData.remove", json!([{"hostnames": []}, {"cache": true, "history": true}])),
            ("cookies.set", json!([{"url": "https://a.example/", "name": "a", "storeId": "firefox-container-99"}])),
        ] {
            assert!(asked(method, args).unwrap().is_err(), "{method}");
        }
        // Removed: what it kept goes with it.
        let fx = rt.call(&bg, &tok, "bg", "contextualIdentities.remove", json!([store]), 4);
        assert!(fx.iter().any(|e| matches!(e, Effect::Ui { method, args, .. } if method == "containers.removed" && *args == json!(id))));
        assert_eq!(rt.containers().len(), 4);
    }

    #[test]
    fn times_are_read_as_extensions_give_them() {
        for (given, ms) in [
            (json!(1500), Some(1500)),
            (json!("1500"), Some(1500)),
            (json!("1970-01-01T00:00:01.5Z"), Some(1500)),
            (json!("2026-12-31T23:30:00.000Z"), Some(1_798_759_800_000)),
            (json!("2027-01-01T01:30+02:00"), Some(1_798_759_800_000)),
            (json!("2026-12-31T20:00:00-0330"), Some(1_798_759_800_000)),
            (json!("2024-02-29"), Some(1_709_164_800_000)),
            (json!("yesterday"), None),
            (json!("2026-13-01"), None),
            (json!(true), None),
        ] {
            assert_eq!(time_ms(&given), ms, "{given}");
        }
        for ms in [0, 951_782_399_999, 1_709_164_800_000, 4_102_444_800_123] {
            assert_eq!(time_ms(&json!(iso_time(ms))), Some(ms));
        }
    }

    #[test]
    fn downloads_are_found_and_erased_by_all_that_is_asked() {
        let (_d, mut rt, tok) = with_permissions(r#"["downloads", "history"]"#);
        let bg = page(&rt, "one@x", "bg:one@x", -1);
        let file = |id: u64, url: &str, state: &str, total: i64, private: bool| crate::downloads::DownloadRecord {
            id,
            url: url.into(),
            path: format!("/none/{id}.bin"),
            mime: String::new(),
            total,
            received: total,
            state: state.into(),
            started: id as i64 * 1000,
            finished: 0,
            private,
            by: String::new(),
            how: String::new(),
        };
        for d in [
            file(1, "https://a.example/one", "complete", 10, false),
            file(2, "https://b.example/two", "interrupted", 30, false),
            file(3, "https://b.example/three", "complete", 20, false),
            file(4, "https://b.example/four", "in_progress", 20, false),
            file(5, "https://b.example/secret", "complete", 20, true),
        ] {
            rt.shared.downloads().upsert(d);
        }
        let mut ids = |method: &str, q: Value| -> Vec<u64> {
            let found = reply(&rt.call(&bg, &tok, "bg", method, json!([q]), 1)).unwrap();
            found.as_array().unwrap().iter().filter_map(|i| i.as_u64().or(i["id"].as_u64())).collect()
        };
        assert_eq!(ids("downloads.search", json!({"orderBy": ["-startTime"], "limit": 1})), [4]);
        assert_eq!(ids("downloads.search", json!({"orderBy": "totalBytes"})), [1, 4, 3, 2]);
        assert_eq!(ids("downloads.search", json!({"query": ["B.example", "-two"], "startedBefore": iso_time(4000)})), [3]);
        assert_eq!(ids("downloads.search", json!({"filenameRegex": "/[12]\\.bin$", "totalBytesGreater": 10})), [2]);
        assert_eq!(ids("downloads.erase", json!({"state": "interrupted"})), [2]);
        assert_eq!(ids("downloads.erase", json!({"url": "https://b.example/three"})), [3]);
        assert!(reply(&rt.call(&bg, &tok, "bg", "downloads.erase", json!([{"nonsense": 1}]), 1)).is_err());
        assert_eq!(rt.shared.downloads().items.iter().map(|i| i.id).collect::<Vec<_>>(), [5, 4, 1]);
    }

    #[test]
    fn history_is_deleted_as_asked_and_told_of() {
        let (_d, mut rt, tok) = with_permissions(r#"["history"]"#);
        let bg = page(&rt, "one@x", "bg:one@x", -1);
        rt.call(&bg, &tok, "bg", "_.register", json!([{"kind": "background"}]), 1);
        rt.call(&bg, &tok, "bg", "_.listen", json!(["history.onVisitRemoved"]), 1);
        rt.call(&bg, &tok, "bg", "_.ready", json!([]), 1);
        for url in ["https://a.example/", "https://b.example/"] {
            crate::history::add_visit(&rt.shared.db(), url, "").unwrap();
        }
        let left = |rt: &Runtime| crate::history::urls(&rt.shared.db()).unwrap().len();
        // (Dates, and nothing to go by, which was taken for "from 1970 to 1970" or all.)
        for (args, stays) in [(json!([{}]), 2), (json!([{"startTime": "2001-01-01T00:00:00Z", "endTime": "2001-01-02T00:00:00Z"}]), 2)] {
            rt.call(&bg, &tok, "bg", "history.deleteRange", args, 1);
            assert_eq!(left(&rt), stays);
        }
        rt.may_clear_history = Box::new(|| false);
        assert!(reply(&rt.call(&bg, &tok, "bg", "history.deleteAll", json!([]), 1)).is_err());
        assert!(reply(&rt.call(&bg, &tok, "bg", "history.deleteUrl", json!([{"url": "https://a.example/"}]), 1)).is_err());
        assert_eq!(left(&rt), 2);
        rt.may_clear_history = Box::new(|| true);
        let fx = rt.call(&bg, &tok, "bg", "history.deleteRange", json!([{"startTime": "2001-01-01T00:00:00Z", "endTime": 4e12}]), 1);
        assert_eq!(left(&rt), 0);
        let told = format!("{fx:?}");
        assert!(told.contains("history.onVisitRemoved") && told.contains("https://b.example/"), "{told}");
    }

    /// The extension "one@x" with these permissions.
    fn with_permissions(permissions: &str) -> (tempfile::TempDir, Runtime, String) {
        let dir = tempfile::tempdir().unwrap();
        let mut rt = Runtime::new(Shared::temporary(dir.path()).unwrap()).unwrap();
        let manifest = format!(
            r#"{{"manifest_version":2,"name":"One","version":"1","browser_specific_settings":{{"gecko":{{"id":"one@x"}}}},"permissions":{permissions},"background":{{"scripts":["bg.js"]}}}}"#
        );
        rt.registry.install_xpi(&make_xpi(&[("manifest.json", manifest.as_str())]), "file", "").unwrap();
        rt.on_installed("one@x", false, "", false);
        let tok = rt.token_of("one@x").unwrap().to_owned();
        (dir, rt, tok)
    }

    #[test]
    fn a_proxy_is_refused_with_a_word() {
        let dir = tempfile::tempdir().unwrap();
        let mut rt = Runtime::new(Shared::temporary(dir.path()).unwrap()).unwrap();
        let manifest = r#"{"manifest_version":2,"name":"One","version":"1","browser_specific_settings":{"gecko":{"id":"one@x"}},
            "optional_permissions":["proxy","nativeMessaging","bookmarks"],"background":{"scripts":["bg.js"]}}"#;
        rt.registry.install_xpi(&make_xpi(&[("manifest.json", manifest)]), "file", "").unwrap();
        rt.on_installed("one@x", false, "", false);
        let tok = rt.token_of("one@x").unwrap().to_owned();
        let bg = page(&rt, "one@x", "bg:one@x", -1);
        let mut asked = |what: Value| match &rt.call(&bg, &tok, "bg", "permissions.request", json!([{"permissions": what}]), 1)[..] {
            [Effect::Ui { method, args, .. }] => (method.clone(), args["refused"].clone()),
            other => panic!("{other:?}"),
        };
        assert_eq!(asked(json!(["bookmarks"])), ("permissions.request".into(), Value::Null));
        assert_eq!(asked(json!(["proxy"])), ("permissions.refused".into(), json!("proxy")));
        assert_eq!(asked(json!(["nativeMessaging", "proxy"])), ("permissions.refused".into(), json!("proxy")));
        // Nor is it there from a Kite that still granted it, whichever way it is looked at.
        rt.registry.grant_optional("one@x", &["proxy".into(), "bookmarks".into()], true).unwrap();
        assert_eq!(rt.registry.get("one@x").unwrap().info.granted_optional, ["bookmarks"]);
        rt.registry.get_mut("one@x").unwrap().info.granted_optional.push("proxy".into());
        rt.registry.save().unwrap();
        let again = crate::webext::registry::Registry::open(rt.registry.dir().into());
        assert_eq!(again.get("one@x").unwrap().info.granted_optional, ["bookmarks"]);
        // One that requires it is installed, and says so.
        let (_d, rt, _) = with_permissions(r#"["proxy"]"#);
        assert!(rt.registry.get("one@x").unwrap().manifest.permission_warnings()[0].contains("does nothing in Kite"));
    }

    /// An extension that is allowed on one site, and may register scripts and watch requests.
    fn one_site() -> (tempfile::TempDir, Runtime, String) {
        with_permissions(r#"["scripting","webRequest","https://one.example/*"]"#)
    }

    #[test]
    fn a_registered_script_stays_on_the_extensions_sites() {
        let (_d, mut rt, tok) = one_site();
        let bg = page(&rt, "one@x", "bg:one@x", -1);
        let script = |matches: Value| json!([[{"id": "s", "matches": matches, "js": ["c.js"]}]]);
        assert!(reply(&rt.call(&bg, &tok, "bg", "scripting.registerContentScripts", script(json!(["https://one.example/*"])), 1)).is_ok());
        // Not to another site when registered, and not afterwards either.
        assert!(reply(&rt.call(&bg, &tok, "bg", "scripting.registerContentScripts", script(json!(["<all_urls>"])), 2)).is_err());
        for wider in [json!(["<all_urls>"]), json!(["https://one.example/*", "https://bank.example/*"]), json!(["*://*/*"])] {
            assert!(
                reply(&rt.call(&bg, &tok, "bg", "scripting.updateContentScripts", script(wider.clone()), 3)).unwrap_err().contains("host permission"),
                "{wider}"
            );
        }
        assert_eq!(rt.dynamic_scripts("one@x")[0]["matches"], json!(["https://one.example/*"]), "as it was");
        // Nor a pattern that would be two lines of the script's header.
        for key in ["matches", "excludeMatches", "includeGlobs", "excludeGlobs"] {
            let mut two_lines = json!({"id": "s", "matches": ["https://one.example/*"]});
            two_lines[key] = json!(["https://one.example/*\n// @match *://*/*"]);
            assert!(reply(&rt.call(&bg, &tok, "bg", "scripting.updateContentScripts", json!([[two_lines]]), 4)).is_err(), "{key}");
        }
        // What it may change, it still can.
        assert!(reply(&rt.call(
            &bg,
            &tok,
            "bg",
            "scripting.updateContentScripts",
            json!([[{"id": "s", "matches": ["https://one.example/a/*"], "runAt": "document_start"}]]),
            5
        ))
        .is_ok());
        assert_eq!(rt.dynamic_scripts("one@x")[0]["matches"], json!(["https://one.example/a/*"]));
    }

    #[test]
    fn listening_to_requests_takes_the_permissions_for_it() {
        let (_d, mut rt, tok) = one_site();
        let bg = page(&rt, "one@x", "bg:one@x", -1);
        let listen = |extra: Value| json!(["onBeforeRequest", {"urls": ["https://one.example/*"]}, extra]);
        assert!(reply(&rt.call(&bg, &tok, "bg", "webRequest._listen", listen(json!([])), 1)).is_ok());
        // (It has webRequest, not webRequestBlocking.)
        assert!(reply(&rt.call(&bg, &tok, "bg", "webRequest._listen", listen(json!(["blocking"])), 2)).unwrap_err().contains("webRequestBlocking"));
        // And one without either hears of nothing.
        let (_d2, mut other, tok2) = with_permissions(r#"["https://one.example/*"]"#);
        let bg2 = page(&other, "one@x", "bg:one@x", -1);
        assert!(reply(&other.call(&bg2, &tok2, "bg", "webRequest._listen", listen(json!([])), 3)).unwrap_err().contains("webRequest"));
        assert!(!other.has_web_request_listeners());
    }

    #[test]
    fn a_request_is_only_sent_on_to_the_web_or_the_extensions_own_files() {
        let (_d, rt, _tok) = one_site();
        let own = rt.registry.get("one@x").unwrap().url("blocked.html");
        for (to, page_load, sub) in [
            ("https://elsewhere.example/x", true, true),
            ("http://elsewhere.example/x", true, true),
            (own.as_str(), true, true),
            // A stand-in for what a page loads into itself, not a page of its own.
            ("data:text/javascript,0", false, true),
            ("file:///etc/passwd", false, false),
            ("FILE:///etc/passwd", false, false),
            ("kite:config", false, false),
            ("kite:start?add=evil.example", false, false),
            (" javascript:alert(1)", false, false),
            ("view-source:https://kde.org/", false, false),
            ("chrome://gpu", false, false),
            ("moz-extension://00000000-0000-4000-8000-000000000000/page.html", false, false),
            ("", false, false),
        ] {
            assert_eq!(rt.redirect_allowed("one@x", to, true), page_load, "a page load to {to:?}");
            assert_eq!(rt.redirect_allowed("one@x", to, false), sub, "another request to {to:?}");
        }
        assert!(!rt.redirect_allowed("nobody@x", "https://kde.org/", false));
    }

    #[test]
    fn another_extensions_connection_is_told_as_that() {
        let (_d, mut rt, tok, other) = private_setup();
        let mine = bg(&rt, "t@x");
        let theirs = bg(&rt, "a@x");
        for (origin, token, ctx) in [(&mine, &tok, "bg-t"), (&theirs, &other, "bg-a")] {
            rt.call(origin, token, ctx, "_.register", json!([{"kind": "background"}]), 1);
            rt.call(origin, token, ctx, "_.ready", json!([]), 2);
        }
        let told = |fx: &[Effect]| {
            fx.iter().find_map(|e| {
                if let Effect::Deliver { view, payload, .. } = e {
                    Some((view.clone(), payload["type"].as_str().unwrap_or_default().to_owned(), payload["sender"]["id"].clone()))
                } else {
                    None
                }
            })
        };
        // a@x connects to t@x: for t@x's onConnectExternal, with who it is.
        let fx = rt.call(&theirs, &other, "bg-a", "runtime.connect", json!(["p1", "t@x", {"name": "n"}]), 3);
        assert_eq!(told(&fx), Some(("bg:t@x".into(), "connectExternal".into(), json!("a@x"))));
        // One of t@x's own pages connecting is a connection of its own.
        let popup = page(&rt, "t@x", "popup:t@x", 1);
        rt.call(&popup, &tok, "pop", "_.register", json!([{"kind": "popup"}]), 4);
        let fx = rt.call(&popup, &tok, "pop", "runtime.connect", json!(["p2", "", {"name": "n"}]), 5);
        assert_eq!(told(&fx), Some(("bg:t@x".into(), "connect".into(), json!("t@x"))));
        // A content script speaks to its own extension, not to another in its name.
        let web = Origin { view: "tab:5".into(), tab_id: 5, window_id: 1, document: "https://kde.org/".into() };
        rt.call(&web, &other, "cs", "_.register", json!([{"kind": "tab"}]), 6);
        assert!(reply(&rt.call(&web, &other, "cs", "runtime.connect", json!(["p3", "t@x", {}]), 7)).unwrap_err().contains("content scripts"));
        assert!(reply(&rt.call(&web, &other, "cs", "runtime.sendMessage", json!(["t@x", "hi"]), 8)).unwrap_err().contains("content scripts"));
        assert!(told(&rt.call(&web, &other, "cs", "runtime.connect", json!(["p4", "", {}]), 9))
            .is_some_and(|(view, kind, _)| view == "bg:a@x" && kind == "connect"));
    }

    #[test]
    fn opening_a_download_takes_its_own_permission() {
        let record = |id: u64, private: bool| crate::downloads::DownloadRecord {
            id,
            url: "https://kde.org/f".into(),
            path: format!("/tmp/f{id}"),
            mime: String::new(),
            total: 1,
            received: 1,
            state: "complete".into(),
            started: 0,
            finished: 1,
            private,
            by: String::new(),
            how: String::new(),
        };
        let opens = |fx: &[Effect]| {
            fx.iter()
                .any(|e| matches!(e, Effect::Ui { method, .. } if method == "downloads.open" || method == "downloads.show" || method == "downloads.cancel"))
        };
        // With "downloads" alone: shown in its folder, not opened.
        let (_d, mut rt, tok) = with_permissions(r#"["downloads"]"#);
        rt.shared.downloads().upsert(record(1, false));
        rt.shared.downloads().upsert(record(2, true));
        let bg = page(&rt, "one@x", "bg:one@x", -1);
        assert!(reply(&rt.call(&bg, &tok, "bg", "downloads.open", json!([1]), 1)).unwrap_err().contains("downloads.open"));
        assert!(opens(&rt.call(&bg, &tok, "bg", "downloads.show", json!([1]), 2)));
        // A private window's download isn't the extension's to show, stop or open; nor one that isn't there.
        for (call, id) in [("downloads.show", 2), ("downloads.cancel", 2), ("downloads.show", 99)] {
            assert!(reply(&rt.call(&bg, &tok, "bg", call, json!([id]), 3)).unwrap_err().contains("Invalid download id"), "{call} {id}");
        }
        // With the permission to open: its own downloads, still not a private one.
        let (_d2, mut rt, tok) = with_permissions(r#"["downloads", "downloads.open"]"#);
        rt.shared.downloads().upsert(record(1, false));
        rt.shared.downloads().upsert(record(2, true));
        let bg = page(&rt, "one@x", "bg:one@x", -1);
        assert!(opens(&rt.call(&bg, &tok, "bg", "downloads.open", json!([1]), 4)));
        assert!(reply(&rt.call(&bg, &tok, "bg", "downloads.open", json!([2]), 5)).is_err());
    }

    #[test]
    fn an_api_that_takes_a_permission_isnt_there_without_it() {
        let (_d, mut rt, tok) = with_permissions(r#"["tabs"]"#);
        let bg = page(&rt, "one@x", "bg:one@x", -1);
        for (method, args) in [
            ("notifications.create", json!(["n", {"title": "t", "message": "m"}])),
            ("menus.create", json!([{"id": "m", "title": "t"}])),
            ("contextMenus.create", json!([{"id": "m", "title": "t"}])),
            ("sessions.restore", json!([])),
            ("search.search", json!([{"query": "q"}])),
            ("identity.launchWebAuthFlow", json!([{"url": "https://login.example/"}])),
            ("clipboard.setImageData", json!(["", "png"])),
            ("alarms.create", json!(["a", {"delayInMinutes": 1}])),
            ("scripting.executeScript", json!([{"target": {"tabId": 1}, "func": "() => 1"}])),
        ] {
            assert!(reply(&rt.call(&bg, &tok, "bg", method, args, 1)).unwrap_err().contains("permission"), "{method}");
        }
        // Either name of the menus permission will do, for either name of the API.
        let (_d2, mut rt, tok) = with_permissions(r#"["contextMenus", "identity"]"#);
        let bg = page(&rt, "one@x", "bg:one@x", -1);
        assert!(reply(&rt.call(&bg, &tok, "bg", "menus.create", json!([{"id": "m", "title": "t"}]), 2)).is_ok());
        // A sign-in window is for a page on the web.
        for elsewhere in ["file:///etc/passwd", "kite:config", "javascript:0", ""] {
            assert!(reply(&rt.call(&bg, &tok, "bg", "identity.launchWebAuthFlow", json!([{"url": elsewhere}]), 3)).is_err(), "{elsewhere:?}");
        }
        assert!(rt
            .call(&bg, &tok, "bg", "identity.launchWebAuthFlow", json!([{"url": "https://login.example/"}]), 4)
            .iter()
            .any(|e| matches!(e, Effect::Ui { method, .. } if method == "identity.launchWebAuthFlow")));
    }

    #[test]
    fn a_popup_and_an_icon_are_the_extensions_own() {
        let (_d, mut rt, tok) = setup();
        let bg = page(&rt, "t@x", "bg:t@x", -1);
        let base = rt.registry.get("t@x").unwrap().base_url();
        for elsewhere in
            ["https://evil.example/popup.html", "kite://config", "file:///etc/passwd", "moz-extension://00000000-0000-4000-8000-000000000000/p.html"]
        {
            assert!(reply(&rt.call(&bg, &tok, "bg", "browserAction.setPopup", json!([{"popup": elsewhere}]), 1)).is_err(), "{elsewhere}");
            assert!(reply(&rt.call(&bg, &tok, "bg", "sidebarAction.setPanel", json!([{"panel": elsewhere}]), 2)).is_err(), "{elsewhere}");
        }
        assert!(reply(&rt.call(&bg, &tok, "bg", "browserAction.setPopup", json!([{"popup": "popup.html"}]), 3)).is_ok());
        assert_eq!(reply(&rt.call(&bg, &tok, "bg", "browserAction.getPopup", json!([{}]), 4)), Ok(json!(format!("{base}popup.html"))));
        assert!(reply(&rt.call(&bg, &tok, "bg", "browserAction.setPopup", json!([{"popup": format!("{base}other.html")}]), 5)).is_ok());
        // An icon from the web or from this machine's files isn't taken; its own file is.
        let icon = |rt: &Runtime| rt.toolbar_json(-1, false)[0]["icon"].clone();
        rt.call(&bg, &tok, "bg", "browserAction.setIcon", json!([{"path": "icons/a.png"}]), 6);
        assert_eq!(icon(&rt), json!(format!("{base}icons/a.png")));
        for elsewhere in ["https://tracker.example/pixel.png", "file:///home/u/photo.png"] {
            rt.call(&bg, &tok, "bg", "browserAction.setIcon", json!([{"path": elsewhere}]), 7);
            assert_ne!(icon(&rt), json!(elsewhere), "{elsewhere}");
        }
    }

    #[test]
    fn a_page_closes_what_shows_it() {
        let (_d, mut rt, tok) = setup();
        let closes = |fx: &[Effect]| {
            fx.iter().find_map(|e| match e {
                Effect::Ui { method, args, .. } if method == "view.close" => Some(args.clone()),
                _ => None,
            })
        };
        // window.close() in the popup, and in the extension's page in a tab.
        let popup = page(&rt, "t@x", "popup:t@x", 1);
        rt.call(&popup, &tok, "p", "_.register", json!([{"kind": "popup"}]), 1);
        assert_eq!(closes(&rt.call(&popup, &tok, "p", "_.close", json!([]), 2)), Some(json!({"kind": "popup", "tabId": -1})));
        let tab = Origin { view: "tab:7".into(), tab_id: 7, window_id: 1, document: rt.registry.get("t@x").unwrap().url("page.html") };
        rt.call(&tab, &tok, "t", "_.register", json!([{"kind": "tab"}]), 3);
        assert_eq!(closes(&rt.call(&tab, &tok, "t", "_.close", json!([]), 4)), Some(json!({"kind": "tab", "tabId": 7})));
        // A background page stays, and so does the tab around the extension's page in a frame.
        let bg = page(&rt, "t@x", "bg:t@x", -1);
        rt.call(&bg, &tok, "bg", "_.register", json!([{"kind": "background"}]), 5);
        assert_eq!(closes(&rt.call(&bg, &tok, "bg", "_.close", json!([]), 6)), None);
        rt.call(&tab, &tok, "f", "_.register", json!([{"kind": "frame", "frameId": 1}]), 7);
        assert_eq!(closes(&rt.call(&tab, &tok, "f", "_.close", json!([]), 8)), None);
        // A content script closes nothing, whatever it says it is.
        let web = Origin { view: "tab:5".into(), tab_id: 5, window_id: 1, document: "https://kde.org/".into() };
        rt.call(&web, &tok, "cs", "_.register", json!([{"kind": "tab"}]), 9);
        let fx = rt.call(&web, &tok, "cs", "_.close", json!([]), 10);
        assert!(closes(&fx).is_none() && reply(&fx).is_err());
    }

    #[test]
    fn a_context_is_where_the_engine_has_it() {
        let own = "moz-extension://0a1b/popup.html";
        // What it says, where the engine agrees or names no site.
        assert_eq!(context_url("https://kde.org/a?b#c", "https://kde.org/", true), "https://kde.org/a?b#c");
        assert_eq!(context_url("https://kde.org/frame.html", "https://kde.org", true), "https://kde.org/frame.html");
        assert_eq!(context_url("https://kde.org/frame.html", "null", true), "https://kde.org/frame.html");
        assert_eq!(context_url("about:blank", "https://kde.org", true), "about:blank");
        assert_eq!(context_url("blob:https://kde.org/1-2", "https://kde.org", true), "blob:https://kde.org/1-2");
        assert_eq!(context_url("file:///home/me/a.html", "file:///home/me/a.html", true), "file:///home/me/a.html");
        assert_eq!(context_url(own, "moz-extension://0a1b", false), own);
        assert_eq!(context_url("", own, false), own);
        // Not another site's, and never one of the extension's pages from a content script.
        assert_eq!(context_url("https://bank.example/", "https://evil.example/x", true), "https://evil.example/x");
        assert_eq!(context_url(own, "https://evil.example/x", true), "https://evil.example/x");
        assert_eq!(context_url("blob:https://bank.example/1", "https://evil.example", true), "https://evil.example");
        assert_eq!(context_url(own, "null", true), "null");
        assert_eq!(context_url(own, "", true), "");
        assert_eq!(context_url("https://kde.org:8443/", "https://kde.org/", true), "https://kde.org/");
    }

    #[test]
    fn a_content_script_cannot_pose_as_a_page_to_its_extension() {
        let (_d, mut rt, tok) = setup();
        let bg = page(&rt, "t@x", "bg:t@x", -1);
        rt.call(&bg, &tok, "bg", "_.register", json!([{"kind": "background"}]), 1);
        rt.call(&bg, &tok, "bg", "_.ready", json!([]), 1);
        rt.call(&bg, &tok, "bg", "_.listen", json!(["runtime.onMessage", true]), 1);
        let popup = rt.registry.get("t@x").unwrap().url("popup.html");
        let web = Origin { view: "tab:5".into(), tab_id: 5, window_id: 1, document: "https://evil.example/page".into() };
        rt.call(&web, &tok, "cs", "_.register", json!([{"kind": "popup", "url": popup}]), 1);
        let fx = rt.call(&web, &tok, "cs", "runtime.sendMessage", json!([{"hello": 1}]), 2);
        let sender = fx
            .iter()
            .find_map(|e| match e {
                Effect::Deliver { payload, .. } if payload.get("sender").is_some() => Some(payload["sender"].clone()),
                _ => None,
            })
            .unwrap_or_else(|| panic!("a message with its sender: {fx:?}"));
        assert_eq!(sender["url"], "https://evil.example/page");
        assert_eq!(sender["origin"], "https://evil.example");
        assert_eq!(sender["envType"], "content_child");
    }

    #[test]
    fn an_extension_past_the_last_world_gets_none() {
        let (_d, mut rt, _tok) = setup();
        assert_eq!(rt.world_of("t@x"), Some(10));
        rt.next_world = LAST_WORLD;
        rt.prepare_extension("last@x");
        rt.prepare_extension("late@x");
        assert_eq!(rt.world_of("last@x"), Some(LAST_WORLD));
        assert_eq!(rt.world_of("late@x"), None);
        // (And the first keeps its own.)
        rt.prepare_extension("t@x");
        assert_eq!(rt.world_of("t@x"), Some(10));
    }

    #[test]
    fn session_storage_is_for_pages_unless_opened() {
        let (_d, mut rt, tok) = setup();
        let bg = page(&rt, "t@x", "bg:t@x", -1);
        let web = Origin { view: "tab:5".into(), tab_id: 5, window_id: 1, document: "https://kde.org/".into() };
        rt.call(&web, &tok, "cs", "_.register", json!([{"kind": "content", "url": "https://kde.org/"}]), 1);
        rt.call(&web, &tok, "cs", "_.listen", json!(["storage.onChanged", true]), 1);
        let heard = |fx: &[Effect]| fx.iter().any(|e| matches!(e, Effect::Deliver { view, .. } if view == "tab:5"));
        // The vault key of a password manager, say.
        assert!(!heard(&rt.call(&bg, &tok, "bg", "storage.session.set", json!([{"key": "secret"}]), 2)));
        assert!(reply(&rt.call(&web, &tok, "cs", "storage.session.get", json!(["key"]), 3)).is_err());
        assert!(reply(&rt.call(&web, &tok, "cs", "storage.session.set", json!([{"key": "x"}]), 4)).is_err());
        assert!(heard(&rt.call(&bg, &tok, "bg", "storage.local.set", json!([{"k": 1}]), 5)));
        // The extension's own choice opens it.
        rt.call(&bg, &tok, "bg", "storage.session.setAccessLevel", json!([{"accessLevel": "TRUSTED_AND_UNTRUSTED_CONTEXTS"}]), 6);
        assert_eq!(reply(&rt.call(&web, &tok, "cs", "storage.session.get", json!(["key"]), 7)), Ok(json!({"key": "secret"})));
        assert!(heard(&rt.call(&bg, &tok, "bg", "storage.session.set", json!([{"key": "new"}]), 8)));
        rt.call(&bg, &tok, "bg", "storage.session.setAccessLevel", json!([{"accessLevel": "TRUSTED_CONTEXTS"}]), 9);
        assert!(reply(&rt.call(&web, &tok, "cs", "storage.session.get", json!(["key"]), 10)).is_err());
    }

    #[test]
    fn an_extensions_own_requests_are_not_told_to_others() {
        let (_d, mut rt, tok, other) = private_setup();
        // "a@x" watches everything it may.
        let watcher = bg(&rt, "a@x");
        rt.call(&watcher, &other, "bg", "_.register", json!([{"kind": "background"}]), 1);
        rt.call(&watcher, &other, "bg", "webRequest._listen", json!(["onBeforeRequest", {"urls": ["<all_urls>"]}, []]), 2);
        rt.call(&watcher, &other, "bg", "webRequest._listen", json!(["onBeforeRequest", {"urls": ["<all_urls>"]}, ["blocking"]]), 3);
        let own = bg(&rt, "t@x");
        rt.call(&own, &tok, "bg-t", "_.register", json!([{"kind": "background"}]), 1);
        rt.call(&own, &tok, "bg-t", "webRequest._listen", json!(["onBeforeRequest", {"urls": ["<all_urls>"]}, []]), 2);
        let heard_by = |fx: &[Effect]| {
            let mut views = fx.iter().filter_map(|e| if let Effect::Deliver { view, .. } = e { Some(view.clone()) } else { None }).collect::<Vec<_>>();
            views.sort();
            views
        };
        let base = rt.registry.get("t@x").unwrap().base_url();
        let page_origin = base.trim_end_matches('/').to_owned();
        let details = json!({"url": "wss://sync.example/socket?key=abc", "type": "websocket", "tabId": -1});
        // A web page's request: both hear of it, and the blocking listener is asked.
        assert_eq!(rt.request_owner("https://site.example", "https://site.example/"), None);
        let (fx, ask) = rt.web_request(&details, false, None);
        assert_eq!(heard_by(&fx), ["bg:a@x", "bg:t@x"]);
        assert_eq!(ask, ["a@x"]);
        // One of t@x's pages asking: only t@x.
        let owner = rt.request_owner(&page_origin, &format!("{base}bg.html"));
        assert_eq!(owner.as_deref(), Some("t@x"));
        let (fx, ask) = rt.web_request(&details, false, owner.as_deref());
        assert_eq!(heard_by(&fx), ["bg:t@x"]);
        assert!(ask.is_empty());
        // A web frame inside one of its pages: its too.
        assert_eq!(rt.request_owner("https://site.example", &format!("{base}popup.html")).as_deref(), Some("t@x"));
        // An extension page that is nobody's (any more): nobody hears.
        let gone = rt.request_owner("moz-extension://00000000-0000-4000-8000-000000000000", "");
        assert_eq!(gone.as_deref(), Some(""));
        let (fx, ask) = rt.web_request(&details, false, gone.as_deref());
        assert!(fx.is_empty() && ask.is_empty());
    }

    #[test]
    fn detects_content_blocking_extensions() {
        let (_d, mut rt, tok) = setup();
        let bg = page(&rt, "t@x", "bg:t@x", -1);
        let listen =
            |rt: &mut Runtime, filter: Value, extra: Value| rt.call(&bg, &tok, "bg", "webRequest._listen", json!(["onBeforeRequest", filter, extra]), 1);
        assert_eq!(rt.content_blocker(), None);
        // Observing, or blocking only some sites, isn't content blocking.
        listen(&mut rt, json!({"urls": ["<all_urls>"]}), json!([]));
        listen(&mut rt, json!({"urls": ["*://*.example.com/*"]}), json!(["blocking"]));
        assert_eq!(rt.content_blocker(), None);
        // uBlock Origin's listener.
        listen(&mut rt, json!({"urls": ["http://*/*", "https://*/*"]}), json!(["blocking"]));
        assert_eq!(rt.content_blocker(), Some("T"));
        rt.call(&bg, &tok, "bg", "webRequest._unlisten", json!(["onBeforeRequest", true]), 2);
        rt.call(&bg, &tok, "bg", "webRequest._unlisten", json!(["onBeforeRequest", true]), 3);
        assert_eq!(rt.content_blocker(), None);
        // A large declarativeNetRequest ruleset (uBO Lite and other MV3 blockers).
        let rules: Vec<Value> = (1..=1000).map(|i| json!({"id": i, "action": {"type": "block"}, "condition": {"urlFilter": format!("ads{i}.")}})).collect();
        rt.dnr.get_mut("t@x").unwrap().dynamic_rules = dnr::parse_rules(&json!(rules)).0;
        assert_eq!(rt.content_blocker(), Some("T"));
    }

    #[test]
    fn auth_and_storage() {
        let (_d, mut rt, tok) = setup();
        let o = page(&rt, "t@x", "bg:t@x", -1);
        assert!(reply(&rt.call(&o, "bogus", "c1", "storage.local.get", json!([null]), 1)).is_err());
        rt.call(&o, &tok, "c1", "_.register", json!([{"kind": "background", "url": "moz-extension://x/bg.html"}]), 1);
        let changed = |fx: &[Effect]| fx.iter().any(|e| matches!(e, Effect::Deliver { payload, .. } if payload["name"] == "storage.onChanged"));
        // Nobody listens: no event (its payload can be megabytes).
        let fx = rt.call(&o, &tok, "c1", "storage.local.set", json!([{"k": 0}]), 2);
        assert_eq!(reply(&fx), Ok(Value::Null));
        assert!(!changed(&fx));
        // A listener: the event comes.
        rt.call(&o, &tok, "c1", "_.listen", json!(["storage.onChanged", true]), 2);
        let fx = rt.call(&o, &tok, "c1", "storage.local.set", json!([{"k": 1}]), 2);
        assert!(changed(&fx));
        // A listener announced before the context registered counts too.
        rt.call(&o, &tok, "c2", "_.listen", json!(["storage.local.onChanged", true]), 2);
        rt.call(&o, &tok, "c2", "_.register", json!([{"kind": "popup", "url": "moz-extension://x/p.html"}]), 1);
        let fx = rt.call(&o, &tok, "c1", "storage.local.set", json!([{"k": 2}]), 2);
        assert!(fx
            .iter()
            .any(|e| matches!(e, Effect::Deliver { payload, ctxs, .. } if payload["name"] == "storage.local.onChanged" && ctxs == &vec!["c2".to_string()])));
        rt.call(&o, &tok, "c1", "_.listen", json!(["storage.onChanged", false]), 2);
        assert!(!changed(&rt.call(&o, &tok, "c1", "storage.local.set", json!([{"k": 1}]), 2)));
        assert_eq!(reply(&rt.call(&o, &tok, "c1", "storage.local.get", json!(["k"]), 3)), Ok(json!({"k": 1})));
    }

    #[test]
    fn messaging_and_ports() {
        let (_d, mut rt, tok) = setup();
        let bg = page(&rt, "t@x", "bg:t@x", 1);
        let tab = Origin { view: "tab:5".into(), tab_id: 5, window_id: 1, document: "https://kde.org/".into() };
        rt.browser_event("tabCreated", &json!({"tab": {"id": 5, "windowId": 1, "index": 0, "url": "https://kde.org/", "title": "KDE", "active": true}}));
        rt.call(&bg, &tok, "bg", "_.register", json!([{"kind": "background"}]), 1);
        rt.call(&bg, &tok, "bg", "_.ready", json!([]), 1);
        rt.call(&tab, &tok, "cs", "_.register", json!([{"kind": "content", "url": "https://kde.org/"}]), 1);
        // content -> background
        let fx = rt.call(&tab, &tok, "cs", "runtime.sendMessage", json!(["", {"hi": 1}]), 7);
        let (msg_id, sender) = fx
            .iter()
            .find_map(|e| match e {
                Effect::Deliver { view, payload, .. } if view == "bg:t@x" => Some((payload["msgId"].as_i64().unwrap(), payload["sender"].clone())),
                _ => None,
            })
            .unwrap();
        assert_eq!(sender["tab"]["id"], 5);
        let fx = rt.call(&bg, &tok, "bg", "_.respond", json!([msg_id, "pong", true]), 2);
        assert!(fx.iter().any(|e| matches!(e, Effect::Reply { ctx, call_id: 7, result: Ok(v), .. } if ctx == "cs" && v == "pong")));
        // background -> tab with no listener answering
        let fx = rt.call(&bg, &tok, "bg", "tabs.sendMessage", json!([5, "x"]), 3);
        let id = fx.iter().find_map(|e| if let Effect::Deliver { payload, .. } = e { payload["msgId"].as_i64() } else { None }).unwrap();
        let fx = rt.call(&tab, &tok, "cs", "_.respond", json!([id, null, false]), 4);
        assert!(fx.iter().any(|e| matches!(e, Effect::Reply { call_id: 3, result: Ok(Value::Null), .. })));
        // nobody there
        assert_eq!(reply(&rt.call(&bg, &tok, "bg", "tabs.sendMessage", json!([99, "x"]), 5)), Err(NO_RECEIVER.into()));
        // ports
        let fx = rt.call(&tab, &tok, "cs", "runtime.connect", json!(["p1", "", {"name": "n"}]), 6);
        assert!(fx.iter().any(|e| matches!(e, Effect::Deliver { payload, .. } if payload["type"] == "connect" && payload["name"] == "n")));
        let fx = rt.call(&bg, &tok, "bg", "_.portPost", json!(["p1", 42]), 7);
        assert!(fx.iter().any(|e| matches!(e, Effect::Deliver { view, payload, .. } if view == "tab:5" && payload["message"] == 42)));
        let fx = rt.view_closed("tab:5");
        assert!(fx.iter().any(|e| matches!(e, Effect::Deliver { view, payload, .. } if view == "bg:t@x" && payload["type"] == "portDisconnect")));
    }

    #[test]
    fn styles_and_scripts_go_to_the_frame_they_name() {
        let (_d, mut rt, tok) = setup();
        let bg = page(&rt, "t@x", "bg:t@x", -1);
        rt.call(&bg, &tok, "bg", "_.register", json!([{"kind": "background"}]), 1);
        rt.tabs.insert(5, json!({"id": 5, "url": "https://kde.org/"}));
        let content = |document: &str| Origin { view: "tab:5".into(), tab_id: 5, window_id: 1, document: document.into() };
        rt.call(&content("https://kde.org/"), &tok, "top", "_.register", json!([{"kind": "content", "frameId": 0, "url": "https://kde.org/"}]), 1);
        rt.call(&content("https://ads.example/x"), &tok, "ad", "_.register", json!([{"kind": "content", "frameId": 77, "url": "https://ads.example/x"}]), 1);
        let run = |rt: &mut Runtime, method: &str, args: Value| {
            let fx = rt.call(&bg, &tok, "bg", method, args, 2);
            let asked = fx.iter().find_map(|e| if let Effect::Ui { args, .. } = e { Some(args.clone()) } else { None });
            asked.ok_or_else(|| reply(&fx).unwrap_err())
        };
        // The page itself, as ever: no frame, or its id.
        for details in [json!({"code": "a{}"}), json!({"code": "a{}", "frameId": 0})] {
            assert_eq!(run(&mut rt, "tabs.insertCSS", json!([5, details])).unwrap()["frames"], Value::Null);
        }
        let asked = run(&mut rt, "tabs.insertCSS", json!([5, {"code": "a{}", "frameId": 77}])).unwrap();
        assert_eq!(asked["frames"], json!([{"frameId": 77, "ctx": "ad"}]));
        assert_eq!(asked["ownWorld"], asked["world"]);
        let asked = run(&mut rt, "tabs.executeScript", json!([5, {"code": "1", "frameId": 77}])).unwrap();
        assert_eq!(asked["frames"][0]["ctx"], "ad");
        // Several, the page among them (`scripting`'s `frameIds`).
        let e = rt.registry.get("t@x").unwrap().clone();
        assert_eq!(rt.frames_aimed_at(&e, 5, &[0, 77], &Value::Null, true), Ok(json!([{"frameId": 0, "ctx": ""}, {"frameId": 77, "ctx": "ad"}])));
        // The page's script is ahead of what is known of its tab: it is the script's page.
        rt.call(&content("https://next.example/"), &tok, "new", "_.register", json!([{"kind": "content", "frameId": 0, "url": "https://next.example/"}]), 1);
        let asked = run(&mut rt, "tabs.insertCSS", json!([5, {"code": "a{}", "frameId": 0}])).unwrap();
        assert_eq!((&asked["page"], &asked["checkedUrl"]), (&json!("new"), &json!("https://next.example/")));
        // Gone on to a page it has no script in: the tab's word, not that of one left behind.
        rt.browser_event("tabUpdated", &json!({"tab": {"id": 5, "url": "https://plain.example/"}, "changes": {"url": "https://plain.example/"}}));
        let asked = run(&mut rt, "tabs.insertCSS", json!([5, {"code": "a{}"}])).unwrap();
        assert_eq!((&asked["page"], &asked["checkedUrl"]), (&Value::Null, &json!("https://plain.example/")));
        // One it has no script in: looked for among the tab's (`frames_to_inject`).
        let asked = run(&mut rt, "tabs.insertCSS", json!([5, {"code": "a{}", "frameId": 78}])).unwrap();
        assert_eq!(asked["frames"], json!({"listed": {"ids": [78], "blank": true}}));
        let asked = run(&mut rt, "tabs.insertCSS", json!([5, {"code": "a{}", "allFrames": true}])).unwrap();
        assert_eq!(asked["frames"], json!({"listed": {"ids": null, "blank": false}}));
    }

    #[test]
    fn frames_are_those_the_extension_may_reach() {
        let (_d, mut rt, tok) = setup();
        rt.registry.get_mut("t@x").unwrap().manifest.host_permissions = vec!["https://kde.org/*".into()];
        rt.tabs.insert(5, json!({"id": 5, "url": "https://kde.org/"}));
        // As kweb tells them.
        let listed = json!([
            {"frame": 0, "parent": -1, "url": "https://kde.org/"},
            {"frame": 70, "parent": 0, "url": "https://ads.example/x"},
            {"frame": 71, "parent": 70, "url": "about:blank"},
            {"frame": 72, "parent": 0, "url": "about:srcdoc"},
            {"frame": 73, "parent": 70, "url": "https://kde.org/within"},
        ]);
        let into = |rt: &mut Runtime, asked: Value| rt.frames_to_inject("t@x", 5, &listed, &asked);
        let ids = |v: Value| v.as_array().map(|l| l.iter().map(|f| f["frameId"].as_i64().unwrap()).collect::<Vec<_>>()).ok_or(v["error"].clone());
        // Those of its sites; one without an address is its page's.
        assert_eq!(ids(into(&mut rt, json!({"ids": null, "blank": true}))), Ok(vec![0, 72, 73]));
        assert_eq!(ids(into(&mut rt, json!({"ids": null, "blank": false}))), Ok(vec![0, 73]));
        assert_eq!(ids(into(&mut rt, json!({"ids": [73, 70], "blank": true}))), Ok(vec![73]));
        assert_eq!(ids(into(&mut rt, json!({"ids": [71], "blank": true}))), Err(json!("Missing host permission for the tab or frames")));
        assert_eq!(ids(into(&mut rt, json!({"ids": [0, 9], "blank": true}))), Err(json!("Invalid frame IDs: [9].")));
        let told = rt.frames_told("t@x", 5, &listed, None);
        assert_eq!(told.as_array().unwrap().len(), 5);
        assert_eq!((&told[2]["frameId"], &told[2]["parentFrameId"], &told[2]["url"]), (&json!(71), &json!(70), &json!("about:blank")));
        assert_eq!(rt.frames_told("t@x", 5, &listed, Some(73))["parentFrameId"], 70);
        assert_eq!(rt.frames_told("t@x", 5, &listed, Some(9))["error"], "No frame found with frameId: 9");
        // A tab that shows nothing yet has the page it will show.
        assert_eq!(rt.frames_told("t@x", 5, &json!([]), None)[0]["url"], "https://kde.org/");
        // As QtWebEngine's: their places, for want of numbers.
        let qt = json!([{"url": "https://kde.org/", "parentAt": null}, {"url": "about:blank", "parentAt": 0}]);
        let told = rt.frames_told("t@x", 5, &qt, None);
        assert_eq!((&told[0]["frameId"], &told[0]["parentFrameId"], &told[1]["parentFrameId"]), (&json!(0), &json!(-1), &json!(0)));
        let place = told[1]["frameId"].as_i64().unwrap();
        assert!(place > 0);
        // It holds on when a script of the extension's has come to the frame, with a number of its own.
        let tab = Origin { view: "tab:5".into(), tab_id: 5, window_id: 1, document: "https://kde.org/".into() };
        rt.call(&tab, &tok, "in", "_.register", json!([{"kind": "content", "frameId": 77, "url": "about:blank"}]), 1);
        let qt = json!([{"url": "https://kde.org/", "parentAt": null}, {"url": "about:blank", "parentAt": 0, "ctx": "in"}]);
        assert_eq!(rt.frames_told("t@x", 5, &qt, None)[1]["frameId"], 77);
        for id in [77, place] {
            assert_eq!(rt.frames_to_inject("t@x", 5, &qt, &json!({"ids": [id], "blank": true})), json!([{"at": 1, "frameId": id}]));
        }
    }

    #[test]
    fn some_window_is_always_the_current_one() {
        let (_d, mut rt, tok) = setup();
        let bg = page(&rt, "t@x", "bg:t@x", -1);
        for (tab, window) in [(5, 1), (6, 2)] {
            rt.browser_event("windowCreated", &json!({"window": {"id": window}}));
            rt.browser_event("tabCreated", &json!({"tab": {"id": tab, "windowId": window, "active": true, "url": "https://kde.org/"}}));
        }
        let current = |rt: &mut Runtime, asked: Value| reply(&rt.call(&bg, &tok, "bg", "tabs.query", json!([asked]), 1)).unwrap();
        // Before any window has said that it has the focus.
        assert_eq!(current(&mut rt, json!({"active": true, "currentWindow": true})).as_array().unwrap().len(), 1);
        assert_eq!(current(&mut rt, json!({"active": true, "lastFocusedWindow": true})).as_array().unwrap().len(), 1);
        rt.browser_event("windowFocused", &json!({"windowId": 2}));
        rt.browser_event("windowFocused", &json!({"windowId": 1}));
        assert_eq!(current(&mut rt, json!({"active": true, "currentWindow": true}))[0]["id"], 5);
        // The focus goes to another program, then its window is closed.
        rt.browser_event("windowFocused", &json!({"windowId": -1}));
        assert_eq!(current(&mut rt, json!({"active": true, "currentWindow": true}))[0]["id"], 5);
        rt.browser_event("tabRemoved", &json!({"tabId": 5, "windowId": 1, "windowClosing": true}));
        rt.browser_event("windowRemoved", &json!({"windowId": 1}));
        assert_eq!(current(&mut rt, json!({"active": true, "lastFocusedWindow": true}))[0]["id"], 6);
    }

    #[test]
    fn a_tab_that_goes_to_another_window_is_the_same_one() {
        let (_d, mut rt, tok) = setup();
        let bg = page(&rt, "t@x", "bg:t@x", -1);
        rt.call(&bg, &tok, "bg", "_.register", json!([{"kind": "background"}]), 1);
        for event in ["tabs.onDetached", "tabs.onAttached", "tabs.onCreated", "tabs.onRemoved"] {
            rt.call(&bg, &tok, "bg", "_.listen", json!([event]), 2);
        }
        let tab = |window: i64| json!({"id": 5, "windowId": window, "index": 0, "url": "https://kde.org/", "title": "KDE", "active": true});
        rt.browser_event("tabCreated", &json!({"tab": tab(1)}));
        let told = |fx: Vec<Effect>| format!("{fx:?}");
        let left = told(rt.browser_event("tabDetached", &json!({"tabId": 5, "windowId": 1, "oldPosition": 0})));
        assert!(left.contains("tabs.onDetached") && left.contains("oldWindowId") && !left.contains("tabs.onRemoved"), "{left}");
        let came = told(rt.browser_event("tabAttached", &json!({"tab": tab(2)})));
        assert!(came.contains("tabs.onAttached") && came.contains("newWindowId") && !came.contains("tabs.onCreated"), "{came}");
        assert_eq!(rt.tabs[&5]["windowId"], 2);
    }

    #[test]
    fn native_messaging_needs_its_permission_and_a_page() {
        let (_d, mut rt, tok) = setup();
        let bg = page(&rt, "t@x", "bg:t@x", -1);
        rt.call(&bg, &tok, "bg", "_.register", json!([{"kind": "background"}]), 1);
        // ("t@x" didn't ask for it.)
        assert!(reply(&rt.call(&bg, &tok, "bg", "runtime.connectNative", json!(["n1", "h"]), 2)).unwrap_err().contains("nativeMessaging"));
        assert!(reply(&rt.call(&bg, &tok, "bg", "runtime.sendNativeMessage", json!(["h", {}]), 3)).unwrap_err().contains("nativeMessaging"));
    }

    fn native_setup() -> (tempfile::TempDir, Runtime, String, Origin) {
        let dir = tempfile::tempdir().unwrap();
        let shared = Shared::temporary(dir.path()).unwrap();
        let mut rt = Runtime::new(shared).unwrap();
        let xpi = make_xpi(&[(
            "manifest.json",
            r#"{"manifest_version":2,"name":"N","version":"1","browser_specific_settings":{"gecko":{"id":"n@x"}},
               "permissions":["nativeMessaging"],"background":{"scripts":["bg.js"]}}"#,
        )]);
        rt.registry.install_xpi(&xpi, "file", "").unwrap();
        rt.on_installed("n@x", false, "", false);
        let tok = rt.token_of("n@x").unwrap().to_owned();
        let bg = page(&rt, "n@x", "bg:n@x", -1);
        rt.call(&bg, &tok, "bg", "_.register", json!([{"kind": "background"}]), 1);
        (dir, rt, tok, bg)
    }

    fn native_ops(fx: &[Effect]) -> Vec<NativeOp> {
        fx.iter().filter_map(|e| if let Effect::Native(op) = e { Some(op.clone()) } else { None }).collect()
    }

    #[test]
    fn native_port_carries_messages_both_ways() {
        let (_d, mut rt, tok, bg) = native_setup();
        let fx = rt.call(&bg, &tok, "bg", "runtime.connectNative", json!(["n1", "org.host"]), 2);
        assert_eq!(native_ops(&fx), vec![NativeOp::Connect { port: "n1".into(), ext: "n@x".into(), host: "org.host".into() }]);
        assert_eq!(reply(&fx), Ok(Value::Null));
        let fx = rt.call(&bg, &tok, "bg", "_.portPost", json!(["n1", {"a": 1}]), 3);
        assert_eq!(native_ops(&fx), vec![NativeOp::Post { port: "n1".into(), message: json!({"a": 1}) }]);
        let fx = rt.native_message("n1", json!({"b": 2}));
        assert!(fx.iter().any(
            |e| matches!(e, Effect::Deliver { view, payload, .. } if view == "bg:n@x" && payload["type"] == "portMessage" && payload["message"]["b"] == 2)
        ));
        // Disconnecting ends the host, and nothing arrives after.
        let fx = rt.call(&bg, &tok, "bg", "_.portDisconnect", json!(["n1"]), 4);
        assert_eq!(native_ops(&fx), vec![NativeOp::Close { port: "n1".into() }]);
        assert!(rt.native_message("n1", json!(1)).is_empty());
        assert!(rt.native_closed("n1", None).is_empty());
        assert!(reply(&rt.call(&bg, &tok, "bg", "_.portPost", json!(["n1", 1]), 5)).is_err());
    }

    #[test]
    fn native_host_ends_or_its_page_does() {
        let (_d, mut rt, tok, bg) = native_setup();
        rt.call(&bg, &tok, "bg", "runtime.connectNative", json!(["n1", "h"]), 2);
        let fx = rt.native_closed("n1", Some("boom".into()));
        assert!(fx.iter().any(|e| matches!(e, Effect::Deliver { payload, .. } if payload["type"] == "portDisconnect" && payload["error"] == "boom")));
        assert!(native_ops(&rt.call(&bg, &tok, "bg", "_.portPost", json!(["n1", 1]), 3)).is_empty());
        // A page closing takes its host along.
        rt.call(&bg, &tok, "bg", "runtime.connectNative", json!(["n2", "h"]), 4);
        let fx = rt.view_closed("bg:n@x");
        assert_eq!(native_ops(&fx), vec![NativeOp::Close { port: "n2".into() }]);
    }

    #[test]
    fn native_ports_cant_be_reused_or_reached_by_content_scripts() {
        let (_d, mut rt, tok, bg) = native_setup();
        rt.call(&bg, &tok, "bg", "runtime.connectNative", json!(["n1", "h"]), 2);
        assert!(reply(&rt.call(&bg, &tok, "bg", "runtime.connectNative", json!(["n1", "other"]), 3)).is_err());
        let tab = Origin { view: "tab:5".into(), tab_id: 5, window_id: 1, document: "https://kde.org/".into() };
        rt.call(&tab, &tok, "cs", "_.register", json!([{"kind": "content", "frameId": 0, "url": "https://a/"}]), 4);
        let fx = rt.call(&tab, &tok, "cs", "runtime.connectNative", json!(["n3", "h"]), 5);
        assert!(reply(&fx).is_err());
        assert!(native_ops(&fx).is_empty());
        assert!(reply(&rt.call(&tab, &tok, "cs", "runtime.sendNativeMessage", json!(["h", {}]), 6)).is_err());
        // Nor write to the background page's.
        let fx = rt.call(&tab, &tok, "cs", "_.portPost", json!(["n1", {"x": 1}]), 7);
        assert!(reply(&fx).is_err());
        assert!(native_ops(&fx).is_empty());
    }

    #[test]
    fn tabs_actions_menus_alarms() {
        let (_d, mut rt, tok) = setup();
        let bg = page(&rt, "t@x", "bg:t@x", -1);
        rt.call(&bg, &tok, "bg", "_.register", json!([{"kind": "background"}]), 1);
        rt.browser_event("windowCreated", &json!({"window": {"id": 1, "type": "normal", "state": "normal"}}));
        rt.browser_event("windowFocused", &json!({"windowId": 1}));
        for (id, active) in [(1, false), (2, true)] {
            rt.browser_event(
                "tabCreated",
                &json!({"tab": {"id": id, "windowId": 1, "index": id - 1, "url": format!("https://s{id}.test/"), "title": "t", "active": active}}),
            );
        }
        let r = reply(&rt.call(&bg, &tok, "bg", "tabs.query", json!([{"active": true, "currentWindow": true}]), 2)).unwrap();
        assert_eq!(r.as_array().unwrap().len(), 1);
        assert_eq!(r[0]["id"], 2);
        let r = reply(&rt.call(&bg, &tok, "bg", "tabs.query", json!([{"url": "*://s1.test/*"}]), 2)).unwrap();
        assert_eq!(r[0]["id"], 1);
        // tabs.create goes to the UI
        let fx = rt.call(&bg, &tok, "bg", "tabs.create", json!([{"url": "page.html"}]), 3);
        assert!(matches!(&fx[0], Effect::Ui { method, args, .. } if method == "tabs.create" && args["url"].as_str().unwrap().starts_with("moz-extension://")));
        // (From the scripts of the background it is one at the extension's root.)
        let base = rt.registry.extensions[0].base_url();
        let scripts = Origin {
            document: format!("{base}{}", crate::webext::scripts::BACKGROUND_PAGE),
            ..page(&rt, &rt.registry.extensions[0].info.id.clone(), "scripts", -1)
        };
        rt.call(&scripts, &tok, "scripts", "_.register", json!([{"kind": "background"}]), 1);
        let fx = rt.call(&scripts, &tok, "scripts", "tabs.create", json!([{"url": "page.html"}]), 3);
        assert!(matches!(&fx[0], Effect::Ui { args, .. } if args["url"] == json!(format!("{base}page.html"))), "{fx:?}");
        // badge
        rt.call(&bg, &tok, "bg", "browserAction.setBadgeText", json!([{"text": "5"}]), 4);
        rt.call(&bg, &tok, "bg", "action.setBadgeText", json!([{"text": "9", "tabId": 2}]), 5);
        assert_eq!(rt.toolbar_json(1, false)[0]["badgeText"], "5");
        assert_eq!(rt.toolbar_json(2, false)[0]["badgeText"], "9");
        assert_eq!(rt.toolbar_json(2, false)[0]["title"], "Tee");
        // A tab's own stays until the page it goes to is there (a link to a download never is),
        // and what is set meanwhile is that page's.
        let badge = |rt: &Runtime| rt.toolbar_json(2, false)[0]["badgeText"].as_str().unwrap().to_owned();
        let goes = json!({"event": "onCommitted", "tabId": 2, "url": "https://s2.test/next", "frameId": 0});
        rt.browser_event("navigation", &goes);
        assert_eq!(badge(&rt), "9");
        rt.browser_event("pageCame", &json!({"tabId": 2}));
        assert_eq!(badge(&rt), "5");
        rt.call(&bg, &tok, "bg", "action.setBadgeText", json!([{"text": "8", "tabId": 2}]), 5);
        rt.browser_event("navigation", &goes);
        rt.call(&bg, &tok, "bg", "action.setBadgeText", json!([{"text": "1", "tabId": 2}]), 5);
        rt.browser_event("pageCame", &json!({"tabId": 2}));
        assert_eq!(badge(&rt), "1");
        // The same page once more, loaded anew; and one that is told of as it is there.
        rt.browser_event("navigation", &goes);
        rt.browser_event("pageCame", &json!({"tabId": 2}));
        assert_eq!(badge(&rt), "5");
        rt.call(&bg, &tok, "bg", "action.setBadgeText", json!([{"text": "7", "tabId": 2}]), 5);
        rt.browser_event("pageCame", &json!({"tabId": 2, "anew": true}));
        rt.browser_event("navigation", &goes);
        assert_eq!(badge(&rt), "5");
        rt.call(&bg, &tok, "bg", "action.setBadgeText", json!([{"text": "6", "tabId": 2}]), 5);
        assert_eq!(badge(&rt), "6");
        rt.browser_event("pageCame", &json!({"tabId": 2, "anew": true}));
        // menus
        rt.call(&bg, &tok, "bg", "menus.create", json!([{"id": "a", "title": "Look up %s", "contexts": ["selection"]}]), 6);
        let m = rt.menus_json(&json!({"contexts": ["selection", "page"], "pageUrl": "https://x/", "selectionText": "kde"}));
        assert_eq!(m[0]["title"], "Look up kde");
        assert_eq!(rt.menus_json(&json!({"contexts": ["page"]})).as_array().unwrap().len(), 0);
        let fx = rt.menu_clicked("t@x", "a", &json!({"selectionText": "kde"}), 2);
        assert!(fx.iter().any(|e| matches!(e, Effect::Deliver { payload, .. } if payload["name"] == "menus.onClicked")));
        // alarms
        rt.call(&bg, &tok, "bg", "alarms.create", json!(["a", {"when": 0}]), 7);
        let fx = rt.tick();
        assert!(fx.iter().any(|e| matches!(e, Effect::Deliver { payload, .. } if payload["name"] == "alarms.onAlarm")));
        assert!(rt.tick().is_empty());
        // unsupported API rejects instead of hanging
        assert!(reply(&rt.call(&bg, &tok, "bg", "foo.bar", json!([]), 8)).is_err());
    }

    #[test]
    fn a_page_waits_until_extensions_have_heard_of_it() {
        let (_d, mut rt, _) = setup();
        let xpi = make_xpi(&[(
            "manifest.json",
            r#"{"manifest_version":2,"name":"N","version":"1","browser_specific_settings":{"gecko":{"id":"n@x"}},
               "permissions":["tabs","webNavigation","<all_urls>"],"background":{"scripts":["bg.js"]}}"#,
        )]);
        rt.registry.install_xpi(&xpi, "file", "").unwrap();
        rt.on_installed("n@x", false, "", false);
        let (bg, tok) = (page(&rt, "n@x", "bg", -1), rt.token_of("n@x").unwrap().to_owned());
        rt.browser_event("tabCreated", &json!({"tab": {"id": 1, "windowId": 1, "url": "https://s.test/"}}));
        let comes = json!({"event": "onCommitted", "tabId": 1, "url": "https://s.test/", "frameId": 0, "document": "(1,2)", "waits": true, "scripts": ["new"]});
        let goes_on = |fx: &[Effect]| {
            fx.iter().any(|e| matches!(e, Effect::Ui { method, args, .. } if method == "tabs.goOn" && args["tabId"] == 1 && args["document"] == "(1,2)"))
        };
        // Nobody is there to hear: no page is to wait, and one that does goes on at once.
        assert!(!rt.hears_of_pages(false));
        assert!(goes_on(&rt.browser_event("navigation", &comes)));
        rt.call(&bg, &tok, "bg", "_.register", json!([{"kind": "background"}]), 1);
        assert!(!rt.hears_of_pages(false));
        // One does. (Not in private windows.)
        rt.call(&bg, &tok, "bg", "_.listen", json!(["webNavigation.onCommitted", true]), 2);
        assert!(rt.hears_of_pages(false) && !rt.hears_of_pages(true));
        let number = |fx: &[Effect]| {
            let payload = fx.iter().find_map(|e| if let Effect::Deliver { payload, .. } = e { Some(payload.clone()) } else { None }).unwrap();
            assert_eq!(payload["name"], "webNavigation.onCommitted");
            // (What is the runtime's own isn't told.)
            assert!(["document", "waits", "scripts"].iter().all(|own| payload["args"][0].get(own).is_none()), "{payload}");
            payload["heard"].clone()
        };
        let fx = rt.browser_event("navigation", &comes);
        assert!(!goes_on(&fx));
        let first = number(&fx);
        // (Nobody else can say so, nor for a page that is none.)
        assert!(!goes_on(&rt.call(&bg, &tok, "other", "_.heard", json!([first]), 3)));
        assert!(!goes_on(&rt.call(&bg, &tok, "bg", "_.heard", json!([99]), 3)));
        assert!(goes_on(&rt.call(&bg, &tok, "bg", "_.heard", json!([first]), 3)));
        assert!(!goes_on(&rt.call(&bg, &tok, "bg", "_.heard", json!([first]), 3)));
        // What an extension registers on hearing of a page is for others; what it had is for this one.
        let script = |id: &str| json!([{"js": [{"code": "1"}], "matches": ["https://s.test/*"], "runAt": "document_start", "id": id}]);
        let third = number(&rt.browser_event("navigation", &comes));
        rt.call(&bg, &tok, "bg", "contentScripts.register", script("a"), 3);
        rt.call(&bg, &tok, "bg", "_.hears", json!([third]), 3);
        rt.call(&bg, &tok, "bg", "contentScripts.register", script("b"), 3);
        let fx = rt.call(&bg, &tok, "bg", "_.heard", json!([third]), 3);
        let except = fx.iter().find_map(|e| if let Effect::Ui { args, .. } = e { Some(args["except"].clone()) } else { None }).unwrap();
        assert_eq!(except, json!(["kite:n@x:dyn:b"]));
        // One that is busy with a page: no other waits for it until it has heard.
        let second = number(&rt.browser_event("navigation", &comes));
        assert!(rt.hears_of_pages(false));
        rt.held.values_mut().for_each(|held| held.since -= HEARD_TIMEOUT);
        assert!(!rt.hears_of_pages(false));
        rt.call(&bg, &tok, "bg", "_.heard", json!([second]), 4);
        assert!(rt.hears_of_pages(false));
        // One that goes away meanwhile has heard all it will.
        rt.browser_event("navigation", &comes);
        assert!(goes_on(&rt.view_closed("bg")));
        assert!(!rt.hears_of_pages(false) && rt.held.is_empty());
        // Of the extension's scripts in the tab only those of the page that is there count.
        let web = |document: &str| Origin { view: "tab".into(), tab_id: 1, window_id: 1, document: document.into() };
        for ctx in ["old", "new"] {
            rt.call(&web("https://s.test/"), &tok, ctx, "_.register", json!([{"kind": "content", "url": "https://s.test/", "frameId": 0}]), 5);
        }
        rt.call(&web("https://s.test/"), &tok, "old", "_.register", json!([{"kind": "content", "url": "https://s.test/", "frameId": 0}]), 6);
        assert_eq!(rt.page_to_inject("n@x", 1).0.as_deref(), Some("old"));
        rt.browser_event("navigation", &comes);
        assert_eq!(rt.page_to_inject("n@x", 1).0.as_deref(), Some("new"));
    }

    #[test]
    fn a_tab_that_is_none_is_not_the_active_one() {
        let (_d, mut rt, tok) = setup();
        let bg = page(&rt, "t@x", "bg:t@x", -1);
        rt.call(&bg, &tok, "bg", "_.register", json!([{"kind": "background"}]), 1);
        rt.browser_event("windowCreated", &json!({"window": {"id": 1, "type": "normal", "state": "normal"}}));
        rt.browser_event("windowFocused", &json!({"windowId": 1}));
        for (id, active) in [(1, false), (2, true)] {
            rt.browser_event(
                "tabCreated",
                &json!({"tab": {"id": id, "windowId": 1, "index": id - 1, "url": format!("https://s{id}.test/"), "title": "t", "active": active}}),
            );
        }
        let sent_to = |fx: &[Effect]| {
            fx.iter().find_map(|e| match e {
                Effect::Ui { method, args, .. } if method == "tabs.update" => args["tabId"].as_i64(),
                _ => None,
            })
        };
        // The tab it names; without one, the active tab.
        assert_eq!(sent_to(&rt.call(&bg, &tok, "bg", "tabs.update", json!([1, {"url": "https://a.test/"}]), 2)), Some(1));
        assert_eq!(sent_to(&rt.call(&bg, &tok, "bg", "tabs.update", json!([{"url": "https://a.test/"}]), 3)), Some(2));
        assert_eq!(sent_to(&rt.call(&bg, &tok, "bg", "tabs.update", json!([null, {"url": "https://a.test/"}]), 4)), Some(2));
        // The id of a request that is no tab's (-1), or of a tab that is gone: refused.
        let fx = rt.call(&bg, &tok, "bg", "tabs.update", json!([-1, {"url": "https://a.test/"}]), 5);
        assert_eq!(sent_to(&fx), None);
        assert_eq!(reply(&fx), Err("Invalid tab ID: -1".into()));
        assert_eq!(reply(&rt.call(&bg, &tok, "bg", "tabs.reload", json!([-1]), 6)), Err("Invalid tab ID: -1".into()));
        assert_eq!(reply(&rt.call(&bg, &tok, "bg", "tabs.update", json!([7, {"url": "https://a.test/"}]), 7)), Err("Invalid tab ID: 7".into()));
        // Which tabs there are, by kind.
        assert!(rt.knows_tab(1, false));
        assert!(!rt.knows_tab(1, true));
        assert!(!rt.knows_tab(-1, false));
    }

    #[test]
    fn waits_for_background_page() {
        let (_d, mut rt, tok) = setup();
        let bg = page(&rt, "t@x", "bg:t@x", -1);
        let popup = page(&rt, "t@x", "popup:t@x", -1);
        rt.call(&popup, &tok, "pp", "_.register", json!([{"kind": "popup"}]), 1);
        // Another extension page is open (it must not swallow the messages).
        rt.call(&popup, &tok, "pp2", "_.register", json!([{"kind": "tab"}]), 1);
        // Background page exists but has not finished loading yet.
        rt.call(&bg, &tok, "bg", "_.register", json!([{"kind": "background"}]), 1);
        let fx = rt.call(&popup, &tok, "pp", "runtime.connect", json!(["P1", "", {"name": "n"}]), 2);
        assert!(!fx.iter().any(|e| matches!(e, Effect::Deliver { .. })), "connect must wait: {fx:?}");
        let fx = rt.call(&popup, &tok, "pp", "runtime.sendMessage", json!(["", "hi"]), 3);
        assert!(fx.is_empty(), "message must wait: {fx:?}");
        // Background finished loading: both are delivered.
        let fx = rt.call(&bg, &tok, "bg", "_.ready", json!([]), 4);
        assert!(fx.iter().any(|e| matches!(e, Effect::Deliver { view, payload, .. } if view == "bg:t@x" && payload["type"] == "connect")));
        assert!(fx.iter().any(|e| matches!(e, Effect::Deliver { view, payload, .. } if view == "bg:t@x" && payload["type"] == "message")));
    }

    #[test]
    fn sender_origins() {
        assert_eq!(origin_of("moz-extension://abc-123/popup.html?x").as_deref(), Some("moz-extension://abc-123"));
        assert_eq!(origin_of("https://kde.org:8443/a").as_deref(), Some("https://kde.org:8443"));
        assert_eq!(origin_of("about:blank"), None);
    }

    #[test]
    fn iso() {
        assert_eq!(iso_time(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(iso_time(1_700_000_000_123), "2023-11-14T22:13:20.123Z");
    }

    // ---- private windows ----

    /// `setup()` with a second extension and a regular and a private window.
    fn private_setup() -> (tempfile::TempDir, Runtime, String, String) {
        let (d, mut rt, tok) = setup();
        let xpi = make_xpi(&[(
            "manifest.json",
            r#"{"manifest_version":2,"name":"A","version":"1","browser_specific_settings":{"gecko":{"id":"a@x"}},
               "permissions":["tabs","webRequest","webRequestBlocking","<all_urls>"],"browser_action":{"default_title":"A"},"commands":{"go":{"suggested_key":{"default":"Ctrl+Y"}}},
               "background":{"scripts":["bg.js"]}}"#,
        )]);
        rt.registry.install_xpi(&xpi, "file", "").unwrap();
        rt.on_installed("a@x", false, "", false);
        rt.registry.set_allow_private("a@x", true).unwrap();
        let allowed = rt.token_of("a@x").unwrap().to_owned();
        let tab = |id: i64, win: i64, url: &str, private: bool| json!({"id": id, "index": 0, "windowId": win, "url": url, "title": url, "active": true, "incognito": private, "lastAccessed": 1});
        rt.browser_event("windowCreated", &json!({"window": {"id": 1, "incognito": false}}));
        rt.browser_event("windowCreated", &json!({"window": {"id": 2, "incognito": true}}));
        rt.browser_event("tabCreated", &json!({"tab": tab(10, 1, "https://regular.example/", false)}));
        rt.browser_event("tabCreated", &json!({"tab": tab(20, 2, "https://secret.example/", true)}));
        (d, rt, tok, allowed)
    }

    fn bg(rt: &Runtime, id: &str) -> Origin {
        page(rt, id, &format!("bg:{id}"), -1)
    }

    fn urls(v: &Value) -> Vec<String> {
        v.as_array().unwrap().iter().map(|t| t["url"].as_str().unwrap().to_owned()).collect()
    }

    #[test]
    fn private_tabs_are_hidden_from_extensions_not_allowed_there() {
        let (_d, mut rt, tok, _) = private_setup();
        let o = bg(&rt, "t@x");
        let tabs = reply(&rt.call(&o, &tok, "bg", "tabs.query", json!([{}]), 1)).unwrap();
        assert_eq!(urls(&tabs), ["https://regular.example/"]);
        assert!(reply(&rt.call(&o, &tok, "bg", "tabs.get", json!([20]), 2)).is_err());
        let wins = reply(&rt.call(&o, &tok, "bg", "windows.getAll", json!([{"populate": true}]), 3)).unwrap();
        assert_eq!(wins.as_array().unwrap().len(), 1);
        assert_eq!(reply(&rt.call(&o, &tok, "bg", "extension.isAllowedIncognitoAccess", json!([]), 4)).unwrap(), false);
    }

    #[test]
    fn private_tabs_are_visible_to_extensions_allowed_there() {
        let (_d, mut rt, _, tok) = private_setup();
        let o = bg(&rt, "a@x");
        let tabs = reply(&rt.call(&o, &tok, "bg", "tabs.query", json!([{}]), 1)).unwrap();
        assert_eq!(urls(&tabs), ["https://regular.example/", "https://secret.example/"]);
        assert_eq!(reply(&rt.call(&o, &tok, "bg", "tabs.get", json!([20]), 2)).unwrap()["url"], "https://secret.example/");
        assert_eq!(urls(&reply(&rt.call(&o, &tok, "bg", "tabs.query", json!([{"incognito": true}]), 3)).unwrap()), ["https://secret.example/"]);
        assert_eq!(reply(&rt.call(&o, &tok, "bg", "windows.getAll", json!([{}]), 4)).unwrap().as_array().unwrap().len(), 2);
        assert_eq!(reply(&rt.call(&o, &tok, "bg", "extension.isAllowedIncognitoAccess", json!([]), 5)).unwrap(), true);
        // ...and the next extension doesn't, after that call.
        let other = rt.token_of("t@x").unwrap().to_owned();
        assert_eq!(urls(&reply(&rt.call(&bg(&rt, "t@x"), &other, "bg", "tabs.query", json!([{}]), 6)).unwrap()), ["https://regular.example/"]);
    }

    #[test]
    fn taking_private_access_back_hides_the_tabs_again() {
        let (_d, mut rt, _, tok) = private_setup();
        rt.registry.set_allow_private("a@x", false).unwrap();
        assert_eq!(urls(&reply(&rt.call(&bg(&rt, "a@x"), &tok, "bg", "tabs.query", json!([{}]), 1)).unwrap()), ["https://regular.example/"]);
    }

    #[test]
    fn requests_are_matched_to_tabs_of_their_own_kind() {
        let (_d, rt, _, _) = private_setup();
        assert_eq!(rt.tab_for_first_party("https://secret.example/x", false), -1);
        assert_eq!(rt.tab_for_first_party("https://secret.example/x", true), 20);
        assert_eq!(rt.tab_for_first_party("https://regular.example/x", true), -1);
        assert_eq!(rt.tab_for_origin("https://secret.example", false), (-1, -1));
        assert_eq!(rt.tab_for_origin("https://secret.example", true), (20, 2));
        assert_eq!(rt.active_tab().0, 10);
    }

    #[test]
    fn private_window_offers_only_what_is_allowed_there() {
        let (_d, rt, _, _) = private_setup();
        let exts = |v: Value| v.as_array().unwrap().iter().map(|x| x["ext"].as_str().unwrap().to_owned()).collect::<Vec<_>>();
        assert_eq!(exts(rt.toolbar_json(20, true)), ["a@x"]);
        assert_eq!(exts(rt.toolbar_json(10, false)).len(), 2);
        assert_eq!(exts(rt.commands_json(true)), ["a@x"]);
    }

    #[test]
    fn a_focused_private_window_stays_unknown_to_others() {
        let (_d, mut rt, tok, allowed) = private_setup();
        rt.browser_event("windowFocused", &json!({"windowId": 1}));
        rt.browser_event("windowFocused", &json!({"windowId": 2}));
        let focused =
            |rt: &mut Runtime, id: &str, tok: &str| reply(&rt.call(&bg(rt, id), tok, "bg", "windows.getLastFocused", json!([{}]), 1)).unwrap()["id"].clone();
        assert_eq!(focused(&mut rt, "t@x", &tok), 1);
        assert_eq!(focused(&mut rt, "a@x", &allowed), 2);
        // Nothing is lost when a private tab closes.
        rt.browser_event("tabRemoved", &json!({"tabId": 20, "windowId": 2}));
        assert_eq!(urls(&reply(&rt.call(&bg(&rt, "a@x"), &allowed, "bg", "tabs.query", json!([{}]), 2)).unwrap()), ["https://regular.example/"]);
    }

    #[test]
    fn manifest_can_rule_out_private_windows_and_the_choice_persists() {
        let dir = tempfile::tempdir().unwrap();
        let xpi = |id: &str, version: &str, extra: &str| {
            make_xpi(&[(
                "manifest.json",
                &*format!(r#"{{"manifest_version":2,"name":"X","version":"{version}","browser_specific_settings":{{"gecko":{{"id":"{id}"}}}}{extra}}}"#),
            )])
        };
        let mut reg = Registry::open(dir.path().to_owned());
        reg.install_xpi(&xpi("yes@x", "1", ""), "file", "").unwrap();
        reg.install_xpi(&xpi("no@x", "1", r#","incognito":"not_allowed""#), "file", "").unwrap();
        assert!(!reg.get("yes@x").unwrap().runs_in_private(), "off by default");
        reg.set_allow_private("yes@x", true).unwrap();
        reg.set_allow_private("no@x", true).unwrap();
        assert!(reg.get("yes@x").unwrap().runs_in_private());
        assert!(!reg.get("no@x").unwrap().runs_in_private());
        // Across a restart, and across an update.
        let mut reg = Registry::open(dir.path().to_owned());
        assert!(reg.get("yes@x").unwrap().runs_in_private());
        reg.install_xpi(&xpi("yes@x", "2", ""), "file", "").unwrap();
        assert!(reg.get("yes@x").unwrap().runs_in_private());
    }
}
