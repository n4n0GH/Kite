//! Pictures cut into packets, and put together again (RFC 7741 for VP8, RFC 9628 for VP9,
//! RFC 6184 for H.264, and AV1's own). A whole picture lies between the two, so that a page can
//! be given it on its way (`transform`); what it is like is read before that, for afterwards
//! nobody but the page may be able to read it. (Sound needs none of this: a packet is a piece.)
//!
//! What comes from the other side is never trusted: anything can be in it.

use std::collections::{BTreeMap, VecDeque};

/// How much a packet holds at most.
pub const MOST: usize = 1160;
/// More than any picture is: what comes in ever more packets without an end is let go.
const TOO_MUCH: usize = 16 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Packing {
    Vp8,
    Vp9,
    H264,
    Av1,
}

impl Packing {
    pub fn of(name: &str) -> Option<Self> {
        Some(match name {
            "VP8" => Self::Vp8,
            "VP9" => Self::Vp9,
            "H264" => Self::H264,
            "AV1" => Self::Av1,
            _ => return None,
        })
    }
}

/// What can be said of a picture without unpacking it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Look {
    /// It leans on no other.
    pub whole: bool,
    /// (0 where it doesn't say.)
    pub width: u16,
    pub height: u16,
}

/// What a picture as it comes from the encoder is like.
pub fn look_at(packing: Packing, data: &[u8]) -> Look {
    match packing {
        Packing::Vp8 => look_at_vp8(data),
        Packing::Vp9 => look_at_vp9(data),
        Packing::H264 => {
            let mut look = Look::default();
            for unit in units(data) {
                look_at_unit(unit, &mut look);
            }
            look
        }
        Packing::Av1 => {
            let mut look = Look::default();
            for unit in av1_units(data).unwrap_or_default() {
                if let (Some(1), Some((width, height))) = (unit.first().map(|h| h >> 3 & 15), av1_size(unit)) {
                    look = Look { whole: true, width, height };
                }
            }
            look
        }
    }
}

fn look_at_vp8(data: &[u8]) -> Look {
    match data {
        [first, _, _, 0x9d, 0x01, 0x2a, w0, w1, h0, h1, ..] if first & 1 == 0 => {
            Look { whole: true, width: u16::from_le_bytes([*w0, *w1]) & 0x3fff, height: u16::from_le_bytes([*h0, *h1]) & 0x3fff }
        }
        [first, ..] => Look { whole: first & 1 == 0, ..Look::default() },
        [] => Look::default(),
    }
}

fn look_at_vp9(data: &[u8]) -> Look {
    let read = || {
        let mut bits = Bits { data, at: 0 };
        if bits.take(2)? != 2 {
            return None;
        }
        let profile = bits.take(1)? | bits.take(1)? << 1;
        if (profile == 3 && bits.take(1)? != 0) || bits.take(1)? == 1 {
            return None;
        }
        // (Which kind it is, whether it is shown, whether it mends itself.)
        if bits.take(3)? & 4 != 0 || bits.take(24)? != 0x49_83_42 {
            return None;
        }
        if profile >= 2 {
            bits.take(1)?;
        }
        match bits.take(3)? {
            7 if profile & 1 == 1 => bits.take(1)?,
            7 => 0,
            _ if profile & 1 == 1 => bits.take(4)?,
            _ => bits.take(1)?,
        };
        let (width, height) = (bits.take(16)?, bits.take(16)?);
        Some(Look { whole: true, width: (width as u16).saturating_add(1), height: (height as u16).saturating_add(1) })
    };
    read().unwrap_or_default()
}

/// H.264: a picture that starts anew says so, and its size stands in what comes before it.
fn look_at_unit(unit: &[u8], look: &mut Look) {
    match unit.first().map(|h| h & 31) {
        Some(5) => look.whole = true,
        Some(7) => {
            if let Some((width, height)) = h264_size(&unit[1..]) {
                (look.width, look.height) = (width, height);
            }
        }
        _ => {}
    }
}

struct Bits<'a> {
    data: &'a [u8],
    at: usize,
}

impl Bits<'_> {
    fn take(&mut self, count: u32) -> Option<u32> {
        let mut value = 0u32;
        for _ in 0..count {
            let byte = *self.data.get(self.at / 8)?;
            value = value << 1 | (byte >> (7 - self.at % 8) & 1) as u32;
            self.at += 1;
        }
        Some(value)
    }
    /// A number written with as many noughts before it as it has digits after its first.
    fn golomb(&mut self) -> Option<u32> {
        let mut noughts = 0;
        while self.take(1)? == 0 {
            noughts += 1;
            if noughts > 31 {
                return None;
            }
        }
        Some((1u32 << noughts) - 1 + self.take(noughts)?)
    }
}

