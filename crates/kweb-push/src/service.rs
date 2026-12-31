//! The subscriptions of one profile, in the Kite that has it open.

use std::collections::{HashMap, HashSet};
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use rustix::event::{eventfd, poll, EventfdFlags, PollFd, PollFlags, Timespec};
use rustix::fs::inotify;
use serde::{Deserialize, Serialize};

use crate::bus::{self, Address, Bus, Claim, Trouble};
use crate::mailbox::{Letter, Mailbox, PostOffice, What, FOLDER};
use crate::now;
use crate::secret::{is_server_key, Keys};
use crate::subscription::{Subscription, Told, Who};

const FILE: &str = "subscriptions.json";
/// How long the address may take that comes with a registration. (It is mostly there before
/// the distributor's answer, for which the bus waits longer.)
const PATIENCE: Duration = Duration::from_secs(5);
/// When it is looked whether a message had the site show something: Firefox's time.
const TIME_TO_SHOW: Duration = Duration::from_secs(3);
const AN_HOUR: u64 = 60 * 60 * 1000;
/// Registrations of one site that can have a subscription. (Firefox has no limit; each is an
/// address at somebody's push service, and a site can make registrations without end.)
const MOST_TO_A_SITE: usize = 50;
/// An address longer than this would hardly be one of a registration's.
const LONGEST_SCOPE: usize = 8000;

/// What a site's worker is to hear.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Word {
    /// A message. `text` is None if it had no content at all.
    Push { who: Who, text: Option<Vec<u8>> },
    /// The subscription is another now, or none.
    Changed { who: Who, old: Told, new: Option<Told> },
}

/// What this needs to know of the browser, and where it tells what comes.
pub trait Browser: Send + Sync {
    /// Whether the site ([`Who::origin`]) may show notifications now.
    fn may_notify(&self, who: &Who) -> bool;
    /// Whether one of the site's notifications is to be seen now.
    fn shows_notification(&self, who: &Who) -> bool;
    /// Whether the site is open in a tab.
    fn is_open(&self, who: &Who) -> bool;
    /// Whether the registration is there still.
    fn is_there(&self, who: &Who) -> bool;
    fn tell(&self, word: Word);
    /// There is something to tell, and [`Service::ready`] hasn't been said. (More than once.)
    fn is_waited_for(&self) {}
    /// Keeps the subscriptions, whose keys nobody else should see. (By default in a file only
    /// the user can read.)
    fn keep(&self, folder: &Path, name: &str, subscriptions: &[Subscription]) {
        if let Err(error) = write_private(&folder.join(name), subscriptions) {
            log::error!("push: the subscriptions could not be kept: {error}");
        }
    }
    /// None: they are there, but can't be read now, and will be another time. (Taken for none,
    /// they would all be given back to the distributor.)
    fn kept(&self, folder: &Path, name: &str) -> Option<Vec<Subscription>> {
        Some(std::fs::read(folder.join(name)).ok().and_then(|text| serde_json::from_slice(&text).ok()).unwrap_or_default())
    }
}

/// Writes them where only the user can read them, all or nothing.
pub fn write_private(path: &Path, subscriptions: &[Subscription]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let part = path.with_extension("part");
    let mut file = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&part)?;
    file.write_all(&serde_json::to_vec(subscriptions)?)?;
    file.sync_all()?;
    std::fs::rename(part, path)
}

/// Why a page gets no subscription.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Refused {
    /// The site may not show notifications.
    NotAllowed,
    /// `applicationServerKey` is none.
    BadKey,
    /// There is a subscription with another key.
    OtherKey,
    /// There is no way to get one now.
    Failed,
}

/// A subscription as the settings list it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    pub who: Who,
    pub pushes: u64,
    pub last_push: u64,
}

