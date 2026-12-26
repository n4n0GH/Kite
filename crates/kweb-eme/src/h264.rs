//! H.264 as a CDM's decoder takes it. An MP4's samples have each unit's length before it, and the
//! parameter sets apart, in the track's header (`avcC`); the decoder reads the stream with start
//! codes ("Annex B") and the parameter sets before every key frame, as Chromium hands it over.
//! What of a sample is encrypted moves with it: the lengths are always in the clear.
//!
//! And what the parameter sets say of the pictures, which a decoder of kweb's own would tell and
//! the CDM's does not: the shape of their points and their colours.

/// A track's header (`AVCDecoderConfigurationRecord`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Header {
    /// `profile_idc`: 66 baseline, 77 main, 100 high, …
    pub profile: u8,
    /// How many bytes a unit's length has (1 to 4).
    length_size: usize,
    /// The parameter sets, each after a start code.
    parameters: Vec<u8>,
    /// The first sequence parameter set, without its start code.
    sequence: Vec<u8>,
}

const START: [u8; 4] = [0, 0, 0, 1];

/// The kind of unit that marks where an access unit begins.
const DELIMITER: u8 = 9;

impl Header {
    pub fn read(avcc: &[u8]) -> Option<Self> {
        if avcc.len() < 7 || avcc[0] != 1 {
            return None;
        }
        let mut header = Self { profile: avcc[1], length_size: usize::from(avcc[4] & 3) + 1, ..Default::default() };
        let mut at = 5;
        // (The sequence sets, whose count has five bits, then the picture sets.)
        for bits in [0x1f, 0xff] {
            let count = avcc.get(at)? & bits;
            at += 1;
            for _ in 0..count {
                let length = usize::from(u16::from_be_bytes([*avcc.get(at)?, *avcc.get(at + 1)?]));
                let unit = avcc.get(at + 2..at + 2 + length)?;
                at += 2 + length;
                if bits == 0x1f && header.sequence.is_empty() {
                    header.sequence = unit.to_vec();
                }
                header.parameters.extend_from_slice(&START);
                header.parameters.extend_from_slice(unit);
            }
        }
        Some(header)
    }

    /// A sample with start codes, and before a key frame the parameter sets; with what of it is
    /// encrypted ("so many bytes clear, so many encrypted", again and again; empty for a sample
    /// that is not encrypted). `None`: it is not made of units, or a length is in what is encrypted.
    pub fn with_start_codes(&self, sample: &[u8], encrypted: &[(u32, u32)], key_frame: bool) -> Option<(Vec<u8>, Vec<(u32, u32)>)> {
        let mut out = Vec::with_capacity(sample.len() + self.parameters.len() + 16);
        let mut parts = encrypted.to_vec();
        let mut put_parameters = key_frame && !self.parameters.is_empty();
        let mut at = 0;
        while at < sample.len() {
            let length = sample.get(at..at + self.length_size)?.iter().fold(0usize, |length, byte| length << 8 | usize::from(*byte));
            let unit = sample.get(at + self.length_size..(at + self.length_size).checked_add(length)?)?;
            // (After the delimiter, if the sample begins with one.)
            if put_parameters && unit.first().map(|byte| byte & 0x1f) != Some(DELIMITER) {
                put_parameters = false;
                grow_clear(&mut parts, encrypted, at, self.parameters.len())?;
                out.extend_from_slice(&self.parameters);
            }
            grow_clear(&mut parts, encrypted, at, START.len() - self.length_size)?;
            out.extend_from_slice(&START);
            out.extend_from_slice(unit);
            at += self.length_size + length;
        }
        Some((out, parts))
    }

    /// What the sequence parameter set says of the pictures.
    pub fn pictures(&self) -> Option<Pictures> {
        read_sequence(&self.sequence)
    }
}

/// `by` more clear bytes at a place of the sample (`before`: its parts as they were): in the clear
/// part that is there. `None`: there is an encrypted one.
fn grow_clear(parts: &mut [(u32, u32)], before: &[(u32, u32)], at: usize, by: usize) -> Option<()> {
    if parts.is_empty() {
        return Some(());
    }
    let mut start = 0usize;
    for (part, (clear, encrypted)) in parts.iter_mut().zip(before) {
        let end = start + *clear as usize;
        if at < end {
            part.0 += u32::try_from(by).ok()?;
            return Some(());
        }
        start = end + *encrypted as usize;
        if at < start {
            return None;
        }
    }
    None
}

/// What a sequence parameter set says of the pictures, as far as it says it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pictures {
    /// The shape of a point, across to down.
    pub shape: Option<(u32, u32)>,
    /// Whether the full range of values is used, and the colours' primaries, transfer and
    /// matrix (the numbers of ISO/IEC 23001-8).
    pub colours: Option<(bool, u8, u8, u8)>,
}

impl Pictures {
    /// What a sequence parameter set in the stream says (a unit without its start code).
    pub fn of_sequence(unit: &[u8]) -> Option<Self> {
        read_sequence(unit)
    }
}

/// The bits of a unit, without the bytes put in against start codes.
struct Bits {
    data: Vec<u8>,
    at: usize,
}

