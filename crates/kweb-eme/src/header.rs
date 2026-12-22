//! What the header of a media source's stream says before there is any media (the standard's
//! "initialization segment": an MP4's `moov`, a WebM's `Info` and `Tracks`): how long it is, which
//! tracks it has and how large its pictures are. A page is told of these (`loadedmetadata`) as soon
//! as the header is in; GStreamer knows them only once a first frame has gone through a parser,
//! which protected media without a key never has.
//!
//! Here, since [`crate::initdata`] gathers the same boxes and elements for `encrypted` events.

use crate::initdata::{box_header, header};

/// A stream's header.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MediaHeader {
    /// In seconds; `None` if it says none (a live stream, most MP4 in pieces).
    pub duration: Option<f64>,
    /// For each video track, the size its pictures are shown at.
    pub video: Vec<(u32, u32)>,
    pub audio_tracks: usize,
}

impl MediaHeader {
    /// Whether there is anything in it to be played.
    pub fn has_tracks(&self) -> bool {
        !self.video.is_empty() || self.audio_tracks > 0
    }
}

fn be32(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?))
}

fn be64(data: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_be_bytes(data.get(at..at + 8)?.try_into().ok()?))
}

/// The boxes in a box's contents, one after the other: kind and contents.
fn boxes(contents: &[u8]) -> impl Iterator<Item = ([u8; 4], &[u8])> {
    let mut at = 0;
    std::iter::from_fn(move || {
        let (size, kind, header) = box_header(contents.get(at..)?)?;
        let end = at.saturating_add(size).min(contents.len());
        let inner = contents.get(at + header..end)?;
        at = end;
        Some((kind, inner))
    })
}

fn child<'a>(contents: &'a [u8], kind: &[u8; 4]) -> Option<&'a [u8]> {
    boxes(contents).find(|(found, _)| found == kind).map(|(_, inner)| inner)
}

/// Pictures `width` wide whose points are `across` to `down`, as they are shown.
fn stretched(width: u32, across: u32, down: u32) -> u32 {
    if across == 0 || down == 0 {
        return width;
    }
    (f64::from(width) * f64::from(across) / f64::from(down)).round() as u32
}

impl MediaHeader {
    /// Of a `moov` box's contents.
    pub(crate) fn of_mp4(moov: &[u8]) -> Self {
        let mut found = Self::default();
        let (mut timescale, mut whole, mut in_pieces) = (0, 0, 0);
        for (kind, inner) in boxes(moov) {
            let version = inner.first().copied().unwrap_or(0);
            match &kind {
                // (A length of all ones is "not known".)
                b"mvhd" if version == 1 => {
                    timescale = be32(inner, 20).unwrap_or(0);
                    whole = be64(inner, 24).filter(|length| *length != u64::MAX).unwrap_or(0);
                }
                b"mvhd" => {
                    timescale = be32(inner, 12).unwrap_or(0);
                    whole = be32(inner, 16).filter(|length| *length != u32::MAX).unwrap_or(0).into();
                }
                b"mvex" => {
                    if let Some(mehd) = child(inner, b"mehd") {
                        in_pieces = if mehd.first() == Some(&1) { be64(mehd, 4).unwrap_or(0) } else { be32(mehd, 4).unwrap_or(0).into() };
                    }
                }
                b"trak" => found.add_mp4_track(inner),
                _ => {}
            }
        }
        let length = if in_pieces != 0 { in_pieces } else { whole };
        if timescale != 0 && length != 0 {
            found.duration = Some(length as f64 / f64::from(timescale));
        }
        found
    }

    fn add_mp4_track(&mut self, trak: &[u8]) {
        let Some(mdia) = child(trak, b"mdia") else {
            return;
        };
        match child(mdia, b"hdlr").and_then(|hdlr| hdlr.get(8..12)) {
            Some(b"soun") => self.audio_tracks += 1,
            Some(b"vide") => {
                let entry = child(mdia, b"minf")
                    .and_then(|minf| child(minf, b"stbl"))
                    .and_then(|stbl| child(stbl, b"stsd"))
                    // (Version and flags, the number of entries, then the entries.)
                    .and_then(|stsd| boxes(stsd.get(8..)?).next());
                self.video.push(entry.and_then(|(_, entry)| mp4_picture_size(entry)).unwrap_or((0, 0)));
            }
            _ => {}
        }
    }