#[derive(Default)]
struct State {
    subscriptions: Vec<Subscription>,
    /// Those that are being made: what comes for their tokens.
    waiting: HashMap<String, Sender<Letter>>,
    /// Whose they are.
    making: HashSet<Who>,
    /// Those of them that are to end as soon as they are made.
    unwanted: HashSet<Who>,
    /// Workers can be told now; until then letters stay where they are.
    ready: bool,
    /// Messages after which it is to be looked whether anything was shown.
    due: Vec<(Instant, String)>,
    /// What went wrong last with the distributor.
    trouble: Option<Trouble>,
}

struct Inner {
    browser: Box<dyn Browser>,
    address: Address,
    data_home: Option<PathBuf>,
    base: PathBuf,
    folder: PathBuf,
    mailbox: Mailbox,
    state: Mutex<State>,
    made: Condvar,
    /// Made when there is something to subscribe to.
    bus: Mutex<Option<Bus>>,
    /// Held while the file that has Kite started for messages is written, or taken away because
    /// nobody expects any more.
    keeper: Mutex<()>,
    /// Wakes the thread that takes the letters.
    wake: OwnedFd,
}

#[derive(Clone)]
pub struct Service(Arc<Inner>);

impl Service {
    /// `profile` is a folder in `base/profiles`; `program` how Kite is started. None: the
    /// folder can't be used, the subscriptions can't be read now, or the system lacks what is
    /// needed.
    pub fn open(base: &Path, profile: &Path, program: &Path, browser: Box<dyn Browser>) -> Option<Service> {
        Self::open_as(Address::of(base, program), bus::data_home(), base, profile, browser)
    }

