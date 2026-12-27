//! Kite's side: who may be listened to, and the recognition process.

use std::ffi::OsString;
use std::fs::File;
use std::os::fd::OwnedFd;
use std::process::Child;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Once, RwLock};
use std::time::{Duration, Instant};

use kweb_bridge::talk::{self, Talk};
use kweb_bridge::{Bytes, Handed};

use crate::process::{ToKite, ToProcess};
use crate::{locked, Available, Begin, Failure, Install, Installed, Said, Told, INSTALLED, RATE, TOLD};

/// What there is of models, which the program that has kweb in it looks after.
pub trait Models: Send + Sync {
    /// Which one a language is for (as BCP 47 has it), and what that calls the language.
    fn for_language(&self, language: &str) -> Option<Choice>;
    /// Whether that model is on this computer.
    fn is_here(&self, model: &str) -> bool;
    fn open(&self, model: &str) -> std::io::Result<File>;
}

#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub model: String,
    pub language: String,
}

/// What a page would like of the user.
#[derive(Clone, Debug, PartialEq)]
pub enum Wish {
    /// These models, which are not here: to be asked for, and then downloaded. Then [`answer`].
    Models { id: u64, models: Vec<String> },
    /// Nothing any more: nobody waits for that answer.
    Nothing { id: u64 },
}

/// (In which tab, and what.)
type Hears = Arc<dyn Fn(u64, Wish) + Send + Sync>;
static WISHES: RwLock<Option<Hears>> = RwLock::new(None);

/// `hears` is told what pages would like. Without it nothing can be downloaded for them.
pub fn on_wish(hears: impl Fn(u64, Wish) + Send + Sync + 'static) {
    *WISHES.write().unwrap_or_else(|error| error.into_inner()) = Some(Arc::new(hears));
}

fn wishes() -> Option<Hears> {
    WISHES.read().unwrap_or_else(|error| error.into_inner()).clone()
}

static MODELS: RwLock<Option<Arc<dyn Models>>> = RwLock::new(None);
static ON: AtomicBool = AtomicBool::new(true);

pub fn set_models(models: Arc<dyn Models>) {
    *MODELS.write().unwrap_or_else(|error| error.into_inner()) = Some(models);
}

/// Whether pages may have speech recognised at all: the user's to say.
pub fn set_on(on: bool) {
    ON.store(on, Ordering::SeqCst);
    if !on {
        end_all();
    }
}

fn models() -> Option<Arc<dyn Models>> {
    let there = ON.load(Ordering::SeqCst) && crate::supported().is_ok();
    there.then(|| MODELS.read().unwrap_or_else(|error| error.into_inner()).clone()).flatten()
}

// ---- which languages ----

pub(crate) fn available(languages: &[String]) -> Vec<Available> {
    let models = models();
    let of = |language: &String| {
        let Some((models, choice)) = models.as_ref().and_then(|models| Some((models, models.for_language(language)?))) else { return Available::No };
        if models.is_here(&choice.model) {
            Available::Yes
        } else {
            Available::Downloadable
        }
    };
    languages.iter().map(of).collect()
}

/// The questions pages wait for an answer to, and in which tab.
static ASKED: Mutex<Vec<(u64, u64)>> = Mutex::new(Vec::new());
/// How many one page process may have at once.
const MOST_ASKED: usize = 8;

pub(crate) fn install(asked: Install) {
    let answer = |how| INSTALLED.give_to_owner_of(asked.id, (asked.id, how));
    let Some(models) = models().filter(|_| !asked.languages.is_empty()) else { return answer(Installed::Impossible) };
    let mut missing: Vec<String> = Vec::new();
    for language in &asked.languages {
        let Some(choice) = models.for_language(language) else { return answer(Installed::Impossible) };
        if !models.is_here(&choice.model) && !missing.contains(&choice.model) {
            missing.push(choice.model);
        }
    }
    if missing.is_empty() {
        return answer(Installed::Yes);
    }
    let Some(wishes) = wishes() else { return answer(Installed::Impossible) };
    look_after_the_gone();
    let process = kweb_bridge::process_of(asked.id);
    let many = {
        let mut all = locked(&ASKED);
        let many = all.iter().filter(|(id, _)| kweb_bridge::process_of(*id) == process).count() >= MOST_ASKED;
        if !many {
            all.push((asked.id, asked.view));
        }
        many
    };
    if many {
        return answer(Installed::Impossible);
    }
    wishes(asked.view, Wish::Models { id: asked.id, models: missing });
}