/// The size a sequence parameter set gives.
fn h264_size(set: &[u8]) -> Option<(u16, u16)> {
    // (Without the bytes that are only there so that nothing looks like the start of a unit.)
    let mut plain = Vec::with_capacity(set.len().min(256));
    for (at, byte) in set.iter().take(256).enumerate() {
        if !(*byte == 3 && at >= 2 && set[at - 1] == 0 && set[at - 2] == 0) {
            plain.push(*byte);
        }
    }
    let mut bits = Bits { data: &plain, at: 0 };
    let profile = bits.take(8)?;
    bits.take(16)?;
    bits.golomb()?;
    let mut chroma = 1;
    if matches!(profile, 100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128 | 138 | 139 | 134 | 135) {
        chroma = bits.golomb()?;
        if chroma == 3 {
            bits.take(1)?;
        }
        bits.golomb()?;
        bits.golomb()?;
        bits.take(1)?;
        if bits.take(1)? == 1 {
            for list in 0..if chroma == 3 { 12 } else { 8 } {
                if bits.take(1)? == 0 {
                    continue;
                }
                let (mut last, mut next) = (8i64, 8i64);
                for _ in 0..if list < 6 { 16 } else { 64 } {
                    if next != 0 {
                        let coded = bits.golomb()? as i64;
                        let change = if coded & 1 == 1 { (coded + 1) / 2 } else { -(coded / 2) };
                        next = (last + change).rem_euclid(256);
                    }
                    last = if next == 0 { last } else { next };
                }
            }
        }
    }
    bits.golomb()?;
    match bits.golomb()? {
        0 => drop(bits.golomb()?),
        1 => {
            bits.take(1)?;
            bits.golomb()?;
            bits.golomb()?;
            for _ in 0..bits.golomb()?.min(255) {
                bits.golomb()?;
            }
        }
        _ => {}
    }
    bits.golomb()?;
    bits.take(1)?;
    let (across, down) = (bits.golomb()?.checked_add(1)?, bits.golomb()?.checked_add(1)?);
    let fields = 2 - bits.take(1)?;
    if fields == 2 {
        bits.take(1)?;
    }
    bits.take(1)?;
    let (mut width, mut height) = (across.checked_mul(16)?, down.checked_mul(16)?.checked_mul(fields)?);
    if bits.take(1)? == 1 {
        let (x, y) = match chroma {
            0 | 3 => (1, 1),
            2 => (2, 1),
            _ => (2, 2),
        };
        let (left, right, top, bottom) = (bits.golomb()?, bits.golomb()?, bits.golomb()?, bits.golomb()?);
        width = width.checked_sub(left.checked_add(right)?.checked_mul(x)?)?;
        height = height.checked_sub(top.checked_add(bottom)?.checked_mul(y)?.checked_mul(fields)?)?;
    }
    Some((width.try_into().ok()?, height.try_into().ok()?))
}

/// The units of an H.264 picture: what lies between their start codes.
fn units(data: &[u8]) -> Vec<&[u8]> {
    let mut starts = Vec::new();
    let mut at = 0;
    while at + 3 <= data.len() {
        if data[at..].starts_with(&[0, 0, 1]) {
            starts.push(at);
            at += 3;
        } else {
            at += 1;
        }
    }
    let ends = starts.iter().skip(1).copied().chain([data.len()]);
    let without_noughts = |unit: &'_ [u8]| unit.len() - unit.iter().rev().take_while(|b| **b == 0).count();
    let parts = starts.iter().zip(ends).map(|(start, end)| &data[start + 3..end]);
    parts.map(|unit| &unit[..without_noughts(unit)]).filter(|unit| !unit.is_empty()).collect()
}

fn read_leb(data: &[u8]) -> Option<(usize, usize)> {
    let mut value = 0u64;
    for (at, byte) in data.iter().take(8).enumerate() {
        value |= ((byte & 127) as u64) << (at * 7);
        if byte & 128 == 0 {
            return (value <= u32::MAX as u64).then_some((value as usize, at + 1));
        }
    }
    None
}

fn write_leb(mut value: usize, out: &mut Vec<u8>) {
    while value > 127 {
        out.push(value as u8 | 128);
        value >>= 7;
    }
    out.push(value as u8);
}

/// The units (OBUs) of an AV1 picture, each with its header. None if they aren't in order: the
/// page has made something else of it.
fn av1_units(mut data: &[u8]) -> Option<Vec<&[u8]>> {
    let mut units = Vec::new();
    while let Some(first) = data.first() {
        if first & 0x81 != 0 {
            return None;
        }
        let head = 1 + (first >> 2 & 1) as usize;
        if first & 2 == 0 {
            // (Without a size: it is the last.)
            data.get(..head)?;
            units.push(data);
            break;
        }
        let (size, count) = read_leb(data.get(head..)?)?;
        let end = head.checked_add(count)?.checked_add(size)?;
        units.push(data.get(..end)?);
        data = &data[end..];
    }
    Some(units)
}

/// The largest size of picture an AV1 sequence header speaks of.
fn av1_size(unit: &[u8]) -> Option<(u16, u16)> {
    let first = *unit.first()?;
    let mut at = 1 + (first >> 2 & 1) as usize;
    if first & 2 != 0 {
        at += read_leb(unit.get(at..)?)?.1;
    }
    let mut bits = Bits { data: unit.get(at..)?, at: 0 };
    bits.take(4)?;
    if bits.take(1)? == 1 {
        bits.take(5)?;
    } else {
        let mut delay_bits = 0;
        let mut has_model = false;
        if bits.take(1)? == 1 {
            bits.take(32)?;
            bits.take(32)?;
            if bits.take(1)? == 1 {
                bits.golomb()?;
            }
            has_model = bits.take(1)? == 1;
            if has_model {
                delay_bits = bits.take(5)? + 1;
                bits.take(32)?;
                bits.take(10)?;
            }
        }
        let has_delay = bits.take(1)? == 1;
        for _ in 0..=bits.take(5)? {
            bits.take(12)?;
            if bits.take(5)? > 7 {
                bits.take(1)?;
            }
            if has_model && bits.take(1)? == 1 {
                bits.take(delay_bits)?;
                bits.take(delay_bits)?;
                bits.take(1)?;
            }
            if has_delay && bits.take(1)? == 1 {
                bits.take(4)?;
            }
        }
    }
    let (across, down) = (bits.take(4)? + 1, bits.take(4)? + 1);
    let (width, height) = (bits.take(across)? + 1, bits.take(down)? + 1);
    Some((width.try_into().ok()?, height.try_into().ok()?))
}

