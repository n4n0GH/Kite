//! The names codecs have on the web, and what of them this machine can do.

use gstreamer as gst;

/// GStreamer, once it is there.
pub(crate) fn ready() -> bool {
    let is_there = gst::init().inspect_err(|error| log::warn!("No codecs without GStreamer: {error}")).is_ok();
    // (What a decoder leaves out of a picture is nobody else's.)
    if is_there {
        kweb_mse::clean_memory();
    }
    is_there
}

/// The first of these elements that is installed.
pub(crate) fn first_of(names: &[&'static str]) -> Option<&'static str> {
    ready().then(|| names.iter().copied().find(|name| gst::ElementFactory::find(name).is_some())).flatten()
}

/// Whether a string is one codec's name at all, whichever: lists are not, nor is nothing.
/// (The name is taken without the spaces around it.)
pub fn is_one_name(name: &str) -> bool {
    !name.trim().is_empty() && !name.contains(',')
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VideoCodec {
    Vp8,
    Vp9,
    Av1,
    H264,
}

/// A video codec's name, taken apart.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct VideoName {
    pub codec: VideoCodec,
    /// The profile's number, as the codec counts them.
    pub profile: u8,
    pub level: u8,
    pub depth: u8,
}

fn number(text: &str, digits: usize) -> Option<u8> {
    (text.len() == digits && text.bytes().all(|byte| byte.is_ascii_digit())).then(|| text.parse().ok()).flatten()
}

impl VideoName {
    pub fn read(name: &str) -> Option<Self> {
        let name = name.trim();
        if name == "vp8" {
            return Some(Self { codec: VideoCodec::Vp8, profile: 0, level: 0, depth: 8 });
        }
        let mut parts = name.split('.');
        let kind = parts.next()?;
        let rest: Vec<&str> = parts.collect();
        match kind {
            // vp09.<profile>.<level>.<depth>[.<sampling>.<primaries>.<transfer>.<matrix>.<range>]
            "vp09" if (3..=8).contains(&rest.len()) => {
                let (profile, level, depth) = (number(rest[0], 2)?, number(rest[1], 2)?, number(rest[2], 2)?);
                let known = profile <= 3 && [10, 11, 20, 21, 30, 31, 40, 41, 50, 51, 52, 60, 61, 62].contains(&level) && [8, 10, 12].contains(&depth);
                let more = rest[3..].iter().all(|part| number(part, 2).is_some());
                (known && more).then_some(Self { codec: VideoCodec::Vp9, profile, level, depth })
            }
            // av01.<profile>.<level><tier>.<depth>[.<grey>.<sampling>.<primaries>.<transfer>.<matrix>.<range>]
            "av01" if rest.len() == 3 || (4..=9).contains(&rest.len()) => {
                let (profile, depth) = (number(rest[0], 1)?, number(rest[2], 2)?);
                let level = number(rest[1].strip_suffix(['M', 'H'])?, 2)?;
                let deep = depth == 8 || depth == 10 || (depth == 12 && profile == 2);
                let more = rest[3..].iter().all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()));
                (profile <= 2 && (level <= 23 || level == 31) && deep && more).then_some(Self { codec: VideoCodec::Av1, profile, level, depth })
            }
            // avc1.<profile, constraints, level: two digits each>
            "avc1" | "avc3" if rest.len() == 1 && rest[0].len() == 6 && rest[0].is_ascii() => {
                let byte = |at: usize| u8::from_str_radix(&rest[0][at..at + 2], 16).ok();
                let (profile, _, level) = (byte(0)?, byte(2)?, byte(4)?);
                // (Baseline, main, high; high with ten bits, with 4:2:2, with 4:4:4.)
                let depth = match profile {
                    0x42 | 0x4d | 0x64 => 8,
                    0x6e | 0x7a | 0xf4 => 10,
                    _ => return None,
                };
                Some(Self { codec: VideoCodec::H264, profile, level, depth })
            }
            _ => None,
        }
    }

    /// The element that decodes it: only decoders on the processor, as those of graphics
    /// cards are drivers' code that a page must not reach with bytes of its own making.
    pub(crate) fn decoder(&self) -> Option<&'static str> {
        first_of(match self.codec {
            VideoCodec::Vp8 => &["vp8dec", "avdec_vp8"],
            VideoCodec::Vp9 => &["vp9dec", "avdec_vp9"],
            VideoCodec::Av1 => &["dav1ddec", "av1dec"],
            VideoCodec::H264 if self.depth > 8 => &["avdec_h264"],
            VideoCodec::H264 => &["avdec_h264", "openh264dec"],
        })
    }

    pub fn can_decode(&self) -> bool {
        self.decoder().is_some()
    }
}

