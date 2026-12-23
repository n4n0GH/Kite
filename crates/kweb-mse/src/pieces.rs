//! Where in its stream a source buffer stands: whether what was appended last came to its end,
//! and the header (the standard's "initialization segment") the stream goes by.
//!
//! For `abort()`. A page that gives up a segment halfway (a player that hands over what it
//! downloads as it comes, when the user jumps) goes on with the beginning of another. The parser
//! has to forget the half it has, and with it the header, which the page does not append again:
//! that is put before what comes next.

/// What a content type says of how the stream is made.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Container {
    /// Boxes, one after the other.
    Mp4,
    /// Elements, some of which hold others.
    WebM,
    /// One that finds its way back by itself (MPEG-TS, MP3, AAC).
    Other,
}

/// The beginning of a box or an element.
enum Read {
    /// Which it is, and how long what is in it is. None: it does not say.
    Start(u32, Option<u64>),
    More,
    /// Nothing that belongs here: what is in the stream is not for us to say any more.
    Nonsense,
}

const FTYP: u32 = u32::from_be_bytes(*b"ftyp");
const MOOV: u32 = u32::from_be_bytes(*b"moov");
const EBML: u32 = 0x1A45_DFA3;
const SEGMENT: u32 = 0x1853_8067;
const INFO: u32 = 0x1549_A966;
const TRACKS: u32 = 0x1654_AE6B;
const CLUSTER: u32 = 0x1F43_B675;

#[derive(Clone, Debug)]
pub(crate) struct Pieces {
    container: Container,
    /// The beginning of a box or an element, not whole yet.
    start: Vec<u8>,
    /// The one that was begun last, and what is still to come of it.
    kind: u32,
    left: u64,
    /// What is still to come of a cluster that says how long it is.
    cluster_left: u64,
    /// A header on its way, and whether its tracks are in.
    coming: Vec<u8>,
    has_tracks: bool,
    /// The last header that was whole.
    header: Vec<u8>,
    /// The parser has forgotten the header.
    restarted: bool,
}

impl Pieces {
    pub(crate) fn new(content_type: &str) -> Pieces {
        let kind = content_type.split(';').next().unwrap_or_default().trim().to_ascii_lowercase();
        let container = match kind.split('/').nth(1) {
            Some("mp4") => Container::Mp4,
            Some("webm") => Container::WebM,
            _ => Container::Other,
        };
        Pieces { container, start: vec![], kind: 0, left: 0, cluster_left: 0, coming: vec![], has_tracks: false, header: vec![], restarted: false }
    }

    /// The next piece was appended.
    pub(crate) fn feed(&mut self, mut data: &[u8]) {
        while !data.is_empty() && self.container != Container::Other {
            if self.left > 0 {
                let taken = usize::try_from(self.left).unwrap_or(usize::MAX).min(data.len());
                let (these, rest) = data.split_at(taken);
                data = rest;
                if self.is_of_header() {
                    self.coming.extend_from_slice(these);
                }
                self.left -= taken as u64;
                self.cluster_left = self.cluster_left.saturating_sub(taken as u64);
                if self.left == 0 {
                    self.ended();
                }
                continue;
            }
            self.start.push(data[0]);
            data = &data[1..];
            self.cluster_left = self.cluster_left.saturating_sub(1);
            match read_start(self.container, &self.start) {
                Read::Start(kind, contents) => self.begun(kind, contents),
                Read::More => {}
                Read::Nonsense => self.container = Container::Other,
            }
        }
    }

    fn is_of_header(&self) -> bool {
        matches!(self.kind, FTYP | MOOV | EBML | SEGMENT | INFO | TRACKS)
    }

    fn begun(&mut self, kind: u32, contents: Option<u64>) {
        self.kind = kind;
        if kind == EBML || kind == FTYP {
            self.coming.clear();
            self.has_tracks = false;
        }
        let start = std::mem::take(&mut self.start);
        if self.is_of_header() {
            self.coming.extend_from_slice(&start);
        }
        match (kind, contents) {
            // (Gone through, not over: what is in it comes one by one.)
            (SEGMENT, _) => {}
            (CLUSTER, contents) => self.cluster_left = contents.unwrap_or(0),
            (_, Some(contents)) => {
                self.left = contents;
                if contents == 0 {
                    self.ended();
                }
            }
            // To the end of the stream, which one in pieces has no use for.
            (_, None) => self.container = Container::Other,
        }
    }

