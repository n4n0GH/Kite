//! Calls and data between browsers (WebRTC) for kweb's pages.
//!
//! * `sdp`, `codecs`, `jsep`: what the two sides say to each other, and what they agree on.
//! * `transport`: the connection that comes of it, on a thread of its own.
//! * `net`: its sockets, which are Kite's process's.
//! * `media`: the sound and the pictures, packed and unpacked by GStreamer; `packets`: cut into
//!   packets, and put together again; `transform`: a page's hand in them on their way.

pub mod codecs;
pub mod jsep;
mod mdns;
pub mod media;
mod net;
pub mod packets;
pub use net::known;
pub mod peer;
pub mod sdp;
mod stun;
pub mod transform;
pub mod transport;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Audio,
    Video,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Audio => "audio",
            Self::Video => "video",
        }
    }
}

type Job = Box<dyn FnOnce() + Send>;

/// Does what takes a while and is waited for by nobody, on no more than some threads: a page can
/// ask for any number of names.
pub(crate) struct Few(std::sync::Mutex<(std::collections::VecDeque<Job>, usize)>);

impl Few {
    const MOST: usize = 16;

    pub(crate) const fn new() -> Self {
        Self(std::sync::Mutex::new((std::collections::VecDeque::new(), 0)))
    }

    fn jobs(&self) -> std::sync::MutexGuard<'_, (std::collections::VecDeque<Job>, usize)> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn run(&'static self, name: &str, job: Job) {
        let mut jobs = self.jobs();
        jobs.0.push_back(job);
        if jobs.1 >= Self::MOST {
            return;
        }
        let run = || loop {
            let mut jobs = self.jobs();
            let Some(job) = jobs.0.pop_front() else {
                jobs.1 -= 1;
                return;
            };
            drop(jobs);
            job();
        };
        if std::thread::Builder::new().name(name.into()).spawn(run).is_ok() {
            jobs.1 += 1;
        }
    }
}

/// 32 random hexadecimal digits.
pub(crate) fn random_hex() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

/// A name nobody else has, as Firefox writes them.
pub fn random_name() -> String {
    format!("{{{}}}", uuid::Uuid::new_v4())
}