// ---- out ----

/// Cuts pictures.
pub struct Cutter {
    packing: Packing,
    picture: u16,
}

impl Cutter {
    pub fn new(packing: Packing) -> Self {
        Self { packing, picture: uuid::Uuid::new_v4().as_u128() as u16 & 0x7fff }
    }

    /// The number of the next picture. (It has one before the page gets it: should the page not
    /// give it back, the other side sees that one is missing.)
    pub fn number(&mut self) -> u16 {
        self.picture = self.picture + 1 & 0x7fff;
        self.picture
    }

    /// What `data` takes to send, packet by packet. What `look` says is from before a page had it.
    pub fn cut(&self, number: u16, look: Look, data: &[u8]) -> Vec<Vec<u8>> {
        let number = [0x80 | (number >> 8) as u8, number as u8];
        match self.packing {
            Packing::Vp8 => {
                let head = |first: bool, _| vec![0x80 | (first as u8) << 4, 0x80, number[0], number[1]];
                cut_evenly(data, MOST - 4, head)
            }
            Packing::Vp9 => {
                let head = |first: bool, last: bool| {
                    let tells = first && look.whole;
                    let mut head = vec![0x80 | (!look.whole as u8) << 6 | (first as u8) << 3 | (last as u8) << 2 | (tells as u8) << 1, number[0], number[1]];
                    if tells {
                        // (One layer, of this size, each picture leaning on the one before it.)
                        head.push(0b0001_1000);
                        head.extend(look.width.to_be_bytes());
                        head.extend(look.height.to_be_bytes());
                        head.extend([1, 0b0000_0100, 1]);
                    }
                    head
                };
                cut_evenly(data, MOST - 12, head)
            }
            Packing::H264 => cut_h264(data),
            Packing::Av1 => cut_av1(data, look.whole),
        }
    }
}

/// Into parts of the same size, more or less: a small last packet is as easily lost as a large one.
fn cut_evenly(data: &[u8], most: usize, head: impl Fn(bool, bool) -> Vec<u8>) -> Vec<Vec<u8>> {
    let count = data.len().div_ceil(most);
    (0..count)
        .map(|n| {
            let mut packet = head(n == 0, n + 1 == count);
            packet.extend_from_slice(&data[data.len() * n / count..data.len() * (n + 1) / count]);
            packet
        })
        .collect()
}

fn cut_h264(data: &[u8]) -> Vec<Vec<u8>> {
    let mut packets = Vec::new();
    let mut together: Vec<&[u8]> = Vec::new();
    let flush = |together: &mut Vec<&[u8]>, packets: &mut Vec<Vec<u8>>| {
        match together[..] {
            [] => {}
            [one] => packets.push(one.to_vec()),
            _ => {
                let importance = together.iter().map(|u| u[0] & 0x60).max().unwrap_or(0);
                let mut packet = vec![importance | 24];
                for unit in together.iter() {
                    packet.extend((unit.len() as u16).to_be_bytes());
                    packet.extend_from_slice(unit);
                }
                packets.push(packet);
            }
        }
        together.clear();
    };
    // (Not what only marks where a picture begins, nor what is there to fill.)
    for unit in units(data).into_iter().filter(|u| !matches!(u[0] & 31, 9 | 12)) {
        let size: usize = 1 + together.iter().map(|u| u.len() + 2).sum::<usize>() + unit.len() + 2;
        if size > MOST {
            flush(&mut together, &mut packets);
        }
        if unit.len() <= MOST {
            together.push(unit);
            continue;
        }
        let head = |first: bool, last: bool| vec![unit[0] & 0x60 | 28, (first as u8) << 7 | (last as u8) << 6 | unit[0] & 31];
        packets.extend(cut_evenly(&unit[1..], MOST - 2, head));
    }
    flush(&mut together, &mut packets);
    packets
}

fn cut_av1(data: &[u8], whole: bool) -> Vec<Vec<u8>> {
    let Some(units) = av1_units(data) else {
        log::debug!("What a page made of a picture is no AV1 any more: it can't be sent");
        return Vec::new();
    };
    // Each unit without its size: the packets say it. (Not those that a call has no use for.)
    let plain = units.iter().filter(|u| !matches!(u[0] >> 3 & 15, 2 | 8 | 15)).map(|u| {
        let head = 1 + (u[0] >> 2 & 1) as usize;
        let size = if u[0] & 2 != 0 { u.get(head..).and_then(read_leb).map_or(0, |(_, count)| count) } else { 0 };
        let mut unit = vec![u[0] & !2];
        unit.extend_from_slice(&u[1..head]);
        unit.extend_from_slice(&u[head + size..]);
        unit
    });
    let (mut packets, mut packet) = (Vec::new(), vec![0u8]);
    for unit in plain {
        let mut rest = &unit[..];
        while !rest.is_empty() {
            let mut room = MOST.saturating_sub(packet.len() + 2);
            if room < 8 {
                packets.push(std::mem::replace(&mut packet, vec![0]));
                room = MOST - 3;
            }
            let (part, later) = rest.split_at(room.min(rest.len()));
            write_leb(part.len(), &mut packet);
            packet.extend_from_slice(part);
            rest = later;
            if !rest.is_empty() {
                // It goes on in the next.
                packet[0] |= 0x40;
                packets.push(std::mem::replace(&mut packet, vec![0x80]));
            }
        }
    }
    if packet.len() > 1 {
        packets.push(packet);
    }
    if let Some(first) = packets.first_mut().filter(|_| whole) {
        first[0] |= 8;
    }
    packets
}