/// What has become of what a page wished for ([`Wish::Models`]).
pub fn answer(id: u64, how: Installed) {
    if take(id).is_some() {
        INSTALLED.give_to_owner_of(id, (id, how));
    }
}

pub(crate) fn withdraw(id: u64) {
    if let (Some(view), Some(wishes)) = (take(id), wishes()) {
        wishes(view, Wish::Nothing { id });
    }
}

fn take(id: u64) -> Option<u64> {
    let mut all = locked(&ASKED);
    let at = all.iter().position(|(other, _)| *other == id)?;
    Some(all.swap_remove(at).1)
}

/// A page process that ends says nothing more: whatever it wanted is over.
fn look_after_the_gone() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        kweb_bridge::on_gone(|process| {
            let is_theirs = |id: &u64| kweb_bridge::process_of(*id) == process;
            let asked: Vec<u64> = locked(&ASKED).iter().map(|(id, _)| *id).filter(is_theirs).collect();
            asked.into_iter().for_each(withdraw);
            let sessions: Vec<u64> = locked(&STATE).sessions.iter().map(|session| session.id).filter(is_theirs).collect();
            sessions.into_iter().for_each(forget);
        })
    });
}

// ---- who is listened to ----

/// How long a model stays in memory after its last use: people pause, and say more.
const KEPT: Duration = Duration::from_secs(5);
/// How long the engine may take to have its model (from a slow disk), or to be done with what
/// somebody has said, before it is taken for broken.
const PATIENCE: Duration = Duration::from_secs(60);
/// How many may be listened to: the one that speaks, and those of whom the last words are still
/// recognised.
const MOST: usize = 4;

struct Running {
    number: u64,
    model: String,
    talk: Talk<ToProcess>,
    child: Child,
    begun: Instant,
    /// The model is in memory.
    loaded: bool,
    /// Since when nobody has needed it.
    idle: Option<Instant>,
    /// It has been told to go, and is not to be used again.
    going: bool,
}

impl Running {
    /// (`ended` hears of it. Nothing it has is worth waiting for.)
    fn go(&mut self) {
        self.going = true;
        let _ = self.child.kill();
    }
}

struct Session {
    id: u64,
    /// In which process ([`Running::number`]).
    runs_in: u64,
    begun: Instant,
    /// Samples it was given.
    heard: u64,
    stopped: Option<Instant>,
}

struct State {
    running: Vec<Running>,
    sessions: Vec<Session>,
}

static STATE: Mutex<State> = Mutex::new(State { running: Vec::new(), sessions: Vec::new() });

impl State {
    fn talk_of(&self, id: u64) -> Option<&Talk<ToProcess>> {
        let session = self.sessions.iter().find(|session| session.id == id)?;
        self.running.iter().find(|running| running.number == session.runs_in).map(|running| &running.talk)
    }

    /// Of a session that is over.
    fn take(&mut self, id: u64) -> bool {
        let before = self.sessions.len();
        self.sessions.retain(|session| session.id != id);
        for running in &mut self.running {
            if running.idle.is_none() && !self.sessions.iter().any(|session| session.runs_in == running.number) {
                running.idle = Some(Instant::now());
            }
        }
        self.sessions.len() < before
    }
}

fn tell(id: u64, told: Told) {
    TOLD.give_to_owner_of(id, (id, told));
}

pub(crate) fn begin(asked: Begin) {
    look_after_the_gone();
    if let Err(failure) = try_to_begin(&asked) {
        tell(asked.id, Told::Failed(failure));
    }
}

