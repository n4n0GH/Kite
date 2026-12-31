//! Init data: what a page hands to `generateRequest`, and what kweb finds in media for the
//! `encrypted` event. "cenc" is `pssh` boxes, "keyids" a JSON list of key ids, "webm" one key id.

use crate::header::MediaHeader;
use crate::KeyId;

/// Why init data cannot be used: an empty one, one that is not what its type says, or a type
/// that is not known.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    Empty,
    Malformed,
    UnknownType,
}

/// The key ids that init data names, for Clear Key: of "cenc", those of the "common" `pssh`
/// boxes (version 1); every one, once, in their order.
pub fn key_ids(kind: &str, data: &[u8]) -> Result<Vec<KeyId>, Refusal> {
    if data.is_empty() {
        return Err(Refusal::Empty);
    }
    // (The standard's limit, against a page that sends a great deal.)
    if data.len() > 64 * 1024 {
        return Err(Refusal::Malformed);
    }
    let mut ids = Vec::new();
    let mut add = |id: KeyId| {
        if !ids.contains(&id) {
            ids.push(id);
        }
    };
    match kind {
        "cenc" => {
            let boxes = pssh_boxes(data).ok_or(Refusal::Malformed)?;
            for pssh in boxes {
                if pssh.system == crate::COMMON_SYSTEM_ID {
                    pssh.key_ids.into_iter().for_each(&mut add);
                }
            }
        }
        "keyids" => {
            let json: serde_json::Value = serde_json::from_slice(data).map_err(|_| Refusal::Malformed)?;
            let kids = json.get("kids").and_then(|kids| kids.as_array()).ok_or(Refusal::Malformed)?;
            for kid in kids {
                let bytes = kid.as_str().and_then(crate::from_base64url).ok_or(Refusal::Malformed)?;
                add(bytes.try_into().map_err(|_| Refusal::Malformed)?);
            }
        }
        "webm" => add(data.try_into().map_err(|_| Refusal::Malformed)?),
        _ => return Err(Refusal::UnknownType),
    }
    if ids.is_empty() {
        return Err(Refusal::Malformed);
    }
    Ok(ids)
}

/// A `pssh` box: its system, and the key ids a version 1 box lists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pssh {
    pub system: [u8; 16],
    pub key_ids: Vec<KeyId>,
}

/// The `pssh` boxes `data` is made of, if it is nothing else.
pub fn pssh_boxes(data: &[u8]) -> Option<Vec<Pssh>> {
    let mut boxes = Vec::new();
    let mut at = 0;
    while at < data.len() {
        let (size, kind, header) = box_header(&data[at..])?;
        let end = end_of_box(at, size, data)?;
        if kind != *b"pssh" || size < header + 4 + 16 {
            return None;
        }
        let body = &data[at + header..end];
        let version = body[0];
        let system: [u8; 16] = body[4..20].try_into().ok()?;
        let mut key_ids = Vec::new();
        if version >= 1 {
            let count = u32::from_be_bytes(body.get(20..24)?.try_into().ok()?) as usize;
            for index in 0..count {
                let start = 24 + 16 * index;
                key_ids.push(body.get(start..start + 16)?.try_into().ok()?);
            }
        }
        boxes.push(Pssh { system, key_ids });
        at = end;
    }
    Some(boxes)
}

/// Where a box that begins at `at` ends, if all of it is there. (A file may say any size.)
fn end_of_box(at: usize, size: usize, data: &[u8]) -> Option<usize> {
    at.checked_add(size).filter(|end| *end <= data.len())
}

/// A box's size, kind and header length (`None` if it is cut short).
pub(crate) fn box_header(data: &[u8]) -> Option<(usize, [u8; 4], usize)> {
    let size = u32::from_be_bytes(data.get(0..4)?.try_into().ok()?) as u64;
    let kind: [u8; 4] = data.get(4..8)?.try_into().ok()?;
    let (size, header) = match size {
        1 => (u64::from_be_bytes(data.get(8..16)?.try_into().ok()?), 16),
        0 => (u64::MAX, 8),
        _ => (size, 8),
    };
    if size < header as u64 {
        return None;
    }
    Some((usize::try_from(size).unwrap_or(usize::MAX), kind, header))
}

