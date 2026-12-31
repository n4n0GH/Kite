//! What a video stream says of its pictures' colours. Decoders tell some of it only, and not
//! whether the stream said it or they assumed it.

use crate::picture::{ColorSpace, Matrix, Primaries, Transfer};

/// Colours by their numbers (ISO/IEC 23091-2), as far as WebCodecs has names for them.
pub(crate) fn by_number(full_range: bool, primaries: u8, transfer: u8, matrix: u8) -> ColorSpace {
    ColorSpace {
        primaries: match primaries {
            1 => Some(Primaries::Bt709),
            5 => Some(Primaries::Bt470bg),
            6 | 7 => Some(Primaries::Smpte170m),
            9 => Some(Primaries::Bt2020),
            12 => Some(Primaries::Smpte432),
            _ => None,
        },
        transfer: match transfer {
            1 => Some(Transfer::Bt709),
            6 => Some(Transfer::Smpte170m),
            8 => Some(Transfer::Linear),
            13 => Some(Transfer::Srgb),
            16 => Some(Transfer::Pq),
            18 => Some(Transfer::Hlg),
            _ => None,
        },
        matrix: match matrix {
            0 => Some(Matrix::Rgb),
            1 => Some(Matrix::Bt709),
            5 => Some(Matrix::Bt470bg),
            6 | 7 => Some(Matrix::Smpte170m),
            9 => Some(Matrix::Bt2020),
            _ => None,
        },
        full_range: Some(full_range),
    }
}

impl ColorSpace {
    /// This, and where it says nothing, the other.
    pub(crate) fn or(self, other: Self) -> Self {
        Self {
            primaries: self.primaries.or(other.primaries),
            transfer: self.transfer.or(other.transfer),
            matrix: self.matrix.or(other.matrix),
            full_range: self.full_range.or(other.full_range),
        }
    }
}

struct Bits<'a> {
    data: &'a [u8],
    at: usize,
}

impl Bits<'_> {
    fn read(&mut self, count: u32) -> Option<u32> {
        let mut value = 0;
        for _ in 0..count {
            let byte = *self.data.get(self.at / 8)?;
            value = value << 1 | u32::from(byte >> (7 - self.at % 8) & 1);
            self.at += 1;
        }
        Some(value)
    }

    fn flag(&mut self) -> Option<bool> {
        Some(self.read(1)? == 1)
    }

    fn skip(&mut self, count: u32) -> Option<()> {
        self.at += count as usize;
        (self.at <= self.data.len() * 8).then_some(())
    }
}

/// VP9's key frame (its specification, 6.2). None if it isn't one, or doesn't say.
pub(crate) fn vp9(frame: &[u8]) -> Option<ColorSpace> {
    let mut bits = Bits { data: frame, at: 0 };
    if bits.read(2)? != 2 {
        return None;
    }
    let profile = bits.read(1)? | bits.read(1)? << 1;
    if profile == 3 {
        bits.skip(1)?;
    }
    // (One shown again; no key frame.)
    if bits.flag()? || bits.flag()? {
        return None;
    }
    bits.skip(2)?;
    if bits.read(24)? != 0x49_83_42 {
        return None;
    }
    if profile >= 2 {
        bits.skip(1)?;
    }
    let colours = bits.read(3)?;
    let full = colours == 7 || bits.flag()?;
    let (primaries, transfer, matrix) = match colours {
        1 | 3 | 4 => (6, 6, 6),
        2 => (1, 1, 1),
        5 => (9, 14, 9),
        7 => (1, 13, 0),
        _ => (2, 2, 2),
    };
    Some(by_number(full, primaries, transfer, matrix))
}

