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

/// 32 random hexadecimal digits.
pub(crate) fn random_hex() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

/// A name nobody else has, as Firefox writes them.
pub fn random_name() -> String {
    format!("{{{}}}", uuid::Uuid::new_v4())
}