/// Clear Key's license request: `{"kids":[…],"type":"temporary"}`, as Firefox words it.
pub fn license_request(ids: &[KeyId]) -> Vec<u8> {
    let kids: Vec<String> = ids.iter().map(|id| format!("\"{}\"", crate::base64url(id))).collect();
    format!("{{\"kids\":[{}],\"type\":\"temporary\"}}", kids.join(",")).into_bytes()
}

/// The keys of a Clear Key license: a JSON Web Key set of symmetric ("oct") keys.
pub fn license_keys(data: &[u8]) -> Option<Vec<(KeyId, crate::Key)>> {
    let json: serde_json::Value = serde_json::from_slice(data).ok()?;
    let keys = json.get("keys")?.as_array()?;
    let mut found = Vec::new();
    for key in keys {
        if key.get("kty").and_then(|kind| kind.as_str()) != Some("oct") {
            return None;
        }
        let id = crate::from_base64url(key.get("kid")?.as_str()?)?;
        let value = crate::from_base64url(key.get("k")?.as_str()?)?;
        found.push((id.try_into().ok()?, value.try_into().ok()?));
    }
    (!found.is_empty()).then_some(found)
}

/// Finds the init data of MP4 media as it comes, piece by piece: the `pssh` boxes of each
/// `moov` (and `moof`), one after the other, for an `encrypted` event each. What is between
/// those boxes is passed over without being kept.
#[derive(Default)]
pub struct Mp4Scanner {
    /// Bytes of a box header or of a `moov`/`moof` being gathered.
    held: Vec<u8>,
    /// Of the box being passed over: how much is left of it.
    skipping: u64,
    /// Not MP4, or a box that runs to the end: nothing more is looked for.
    done: bool,
    /// What the last `moov` says of the media, until it is asked for.
    header: Option<MediaHeader>,
}

/// The most of a `moov` that is gathered (they are rarely over a few hundred KiB).
const MOST_HELD: usize = 32 * 1024 * 1024;

impl Mp4Scanner {
    /// One that looks for nothing (media fetched from its middle).
    pub fn finished() -> Self {
        Self { done: true, ..Default::default() }
    }

    /// The next bytes of the media; the init data found in them.
    pub fn feed(&mut self, mut data: &[u8]) -> Vec<Vec<u8>> {
        let mut found = Vec::new();
        while !data.is_empty() && !self.done {
            if self.skipping > 0 {
                let skip = usize::try_from(self.skipping).unwrap_or(usize::MAX).min(data.len());
                self.skipping -= skip as u64;
                data = &data[skip..];
                continue;
            }
            // A header (8 bytes, or 16 with a 64-bit size) ...
            let header = if self.held.len() >= 8 && self.held[0..4] == [0, 0, 0, 1] { 16 } else { 8 };
            if self.held.len() < header {
                let take = (header - self.held.len()).min(data.len());
                self.held.extend_from_slice(&data[..take]);
                data = &data[take..];
                continue;
            }
            let Some((size, kind, length)) = box_header(&self.held) else {
                self.done = true;
                break;
            };
            if size == usize::MAX || !kind.iter().all(|byte| byte.is_ascii_alphanumeric() || *byte == b' ') {
                self.done = true;
                break;
            }
            if &kind != b"moov" && &kind != b"moof" {
                // ... then the box passed over,
                self.skipping = (size - length) as u64;
                self.held.clear();
                continue;
            }
            // ... or gathered whole and looked into.
            if size > MOST_HELD {
                self.done = true;
                break;
            }
            let take = (size - self.held.len()).min(data.len());
            self.held.extend_from_slice(&data[..take]);
            data = &data[take..];
            if self.held.len() == size {
                if &kind == b"moov" {
                    self.header = Some(MediaHeader::of_mp4(&self.held[length..]));
                }
                let pssh = child_pssh_boxes(&self.held[length..]);
                if !pssh.is_empty() {
                    found.push(pssh);
                }
                self.held.clear();
            }
        }
        found
    }
}