/// The frames in a VP9 chunk, which can have several (its specification, annex B).
pub(crate) fn vp9_frames(chunk: &[u8]) -> Vec<&[u8]> {
    let several = || {
        let last = *chunk.last()?;
        let (frames, bytes) = (usize::from(last & 7) + 1, usize::from(last >> 3 & 3) + 1);
        let start = chunk.len().checked_sub(2 + frames * bytes).filter(|_| last & 0xe0 == 0xc0)?;
        let (mut rest, index) = chunk.split_at(start);
        if index[0] != last {
            return None;
        }
        let mut found = Vec::new();
        for size in index[1..index.len() - 1].chunks_exact(bytes) {
            let size = size.iter().rev().fold(0, |size, byte| size << 8 | usize::from(*byte));
            let (frame, after) = rest.split_at(size.min(rest.len()));
            found.push(frame);
            rest = after;
        }
        Some(found)
    };
    several().unwrap_or_else(|| vec![chunk])
}

/// The size a VP9 frame says it has. None where it has none of its own, but that of another one.
pub(crate) fn vp9_size(frame: &[u8]) -> Option<(u32, u32)> {
    let mut bits = Bits { data: frame, at: 0 };
    if bits.read(2)? != 2 {
        return None;
    }
    let profile = bits.read(1)? | bits.read(1)? << 1;
    if profile == 3 {
        bits.skip(1)?;
    }
    if bits.flag()? {
        return None;
    }
    let (key, shown, resilient) = (!bits.flag()?, bits.flag()?, bits.flag()?);
    let alone = key || (!shown && bits.flag()?);
    if !key && !resilient {
        bits.skip(2)?;
    }
    if alone {
        if bits.read(24)? != 0x49_83_42 {
            return None;
        }
        if key || profile > 0 {
            if profile >= 2 {
                bits.skip(1)?;
            }
            // (The space, then the range, and with the odd profiles how the colours are laid out.)
            match (bits.read(3)? == 7, profile & 1 == 1) {
                (false, odd) => bits.skip(if odd { 4 } else { 1 })?,
                (true, odd) => bits.skip(u32::from(odd))?,
            }
        }
        bits.skip(if key { 0 } else { 8 })?;
    } else {
        bits.skip(8 + 3 * 4)?;
        for _ in 0..3 {
            if bits.flag()? {
                return None;
            }
        }
    }
    Some((bits.read(16)? + 1, bits.read(16)? + 1))
}

/// AV1's sequence header, wherever in a chunk it is (its specification, 5.5): the size of the
/// largest pictures, and their colours, if it can be read so far.
pub(crate) fn av1(chunk: &[u8]) -> Option<((u32, u32), Option<ColorSpace>)> {
    let mut rest = chunk;
    loop {
        let head = *rest.first()?;
        let mut at = 1 + usize::from(head >> 2 & 1);
        let mut size = rest.len().checked_sub(at)?;
        if head >> 1 & 1 == 1 {
            size = 0;
            for place in 0..8 {
                let byte = *rest.get(at)?;
                at += 1;
                size |= usize::from(byte & 0x7f) << (7 * place);
                if byte & 0x80 == 0 {
                    break;
                }
            }
        }
        let content = rest.get(at..at.checked_add(size)?)?;
        if head >> 3 & 0xf == 1 {
            return av1_sequence(content);
        }
        rest = &rest[at + size..];
    }
}

fn av1_sequence(header: &[u8]) -> Option<((u32, u32), Option<ColorSpace>)> {
    let mut bits = Bits { data: header, at: 0 };
    let profile = bits.read(3)?;
    bits.skip(1)?;
    let reduced = bits.flag()?;
    if reduced {
        bits.skip(5)?;
    } else {
        let mut delay = None;
        // (Timing.)
        if bits.flag()? {
            bits.skip(64)?;
            if bits.flag()? {
                let mut noughts = 0;
                while !bits.flag()? {
                    noughts += 1;
                }
                bits.skip(if noughts < 32 { noughts } else { 0 })?;
            }
            if bits.flag()? {
                delay = Some(bits.read(5)? + 1);
                bits.skip(42)?;
            }
        }
        let display_delay = bits.flag()?;
        for _ in 0..=bits.read(5)? {
            bits.skip(12)?;
            if bits.read(5)? > 7 {
                bits.skip(1)?;
            }
            if let Some(delay) = delay {
                if bits.flag()? {
                    bits.skip(delay * 2 + 1)?;
                }
            }
            if display_delay && bits.flag()? {
                bits.skip(4)?;
            }
        }
    }
    let (across, down) = (bits.read(4)? + 1, bits.read(4)? + 1);
    let size = (bits.read(across)? + 1, bits.read(down)? + 1);
    Some((size, av1_colours(bits, profile, reduced)))
}