    /// Of a WebM's `Tracks` element's contents, and its `Info` element's.
    pub(crate) fn of_webm(info: &[u8], tracks: &[u8]) -> Self {
        const TIMESTAMP_SCALE: u32 = 0x2AD7B1;
        const DURATION: u32 = 0x4489;
        const TRACK_ENTRY: u32 = 0xAE;
        const TRACK_TYPE: u32 = 0x83;
        const VIDEO: u32 = 0xE0;
        let mut found = Self::default();
        let (mut scale, mut length) = (1_000_000, None);
        for (element, inner) in elements(info) {
            match element {
                TIMESTAMP_SCALE => scale = unsigned(inner),
                DURATION => length = float(inner),
                _ => {}
            }
        }
        found.duration = length.map(|length| length * scale as f64 / 1e9).filter(|length| length.is_finite() && *length > 0.);
        for (_, entry) in elements(tracks).filter(|(element, _)| *element == TRACK_ENTRY) {
            let kind = elements(entry).find(|(element, _)| *element == TRACK_TYPE).map(|(_, inner)| unsigned(inner));
            match kind {
                Some(1) => {
                    let video = elements(entry).find(|(element, _)| *element == VIDEO).map(|(_, inner)| inner);
                    found.video.push(video.map_or((0, 0), webm_picture_size));
                }
                Some(2) => found.audio_tracks += 1,
                _ => {}
            }
        }
        found
    }
}

/// The size of a visual sample entry's pictures, stretched as its `pasp` box says.
fn mp4_picture_size(entry: &[u8]) -> Option<(u32, u32)> {
    let size = be32(entry, 24)?;
    let (width, height) = (size >> 16, size & 0xffff);
    // (The entry's own fields are 78 bytes; boxes follow.)
    let (across, down) = entry.get(78..).and_then(|rest| child(rest, b"pasp")).and_then(|pasp| Some((be32(pasp, 0)?, be32(pasp, 4)?))).unwrap_or((1, 1));
    Some((stretched(width, across, down), height))
}

/// The size a WebM track's `Video` element says its pictures are shown at: their own without what
/// is cut off, or a display size, in points or as a ratio (which keeps their height).
fn webm_picture_size(video: &[u8]) -> (u32, u32) {
    let (mut width, mut height, mut cut_across, mut cut_down) = (0u64, 0u64, 0u64, 0u64);
    let (mut shown_width, mut shown_height, mut unit) = (0u64, 0u64, 0u64);
    for (element, inner) in elements(video) {
        let value = unsigned(inner);
        match element {
            0xB0 => width = value,
            0xBA => height = value,
            0x54AA | 0x54BB => cut_down = cut_down.saturating_add(value),
            0x54CC | 0x54DD => cut_across = cut_across.saturating_add(value),
            0x54B0 => shown_width = value,
            0x54BA => shown_height = value,
            0x54B2 => unit = value,
            _ => {}
        }
    }
    let points = |value: u64| u32::try_from(value).unwrap_or(0);
    let (width, height) = (width.saturating_sub(cut_across), height.saturating_sub(cut_down));
    if shown_width == 0 || shown_height == 0 {
        return (points(width), points(height));
    }
    if unit == 0 && shown_height == height {
        return (points(shown_width), points(height));
    }
    // (Other units and other sizes give the ratio; the player shows pictures at their own height.)
    ((height as f64 * shown_width as f64 / shown_height as f64).round() as u32, points(height))
}

/// The elements in an element's contents, one after the other: id and contents.
fn elements(contents: &[u8]) -> impl Iterator<Item = (u32, &[u8])> {
    let mut at = 0;
    std::iter::from_fn(move || {
        let (id, size, length) = header(contents.get(at..)?)?;
        let start = at + length;
        let end = start.saturating_add(usize::try_from(size?).ok()?).min(contents.len());
        at = end;
        Some((id, contents.get(start..end)?))
    })
}

fn unsigned(data: &[u8]) -> u64 {
    if data.len() > 8 {
        return 0;
    }
    data.iter().fold(0, |value, byte| value << 8 | u64::from(*byte))
}

fn float(data: &[u8]) -> Option<f64> {
    match data.len() {
        4 => Some(f32::from_be_bytes(data.try_into().ok()?).into()),
        8 => Some(f64::from_be_bytes(data.try_into().ok()?)),
        _ => None,
    }
}