/// Finds init data in media as it comes, of MP4 or of WebM (told by its first bytes): for each,
/// its type ("cenc": `pssh` boxes; "webm": a key id) and the data, for an `encrypted` event.
#[derive(Default)]
pub struct InitDataScanner {
    first: Vec<u8>,
    kind: Option<Kind>,
}

enum Kind {
    Mp4(Mp4Scanner),
    Webm(WebmScanner),
}

impl InitDataScanner {
    /// One that looks for nothing (media fetched from its middle).
    pub fn finished() -> Self {
        Self { first: Vec::new(), kind: Some(Kind::Mp4(Mp4Scanner::finished())) }
    }

    /// The header of the media that the last bytes completed, if they did.
    pub fn take_header(&mut self) -> Option<MediaHeader> {
        match self.kind.as_mut()? {
            Kind::Mp4(scanner) => scanner.header.take(),
            Kind::Webm(scanner) => scanner.header.take(),
        }
    }

    pub fn feed(&mut self, mut data: &[u8]) -> Vec<(&'static str, Vec<u8>)> {
        // The first four bytes say which it is: WebM's (EBML's) id, or else MP4.
        let mut held = Vec::new();
        if self.kind.is_none() {
            let take = (4 - self.first.len()).min(data.len());
            self.first.extend_from_slice(&data[..take]);
            data = &data[take..];
            if self.first.len() < 4 {
                return Vec::new();
            }
            held = std::mem::take(&mut self.first);
            self.kind = Some(if held == [0x1A, 0x45, 0xDF, 0xA3] { Kind::Webm(WebmScanner::default()) } else { Kind::Mp4(Mp4Scanner::default()) });
        }
        let mut found = Vec::new();
        for piece in [&held[..], data] {
            match self.kind.as_mut() {
                Some(Kind::Mp4(scanner)) => found.extend(scanner.feed(piece).into_iter().map(|data| ("cenc", data))),
                Some(Kind::Webm(scanner)) => found.extend(scanner.feed(piece).into_iter().map(|data| ("webm", data))),
                None => {}
            }
        }
        found
    }
}

/// Finds WebM's key ids as the media comes, piece by piece: each `ContentEncKeyID` of the
/// `Tracks` (one `encrypted` event each, "webm"). Clusters are passed over without being kept.
#[derive(Default)]
pub struct WebmScanner {
    /// Bytes of an element's header, or of `Tracks` or `Info` being gathered.
    held: Vec<u8>,
    /// Of an element passed over: how much is left of it.
    skipping: u64,
    /// Not WebM, or something that cannot be passed over: nothing more is looked for.
    done: bool,
    /// The contents of `Info` and `Tracks`, as they come (in either order).
    info: Option<Vec<u8>>,
    tracks: Option<Vec<u8>>,
    /// What the two say of the media, until it is asked for.
    header: Option<MediaHeader>,
}

const EBML: u32 = 0x1A45DFA3;
const SEGMENT: u32 = 0x18538067;
const INFO: u32 = 0x1549A966;
const TRACKS: u32 = 0x1654AE6B;
const CLUSTER: u32 = 0x1F43B675;
const TRACK_ENTRY: u32 = 0xAE;
const CONTENT_ENCODINGS: u32 = 0x6D80;
const CONTENT_ENCODING: u32 = 0x6240;
const CONTENT_ENCRYPTION: u32 = 0x5035;
const CONTENT_ENC_KEY_ID: u32 = 0x47E2;
/// The elements a key id is in, from the outermost on.
const TO_KEY_IDS: [u32; 4] = [TRACK_ENTRY, CONTENT_ENCODINGS, CONTENT_ENCODING, CONTENT_ENCRYPTION];

/// An element's id (with its marker bits) and how long it is.
fn id(data: &[u8]) -> Option<(u32, usize)> {
    let first = *data.first()?;
    let length = first.leading_zeros() as usize + 1;
    if length > 4 || data.len() < length {
        return None;
    }
    Some((data[..length].iter().fold(0, |id, byte| id << 8 | *byte as u32), length))
}