// ---- in ----

/// A picture that has come in one piece.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    pub data: Vec<u8>,
    pub look: Look,
    pub time: u32,
    /// Which layers it is of, where that is said.
    pub temporal: Option<u8>,
    pub spatial: Option<u8>,
}

/// What a packet says of the picture it is part of.
#[derive(Clone, Copy, Debug, Default)]
struct Said {
    first: bool,
    number: Option<(u16, u16)>,
    temporal: Option<u8>,
    spatial: Option<u8>,
    /// The number of the last picture of the lowest layer.
    lowest: Option<u8>,
    /// One may begin to look at the higher layer here.
    steps_up: bool,
    /// It leans on the pictures so many before it (where each says so itself).
    leans_on: Option<[u8; 3]>,
    whole: Option<bool>,
}

/// Puts pictures together again. It is given packets in their order; which are missing it sees by
/// their numbers.
pub struct Gatherer {
    packing: Packing,
    next: Option<u16>,
    time: Option<u32>,
    data: Vec<u8>,
    said: Said,
    look: Look,
    /// The packets of this picture so far are all there.
    good: bool,
    /// (H.264, AV1: where a unit that comes in parts begins.)
    part: Option<usize>,
    /// Nothing can be shown until a whole picture has come.
    pub waits: bool,
    /// Something is lost that a whole picture would mend: one should be asked for.
    pub asks: bool,
    /// Something is missing since the last picture that was good.
    gap: bool,
    last: Option<Said>,
    given: VecDeque<u16>,
}

impl Gatherer {
    pub fn new(packing: Packing) -> Self {
        Self {
            packing,
            next: None,
            time: None,
            data: Vec::new(),
            said: Said::default(),
            look: Look::default(),
            good: false,
            part: None,
            waits: true,
            asks: false,
            gap: false,
            last: None,
            given: VecDeque::new(),
        }
    }

    /// One more packet. The picture, if it was the last of one that can be shown.
    pub fn push(&mut self, sequence: u16, time: u32, marker: bool, payload: &[u8]) -> Option<Picture> {
        let follows = self.next.is_none_or(|next| next == sequence);
        self.next = Some(sequence.wrapping_add(1));
        if !follows {
            (self.gap, self.good) = (true, false);
        }
        if payload.is_empty() {
            // (Only there to fill the line, or what mends others.)
            return None;
        }
        let mut ready = None;
        if self.time != Some(time) {
            // (A picture whose last packet doesn't say that it is: the next one's first does.)
            if self.good && self.time.is_some() {
                ready = self.finish();
            }
            self.time = Some(time);
            self.data.clear();
            (self.said, self.look, self.part, self.good) = (Said::default(), Look::default(), None, true);
        }
        if self.good && self.add(payload).is_none() {
            self.good = false;
        }
        if self.data.len() > TOO_MUCH {
            self.good = false;
            self.data.clear();
        }
        if marker {
            if self.good {
                ready = self.finish().or(ready);
            } else {
                (self.gap, self.asks) = (true, true);
            }
            self.time = None;
            self.good = false;
        }
        ready
    }

    fn finish(&mut self) -> Option<Picture> {
        let data = std::mem::take(&mut self.data);
        self.good = false;
        if data.is_empty() || self.part.is_some() {
            self.gap = true;
            return None;
        }
        if self.packing == Packing::Vp8 || self.packing == Packing::Vp9 {
            self.look = look_at(self.packing, &data);
        }
        self.look.whole = self.said.whole.unwrap_or(self.look.whole);
        let (said, gap) = (self.said, std::mem::take(&mut self.gap));
        if self.look.whole {
            self.waits = false;
            self.given.clear();
        } else if self.waits || !self.stands(&said, gap)? {
            (self.waits, self.asks) = (true, true);
            return None;
        }
        if let Some((number, _)) = said.number {
            self.given.push_back(number);
            self.given.truncate(256);
            if self.given.len() > 128 {
                self.given.pop_front();
            }
        }
        self.last = Some(said);
        let time = self.time.unwrap_or(0);
        Some(Picture { data, look: self.look, time, temporal: said.temporal, spatial: said.spatial })
    }

    /// Whether what this picture leans on has been given. (None: it is of a layer that can be left
    /// out, and is.)
    fn stands(&self, said: &Said, gap: bool) -> Option<bool> {
        let (Some((number, turn)), Some(Said { number: Some((last, _)), lowest, .. })) = (said.number, self.last) else {
            return Some(!gap);
        };
        let follows = last.wrapping_add(1) & (turn - 1) == number;
        if let Some(leans_on) = said.leans_on {
            let all = leans_on.iter().filter(|n| **n > 0).all(|n| self.given.contains(&(number.wrapping_sub(*n as u16) & (turn - 1))));
            // (A higher layer that lost its hold is no reason to start over.)
            return if all || said.temporal.unwrap_or(0) == 0 { Some(all) } else { None };
        }
        let (Some(temporal), Some(now), Some(before)) = (said.temporal, said.lowest, lowest) else {
            return Some(follows);
        };
        if temporal == 0 {
            return Some(now == before.wrapping_add(1) || (now == before && follows));
        }
        match now == before && (follows || said.steps_up) {
            true => Some(true),
            false if now == before => None,
            false => Some(false),
        }
    }