impl Bits {
    fn new(unit: &[u8]) -> Self {
        let mut clean = Vec::with_capacity(unit.len());
        let mut noughts = 0;
        for byte in unit {
            // (0 0 3: the 3 is not of the content.)
            if noughts >= 2 && *byte == 3 {
                noughts = 0;
                continue;
            }
            noughts = if *byte == 0 { noughts + 1 } else { 0 };
            clean.push(*byte);
        }
        Self { data: clean, at: 0 }
    }

    fn bits(&mut self, count: usize) -> Option<u32> {
        let mut value = 0;
        for _ in 0..count {
            let byte = *self.data.get(self.at / 8)?;
            value = value << 1 | u32::from(byte >> (7 - self.at % 8) & 1);
            self.at += 1;
        }
        Some(value)
    }

    fn flag(&mut self) -> Option<bool> {
        Some(self.bits(1)? == 1)
    }

    /// An Exp-Golomb number.
    fn number(&mut self) -> Option<u32> {
        let mut noughts = 0;
        while !self.flag()? {
            noughts += 1;
            if noughts > 31 {
                return None;
            }
        }
        Some((1u32 << noughts) - 1 + self.bits(noughts)?)
    }

    fn signed(&mut self) -> Option<i64> {
        let number = i64::from(self.number()?);
        Some(if number % 2 == 1 { (number + 1) / 2 } else { -(number / 2) })
    }
}

