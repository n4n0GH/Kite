//! A thread that works a codec.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::Arc;

/// How many workers there are in this process.
static THERE_ARE: AtomicUsize = AtomicUsize::new(0);
/// So many there are at most. A page can ask for any number, and the threads of a user are
/// numbered: Kite itself would find none left.
const MOST: usize = 1024;
/// With more than so many, a codec makes no threads of its own besides.
const MANY: usize = 32;

/// How many threads a codec may use that could do with `wanted`.
pub(crate) fn threads(wanted: usize) -> usize {
    if THERE_ARE.load(Ordering::Relaxed) > MANY {
        1
    } else {
        wanted
    }
}

/// One of those there are.
struct Counted;

impl Counted {
    fn new() -> std::io::Result<Self> {
        let counted = Self;
        if THERE_ARE.fetch_add(1, Ordering::Relaxed) >= MOST {
            return Err(std::io::Error::other("there are too many already"));
        }
        Ok(counted)
    }
}

impl Drop for Counted {
    fn drop(&mut self) {
        THERE_ARE.fetch_sub(1, Ordering::Relaxed);
    }
}

type Job<C> = Box<dyn FnOnce(&mut C) + Send>;

/// A thread with something of its own, which does what it is given one after the other. It
/// ends when this is dropped, after what it is doing; what waits is not done.
pub struct Worker<C: 'static> {
    jobs: Sender<Job<C>>,
    stop: Stop,
}

/// Whether a worker's work is not wanted any more.
#[derive(Clone, Default)]
pub struct Stop(Arc<AtomicBool>);

impl Stop {
    pub fn is_set(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

impl<C: 'static> Worker<C> {
    /// `make` is done on the thread, and before anything else.
    pub fn new(name: &str, make: impl FnOnce() -> C + Send + 'static) -> std::io::Result<Self> {
        let (jobs, given) = channel::<Job<C>>();
        let stop = Stop::default();
        let stopped = stop.clone();
        let counted = Counted::new()?;
        std::thread::Builder::new().name(name.to_owned()).spawn(move || {
            let mut own = make();
            for job in given {
                if stopped.is_set() {
                    break;
                }
                job(&mut own);
            }
            drop(own);
            drop(counted);
        })?;
        Ok(Self { jobs, stop })
    }

    /// False if the thread has ended, which it only does early by a fault.
    pub fn give(&self, job: impl FnOnce(&mut C) + Send + 'static) -> bool {
        self.jobs.send(Box::new(job)).is_ok()
    }

    pub fn stop(&self) -> Stop {
        self.stop.clone()
    }
}

impl<C: 'static> Drop for Worker<C> {
    fn drop(&mut self) {
        self.stop.0.store(true, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_are_not_more_than_so_many() {
        assert_eq!(threads(8), 8);
        let mut workers = Vec::new();
        while let Ok(worker) = Worker::new("test", || ()) {
            workers.push(worker);
            assert!(workers.len() <= MOST);
        }
        // (Other tests have some meanwhile.)
        assert!(workers.len() > MOST - 100, "{}", workers.len());
        assert_eq!(threads(8), 1);
        drop(workers);
        for _ in 0..200 {
            if threads(8) == 8 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(Worker::new("test", || ()).is_ok());
    }
}
