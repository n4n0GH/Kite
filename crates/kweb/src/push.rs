//! Push messages for pages: between `PushManager` (servo-script's `push.rs`), the service
//! workers that hear them, and the service that keeps the subscriptions and hears the push
//! service (`kweb-push`), which the embedder opens and hands over ([`crate::Config::push`]).

use std::collections::HashMap;
use std::sync::mpsc::{channel, Sender};
use std::sync::{LazyLock, Mutex, MutexGuard, OnceLock};

use kweb_push::{Refused, Service, Told, Who, Word};
use net_traits::service_workers::keeper;
use script::push::{Answer, Request, Subscription, Wish};

/// The site in each view, as an origin.
static OPEN: Mutex<Option<HashMap<servo::WebViewId, String>>> = Mutex::new(None);

fn open() -> MutexGuard<'static, Option<HashMap<servo::WebViewId, String>>> {
    OPEN.lock().unwrap_or_else(|e| e.into_inner())
}

fn container_of(view: servo::WebViewId) -> String {
    net_traits::site_rules::container_of_webview(view).unwrap_or_default()
}

/// Whether the site is open in a tab (of the same container, or a private one for those of
/// private windows).
pub fn is_open(who: &Who) -> bool {
    let origin = who.origin();
    let views: Vec<servo::WebViewId> = open().iter().flatten().filter(|(_, there)| **there == origin).map(|(view, _)| *view).collect();
    views.into_iter().any(|view| {
        // (A view that is no more is still in the list until another address is shown.)
        crate::downloads::view(view).is_some() && net_traits::site_rules::is_private_webview(view) == who.private && container_of(view) == who.container
    })
}

/// Whether one of the site's notifications is shown now. (Of the site's pages anywhere: which
/// container or private window showed it is not known here. Asked to tell a push that shows
/// one from a push that doesn't, so at worst one more is let through.)
pub fn shows_notification(who: &Who) -> bool {
    let origin = who.origin();
    script::notices::shows(&origin) || script::kept_notices::shows(&origin)
}

/// Whether the registration is there still.
pub fn is_there(who: &Who) -> bool {
    keeper::about(who.registration).is_some()
}

/// How many messages a worker has not dealt with yet, by its registration.
static WAITING: Mutex<Option<HashMap<u64, u32>>> = Mutex::new(None);
/// More than these are not kept for one: whoever sends them has all sent at once.
const MOST_WAITING: u32 = 50;

/// Fires what has come at the service worker it is for, which is started for it.
pub fn tell(word: Word) {
    let (who, name, data) = match word {
        Word::Push { who, text } => (who, "push", script::push::message(text)),
        Word::Changed { who, old, new } => (who, "pushsubscriptionchange", script::push::change(new.map(given), given(old))),
    };
    let registration = who.registration;
    {
        let mut waiting = WAITING.lock().unwrap_or_else(|e| e.into_inner());
        let waiting = waiting.get_or_insert_default().entry(registration).or_default();
        if *waiting >= MOST_WAITING {
            return log::warn!("push: {} is sent more than it deals with; a message is left out", who.origin());
        }
        *waiting += 1;
    }
    keeper::fire(registration, name, data, false, move |outcome| {
        log::debug!("push: {name} at {}: {outcome:?}", who.scope);
        let mut waiting = WAITING.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(waiting) = waiting.as_mut() {
            match waiting.get_mut(&registration) {
                Some(left) if *left > 1 => *left -= 1,
                _ => drop(waiting.remove(&registration)),
            }
        }
    });
}

/// What the service is told, on a thread of its own: it writes files.
enum News {
    /// The user is at this site, in this container, or in a private window.
    Visit { origin: String, container: String, private: bool },
    /// A registration is no more.
    Gone(u64),
    /// The service workers can be told what comes.
    Ready,
}

static NEWS: OnceLock<Sender<News>> = OnceLock::new();

fn news(news: News) {
    if let Some(service) = NEWS.get() {
        let _ = service.send(news);
    }
}

/// A view shows this address now.
pub(crate) fn shown(view: servo::WebViewId, url: &url::Url) {
    let origin = url.origin().ascii_serialization();
    let mut open = open();
    let open = open.get_or_insert_default();
    open.retain(|view, _| crate::downloads::view(*view).is_some());
    let was_there = open.insert(view, origin.clone()).is_some_and(|before| before == origin);
    if !was_there {
        news(News::Visit { origin, container: container_of(view), private: net_traits::site_rules::is_private_webview(view) });
    }
}

/// Keeps the subscriptions as the cookies are kept, sealed if those are
/// ([`crate::set_storage_key`]): with them, one could send messages in a site's name.
pub fn keep(folder: &std::path::Path, name: &str, subscriptions: &[kweb_push::Subscription]) {
    if net::sealed::seals() == Some(true) {
        return net::sealed::write_json(&subscriptions, folder, name);
    }
    // (Not as Servo writes its files: this one is nobody else's to read, and is not to be
    // half there.)
    if let Err(error) = kweb_push::write_private(&folder.join(name), subscriptions) {
        return log::error!("push: the subscriptions could not be kept: {error}");
    }
    if net::sealed::seals().is_some() {
        let _ = std::fs::remove_file(folder.join(format!("{name}.sealed")));
    }
}

