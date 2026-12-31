//! The documents of a page's frames that another thread, or another process, lays out: the one
//! that prints asks for each by a number, and whoever writes the PDF waits for them.

use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Mutex, MutexGuard};
use std::time::Instant;

use kweb_bridge::{role, Known, Question, Role};
use serde::{Deserialize, Serialize};

use crate::{carried, Picture};

/// By which a frame's document is asked for and given.
pub type FrameNumber = u64;

/// How a frame is to be laid out.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
pub struct FrameWanted {
    /// In CSS pixels.
    pub width: f32,
    pub height: f32,
    pub backgrounds: bool,
}

struct Frame {
    number: FrameNumber,
    wanted: FrameWanted,
    done: Option<Sender<Picture>>,
    waited: Option<Receiver<Picture>>,
}

static FRAMES: Mutex<Vec<Frame>> = Mutex::new(Vec::new());
/// How many are kept: those of frames that never answered go as newer ones come.
const MOST: usize = 256;

fn frames() -> MutexGuard<'static, Vec<Frame>> {
    FRAMES.lock().unwrap_or_else(|e| e.into_inner())
}

static WANT: Question<FrameWanted, FrameNumber> = Question::with("print a frame", want_frame);
static WANTED: Question<FrameNumber, Option<FrameWanted>> = Question::with("frame to print", wanted_frame);
static GIVE: Question<(FrameNumber, carried::Picture), ()> = Question::with_slow("printed frame", |(number, picture)| {
    if let Some(picture) = picture.unpacked() {
        give_frame(number, picture);
    }
});

pub(crate) fn known(known: &mut Known) {
    known.heard.push(&WANT);
    known.heard.push(&WANTED);
    known.heard.push(&GIVE);
}

/// A frame is wanted: its number, for the one who has the document.
pub fn want_frame(wanted: FrameWanted) -> FrameNumber {
    if role() == Role::Page {
        return WANT.ask(wanted).unwrap_or(0);
    }
    let number = kweb_bridge::secret_number();
    let (done, waited) = channel();
    let mut frames = frames();
    if frames.len() >= MOST {
        frames.remove(0);
    }
    frames.push(Frame { number, wanted, done: Some(done), waited: Some(waited) });
    number
}

/// How the frame of this number is wanted, if it still is.
pub fn wanted_frame(number: FrameNumber) -> Option<FrameWanted> {
    if role() == Role::Page {
        return WANTED.ask(number).flatten();
    }
    frames().iter().find(|frame| frame.number == number && frame.done.is_some()).map(|frame| frame.wanted)
}

/// Its document laid out; `None` if that could not be.
pub fn give_frame(number: FrameNumber, picture: impl Into<Option<Picture>>) {
    let picture = picture.into();
    if role() == Role::Page {
        if let Some(picture) = picture {
            GIVE.ask((number, carried::Picture::of(picture)));
        }
        return;
    }
    let done = frames().iter_mut().find(|frame| frame.number == number).and_then(|frame| frame.done.take());
    if let (Some(done), Some(picture)) = (done, picture) {
        let _ = done.send(picture);
    }
}

/// Where the PDF is written: the frame, if it comes in time.
pub(crate) fn wait_for(number: FrameNumber, until: Instant) -> Option<Picture> {
    let waited = frames().iter_mut().find(|frame| frame.number == number).and_then(|frame| frame.waited.take())?;
    let picture = waited.recv_timeout(until.saturating_duration_since(Instant::now())).ok();
    frames().retain(|frame| frame.number != number);
    picture
}