    /// Takes a packet's part. None: it is not in order.
    fn add(&mut self, payload: &[u8]) -> Option<()> {
        match self.packing {
            Packing::Vp8 => self.add_vp8(payload),
            Packing::Vp9 => self.add_vp9(payload),
            Packing::H264 => self.add_h264(payload),
            Packing::Av1 => self.add_av1(payload),
        }
    }

    fn add_vp8(&mut self, payload: &[u8]) -> Option<()> {
        let (said, part) = read_vp8(payload)?;
        self.join(said, part)
    }

    fn add_vp9(&mut self, payload: &[u8]) -> Option<()> {
        let (said, part) = read_vp9(payload)?;
        self.join(said, part)
    }

    fn join(&mut self, said: Said, part: &[u8]) -> Option<()> {
        if self.data.is_empty() {
            if !said.first {
                return None;
            }
            self.said = said;
        } else if let Some(spatial) = said.spatial {
            self.said.spatial = Some(spatial);
        }
        self.data.extend_from_slice(part);
        Some(())
    }

    fn unit(&mut self, unit: &[u8]) {
        look_at_unit(unit, &mut self.look);
        self.data.extend([0, 0, 0, 1]);
        self.data.extend_from_slice(unit);
    }

    fn add_h264(&mut self, payload: &[u8]) -> Option<()> {
        let first = *payload.first()?;
        let kind = first & 31;
        if kind != 28 && self.part.is_some() {
            return None;
        }
        match kind {
            1..=23 => self.unit(payload),
            24 => {
                let mut rest = &payload[1..];
                while !rest.is_empty() {
                    let size = u16::from_be_bytes([*rest.first()?, *rest.get(1)?]) as usize;
                    let unit = rest.get(2..2 + size).filter(|u| !u.is_empty())?;
                    self.unit(unit);
                    rest = &rest[2 + size..];
                }
            }
            28 => {
                let place = *payload.get(1)?;
                match (place & 0x80 != 0, self.part) {
                    (true, None) => {
                        self.part = Some(self.data.len());
                        self.data.extend([0, 0, 0, 1, first & 0xe0 | place & 31]);
                    }
                    (false, Some(_)) => {}
                    _ => return None,
                }
                self.data.extend_from_slice(&payload[2..]);
                if place & 0x40 != 0 {
                    let start = self.part.take()?;
                    let mut look = self.look;
                    look_at_unit(self.data.get(start + 4..)?, &mut look);
                    self.look = look;
                }
            }
            _ => return None,
        }
        Some(())
    }

    fn add_av1(&mut self, payload: &[u8]) -> Option<()> {
        let (head, mut rest) = payload.split_first()?;
        let count = (head >> 4 & 3) as usize;
        let mut goes_on = head & 0x80 != 0;
        if goes_on != self.part.is_some() {
            return None;
        }
        let mut n = 0;
        while !rest.is_empty() {
            n += 1;
            let part = if count > 0 && n == count {
                std::mem::take(&mut rest)
            } else {
                let (size, length) = read_leb(rest)?;
                let part = rest.get(length..length.checked_add(size)?)?;
                rest = &rest[length + size..];
                part
            };
            // (Its size, which has to stand before it, is known only once it is all there.)
            let start = if std::mem::take(&mut goes_on) { self.part.take()? } else { self.data.len() };
            self.data.extend_from_slice(part);
            if rest.is_empty() && head & 0x40 != 0 {
                self.part = Some(start);
            } else if self.data.len() > start {
                self.close_av1(start)?;
            }
        }
        Some(())
    }

    /// Gives a unit its size.
    fn close_av1(&mut self, start: usize) -> Option<()> {
        let unit = self.data.split_off(start);
        let first = *unit.first()?;
        if first >> 3 & 15 == 1 {
            self.look.whole = true;
            if let Some((width, height)) = av1_size(&unit) {
                (self.look.width, self.look.height) = (width, height);
            }
        }
        if first & 2 != 0 {
            self.data.extend(unit);
            return Some(());
        }
        let head = 1 + (first >> 2 & 1) as usize;
        self.data.push(first | 2);
        self.data.extend_from_slice(unit.get(1..head)?);
        write_leb(unit.len() - head, &mut self.data);
        self.data.extend_from_slice(&unit[head..]);
        Some(())
    }
}

// ---- what stands before a part of a picture ----

fn read_vp8(payload: &[u8]) -> Option<(Said, &[u8])> {
    let mut read = payload.iter();
    let first = *read.next()?;
    let mut said = Said { first: first & 0x10 != 0 && first & 7 == 0, ..Said::default() };
    if first & 0x80 != 0 {
        let has = *read.next()?;
        if has & 0x80 != 0 {
            said.number = Some(number(&mut read)?);
        }
        if has & 0x40 != 0 {
            said.lowest = Some(*read.next()?);
        }
        if has & 0x30 != 0 {
            let layer = *read.next()?;
            if has & 0x20 != 0 {
                (said.temporal, said.steps_up) = (Some(layer >> 6), layer & 0x20 != 0);
            }
        }
    }
    Some((said, read.as_slice()))
}