    fn open_as(address: Address, data_home: Option<PathBuf>, base: &Path, profile: &Path, browser: Box<dyn Browser>) -> Option<Service> {
        let folder = profile.join(FOLDER);
        let Some(mut subscriptions) = browser.kept(&folder, FILE) else {
            log::info!("push: the subscriptions can't be read this time, and stay as they are");
            return None;
        };
        let mailbox = Mailbox::at(&folder);
        let watched = mailbox.mail().and_then(|mail| {
            let watch = inotify::init(inotify::CreateFlags::CLOEXEC | inotify::CreateFlags::NONBLOCK)?;
            inotify::add_watch(&watch, &mail, inotify::WatchFlags::MOVED_TO)?;
            Ok((watch, eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)?))
        });
        let (watch, wake) = match watched {
            Ok(watched) => watched,
            Err(error) => {
                log::error!("push: {} can't be used: {error}", folder.display());
                return None;
            }
        };
        subscriptions.retain(|subscription| subscription.keys.are_whole());
        let state = State { subscriptions, ..State::default() };
        let (state, base) = (Mutex::new(state), base.to_owned());
        let service = Service(Arc::new(Inner {
            browser,
            address,
            data_home,
            base,
            folder,
            mailbox,
            state,
            made: Condvar::new(),
            bus: Mutex::new(None),
            keeper: Mutex::new(()),
            wake,
        }));
        service.begin();
        // (There may be letters already.)
        service.0.wake();
        // (It doesn't keep the service: when that is let go of, the thread ends the next time it wakes.)
        let weak = Arc::downgrade(&service.0);
        let takes_letters = move || {
            let mut pause = None;
            loop {
                wait(&watch, weak.upgrade().map(|inner| inner.wake.try_clone()), pause);
                let Some(inner) = weak.upgrade() else { return };
                pause = inner.take_letters();
            }
        };
        std::thread::Builder::new().name("kweb-push".into()).spawn(takes_letters).ok()?;
        Some(service)
    }

    /// With subscriptions from before: is there for them again.
    fn begin(&self) {
        let left: Vec<String> = {
            let state = self.0.state();
            let known = |token: &String| state.subscriptions.iter().any(|subscription| subscription.token == *token && !subscription.is_over());
            self.0.mailbox.expected().into_iter().filter(|token| !known(token)).collect()
        };
        if !left.is_empty() || self.0.has_any() {
            let service = self.clone();
            let _ = std::thread::Builder::new().name("kweb-push-begin".into()).spawn(move || {
                let Some(bus) = service.0.bus() else { return };
                service.0.register_all(&bus);
                // (Kite ended in the middle of making or ending them.)
                service.0.let_go(left);
            });
        }
    }

    /// Workers can be told from now on.
    pub fn ready(&self) {
        self.0.state().ready = true;
        self.0.wake();
    }

    /// Waits for the push service: not on a thread anybody waits for.
    pub fn subscribe(&self, who: &Who, server_key: Option<Vec<u8>>) -> Result<Told, Refused> {
        if server_key.as_ref().is_some_and(|key| !is_server_key(key)) {
            return Err(Refused::BadKey);
        }
        let origin = who.origin();
        if who.scope.len() > LONGEST_SCOPE {
            return Err(Refused::Failed);
        }
        if origin.is_empty() || !self.0.browser.may_notify(who) {
            return Err(Refused::NotAllowed);
        }
        // One after the other, for the same registration.
        let mut state = self.0.state();
        while state.making.contains(who) {
            state = self.0.made.wait(state).unwrap_or_else(|e| e.into_inner());
        }
        if let Some(subscription) = state.of(who) {
            if subscription.server_key != server_key {
                return Err(Refused::OtherKey);
            }
            if !subscription.is_over() {
                return Ok(subscription.told());
            }
            if !subscription.may_begin_anew() {
                return Err(Refused::Failed);
            }
            let old = state.remove(|subscription| subscription.who == *who);
            self.0.changed_to_none(state, old);
            state = self.0.state();
        }
        let its = state.subscriptions.iter().map(|other| &other.who).chain(&state.making).filter(|other| other.origin() == origin);
        if its.count() >= MOST_TO_A_SITE {
            return Err(Refused::Failed);
        }
        state.making.insert(who.clone());
        drop(state);

        let made = self.0.make(who, server_key);

        // (It may have been unregistered meanwhile, or the site may not notify any more.)
        let is_wanted = self.0.browser.is_there(who) && self.0.browser.may_notify(who);
        let mut state = self.0.state();
        state.making.remove(who);
        let is_wanted = !state.unwanted.remove(who) && is_wanted;
        self.0.made.notify_all();
        if let Some(subscription) = made.as_ref().ok().filter(|_| !is_wanted) {
            let gone = [subscription.clone()];
            drop(state);
            self.0.end(&gone);
            return Err(Refused::Failed);
        }
        let subscription = match made {
            Ok(subscription) => {
                state.trouble = None;
                subscription
            }
            Err(trouble) => {
                log::warn!("push: no subscription for {origin}: {trouble}");
                state.trouble = Some(trouble);
                return Err(Refused::Failed);
            }
        };
        let told = subscription.told();
        state.subscriptions.push(subscription);
        self.0.keep(&state);
        Ok(told)
    }

    /// What a registration has now.
    pub fn subscription(&self, who: &Who) -> Option<Told> {
        let mut state = self.0.state();
        let subscription = state.of(who)?;
        if !subscription.is_over() {
            return Some(subscription.told());
        }
        if subscription.may_begin_anew() {
            let old = state.remove(|subscription| subscription.who == *who);
            self.0.changed_to_none(state, old);
        }
        None
    }

    /// Whether there was one.
    pub fn unsubscribe(&self, who: &Who) -> bool {
        !self.remove(|subscription| subscription.who == *who).is_empty()
    }

    /// Ends the subscriptions of these; their workers are not told. (The registration is gone,
    /// or the site's data was deleted.)
    pub fn clear(&self, whose: impl Fn(&Who) -> bool) {
        {
            let mut state = self.0.state();
            let making: Vec<Who> = state.making.iter().filter(|who| whose(who)).cloned().collect();
            state.unwanted.extend(making);
        }
        self.remove(|subscription| whose(&subscription.who));
    }

    fn remove(&self, which: impl Fn(&Subscription) -> bool) -> Vec<Subscription> {
        let mut state = self.0.state();
        let gone = state.remove(which);
        if !gone.is_empty() {
            self.0.keep(&state);
        }
        drop(state);
        self.0.end(&gone);
        gone
    }

    /// The user changed what sites may do: those that may not show notifications any more lose
    /// their subscriptions, and hear of it when they may again.
    pub fn permissions_changed(&self) {
        let all: Vec<Who> = self.0.state().subscriptions.iter().map(|subscription| subscription.who.clone()).collect();
        if all.is_empty() {
            return;
        }
        // (Asked without holding on to the subscriptions: whoever answers may want them.)
        let allowed: HashSet<Who> = all.into_iter().filter(|who| self.0.browser.may_notify(who)).collect();
        let mut ended = Vec::new();
        let mut state = self.0.state();
        for subscription in &mut state.subscriptions {
            if !allowed.contains(&subscription.who) && !subscription.is_over() {
                subscription.revoke();
                ended.push(subscription.clone());
            }
        }
        // (One that is over because it said too much without showing anything stays so until
        // the user has been there.)
        let back = state.remove(|subscription| subscription.is_revoked() && allowed.contains(&subscription.who));
        self.0.keep(&state);
        self.0.changed_to_none(state, back);
        self.0.end(&ended);
    }

    /// The user is at this site (an origin), in a tab (of a container, or "", or a private one).
    pub fn visited(&self, origin: &str, container: &str, private: bool) {
        let is_there = |who: &Who| who.container == container && who.private == private && who.origin() == origin;
        let mut state = self.0.state();
        let mut news = false;
        for subscription in state.subscriptions.iter_mut().filter(|subscription| is_there(&subscription.who)) {
            // (It is counted in days: not each page is worth writing down.)
            news |= subscription.visited <= subscription.last_push || now().saturating_sub(subscription.visited) > AN_HOUR;
            subscription.visited = now();
        }
        if news {
            let old = state.remove(|subscription| is_there(&subscription.who) && subscription.may_begin_anew());
            self.0.keep(&state);
            self.0.changed_to_none(state, old);
        }
    }

    pub fn list(&self) -> Vec<Listed> {
        let state = self.0.state();
        let live = state.subscriptions.iter().filter(|subscription| !subscription.is_over());
        live.map(|one| Listed { who: one.who.clone(), pushes: one.pushes, last_push: one.last_push }).collect()
    }

    /// Why the last subscription could not be made, if it couldn't.
    pub fn trouble(&self) -> Option<Trouble> {
        self.0.state().trouble.clone()
    }
}