/// (ITU-T H.264, 7.3.2.1.1 and E.1.1, read as far as the colours.)
fn read_sequence(unit: &[u8]) -> Option<Pictures> {
    let mut bits = Bits::new(unit.get(1..)?);
    let profile = bits.bits(8)?;
    bits.bits(16)?;
    bits.number()?;
    if [100, 110, 122, 244, 44, 83, 86, 118, 128, 138, 139, 134, 135].contains(&profile) {
        let chroma = bits.number()?;
        if chroma == 3 {
            bits.flag()?;
        }
        bits.number()?;
        bits.number()?;
        bits.flag()?;
        if bits.flag()? {
            for list in 0..if chroma == 3 { 12 } else { 8 } {
                if bits.flag()? {
                    let (mut last, mut next) = (8i64, 8i64);
                    for _ in 0..if list < 6 { 16 } else { 64 } {
                        if next != 0 {
                            next = (last + bits.signed()?).rem_euclid(256);
                        }
                        last = if next == 0 { last } else { next };
                    }
                }
            }
        }
    }
    bits.number()?;
    match bits.number()? {
        0 => {
            bits.number()?;
        }
        1 => {
            bits.flag()?;
            bits.signed()?;
            bits.signed()?;
            for _ in 0..bits.number()?.min(255) {
                bits.signed()?;
            }
        }
        _ => {}
    }
    bits.number()?;
    bits.flag()?;
    bits.number()?;
    bits.number()?;
    if !bits.flag()? {
        bits.flag()?;
    }
    bits.flag()?;
    if bits.flag()? {
        for _ in 0..4 {
            bits.number()?;
        }
    }
    let mut pictures = Pictures::default();
    if !bits.flag()? {
        return Some(pictures);
    }
    if bits.flag()? {
        const SHAPES: [(u32, u32); 17] = [
            (0, 0),
            (1, 1),
            (12, 11),
            (10, 11),
            (16, 11),
            (40, 33),
            (24, 11),
            (20, 11),
            (32, 11),
            (80, 33),
            (18, 11),
            (15, 11),
            (64, 33),
            (160, 99),
            (4, 3),
            (3, 2),
            (2, 1),
        ];
        let shape = match bits.bits(8)? {
            255 => (bits.bits(16)?, bits.bits(16)?),
            known => SHAPES.get(known as usize).copied().unwrap_or_default(),
        };
        pictures.shape = Some(shape).filter(|(across, down)| *across != 0 && *down != 0);
    }
    if bits.flag()? {
        bits.flag()?;
    }
    if bits.flag()? {
        bits.bits(3)?;
        let full = bits.flag()?;
        // (2: not told.)
        let (primaries, transfer, matrix) = if bits.flag()? { (bits.bits(8)?, bits.bits(8)?, bits.bits(8)?) } else { (2, 2, 2) };
        pictures.colours = Some((full, primaries as u8, transfer as u8, matrix as u8));
    }
    Some(pictures)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(length_size: u8) -> Header {
        Header::read(&[&[1, 77, 0, 30, 0xfc | (length_size - 1), 0xe1, 0, 3, 0x67, 77, 9, 1, 0, 2, 0x68, 5][..]].concat()).unwrap()
    }

    #[test]
    fn units_get_start_codes() {
        let header = header(4);
        assert_eq!(header.profile, 77);
        let sample = [0, 0, 0, 2, 0x65, 1, 0, 0, 0, 3, 0x65, 2, 3];
        // Not a key frame: only the lengths change, and what is encrypted stays where it was.
        let (out, parts) = header.with_start_codes(&sample, &[(5, 1), (5, 2)], false).unwrap();
        assert_eq!(out, [0, 0, 0, 1, 0x65, 1, 0, 0, 0, 1, 0x65, 2, 3]);
        assert_eq!(parts, [(5, 1), (5, 2)]);
        // A key frame: the parameter sets before it, in the clear.
        let sets = [0, 0, 0, 1, 0x67, 77, 9, 0, 0, 0, 1, 0x68, 5];
        let (out, parts) = header.with_start_codes(&sample, &[(5, 1), (5, 2)], true).unwrap();
        assert_eq!(out[..13], sets);
        assert_eq!(out[13..], [0, 0, 0, 1, 0x65, 1, 0, 0, 0, 1, 0x65, 2, 3]);
        assert_eq!(parts, [(18, 1), (5, 2)]);
        assert_eq!(parts.iter().map(|(clear, encrypted)| clear + encrypted).sum::<u32>() as usize, out.len());
        // After a delimiter.
        let (out, parts) = header.with_start_codes(&[0, 0, 0, 2, 9, 0x10, 0, 0, 0, 1, 0x65], &[(11, 0)], true).unwrap();
        assert_eq!(out[..6], [0, 0, 0, 1, 9, 0x10]);
        assert_eq!(out[6..19], sets);
        assert_eq!(parts, [(24, 0)]);
        // Not encrypted at all.
        assert_eq!(header.with_start_codes(&sample, &[], false).unwrap().1, []);
    }

    #[test]
    fn short_lengths_grow() {
        let (out, parts) = header(2).with_start_codes(&[0, 2, 0x41, 1, 0, 3, 0x41, 2, 3], &[(3, 1), (3, 2)], false).unwrap();
        assert_eq!(out, [0, 0, 0, 1, 0x41, 1, 0, 0, 0, 1, 0x41, 2, 3]);
        assert_eq!(parts, [(5, 1), (5, 2)]);
    }

    #[test]
    fn what_is_no_sample_is_refused() {
        let header = header(4);
        assert_eq!(header.with_start_codes(&[0, 0, 0, 9, 1], &[], false), None);
        assert_eq!(header.with_start_codes(&[0, 0], &[], false), None);
        assert_eq!(header.with_start_codes(&[0xff, 0xff, 0xff, 0xff, 1], &[], false), None);
        // A length among what is encrypted cannot be read.
        assert_eq!(header.with_start_codes(&[0, 0, 0, 1, 5, 0, 0, 0, 1, 5], &[(4, 6)], false), None);
        assert_eq!(Header::read(&[1, 77, 0, 30, 0xff, 0xe1, 0, 9, 1]), None);
        assert_eq!(Header::read(&[]), None);
    }

    /// (Put together bit by bit, and one of x264's: high profile, 720x576, a point 64 to 45, BT.470.)
    #[test]
    fn what_the_sequence_set_says() {
        // Main profile, 960x400, a point 4 to 3 (code 14), BT.709.
        let mut bits: Vec<u8> = Vec::new();
        let mut put = |value: u32, count: usize| (0..count).rev().for_each(|bit| bits.push((value >> bit & 1) as u8));
        put(0x4d001e, 24);
        // id 0, frame numbers, order type 2, one reference, no gaps.
        [(1, 1), (1, 1), (0b011, 3), (0b010, 3), (0, 1)].iter().for_each(|(value, count)| put(*value, *count));
        // 60 by 25 blocks (as Exp-Golomb 59 and 24), frames only, direct, no cropping.
        [(60, 11), (25, 9), (1, 1), (1, 1), (0, 1)].iter().for_each(|(value, count)| put(*value, *count));
        // Its words on the pictures: shape 14; no overscan; colours in the short range, 1 1 1.
        [(1, 1), (1, 1), (14, 8), (0, 1), (1, 1), (5, 3), (0, 1), (1, 1), (1, 8), (1, 8), (1, 8), (1, 1)].iter().for_each(|(value, count)| put(*value, *count));
        let mut unit = vec![0x67];
        unit.extend(bits.chunks(8).map(|byte| byte.iter().enumerate().fold(0, |value, (at, bit)| value | bit << (7 - at))));
        // (As written in a stream: 0 0 1 gets a 3 before the 1.)
        let mut written: Vec<u8> = Vec::new();
        for byte in unit {
            if byte <= 3 && written.ends_with(&[0, 0]) {
                written.push(3);
            }
            written.push(byte);
        }
        let said = read_sequence(&written).unwrap();
        assert_eq!(said, Pictures { shape: Some((4, 3)), colours: Some((false, 1, 1, 1)) });
        let x264 = "6764001eacd940b4126ffc010000b5a828282a000003000200000300641e2c5b2c";
        let x264: Vec<u8> = (0..x264.len() / 2).map(|at| u8::from_str_radix(&x264[2 * at..2 * at + 2], 16).unwrap()).collect();
        assert_eq!(read_sequence(&x264), Some(Pictures { shape: Some((64, 45)), colours: Some((false, 5, 5, 5)) }));
        assert_eq!(read_sequence(&written[..6]), None);
        assert_eq!(read_sequence(&[]), None);
    }
}
