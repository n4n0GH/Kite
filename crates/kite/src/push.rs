//! Push messages for kweb's pages: a site's server reaches its service worker, and so the
//! user, while the site isn't open (`kweb-push`). They come by the desktop's push service,
//! which the user chooses in System Settings.

use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use kite_core::paths::base_dir;
use kweb::kweb_push::{keeper, Desktop, Service, Subscription, Trouble, Who, Word};
use serde_json::{json, Value};

use crate::state::app;

/// For [`Service`]: the browser as far as it matters here.
struct Kite;

impl kweb::kweb_push::Browser for Kite {
    fn may_notify(&self, who: &Who) -> bool {
        crate::kwebview::site_permission(&who.scope, kweb::Permission::Notifications, who.private) == Some(true)
    }
    fn shows_notification(&self, who: &Who) -> bool {
        kweb::push::shows_notification(who)
    }
    fn is_open(&self, who: &Who) -> bool {
        kweb::push::is_open(who)
    }
    fn is_there(&self, who: &Who) -> bool {
        kweb::push::is_there(who)
    }
    fn tell(&self, word: Word) {
        kweb::push::tell(word);
    }
    fn is_waited_for(&self) {
        if let Some(start) = START_ENGINE.get() {
            start();
        }
    }
    fn keep(&self, folder: &Path, name: &str, subscriptions: &[Subscription]) {
        kweb::push::keep(folder, name, subscriptions);
    }
    fn kept(&self, folder: &Path, name: &str) -> Option<Vec<Subscription>> {
        // (Sealed, and the wallet didn't give the key this time. If nothing is to be sealed any
        // more it isn't asked for it either, and won't be.)
        let has_key_later = || app().shared.settings().get_bool("privacy.sealCookies");
        kweb::push::kept(folder, name).or_else(|| (!has_key_later()).then(Vec::new))
    }
}

/// Kite started by the desktop to keep messages that came while it is closed: does that, and
/// nothing else. Before anything of the browser starts.
pub fn keep_messages_if_asked() {
    let mut args = std::env::args_os().skip(1);
    if args.next().is_none_or(|first| first != keeper::ARGUMENT) {
        return;
    }
    // (Without a folder: this installation's own, for a service file that comes with it.)
    let base = args.next().map(std::path::PathBuf::from).or_else(|| base_dir().ok());
    let kept = base.is_some_and(|base| keeper::keep(&base));
    std::process::exit(if kept { 0 } else { 1 });
}

/// (Without service workers, there is nobody to hear them.)
fn wanted() -> bool {
    let settings = app().shared.settings();
    settings.get_bool("privacy.push") && settings.get_bool("engine.kwebServiceWorkers")
}

static START_ENGINE: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

/// As the user interface is there: hears the desktop's push service if a site is subscribed.
/// kweb's engine need not run for that; `start_engine` starts it when a message has come.
pub fn begin(start_engine: impl Fn() + Send + Sync + 'static) {
    let _ = START_ENGINE.set(Box::new(start_engine));
    if wanted() {
        // (It reads files, and asks the desktop.)
        in_the_background(|| drop(service_if_used()));
    }
}

static SERVICE: Mutex<Option<Service>> = Mutex::new(None);

/// This profile's, opened if it isn't yet. None in a Kite that is private as a whole.
fn service() -> Option<Service> {
    let mut service = SERVICE.lock().unwrap_or_else(|e| e.into_inner());
    if service.is_none() && !app().private {
        let program = crate::own_executable().unwrap_or_else(|| "kite".into());
        *service = base_dir().ok().and_then(|base| Service::open(&base, app().shared.profile.root(), &program, Box::new(Kite)));
    }
    service.clone()
}

/// The same, unless there is nothing it could have to do.
fn service_if_used() -> Option<Service> {
    let is_open = SERVICE.lock().unwrap_or_else(|e| e.into_inner()).is_some();
    (is_open || app().shared.profile.path("push").is_dir()).then(service).flatten()
}

/// For `kweb::Config::push`, as the engine starts.
pub fn for_engine() -> Option<Service> {
    let service = service();
    setting_changed();
    // (It may have been changed since the subscriptions were used last.)
    permissions_changed();
    service
}

/// Settings → Privacy → "Let sites send push messages", or the one for service workers.
pub fn setting_changed() {
    kweb::set_push(wanted() && !app().private);
    if !wanted() {
        // Turned off, nothing is to come any more: the sites' servers hear that the
        // subscriptions are gone, and the sites can subscribe again when it is on.
        clear(|_| true);
    }
}

/// What a site may do was changed (its notifications, perhaps).
pub fn permissions_changed() {
    // (It writes files, and is called by the user interface.)
    in_the_background(|| {
        if let Some(service) = service_if_used() {
            service.permissions_changed();
        }
    });
}

/// Ends the subscriptions of these.
pub fn clear(whose: impl Fn(&Who) -> bool + Send + 'static) {
    if let Some(service) = service_if_used() {
        service.clear(whose);
    }
}

/// What the desktop has for push messages, as last looked, and when that was.
static DESKTOP: Mutex<(Option<Desktop>, Option<Instant>)> = Mutex::new((None, None));

/// For the settings: whether the desktop has a push service ("desktop": "" while it is looked,
/// "yes", "no"), what went wrong with the last subscription ("trouble": "", "setup" if none is
/// set up, "failed"), whether the desktop's own settings can be opened, and the subscribed sites.
pub fn status() -> Value {
    let desktop = {
        let mut desktop = DESKTOP.lock().unwrap_or_else(|e| e.into_inner());
        if desktop.1.is_none_or(|when| when.elapsed() > Duration::from_secs(3)) {
            desktop.1 = Some(Instant::now());
            in_the_background(|| {
                let now = kweb::kweb_push::desktop();
                DESKTOP.lock().unwrap_or_else(|e| e.into_inner()).0 = Some(now);
            });
        }
        match &desktop.0 {
            None => "",
            Some(Desktop::Distributor(_)) => "yes",
            Some(Desktop::NoDistributor | Desktop::NoBus) => "no",
        }
    };
    let service = service_if_used();
    let trouble = match service.as_ref().and_then(Service::trouble) {
        None => "",
        Some(Trouble::NotSetUp) => "setup",
        Some(_) => "failed",
    };
    let mut sites: Vec<String> = service.iter().flat_map(Service::list).map(|one| kite_core::util::host_of(&one.who.scope)).collect();
    sites.sort();
    sites.dedup();
    json!({"desktop": desktop, "trouble": trouble, "settings": settings_program().is_some(), "sites": sites})
}

/// (From a Flatpak it can't be started.)
fn settings_program() -> Option<std::path::PathBuf> {
    let path = std::env::var_os("PATH").filter(|_| !Path::new("/.flatpak-info").exists())?;
    std::env::split_paths(&path).map(|folder| folder.join("systemsettings")).find(|program| program.is_file())
}

pub fn open_settings() {
    let Some(program) = settings_program() else { return };
    match std::process::Command::new(program).arg("kcm_push_notifications").spawn() {
        // (Waited for, or it stays as a zombie.)
        Ok(mut settings) => in_the_background(move || {
            let _ = settings.wait();
        }),
        Err(error) => log::warn!("push: System Settings can't be started: {error}"),
    }
}

fn in_the_background(what: impl FnOnce() + Send + 'static) {
    if let Err(error) = std::thread::Builder::new().name("kite-push".into()).spawn(what) {
        log::warn!("push: {error}");
    }
}