/// None: they are sealed, and there is no key now.
pub fn kept(folder: &std::path::Path, name: &str) -> Option<Vec<kweb_push::Subscription>> {
    let is_sealed = folder.join(format!("{name}.sealed")).exists();
    if is_sealed && net::sealed::seals().is_none() && !folder.join(name).exists() {
        return None;
    }
    let mut subscriptions = Vec::new();
    // (With sealed ones there, a run without the key keeps none: nothing to put together.)
    net::sealed::read_json(&mut subscriptions, folder, name, |all, newer| *all = newer);
    if is_sealed && net::sealed::seals() == Some(false) {
        // (Nothing is sealed any more: the next start may have no key to read them with.)
        keep(folder, name, &subscriptions);
    }
    Some(subscriptions)
}

/// One of a site's (an origin) that is being asked for: counted as long as it is there.
struct Asking(String);

fn asking() -> MutexGuard<'static, HashMap<String, usize>> {
    ASKING.lock().unwrap_or_else(|e| e.into_inner())
}

impl Asking {
    fn one(origin: String) -> Option<Self> {
        let mut asking = asking();
        let its = asking.entry(origin.clone()).or_default();
        if *its >= MOST_AT_ONCE {
            return None;
        }
        *its += 1;
        Some(Self(origin))
    }
}

impl Drop for Asking {
    fn drop(&mut self) {
        let mut asking = asking();
        let left = asking.get(&self.0).map_or(0, |its| its - 1);
        match left {
            0 => asking.remove(&self.0),
            _ => asking.insert(self.0.clone(), left),
        };
    }
}

fn given(told: Told) -> Subscription {
    Subscription { endpoint: told.endpoint, public: told.public, auth: told.auth, server_key: told.server_key }
}

/// Whose a registration is. None: a page of another site has it in a frame, and those get no
/// messages, as in Firefox: they may show no notifications.
fn who_of(about: &keeper::About) -> Option<Who> {
    about.within.is_none().then(|| Who {
        registration: about.id,
        scope: about.scope.as_str().to_owned(),
        container: about.container.clone(),
        private: about.private,
    })
}

fn answer_to(service: &Service, request: Request) -> Answer {
    let Some(who) = who_of(&request.registration) else {
        return match request.wish {
            Wish::Subscribe { .. } => Answer::Refused(script::push::Refused::NotAllowed),
            Wish::Get => Answer::Subscription(None),
            Wish::Unsubscribe => Answer::Unsubscribed(false),
        };
    };
    match request.wish {
        Wish::Subscribe { server_key } => match service.subscribe(&who, server_key) {
            Ok(told) => Answer::Subscription(Some(given(told))),
            Err(refused) => Answer::Refused(match refused {
                Refused::NotAllowed => script::push::Refused::NotAllowed,
                Refused::BadKey => script::push::Refused::BadKey,
                Refused::OtherKey => script::push::Refused::OtherKey,
                Refused::Failed => script::push::Refused::Failed,
            }),
        },
        Wish::Get => Answer::Subscription(service.subscription(&who).map(given)),
        Wish::Unsubscribe => Answer::Unsubscribed(service.unsubscribe(&who)),
    }
}

/// How many subscriptions a site may ask for at once. Each has a thread that waits for the push
/// service, or for the one before it: a page could ask without end.
const MOST_AT_ONCE: usize = 16;
static ASKING: LazyLock<Mutex<HashMap<String, usize>>> = LazyLock::new(Default::default);

/// Has the pages' wishes answered by this service, and the service workers told what comes.
/// Before the engine starts.
pub(crate) fn install(service: Service) {
    let (told, news_of) = channel();
    let _ = NEWS.set(told);
    let hears = service.clone();
    let _ = std::thread::Builder::new().name("kweb-push-news".into()).spawn(move || {
        for news in news_of {
            match news {
                News::Visit { origin, container, private } => hears.visited(&origin, &container, private),
                News::Gone(registration) => hears.clear(|who| who.registration == registration),
                News::Ready => {
                    // (Site data that was deleted while the engine did not run.)
                    hears.clear(|who| !is_there(who));
                    hears.ready();
                }
            }
        }
    });
    keeper::when_gone(|registration| news(News::Gone(registration)));
    keeper::when_there(|| news(News::Ready));
    script::push::set_push_sink(Box::new(move |request| {
        // (Subscribing waits for the push service.)
        let (service, id) = (service.clone(), request.id);
        let waits = matches!(request.wish, Wish::Subscribe { .. });
        let one = if waits { Asking::one(request.registration.origin.clone()) } else { None };
        let may = one.is_some() || !waits;
        let answers = move || {
            let _one = one;
            let id = request.id;
            script::push::answer(id, answer_to(&service, request));
        };
        if !may || std::thread::Builder::new().name("kweb-push-ask".into()).spawn(answers).is_err() {
            script::push::answer(id, Answer::Refused(script::push::Refused::Failed));
        }
    }));
}
