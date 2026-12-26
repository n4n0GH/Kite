//! A page's hand in what goes and what comes (`RTCRtpScriptTransform`): each packed picture and
//! each piece of sound passes through a worker of the page's on its way, which may change it.
//! That is how calls are encrypted from one end to the other: a server between the two passes on
//! what it can't read.

use crate::codecs::Codec;
use crate::packets::Look;
use crate::Kind;
use gstreamer::ClockTime;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Instant;

fn lock<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(|e| e.into_inner())
}

/// A picture, or a piece of sound, packed.
pub struct Frame {
    pub codec: Codec,
    pub data: Vec<u8>,
    pub look: Look,
    /// In its stream's clock.
    pub time: u32,
    pub ssrc: u32,
    pub sources: Vec<u32>,
    pub rid: String,
    /// The first of several layers, or the only one.
    pub first_layer: bool,
    /// (Pictures that go.) Its number, and those it leans on.
    pub number: Option<u64>,
    pub leans_on: Vec<u64>,
    pub spatial: Option<u8>,
    pub temporal: Option<u8>,
    /// (Sound.) How far below the loudest there is, in decibels.
    pub level: Option<u8>,
    /// (What has come.)
    pub sequence: Option<u16>,
    pub received: Option<Instant>,
    pub way: Way,
}

/// Where a frame goes once the page has done with it.
pub struct Way {
    pub exit: Weak<dyn Exit>,
    /// The number its packets say.
    pub picture: u16,
    /// When it is to be shown or heard.
    pub at: Option<ClockTime>,
    /// How many frames a transform had when it got this one, and which transform that is.
    turn: u64,
    by: usize,
}

impl Way {
    pub fn to(exit: Weak<dyn Exit>, picture: u16, at: Option<ClockTime>) -> Self {
        Self { exit, picture, at, turn: 0, by: 0 }
    }
}

pub trait Exit: Send + Sync {
    fn go(&self, frame: Frame);
}

/// Why no whole picture is made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// This isn't about pictures that go (or that come).
    NotItsKind,
    /// Nothing is sent.
    Nothing,
    NoSuchLayer,
}

/// What a transform is set on.
pub trait Place: Send + Sync {
    fn kind(&self) -> Kind;
    fn sends(&self) -> bool;
    /// Of the first layer, if none is named.
    fn make_whole(&self, rid: Option<&str>) -> Result<(), Refusal>;
    fn ask_whole(&self);
}

/// As many wait at most for a page that doesn't take them.
const PATIENCE: usize = 600;

#[derive(Default)]
struct Inner {
    place: Option<Arc<dyn Place>>,
    wake: Option<Arc<dyn Fn() + Send + Sync>>,
    waits: VecDeque<Frame>,
    /// The whole pictures that have come here to be sent: of which layer, whether that is the
    /// first, and their time.
    made: Vec<(String, bool, u32)>,
    turn: u64,
    last: u64,
    claimed: bool,
    over: bool,
}

/// What lies between a sender or a receiver, and the page's worker.
#[derive(Default)]
pub struct Transform(Mutex<Inner>);

impl Transform {
    /// Set on a sender or a receiver, which it can be but once. False: it has been.
    pub fn claim(&self, place: Arc<dyn Place>) -> bool {
        let mut inner = lock(&self.0);
        if std::mem::replace(&mut inner.claimed, true) {
            return false;
        }
        inner.place = Some(place);
        true
    }

    pub fn is_claimed(&self) -> bool {
        lock(&self.0).claimed
    }

    /// The worker is ready. `wake` has it come and take what there is; also when it is over.
    pub fn begin(&self, wake: Arc<dyn Fn() + Send + Sync>) {
        let mut inner = lock(&self.0);
        let now = inner.over || !inner.waits.is_empty();
        if !inner.over {
            inner.wake = Some(wake.clone());
        }
        drop(inner);
        if now {
            wake();
        }
    }

    pub fn take(&self) -> Option<Frame> {
        lock(&self.0).waits.pop_front()
    }

    /// The whole pictures that have come since this was asked last. (The page may wait for one
    /// before it takes the next picture.)
    pub fn take_made(&self) -> Vec<(String, bool, u32)> {
        std::mem::take(&mut lock(&self.0).made)
    }

    /// Whether a frame came through this one.
    pub fn gave(self: &Arc<Self>, frame: &Frame) -> bool {
        frame.way.by == Arc::as_ptr(self) as usize
    }

    /// The page gives one back. Those that are out of order, or come too late, are left out.
    pub fn put(&self, frame: Frame) {
        let mut inner = lock(&self.0);
        if inner.over || frame.way.turn <= inner.last {
            return;
        }
        inner.last = frame.way.turn;
        drop(inner);
        if let Some(exit) = frame.way.exit.upgrade() {
            exit.go(frame);
        }
    }