    fn ended(&mut self) {
        match self.kind {
            MOOV => self.header = std::mem::take(&mut self.coming),
            INFO | TRACKS => {
                self.has_tracks |= self.kind == TRACKS;
                if self.has_tracks {
                    self.header.clone_from(&self.coming);
                }
            }
            _ => {}
        }
    }

    /// Whether the last piece ended in the middle of something.
    pub(crate) fn is_cut(&self) -> bool {
        self.container != Container::Other && (!self.start.is_empty() || self.left > 0 || self.cluster_left > 0)
    }

    /// The parser was made to forget what it had.
    pub(crate) fn restarted(&mut self) {
        self.start.clear();
        self.left = 0;
        self.cluster_left = 0;
        self.coming.clear();
        self.has_tracks = false;
        self.restarted = true;
    }

    /// What the parser is to be given before `data`, the next piece: the header it forgot, if
    /// that does not begin with one.
    pub(crate) fn before(&self, data: &[u8]) -> &[u8] {
        let begins_with_header = match self.container {
            Container::Mp4 => matches!(data.get(4..8), Some(b"ftyp" | b"moov")),
            Container::WebM => data.starts_with(&EBML.to_be_bytes()),
            Container::Other => true,
        };
        if self.restarted && !begins_with_header {
            &self.header
        } else {
            &[]
        }
    }

    /// The parser has a header again, if there is one.
    pub(crate) fn caught_up(&mut self) {
        self.restarted = false;
    }
}