impl State {
    fn of(&self, who: &Who) -> Option<&Subscription> {
        self.subscriptions.iter().find(|subscription| subscription.who == *who)
    }

    fn remove(&mut self, which: impl Fn(&Subscription) -> bool) -> Vec<Subscription> {
        let (gone, stay) = std::mem::take(&mut self.subscriptions).into_iter().partition(|one| which(one));
        self.subscriptions = stay;
        gone
    }
}

/// Until there is a letter, somebody wakes the thread, or the time is over.
fn wait(watch: &OwnedFd, wake: Option<std::io::Result<OwnedFd>>, pause: Option<Duration>) {
    let Some(Ok(wake)) = wake else { return };
    let pause = pause.map(|pause| Timespec { tv_sec: pause.as_secs() as _, tv_nsec: pause.subsec_nanos() as _ });
    let mut both = [PollFd::new(watch, PollFlags::IN), PollFd::new(&wake, PollFlags::IN)];
    if poll(&mut both, pause.as_ref()).is_err() {
        // (A signal; or something that would come again at once.)
        std::thread::sleep(Duration::from_millis(100));
    }
    // What is there to be read only says that it is time to look.
    let mut bytes = [0; 4096];
    while rustix::io::read(watch, &mut bytes).is_ok_and(|read| read > 0) {}
    let _ = rustix::io::read(&wake, &mut bytes);
}

impl Inner {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn keeper(&self) -> MutexGuard<'_, ()> {
        self.keeper.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn has_any(&self) -> bool {
        self.state().subscriptions.iter().any(|subscription| !subscription.is_over())
    }

