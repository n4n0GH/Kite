//! The recognition process, and what it and Kite say to each other. It has one model, listens
//! to one after the other, and never sees whose words they are: only a number.

use std::fs::File;
use std::os::fd::OwnedFd;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};

use kweb_bridge::talk::Talk;
use kweb_bridge::{Bytes, Handed};
use serde::{Deserialize, Serialize};

use crate::Said;

/// From Kite.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) enum ToProcess {
    /// The model, open: first of all.
    Load(Handed),
    /// Somebody speaks, in this language (as the model calls it).
    Begin(u64, String),
    Sound(u64, Bytes),
    /// No more is to come.
    Stop(u64),
    /// Nobody waits for any more of it.
    Forget(u64),
}

/// To Kite.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) enum ToKite {
    /// Whether the model is one.
    Loaded(bool),
    Listening(u64),
    /// It can't listen to that.
    Failed(u64),
    Said(u64, Said),
    Done(u64),
    /// (Level, target and what.)
    Log(usize, String, String),
}

/// How much sound waits for the engine at most, in samples: if it falls behind by more, the
/// newest is left out.
const MOST_WAITING: usize = 30 * crate::RATE as usize;

/// Is one: `door` is its end of the wire to Kite. `threads`: with how many it works. (Called in
/// the sandbox; `fence` says what has become of that, once it can be said.)
pub fn run(door: OwnedFd, threads: usize, fence: impl FnOnce(), end: fn(i32) -> !) -> ! {
    let (tell, orders) = std::sync::mpsc::channel::<Order>();
    let queue = Arc::new(Queue::default());
    let told = queue.clone();
    let talk = Talk::<ToKite>::over(door, "kite", move |said: ToProcess| told.put(said, &tell), move || end(0));
    let Ok(talk) = talk else { end(2) };
    log_to(talk.clone());
    fence();
    work(&talk, threads, &orders, &queue);
    // (The model was none, or the wire has ended.)
    talk.flush();
    end(0)
}

enum Order {
    Load(File),
    Begin(u64, String),
    Sound(u64, Vec<f32>),
    Stop(u64),
}

#[derive(Default)]
struct Queue {
    /// Samples that wait.
    waiting: AtomicUsize,
    /// Who is not to be listened to any more: said here so that it is known at once, whatever
    /// waits still.
    forgotten: Mutex<Vec<u64>>,
}

impl Queue {
    fn put(&self, said: ToProcess, tell: &Sender<Order>) {
        let order = match said {
            ToProcess::Load(model) => Order::Load(File::from(model.0)),
            ToProcess::Begin(id, language) => Order::Begin(id, language),
            ToProcess::Sound(id, sound) => {
                let samples: Vec<f32> =
                    sound.0.chunks_exact(4).map(|four| f32::from_le_bytes([four[0], four[1], four[2], four[3]])).map(one_that_can_be).collect();
                if self.waiting.load(Ordering::Relaxed) + samples.len() > MOST_WAITING {
                    log::warn!("speech: {} samples are left out, as many wait", samples.len());
                    return;
                }
                self.waiting.fetch_add(samples.len(), Ordering::Relaxed);
                Order::Sound(id, samples)
            }
            ToProcess::Stop(id) => Order::Stop(id),
            ToProcess::Forget(id) => {
                crate::locked(&self.forgotten).push(id);
                Order::Stop(id)
            }
        };
        let _ = tell.send(order);
    }

    fn is_forgotten(&self, id: u64) -> bool {
        crate::locked(&self.forgotten).contains(&id)
    }
}

/// (What a page gives may be any number.)
fn one_that_can_be(sample: f32) -> f32 {
    if sample.is_finite() {
        sample.clamp(-1.0, 1.0)
    } else {
        0.0
    }
}

#[cfg(not(engine))]
fn work(talk: &Talk<ToKite>, _threads: usize, _orders: &Receiver<Order>, _queue: &Queue) {
    talk.say(&ToKite::Loaded(false));
}