    fn give(self: &Arc<Self>, mut frame: Frame) {
        let mut inner = lock(&self.0);
        if inner.over || inner.waits.len() >= PATIENCE {
            return;
        }
        inner.turn += 1;
        (frame.way.turn, frame.way.by) = (inner.turn, Arc::as_ptr(self) as usize);
        let made = frame.look.whole && inner.place.as_ref().is_some_and(|p| p.sends());
        if made {
            inner.made.push((frame.rid.clone(), frame.first_layer, frame.time));
        }
        inner.waits.push_back(frame);
        // (One that has been woken takes all there are.)
        let wake = if made || inner.waits.len() == 1 { inner.wake.clone() } else { None };
        drop(inner);
        if let Some(wake) = wake {
            wake();
        }
    }

    pub fn is_over(&self) -> bool {
        lock(&self.0).over
    }

    /// It is taken off, or its worker is gone: what still comes to it is lost.
    pub fn release(&self) {
        if let Some(wake) = self.end() {
            wake();
        }
    }

    /// The same, where the worker is gone and there is nobody to tell.
    pub fn abandon(&self) {
        drop(self.end());
    }

    fn end(&self) -> Option<Arc<dyn Fn() + Send + Sync>> {
        let mut inner = lock(&self.0);
        inner.over = true;
        inner.place = None;
        inner.waits.clear();
        inner.made.clear();
        inner.wake.take()
    }

    pub fn make_whole(&self, rid: Option<&str>) -> Result<(), Refusal> {
        let place = lock(&self.0).place.clone().filter(|p| p.sends() && p.kind() == Kind::Video);
        place.ok_or(Refusal::NotItsKind)?.make_whole(rid)
    }

    pub fn ask_whole(&self) -> Result<(), Refusal> {
        let place = lock(&self.0).place.clone().filter(|p| !p.sends() && p.kind() == Kind::Video);
        place.ok_or(Refusal::NotItsKind)?.ask_whole();
        Ok(())
    }
}

/// Where the frames of a sender or a receiver pass: straight on, or through a transform.
#[derive(Default)]
pub struct Gate(Mutex<Option<Arc<Transform>>>);

impl Gate {
    pub fn set(&self, transform: Option<Arc<Transform>>) {
        let old = std::mem::replace(&mut *lock(&self.0), transform);
        if let Some(old) = old {
            old.release();
        }
    }

    pub fn pass(&self, frame: Frame) {
        let transform = lock(&self.0).clone();
        match transform {
            Some(transform) => transform.give(frame),
            None => {
                if let Some(exit) = frame.way.exit.upgrade() {
                    exit.go(frame);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    #[derive(Default)]
    struct End(Mutex<Vec<Vec<u8>>>);
    impl Exit for End {
        fn go(&self, frame: Frame) {
            lock(&self.0).push(frame.data);
        }
    }

    fn frame(end: &Arc<End>, byte: u8) -> Frame {
        let exit: Weak<dyn Exit> = Arc::downgrade(&(end.clone() as Arc<dyn Exit>));
        Frame {
            codec: crate::codecs::ALL[5],
            data: vec![byte],
            look: Look::default(),
            time: 0,
            ssrc: 1,
            sources: Vec::new(),
            rid: String::new(),
            first_layer: true,
            number: None,
            leans_on: Vec::new(),
            spatial: None,
            temporal: None,
            level: None,
            sequence: None,
            received: None,
            way: Way::to(exit, 0, None),
        }
    }

    #[test]
    fn through_a_page() {
        let end = Arc::new(End::default());
        let gate = Gate::default();
        gate.pass(frame(&end, 1));
        let transform = Arc::new(Transform::default());
        gate.set(Some(transform.clone()));
        // It waits until the worker is there.
        (2..5).for_each(|n| gate.pass(frame(&end, n)));
        let woken = Arc::new(AtomicU32::new(0));
        let count = woken.clone();
        transform.begin(Arc::new(move || {
            count.fetch_add(1, Ordering::Relaxed);
        }));
        assert_eq!(woken.load(Ordering::Relaxed), 1);
        let mut taken: Vec<Frame> = std::iter::from_fn(|| transform.take()).collect();
        taken.iter_mut().for_each(|f| f.data[0] += 100);
        // The second is given back before the first: the first is left out.
        let first = taken.remove(0);
        transform.put(taken.remove(0));
        transform.put(first);
        transform.put(taken.remove(0));
        gate.pass(frame(&end, 5));
        assert_eq!(woken.load(Ordering::Relaxed), 2);
        let late = transform.take().unwrap();
        gate.set(None);
        assert!(transform.is_over() && woken.load(Ordering::Relaxed) == 3);
        transform.put(late);
        gate.pass(frame(&end, 6));
        assert_eq!(*lock(&end.0), [[1], [103], [104], [6]]);
    }
}