fn try_to_begin(asked: &Begin) -> Result<(), Failure> {
    let models = models().ok_or(Failure::NotAllowed)?;
    let choice = models.for_language(&asked.language).ok_or(Failure::NotAllowed)?;
    let mut state = locked(&STATE);
    if state.sessions.len() >= MOST || state.sessions.iter().any(|session| session.stopped.is_none()) {
        return Err(Failure::Concurrent);
    }
    // (There may be one of another model, which nobody needs or which is not done yet.)
    for other in state.running.iter_mut().filter(|running| running.model != choice.model && running.idle.is_some()) {
        other.go();
    }
    let running = match state.running.iter_mut().find(|running| running.model == choice.model && !running.going) {
        Some(running) => running,
        None => {
            let begun = start(&choice.model, models.as_ref()).map_err(|error| {
                log::error!("The recognition process could not be started: {error}");
                Failure::NotAllowed
            })?;
            state.running.push(begun);
            state.running.last_mut().ok_or(Failure::NotAllowed)?
        }
    };
    running.idle = None;
    running.talk.say(&ToProcess::Begin(asked.id, choice.language));
    let runs_in = running.number;
    state.sessions.push(Session { id: asked.id, runs_in, begun: Instant::now(), heard: 0, stopped: None });
    Ok(())
}

pub(crate) fn hear(id: u64, sound: Bytes) {
    let mut state = locked(&STATE);
    let Some(session) = state.sessions.iter_mut().find(|session| session.id == id && session.stopped.is_none()) else { return };
    session.heard += sound.0.len() as u64 / 4;
    // (Nobody speaks faster than time goes by; it may be told late.)
    if session.heard as f64 > (session.begun.elapsed().as_secs_f64() * 1.5 + 60.0) * f64::from(RATE) {
        return;
    }
    if let Some(talk) = state.talk_of(id) {
        talk.say(&ToProcess::Sound(id, sound));
    }
}

pub(crate) fn stop(id: u64) {
    let mut state = locked(&STATE);
    let Some(session) = state.sessions.iter_mut().find(|session| session.id == id && session.stopped.is_none()) else { return };
    session.stopped = Some(Instant::now());
    if let Some(talk) = state.talk_of(id) {
        talk.say(&ToProcess::Stop(id));
    }
}

pub(crate) fn forget(id: u64) {
    let mut state = locked(&STATE);
    if let Some(talk) = state.talk_of(id) {
        talk.say(&ToProcess::Forget(id));
    }
    state.take(id);
}

// ---- the recognition process ----

/// What a recognition process is told of its sandbox: the arguments after its own two.
static SANDBOX: RwLock<Option<fn() -> Vec<OsString>>> = RwLock::new(None);

pub fn tell_at_start(more: fn() -> Vec<OsString>) {
    *SANDBOX.write().unwrap_or_else(|error| error.into_inner()) = Some(more);
}

/// The recognition processes there are, as the system calls them.
pub fn in_system() -> Vec<u32> {
    locked(&STATE).running.iter().map(|running| running.child.id()).collect()
}

/// Kite ends, or nobody is to be listened to any more.
pub fn end_all() {
    let (mut processes, sessions) = {
        let mut state = locked(&STATE);
        (std::mem::take(&mut state.running), std::mem::take(&mut state.sessions))
    };
    for running in &mut processes {
        let _ = running.child.kill();
        let _ = running.child.wait();
    }
    for session in sessions {
        tell(session.id, Told::Failed(Failure::NotAllowed));
    }
}

fn start(model: &str, models: &dyn Models) -> std::io::Result<Running> {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let number = NEXT.fetch_add(1, Ordering::Relaxed);
    let file = models.open(model)?;
    let (ours, theirs) = talk::sockets()?;
    let mut command = kweb_bridge::this_program("kite-speech");
    command.arg("--speech-process");
    talk::hand_to(&mut command, &theirs);
    // (Asked here: in its sandbox it may not be told.)
    #[cfg(engine)]
    let threads = crate::engine::threads(std::thread::available_parallelism().map_or(1, usize::from));
    #[cfg(not(engine))]
    let threads = 1;
    command.arg(threads.to_string());
    let sandbox = *SANDBOX.read().unwrap_or_else(|error| error.into_inner());
    command.args(sandbox.map(|more| more()).unwrap_or_default());
    let talk = Talk::<ToProcess>::over(ours, &format!("speech process {number}"), move |said| heard(number, said), move || ended(number))?;
    talk.say(&ToProcess::Load(Handed(OwnedFd::from(file))));
    let child = command.spawn()?;
    // (Only the new process holds that end now, so that its end is noticed.)
    drop(theirs);
    log::debug!("Speech process {number} is {}, for {model}", child.id());
    let watch = std::thread::Builder::new().name("watches speech".to_owned()).spawn(move || {
        while look_after(number) {
            std::thread::sleep(Duration::from_millis(500));
        }
    });
    if let Err(error) = watch {
        log::error!("Nobody watches speech process {number}: {error}");
    }
    Ok(Running { number, model: model.to_owned(), talk, child, begun: Instant::now(), loaded: false, idle: None, going: false })
}

