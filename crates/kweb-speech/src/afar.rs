//! For a page process, which has no way to the service: Kite's process speaks for it.

use std::collections::HashMap;
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use kweb_bridge::{AnyHeard, Known, Order, Question, Word};

use crate::{Said, Speaker, Tell, Utterance, Voice};

static VOICES: Question<(), Vec<Voice>> = Question::with_slow("the voices", |()| {
    let (tell, told) = channel::<()>();
    let known = crate::voices(move || {
        let _ = tell.send(());
    });
    let known = known.or_else(|| {
        let _ = told.recv_timeout(Duration::from_secs(30));
        crate::voices(|| {})
    });
    known.map(|voices| voices.to_vec()).unwrap_or_default()
});
static SPEAK: Word<(u64, u64, Utterance)> = Word::with("speak", |(speaker, number, utterance)| {
    if let Some(speaker) = speaker_of(asker(), speaker) {
        speaker.speak(number, utterance);
    }
});
static CANCEL: Word<u64> = Word::with("speak no more", |speaker| {
    if let Some(speaker) = theirs().get(&(asker(), speaker)) {
        speaker.cancel();
    }
});
static OVER: Word<u64> = Word::with("one who spoke is gone", |speaker| drop(theirs().remove(&(asker(), speaker))));
static SAID: Order<(u64, u64, Said)> = Order::new("spoken", |(speaker, number, said)| {
    let tell = tells().get(&speaker).cloned();
    if let Some(tell) = tell {
        tell(number, said);
    }
});

pub fn known(known: &mut Known) {
    known.orders.push(&SAID);
    known.heard.extend([&VOICES as &dyn AnyHeard, &SPEAK, &CANCEL, &OVER]);
}

// ---- on the page's side ----

pub(crate) fn voices() -> Vec<Voice> {
    VOICES.ask(()).unwrap_or_default()
}

fn tells() -> MutexGuard<'static, HashMap<u64, Tell>> {
    static TELLS: std::sync::LazyLock<Mutex<HashMap<u64, Tell>>> = std::sync::LazyLock::new(Default::default);
    TELLS.lock().unwrap_or_else(|e| e.into_inner())
}

/// One who speaks, in Kite's process.
pub(crate) struct Afar(u64);

impl Afar {
    pub(crate) fn new(tell: Tell) -> Self {
        let id = kweb_bridge::next_id();
        tells().insert(id, tell);
        Self(id)
    }

    pub(crate) fn speak(&self, number: u64, utterance: Utterance) {
        SPEAK.tell((self.0, number, utterance));
    }

    pub(crate) fn cancel(&self) {
        CANCEL.tell(self.0);
    }
}

impl Drop for Afar {
    fn drop(&mut self) {
        let tell = tells().remove(&self.0);
        drop(tell);
        OVER.tell(self.0);
    }
}

// ---- on Kite's ----

fn asker() -> u64 {
    kweb_bridge::caller().map_or(0, |(process, _)| process)
}

/// Those who speak in page processes, by the process and their number there.
type Theirs = HashMap<(u64, u64), Speaker>;

fn theirs() -> MutexGuard<'static, Theirs> {
    static THEIRS: std::sync::LazyLock<Mutex<Theirs>> = std::sync::LazyLock::new(|| {
        kweb_bridge::on_gone(|process| theirs().retain(|(whose, _), _| *whose != process));
        Mutex::default()
    });
    THEIRS.lock().unwrap_or_else(|e| e.into_inner())
}

fn speaker_of(process: u64, id: u64) -> Option<Speaker> {
    const MOST: usize = 256;
    let mut theirs = theirs();
    if theirs.len() >= MOST && !theirs.contains_key(&(process, id)) {
        return None;
    }
    let new = || Speaker::here(Arc::new(move |number, said| SAID.give_to(process, (id, number, said))));
    Some(theirs.entry((process, id)).or_insert_with(new).clone())
}