/// The rest of it.
fn av1_colours(mut bits: Bits<'_>, profile: u32, reduced: bool) -> Option<ColorSpace> {
    if !reduced && bits.flag()? {
        bits.skip(7)?;
    }
    bits.skip(3)?;
    if !reduced {
        bits.skip(4)?;
        let order = bits.flag()?;
        if order {
            bits.skip(2)?;
        }
        // (Screen content's tools, 2: chosen by each picture.)
        let tools = if bits.flag()? { 2 } else { bits.read(1)? };
        if tools > 0 && !bits.flag()? {
            bits.skip(1)?;
        }
        if order {
            bits.skip(3)?;
        }
    }
    bits.skip(3)?;
    let deep = bits.flag()?;
    if profile == 2 && deep {
        bits.skip(1)?;
    }
    if profile != 1 {
        bits.skip(1)?;
    }
    let (primaries, transfer, matrix) = if bits.flag()? { (bits.read(8)? as u8, bits.read(8)? as u8, bits.read(8)? as u8) } else { (2, 2, 2) };
    let full = (primaries, transfer, matrix) == (1, 13, 0) || bits.flag()?;
    Some(by_number(full, primaries, transfer, matrix))
}

/// The size of a VP8 key frame (RFC 6386, 9.1).
pub(crate) fn vp8_size(frame: &[u8]) -> Option<(u32, u32)> {
    let size = frame.get(6..10).filter(|_| frame[0] & 1 == 0)?;
    let side = |low: u8, high: u8| u32::from(high & 0x3f) << 8 | u32::from(low);
    Some((side(size[0], size[1]), side(size[2], size[3])))
}

/// The units of an H.264 stream with start codes.
pub(crate) fn units(stream: &[u8]) -> impl Iterator<Item = &[u8]> {
    let starts = |from: usize| stream.get(from..)?.windows(3).position(|bytes| bytes == [0, 0, 1]).map(|at| from + at);
    let mut next = starts(0);
    std::iter::from_fn(move || {
        let from = next? + 3;
        next = starts(from);
        Some(&stream[from..next.unwrap_or(stream.len())])
    })
}

/// A picture of a stream with start codes as MP4 has it, each unit after its length; and what
/// it says about itself (avcC) if it has that.
pub(crate) fn with_lengths(stream: &[u8]) -> (Vec<u8>, Option<Vec<u8>>) {
    let (mut sample, mut sequences, mut pictures) = (Vec::with_capacity(stream.len() + 16), Vec::new(), Vec::new());
    for unit in units(stream) {
        // (Zeros at its end are the next start code's.)
        let unit = &unit[..unit.iter().rposition(|byte| *byte != 0).map_or(0, |last| last + 1)];
        match unit.first().map(|byte| byte & 0x1f) {
            None | Some(9) => {}
            Some(7) => sequences.push(unit),
            Some(8) => pictures.push(unit),
            Some(_) => {
                sample.extend_from_slice(&(unit.len() as u32).to_be_bytes());
                sample.extend_from_slice(unit);
            }
        }
    }
    let Some([_, profile, constraints, level, ..]) = sequences.first() else { return (sample, None) };
    let mut description = vec![1, *profile, *constraints, *level, 0xff];
    for (sets, count) in [(&sequences, 0xe0 | sequences.len().min(31) as u8), (&pictures, pictures.len().min(255) as u8)] {
        description.push(count);
        for unit in sets.iter().take(31) {
            description.extend_from_slice(&(unit.len() as u16).to_be_bytes());
            description.extend_from_slice(unit);
        }
    }
    if [100, 110, 122, 144].contains(profile) {
        // (What was added for high profiles: 4:2:0 with eight bits, and no more sets.)
        description.extend_from_slice(&[0xfd, 0xf8, 0xf8, 0]);
    }
    (sample, Some(description))
}