/// Whether it is still there. Ends it if nobody has needed it for a while, or if it is stuck.
fn look_after(number: u64) -> bool {
    let mut state = locked(&STATE);
    let stuck = state.sessions.iter().any(|session| session.runs_in == number && session.stopped.is_some_and(|since| since.elapsed() > PATIENCE));
    let Some(running) = state.running.iter_mut().find(|running| running.number == number) else { return false };
    if running.going {
        return true;
    }
    let stuck = stuck || (!running.loaded && running.begun.elapsed() > PATIENCE);
    if stuck {
        log::error!("Speech process {number} does nothing any more");
    }
    if stuck || running.idle.is_some_and(|since| since.elapsed() > KEPT) {
        running.go();
    }
    true
}

/// Its end of the wire is closed.
fn ended(number: u64) {
    let (running, sessions) = {
        let mut state = locked(&STATE);
        let Some(at) = state.running.iter().position(|running| running.number == number) else { return };
        let running = state.running.swap_remove(at);
        let (over, others) = std::mem::take(&mut state.sessions).into_iter().partition::<Vec<_>, _>(|session| session.runs_in == number);
        state.sessions = others;
        (running, over)
    };
    let Running { mut child, idle, .. } = running;
    let _ = child.kill();
    let status = child.wait();
    if idle.is_none() {
        let fault = status.map(kweb_bridge::fault_of).map_or_else(|error| error.to_string(), |fault| fault.unwrap_or_else(|| "has ended".to_owned()));
        log::error!("Speech process {number} {fault}");
    } else {
        log::debug!("Speech process {number} has ended");
    }
    for session in sessions {
        tell(session.id, Told::Failed(Failure::NotAllowed));
    }
}

/// The longest utterance that is passed on, in bytes.
const LONGEST: usize = 64 * 1024;

fn heard(number: u64, said: ToKite) {
    let is_in = |state: &State, id: u64| state.sessions.iter().any(|session| session.id == id && session.runs_in == number);
    match said {
        ToKite::Loaded(true) => {
            if let Some(running) = locked(&STATE).running.iter_mut().find(|running| running.number == number) {
                running.loaded = true;
                log::debug!("Speech process {number} was ready after {:?}", running.begun.elapsed());
            }
        }
        ToKite::Loaded(false) => log::error!("Speech process {number} can do nothing with its model"),
        ToKite::Listening(id) => {
            if is_in(&locked(&STATE), id) {
                tell(id, Told::Listening);
            }
        }
        ToKite::Said(id, said) => {
            if is_in(&locked(&STATE), id) {
                let confidence = if said.confidence.is_finite() { said.confidence.clamp(0.0, 1.0) } else { 0.0 };
                let words = if said.words.len() > LONGEST { said.words.chars().take(LONGEST / 4).collect() } else { said.words };
                tell(id, Told::Said(Said { words, confidence, ..said }));
            }
        }
        ToKite::Done(id) => {
            let mut state = locked(&STATE);
            if is_in(&state, id) && state.take(id) {
                drop(state);
                tell(id, Told::Done);
            }
        }
        ToKite::Failed(id) => {
            let mut state = locked(&STATE);
            if is_in(&state, id) && state.take(id) {
                drop(state);
                tell(id, Told::Failed(Failure::NotAllowed));
            }
        }
        ToKite::Log(level, target, text) => {
            let level = log::Level::iter().find(|known| *known as usize == level).unwrap_or(log::Level::Error);
            let text: String = text.chars().take(4000).collect();
            // (Only this crate has something to say there.)
            log::log!(target: "kweb_dictation", level, "(speech process {number}) {target}: {text}");
        }
    }
}