/// The samples of a "pcm-…" codec.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Pcm {
    U8,
    S16,
    S24,
    S32,
    F32,
    Ulaw,
    Alaw,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AudioCodec {
    Opus,
    Vorbis,
    Flac,
    Mp3,
    Aac,
    /// What needs no decoder.
    Plain(Pcm),
}

impl AudioCodec {
    pub fn read(name: &str) -> Option<Self> {
        Some(match name {
            "opus" => Self::Opus,
            "vorbis" => Self::Vorbis,
            "flac" => Self::Flac,
            "mp3" => Self::Mp3,
            "mp4a.40.2" | "mp4a.40.02" | "mp4a.40.5" | "mp4a.40.05" | "mp4a.40.29" | "mp4a.67" => Self::Aac,
            "ulaw" => Self::Plain(Pcm::Ulaw),
            "alaw" => Self::Plain(Pcm::Alaw),
            "pcm-u8" => Self::Plain(Pcm::U8),
            "pcm-s16" => Self::Plain(Pcm::S16),
            "pcm-s24" => Self::Plain(Pcm::S24),
            "pcm-s32" => Self::Plain(Pcm::S32),
            "pcm-f32" => Self::Plain(Pcm::F32),
            _ => return None,
        })
    }

    pub(crate) fn decoder(self) -> Option<&'static str> {
        first_of(match self {
            Self::Opus => &["opusdec", "avdec_opus"],
            Self::Vorbis => &["vorbisdec"],
            Self::Flac => &["flacdec", "avdec_flac"],
            Self::Mp3 => &["avdec_mp3", "mpg123audiodec"],
            Self::Aac => &["avdec_aac", "fdkaacdec", "faad"],
            Self::Plain(_) => return None,
        })
    }

    pub fn can_decode(self) -> bool {
        matches!(self, Self::Plain(_)) || self.decoder().is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        for good in [
            "vp8",
            "vp09.00.10.08",
            "vp09.00.10.08 ",
            "vp09.02.10.10.01.09.16.09.01",
            "av01.0.04M.08",
            "av01.2.15M.10.0.100.09.16.09.0",
            "avc1.42001e",
            "avc3.640028",
            "avc1.4D401F",
        ] {
            assert!(VideoName::read(good).is_some(), "{good}");
        }
        for bad in [
            "",
            "vp9",
            "vp08.00.41.08",
            "vp09",
            "vp09.99.10.08",
            "vp09.0.10.08",
            "VP8",
            "av1",
            "av01.0.04.08",
            "av01.3.04M.08",
            "avc1",
            "avc1.4",
            "avc1.42001",
            "avc1.zz001e",
            "avc1.42é1e",
            "hvc1.1.6.L93.B0",
            "h264",
            "theora",
        ] {
            assert_eq!(VideoName::read(bad), None, "{bad}");
        }
        assert_eq!(VideoName::read("avc1.6e0028").map(|name| name.depth), Some(10));
        assert!(is_one_name("bogus") && !is_one_name(" ") && !is_one_name("vp8,vp8"));
        assert_eq!(AudioCodec::read("mp4a.40.2"), Some(AudioCodec::Aac));
        assert_eq!(AudioCodec::read("Opus"), None);
    }
}
