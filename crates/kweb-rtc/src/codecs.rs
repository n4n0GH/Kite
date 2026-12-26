//! Which ways of packing sound and pictures there are, with the numbers Firefox gives them.

use crate::jsep::Way;
use crate::sdp::{parameter, Format};
use crate::Kind;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Codec {
    pub kind: Kind,
    pub number: u8,
    pub name: &'static str,
    pub clock: u32,
    pub channels: u32,
    pub parameters: &'static str,
    /// The number of what is sent again.
    pub again: Option<u8>,
}

const fn sound(number: u8, name: &'static str, clock: u32, channels: u32, parameters: &'static str) -> Codec {
    Codec { kind: Kind::Audio, number, name, clock, channels, parameters, again: None }
}
const fn pictures(number: u8, name: &'static str, parameters: &'static str, again: u8) -> Codec {
    Codec { kind: Kind::Video, number, name, clock: 90000, channels: 1, parameters, again: Some(again) }
}

/// In the order they are preferred.
pub const ALL: [Codec; 14] = [
    sound(109, "opus", 48000, 2, "maxplaybackrate=48000;stereo=1;useinbandfec=1"),
    sound(9, "G722", 8000, 1, ""),
    sound(0, "PCMU", 8000, 1, ""),
    sound(8, "PCMA", 8000, 1, ""),
    sound(101, "telephone-event", 8000, 1, "0-15"),
    pictures(120, "VP8", "max-fs=12288;max-fr=60", 124),
    pictures(121, "VP9", "max-fs=12288;max-fr=60", 125),
    pictures(126, "H264", "profile-level-id=42e01f;level-asymmetry-allowed=1;packetization-mode=1", 127),
    pictures(97, "H264", "profile-level-id=42e01f;level-asymmetry-allowed=1", 98),
    pictures(105, "H264", "profile-level-id=42001f;level-asymmetry-allowed=1;packetization-mode=1", 106),
    pictures(103, "H264", "profile-level-id=42001f;level-asymmetry-allowed=1", 104),
    pictures(99, "AV1", "profile=0;level-idx=9;tier=0", 100),
    Codec { again: None, ..pictures(123, "ulpfec", "", 0) },
    pictures(122, "red", "", 119),
];

/// What is sent about what has come, for pictures. (For sound it is the last only.)
pub const FEEDBACK: [&str; 5] = ["nack", "nack pli", "ccm fir", "goog-remb", "transport-cc"];

impl Codec {
    /// Whether the other side means this one.
    pub fn is(&self, format: &Format) -> bool {
        if !self.name.eq_ignore_ascii_case(&format.name) || self.clock != format.clock {
            return false;
        }
        match self.name {
            "opus" => format.channels == 2,
            "H264" => {
                let mode = |p: &str| parameter(p, "packetization-mode").unwrap_or("0").to_owned();
                // (The profile, and those of its limits that make it the "constrained" one.)
                let profile = |p: &str| -> Option<(u8, bool)> {
                    let id = u32::from_str_radix(parameter(p, "profile-level-id").unwrap_or("42000a"), 16).ok()?;
                    Some(((id >> 16) as u8, (id >> 8) as u8 & 0x40 != 0))
                };
                mode(self.parameters) == mode(&format.parameters) && profile(self.parameters) == profile(&format.parameters)
            }
            "VP9" => format.parameter("profile-id").unwrap_or("0") == "0",
            "AV1" => format.parameter("profile").unwrap_or("0") == "0",
            _ => true,
        }
    }

    /// Whether it is the same, whatever numbers it has.
    pub fn is_same(&self, other: &Codec) -> bool {
        (self.kind, self.name, self.parameters) == (other.kind, other.name, other.parameters)
    }

    /// Not pictures by itself: what the others are wrapped in, to mend what is lost.
    pub fn is_wrapping(&self) -> bool {
        matches!(self.name, "red" | "ulpfec")
    }

    /// Whether sound or pictures can go as this: it isn't a wrapping, and not the keys of a telephone.
    pub fn is_whole(&self) -> bool {
        !self.is_wrapping() && self.name != "telephone-event"
    }

    pub fn mime(&self) -> String {
        format!("{}/{}", self.kind.name(), self.name)
    }
}

/// A header extension: for which kind (none: for both), its number, which ways it is used.
#[derive(Clone, Debug, PartialEq)]
pub struct Extension {
    pub kind: Option<Kind>,
    pub number: u8,
    pub way: Way,
    pub name: &'static str,
}

const fn extension(kind: Option<Kind>, number: u8, way: Way, name: &'static str) -> Extension {
    Extension { kind, number, way, name }
}

/// Those there are from the beginning. (`DEPENDENCIES`, `RID` and `RID_AGAIN` come once they are wanted.)
pub const EXTENSIONS: [Extension; 8] = [
    extension(Some(Kind::Audio), 1, Way::Both, "urn:ietf:params:rtp-hdrext:ssrc-audio-level"),
    extension(Some(Kind::Audio), 2, Way::Receive, "urn:ietf:params:rtp-hdrext:csrc-audio-level"),
    extension(None, 3, Way::Both, MID),
    extension(Some(Kind::Video), 4, Way::Both, "http://www.webrtc.org/experiments/rtp-hdrext/abs-send-time"),
    extension(Some(Kind::Video), 5, Way::Both, "urn:ietf:params:rtp-hdrext:toffset"),
    extension(Some(Kind::Video), 6, Way::Receive, "http://www.webrtc.org/experiments/rtp-hdrext/playout-delay"),
    extension(None, 7, Way::Both, TRANSPORT_CC),
    extension(Some(Kind::Video), 8, Way::Both, "urn:3gpp:video-orientation"),
];
pub const MID: &str = "urn:ietf:params:rtp-hdrext:sdes:mid";
pub const TRANSPORT_CC: &str = "http://www.ietf.org/id/draft-holmer-rmcat-transport-wide-cc-extensions-01";
pub const DEPENDENCIES: &str = "https://aomediacodec.github.io/av1-rtp-spec/#dependency-descriptor-rtp-header-extension";
pub const RID: &str = "urn:ietf:params:rtp-hdrext:sdes:rtp-stream-id";
pub const RID_AGAIN: &str = "urn:ietf:params:rtp-hdrext:sdes:repaired-rtp-stream-id";