fn read_start(container: Container, start: &[u8]) -> Read {
    let number = |bytes: &[u8]| bytes.iter().fold(0u64, |number, byte| number << 8 | u64::from(*byte));
    match container {
        Container::Mp4 => {
            if start.len() < 8 {
                return Read::More;
            }
            let kind = number(&start[4..8]) as u32;
            match number(&start[..4]) {
                0 => Read::Start(kind, None),
                1 if start.len() < 16 => Read::More,
                1 => number(&start[8..16]).checked_sub(16).map_or(Read::Nonsense, |contents| Read::Start(kind, Some(contents))),
                length => length.checked_sub(8).map_or(Read::Nonsense, |contents| Read::Start(kind, Some(contents))),
            }
        }
        Container::WebM => {
            // The number of zeros a number begins with says how many bytes it has.
            let kind_length = start[0].leading_zeros() as usize + 1;
            if kind_length > 4 {
                return Read::Nonsense;
            }
            let Some(&first) = start.get(kind_length) else {
                return Read::More;
            };
            let length = first.leading_zeros() as usize + 1;
            if length > 8 {
                return Read::Nonsense;
            }
            let Some(size) = start.get(kind_length..kind_length + length) else {
                return Read::More;
            };
            let most = (1u64 << (7 * length)) - 1;
            let size = number(size) & most;
            // (All ones: it does not say.)
            Read::Start(number(&start[..kind_length]) as u32, (size != most).then_some(size))
        }
        Container::Other => Read::Nonsense,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mp4_box(kind: &[u8; 4], contents: usize) -> Vec<u8> {
        [&(contents as u32 + 8).to_be_bytes()[..], kind, &vec![7; contents]].concat()
    }

    fn element(kind: u32, size: &[u8], contents: &[u8]) -> Vec<u8> {
        let kind: Vec<u8> = kind.to_be_bytes().into_iter().skip_while(|byte| *byte == 0).collect();
        [&kind, size, contents].concat()
    }

    /// Fed whole, and a byte at a time.
    fn both_ways(content_type: &str, data: &[u8], check: impl Fn(Pieces)) {
        let mut pieces = Pieces::new(content_type);
        pieces.feed(data);
        check(pieces);
        let mut pieces = Pieces::new(content_type);
        data.chunks(1).for_each(|byte| pieces.feed(byte));
        check(pieces);
    }

    #[test]
    fn an_mp4_ends_where_its_boxes_do() {
        let header = [mp4_box(b"ftyp", 16), mp4_box(b"moov", 300)].concat();
        let segment = [mp4_box(b"moof", 100), mp4_box(b"mdat", 900)].concat();
        let all = [&header[..], &segment].concat();
        both_ways("video/mp4; codecs=\"avc1.42c00d\"", &all, |mut pieces| {
            assert!(!pieces.is_cut());
            assert_eq!(pieces.header, header);
            assert_eq!(pieces.before(&segment), b"", "the parser knows its header");
            pieces.feed(&segment[..500]);
            assert!(pieces.is_cut());
            pieces.restarted();
            assert!(!pieces.is_cut());
            assert_eq!(pieces.before(&segment), header);
            assert_eq!(pieces.before(&header), b"", "the page brings one");
            pieces.caught_up();
            assert_eq!(pieces.before(&segment), b"");
        });
        for cut in [3, 8, 20, 24, 30, all.len() - 1] {
            both_ways("video/mp4", &all[..cut], |pieces| assert_eq!(pieces.is_cut(), cut != 24, "at {cut}"));
        }
    }

    #[test]
    fn half_a_header_is_none() {
        let first = [mp4_box(b"ftyp", 16), mp4_box(b"moov", 300)].concat();
        let second = [mp4_box(b"ftyp", 16), mp4_box(b"moov", 500)].concat();
        both_ways("audio/mp4", &[&first[..], &second[..400]].concat(), |mut pieces| {
            assert!(pieces.is_cut());
            pieces.restarted();
            assert_eq!(pieces.before(b"\0\0\0\x08moof"), first);
        });
    }

    #[test]
    fn a_long_box_says_so_in_more_bytes() {
        let long = [&1u32.to_be_bytes()[..], b"mdat", &1016u64.to_be_bytes(), &[7; 1000]].concat();
        both_ways("video/mp4", &long, |pieces| assert!(!pieces.is_cut()));
        both_ways("video/mp4", &long[..1015], |pieces| assert!(pieces.is_cut()));
    }

    #[test]
    fn a_webm_ends_where_its_blocks_do() {
        // The segment does not say how long it is, nor does the first cluster.
        let unknown = [0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF];
        let header =
            [element(EBML, &[0x84], &[7; 4]), element(SEGMENT, &unknown, &[]), element(INFO, &[0x83], &[7; 3]), element(TRACKS, &[0x40, 0x05], &[7; 5])]
                .concat();
        let block = element(0xA3, &[0x8A], &[7; 10]);
        let open_cluster = [&element(CLUSTER, &unknown, &[])[..], &block, &block].concat();
        let cluster = element(CLUSTER, &[0x98], &[&block[..], &block].concat());
        both_ways("video/webm; codecs=vp9", &[&header[..], &open_cluster, &cluster].concat(), |mut pieces| {
            assert!(!pieces.is_cut());
            assert_eq!(pieces.header, header);
            pieces.feed(&open_cluster);
            assert!(!pieces.is_cut(), "between the blocks of a cluster without a length");
            pieces.feed(&cluster[..cluster.len() - block.len()]);
            assert!(pieces.is_cut(), "a cluster lacks a block");
            pieces.restarted();
            assert_eq!(pieces.before(&cluster), header);
        });
        both_ways("video/webm", &[&header[..], &block[..5]].concat(), |pieces| assert!(pieces.is_cut()));
    }

    #[test]
    fn what_is_not_understood_is_let_be() {
        both_ways("video/mp2t", &[0x47; 100], |pieces| assert!(!pieces.is_cut()));
        both_ways("video/mp4", &[0, 0, 0, 3, b'f', b'r', b'e', b'e', 1], |pieces| assert!(!pieces.is_cut()));
        both_ways("video/webm", &[0; 20], |pieces| assert!(!pieces.is_cut()));
    }
}
