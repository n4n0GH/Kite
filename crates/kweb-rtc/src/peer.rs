//! One side of a call: what is said (`jsep`), the connection (`transport`) and what goes over it
//! (`media`), tied together for the page's `RTCPeerConnection`.

use crate::jsep::{Line, Negotiator, Plan, Told, Trouble, Type, Way};
use crate::media::{self, Desk, In, Out, Spot};
use crate::transform::{Gate, Transform};
use crate::transport::{Channel, Config, Connection, Identity, News, Order, Statistics};
use crate::Kind;
use kweb_capture::{Feed, Track};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug)]
pub enum Happened {
    News(News),
    /// The first of the line's sound or pictures has come.
    Began(String),
}

pub struct Peer {
    pub negotiator: Negotiator,
    identity: Identity,
    config: Config,
    connection: Option<Connection>,
    desk: Arc<Desk>,
    tell: Arc<dyn Fn(Happened) + Send + Sync>,
    /// By transceiver.
    tracks: HashMap<u32, Track>,
    received: HashMap<u32, (Track, Arc<Feed>)>,
    /// Where a page can have a hand in what a transceiver sends (true) or receives.
    gates: HashMap<(u32, bool), Arc<Gate>>,
    plan: Option<Plan>,
    early: Vec<(String, String)>,
    channels: u32,
}

impl Peer {
    pub fn new(config: Config, identity: Identity, tell: Arc<dyn Fn(Happened) + Send + Sync>) -> Self {
        let said = tell.clone();
        Self {
            negotiator: Negotiator::new(media::available().to_vec(), identity.fingerprint.clone()),
            identity,
            config,
            connection: None,
            desk: Arc::new(Desk::new(Box::new(move |mid| said(Happened::Began(mid.to_owned()))))),
            tell,
            tracks: HashMap::new(),
            received: HashMap::new(),
            gates: HashMap::new(),
            plan: None,
            early: Vec::new(),
            channels: 0,
        }
    }

    pub fn set_config(&mut self, config: Config) {
        self.config = config.clone();
        self.order(Order::Servers(config));
    }

    fn order(&self, order: Order) {
        if let Some(connection) = &self.connection {
            connection.order(order);
        }
    }

    /// The thread with its sockets is there once a page means it: many make a connection only to
    /// look at what it says of itself.
    fn connect(&mut self) -> Result<(), Trouble> {
        if self.connection.is_none() {
            let tell = self.tell.clone();
            let media: Arc<dyn crate::transport::Media> = self.desk.clone();
            let connection = Connection::start(self.config.clone(), self.identity.clone(), media, Box::new(move |news| tell(Happened::News(news))))
                .map_err(|e| Trouble::Invalid(e.to_string()))?;
            self.desk.connect(connection.clone());
            self.connection = Some(connection);
            for (of, text) in std::mem::take(&mut self.early) {
                self.order(Order::Candidate { of, text, shown: None });
            }
        }
        Ok(())
    }

    pub fn set_local(&mut self, kind: Type, text: &str) -> Result<(), Trouble> {
        let plan = self.negotiator.set_local(kind, text)?;
        if kind != Type::Rollback {
            self.connect()?;
            self.order(Order::Gather(self.negotiator.own_secret().clone()));
        }
        if let Some(plan) = plan {
            self.apply(plan);
        }
        Ok(())
    }

    pub fn set_remote(&mut self, kind: Type, text: &str) -> Result<Vec<Told>, Trouble> {
        let (plan, told) = self.negotiator.set_remote(kind, text)?;
        if kind != Type::Rollback {
            for candidate in self.negotiator.remote_candidates() {
                self.add_candidate(candidate);
            }
        }
        if let Some(plan) = plan {
            self.connect()?;
            self.apply(plan);
        }
        Ok(told)
    }

    /// One of the other side's ways to it.
    pub fn add_candidate(&mut self, candidate: String) {
        // (It says whose it is, or belongs to what the other side said last.)
        let mut words = candidate.split_ascii_whitespace();
        let named = words.by_ref().find(|word| *word == "ufrag").and_then(|_| words.next());
        let of = named.or(self.negotiator.remote_secrets().first().copied()).unwrap_or_default().to_owned();
        if self.connection.is_some() {
            self.order(Order::Candidate { of, text: candidate, shown: None });
        } else {
            self.early.push((of, candidate));
        }
    }

    fn apply(&mut self, plan: Plan) {
        self.order(Order::Apply(Box::new(plan.clone())));
        self.plan = Some(plan);
        self.update();
    }

    /// The track a transceiver gives the page: it is there before anything comes.
    pub fn received(&mut self, id: u32) -> Option<Track> {
        if let Some((track, _)) = self.received.get(&id) {
            return Some(track.clone());
        }
        let kind = match self.negotiator.transceiver(id)?.kind {
            Kind::Audio => kweb_capture::Kind::Microphone,
            Kind::Video => kweb_capture::Kind::Camera,
        };
        let (track, feed) = Track::fed(kind, if kind == kweb_capture::Kind::Camera { "remote video" } else { "remote audio" });
        self.received.insert(id, (track.clone(), Arc::new(feed)));
        Some(track)
    }

