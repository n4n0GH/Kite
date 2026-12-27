//! Speech to text for kweb's pages (`SpeechRecognition`), on this computer: nothing of what is
//! said ever leaves it.
//!
//! Three kinds of processes have a part in it:
//!
//! - The **page's** ([`page`]) has the sound, from a track that the page may hear anyway (the
//!   microphone's by `getUserMedia`, with the user's permission), and gets the words. Nothing
//!   here gives a page any sound.
//! - **Kite's** ([`kite`]) decides: whether the page may begin, with which model, and whether a
//!   model that isn't there may be downloaded (the user is asked). It passes the sound on.
//! - The **recognition process** ([`process`]) turns sound into words, with parakeet.cpp
//!   ([`engine`]), in a sandbox that lets it open no file at all: it is handed the model, open.
//!   It is started when somebody speaks, and ended soon after. A fault in it ends it, and is an
//!   error for the page.
//!
//! Without the engine's source (`parakeet/prepare.sh`), or on a processor it doesn't run on,
//! all of this is there and says that there is no speech recognition ([`supported`]).

#[cfg(engine)]
pub mod engine;
#[cfg(debug_assertions)]
#[doc(hidden)]
pub mod forge;
pub mod kite;
pub mod page;
pub mod process;

use kweb_bridge::{Bytes, Known, Order, Question, Word};
use serde::{Deserialize, Serialize};

/// Samples a second, of the one channel that the models hear.
pub const RATE: u32 = 16_000;

/// Whether this computer can turn speech into text, or why not.
pub fn supported() -> Result<(), Unsupported> {
    if cfg!(not(engine)) {
        return Err(Unsupported::NotBuilt);
    }
    // (What build.rs compiles it for.)
    #[cfg(target_arch = "x86_64")]
    {
        let all = std::arch::is_x86_feature_detected!("avx2")
            && std::arch::is_x86_feature_detected!("fma")
            && std::arch::is_x86_feature_detected!("f16c")
            && std::arch::is_x86_feature_detected!("bmi2")
            && std::arch::is_x86_feature_detected!("sse4.2");
        // (A test hook: a computer without.)
        if !all || std::env::var_os("KWEB_TEST_OLD_PROCESSOR").is_some() {
            return Err(Unsupported::Processor);
        }
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unsupported {
    /// This kweb was built without the engine, or for a processor it doesn't know.
    NotBuilt,
    /// An x86-64 processor without AVX2 (before about 2013, and some small ones since).
    Processor,
}

/// Of a language, for a page.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Available {
    No,
    /// Once the user has let its model be downloaded.
    Downloadable,
    Yes,
}

/// How it went with models that a page wanted to be there.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Installed {
    Yes,
    /// The user doesn't want it.
    Refused,
    /// The download did not work out.
    Failed,
    /// Nobody could be asked, or there is none for the language.
    Impossible,
}

/// To the page that listens.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Told {
    /// The engine is ready. What was given to it before this is not lost.
    Listening,
    Said(Said),
    /// After [`page::Listening::stop`]: that was all.
    Done,
    /// It is over; the word for why is the one Firefox has.
    Failed(Failure),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Said {
    /// All of the utterance so far.
    pub words: String,
    /// It is over: what comes next is another.
    pub over: bool,
    /// 0 to 1.
    pub confidence: f32,
    /// How many samples had been heard by then, since the beginning.
    pub heard: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Failure {
    /// Somebody else is listened to: one at a time, in all of Kite.
    Concurrent,
    /// There is nobody who could listen: it is switched off, or broken.
    NotAllowed,
}

/// The longest language a page may say, and the most of them at once.
const LONGEST_LANGUAGE: usize = 100;
const MOST_LANGUAGES: usize = 100;
/// What a page may say at once, in samples: some seconds.
const MOST_AT_ONCE: usize = 10 * RATE as usize;

fn are_some(languages: &[String]) -> bool {
    languages.len() <= MOST_LANGUAGES && languages.iter().all(|language| language.len() <= LONGEST_LANGUAGE)
}

/// Whether the process that says it has made the number itself (so that none has anything to do
/// with what another one's pages say or hear), and has a page in that tab.
fn is_their_own(view: u64, id: u64) -> bool {
    kweb_bridge::is_callers(id) && kweb_bridge::theirs::caller_has_view_now(view)
}

/// For which of these languages there is what.
static AVAILABLE: Question<Vec<String>, Vec<Available>> =
    Question::with("speech for languages", |languages: Vec<String>| kite::available(&languages)).only(|languages| are_some(languages));

#[derive(Serialize, Deserialize)]
struct Install {
    view: u64,
    id: u64,
    languages: Vec<String>,
}

/// Models are to be there for these languages. Answered with [`INSTALLED`].
static INSTALL: Word<Install> = Word::with("speech models", kite::install).only(|asked| is_their_own(asked.view, asked.id) && are_some(&asked.languages));
/// Nobody waits for that answer any more.
static WITHDRAWN: Word<u64> = Word::with("speech models no more", kite::withdraw).only(|id| kweb_bridge::is_callers(*id));
static INSTALLED: Order<(u64, Installed)> = Order::new("speech models are there", |(id, how)| page::installed(id, how));

#[derive(Serialize, Deserialize)]
struct Begin {
    view: u64,
    id: u64,
    language: String,
}

static BEGIN: Word<Begin> =
    Word::with("listen to speech", kite::begin).only(|asked| is_their_own(asked.view, asked.id) && are_some(std::slice::from_ref(&asked.language)));
/// Samples, as bytes of 32-bit numbers from -1 to 1, the lowest byte first.
static SOUND: Word<(u64, Bytes)> =
    Word::with("speech", |(id, sound)| kite::hear(id, sound)).only(|(id, sound)| kweb_bridge::is_callers(*id) && sound.0.len() <= 4 * MOST_AT_ONCE);
/// No more is to come, and what was said last is waited for.
static STOP: Word<u64> = Word::with("speech ends", kite::stop).only(|id| kweb_bridge::is_callers(*id));
/// Nothing is waited for any more.
static FORGET: Word<u64> = Word::with("speech is not for anybody", kite::forget).only(|id| kweb_bridge::is_callers(*id));
static TOLD: Order<(u64, Told)> = Order::new("speech was heard", |(id, told)| page::told(id, told));

pub fn known(known: &mut Known) {
    known.orders.push(&INSTALLED);
    known.orders.push(&TOLD);
    known.heard.extend([&AVAILABLE as &dyn kweb_bridge::AnyHeard, &INSTALL, &WITHDRAWN, &BEGIN, &SOUND, &STOP, &FORGET]);
}

fn to_bytes(samples: &[f32]) -> Bytes {
    Bytes(samples.iter().flat_map(|sample| sample.to_le_bytes()).collect())
}

fn locked<T>(what: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    what.lock().unwrap_or_else(|error| error.into_inner())
}
