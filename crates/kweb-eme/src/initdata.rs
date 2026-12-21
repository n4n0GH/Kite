//! Init data: what a page hands to `generateRequest`, and what kweb finds in media for the
//! `encrypted` event. "cenc" is `pssh` boxes, "keyids" a JSON list of key ids, "webm" one key id.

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
        if kind != *b"pssh" || size < header + 4 + 16 || at + size > data.len() {
            return None;
        }
        let body = &data[at + header..at + size];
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
        at += size;
    }
    Some(boxes)
}

/// A box's size, kind and header length (`None` if it is cut short).
fn box_header(data: &[u8]) -> Option<(usize, [u8; 4], usize)> {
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

/// The `pssh` boxes right in a box's contents, one after the other.
fn child_pssh_boxes(contents: &[u8]) -> Vec<u8> {
    let mut found = Vec::new();
    let mut at = 0;
    while let Some((size, kind, _)) = box_header(&contents[at..]) {
        if size == usize::MAX || at + size > contents.len() {
            break;
        }
        if &kind == b"pssh" {
            found.extend_from_slice(&contents[at..at + size]);
        }
        at += size;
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

    #[test]
    fn licenses() {
        let keys = license_keys(br#"{"keys":[{"kty":"oct","k":"oKGio6SlpqeoqaqrrK2urw","kid":"AQIDBAUGBwgJCgsMDQ4PEA"}],"type":"temporary"}"#).unwrap();
        assert_eq!(keys, vec![(KID, [0xa0, 0xa1, 0xa2, 0xa3, 0xa4, 0xa5, 0xa6, 0xa7, 0xa8, 0xa9, 0xaa, 0xab, 0xac, 0xad, 0xae, 0xaf])]);
        assert_eq!(license_keys(b"not json"), None);
        assert_eq!(license_keys(br#"{"keys":[{"kty":"RSA","k":"AA","kid":"AA"}]}"#), None);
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