    fn wake(&self) {
        let _ = rustix::io::write(&self.wake, &1u64.to_ne_bytes());
    }

    fn keep(&self, state: &State) {
        let kept: Vec<Subscription> = state.subscriptions.iter().filter(|subscription| !subscription.who.private).cloned().collect();
        self.browser.keep(&self.folder, FILE, &kept);
    }

    /// The connection to the bus, made if there is none, or a new one if it was cut.
    fn bus(self: &Arc<Self>) -> Option<Bus> {
        let mut bus = self.bus.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(bus) = bus.as_ref().filter(|bus| !bus.is_closed()) {
            return Some(bus.clone());
        }
        let (came, words) = channel();
        let connected = Bus::connect(&self.address.name, Claim::Kite, PostOffice::at(&self.base), came);
        let new = match connected {
            Ok(new) => new,
            Err(error) => {
                log::warn!("push: no connection to the session bus: {error}");
                return None;
            }
        };
        self.drops_unknown_tokens(&new, words);
        // A distributor that comes later, or again, is to know the subscriptions.
        let (weak, watched) = (Arc::downgrade(self), new.clone());
        let _ = std::thread::Builder::new().name("kweb-push-bus".into()).spawn(move || {
            let arrived = || {
                if let Some(inner) = weak.upgrade() {
                    inner.register_all(&watched);
                }
            };
            if let Err(error) = watched.watch_distributors(arrived) {
                log::warn!("push: the bus says nothing of distributors: {error}");
            }
        });
        *bus = Some(new.clone());
        Some(new)
    }

    /// Tells the distributor of messages for subscriptions there are no more.
    fn drops_unknown_tokens(self: &Arc<Self>, bus: &Bus, words: Receiver<String>) {
        let (bus, profiles) = (bus.clone(), self.base.join("profiles"));
        let _ = std::thread::Builder::new().name("kweb-push-lost".into()).spawn(move || {
            for token in words {
                if !token.is_empty() && profiles.is_dir() {
                    bus.unregister(&token);
                }
            }
        });
    }

    /// Tells the distributor of all subscriptions: it says each one's address, which may be
    /// another than before.
    fn register_all(&self, bus: &Bus) {
        let live: Vec<Subscription> = self.state().subscriptions.iter().filter(|subscription| !subscription.is_over()).cloned().collect();
        if live.is_empty() {
            return;
        }
        {
            let _keeper = self.keeper();
            live.iter().for_each(|one| drop(self.mailbox.expect(&one.token)));
            bus.install_keeper(&self.address, self.data_home.clone());
        }
        for one in live {
            let result = bus.register(&self.address.name, &one.token, &description(&one.who), one.server_key.as_deref());
            if let Err(trouble) = &result {
                log::warn!("push: {trouble}");
            }
            let not_there = matches!(result, Err(Trouble::NoDistributor));
            self.state().trouble = result.err();
            if not_there {
                // (It will be told when it comes.)
                return;
            }
        }
    }

    fn make(self: &Arc<Self>, who: &Who, server_key: Option<Vec<u8>>) -> Result<Subscription, Trouble> {
        let bus = self.bus().ok_or(Trouble::NoBus)?;
        if bus.distributor().is_none() {
            return Err(Trouble::NoDistributor);
        }
        let keys = Keys::new().ok_or_else(|| Trouble::Refused("no random numbers".into()))?;
        let token = uuid::Uuid::new_v4().to_string();
        {
            // (Expected first: the end of another one takes the file away if nothing is.)
            let _keeper = self.keeper();
            self.mailbox.expect(&token).map_err(|error| Trouble::Refused(error.to_string()))?;
            bus.install_keeper(&self.address, self.data_home.clone());
        }
        let (sender, letters) = channel();
        self.state().waiting.insert(token.clone(), sender);

        let answer = bus.register(&self.address.name, &token, &description(who), server_key.as_deref()).and_then(|()| match letters.recv_timeout(PATIENCE) {
            Ok(Letter { what: What::Endpoint(endpoint), .. }) => Ok(endpoint),
            Ok(_) => Err(Trouble::Refused("it ended the subscription at once".into())),
            Err(_) => Err(Trouble::Refused("no address came".into())),
        });
        self.state().waiting.remove(&token);
        match answer {
            Ok(endpoint) => Ok(Subscription::new(token, who.clone(), endpoint, keys, server_key, now())),
            Err(trouble) => {
                self.let_go(vec![token]);
                Err(trouble)
            }
        }
    }

