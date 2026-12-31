//! What two sides agree on by the descriptions they send each other (JSEP, RFC 9429), as the
//! WebRTC standard has pages see it. No network and no clock here: what is agreed comes out as a
//! `Plan` for `transport`.

use crate::codecs::{self, Codec, Extension};
use crate::sdp::{Attribute, Attributes, Description, Format, Section};
use crate::{random_hex, random_name, Kind};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    Both,
    Send,
    Receive,
    None,
}

impl Way {
    pub const fn new(sends: bool, receives: bool) -> Self {
        match (sends, receives) {
            (true, true) => Self::Both,
            (true, false) => Self::Send,
            (false, true) => Self::Receive,
            _ => Self::None,
        }
    }
    pub const fn sends(self) -> bool {
        matches!(self, Self::Both | Self::Send)
    }
    pub const fn receives(self) -> bool {
        matches!(self, Self::Both | Self::Receive)
    }
    /// The same from the other side.
    pub const fn turned(self) -> Self {
        Self::new(self.receives(), self.sends())
    }
    pub const fn and(self, other: Self) -> Self {
        Self::new(self.sends() && other.sends(), self.receives() && other.receives())
    }
    pub const fn or(self, other: Self) -> Self {
        Self::new(self.sends() || other.sends(), self.receives() || other.receives())
    }
    fn name(self) -> &'static str {
        match self {
            Self::Both => "sendrecv",
            Self::Send => "sendonly",
            Self::Receive => "recvonly",
            Self::None => "inactive",
        }
    }
    fn of(name: &str) -> Self {
        match name {
            "sendonly" => Self::Send,
            "recvonly" => Self::Receive,
            "inactive" => Self::None,
            _ => Self::Both,
        }
    }
}