/// An element's size (`None` inside: unknown, all ones) and how long it is.
fn size(data: &[u8]) -> Option<(Option<u64>, usize)> {
    let first = *data.first()?;
    let length = first.leading_zeros() as usize + 1;
    if length > 8 || data.len() < length {
        return None;
    }
    let mask = if length == 8 { 0 } else { 0xffu8 >> length };
    let value = data[1..length].iter().fold((first & mask) as u64, |value, byte| value << 8 | *byte as u64);
    let unknown = value == (1u64 << (7 * length)) - 1;
    Some(((!unknown).then_some(value), length))
}

/// An element's header: id, size, header length.
pub(crate) fn header(data: &[u8]) -> Option<(u32, Option<u64>, usize)> {
    let (id, a) = id(data)?;
    let (size, b) = size(&data[a..])?;
    Some((id, size, a + b))
}

impl WebmScanner {
    pub fn feed(&mut self, mut data: &[u8]) -> Vec<Vec<u8>> {
        let mut found = Vec::new();
        while !data.is_empty() && !self.done {
            if self.skipping > 0 {
                let skip = usize::try_from(self.skipping).unwrap_or(usize::MAX).min(data.len());
                self.skipping -= skip as u64;
                data = &data[skip..];
                continue;
            }
            // A header (at most 12 bytes).
            let Some((element, size, length)) = header(&self.held) else {
                if self.held.len() >= 12 {
                    self.done = true;
                    break;
                }
                self.held.push(data[0]);
                data = &data[1..];
                continue;
            };
            // (Media: the header is over, with or without an `Info`.)
            if element == CLUSTER {
                self.end_header();
            }
            match (element, size) {
                // The header and the segment are gone into; a new header starts the stream anew.
                (SEGMENT, _) => self.held.clear(),
                (EBML, Some(size)) => {
                    (self.info, self.tracks) = (None, None);
                    self.skipping = size;
                    self.held.clear();
                }
                (TRACKS | INFO, Some(size)) => {
                    let whole = length + size as usize;
                    if whole > 16 * 1024 * 1024 {
                        self.done = true;
                        break;
                    }
                    let take = (whole - self.held.len()).min(data.len());
                    self.held.extend_from_slice(&data[..take]);
                    data = &data[take..];
                    if self.held.len() == whole {
                        let contents = self.held.split_off(length);
                        if element == TRACKS {
                            webm_key_ids(&contents, &TO_KEY_IDS, &mut found);
                            self.tracks = Some(contents);
                        } else {
                            self.info = Some(contents);
                        }
                        self.held.clear();
                        if self.info.is_some() {
                            self.end_header();
                        }
                    }
                }
                (_, Some(size)) => {
                    self.skipping = size;
                    self.held.clear();
                }
                // (A cluster of unknown size: what follows is media; the tracks have been.)
                (_, None) => self.done = true,
            }
        }
        found
    }

    /// The tracks have been, and the `Info` too or none will come.
    fn end_header(&mut self) {
        if let Some(tracks) = self.tracks.take() {
            self.header = Some(MediaHeader::of_webm(self.info.as_deref().unwrap_or_default(), &tracks));
        }
    }
}

/// The `ContentEncKeyID`s within elements' contents, down this way of elements, which each hold
/// the next. (No other: elements within themselves, over and over, would fill the stack.)
fn webm_key_ids(mut data: &[u8], way: &[u32], found: &mut Vec<Vec<u8>>) {
    while let Some((element, Some(size), length)) = header(data) {
        let end = (length + size as usize).min(data.len());
        let contents = &data[length..end];
        match way.split_first() {
            Some((next, rest)) if element == *next => webm_key_ids(contents, rest, found),
            None if element == CONTENT_ENC_KEY_ID && !contents.is_empty() && !found.iter().any(|known| known == contents) => found.push(contents.to_vec()),
            _ => {}
        }
        data = &data[end..];
    }
}

