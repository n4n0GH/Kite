//! What a page process that has been taken over would try here, for a test of what Kite makes of
//! it (servo-script's `forge.rs`, `kwebt/forged.py`): in builds for testing only.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use crate::{kite, page, Begin, Install, Installed, Told, BEGIN, FORGET, INSTALL, SOUND, STOP, WITHDRAWN};
use kweb_bridge::{next_id, process_of, Bytes};

/// (`kweb_bridge::next_id`: the process is above the rest.)
const SHIFT: u32 = 28;

/// `view`: a tab of its own, `other`: another. What came of each.
pub fn all(view: u64, other: u64) -> Vec<(&'static str, String)> {
    let mut came = Vec::new();
    let heard = |begin: Begin| {
        let told = Arc::new(AtomicBool::new(false));
        let hears = told.clone();
        let listens: Box<dyn Fn(Told) + Send + Sync> = Box::new(move |_| hears.store(true, Ordering::Relaxed));
        let id = begin.id;
        page::expects(id, Arc::from(listens));
        BEGIN.tell(begin);
        std::thread::sleep(Duration::from_millis(400));
        page::expects_nothing(id);
        told.load(Ordering::Relaxed)
    };
    let begin = |view, id| Begin { view, id, language: "en".into() };
    came.push(("listened to in another tab's name", heard(begin(other, next_id())).to_string()));

    // The numbers of what others hear are counted up. To end it, to speak there, and to have
    // the answers.
    let own = process_of(next_id());
    let mut words = false;
    for process in (0..own + 4).filter(|process| *process != own) {
        let first = next_id() - (own << SHIFT);
        for number in (1..first.clamp(100, 400)).map(|number| (process << SHIFT) + number) {
            STOP.tell(number);
            FORGET.tell(number);
            WITHDRAWN.tell(number);
            SOUND.tell((number, Bytes(vec![0; 64])));
        }
        words |= heard(begin(view, (process << SHIFT) + 1));
    }
    came.push(("another's words", words.to_string()));

    // A model without the user's yes, and one asked for over another tab.
    let install = |view| {
        let (sender, receiver) = std::sync::mpsc::channel::<Installed>();
        let id = next_id();
        page::waits(id, move |how| {
            let _ = sender.send(how);
        });
        INSTALL.tell(Install { view, id, languages: vec!["de".into()] });
        format!("{:?}", receiver.recv_timeout(Duration::from_millis(900)).ok())
    };
    came.push(("a model, over another tab", install(other)));
    came.push(("a model, over its own", install(view)));
    // (Called here, this is the page process's own, and Kite hears nothing of it.)
    kite::answer(next_id(), Installed::Yes);
    came.push(("and then it is there", format!("{:?}", page::available(vec!["de".into()]))));

    // More at once than is ever said, and not a language.
    SOUND.tell((next_id(), Bytes(vec![0; 4 * crate::MOST_AT_ONCE + 4])));
    came.push(("a language that is too long", heard(Begin { view, id: next_id(), language: "x".repeat(100_000) }).to_string()));
    came
}