/// Which lines of an offer have a connection of their own, should the other side not know that all
/// can go by one (`bundlePolicy`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Bundling {
    /// The first of each kind.
    #[default]
    Balanced,
    All,
    First,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Type {
    Offer,
    Provisional,
    Answer,
    Rollback,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signaling {
    Stable,
    LocalOffer,
    RemoteOffer,
    LocalProvisional,
    RemoteProvisional,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Trouble {
    /// Not now: the state is another.
    State(String),
    Syntax(usize, String),
    /// It can't be used (says why).
    Invalid(String),
}

/// One way of sending a track: its size and what it may take.
#[derive(Clone, Debug, PartialEq)]
pub struct Encoding {
    pub rid: String,
    pub active: bool,
    pub max_bitrate: Option<u32>,
    pub max_framerate: Option<f64>,
    pub smaller_by: f64,
    pub ssrc: u32,
    pub again: u32,
}

impl Encoding {
    pub fn new(rid: &str) -> Self {
        Self { rid: rid.into(), active: true, max_bitrate: None, max_framerate: None, smaller_by: 1., ssrc: ssrc(), again: ssrc() }
    }
}

fn ssrc() -> u32 {
    loop {
        let ssrc = u32::from_str_radix(&random_hex()[..8], 16).unwrap_or(0);
        if ssrc > 0xff {
            return ssrc;
        }
    }
}

#[derive(Clone, Debug)]
pub struct Transceiver {
    pub id: u32,
    pub kind: Kind,
    pub mid: Option<String>,
    line: Option<usize>,
    /// What the page would like, and what is agreed.
    pub way: Way,
    pub agreed: Option<Way>,
    /// What the page was last told of the other side's track.
    told: Way,
    /// The page has stopped it; the other side knows that too.
    pub stopping: bool,
    pub stopped: bool,
    /// Made for a track (`addTrack()`): an offer's line of the same kind may take it.
    by_add_track: bool,
    by_remote: bool,
    /// The page's choice (`setCodecPreferences()`). Without the number for what is sent again if
    /// the page left that out.
    pub preferred: Vec<Codec>,
    /// All this side knows for it, as they have been agreed on: those come first. (None: nothing
    /// was agreed on yet.)
    known: Vec<Codec>,
    /// Whether the other side takes what is sent again.
    sends_again: bool,
    // What it sends.
    pub streams: Vec<String>,
    pub track: String,
    pub encodings: Vec<Encoding>,
    // What comes.
    pub remote_streams: Vec<String>,
    /// What is used, in the order of preference, with the numbers it has on the wire.
    pub send: Vec<Codec>,
    pub receive: Vec<Codec>,
    pub extensions: Vec<(u8, Way, String)>,
}

/// What a remote description means for the page.
#[derive(Clone, Debug, PartialEq)]
pub struct Told {
    pub id: u32,
    pub new: bool,
    /// Something comes now.
    pub comes: bool,
    /// The page is told by a `track` event.
    pub fires: bool,
    pub streams: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Secret {
    pub name: String,
    pub word: String,
}

impl Secret {
    fn new() -> Self {
        Self { name: random_hex()[..8].into(), word: random_hex() }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Line {
    Media {
        mid: String,
        kind: Kind,
        way: Way,
        /// Those used, by the numbers on the wire.
        codecs: Vec<Codec>,
        extensions: Vec<(u8, String)>,
        sends: Vec<(String, u32, u32)>,
        comes: Vec<(u32, Option<u32>)>,
    },
    Data {
        mid: String,
        largest: u32,
    },
    Nothing {
        mid: String,
        kind: String,
    },
}

/// What is to be done once both sides have said their part.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub offered: bool,
    /// This side begins the encryption.
    pub begins: bool,
    pub own: Secret,
    pub other: Secret,
    pub other_is_lite: bool,
    pub fingerprint: String,
    pub lines: Vec<Line>,
    /// All this side knows, with the numbers they have now, used here or not.
    pub known: Vec<Codec>,
    pub known_extensions: Vec<(u8, String)>,
}

#[derive(Clone, Debug)]
struct Slot {
    mid: String,
    kind: String,
    refused: bool,
}

#[derive(Clone, Debug)]
struct Given {
    kind: Type,
    description: Description,
    text: String,
    secret: String,
}

#[derive(Clone)]
struct Before {
    transceivers: Vec<Transceiver>,
    slots: Vec<Slot>,
    codecs: Vec<Codec>,
    extensions: Vec<Extension>,
    own: Secret,
    restart: bool,
}

pub struct Negotiator {
    pub state: Signaling,
    pub transceivers: Vec<Transceiver>,
    next: u32,
    slots: Vec<Slot>,
    current: [Option<Given>; 2],
    pending: [Option<Given>; 2],
    codecs: Vec<Codec>,
    extensions: Vec<Extension>,
    /// Numbers of header extensions that were ever used: they don't get another meaning.
    extension_numbers: BTreeSet<u8>,
    pub bundling: Bundling,
    own: Secret,
    restart: bool,
    fingerprint: String,
    begins: Option<bool>,
    offered: Option<bool>,
    pub wants_data: bool,
    session: u64,
    version: u64,
    cname: String,
    /// Which transceiver each line of the last offer made is for.
    meant: Vec<Option<u32>>,
    last_offer: String,
    last_answer: String,
    before: Option<Before>,
    /// This side's secret of the last round that was agreed on.
    agreed_own: Option<Secret>,
    candidates: Vec<(String, String)>,
    complete: Vec<String>,
}

const LOCAL: usize = 0;
const REMOTE: usize = 1;
/// What a message through a data channel may hold that comes here, as Firefox says it.
const LARGEST_SAID: u32 = 0x3fff_ffff;
/// And what one may truly hold: it is put together whole, in memory, before a page has it. A
/// longer one ends the connection. (Chromium sends 256 KiB at most.)
pub const LARGEST_MESSAGE: u32 = 64 << 20;
/// And one that goes: as much as is taken at once for the line.
pub const LARGEST_SENT: u32 = 1 << 20;
const DATA: &str = "application";

/// Header extensions of one and of two bytes may be in the same stream.
const MIXED: &str = "extmap-allow-mixed";

/// What a line for sound or pictures is made of.
struct Making<'a> {
    mid: &'a str,
    way: Way,
    codecs: &'a [Codec],
    extensions: &'a [(u8, Way, &'static str)],
    feedback: &'a [(u8, Vec<String>)],
    setup: &'a str,
    layers: &'a [String],
    mixed: bool,
    sends_again: bool,
}

/// The number under which a format's packets are sent again.
fn again_of(formats: &[Format], number: u8) -> Option<u8> {
    let is_again = |a: &&Format| a.name.eq_ignore_ascii_case("rtx") && a.parameter("apt").and_then(|n| n.parse().ok()) == Some(number);
    formats.iter().find(is_again).map(|a| a.number)
}

/// Those both sides know, with the other side's numbers, and in its order (`own_order`: in this
/// side's). What others are wrapped in comes last.
fn common(mine: &[Codec], own_order: bool, formats: &[Format]) -> Vec<Codec> {
    let mut all: Vec<Codec> = Vec::new();
    for f in formats {
        let Some(c) = mine.iter().find(|c| c.is(f)) else { continue };
        if all.iter().any(|known| known.is_same(c)) {
            continue;
        }
        all.push(Codec { number: f.number, again: c.again.and_then(|_| again_of(formats, f.number)), ..*c });
    }
    if own_order {
        all.sort_by_key(|c| mine.iter().position(|m| m.is_same(c)));
    }
    all.sort_by_key(Codec::is_wrapping);
    // (Nothing mends without a wrapping to go in.)
    if !all.iter().any(|c| c.name == "red") {
        all.retain(|c| c.name != "ulpfec");
    }
    all
}

/// With the number the other side gives it, and the ways it is used now.
fn common_extensions(own: &[Extension], theirs: &Section) -> Vec<(u8, Way, Extension)> {
    let of = |(number, way, name): (u8, String, String)| {
        let own = own.iter().find(|e| e.name == name && number > 0)?;
        let way = Way::of(&way).turned().and(own.way);
        (way != Way::None).then(|| (number, way, own.clone()))
    };
    theirs.extensions().into_iter().filter_map(of).collect()
}

impl Negotiator {
    /// `codecs` are those that this computer can use.
    pub fn new(codecs: Vec<Codec>, fingerprint: String) -> Self {
        Self {
            state: Signaling::Stable,
            transceivers: Vec::new(),
            next: 0,
            slots: Vec::new(),
            current: [None, None],
            pending: [None, None],
            codecs,
            extensions: codecs::EXTENSIONS.to_vec(),
            extension_numbers: codecs::EXTENSIONS.iter().map(|e| e.number).collect(),
            bundling: Bundling::default(),
            own: Secret::new(),
            restart: false,
            fingerprint,
            begins: None,
            offered: None,
            wants_data: false,
            session: u64::from_str_radix(&random_hex()[..15], 16).unwrap_or(1),
            version: 0,
            cname: random_name(),
            meant: Vec::new(),
            last_offer: String::new(),
            last_answer: String::new(),
            before: None,
            agreed_own: None,
            candidates: Vec::new(),
            complete: Vec::new(),
        }
    }

    pub fn cname(&self) -> &str {
        &self.cname
    }

    pub fn own_secret(&self) -> &Secret {
        &self.own
    }

    pub fn transceiver(&self, id: u32) -> Option<&Transceiver> {
        self.transceivers.iter().find(|t| t.id == id)
    }
    pub fn transceiver_mut(&mut self, id: u32) -> Option<&mut Transceiver> {
        self.transceivers.iter_mut().find(|t| t.id == id)
    }

    pub fn add_transceiver(&mut self, kind: Kind, way: Way, by_add_track: bool) -> u32 {
        self.next += 1;
        self.transceivers.push(Transceiver {
            id: self.next,
            kind,
            mid: None,
            line: None,
            way,
            agreed: None,
            told: Way::None,
            stopping: false,
            stopped: false,
            by_add_track,
            by_remote: false,
            preferred: Vec::new(),
            known: Vec::new(),
            sends_again: true,
            streams: Vec::new(),
            track: random_name(),
            encodings: vec![Encoding::new("")],
            remote_streams: Vec::new(),
            send: Vec::new(),
            receive: Vec::new(),
            extensions: Vec::new(),
        });
        self.next
    }

    /// One that a new track can take over (`addTrack()`): nothing was ever sent by it.
    pub fn free_for(&self, kind: Kind, was_used: impl Fn(u32) -> bool) -> Option<u32> {
        self.transceivers.iter().find(|t| t.kind == kind && !t.stopping && !t.stopped && !was_used(t.id)).map(|t| t.id)
    }

    /// (A transceiver that came by a remote offer is the page's as well once it uses it.)
    pub fn is_used_by_page(&mut self, id: u32) {
        if let Some(t) = self.transceiver_mut(id) {
            t.by_remote = false;
            t.by_add_track = true;
        }
    }

    pub fn restart_ice(&mut self) {
        self.restart = true;
    }

    pub fn remote_is_set(&self) -> bool {
        self.pending[REMOTE].is_some() || self.current[REMOTE].is_some()
    }

    /// Whether the other side takes candidates one by one.
    pub fn can_trickle(&self) -> Option<bool> {
        let remote = self.pending[REMOTE].as_ref().or(self.current[REMOTE].as_ref())?;
        let d = &remote.description;
        let says = |a: &Attributes| a.all("ice-options").any(|v| v.split_ascii_whitespace().any(|w| w == "trickle"));
        Some(says(&d.attributes) || d.sections.iter().any(|s| says(&s.attributes)))
    }

    // ---- making descriptions ----

    fn head(&self, mixed: bool) -> Description {
        let mut attributes = Attributes::default();
        if mixed {
            attributes.push(MIXED, "");
        }
        attributes.push("fingerprint", format!("sha-256 {}", self.fingerprint));
        Description { origin: format!("mozilla...THIS_IS_SDPARTA-99.0 {} {} IN IP4 0.0.0.0", self.session, self.version), attributes, sections: Vec::new() }
    }

    fn finish(&self, mut description: Description) -> String {
        let refused = |s: &&Section| !s.is_refused();
        let mids: Vec<&str> = description.sections.iter().filter(refused).filter_map(Section::mid).collect();
        let group = format!("BUNDLE {}", mids.join(" "));
        if !mids.is_empty() {
            description.attributes.push("group", group);
        }
        description.attributes.push("ice-options", "trickle");
        description.attributes.push("msid-semantic", "WMS *");
        // (The ways to here that are known go into the next description, too.)
        if self.current[LOCAL].as_ref().is_some_and(|given| given.secret == self.own.name) {
            self.add_candidates(&mut description, &self.own.name);
        }
        description.text()
    }

    /// Those lines that have no connection of their own but for one who can't have all go by one.
    fn bundle(&self, description: &mut Description) {
        let mut seen: Vec<String> = Vec::new();
        for section in description.sections.iter_mut().filter(|s| !s.is_refused()) {
            let goes_along = match self.bundling {
                Bundling::All => false,
                Bundling::First => !seen.is_empty(),
                Bundling::Balanced => seen.contains(&section.kind),
            };
            seen.push(section.kind.clone());
            if goes_along {
                section.port = 0;
                section.attributes.0.insert(0, Attribute { name: "bundle-only".into(), value: String::new() });
            }
        }
    }

    fn refused(kind: &str, mid: &str, formats: Vec<String>) -> Section {
        let mut attributes = Attributes::default();
        attributes.push("inactive", "");
        if !mid.is_empty() {
            attributes.push("mid", mid);
        }
        // (What it says of its codecs is always the same, as in Firefox; only of a kind that
        // isn't known are the formats said again.)
        let (protocol, formats) = match kind {
            "audio" => ("UDP/TLS/RTP/SAVPF", vec!["0".into()]),
            "video" => ("UDP/TLS/RTP/SAVPF", vec!["120".into()]),
            DATA => ("UDP/DTLS/SCTP", vec!["webrtc-datachannel".into()]),
            _ => ("UDP/TLS/RTP/SAVPF", if formats.is_empty() { vec!["0".into()] } else { formats }),
        };
        match kind {
            "audio" => attributes.push("rtpmap", "0 PCMU/8000"),
            "video" => attributes.push("rtpmap", "120 VP8/90000"),
            _ => {}
        }
        Section { kind: kind.into(), port: 0, protocol: protocol.into(), formats, attributes }
    }

    fn data(&self, mid: &str, setup: &str, mixed: bool) -> Section {
        let mut a = Attributes::default();
        a.push("sendrecv", "");
        if mixed {
            a.push(MIXED, "");
        }
        a.push("ice-pwd", &*self.own.word);
        a.push("ice-ufrag", &*self.own.name);
        a.push("mid", mid);
        a.push("setup", setup);
        a.push("sctp-port", "5000");
        a.push("max-message-size", LARGEST_SAID.to_string());
        Section { kind: DATA.into(), port: 9, protocol: "UDP/DTLS/SCTP".into(), formats: vec!["webrtc-datachannel".into()], attributes: a }
    }

    fn media(&self, t: &Transceiver, making: Making) -> Section {
        let Making { mid, way, codecs, extensions, feedback, setup, layers, mixed, sends_again } = making;
        let mut a = Attributes::default();
        let video = t.kind == Kind::Video;
        a.push(way.name(), "");
        for (number, way, name) in extensions {
            let way = match way {
                Way::Receive => "/recvonly",
                Way::Send => "/sendonly",
                _ => "",
            };
            a.push("extmap", format!("{number}{way} {name}"));
        }
        if mixed {
            a.push(MIXED, "");
        }
        let formats: Vec<String> = codecs.iter().flat_map(|c| [Some(c.number), c.again]).flatten().map(|n| n.to_string()).collect();
        // (In the order Firefox has them: H.264's and AV1's own come first.)
        let is_first = |c: &&Codec| matches!(c.name, "H264" | "AV1");
        let own = |a: &mut Attributes, c: &Codec| {
            if !c.parameters.is_empty() {
                a.push("fmtp", format!("{} {}", c.number, c.parameters));
            }
        };
        codecs.iter().filter(is_first).for_each(|c| own(&mut a, c));
        for c in codecs {
            if !is_first(&c) {
                own(&mut a, c);
            }
            if let Some(number) = c.again {
                a.push("fmtp", format!("{number} apt={}", c.number));
            }
        }
        a.push("ice-pwd", &*self.own.word);
        a.push("ice-ufrag", &*self.own.name);
        a.push("mid", mid);
        if way.sends() {
            if t.streams.is_empty() {
                a.push("msid", format!("- {}", t.track));
            }
            for stream in &t.streams {
                a.push("msid", format!("{stream} {}", t.track));
            }
            for rid in layers {
                a.push("rid", format!("{rid} send"));
            }
        }
        for (number, what) in feedback {
            for what in what {
                a.push("rtcp-fb", format!("{number} {what}"));
            }
        }
        a.push("rtcp-mux", "");
        if video {
            a.push("rtcp-rsize", "");
        }
        for c in codecs {
            let channels = if c.kind == Kind::Audio && !matches!(c.name, "PCMU" | "PCMA") { format!("/{}", c.channels) } else { String::new() };
            a.push("rtpmap", format!("{} {}/{}{channels}", c.number, c.name, c.clock));
            if let Some(number) = c.again {
                a.push("rtpmap", format!("{number} rtx/{}", c.clock));
            }
        }
        a.push("setup", setup);
        if way.sends() && !layers.is_empty() {
            a.push("simulcast", format!("send {}", layers.join(";")));
        }
        // (Where nothing is sent there is a number all the same: what is said of what comes is said under it.)
        let again = video && sends_again && way.sends();
        let encodings = if way.sends() { &t.encodings[..] } else { t.encodings.get(..1).unwrap_or_default() };
        for e in encodings {
            for ssrc in [Some(e.ssrc), again.then_some(e.again)].into_iter().flatten() {
                a.push("ssrc", format!("{ssrc} cname:{}", self.cname));
            }
        }
        for e in encodings.iter().filter(|_| again) {
            a.push("ssrc-group", format!("FID {} {}", e.ssrc, e.again));
        }
        Section { kind: t.kind.name().into(), port: 9, protocol: "UDP/TLS/RTP/SAVPF".into(), formats, attributes: a }
    }

    /// All this side knows for it, with the numbers they have by now.
    fn known(&self, t: &Transceiver) -> Vec<Codec> {
        if t.known.is_empty() {
            self.codecs.iter().filter(|c| c.kind == t.kind).copied().collect()
        } else {
            t.known.clone()
        }
    }

    /// What may come: all, or the page's choice.
    fn own_codecs(&self, t: &Transceiver) -> Vec<Codec> {
        let known = self.known(t);
        if t.preferred.is_empty() {
            return known;
        }
        let chosen = |p: &Codec| known.iter().find(|c| c.is_same(p)).map(|c| Codec { again: c.again.filter(|_| p.again.is_some()), ..*c });
        t.preferred.iter().filter_map(chosen).collect()
    }

    /// What can be sent: the page's choice comes first, but the other side may want another.
    fn codecs_to_send(&self, t: &Transceiver) -> Vec<Codec> {
        let mut known = self.known(t);
        known.sort_by_key(|c| t.preferred.iter().position(|p| c.is_same(p)).unwrap_or(t.preferred.len()));
        known
    }

    /// The header extensions for a line, in this side's order. `layers`: several sizes are sent.
    fn own_extensions(&mut self, kind: Kind, layers: bool) -> Vec<Extension> {
        if kind == Kind::Video {
            self.want_extension(codecs::DEPENDENCIES, if layers { Way::Both } else { Way::Receive });
            if layers {
                self.want_extension(codecs::RID, Way::Send);
                self.want_extension(codecs::RID_AGAIN, Way::Send);
            }
        }
        self.extensions.iter().filter(|e| e.kind.is_none_or(|k| k == kind)).cloned().collect()
    }

    fn want_extension(&mut self, name: &'static str, way: Way) {
        if let Some(known) = self.extensions.iter_mut().find(|e| e.name == name) {
            known.way = known.way.or(way);
            return;
        }
        let number = self.new_extension_number();
        self.extensions.push(Extension { kind: Some(Kind::Video), number, way, name });
    }

    fn new_extension_number(&mut self) -> u8 {
        let number = (1..=u8::MAX).find(|n| !self.extension_numbers.contains(n)).unwrap_or(u8::MAX);
        self.extension_numbers.insert(number);
        number
    }

    /// Whether a line of the last answer had header extensions of both lengths mixed.
    fn was_mixed(&self, at: usize) -> bool {
        let answer = self.current.iter().flatten().find(|given| given.kind == Type::Answer);
        answer.is_some_and(|a| a.description.sections.get(at).is_some_and(|s| s.attribute(&a.description, MIXED).is_some()))
    }

    fn own_feedback(codecs: &[Codec]) -> Vec<(u8, Vec<String>)> {
        let of = |c: &Codec| if c.kind == Kind::Video { codecs::FEEDBACK.map(str::to_owned).to_vec() } else { vec!["transport-cc".to_owned()] };
        codecs.iter().filter(|c| c.name != "telephone-event").map(|c| (c.number, of(c))).collect()
    }

    fn new_mid(&self, taken: &[String]) -> String {
        let is_taken = |mid: &str| {
            taken.iter().any(|m| m == mid) || self.slots.iter().any(|s| s.mid == mid) || self.transceivers.iter().any(|t| t.mid.as_deref() == Some(mid))
        };
        (0u32..).map(|n| n.to_string()).find(|mid| !is_taken(mid)).unwrap_or_default()
    }

    pub fn create_offer(&mut self, restart: bool) -> String {
        if (restart || self.restart) && self.current[LOCAL].is_some() && self.state == Signaling::Stable {
            // (Already others than the last description's, if it is asked for twice.)
            if self.current[LOCAL].as_ref().is_some_and(|given| given.secret == self.own.name) {
                self.own = Secret::new();
            }
        }
        let mut description = self.head(true);
        let mut meant: Vec<Option<u32>> = Vec::new();
        let mut mids: Vec<String> = Vec::new();
        let mut unplaced: Vec<u32> = self.transceivers.iter().filter(|t| t.line.is_none() && !t.stopping && !t.stopped).map(|t| t.id).collect();
        for (at, slot) in self.slots.clone().iter().enumerate() {
            let of_line = self.transceivers.iter().find(|t| t.line == Some(at)).map(|t| (t.id, t.stopping || t.stopped));
            if slot.kind == DATA && !slot.refused {
                description.sections.push(self.data(&slot.mid, "actpass", self.was_mixed(at)));
                meant.push(None);
                continue;
            }
            match of_line {
                Some((id, false)) => {
                    description.sections.extend(self.offer_of(id, &slot.mid, at));
                    meant.push(Some(id));
                }
                // (A line that both sides have given up is for the next that needs one.)
                _ if slot.refused && !unplaced.is_empty() => {
                    let id = unplaced.remove(0);
                    let mid = self.new_mid(&mids);
                    description.sections.extend(self.offer_of(id, &mid, at));
                    mids.push(mid);
                    meant.push(Some(id));
                }
                of_line => {
                    description.sections.push(Self::refused(&slot.kind, &slot.mid, Vec::new()));
                    meant.push(of_line.map(|(id, _)| id));
                }
            }
        }
        for id in unplaced {
            let mid = self.new_mid(&mids);
            let at = description.sections.len();
            description.sections.extend(self.offer_of(id, &mid, at));
            mids.push(mid);
            meant.push(Some(id));
        }
        if self.wants_data && !self.slots.iter().any(|s| s.kind == DATA && !s.refused) {
            let mid = self.new_mid(&mids);
            description.sections.push(self.data(&mid, "actpass", self.was_mixed(description.sections.len())));
            meant.push(None);
        }
        self.bundle(&mut description);
        self.meant = meant;
        self.last_offer = self.finish(description);
        self.last_offer.clone()
    }

    fn offer_of(&mut self, id: u32, mid: &str, at: usize) -> Option<Section> {
        let layers = |t: &Transceiver| t.encodings.iter().map(|e| e.rid.clone()).filter(|rid| !rid.is_empty()).collect::<Vec<String>>();
        let (kind, layers) = self.transceiver(id).map(|t| (t.kind, if t.way.sends() { layers(t) } else { Vec::new() }))?;
        let extensions: Vec<_> = self.own_extensions(kind, layers.len() > 1).into_iter().map(|e| (e.number, e.way, e.name)).collect();
        let t = self.transceiver(id)?;
        let codecs = self.own_codecs(t);
        Some(self.media(
            t,
            Making {
                mid,
                way: t.way,
                codecs: &codecs,
                extensions: &extensions,
                feedback: &Self::own_feedback(&codecs),
                setup: "actpass",
                layers: &layers,
                mixed: self.was_mixed(at),
                sends_again: t.sends_again,
            },
        ))
    }

    pub fn create_answer(&mut self) -> Result<String, Trouble> {
        let offer = match (&self.pending[REMOTE], self.state) {
            (Some(offer), Signaling::RemoteOffer | Signaling::LocalProvisional) => offer.description.clone(),
            _ => return Err(Trouble::State("There is no offer to answer".into())),
        };
        self.choose_own_for_answer();
        let mut description = self.head(offer.attributes.has(MIXED));
        for (at, theirs) in offer.sections.iter().enumerate() {
            let mid = self.slots.get(at).map(|s| s.mid.clone()).unwrap_or_default();
            let setup = match (theirs.attribute(&offer, "setup"), self.begins) {
                (Some("active"), _) => "passive",
                (Some("passive"), _) => "active",
                (_, Some(false)) => "passive",
                _ => "active",
            };
            let mixed = theirs.attribute(&offer, MIXED).is_some();
            if theirs.kind == DATA {
                let is_known = !theirs.is_refused() && theirs.protocol.contains("SCTP");
                description.sections.push(if is_known { self.data(&mid, setup, mixed) } else { Self::refused(DATA, &mid, theirs.formats.clone()) });
                continue;
            }
            let refuse = || Self::refused(&theirs.kind, &mid, theirs.formats.iter().take(1).cloned().collect());
            let id = self.transceivers.iter().find(|t| t.line == Some(at) && !theirs.is_refused() && !t.stopping && !t.stopped).map(|t| t.id);
            let section = id.and_then(|id| self.answer_of(id, &mid, &offer, theirs, setup, mixed));
            description.sections.push(section.unwrap_or_else(refuse));
        }
        self.last_answer = self.finish(description);
        Ok(self.last_answer.clone())
    }

    /// The own secret changes with an answer if the other side's has, which starts the search for
    /// a way over, and only then: one that was made for an offer that never was set is none.
    fn choose_own_for_answer(&mut self) {
        let (Some(offer), Some(known), Some(agreed)) = (&self.pending[REMOTE], &self.current[REMOTE], self.agreed_own.clone()) else { return };
        if offer.secret == known.secret {
            self.own = agreed;
        } else if self.own.name == agreed.name {
            self.own = Secret::new();
        }
    }

    /// (None: there is nothing that both sides know.)
    fn answer_of(&mut self, id: u32, mid: &str, offer: &Description, theirs: &Section, setup: &str, mixed: bool) -> Option<Section> {
        let wanted = theirs.layers("recv");
        let layers = |t: &Transceiver| t.encodings.iter().map(|e| e.rid.clone()).filter(|rid| !rid.is_empty() && wanted.contains(rid)).collect();
        let (kind, layers): (Kind, Vec<String>) = self.transceiver(id).map(|t| (t.kind, layers(t)))?;
        let own = self.own_extensions(kind, layers.len() > 1);
        let extensions: Vec<_> = common_extensions(&own, theirs).into_iter().map(|(number, _, e)| (number, e.way, e.name)).collect();
        let t = self.transceiver(id)?;
        let formats = theirs.media_formats();
        let codecs = common(&self.own_codecs(t), !t.preferred.is_empty(), &formats);
        if !codecs.iter().any(Codec::is_whole) {
            return None;
        }
        // (The layers it sends, should it offer several, are not taken: Firefox does not say it would, and then one comes.)
        let mine = |c: &Codec| if c.kind == Kind::Video { &codecs::FEEDBACK[..] } else { &codecs::FEEDBACK[4..] };
        let feedback: Vec<(u8, Vec<String>)> = codecs
            .iter()
            .map(|c| {
                let of = formats.iter().find(|f| f.number == c.number).map(|f| f.feedback.clone()).unwrap_or_default();
                (c.number, mine(c).iter().filter(|f| of.iter().any(|o| o == *f)).map(|f| (*f).to_owned()).collect())
            })
            .collect();
        let sends_again = common(&self.codecs_to_send(t), true, &formats).iter().any(|c| c.again.is_some());
        let way = t.way.and(Way::of(theirs.direction(offer)).turned());
        let making = Making { mid, way, codecs: &codecs, extensions: &extensions, feedback: &feedback, setup, layers: &layers, mixed, sends_again };
        Some(self.media(t, making))
    }

    // ---- taking descriptions ----

    /// The text as it is taken for "the one made last" where the page gives none.
    pub fn implied(&mut self) -> Result<(Type, String), Trouble> {
        match self.state {
            Signaling::Stable | Signaling::LocalOffer | Signaling::RemoteProvisional => Ok((Type::Offer, self.create_offer(false))),
            _ => Ok((Type::Answer, self.create_answer()?)),
        }
    }

    pub fn last(&self, kind: Type) -> &str {
        if kind == Type::Offer {
            &self.last_offer
        } else {
            &self.last_answer
        }
    }

    pub fn set_local(&mut self, kind: Type, text: &str) -> Result<Option<Plan>, Trouble> {
        use Signaling::*;
        match (kind, self.state) {
            (Type::Rollback, LocalOffer | LocalProvisional) => {
                self.roll_back();
                return Ok(None);
            }
            (Type::Offer, Stable | LocalOffer) | (Type::Answer | Type::Provisional, RemoteOffer | LocalProvisional) => {}
            _ => return Err(Trouble::State(format!("Not in the state {:?}", self.state))),
        }
        let description = Description::parse(text).map_err(|e| Trouble::Syntax(e.line, e.what))?;
        if kind == Type::Offer {
            if description.sections.len() != self.meant.len() {
                return Err(Trouble::Invalid("It is not the offer that was made".into()));
            }
            self.remember();
            for (at, section) in description.sections.iter().enumerate() {
                let slot = Slot { mid: section.mid().unwrap_or_default().into(), kind: section.kind.clone(), refused: section.is_refused() };
                let meant = self.meant[at];
                if let Some(old) = self.slots.get(at).filter(|old| old.mid != slot.mid).cloned() {
                    self.transceivers.iter_mut().filter(|t| t.mid.as_deref() == Some(&old.mid)).for_each(|t| (t.mid, t.line) = (None, None));
                }
                if let Some(t) = meant.and_then(|id| self.transceiver_mut(id)) {
                    (t.mid, t.line) = (Some(slot.mid.clone()), Some(at));
                }
                match self.slots.get_mut(at) {
                    Some(old) => *old = slot,
                    None => self.slots.push(slot),
                }
            }
            self.pending[LOCAL] = Some(self.given(kind, description, text));
            self.state = LocalOffer;
            return Ok(None);
        }
        let offer = self.pending[REMOTE].as_ref().map(|o| o.description.clone()).ok_or_else(|| Trouble::State("There is no offer".into()))?;
        if offer.sections.len() != description.sections.len() {
            return Err(Trouble::Invalid("It does not answer the offer".into()));
        }
        let plan = self.agree(&description, &offer, false)?;
        let given = self.given(kind, description, text);
        self.settle(LOCAL, given, kind == Type::Answer);
        Ok(Some(plan))
    }

    pub fn set_remote(&mut self, kind: Type, text: &str) -> Result<(Option<Plan>, Vec<Told>), Trouble> {
        use Signaling::*;
        match (kind, self.state) {
            (Type::Rollback, RemoteOffer | RemoteProvisional) => {
                let told = self.roll_back();
                return Ok((None, told));
            }
            // (An offer while this side's own is out: that one is taken back.)
            (Type::Offer, Stable | RemoteOffer | LocalOffer) | (Type::Answer | Type::Provisional, LocalOffer | RemoteProvisional) => {}
            _ => return Err(Trouble::State(format!("Not in the state {:?}", self.state))),
        }
        let description = Description::parse(text).map_err(|e| Trouble::Syntax(e.line, e.what))?;
        self.check(&description)?;
        if kind == Type::Offer {
            if self.state == LocalOffer {
                self.roll_back();
            }
            self.check_lines(&description)?;
            self.remember();
            self.place(&description);
            let told = self.tell(&description);
            let given = self.given(kind, description, text);
            self.pending[REMOTE] = Some(given);
            self.state = RemoteOffer;
            return Ok((None, told));
        }
        let offer = self.pending[LOCAL].as_ref().map(|o| o.description.clone()).ok_or_else(|| Trouble::State("There is no offer".into()))?;
        if offer.sections.len() != description.sections.len() {
            return Err(Trouble::Invalid("It does not answer the offer: it has another number of lines".into()));
        }
        if offer.sections.iter().zip(&description.sections).any(|(a, b)| a.kind != b.kind) {
            return Err(Trouble::Invalid("It does not answer the offer: its lines are of other kinds".into()));
        }
        let plan = self.agree(&offer, &description, true)?;
        let told = self.tell(&description);
        let given = self.given(kind, description, text);
        self.settle(REMOTE, given, kind == Type::Answer);
        Ok((Some(plan), told))
    }

    fn given(&self, kind: Type, description: Description, text: &str) -> Given {
        Given {
            kind,
            secret: description.sections.iter().find_map(|s| s.attribute(&description, "ice-ufrag")).unwrap_or_default().to_owned(),
            description,
            text: text.to_owned(),
        }
    }

    /// What can be said of one of the other side's, whatever is in it.
    fn check(&self, d: &Description) -> Result<(), Trouble> {
        let used: Vec<&Section> = d.sections.iter().filter(|s| !s.is_refused()).collect();
        for s in &used {
            for (name, what) in [("ice-ufrag", "no ice-ufrag"), ("ice-pwd", "no ice-pwd"), ("fingerprint", "no fingerprint")] {
                // (With one connection for all, it may be at the first line only.)
                if s.attribute(d, name).is_none() && !used.iter().any(|other| other.attributes.has(name)) {
                    return Err(Trouble::Invalid(format!("A line has {what}")));
                }
            }
        }
        Ok(())
    }

    fn check_lines(&self, d: &Description) -> Result<(), Trouble> {
        if d.sections.len() < self.slots.len() {
            return Err(Trouble::Invalid("It has fewer lines than the last one".into()));
        }
        for (slot, s) in self.slots.iter().zip(&d.sections) {
            if slot.kind != s.kind && !slot.refused {
                return Err(Trouble::Invalid("Its lines are in another order than the last one's".into()));
            }
        }
        Ok(())
    }

    fn remember(&mut self) {
        if self.before.is_none() {
            self.before = Some(Before {
                transceivers: self.transceivers.clone(),
                slots: self.slots.clone(),
                codecs: self.codecs.clone(),
                extensions: self.extensions.clone(),
                own: self.own.clone(),
                restart: self.restart,
            });
        }
    }

    /// Back to where both sides last agreed.
    fn roll_back(&mut self) -> Vec<Told> {
        let mut told = Vec::new();
        if let Some(before) = self.before.take() {
            for t in &mut self.transceivers {
                match before.transceivers.iter().find(|b| b.id == t.id) {
                    Some(b) => {
                        (t.mid, t.line, t.agreed) = (b.mid.clone(), b.line, b.agreed);
                        (t.send, t.receive, t.extensions) = (b.send.clone(), b.receive.clone(), b.extensions.clone());
                        if t.told != b.told || t.remote_streams != b.remote_streams {
                            told.push(Told {
                                id: t.id,
                                new: false,
                                comes: b.told.receives(),
                                fires: b.told.receives() && !t.told.receives(),
                                streams: b.remote_streams.clone(),
                            });
                        }
                        (t.told, t.remote_streams) = (b.told, b.remote_streams.clone());
                    }
                    None => {
                        if t.told.receives() {
                            told.push(Told { id: t.id, new: false, comes: false, fires: false, streams: Vec::new() });
                        }
                        (t.mid, t.line, t.told) = (None, None, Way::None);
                        t.remote_streams.clear();
                    }
                }
            }
            self.transceivers.retain(|t| !t.by_remote || before.transceivers.iter().any(|b| b.id == t.id));
            (self.slots, self.codecs, self.extensions) = (before.slots, before.codecs, before.extensions);
            (self.own, self.restart) = (before.own, before.restart);
        }
        self.pending = [None, None];
        self.state = Signaling::Stable;
        told
    }

    /// Finds a transceiver for every line of an offer, or makes one.
    fn place(&mut self, offer: &Description) {
        for (at, s) in offer.sections.iter().enumerate() {
            let mid = s.mid().map(str::to_owned).unwrap_or_else(|| {
                let known = self.slots.get(at).map(|slot| slot.mid.clone()).filter(|m| !m.is_empty());
                known.unwrap_or_else(|| self.new_mid(&[]))
            });
            let slot = Slot { mid: mid.clone(), kind: s.kind.clone(), refused: s.is_refused() };
            if self.slots.get(at).is_some_and(|old| old.mid != mid) {
                self.transceivers.iter_mut().filter(|t| t.line == Some(at)).for_each(|t| (t.mid, t.line) = (None, None));
            }
            match self.slots.get_mut(at) {
                Some(old) => *old = slot,
                None => self.slots.push(slot),
            }
            let kind = match &*s.kind {
                "audio" => Kind::Audio,
                "video" => Kind::Video,
                _ => continue,
            };
            let known = self.transceivers.iter().position(|t| t.line == Some(at));
            let is_free = |t: &Transceiver| t.by_add_track && t.kind == kind && t.line.is_none() && !t.stopping && !t.stopped;
            let sends = Way::of(s.direction(offer)).receives();
            let found = known.or_else(|| if sends && !s.is_refused() { self.transceivers.iter().position(is_free) } else { None });
            let index = match found {
                Some(index) => index,
                None => {
                    let id = self.add_transceiver(kind, Way::Receive, false);
                    if let Some(t) = self.transceiver_mut(id) {
                        t.by_remote = true;
                    }
                    self.transceivers.len() - 1
                }
            };
            let t = &mut self.transceivers[index];
            (t.mid, t.line) = (Some(mid), Some(at));
            if s.is_refused() {
                (t.stopping, t.stopped, t.agreed) = (true, true, None);
            }
        }
        for t in &self.transceivers {
            debug_assert!(t.line.is_none_or(|line| line < self.slots.len()));
        }
    }

    /// What was agreed on a line keeps its numbers, there and on the lines to come. Whatever had
    /// one of them gets another.
    fn take_numbers(&mut self, agreed: &[Codec]) {
        let taken: Vec<u8> = agreed.iter().flat_map(|c| [Some(c.number), c.again]).flatten().collect();
        let mut used: BTreeSet<u8> = self.codecs.iter().flat_map(|c| [Some(c.number), c.again]).flatten().chain(taken.iter().copied()).collect();
        let mut another = |old: u8| {
            if !taken.contains(&old) {
                return old;
            }
            let new = (96..=127).chain(35..=63).find(|n| !used.contains(n)).unwrap_or(old);
            used.insert(new);
            new
        };
        for own in &mut self.codecs {
            let now = agreed.iter().find(|c| c.is_same(own));
            own.number = now.map_or_else(|| another(own.number), |c| c.number);
            own.again = now.and_then(|c| c.again).or_else(|| own.again.map(&mut another));
        }
    }

    fn take_extension_numbers(&mut self, answer: &Section) {
        for (number, _, name) in answer.extensions() {
            for at in 0..self.extensions.len() {
                if self.extensions[at].name == name {
                    self.extensions[at].number = number;
                    self.extension_numbers.insert(number);
                } else if self.extensions[at].number == number {
                    self.extensions[at].number = self.new_extension_number();
                }
            }
        }
    }

    /// What the page hears of the other side's tracks.
    fn tell(&mut self, d: &Description) -> Vec<Told> {
        let mut told = Vec::new();
        for (at, s) in d.sections.iter().enumerate() {
            let Some(t) = self.transceivers.iter_mut().find(|t| t.line == Some(at)) else { continue };
            let comes = !s.is_refused() && Way::of(s.direction(d)).sends() && !t.stopped;
            let streams = if comes { s.stream_names().map(|(streams, _)| streams).unwrap_or_default() } else { Vec::new() };
            let fires = comes && !t.told.receives();
            if fires || comes != t.told.receives() || streams != t.remote_streams {
                told.push(Told { id: t.id, new: t.by_remote && t.agreed.is_none() && fires, comes, fires, streams: streams.clone() });
            }
            t.told = Way::new(false, comes);
            t.remote_streams = streams;
        }
        told
    }

    /// Both sides have said what they want: what comes of it.
    fn agree(&mut self, mine: &Description, theirs: &Description, offered: bool) -> Result<Plan, Trouble> {
        let mut lines = Vec::new();
        let answer = if offered { theirs } else { mine };
        let bundle = answer.bundle();
        let mut first: Option<(&Section, &Section)> = None;
        let mut used: Vec<(usize, Vec<Codec>, bool)> = Vec::new();
        for (at, (own, other)) in mine.sections.iter().zip(&theirs.sections).enumerate() {
            let mid = self.slots.get(at).map(|s| s.mid.clone()).unwrap_or_default();
            let refused = own.is_refused() || other.is_refused();
            // (Each line with a connection of its own isn't done: all go by the first.)
            let apart = !refused && first.is_some() && !bundle.contains(&&*mid);
            if let Some(slot) = self.slots.get_mut(at) {
                slot.refused = refused;
            }
            if !refused && !apart && first.is_none() {
                first = Some((own, other));
            }
            if own.kind == DATA {
                let largest = match other.attributes.get("max-message-size").and_then(|v| v.parse::<u64>().ok()) {
                    None => 65536,
                    Some(0) => LARGEST_SENT,
                    Some(n) => n.min(LARGEST_SENT as u64) as u32,
                };
                lines.push(if refused || apart { Line::Nothing { mid, kind: DATA.into() } } else { Line::Data { mid, largest } });
                continue;
            }
            let nothing = Line::Nothing { mid: mid.clone(), kind: own.kind.clone() };
            let Some(index) = self.transceivers.iter().position(|t| t.line == Some(at)) else {
                lines.push(nothing);
                continue;
            };
            if refused || apart {
                let t = &mut self.transceivers[index];
                (t.stopping, t.stopped, t.agreed) = (true, true, None);
                lines.push(nothing);
                continue;
            }
            let (own_way, other_way) = (Way::of(own.direction(mine)), Way::of(other.direction(theirs)));
            let way = own_way.and(other_way.turned());
            let theirs_formats = other.media_formats();
            let own_formats = own.media_formats();
            let t = &self.transceivers[index];
            let mut send = common(&self.codecs_to_send(t), !t.preferred.is_empty(), &theirs_formats);
            if t.preferred.is_empty() {
                // (Only what is in both, as the page may have taken some out of this side's.)
                send.retain(|c| own_formats.iter().any(|f| c.is(f)));
            }
            if !send.iter().any(Codec::is_whole) {
                return Err(Trouble::Invalid(format!("Nothing that both sides know for the line {mid}")));
            }
            // What comes has this side's numbers. Whoever offers has to be ready for all of it.
            let mine = self.own_codecs(t);
            let as_said = |c: &Codec| own_formats.iter().find(|f| c.is(f)).map(|f| Codec { number: f.number, again: again_of(&own_formats, f.number), ..*c });
            let agreed: Vec<Codec> = common(&mine, !t.preferred.is_empty(), &theirs_formats).iter().filter_map(as_said).collect();
            let all_come = offered && other_way.sends();
            let mut receive = agreed.clone();
            if all_come {
                receive.extend(mine.iter().filter(|c| !agreed.iter().any(|a| a.is_same(c))).filter_map(as_said));
                receive.sort_by_key(Codec::is_wrapping);
            }
            used.push((index, agreed, all_come));
            let offered_names: Vec<String> = own.extensions().into_iter().map(|(_, _, name)| name).collect();
            let own_extensions = self.own_extensions(self.transceivers[index].kind, false);
            let mut extensions: Vec<(u8, Way, String)> =
                common_extensions(&own_extensions, other).into_iter().map(|(number, way, e)| (number, way, e.name.to_owned())).collect();
            extensions.retain(|(_, _, name)| offered_names.contains(name));
            let wanted = other.layers("recv");
            let t = &mut self.transceivers[index];
            if t.encodings.iter().any(|e| !e.rid.is_empty()) {
                // (What the other side doesn't take isn't sent; one that knows nothing of layers gets one.)
                if wanted.is_empty() {
                    t.encodings.truncate(1);
                    t.encodings[0].rid.clear();
                } else {
                    t.encodings.retain(|e| wanted.contains(&e.rid));
                }
            }
            t.agreed = Some(way);
            t.sends_again = send.iter().any(|c| c.again.is_some());
            // (For the connection: those that this side sends, and those that may come.)
            let mut codecs = receive.clone();
            codecs.extend(send.iter().filter(|c| !receive.iter().any(|r| r.is_same(c))));
            (t.send, t.receive, t.extensions) = (send, receive, extensions.clone());
            let sends = if way.sends() { t.encodings.iter().map(|e| (e.rid.clone(), e.ssrc, e.again)).collect() } else { Vec::new() };
            let comes = if way.receives() { other.sources() } else { Vec::new() };
            lines.push(Line::Media {
                mid,
                kind: t.kind,
                way,
                codecs,
                extensions: extensions.into_iter().map(|(number, _, name)| (number, name)).collect(),
                sends,
                comes,
            });
        }
        for (_, agreed, _) in &used {
            self.take_numbers(agreed);
        }
        for section in answer.sections.iter().filter(|s| !s.is_refused()) {
            self.take_extension_numbers(section);
        }
        for (index, agreed, all_come) in used {
            let template = |c: &&Codec| c.kind == self.transceivers[index].kind && !agreed.iter().any(|a| a.is_same(c));
            let rest: Vec<Codec> = self.codecs.iter().filter(template).copied().collect();
            let mut known = agreed;
            // (What the other side leaves out of its answer is offered again.)
            for c in known.iter_mut().filter(|c| offered && c.again.is_none()) {
                c.again = self.codecs.iter().find(|own| own.is_same(c)).and_then(|own| own.again);
            }
            known.extend(rest);
            if all_come {
                known.sort_by_key(Codec::is_wrapping);
            }
            self.transceivers[index].known = known;
        }
        let (own, other) =
            first.or_else(|| Some((mine.sections.first()?, theirs.sections.first()?))).ok_or_else(|| Trouble::Invalid("There is nothing in it".into()))?;
        // (What all have in common may be at any of the lines.)
        let shared = |name: &str| other.attribute(theirs, name).or_else(|| theirs.sections.iter().find_map(|s| s.attributes.get(name))).map(str::to_owned);
        let begins = match (offered, own.attribute(mine, "setup"), other.attribute(theirs, "setup")) {
            (true, _, Some("passive")) => true,
            (true, ..) => false,
            (false, Some("passive"), _) => false,
            (false, ..) => true,
        };
        self.begins = Some(begins);
        self.offered = Some(offered);
        let fingerprints: Vec<&str> = other
            .attributes
            .all("fingerprint")
            .chain(theirs.attributes.all("fingerprint"))
            .chain(theirs.sections.iter().flat_map(|s| s.attributes.all("fingerprint")))
            .collect();
        let fingerprint = fingerprints.iter().find(|f| f.to_ascii_lowercase().starts_with("sha-256 ")).or(fingerprints.first()).map(|f| (*f).to_owned());
        let nothing_used = first.is_none();
        Ok(Plan {
            offered,
            begins,
            own: self.own.clone(),
            other: Secret { name: shared("ice-ufrag").unwrap_or_default(), word: shared("ice-pwd").unwrap_or_default() },
            other_is_lite: theirs.attributes.has("ice-lite"),
            fingerprint: fingerprint.filter(|_| !nothing_used).unwrap_or_default(),
            lines,
            known: self.codecs.clone(),
            known_extensions: self.extensions.iter().map(|e| (e.number, e.name.to_owned())).collect(),
        })
    }

    fn settle(&mut self, side: usize, answer: Given, done: bool) {
        if done {
            let offer = self.pending[1 - side].take();
            self.current[side] = Some(answer);
            self.current[1 - side] = offer;
            self.pending = [None, None];
            self.before = None;
            self.agreed_own = Some(self.own.clone());
            self.state = Signaling::Stable;
            self.version += 1;
            self.restart = false;
            // (Those that both sides know to be stopped are no more.)
            self.transceivers.iter_mut().filter(|t| t.stopping && t.line.is_some_and(|at| self.slots[at].refused)).for_each(|t| t.stopped = true);
        } else {
            self.pending[side] = Some(answer);
            self.state = if side == LOCAL { Signaling::LocalProvisional } else { Signaling::RemoteProvisional };
        }
    }

    /// Stopped transceivers whose line both sides have given up: the page doesn't see them any more.
    pub fn forget_stopped(&mut self) {
        if self.state == Signaling::Stable {
            self.transceivers.retain(|t| !(t.stopped && t.line.is_none_or(|at| self.slots.get(at).is_none_or(|s| s.refused))));
        }
    }

    /// Whether the two sides have to talk again for what the page wants.
    pub fn is_needed(&self) -> bool {
        if self.restart || self.wants_data && !self.slots.iter().any(|s| s.kind == DATA && !s.refused) {
            return true;
        }
        let (Some(local), Some(remote)) = (&self.current[LOCAL], &self.current[REMOTE]) else {
            return self.transceivers.iter().any(|t| !t.stopping && !t.stopped);
        };
        self.transceivers.iter().any(|t| {
            if t.stopped {
                return false;
            }
            if t.stopping {
                return t.line.is_some();
            }
            let Some((mine, theirs)) = t.line.and_then(|at| Some((local.description.sections.get(at)?, remote.description.sections.get(at)?))) else {
                return true;
            };
            let streams = mine.stream_names().map(|(streams, _)| streams).unwrap_or_default();
            let mut wanted = t.streams.clone();
            let mut has = streams;
            wanted.sort();
            has.sort();
            if t.way.sends() && wanted != has {
                return true;
            }
            let (own, other) = (Way::of(mine.direction(&local.description)), Way::of(theirs.direction(&remote.description)).turned());
            if local.kind == Type::Offer {
                own != t.way && other != t.way
            } else {
                own != t.way.and(other)
            }
        })
    }

    // ---- what the page reads ----

    pub fn add_candidate(&mut self, secret: &str, candidate: String) {
        self.candidates.push((secret.into(), candidate));
    }
    pub fn no_more_candidates(&mut self, secret: &str) {
        self.complete.push(secret.into());
    }

    fn text_of(&self, given: &Given) -> String {
        let is_known = self.candidates.iter().any(|(secret, _)| *secret == given.secret) || self.complete.contains(&given.secret);
        if !is_known {
            return given.text.clone();
        }
        let mut description = given.description.clone();
        self.add_candidates(&mut description, &given.secret);
        description.text()
    }

    /// The ways to here, at the first line that has a connection.
    fn add_candidates(&self, description: &mut Description, secret: &str) {
        let Some(first) = description.sections.iter_mut().find(|s| !s.is_refused()) else { return };
        let lines = &mut first.attributes.0;
        lines.retain(|a| !matches!(&*a.name, "candidate" | "end-of-candidates"));
        if self.complete.iter().any(|s| s == secret) {
            let at = lines.iter().position(|a| !matches!(&*a.name, "sendrecv" | "sendonly" | "recvonly" | "inactive")).unwrap_or(0);
            lines.insert(at, Attribute { name: "end-of-candidates".into(), value: String::new() });
        }
        let of = |c: &String| Attribute { name: "candidate".into(), value: c.trim_start_matches("candidate:").into() };
        lines.splice(..0, self.candidates.iter().filter(|(s, _)| s == secret).map(|(_, c)| of(c)));
    }

    pub fn local(&self, pending: bool) -> Option<(Type, String)> {
        let given = if pending { &self.pending } else { &self.current }[LOCAL].as_ref()?;
        Some((given.kind, self.text_of(given)))
    }
    pub fn remote(&self, pending: bool) -> Option<(Type, String)> {
        let given = if pending { &self.pending } else { &self.current }[REMOTE].as_ref()?;
        Some((given.kind, given.text.clone()))
    }

    /// The first line that has a connection: where candidates belong (its number and name).
    pub fn first_line(&self) -> (u16, String) {
        let at = self.slots.iter().position(|s| !s.refused).unwrap_or(0);
        (at as u16, self.slots.get(at).map(|s| s.mid.clone()).unwrap_or_default())
    }

    /// Whether a candidate can be meant for a line there is.
    pub fn has_line(&self, mid: Option<&str>, number: Option<u16>) -> bool {
        match (mid, number) {
            (Some(mid), _) => self.slots.iter().any(|s| s.mid == mid),
            (None, Some(number)) => (number as usize) < self.slots.len(),
            _ => false,
        }
    }

    /// The other side's secrets that are in use, for candidates that name one.
    pub fn remote_secrets(&self) -> Vec<&str> {
        self.pending[REMOTE].iter().chain(&self.current[REMOTE]).map(|g| &*g.secret).collect()
    }
    pub fn remote_candidates(&self) -> Vec<String> {
        let of = |g: &Given| g.description.sections.iter().flat_map(|s| s.attributes.all("candidate")).map(|c| format!("candidate:{c}")).collect::<Vec<_>>();
        self.pending[REMOTE].as_ref().or(self.current[REMOTE].as_ref()).map(of).unwrap_or_default()
    }
}