fn read_vp9(payload: &[u8]) -> Option<(Said, &[u8])> {
    let mut read = payload.iter();
    let first = *read.next()?;
    let has = |bit: u8| first & bit != 0;
    let mut said = Said { first: has(8), whole: Some(!has(0x40)), ..Said::default() };
    if has(0x80) {
        said.number = Some(number(&mut read)?);
    }
    if has(0x20) {
        let layer = *read.next()?;
        (said.temporal, said.steps_up, said.spatial) = (Some(layer >> 5), layer & 0x10 != 0, Some(layer >> 1 & 7));
        if !has(0x10) {
            said.lowest = Some(*read.next()?);
        }
    }
    if has(0x10) && has(0x40) {
        let mut leans_on = [0; 3];
        for (at, slot) in leans_on.iter_mut().enumerate() {
            let one = *read.next()?;
            *slot = one >> 1;
            if one & 1 == 0 {
                break;
            }
            if at == 2 {
                return None;
            }
        }
        said.leans_on = Some(leans_on);
    }
    if has(2) {
        let shape = *read.next()?;
        if shape & 0x10 != 0 {
            for _ in 0..((shape >> 5) as usize + 1) * 4 {
                read.next()?;
            }
        }
        if shape & 8 != 0 {
            for _ in 0..*read.next()? {
                for _ in 0..(*read.next()? >> 2 & 3) {
                    read.next()?;
                }
            }
        }
    }
    Some((said, read.as_slice()))
}

/// (Several layers of one picture come one after another: what the first says of it holds.)
/// Finds numbers that are missing and that no picture misses. What mends others (`ulpfec`) has its
/// place in the order, but isn't sent again when it is lost: waiting for it held up all pictures
/// from there on. Where the pictures have numbers too (VP9, and Firefox's VP8), those tell. Chromium's VP8
/// has none: there it is the time from one picture to the next, with no room for another between.
pub struct Between {
    packing: Packing,
    /// What has come, by its number; nothing for what isn't part of a picture.
    came: BTreeMap<u64, Option<Edge>>,
    /// Whether anything that mends has come.
    mends: bool,
    /// The last times from one picture to the next, where nothing was missing between them.
    steps: VecDeque<u32>,
}

#[derive(Clone, Copy)]
struct Edge {
    number: Option<(u16, u16)>,
    begins: bool,
    ends: bool,
    time: u32,
}

impl Between {
    pub fn new(packing: Packing) -> Self {
        Self { packing, came: BTreeMap::new(), mends: false, steps: VecDeque::new() }
    }

    /// One more packet. The numbers that needn't be waited for any more.
    pub fn push(&mut self, sequence: u64, time: u32, marker: bool, payload: &[u8]) -> Vec<u64> {
        /// (Further apart than this is no hole but a line that was cut.)
        const FAR: usize = 64;
        let said = match self.packing {
            _ if payload.is_empty() => None,
            Packing::Vp8 => read_vp8(payload),
            Packing::Vp9 => read_vp9(payload),
            _ => return Vec::new(),
        };
        let said = said.map(|(said, _)| said).unwrap_or_default();
        let edge = (!payload.is_empty()).then_some(Edge { number: said.number, begins: said.first, ends: marker, time });
        self.mends |= payload.is_empty();
        if self.came.insert(sequence, edge).is_some() {
            return Vec::new();
        }
        while self.came.len() > 512 {
            self.came.pop_first();
        }
        let Some(this) = edge.map(|edge| (sequence, edge)) else { return Vec::new() };
        let part = |(at, edge): (&u64, &Option<Edge>)| edge.map(|edge| (*at, edge));
        let before = self.came.range(..sequence).rev().take(FAR).find_map(part);
        let after = self.came.range(sequence.saturating_add(1)..).take(FAR).find_map(part);
        let mut nothing = Vec::new();
        for ((from, one), (to, next)) in [before.zip(Some(this)), Some(this).zip(after)].into_iter().flatten() {
            if !one.ends || !next.begins || to - from > FAR as u64 {
                continue;
            }
            let missing: Vec<u64> = (from + 1..to).filter(|n| !self.came.contains_key(n)).collect();
            let step = next.time.wrapping_sub(one.time);
            if missing.is_empty() {
                self.steps.push_back(step);
                if self.steps.len() > 32 {
                    self.steps.pop_front();
                }
                continue;
            }
            let follows = match (one.number, next.number) {
                (Some((one, turn)), Some((next, same))) => turn == same && one.wrapping_add(1) & (turn - 1) == next,
                (None, None) => {
                    let shortest = self.steps.iter().min().copied().unwrap_or(0) as u64;
                    self.mends && self.steps.len() >= 8 && step as u64 * 2 < shortest * 3
                }
                _ => false,
            };
            if follows {
                nothing.extend(missing);
            }
        }
        self.came.extend(nothing.iter().map(|n| (*n, None)));
        nothing
    }
}

