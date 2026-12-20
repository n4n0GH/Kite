//! Threads that find out what becomes of a request when that takes time
//! ([`crate::Decision::Later`]): an extension is asked, which answers from a process of
//! its own after some milliseconds, or not at all. The engine's thread paints and handles
//! input meanwhile, and the page's other requests go on.
//!
//! As many are asked about at once as a page usually loads at once; more wait in turn. The
//! threads are made as they are needed and end when there was nothing to do for a while.

use std::collections::VecDeque;
use std::sync::{Condvar, Mutex};
use std::time::Duration;

type Work = Box<dyn FnOnce() + Send>;

const THREADS: usize = 12;
const IDLE: Duration = Duration::from_secs(20);

struct State {
    waiting: VecDeque<Work>,
    threads: usize,
    idle: usize,
}

static STATE: Mutex<State> = Mutex::new(State { waiting: VecDeque::new(), threads: 0, idle: 0 });
static MORE: Condvar = Condvar::new();

/// Has `work` done on one of the threads.
pub(crate) fn later(work: Work) {
    let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
    state.waiting.push_back(work);
    if state.idle < state.waiting.len() && state.threads < THREADS {
        state.threads += 1;
        let started = std::thread::Builder::new().name("kweb-ask".into()).spawn(run);
        if started.is_err() {
            state.threads -= 1;
            // (None at all to do it: here, then.)
            if state.threads == 0 {
                let work = state.waiting.pop_back();
                drop(state);
                if let Some(work) = work {
                    work();
                }
                return;
            }
        }
    }
    drop(state);
    MORE.notify_one();
}

fn run() {
    let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        if let Some(work) = state.waiting.pop_front() {
            drop(state);
            // (A fault in one answer is not to take the thread's place in the count along.)
            if std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).is_err() {
                log::error!("kweb: finding out about a request failed");
            }
            state = STATE.lock().unwrap_or_else(|e| e.into_inner());
            continue;
        }
        state.idle += 1;
        let (woken, waited) = MORE.wait_timeout(state, IDLE).unwrap_or_else(|e| e.into_inner());
        state = woken;
        state.idle -= 1;
        if waited.timed_out() && state.waiting.is_empty() {
            state.threads -= 1;
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Instant;

    #[test]
    fn slow_answers_wait_side_by_side_and_a_fault_stops_none() {
        let (tx, rx) = mpsc::channel();
        later(Box::new(|| panic!("a fault")));
        let started = Instant::now();
        for n in 0..THREADS * 2 {
            let tx = tx.clone();
            later(Box::new(move || {
                std::thread::sleep(Duration::from_millis(100));
                tx.send(n).unwrap();
            }));
        }
        let mut done: Vec<usize> = (0..THREADS * 2).map(|_| rx.recv_timeout(Duration::from_secs(10)).unwrap()).collect();
        let took = started.elapsed();
        done.sort();
        assert_eq!(done, (0..THREADS * 2).collect::<Vec<_>>());
        assert!(took < Duration::from_millis(100 * THREADS as u64), "one after the other: {took:?}");
    }
}
