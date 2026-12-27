//! What a page's process has of it: whoever listens there, and what they are told.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

use crate::{locked, to_bytes, Available, Begin, Failure, Install, Installed, Told};

type Hears = Arc<dyn Fn(Told) + Send + Sync>;
type Waits = Box<dyn FnOnce(Installed) + Send>;

static LISTENING: LazyLock<Mutex<HashMap<u64, Hears>>> = LazyLock::new(Default::default);
static WAITING: LazyLock<Mutex<HashMap<u64, Waits>>> = LazyLock::new(Default::default);

/// For which of these languages (as BCP 47 has them) there is what.
pub fn available(languages: Vec<String>) -> Vec<Available> {
    let count = languages.len();
    // (What Kite wouldn't take is none.)
    let all = if crate::are_some(&languages) { crate::AVAILABLE.ask(languages).unwrap_or_default() } else { vec![] };
    if all.len() == count {
        all
    } else {
        vec![Available::No; count]
    }
}

/// Models that are wanted, for as long as this is there.
pub struct Asking(u64);

/// Wants models to be there for `languages`; the user is asked if one has to be downloaded.
/// `then` is called on another thread, or on this one before this has returned; not after the
/// [`Asking`] is gone.
pub fn install(view: u64, languages: Vec<String>, then: impl FnOnce(Installed) + Send + 'static) -> Asking {
    let id = kweb_bridge::next_id();
    if !crate::are_some(&languages) {
        then(Installed::Impossible);
        return Asking(id);
    }
    locked(&WAITING).insert(id, Box::new(then));
    crate::INSTALL.tell(Install { view, id, languages });
    Asking(id)
}

impl Drop for Asking {
    fn drop(&mut self) {
        if locked(&WAITING).remove(&self.0).is_some() {
            crate::WITHDRAWN.tell(self.0);
        }
    }
}

pub(crate) fn installed(id: u64, how: Installed) {
    let waits = locked(&WAITING).remove(&id);
    if let Some(then) = waits {
        then(how);
    }
}

/// Somebody is listened to, for as long as this is there.
pub struct Listening(u64);

/// Begins to listen. `hears` is called on another thread, or on this one before this has
/// returned; not after the [`Listening`] is gone (but for one that is on its way).
pub fn listen(view: u64, language: String, hears: impl Fn(Told) + Send + Sync + 'static) -> Listening {
    let id = kweb_bridge::next_id();
    locked(&LISTENING).insert(id, Arc::new(hears));
    if crate::BEGIN.is_heard() {
        crate::BEGIN.tell(Begin { view, id, language });
    } else {
        told(id, Told::Failed(Failure::NotAllowed));
    }
    Listening(id)
}

impl Listening {
    /// Gives it samples ([`crate::RATE`] a second, one channel). From any thread.
    pub fn hear(&self, samples: &[f32]) {
        for part in samples.chunks(crate::MOST_AT_ONCE) {
            crate::SOUND.tell((self.0, to_bytes(part)));
        }
    }

    /// No more is to come: what is still being recognised is told, and then [`Told::Done`].
    pub fn stop(&self) {
        crate::STOP.tell(self.0);
    }
}

impl Drop for Listening {
    fn drop(&mut self) {
        if locked(&LISTENING).remove(&self.0).is_some() {
            crate::FORGET.tell(self.0);
        }
    }
}

pub(crate) fn told(id: u64, told: Told) {
    let hears = locked(&LISTENING).get(&id).cloned();
    if let Some(hears) = hears {
        hears(told);
    }
}

// ---- for `forge.rs`: numbers that this process has made up ----

#[cfg(debug_assertions)]
pub(crate) fn expects(id: u64, hears: Arc<dyn Fn(Told) + Send + Sync>) {
    locked(&LISTENING).insert(id, hears);
}

#[cfg(debug_assertions)]
pub(crate) fn expects_nothing(id: u64) {
    locked(&LISTENING).remove(&id);
}

#[cfg(debug_assertions)]
pub(crate) fn waits(id: u64, then: impl FnOnce(Installed) + Send + 'static) {
    locked(&WAITING).insert(id, Box::new(then));
}