/// What the first sequence parameter set in it says of colours.
pub(crate) fn h264(stream: &[u8]) -> Option<kweb_eme::h264::Pictures> {
    units(stream).find(|unit| unit.first().is_some_and(|byte| byte & 0x1f == 7)).and_then(kweb_eme::h264::Pictures::of_sequence)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn units_of_a_stream() {
        let stream = [0, 0, 0, 1, 0x67, 1, 2, 0, 0, 1, 0x68, 3, 0, 0, 0, 1, 0x65];
        let units: Vec<&[u8]> = units(&stream).collect();
        assert_eq!(units, [&[0x67, 1, 2][..], &[0x68, 3, 0], &[0x65]]);
        assert_eq!(super::units(&[0, 0, 0, 9, 1, 2]).count(), 0);
        assert_eq!(super::units(&[]).count(), 0);
    }

    #[test]
    fn start_codes_become_lengths() {
        let stream = [0, 0, 0, 1, 0x67, 0x42, 0xc0, 0x1f, 9, 0, 0, 0, 1, 0x68, 3, 0, 0, 1, 0x65, 7, 8];
        let (sample, description) = with_lengths(&stream);
        assert_eq!(sample, [0, 0, 0, 3, 0x65, 7, 8]);
        let description = description.unwrap();
        assert_eq!(description, [1, 0x42, 0xc0, 0x1f, 0xff, 0xe1, 0, 5, 0x67, 0x42, 0xc0, 0x1f, 9, 1, 0, 2, 0x68, 3]);
        assert!(kweb_eme::h264::Header::read(&description).is_some());
        assert_eq!(with_lengths(&[0, 0, 1, 0x41, 5]), (vec![0, 0, 0, 2, 0x41, 5], None));
        assert_eq!(with_lengths(&[]), (vec![], None));
    }

    #[test]
    fn vp9_sizes() {
        // A key frame of 320 × 240 as libvpx makes it, one of its own in between, and one after it.
        let key = [0x82, 0x49, 0x83, 0x42, 0x20, 0x13, 0xf0, 0x0e, 0xf0];
        assert_eq!(vp9_size(&key), Some((320, 240)));
        assert_eq!(vp9_size(&key[..7]), None);
        assert_eq!(vp9_size(&[0x86, 0, 0x40, 0x92, 0x9c]), None);
        assert_eq!(vp9_size(b""), None);
        // Two in one chunk, and an index that says more than there is.
        let chunk = [&key[..], &[0x86, 0, 0x40], &[0xc1, 9, 3, 0xc1]].concat();
        assert_eq!(vp9_frames(&chunk), [&key[..], &[0x86, 0, 0x40]]);
        assert_eq!(vp9_frames(&[1, 0xc9, 0xff, 0xff, 0xff, 0xff, 0xc9]), [&[1][..], &[]]);
        assert_eq!(vp9_frames(&[0xff]), [&[0xff]]);
        assert_eq!(vp9_frames(b""), [b""]);
    }

    #[test]
    fn odd_headers_are_none() {
        for length in 0..40 {
            for byte in [0u8, 0x0a, 0x12, 0x55, 0x82, 0x92, 0xff] {
                let data = vec![byte; length];
                let _ = (vp9(&data), av1(&data), h264(&data));
            }
        }
    }
}