    /// These tokens are of no use any more: the distributor is told, in its own time, and
    /// if there are no others there is nothing to keep messages for.
    fn let_go(self: &Arc<Self>, tokens: Vec<String>) {
        let inner = self.clone();
        let _ = std::thread::Builder::new().name("kweb-push-end".into()).spawn(move || {
            let expected = inner.mailbox.expected();
            for token in tokens {
                // (One that isn't expected was let go of before. One that nobody could be told of
                // is tried again when Kite starts next.)
                if expected.contains(&token) && inner.bus().is_some_and(|bus| bus.unregister(&token)) {
                    inner.mailbox.expect_no_more(&token);
                }
                inner.mailbox.forget(&token);
            }
            let _keeper = inner.keeper();
            if !inner.has_any() && !PostOffice::at(&inner.base).expects_anything() {
                bus::uninstall_keeper(&inner.address, inner.data_home.clone());
            }
        });
    }

    fn end(self: &Arc<Self>, gone: &[Subscription]) {
        if !gone.is_empty() {
            self.let_go(gone.iter().map(|subscription| subscription.token.clone()).collect());
        }
    }

    /// The workers of these are to subscribe anew, if they want to.
    fn changed_to_none(self: &Arc<Self>, state: MutexGuard<'_, State>, old: Vec<Subscription>) {
        if old.is_empty() {
            return;
        }
        self.keep(&state);
        drop(state);
        for subscription in &old {
            self.browser.tell(Word::Changed { who: subscription.who.clone(), old: subscription.told(), new: None });
        }
        self.end(&old);
    }

    // ---- what the distributor says ----

    /// Deals with all that is there. Returns when to look again if nothing comes until then.
    fn take_letters(self: &Arc<Self>) -> Option<Duration> {
        self.look_what_was_shown();
        let mut is_waited_for = false;
        for (file, letter) in self.mailbox.letters() {
            let is_message = matches!(letter.what, What::Message { .. });
            let (waits, ready, subscription, making) = {
                let state = self.state();
                let its = state.subscriptions.iter().find(|subscription| subscription.token == letter.token);
                (state.waiting.get(&letter.token).cloned(), state.ready, its.map(|its| its.endpoint.clone()), !state.making.is_empty())
            };
            // (A message can come before the page that subscribes has been told.)
            if is_message && subscription.is_none() && making {
                continue;
            }
            match waits {
                Some(page) => {
                    let _ = page.send(letter);
                }
                // (Nothing to tell anybody: of a subscription that is no more, or the address
                // it has, which is said each time Kite starts.)
                None if subscription.is_none() => {}
                None if matches!(&letter.what, What::Endpoint(endpoint) if Some(endpoint) == subscription.as_ref()) => {}
                None if !ready => {
                    is_waited_for = true;
                    continue;
                }
                None if is_message => self.message(letter),
                None => self.word(letter),
            }
            self.mailbox.done(&file);
        }
        if is_waited_for {
            self.browser.is_waited_for();
        }
        let state = self.state();
        let due = state.due.iter().map(|(when, _)| when.saturating_duration_since(Instant::now())).min();
        // (While a page subscribes, its messages wait: it may have been told by now.)
        due.or((!state.making.is_empty()).then_some(Duration::from_millis(500)))
    }