#[cfg(engine)]
fn work(talk: &Talk<ToKite>, threads: usize, orders: &Receiver<Order>, queue: &Queue) {
    use crate::engine::{prepare, Engine};
    if crate::supported().is_err() {
        return talk.say(&ToKite::Loaded(false));
    }
    let Ok(Order::Load(model)) = orders.recv() else { return talk.say(&ToKite::Loaded(false)) };
    let begun = std::time::Instant::now();
    prepare(threads);
    let Some(engine) = Engine::load(&model) else {
        return talk.say(&ToKite::Loaded(false));
    };
    drop(model);
    log::debug!("speech: the model is there after {:?}, with {threads} threads", begun.elapsed());
    talk.say(&ToKite::Loaded(true));
    let mut pace = crate::engine::Pace::new(threads);
    while let Ok(order) = orders.recv() {
        match order {
            Order::Begin(id, _) if queue.is_forgotten(id) => {}
            Order::Begin(id, language) => match engine.listen(&language) {
                Some(listening) => listen(talk, orders, queue, id, listening, &mut pace),
                None => talk.say(&ToKite::Failed(id)),
            },
            // (Of one it can't listen to, or no longer has to.)
            Order::Sound(_, samples) => drop(queue.waiting.fetch_sub(samples.len(), Ordering::Relaxed)),
            Order::Stop(id) => crate::locked(&queue.forgotten).retain(|other| *other != id),
            Order::Load(_) => {}
        }
    }
}

/// To one, until it is over. (Kite begins with the next only when this one has stopped, and
/// all it says comes in order.)
#[cfg(engine)]
fn listen(talk: &Talk<ToKite>, orders: &Receiver<Order>, queue: &Queue, id: u64, mut listening: crate::engine::Listening, pace: &mut crate::engine::Pace) {
    /// Less than this is not worth a look (10 ms).
    const LEAST: usize = crate::RATE as usize / 100;
    let begun = std::time::Instant::now();
    let (mut waits, mut heard, mut worked): (Vec<f32>, u64, std::time::Duration) = Default::default();
    let say = |said: Option<crate::engine::Said>, heard: u64| {
        if let Some(said) = said {
            talk.say(&ToKite::Said(id, Said { words: said.words, over: said.over, confidence: said.confidence.clamp(0.0, 1.0), heard }));
        }
    };
    talk.say(&ToKite::Listening(id));
    loop {
        match orders.recv() {
            Ok(Order::Sound(of, samples)) => {
                queue.waiting.fetch_sub(samples.len(), Ordering::Relaxed);
                if of == id {
                    waits.extend(samples);
                }
            }
            Ok(Order::Stop(of)) if of == id => break,
            Ok(_) => {}
            Err(_) => return,
        }
        let mut done = 0;
        while waits.len() - done >= LEAST && !queue.is_forgotten(id) {
            let part = &waits[done..waits.len().min(done + listening.chunk())];
            let now = std::time::Instant::now();
            let said = listening.hear(part);
            let work = now.elapsed();
            worked += work;
            if let Some(threads) = pace.went(part.len() as f64 / f64::from(crate::RATE), work.as_secs_f64()) {
                log::debug!("speech: goes on with {threads} threads");
                crate::engine::work_with(threads);
            }
            done += part.len();
            heard += part.len() as u64;
            say(said, heard);
        }
        waits.drain(..done);
    }
    if queue.is_forgotten(id) {
        crate::locked(&queue.forgotten).retain(|other| *other != id);
    } else {
        say(listening.finish(), heard);
        talk.say(&ToKite::Done(id));
    }
    log::debug!("speech: {:.1} s of it in {:?}, with {worked:?} of work", heard as f64 / f64::from(crate::RATE), begun.elapsed());
}

fn log_to(talk: Talk<ToKite>) {
    struct ToThem(Talk<ToKite>);
    impl log::Log for ToThem {
        fn enabled(&self, _: &log::Metadata) -> bool {
            true
        }
        fn log(&self, record: &log::Record) {
            // (What the wire itself has to say would go over the wire again.)
            if record.target().starts_with("kweb_dictation") {
                self.0.say(&ToKite::Log(record.level() as usize, record.target().to_owned(), record.args().to_string()));
            }
        }
        fn flush(&self) {}
    }
    if log::set_boxed_logger(Box::new(ToThem(talk))).is_ok() {
        log::set_max_level(log::LevelFilter::Debug);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn samples_are_numbers() {
        assert_eq!([0.5, 7.0, f32::NAN, f32::NEG_INFINITY].map(one_that_can_be), [0.5, 1.0, 0.0, 0.0]);
    }

    #[test]
    fn what_waits_has_an_end() {
        let queue = Queue::default();
        let (tell, orders) = std::sync::mpsc::channel();
        let ten_seconds = || ToProcess::Sound(1, crate::to_bytes(&vec![0.0; 10 * crate::RATE as usize]));
        for _ in 0..5 {
            queue.put(ten_seconds(), &tell);
        }
        assert_eq!(orders.try_iter().count(), 3);
        queue.put(ToProcess::Forget(1), &tell);
        assert!(queue.is_forgotten(1));
    }
}