    /// What a transceiver sends.
    pub fn set_track(&mut self, id: u32, track: Option<Track>) {
        match track {
            Some(track) => drop(self.tracks.insert(id, track)),
            None => drop(self.tracks.remove(&id)),
        }
        self.update();
    }

    /// Brings what is sent and taken in line with what is agreed and what the page wants now.
    pub fn update(&mut self) {
        let Some(plan) = self.plan.take() else { return };
        let (mut outs, mut ins) = (Vec::new(), Vec::new());
        for line in &plan.lines {
            let Line::Media { mid, way, sends: numbers, .. } = line else { continue };
            let Some(t) = self.negotiator.transceivers.iter().find(|t| t.mid.as_deref() == Some(mid)) else { continue };
            let (id, sends, receives) = (t.id, way.sends() && t.way.sends() && !t.stopping, way.receives() && t.way != Way::None && !t.stopping);
            if let Some(codec) = t.send.iter().find(|c| c.is_whole()).filter(|_| sends) {
                let gate = self.gates.entry((id, true)).or_default();
                let keys = t.send.iter().find(|c| c.name == "telephone-event").copied();
                for (at, encoding) in t.encodings.iter().enumerate() {
                    outs.push(Out {
                        id,
                        mid: mid.clone(),
                        codec: *codec,
                        keys,
                        encoding: encoding.clone(),
                        first_layer: at == 0,
                        ssrc: numbers.iter().find(|(rid, ..)| *rid == encoding.rid).map_or(0, |(_, ssrc, _)| *ssrc),
                        track: self.tracks.get(&id).cloned(),
                        gate: gate.clone(),
                    });
                }
            }
            if receives {
                let codecs = t.receive.clone();
                let _ = self.received(id);
                if let Some((_, feed)) = self.received.get(&id) {
                    let gate = self.gates.entry((id, false)).or_default().clone();
                    ins.push(In { id, mid: mid.clone(), codecs, feed: feed.clone(), gate });
                }
            }
        }
        self.desk.set_outs(outs);
        self.desk.set_ins(ins);
        self.plan = Some(plan);
    }

    /// What a transceiver sends, or receives, passes through a transform of the page's from now
    /// on; or no longer. False: the transform is in use elsewhere.
    pub fn set_transform(&mut self, id: u32, sends: bool, transform: Option<Arc<Transform>>) -> bool {
        if let Some(transform) = &transform {
            let Some(kind) = self.negotiator.transceiver(id).map(|t| t.kind) else { return true };
            if !transform.claim(Arc::new(Spot { desk: Arc::downgrade(&self.desk), id, kind, sends })) {
                return false;
            }
        }
        self.gates.entry((id, sends)).or_default().set(transform);
        true
    }

    /// Whether a telephone's keys can be pressed on what a transceiver sends.
    pub fn has_keys(&self, id: u32) -> bool {
        self.negotiator.transceiver(id).is_some_and(|t| t.send.iter().any(|c| c.name == "telephone-event"))
    }
    /// Presses one (0 to 15), for so many milliseconds.
    pub fn press(&self, id: u32, key: u8, length: u32) -> bool {
        self.desk.press(id, key, length)
    }

    /// A transceiver is no more: its track ends.
    pub fn forget(&mut self, id: u32) {
        self.tracks.remove(&id);
        if let Some((_, feed)) = self.received.remove(&id) {
            feed.end();
        }
        for sends in [true, false] {
            if let Some(gate) = self.gates.remove(&(id, sends)) {
                gate.set(None);
            }
        }
    }

    pub fn open_channel(&mut self, channel: Channel) -> u32 {
        self.channels += 1;
        self.negotiator.wants_data = true;
        let id = self.channels;
        let _ = self.connect();
        self.order(Order::Open(id, channel));
        id
    }
    pub fn send(&self, channel: u32, binary: bool, data: Vec<u8>) {
        self.order(Order::Send(channel, binary, data));
    }
    pub fn close_channel(&self, channel: u32) {
        self.order(Order::CloseChannel(channel));
    }

    /// (For tests: what a decoder that lost its way does.)
    pub fn ask_whole(&self, mid: &str) {
        self.order(Order::AskWhole(mid.into(), 0));
    }

    pub fn statistics(&self) -> Option<Arc<Mutex<Statistics>>> {
        self.connection.as_ref().map(|c| c.statistics.clone())
    }
    pub fn fingerprint(&self) -> &str {
        &self.identity.fingerprint
    }
    pub fn desk(&self) -> &Desk {
        &self.desk
    }
    pub fn plan(&self) -> Option<&Plan> {
        self.plan.as_ref()
    }

    pub fn close(&mut self) {
        self.desk.close();
        self.order(Order::Close);
        self.connection = None;
        self.tracks.clear();
        self.gates.clear();
        for (_, feed) in self.received.drain().map(|(_, r)| r) {
            feed.end();
        }
    }
}

impl Drop for Peer {
    fn drop(&mut self) {
        self.close();
    }
}