    /// The address of a subscription is another, or it is over.
    fn word(self: &Arc<Self>, letter: Letter) {
        let mut state = self.state();
        let Some(subscription) = state.subscriptions.iter_mut().find(|subscription| subscription.token == letter.token) else { return };
        if subscription.is_over() {
            return;
        }
        let (who, old) = (subscription.who.clone(), subscription.told());
        match letter.what {
            What::Endpoint(endpoint) if endpoint != subscription.endpoint => {
                subscription.endpoint = endpoint;
                let new = Some(subscription.told());
                self.keep(&state);
                drop(state);
                self.browser.tell(Word::Changed { who, old, new });
            }
            What::Over => {
                let gone = state.remove(|subscription| subscription.token == letter.token);
                self.keep(&state);
                drop(state);
                self.mailbox.expect_no_more(&letter.token);
                self.let_go(Vec::new());
                if gone.iter().any(|one| self.browser.may_notify(&one.who)) {
                    self.browser.tell(Word::Changed { who, old, new: None });
                }
            }
            What::Endpoint(_) | What::Message { .. } => {}
        }
    }

    fn message(self: &Arc<Self>, letter: Letter) {
        let What::Message { name } = letter.what else { return };
        let who = {
            let state = self.state();
            let subscription = state.subscriptions.iter().find(|subscription| subscription.token == letter.token);
            subscription.filter(|subscription| !subscription.is_over()).map(|subscription| subscription.who.clone())
        };
        // (Asked without holding on to the subscriptions: whoever answers may want them.)
        let Some(who) = who else { return };
        if !self.browser.may_notify(&who) {
            return log::info!("push: a message of a site that may show no notifications");
        }
        let open = self.browser.is_open(&who);
        let mut state = self.state();
        let Some(subscription) = state.subscriptions.iter_mut().find(|subscription| subscription.token == letter.token) else { return };
        if subscription.knows(&name) {
            return;
        }
        subscription.pushed(open, now());
        // (The user hasn't been there for two months: this is the last.)
        let ended = subscription.is_over().then(|| subscription.clone());
        let keys = subscription.keys.clone();
        state.due.push((Instant::now() + TIME_TO_SHOW, letter.token));
        self.keep(&state);
        drop(state);
        self.end(ended.as_slice());
        let text = match letter.body.is_empty() {
            true => None,
            false => match keys.open(&letter.body) {
                Ok(text) => Some(text),
                Err(why) => return log::warn!("push: a message for {} can't be read: {why}", who.origin()),
            },
        };
        self.browser.tell(Word::Push { who, text });
    }

    fn look_what_was_shown(self: &Arc<Self>) {
        let due: Vec<(String, Who)> = {
            let mut state = self.state();
            let (due, later): (Vec<_>, Vec<_>) = std::mem::take(&mut state.due).into_iter().partition(|(when, _)| *when <= Instant::now());
            state.due = later;
            let whose = |token: &str| state.subscriptions.iter().find(|one| one.token == token).map(|one| one.who.clone());
            due.into_iter().filter_map(|(_, token)| whose(&token).map(|who| (token, who))).collect()
        };
        for (token, who) in due {
            if self.browser.shows_notification(&who) {
                continue;
            }
            let mut state = self.state();
            let Some(subscription) = state.subscriptions.iter_mut().find(|subscription| subscription.token == token) else { continue };
            subscription.was_silent();
            let ended = subscription.is_over().then(|| subscription.clone());
            self.keep(&state);
            drop(state);
            if let Some(ended) = ended {
                log::info!("push: {} sent too many messages without showing anything", who.origin());
                self.end(&[ended]);
            }
        }
    }
}

/// What System Settings says it is for.
fn description(who: &Who) -> String {
    if who.private {
        return "Kite: messages in a private window".to_owned();
    }
    let host = url::Url::parse(&who.scope).ok().and_then(|url| url.host_str().map(str::to_owned)).unwrap_or_default();
    let mut text = format!("Kite: messages from {host}");
    // (The specification has at most 100 bytes.)
    while text.len() > 100 {
        text.pop();
    }
    text
}