/// The `pssh` boxes right in a box's contents, one after the other.
fn child_pssh_boxes(contents: &[u8]) -> Vec<u8> {
    let mut found = Vec::new();
    let mut at = 0;
    while let Some((size, kind, _)) = box_header(&contents[at..]) {
        let Some(end) = end_of_box(at, size, contents) else {
            break;
        };
        if &kind == b"pssh" {
            found.extend_from_slice(&contents[at..end]);
        }
        at = end;
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    const KID: KeyId = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16];

    fn pssh(system: [u8; 16], ids: &[KeyId]) -> Vec<u8> {
        let mut body = vec![1, 0, 0, 0];
        body.extend_from_slice(&system);
        body.extend_from_slice(&(ids.len() as u32).to_be_bytes());
        ids.iter().for_each(|id| body.extend_from_slice(id));
        body.extend_from_slice(&0u32.to_be_bytes());
        boxed(b"pssh", &body)
    }

    fn boxed(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut out = ((body.len() + 8) as u32).to_be_bytes().to_vec();
        out.extend_from_slice(kind);
        out.extend_from_slice(body);
        out
    }

    #[test]
    fn init_data_kinds() {
        let widevine = [0xed, 0xef, 0x8b, 0xa9, 0x79, 0xd6, 0x4a, 0xce, 0xa3, 0xc8, 0x27, 0xdc, 0xd5, 0x1d, 0x21, 0xed];
        let mut cenc = pssh(widevine, &[[9; 16]]);
        cenc.extend(pssh(crate::COMMON_SYSTEM_ID, &[KID, KID]));
        assert_eq!(key_ids("cenc", &cenc), Ok(vec![KID]));
        assert_eq!(key_ids("cenc", &pssh(widevine, &[KID])), Err(Refusal::Malformed));
        assert_eq!(key_ids("keyids", br#"{"kids":["AQIDBAUGBwgJCgsMDQ4PEA"]}"#), Ok(vec![KID]));
        assert_eq!(key_ids("keyids", b"{}"), Err(Refusal::Malformed));
        assert_eq!(key_ids("keyids", b""), Err(Refusal::Empty));
        assert_eq!(key_ids("webm", &KID), Ok(vec![KID]));
        assert_eq!(key_ids("bogus", b"{}"), Err(Refusal::UnknownType));
        assert_eq!(String::from_utf8(license_request(&[KID])).unwrap(), r#"{"kids":["AQIDBAUGBwgJCgsMDQ4PEA"],"type":"temporary"}"#);
    }

    /// A box that says it is so long that where it would end is before it.
    #[test]
    fn sizes_that_wrap() {
        for back in [1u64, 8, 16, 40, 52] {
            let mut long = 1u32.to_be_bytes().to_vec();
            long.extend_from_slice(b"pssh");
            long.extend_from_slice(&back.wrapping_neg().to_be_bytes());
            long.extend_from_slice(&[0; 40]);
            let data = [pssh(crate::COMMON_SYSTEM_ID, &[KID]), long].concat();
            assert_eq!(key_ids("cenc", &data), Err(Refusal::Malformed), "{back}");
            assert_eq!(child_pssh_boxes(&data), pssh(crate::COMMON_SYSTEM_ID, &[KID]), "{back}");
        }
    }

    /// Elements within themselves, as deep as a file can have them.
    #[test]
    fn elements_in_themselves() {
        let mut found = Vec::new();
        // (Each of unknown contents but its size: the rest of all there is.)
        let deep = [0xAE, 0x10, 0x7f, 0xff, 0xff].repeat(200_000);
        webm_key_ids(&deep, &TO_KEY_IDS, &mut found);
        assert!(found.is_empty());
    }

    #[test]
    fn licenses() {
        let keys = license_keys(br#"{"keys":[{"kty":"oct","k":"oKGio6SlpqeoqaqrrK2urw","kid":"AQIDBAUGBwgJCgsMDQ4PEA"}],"type":"temporary"}"#).unwrap();
        assert_eq!(keys, vec![(KID, [0xa0, 0xa1, 0xa2, 0xa3, 0xa4, 0xa5, 0xa6, 0xa7, 0xa8, 0xa9, 0xaa, 0xab, 0xac, 0xad, 0xae, 0xaf])]);
        assert_eq!(license_keys(b"not json"), None);
        assert_eq!(license_keys(br#"{"keys":[{"kty":"RSA","k":"AA","kid":"AA"}]}"#), None);
    }

    /// An EBML element: its id's bytes, a size of 8 bytes, its contents.
    fn element(id: &[u8], contents: &[u8]) -> Vec<u8> {
        let mut out = id.to_vec();
        out.push(0x01);
        out.extend_from_slice(&(contents.len() as u64).to_be_bytes()[1..]);
        out.extend_from_slice(contents);
        out
    }

    #[test]
    fn webm_key_ids_in_pieces() {
        let encryption = element(&[0x50, 0x35], &element(&[0x47, 0xE2], &KID));
        let entry = element(&[0xAE], &[element(&[0xD7], &[1]), element(&[0x6D, 0x80], &element(&[0x62, 0x40], &encryption))].concat());
        let mut media = element(&[0x1A, 0x45, 0xDF, 0xA3], &element(&[0x42, 0x82], b"webm"));
        // A segment of unknown size, as live streams and media sources have it.
        media.extend_from_slice(&[0x18, 0x53, 0x80, 0x67, 0x01, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff]);
        media.extend(element(&[0x15, 0x49, 0xA9, 0x66], &[0; 40]));
        media.extend(element(&[0x16, 0x54, 0xAE, 0x6B], &[entry.clone(), entry].concat()));
        media.extend(element(&[0x1F, 0x43, 0xB6, 0x75], &[7; 3000]));
        for piece in [1, 5, 13, media.len()] {
            let mut scanner = InitDataScanner::default();
            let found: Vec<_> = media.chunks(piece).flat_map(|chunk| scanner.feed(chunk)).collect();
            assert_eq!(found, vec![("webm", KID.to_vec())], "in pieces of {piece}");
        }
        // What the header says of the media, in whatever pieces it comes.
        let number = |id: &[u8], value: u16| element(id, &value.to_be_bytes());
        let video = |rest: Vec<u8>| {
            element(&[0xAE], &[element(&[0x83], &[1]), element(&[0xE0], &[number(&[0xB0], 320), number(&[0xBA], 240), rest].concat())].concat())
        };
        let sound = element(&[0xAE], &element(&[0x83], &[2]));
        let info = element(
            &[0x15, 0x49, 0xA9, 0x66],
            &[element(&[0x2A, 0xD7, 0xB1], &1_000_000u32.to_be_bytes()), element(&[0x44, 0x89], &10_008f32.to_be_bytes())].concat(),
        );
        let wide = [number(&[0x54, 0xB0], 427), number(&[0x54, 0xBA], 240)].concat();
        let ratio = [number(&[0x54, 0xB0], 16), number(&[0x54, 0xBA], 9), number(&[0x54, 0xB2], 3)].concat();
        let cut = [number(&[0x54, 0xBB], 8), number(&[0x54, 0xAA], 8)].concat();
        let tracks = element(&[0x16, 0x54, 0xAE, 0x6B], &[video(vec![]), video(wide), video(ratio), video(cut), sound].concat());
        let start = element(&[0x1A, 0x45, 0xDF, 0xA3], &[]);
        let expected = |duration| MediaHeader { duration, video: vec![(320, 240), (427, 240), (427, 240), (320, 224)], audio_tracks: 1 };
        let cluster = element(&[0x1F, 0x43, 0xB6, 0x75], &[7; 300]);
        for (parts, duration) in [(vec![&info, &tracks], Some(10.008)), (vec![&tracks, &info], Some(10.008)), (vec![&tracks, &cluster], None)] {
            let mut media = start.clone();
            media.extend_from_slice(&[0x18, 0x53, 0x80, 0x67, 0x01, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff]);
            parts.iter().for_each(|part| media.extend_from_slice(part));
            for piece in [1, 5, media.len()] {
                let mut scanner = InitDataScanner::default();
                let headers: Vec<_> = media.chunks(piece).filter_map(|chunk| (scanner.feed(chunk), scanner.take_header()).1).collect();
                assert_eq!(headers, vec![expected(duration)], "in pieces of {piece}");
            }
        }
        // MP4 through the same scanner.
        let mut scanner = InitDataScanner::default();
        let mut mp4 = boxed(b"ftyp", b"isom0000");
        mp4.extend(boxed(b"moov", &pssh(crate::COMMON_SYSTEM_ID, &[KID])));
        assert_eq!(scanner.feed(&mp4), vec![("cenc", pssh(crate::COMMON_SYSTEM_ID, &[KID]))]);
    }

    #[test]
    fn mp4_headers() {
        let full = |kind: &[u8; 4], body: &[u8]| boxed(kind, &[&[0, 0, 0, 0], body].concat());
        let track = |handler: &[u8; 4], entry: &[u8]| {
            let hdlr = full(b"hdlr", &[&[0; 4][..], handler, &[0; 12]].concat());
            let stsd = full(b"stsd", &[&1u32.to_be_bytes()[..], entry].concat());
            boxed(b"trak", &boxed(b"mdia", &[hdlr, boxed(b"minf", &boxed(b"stbl", &stsd))].concat()))
        };
        let picture = |rest: &[u8]| {
            let mut entry = vec![0; 78];
            entry[24..28].copy_from_slice(&[1, 64, 0, 240]);
            entry.extend_from_slice(rest);
            boxed(b"encv", &entry)
        };
        let pasp = boxed(b"pasp", &[4u32.to_be_bytes(), 3u32.to_be_bytes()].concat());
        let mvhd = |length: u32| full(b"mvhd", &[&[0; 8][..], &1000u32.to_be_bytes(), &length.to_be_bytes(), &[0; 80]].concat());
        let mehd = boxed(b"mvex", &full(b"mehd", &12_500u32.to_be_bytes()));
        let tracks = [track(b"vide", &picture(&[])), track(b"vide", &picture(&pasp)), track(b"soun", &boxed(b"mp4a", &[0; 28])), track(b"meta", &[])].concat();
        for (parts, duration) in
            [(vec![mvhd(0)], None), (vec![mvhd(u32::MAX)], None), (vec![mvhd(3000)], Some(3.)), (vec![mvhd(3000), mehd.clone()], Some(12.5))]
        {
            let media = [boxed(b"ftyp", b"isom0000"), boxed(b"moov", &[parts.concat(), tracks.clone()].concat()), boxed(b"moof", &[])].concat();
            for piece in [1, 7, media.len()] {
                let mut scanner = InitDataScanner::default();
                let headers: Vec<_> = media.chunks(piece).filter_map(|chunk| (scanner.feed(chunk), scanner.take_header()).1).collect();
                assert_eq!(headers, vec![MediaHeader { duration, video: vec![(320, 240), (427, 240)], audio_tracks: 1 }], "in pieces of {piece}");
            }
        }
        // Cut short, or of nonsense: nothing of it, and no fault.
        let whole = [mvhd(3000), tracks].concat();
        for end in 0..whole.len() {
            let _ = MediaHeader::of_mp4(&whole[..end]);
            let _ = MediaHeader::of_webm(&whole[..end], &whole[end..]);
        }
        assert!(!MediaHeader::of_mp4(&[0xff; 100]).has_tracks());
    }

    #[test]
    fn scanner_finds_pssh_in_pieces() {
        let p = pssh(crate::COMMON_SYSTEM_ID, &[KID]);
        let mut moov_body = boxed(b"mvhd", &[0; 100]);
        moov_body.extend(&p);
        let mut media = boxed(b"ftyp", b"isom0000");
        media.extend(boxed(b"moov", &moov_body));
        media.extend(boxed(b"mdat", &[7; 5000]));
        media.extend(boxed(b"moof", &p));
        for piece in [1, 3, 7, 100, media.len()] {
            let mut scanner = Mp4Scanner::default();
            let found: Vec<Vec<u8>> = media.chunks(piece).flat_map(|chunk| scanner.feed(chunk)).collect();
            assert_eq!(found, vec![p.clone(), p.clone()], "in pieces of {piece}");
        }
        // Not MP4: nothing, and soon given up.
        let mut scanner = Mp4Scanner::default();
        assert!(scanner.feed(&[0xff; 100]).is_empty());
        assert!(scanner.done);
    }
}