/// A picture's number, and at how many it begins again.
fn number(read: &mut std::slice::Iter<'_, u8>) -> Option<(u16, u16)> {
    let first = *read.next()?;
    if first & 0x80 == 0 {
        return Some((first as u16, 0x80));
    }
    Some(((first as u16 & 0x7f) << 8 | *read.next()? as u16, 0x8000))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Something with every byte in it, that is no start of anything.
    fn stuff(length: usize) -> Vec<u8> {
        (0..length).map(|n| (n % 251) as u8 | 1).collect()
    }

    fn vp8(whole: bool, length: usize) -> Vec<u8> {
        let mut data = stuff(length);
        data[..10].copy_from_slice(&[!whole as u8, 0, 0, 0x9d, 1, 0x2a, 0x80, 2, 0xe0, 1]);
        data
    }

    fn vp9(whole: bool, length: usize) -> Vec<u8> {
        let mut data = stuff(length);
        // Marker 2, profile 0, not one seen before, its kind, shown; then the sync code, BT.601, 640 by 480.
        data[..10].copy_from_slice(if whole { &[0x82, 0x49, 0x83, 0x42, 0x20, 0x27, 0xf0, 0x1d, 0xf0, 0] } else { &[0x86, 0, 0, 0, 0, 0, 0, 0, 0, 0] });
        data
    }

    fn h264(whole: bool, length: usize) -> Vec<u8> {
        let mut data = Vec::new();
        if whole {
            // 640 by 480, as openh264 writes it.
            data.extend([0, 0, 0, 1, 0x67, 0x42, 0xc0, 0x1f, 0x8c, 0x8d, 0x40, 0x50, 0x1e, 0xd0, 0x0f, 0x08, 0x84, 0x6a]);
            data.extend([0, 0, 0, 1, 0x68, 0xce, 0x3c, 0x80]);
            data[25] = 0x81;
        }
        data.extend([0, 0, 0, 1, if whole { 0x65 } else { 0x41 }]);
        data.extend(stuff(length));
        data
    }

    fn av1(whole: bool, length: usize) -> Vec<u8> {
        let mut data = vec![0x12, 0];
        if whole {
            // A sequence header, of 640 by 480.
            data.extend([0x0a, 0x0b, 0, 0, 0, 0x24, 0xc4, 0xff, 0xdf, 0x3f, 0xfe, 0xcc, 0x02]);
        }
        data.push(0x32);
        write_leb(length, &mut data);
        data.extend(stuff(length));
        data
    }

    type Make = fn(bool, usize) -> Vec<u8>;
    const ALL: [(Packing, Make); 4] = [(Packing::Vp8, vp8), (Packing::Vp9, vp9), (Packing::H264, h264), (Packing::Av1, av1)];

    /// (AV1: without what a call has no use for.)
    fn as_sent(packing: Packing, data: &[u8]) -> Vec<u8> {
        if packing == Packing::Av1 {
            data[2..].to_vec()
        } else {
            data.to_vec()
        }
    }

    struct Line {
        cutter: Cutter,
        gatherer: Gatherer,
        sequence: u16,
        time: u32,
    }
    impl Line {
        fn new(packing: Packing) -> Self {
            Self { cutter: Cutter::new(packing), gatherer: Gatherer::new(packing), sequence: 65_530, time: u32::MAX - 5000 }
        }
        fn send(&mut self, data: &[u8], loses: impl Fn(usize) -> bool) -> Option<Picture> {
            let number = self.cutter.number();
            let packets = self.cutter.cut(number, look_at(self.cutter.packing, data), data);
            assert!(packets.iter().all(|p| p.len() <= MOST));
            self.time = self.time.wrapping_add(3000);
            let (mut got, count) = (None, packets.len());
            for (n, packet) in packets.iter().enumerate() {
                self.sequence = self.sequence.wrapping_add(1);
                if !loses(n) {
                    got = self.gatherer.push(self.sequence, self.time, n + 1 == count, packet).or(got);
                }
            }
            got
        }
    }

    #[test]
    fn there_and_back() {
        for (packing, make) in ALL {
            let mut line = Line::new(packing);
            for (n, length) in [5000, 20, 1155, 1156, 1157, 1158, 1160, 1161, 2320, 100_000, 11].into_iter().enumerate() {
                let data = make(n == 0 || n == 5, length);
                let got = line.send(&data, |_| false).unwrap_or_else(|| panic!("{packing:?} {length}"));
                assert_eq!(got.data, as_sent(packing, &data), "{packing:?} {length}");
                assert_eq!(got.look.whole, n == 0 || n == 5, "{packing:?} {length}");
                if got.look.whole {
                    assert_eq!((got.look.width, got.look.height), (640, 480), "{packing:?}");
                }
                assert_eq!(got.time, line.time);
            }
        }
    }

    #[test]
    fn what_is_lost() {
        for (packing, make) in ALL {
            let mut line = Line::new(packing);
            assert_eq!(line.send(&make(false, 3000), |_| false), None, "{packing:?}: nothing to begin with");
            assert!(line.send(&make(true, 3000), |_| false).is_some());
            for gone in 0..3 {
                assert!(line.send(&make(false, 3000), |_| false).is_some());
                assert_eq!(line.send(&make(false, 3000), |n| n == gone), None);
                assert_eq!(line.send(&make(false, 3000), |_| false), None, "{packing:?}: it leans on what is lost");
                assert!(line.gatherer.waits);
                assert!(line.send(&make(true, 3000), |_| false).is_some(), "{packing:?}");
                assert!(!line.gatherer.waits);
            }
            // One that is gone altogether.
            assert_eq!(line.send(&make(false, 50), |_| true), None);
            assert_eq!(line.send(&make(false, 50), |_| false), None);
        }
        // What only fills the line may be lost, where pictures have numbers.
        let mut line = Line::new(Packing::Vp8);
        assert!(line.send(&vp8(true, 3000), |_| false).is_some());
        line.sequence = line.sequence.wrapping_add(4);
        assert!(line.send(&vp8(false, 3000), |_| false).is_some());
        // And one the other side's page never gave back is missed, too.
        line.cutter.number();
        assert_eq!(line.send(&vp8(false, 3000), |_| false), None);
    }

    #[test]
    fn what_no_picture_misses() {
        const NOTHING: [u64; 0] = [];
        // Picture n in VP8, its first or a later packet.
        let part = |n: u16, first: bool| vec![if first { 0x90 } else { 0x80 }, 0x80, 0x80 | (n >> 8) as u8, n as u8, 1, 2, 3];
        let mut between = Between::new(Packing::Vp8);
        let mut come = |sequence, n: u16, first, marker| between.push(sequence, 0, marker, &part(n, first));
        // Picture 7 in two packets, then two that mend and are lost, then picture 8.
        assert_eq!(come(100, 7, true, false), NOTHING);
        assert_eq!(come(101, 7, false, true), NOTHING);
        assert_eq!(come(104, 8, true, false), [102, 103]);
        // The middle of picture 8 is missing, and its end comes too late: only then can it be told.
        assert_eq!(come(108, 9, true, true), NOTHING);
        assert_eq!(come(106, 8, false, true), [107]);
        // Told once.
        assert_eq!(come(106, 8, false, true), NOTHING);
        // Picture 10 is missing altogether.
        assert_eq!(come(110, 11, true, true), NOTHING);
        // One that mends has come, one hasn't.
        assert_eq!(between.push(111, 0, false, &[]), NOTHING);
        assert_eq!(between.push(113, 0, true, &part(12, true)), [112]);
        // The numbers of pictures turn over.
        assert_eq!(between.push(200, 0, true, &part(0x7fff, true)), NOTHING);
        assert_eq!(between.push(202, 0, true, &part(0, true)), [201]);
        // Any nonsense.
        assert_eq!(between.push(u64::MAX, 0, true, &[0xff]), NOTHING);
        assert_eq!(between.push(0, 0, true, &[0x90, 0x80]), NOTHING);
    }

    #[test]
    fn what_no_picture_misses_by_the_time() {
        const NOTHING: [u64; 0] = [];
        let mut between = Between::new(Packing::Vp8);
        // Pictures of one packet without numbers, about 30 a second; their time turns over on the way.
        let time = |n: u32| (n * 3000 + n % 3 * 90).wrapping_sub(20_000);
        for n in 0..12 {
            assert_eq!(between.push(n as u64, time(n), true, &[0x10, 1, 2]), NOTHING);
        }
        // Nothing that mends has come yet: it can only be a picture.
        assert_eq!(between.push(13, time(12), true, &[0x10, 1, 2]), NOTHING);
        assert_eq!(between.push(14, time(12), false, &[]), NOTHING);
        // One that mends is lost: there is no room for a picture.
        assert_eq!(between.push(16, time(13), true, &[0x10, 1, 2]), [15]);
        // A picture is lost, and one that is a part of the next.
        assert_eq!(between.push(18, time(15), true, &[0x10, 1, 2]), NOTHING);
        assert_eq!(between.push(20, time(16), true, &[0x00, 1, 2]), NOTHING);
    }

    #[test]
    fn layers() {
        let mut gatherer = Gatherer::new(Packing::Vp8);
        let mut sequence = 0;
        let mut push = |number: u8, lowest: u8, temporal: u8, up: bool, whole: bool| {
            sequence += 1;
            let mut packet = vec![0x90, 0xe0, number, lowest, temporal << 6 | (up as u8) << 5];
            packet.extend(vp8(whole, 40));
            gatherer.push(sequence, number as u32 * 3000, true, &packet).map(|p| p.temporal)
        };
        assert_eq!(push(1, 1, 0, false, true), Some(Some(0)));
        assert_eq!(push(2, 1, 1, true, false), Some(Some(1)));
        assert_eq!(push(3, 2, 0, false, false), Some(Some(0)));
        // A server left out number 4: number 5 needs it not, 6 leans on 5, 8 on 7 that is missing.
        assert_eq!(push(5, 3, 0, false, false), Some(Some(0)));
        assert_eq!(push(6, 3, 1, false, false), Some(Some(1)));
        assert_eq!(push(8, 3, 1, false, false), None);
        assert_eq!(push(9, 4, 0, false, false), Some(Some(0)));
        // The lowest is missing: it is over until a whole one comes.
        assert_eq!(push(11, 6, 0, false, false), None);
        assert_eq!(push(12, 7, 0, false, false), None);
        assert_eq!(push(13, 8, 0, false, true), Some(Some(0)));
    }

    #[test]
    fn anything_at_all() {
        // Nothing the other side sends may end the page.
        let mut state = 1u64;
        let mut next = move || {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (state >> 33) as u32
        };
        for (packing, make) in ALL {
            let mut gatherer = Gatherer::new(packing);
            let cutter = Cutter::new(packing);
            for n in 0..60_000u32 {
                let mut packet = if n % 3 == 0 {
                    let packets = cutter.cut(n as u16, Look { whole: n % 2 == 0, width: 9, height: 9 }, &make(n % 2 == 0, 12 + next() as usize % 1500));
                    packets[next() as usize % packets.len()].clone()
                } else {
                    (0..next() % 40).map(|_| next() as u8).collect()
                };
                for _ in 0..next() % 4 {
                    let at = next() as usize % packet.len().max(1);
                    if let Some(byte) = packet.get_mut(at) {
                        *byte = next() as u8;
                    }
                }
                gatherer.push((n + (next() % 40 == 0) as u32) as u16, n / 4, next() % 4 == 0, &packet);
                look_at(packing, &packet);
                cutter.cut(1, Look::default(), &packet);
            }
        }
    }
}
