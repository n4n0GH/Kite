//! The connection: which ways there are to this computer (ICE), the one that works, encryption
//! (DTLS, SRTP) and data channels (SCTP), by `str0m`, on a thread of its own. Once the two sides
//! have agreed (`jsep`) it is told what on.

use crate::codecs::{self, Codec};
use crate::jsep::{Line, Plan, Secret};
use crate::{mdns, stun, Kind};
use mio::net::{TcpStream, UdpSocket};
use mio::{Events, Interest, Poll, Token, Waker};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{self, Read, Write};
use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use str0m::bwe::{Bitrate, BweKind};
use str0m::change::SdpOffer;
use str0m::channel::{ChannelConfig, ChannelId, Reliability};
use str0m::format::FormatParams;
use str0m::media::{Frequency, KeyframeRequestKind, Mid, Rid};
use str0m::net::Receive;
use str0m::rtp::{Extension, ExtensionMap, ExtensionValues, RtpWrite, SeqNo};
use str0m::stats::{MediaEgressStats, MediaIngressStats, PeerStats};
use str0m::{Candidate, Event, IceConnectionState, IceCreds, Input, Output, Rtc};
use turn_client_proto::api::{TurnClientApi, TurnConfig, TurnEvent, TurnPollRet, TurnRecvRet};
use turn_client_proto::stun::agent::Transmit as TurnTransmit;
use turn_client_proto::tcp::TurnClientTcp;
use turn_client_proto::types::prelude::DelayedTransmitBuild;
use turn_client_proto::types::{TransportType, TurnCredentials};
use turn_client_proto::udp::TurnClientUdp;

/// A server that helps two sides find each other, or passes on what they say.
#[derive(Clone, Debug, PartialEq)]
pub struct Server {
    pub url: String,
    pub host: String,
    pub port: u16,
    pub relays: bool,
    pub tcp: bool,
    pub tls: bool,
    pub user: String,
    pub password: String,
}

impl Server {
    /// `stun:host`, `turn:host:port?transport=tcp`, `turns:…`
    pub fn parse(url: &str) -> Option<Self> {
        let (scheme, rest) = url.split_once(':')?;
        let (relays, tls) = match &*scheme.to_ascii_lowercase() {
            "stun" => (false, false),
            "stuns" => (false, true),
            "turn" => (true, false),
            "turns" => (true, true),
            _ => return None,
        };
        let (place, query) = rest.split_once('?').map_or((rest, None), |(place, query)| (place, Some(query)));
        let tcp = match query {
            None => tls,
            Some(query) if relays => match query.strip_prefix("transport=")? {
                "udp" => false,
                "tcp" => true,
                _ => return None,
            },
            _ => return None,
        };
        let (host, port) = if let Some(rest) = place.strip_prefix('[') {
            let (host, port) = rest.split_once(']')?;
            (host, port.strip_prefix(':'))
        } else {
            place.rsplit_once(':').map_or((place, None), |(host, port)| (host, Some(port)))
        };
        let port = match port {
            Some(port) => port.parse().ok()?,
            None if tls => 5349,
            None => 3478,
        };
        let is_name = |c: char| c.is_alphanumeric() || "-._:".contains(c);
        (!host.is_empty() && host.chars().all(is_name)).then(|| Self {
            url: url.into(),
            host: host.into(),
            port,
            relays,
            tcp,
            tls,
            user: String::new(),
            password: String::new(),
        })
    }
}

#[derive(Clone, Debug, Default)]
pub struct Config {
    pub servers: Vec<Server>,
    /// Only by a server that passes everything on: the other side doesn't see where this one is.
    pub relays_only: bool,
    /// The other side gets a name for this computer's own address, and there is but one.
    pub hides_addresses: bool,
}

/// This side's key for one connection, or several.
#[derive(Clone)]
pub struct Identity {
    certificate: str0m::config::DtlsCert,
    pub fingerprint: String,
}

impl Identity {
    pub fn new() -> Option<Self> {
        let provider = str0m::crypto::from_feature_flags();
        let certificate = provider.dtls_provider.generate_certificate()?;
        let hash = provider.sha256_provider.sha256(&certificate.certificate);
        let fingerprint = hash.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(":");
        Some(Self { certificate, fingerprint })
    }
}

#[derive(Clone, Debug, Default)]
pub struct Channel {
    pub label: String,
    pub protocol: String,
    pub ordered: bool,
    pub lifetime: Option<u16>,
    pub retransmits: Option<u16>,
    pub negotiated: Option<u16>,
}

pub struct Packet {
    pub mid: String,
    pub rid: String,
    pub number: u8,
    pub sequence: u64,
    pub time: u32,
    pub marker: bool,
    pub ssrc: u32,
    pub payload: Arc<[u8]>,
    pub received: Instant,
}

/// Who has the sound and the pictures (`media`). Called on the connection's thread: not for long.
pub trait Media: Send + Sync {
    fn packet(&self, packet: Packet);
    /// The other side can't go on with what it has: a whole picture is wanted.
    fn wants_whole(&self, mid: &str, rid: &str);
    /// What may be sent, in bits a second.
    fn bandwidth(&self, bits: u64);
}

pub enum Order {
    Gather(Secret),
    Apply(Box<Plan>),
    /// The other side's, as it is in a description; with the name it gave in place of its address.
    Candidate(String, Option<String>),
    Open(u32, Channel),
    Send(u32, bool, Vec<u8>),
    CloseChannel(u32),
    Rtp {
        mid: String,
        rid: String,
        number: u8,
        time: u32,
        marker: bool,
        video: bool,
        level: Option<i8>,
        payload: Vec<u8>,
    },
    /// What comes has a gap that nothing fills: a whole picture, please.
    AskWhole(String, u32),
    /// At least, and what would be good to have.
    Bandwidth(u64, u64),
    Servers(Config),
    Close,
    // What other threads have found out for this one.
    Found(usize, Vec<SocketAddr>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ice {
    New,
    Checking,
    Connected,
    Completed,
    Disconnected,
    Failed,
}

#[derive(Clone, Debug)]
pub enum News {
    Gathering,
    Candidate {
        secret: String,
        candidate: String,
    },
    CandidateTrouble {
        url: String,
        code: u16,
        text: String,
    },
    /// That was all of them.
    Gathered {
        secret: String,
    },
    Ice(Ice),
    /// The encryption is up: this is where a connection is one.
    Secure,
    SecurityFailed(String),
    Closed,
    /// (`None`: it is the one that was asked for by `Order::Open`.)
    ChannelOpen {
        id: u32,
        stream: Option<u16>,
        theirs: Option<Channel>,
    },
    Message {
        id: u32,
        binary: bool,
        data: Vec<u8>,
    },
    /// This much of what was sent through it has gone, all in all.
    Gone {
        id: u32,
        bytes: u64,
    },
    ChannelClosed(u32),
}

/// What `getStats()` is made of.
#[derive(Default)]
pub struct Statistics {
    pub peer: Option<PeerStats>,
    pub comes: HashMap<String, MediaIngressStats>,
    pub goes: HashMap<(String, String), MediaEgressStats>,
    pub local: Vec<Seen>,
    pub remote: Vec<Seen>,
    pub channels: HashMap<u32, (u64, u64, u64, u64)>,
    pub begins: bool,
}

/// A candidate, for the statistics.
#[derive(Clone, Debug, PartialEq)]
pub struct Seen {
    pub kind: &'static str,
    pub address: SocketAddr,
    pub shown: String,
    pub priority: u32,
}

/// The handle to a connection's thread.
#[derive(Clone)]
pub struct Connection {
    orders: Sender<Order>,
    waker: Arc<Waker>,
    pub statistics: Arc<Mutex<Statistics>>,
}

const WAKE: Token = Token(0);
const FIRST_RELAY: usize = 1 << 16;

impl Connection {
    pub fn start(config: Config, identity: Identity, media: Arc<dyn Media>, tell: Box<dyn Fn(News) + Send>) -> io::Result<Self> {
        let poll = Poll::new()?;
        let waker = Arc::new(Waker::new(poll.registry(), WAKE)?);
        let (orders, taken) = channel();
        let statistics: Arc<Mutex<Statistics>> = Arc::default();
        let connection = Self { orders, waker, statistics: statistics.clone() };
        let worker = Worker {
            config,
            identity,
            media,
            tell,
            orders: taken,
            own: connection.clone(),
            poll,
            base: Instant::now(),
            sockets: Vec::new(),
            names: Vec::new(),
            relays: Vec::new(),
            questions: Vec::new(),
            lookups: 0,
            foundations: Vec::new(),
            secret: None,
            began: None,
            gathered: false,
            mine: Vec::new(),
            theirs: Vec::new(),
            rtc: None,
            controlling: false,
            ice: Ice::New,
            since: Instant::now(),
            channels: Vec::new(),
            next_channel: 1 << 24,
            has_data: false,
            sequences: HashMap::new(),
            wish: (0, 0),
            statistics,
            over: false,
        };
        std::thread::Builder::new().name("rtc".into()).spawn(move || worker.run())?;
        Ok(connection)
    }

    pub fn order(&self, order: Order) {
        if self.orders.send(order).is_ok() {
            let _ = self.waker.wake();
        }
    }
}

struct Pipe {
    id: u32,
    inner: Option<ChannelId>,
    wanted: Channel,
    open: bool,
    waits: VecDeque<(bool, Vec<u8>)>,
    waiting: u64,
    taken: u64,
    told: u64,
    count: (u64, u64, u64, u64),
}

struct Question {
    id: stun::Id,
    from: usize,
    to: SocketAddr,
    url: String,
    tries: u32,
    next: Instant,
}

#[derive(Debug)]
enum Client {
    Udp(TurnClientUdp),
    Tcp(TurnClientTcp),
}

macro_rules! client {
    ($self:expr, $c:ident => $what:expr) => {
        match $self {
            Client::Udp($c) => $what,
            Client::Tcp($c) => $what,
        }
    };
}

enum Link {
    Udp(UdpSocket),
    Tcp { tcp: TcpStream, tls: Option<Box<rustls::ClientConnection>>, out: Vec<u8>, up: bool },
}

struct Relay {
    client: Client,
    link: Link,
    url: String,
    local: SocketAddr,
    server: SocketAddr,
    address: Option<SocketAddr>,
    allowed: HashSet<IpAddr>,
    settled: bool,
    began: Instant,
}

struct Worker {
    config: Config,
    identity: Identity,
    media: Arc<dyn Media>,
    tell: Box<dyn Fn(News) + Send>,
    orders: Receiver<Order>,
    own: Connection,
    poll: Poll,
    base: Instant,
    sockets: Vec<(UdpSocket, SocketAddr)>,
    names: Vec<(IpAddr, mdns::Name)>,
    relays: Vec<Relay>,
    questions: Vec<Question>,
    lookups: usize,
    foundations: Vec<(&'static str, IpAddr, String)>,
    secret: Option<Secret>,
    began: Option<Instant>,
    gathered: bool,
    mine: Vec<(Candidate, String)>,
    theirs: Vec<Candidate>,
    rtc: Option<Rtc>,
    controlling: bool,
    ice: Ice,
    since: Instant,
    channels: Vec<Pipe>,
    next_channel: u32,
    has_data: bool,
    sequences: HashMap<(Mid, Option<Rid>), u64>,
    wish: (u64, u64),
    statistics: Arc<Mutex<Statistics>>,
    over: bool,
}

impl Worker {
    fn run(mut self) {
        let mut events = Events::with_capacity(64);
        let mut buffer = vec![0u8; 65536];
        while !self.over {
            while let Ok(order) = self.orders.try_recv() {
                self.obey(order);
            }
            let until = self.turn_over();
            if self.over {
                break;
            }
            let wait = until.saturating_duration_since(Instant::now()).min(Duration::from_millis(500));
            if let Err(e) = self.poll.poll(&mut events, Some(wait)) {
                if e.kind() != io::ErrorKind::Interrupted {
                    log::warn!("A call's connection ends: {e}");
                    break;
                }
            }
            let ready: Vec<(Token, bool)> = events.iter().map(|e| (e.token(), e.is_writable())).collect();
            for (token, writable) in ready {
                match token.0 {
                    0 => {}
                    n if n < FIRST_RELAY => self.read_near(n - 1, &mut buffer),
                    n => self.read_relay(n - FIRST_RELAY, writable, &mut buffer),
                }
            }
        }
        if let Some(mut rtc) = self.rtc.take() {
            // (The other side is told, as far as that goes.)
            let _ = rtc.close();
            for _ in 0..50 {
                match rtc.poll_output() {
                    Ok(Output::Transmit(t)) => self.transmit(t),
                    Ok(Output::Event(_)) => {}
                    _ => break,
                }
            }
        }
        let now = self.turn_time();
        for relay in &mut self.relays {
            let _ = client!(&mut relay.client, c => c.delete(now));
            relay.flush(now);
        }
    }

    fn statistics(&self) -> std::sync::MutexGuard<'_, Statistics> {
        self.statistics.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn obey(&mut self, order: Order) {
        match order {
            Order::Gather(secret) => self.gather(secret),
            Order::Apply(plan) => self.apply(*plan),
            Order::Candidate(text, shown) => self.their_candidate(&text, shown),
            Order::Open(id, wanted) => {
                self.channels.push(Pipe::new(id, wanted));
                self.open_channels();
            }
            Order::Send(id, binary, data) => {
                if let Some(pipe) = self.channels.iter_mut().find(|p| p.id == id) {
                    pipe.waiting += data.len() as u64;
                    pipe.waits.push_back((binary, data));
                }
            }
            Order::CloseChannel(id) => {
                let Some(at) = self.channels.iter().position(|p| p.id == id) else { return };
                // (What is still to go does.)
                self.push_channels();
                match (self.channels[at].inner, &mut self.rtc) {
                    (Some(inner), Some(rtc)) if self.channels[at].open => rtc.direct_api().close_data_channel(inner),
                    _ => {
                        self.channels.remove(at);
                        (self.tell)(News::ChannelClosed(id));
                    }
                }
            }
            Order::Rtp { mid, rid, number, time, marker, video, level, payload } => {
                let Some(rtc) = self.rtc.as_mut().filter(|rtc| rtc.is_connected()) else { return };
                let (mid, rid) = (Mid::from(&*mid), (!rid.is_empty()).then(|| Rid::from(&*rid)));
                let sequence = self.sequences.entry((mid, rid)).or_insert(1);
                let mut api = rtc.direct_api();
                if let Some(stream) = api.stream_tx_by_mid(mid, rid) {
                    let values = ExtensionValues { audio_level: level, voice_activity: level.map(|l| l > -50), ..Default::default() };
                    let packet = RtpWrite::new(number.into(), SeqNo::from(*sequence), time, Instant::now(), payload);
                    stream.write_rtp(packet.marker(marker).nackable(video).ext_vals(values));
                    *sequence += 1;
                }
            }
            Order::AskWhole(mid, ssrc) => {
                if let Some(rtc) = &mut self.rtc {
                    // (By the stream the pictures come on: a line can have others that are empty.)
                    let mut api = rtc.direct_api();
                    let stream = match ssrc {
                        0 => api.stream_rx_by_mid(Mid::from(&*mid), None),
                        ssrc => api.stream_rx(&ssrc.into()),
                    };
                    if let Some(stream) = stream {
                        stream.request_keyframe(KeyframeRequestKind::Pli);
                    }
                }
            }
            Order::Bandwidth(least, wish) => {
                self.wish = (least, wish);
                if let Some(rtc) = &mut self.rtc {
                    rtc.bwe().set_bitrate(Bitrate::bps(least), Bitrate::bps(wish));
                }
            }
            Order::Servers(config) => self.config = config,
            Order::Close => self.over = true,
            Order::Found(at, addresses) => self.found(at, addresses),
        }
    }

    /// Does all there is to do now. Until when there is nothing more?
    fn turn_over(&mut self) -> Instant {
        let now = Instant::now();
        if let Some(rtc) = &mut self.rtc {
            if let Err(e) = rtc.handle_input(Input::Timeout(now)) {
                log::debug!("A call's connection: {e}");
            }
        }
        let mut until = self.drain();
        self.push_channels();
        until = until.min(self.drain()).min(self.ask_again()).min(self.turn_relays());
        self.finish_gathering();
        self.give_up();
        until
    }

    fn drain(&mut self) -> Instant {
        let far = Instant::now() + Duration::from_secs(1);
        let Some(mut rtc) = self.rtc.take() else { return far };
        let until = loop {
            match rtc.poll_output() {
                Ok(Output::Timeout(until)) => break until,
                Ok(Output::Transmit(t)) => self.transmit(t),
                Ok(Output::Event(event)) => self.event(&mut rtc, event),
                Err(e) => {
                    log::warn!("A call's connection: {e}");
                    (self.tell)(News::SecurityFailed(e.to_string()));
                    break far;
                }
            }
        };
        self.rtc = Some(rtc);
        until
    }

    fn event(&mut self, rtc: &mut Rtc, event: Event) {
        match event {
            Event::IceConnectionStateChange(state) => self.set_ice(match state {
                IceConnectionState::New => Ice::New,
                IceConnectionState::Checking => Ice::Checking,
                IceConnectionState::Connected => Ice::Connected,
                IceConnectionState::Completed => Ice::Completed,
                IceConnectionState::Disconnected => Ice::Disconnected,
            }),
            Event::Connected => (self.tell)(News::Secure),
            Event::RtpPacket(p) => {
                let ssrc = p.header.ssrc;
                let Some((mid, rid)) = rtc.direct_api().stream_rx(&ssrc).map(|s| (s.mid(), s.rid())) else { return };
                self.media.packet(Packet {
                    mid: mid.to_string(),
                    rid: rid.map(|r| r.to_string()).unwrap_or_default(),
                    number: *p.header.payload_type,
                    sequence: *p.seq_no,
                    time: p.header.timestamp,
                    marker: p.header.marker,
                    ssrc: *ssrc,
                    payload: p.payload,
                    received: p.timestamp,
                });
            }
            Event::KeyframeRequest(r) => {
                self.media.wants_whole(&r.mid.to_string(), &r.rid.map(|r| r.to_string()).unwrap_or_default());
            }
            Event::EgressBitrateEstimate(BweKind::Twcc { estimate, .. }) => self.media.bandwidth(estimate.as_u64()),
            Event::ChannelOpen(inner, label) => {
                let stream = rtc.direct_api().sctp_stream_id_by_channel_id(inner);
                if let Some(pipe) = self.channels.iter_mut().find(|p| p.inner == Some(inner)) {
                    if !std::mem::replace(&mut pipe.open, true) {
                        (self.tell)(News::ChannelOpen { id: pipe.id, stream, theirs: None });
                    }
                    return;
                }
                let config = rtc.channel(inner).and_then(|c| c.config().cloned()).unwrap_or_default();
                let (lifetime, retransmits) = match config.reliability {
                    Reliability::Reliable => (None, None),
                    Reliability::MaxPacketLifetime { lifetime } => (Some(lifetime), None),
                    Reliability::MaxRetransmits { retransmits } => (None, Some(retransmits)),
                };
                let theirs = Channel { label, protocol: config.protocol, ordered: config.ordered, lifetime, retransmits, negotiated: None };
                self.next_channel += 1;
                let mut pipe = Pipe::new(self.next_channel, theirs.clone());
                (pipe.inner, pipe.open) = (Some(inner), true);
                (self.tell)(News::ChannelOpen { id: pipe.id, stream, theirs: Some(theirs) });
                self.channels.push(pipe);
            }
            Event::ChannelData(data) => {
                if let Some(pipe) = self.channels.iter_mut().find(|p| p.inner == Some(data.id)) {
                    // (What the other side sends at once can come before the word that it is open.)
                    if !pipe.open {
                        pipe.open = true;
                        (self.tell)(News::ChannelOpen { id: pipe.id, stream: rtc.direct_api().sctp_stream_id_by_channel_id(data.id), theirs: None });
                    }
                    pipe.count.2 += 1;
                    pipe.count.3 += data.data.len() as u64;
                    (self.tell)(News::Message { id: pipe.id, binary: data.binary, data: data.data });
                }
            }
            Event::ChannelClose(inner) => {
                if let Some(at) = self.channels.iter().position(|p| p.inner == Some(inner)) {
                    let pipe = self.channels.remove(at);
                    (self.tell)(News::ChannelClosed(pipe.id));
                }
            }
            Event::PeerStats(s) => self.statistics().peer = Some(s),
            Event::MediaIngressStats(s) => {
                self.statistics().comes.insert(s.mid.to_string(), s);
            }
            Event::MediaEgressStats(s) => {
                self.statistics().goes.insert((s.mid.to_string(), s.rid.map(|r| r.to_string()).unwrap_or_default()), s);
            }
            Event::Closed => (self.tell)(News::Closed),
            _ => {}
        }
    }

    fn set_ice(&mut self, ice: Ice) {
        if ice != self.ice {
            (self.ice, self.since) = (ice, Instant::now());
            (self.tell)(News::Ice(ice));
        }
    }

    fn give_up(&mut self) {
        let patience = match self.ice {
            // (As long as not all the ways are known, there is hope.)
            Ice::Checking if self.gathered => 15,
            Ice::Checking => 30,
            Ice::Disconnected => 20,
            _ => return,
        };
        if self.since.elapsed() > Duration::from_secs(patience) {
            self.set_ice(Ice::Failed);
        }
    }

    // ---- what was agreed ----

    fn apply(&mut self, plan: Plan) {
        let first = self.rtc.is_none();
        if first {
            let mut config = Rtc::builder()
                .clear_codecs()
                .set_rtp_mode(true)
                .set_dtls_cert(self.identity.certificate.clone())
                .set_local_ice_credentials(IceCreds { ufrag: plan.own.name.clone(), pass: plan.own.word.clone() })
                .set_stats_interval(Some(Duration::from_secs(1)))
                .set_sctp_max_buffered_amount(1 << 20)
                .set_sctp_max_message_size(256 * 1024)
                .set_extension_map(extension_map(&plan))
                .enable_bwe(Some(Bitrate::kbps(500)));
            for codec in &plan.known {
                add_codec(config.codec_config(), codec);
            }
            let mut rtc = config.build(Instant::now());
            for (candidate, _) in &self.mine {
                rtc.add_local_candidate(candidate.clone());
            }
            self.rtc = Some(rtc);
            self.controlling = plan.offered || plan.other_is_lite;
        }
        let text = as_offer(&plan);
        let Some(rtc) = &mut self.rtc else { return };
        let offer = match SdpOffer::from_sdp_string(&text) {
            Ok(offer) => offer,
            Err(e) => {
                log::warn!("What a call agreed on can't be used: {e}\n{text}");
                return (self.tell)(News::SecurityFailed(e.to_string()));
            }
        };
        if let Err(e) = rtc.sdp_api().accept_offer(offer) {
            log::warn!("What a call agreed on can't be used: {e}\n{text}");
            return (self.tell)(News::SecurityFailed(e.to_string()));
        }
        let mut api = rtc.direct_api();
        if *api.local_ice_credentials().ufrag != plan.own.name {
            api.set_local_ice_credentials(IceCreds { ufrag: plan.own.name.clone(), pass: plan.own.word.clone() });
        }
        if first {
            api.set_ice_controlling(self.controlling);
        }
        for line in &plan.lines {
            let Line::Media { mid, sends, codecs, .. } = line else { continue };
            let again_is_known = codecs.iter().any(|c| c.again.is_some());
            for (rid, ssrc, again) in sends {
                let rid = (!rid.is_empty()).then(|| Rid::from(&**rid));
                // (The numbers the other side was told of. Not by `reset_stream_tx()`: what is
                // asked of a stream renamed so is looked for under its old number.)
                let (mid, again) = (Mid::from(&**mid), again_is_known.then(|| (*again).into()));
                let old = api.stream_tx_by_mid(mid, rid).map(|s| (s.ssrc(), s.rtx()));
                if old != Some(((*ssrc).into(), again)) {
                    if let Some((old, _)) = old {
                        api.remove_stream_tx(old);
                    }
                    api.declare_stream_tx((*ssrc).into(), again, mid, rid);
                }
            }
        }
        rtc.bwe().set_bitrate(Bitrate::bps(self.wish.0), Bitrate::bps(self.wish.1));
        for candidate in self.theirs.drain(..) {
            rtc.add_remote_candidate(candidate);
        }
        self.has_data = plan.lines.iter().any(|l| matches!(l, Line::Data { .. }));
        self.statistics().begins = plan.begins;
        self.open_channels();
    }

    fn open_channels(&mut self) {
        let (Some(rtc), true) = (&mut self.rtc, self.has_data) else { return };
        for pipe in self.channels.iter_mut().filter(|p| p.inner.is_none()) {
            let w = &pipe.wanted;
            let reliability = match (w.lifetime, w.retransmits) {
                (Some(lifetime), _) => Reliability::MaxPacketLifetime { lifetime },
                (_, Some(retransmits)) => Reliability::MaxRetransmits { retransmits },
                _ => Reliability::Reliable,
            };
            let config = ChannelConfig { label: w.label.clone(), ordered: w.ordered, reliability, negotiated: w.negotiated, protocol: w.protocol.clone() };
            pipe.inner = Some(rtc.direct_api().create_data_channel(config));
        }
    }

    fn push_channels(&mut self) {
        let Some(rtc) = &mut self.rtc else { return };
        let mut counts = Vec::new();
        for pipe in self.channels.iter_mut().filter(|p| p.open) {
            let Some(mut channel) = pipe.inner.and_then(|inner| rtc.channel(inner)) else { continue };
            while let Some((binary, data)) = pipe.waits.front() {
                match channel.write(*binary, data) {
                    Ok(true) => {}
                    Ok(false) => break,
                    Err(e) => {
                        log::debug!("A data channel doesn't take it: {e}");
                    }
                }
                pipe.count.0 += 1;
                pipe.count.1 += data.len() as u64;
                pipe.waiting -= data.len() as u64;
                pipe.taken += data.len() as u64;
                pipe.waits.pop_front();
            }
            let gone = pipe.taken.saturating_sub(channel.buffered_amount() as u64);
            if gone > pipe.told {
                pipe.told = gone;
                (self.tell)(News::Gone { id: pipe.id, bytes: gone });
            }
            counts.push((pipe.id, pipe.count));
        }
        if !counts.is_empty() {
            let mut statistics = self.statistics.lock().unwrap_or_else(|e| e.into_inner());
            for (id, count) in counts {
                statistics.channels.insert(id, count);
            }
        }
    }

    // ---- the ways to here ----

    fn gather(&mut self, secret: Secret) {
        if self.secret.as_ref() == Some(&secret) {
            return;
        }
        let again = self.secret.is_some();
        self.secret = Some(secret.clone());
        (self.began, self.gathered) = (Some(Instant::now()), false);
        (self.tell)(News::Gathering);
        if again {
            // (The same ways, for the connection that starts over.)
            for (_, text) in self.mine.clone() {
                (self.tell)(News::Candidate { secret: secret.name.clone(), candidate: text });
            }
            return;
        }
        for address in own_addresses(self.config.hides_addresses) {
            let made = socket(address).and_then(|mut socket| {
                let token = Token(self.sockets.len() + 1);
                self.poll.registry().register(&mut socket, token, Interest::READABLE)?;
                let local = socket.local_addr()?;
                Ok((socket, local))
            });
            let Ok((socket, local)) = made else { continue };
            self.sockets.push((socket, local));
            if self.config.relays_only {
                continue;
            }
            if let Ok(candidate) = Candidate::host(local, "udp") {
                let shown = if self.config.hides_addresses {
                    let name = mdns::Name::new(local.ip());
                    let shown = name.0.clone();
                    self.names.push((local.ip(), name));
                    shown
                } else {
                    local.ip().to_string()
                };
                self.my_candidate("host", candidate, shown, local, None);
            }
        }
        for (at, server) in self.config.servers.iter().enumerate() {
            if self.config.relays_only && !server.relays {
                continue;
            }
            self.lookups += 1;
            let (own, host, port) = (self.own.clone(), server.host.clone(), server.port);
            let _ = std::thread::Builder::new().name("rtc-lookup".into()).spawn(move || {
                let found = (&*host, port).to_socket_addrs().map(|all| all.collect()).unwrap_or_default();
                own.order(Order::Found(at, found));
            });
        }
    }

    fn my_candidate(&mut self, kind: &'static str, candidate: Candidate, shown: String, at: SocketAddr, base: Option<SocketAddr>) {
        let host = base.unwrap_or(at).ip();
        let known = self.foundations.iter().position(|(k, ip, _)| *k == kind && *ip == host);
        let foundation = known.unwrap_or_else(|| {
            self.foundations.push((kind, host, String::new()));
            self.foundations.len() - 1
        });
        let preference: u32 = match kind {
            "host" => 126,
            "srflx" => 100,
            _ => 0,
        };
        let local = 0xffff - (foundation as u32) * 256 - u32::from(host.is_ipv4());
        let priority = preference << 24 | (local & 0xffff) << 8 | 255;
        let mut text = format!("candidate:{foundation} 1 UDP {priority} {shown} {} typ {kind}", at.port());
        if kind != "host" {
            match base.filter(|_| !self.config.hides_addresses) {
                Some(base) => text += &format!(" raddr {} rport {}", base.ip(), base.port()),
                None => text += " raddr 0.0.0.0 rport 0",
            }
        }
        if let Some(rtc) = &mut self.rtc {
            rtc.add_local_candidate(candidate.clone());
        }
        self.statistics().local.push(Seen { kind, address: at, shown, priority });
        self.mine.push((candidate, text.clone()));
        if let Some(secret) = &self.secret {
            (self.tell)(News::Candidate { secret: secret.name.clone(), candidate: text });
        }
    }

    fn found(&mut self, at: usize, addresses: Vec<SocketAddr>) {
        self.lookups -= 1;
        let Some(server) = self.config.servers.get(at).cloned() else { return };
        if addresses.is_empty() {
            (self.tell)(News::CandidateTrouble { url: server.url, code: 701, text: "The server's name is not known".into() });
            return;
        }
        if server.relays {
            for family in [true, false] {
                let Some(to) = addresses.iter().find(|a| a.is_ipv4() == family) else { continue };
                let Some(from) = self.sockets.iter().map(|(_, local)| local.ip()).find(|ip| ip.is_ipv4() == family) else { continue };
                match Relay::new(&server, *to, from) {
                    Ok(mut relay) => {
                        let token = Token(FIRST_RELAY + self.relays.len());
                        let registered = match &mut relay.link {
                            Link::Udp(s) => self.poll.registry().register(s, token, Interest::READABLE),
                            Link::Tcp { tcp, .. } => self.poll.registry().register(tcp, token, Interest::READABLE | Interest::WRITABLE),
                        };
                        if registered.is_ok() {
                            self.relays.push(relay);
                        }
                        break;
                    }
                    Err(e) => (self.tell)(News::CandidateTrouble { url: server.url.clone(), code: 701, text: e.to_string() }),
                }
            }
        }
        if !self.config.relays_only && !server.tcp {
            for from in 0..self.sockets.len() {
                let Some(to) = addresses.iter().find(|a| a.is_ipv4() == self.sockets[from].1.is_ipv4()) else { continue };
                self.questions.push(Question { id: stun::new_id(), from, to: *to, url: server.url.clone(), tries: 0, next: Instant::now() });
            }
        }
    }

    fn ask_again(&mut self) -> Instant {
        let now = Instant::now();
        let mut over = Vec::new();
        for q in &mut self.questions {
            if q.next > now {
                continue;
            }
            if q.tries >= 6 {
                over.push(q.url.clone());
                q.tries = 99;
                continue;
            }
            let _ = self.sockets[q.from].0.send_to(&stun::question(&q.id), q.to);
            q.next = now + Duration::from_millis(200 << q.tries);
            q.tries += 1;
        }
        self.questions.retain(|q| q.tries < 99);
        for url in over {
            (self.tell)(News::CandidateTrouble { url, code: 701, text: "The server does not answer".into() });
        }
        self.questions.iter().map(|q| q.next).min().unwrap_or(now + Duration::from_secs(1))
    }

    fn finish_gathering(&mut self) {
        let (Some(began), false) = (self.began, self.gathered) else { return };
        let waits = self.lookups > 0 || !self.questions.is_empty() || self.relays.iter().any(|r| !r.settled);
        if waits && began.elapsed() < Duration::from_secs(12) {
            return;
        }
        self.gathered = true;
        if let Some(secret) = &self.secret {
            (self.tell)(News::Gathered { secret: secret.name.clone() });
        }
    }

    fn their_candidate(&mut self, text: &str, shown: Option<String>) {
        let parts: Vec<&str> = text.split_ascii_whitespace().collect();
        let [_, component, protocol, _, address, ..] = parts[..] else { return };
        if component != "1" || !protocol.eq_ignore_ascii_case("udp") {
            return;
        }
        if address.parse::<IpAddr>().is_err() {
            // (A name: only this network knows it.)
            if address.to_ascii_lowercase().ends_with(".local") {
                let (own, before, after, name) = (self.own.clone(), parts[..4].join(" "), parts[5..].join(" "), address.to_owned());
                mdns::resolve(
                    address,
                    Box::new(move |ip| {
                        if let Some(ip) = ip {
                            own.order(Order::Candidate(format!("{before} {ip} {after}"), Some(name.clone())));
                        }
                    }),
                );
            }
            return;
        }
        // (What stands behind the address and the kind is nothing this side needs.)
        let Some(kind) = parts.get(7).copied() else { return };
        let raddr = if kind == "host" { "" } else { " raddr 0.0.0.0 rport 0" };
        let plain = format!("candidate:{} 1 udp {} {address} {} typ {kind}{raddr}", parts[0].trim_start_matches("candidate:"), parts[3], parts[5]);
        let candidate = match Candidate::from_sdp_string(&plain) {
            Ok(candidate) => candidate,
            Err(e) => return log::debug!("Not a candidate that can be used: {plain}: {e}"),
        };
        let ip = candidate.addr().ip();
        let now = self.turn_time();
        self.relays.iter_mut().for_each(|r| r.allow(ip, now));
        let kind = ["host", "srflx", "prflx", "relay"].into_iter().find(|k| *k == kind).unwrap_or("host");
        self.statistics().remote.push(Seen {
            kind,
            address: candidate.addr(),
            shown: shown.unwrap_or_else(|| address.into()),
            priority: parts[3].parse().unwrap_or(0),
        });
        match &mut self.rtc {
            Some(rtc) => rtc.add_remote_candidate(candidate),
            None => self.theirs.push(candidate),
        }
    }

    // ---- what goes and comes ----

    fn transmit(&mut self, t: str0m::net::Transmit) {
        if let Some((socket, _)) = self.sockets.iter().find(|(_, local)| *local == t.source) {
            let _ = socket.send_to(&t.contents, t.destination);
            return;
        }
        let now = self.turn_time();
        if let Some(relay) = self.relays.iter_mut().find(|r| r.address == Some(t.source)) {
            relay.allow(t.destination.ip(), now);
            let packet =
                client!(&mut relay.client, c => c.send_to(TransportType::Udp, t.destination, &t.contents[..], now).ok().flatten().map(|t| t.data.build()));
            if let Some(packet) = packet {
                relay.put(&packet);
            }
            relay.flush(now);
        }
    }

    fn receive(&mut self, from: SocketAddr, to: SocketAddr, data: &[u8]) {
        let Some(rtc) = &mut self.rtc else { return };
        // (Test hook: KWEB_RTC_LOSS=percent of what comes is lost, as on a bad line.)
        static LOSS: OnceLock<u32> = OnceLock::new();
        let loss = *LOSS.get_or_init(|| std::env::var("KWEB_RTC_LOSS").ok().and_then(|n| n.parse().ok()).unwrap_or(0));
        if loss > 0 && data.len() > 200 && (uuid::Uuid::new_v4().as_u128() % 100) < loss as u128 {
            return;
        }
        let now = Instant::now();
        let Ok(contents) = data.try_into() else { return };
        let receive = Receive { proto: str0m::net::Protocol::Udp, source: from, destination: to, contents };
        if let Err(e) = rtc.handle_input(Input::Receive(now, receive)) {
            log::debug!("A packet of a call: {e}");
        }
        self.drain();
    }

    fn read_near(&mut self, at: usize, buffer: &mut [u8]) {
        for _ in 0..512 {
            let Some((socket, local)) = self.sockets.get(at) else { return };
            let local = *local;
            let Ok((length, from)) = socket.recv_from(buffer) else { return };
            let data = &buffer[..length];
            if let Some((id, seen)) = stun::answer(data) {
                if let Some(q) = self.questions.iter().position(|q| q.id == id) {
                    self.questions.remove(q);
                    let is_new = |seen: &SocketAddr| *seen != local && !self.mine.iter().any(|(c, _)| c.addr() == *seen);
                    if let Some(seen) = seen.filter(is_new) {
                        if let Ok(candidate) = Candidate::server_reflexive(seen, local, "udp") {
                            self.my_candidate("srflx", candidate, seen.ip().to_string(), seen, Some(local));
                        }
                    }
                    continue;
                }
            }
            let data = data.to_vec();
            self.receive(from, local, &data);
        }
    }

    fn turn_time(&self) -> turn_client_proto::types::Instant {
        turn_client_proto::types::Instant::from_nanos(self.base.elapsed().as_nanos() as i64)
    }

    fn read_relay(&mut self, at: usize, writable: bool, buffer: &mut [u8]) {
        let now = self.turn_time();
        let mut came = Vec::new();
        {
            let Some(relay) = self.relays.get_mut(at) else { return };
            if writable {
                relay.is_writable();
            }
            while let Some(length) = relay.read(buffer) {
                let data = buffer[..length].to_vec();
                let transport = if matches!(relay.link, Link::Udp(_)) { TransportType::Udp } else { TransportType::Tcp };
                let transmit = TurnTransmit { data, transport, from: relay.server, to: relay.local };
                client!(&mut relay.client, c => {
                    if let TurnRecvRet::PeerData(data) = c.recv(transmit, now) {
                        came.push((data.peer, data.data().to_vec()));
                    }
                    while let Some(data) = c.poll_recv(now) {
                        came.push((data.peer, data.data().to_vec()));
                    }
                });
            }
        }
        let Some(to) = self.relays[at].address else { return };
        for (from, data) in came {
            self.receive(from, to, &data);
        }
    }

    fn turn_relays(&mut self) -> Instant {
        let now = self.turn_time();
        let mut until = Instant::now() + Duration::from_secs(1);
        let mut up = Vec::new();
        for relay in &mut self.relays {
            if let TurnPollRet::WaitUntil(at) = client!(&mut relay.client, c => c.poll(now)) {
                until = until.min(at.to_std(self.base));
            }
            relay.flush(now);
            while let Some(event) = client!(&mut relay.client, c => c.poll_event()) {
                match event {
                    TurnEvent::AllocationCreated(TransportType::Udp, address) if relay.address.is_none() => {
                        (relay.address, relay.settled) = (Some(address), true);
                        up.push((address, relay.local));
                    }
                    TurnEvent::AllocationCreateFailed(_) if !relay.settled => {
                        relay.settled = true;
                        (self.tell)(News::CandidateTrouble { url: relay.url.clone(), code: 401, text: "The server refuses to pass on".into() });
                    }
                    _ => {}
                }
            }
            if !relay.settled && relay.began.elapsed() > Duration::from_secs(10) {
                relay.settled = true;
                (self.tell)(News::CandidateTrouble { url: relay.url.clone(), code: 701, text: "The server does not answer".into() });
            }
        }
        for (address, local) in up {
            if let Ok(candidate) = Candidate::relayed(address, local, "udp") {
                self.my_candidate("relay", candidate, address.ip().to_string(), address, Some(local));
                let theirs: Vec<IpAddr> = self.statistics().remote.iter().map(|s| s.address.ip()).collect();
                self.relays.iter_mut().for_each(|r| theirs.iter().for_each(|ip| r.allow(*ip, now)));
            }
        }
        until
    }
}

impl Pipe {
    fn new(id: u32, wanted: Channel) -> Self {
        Self { id, inner: None, wanted, open: false, waits: VecDeque::new(), waiting: 0, taken: 0, told: 0, count: (0, 0, 0, 0) }
    }
}

impl Relay {
    fn new(server: &Server, to: SocketAddr, from: IpAddr) -> io::Result<Self> {
        let config = TurnConfig::new(TurnCredentials::new(&server.user, &server.password));
        let began = Instant::now();
        let new = |client, link, local| Self {
            client,
            link,
            url: server.url.clone(),
            local,
            server: to,
            address: None,
            allowed: HashSet::new(),
            settled: false,
            began,
        };
        if !server.tcp {
            let socket = socket(from)?;
            let local = socket.local_addr()?;
            return Ok(new(Client::Udp(TurnClientUdp::allocate(local, to, config)), Link::Udp(socket), local));
        }
        let tcp = TcpStream::connect(to)?;
        let local = tcp.local_addr().unwrap_or(SocketAddr::new(from, 1));
        let tls = if server.tls {
            let name = server.host.clone().try_into().map_err(|_| io::Error::other("not a name for a secure server"))?;
            let connection = rustls::ClientConnection::new(tls_config()?, name).map_err(io::Error::other)?;
            Some(Box::new(connection))
        } else {
            None
        };
        Ok(new(Client::Tcp(TurnClientTcp::allocate(local, to, config)), Link::Tcp { tcp, tls, out: Vec::new(), up: false }, local))
    }

    /// The server passes on only what comes from those it is told of.
    fn allow(&mut self, ip: IpAddr, now: turn_client_proto::types::Instant) {
        if self.address.is_some_and(|a| a.is_ipv4() == ip.is_ipv4()) && self.allowed.insert(ip) {
            let _ = client!(&mut self.client, c => c.create_permission(TransportType::Udp, ip, now));
            self.flush(now);
        }
    }

    fn flush(&mut self, now: turn_client_proto::types::Instant) {
        while let Some(t) = client!(&mut self.client, c => c.poll_transmit(now)) {
            self.put(t.data.as_ref());
        }
    }

    fn put(&mut self, data: &[u8]) {
        match &mut self.link {
            Link::Udp(socket) => drop(socket.send_to(data, self.server)),
            Link::Tcp { tls: Some(tls), .. } => drop(tls.writer().write_all(data)),
            Link::Tcp { out, .. } => out.extend_from_slice(data),
        }
        self.write();
    }

    fn is_writable(&mut self) {
        if let Link::Tcp { tcp, up, .. } = &mut self.link {
            *up |= tcp.peer_addr().is_ok();
        }
        self.write();
    }

    fn write(&mut self) {
        let Link::Tcp { tcp, tls, out, up: true } = &mut self.link else { return };
        match tls {
            Some(tls) => {
                while tls.wants_write() {
                    if tls.write_tls(tcp).is_err() {
                        break;
                    }
                }
            }
            None => {
                while !out.is_empty() {
                    match tcp.write(out) {
                        Ok(n) if n > 0 => drop(out.drain(..n)),
                        _ => break,
                    }
                }
            }
        }
    }

    fn read(&mut self, buffer: &mut [u8]) -> Option<usize> {
        match &mut self.link {
            Link::Udp(socket) => socket.recv_from(buffer).ok().map(|(length, _)| length),
            Link::Tcp { tcp, tls: None, .. } => tcp.read(buffer).ok().filter(|n| *n > 0),
            Link::Tcp { tcp, tls: Some(tls), .. } => loop {
                if let Ok(n @ 1..) = tls.reader().read(buffer) {
                    return Some(n);
                }
                match tls.read_tls(tcp) {
                    Ok(1..) => {
                        if let Err(e) = tls.process_new_packets() {
                            log::warn!("A relay's secure connection: {e}");
                            self.settled = true;
                            return None;
                        }
                        while tls.wants_write() && tls.write_tls(tcp).is_ok() {}
                    }
                    _ => return None,
                }
            },
        }
    }
}

fn tls_config() -> io::Result<Arc<rustls::ClientConfig>> {
    static CONFIG: OnceLock<Arc<rustls::ClientConfig>> = OnceLock::new();
    if let Some(config) = CONFIG.get() {
        return Ok(config.clone());
    }
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let verifier = rustls_platform_verifier::Verifier::new(provider.clone()).map_err(io::Error::other)?;
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(io::Error::other)?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(verifier))
        .with_no_client_auth();
    Ok(CONFIG.get_or_init(|| Arc::new(config)).clone())
}

fn socket(address: IpAddr) -> io::Result<UdpSocket> {
    use socket2::{Domain, Protocol, Socket, Type};
    let to = SocketAddr::new(address, 0);
    let socket = Socket::new(Domain::for_address(to), Type::DGRAM, Some(Protocol::UDP))?;
    // (A picture comes in a burst of packets.)
    let _ = socket.set_recv_buffer_size(1 << 20);
    let _ = socket.set_send_buffer_size(1 << 20);
    socket.set_nonblocking(true)?;
    socket.bind(&to.into())?;
    Ok(UdpSocket::from_std(socket.into()))
}

/// Where this computer can be reached: only the address the system itself goes out by (with a
/// VPN, the VPN's), or all there are.
fn own_addresses(only_the_usual: bool) -> Vec<IpAddr> {
    let usual = |to: &str, from: &str| {
        // (Nothing is sent: the system is asked which way it would go.)
        let socket = std::net::UdpSocket::bind(from).ok()?;
        socket.connect(to).ok()?;
        Some(socket.local_addr().ok()?.ip()).filter(|ip| !ip.is_unspecified() && !ip.is_loopback())
    };
    let usual: Vec<IpAddr> = [usual("[2001:db8::1]:9", "[::]:0"), usual("192.0.2.1:9", "0.0.0.0:0")].into_iter().flatten().collect();
    if only_the_usual {
        return usual;
    }
    let mut all = usual;
    for address in if_addrs::get_if_addrs().unwrap_or_default() {
        let ip = address.ip();
        let is_for_one_wire_only = matches!(ip, IpAddr::V6(v6) if v6.is_unicast_link_local());
        if !address.is_loopback() && !is_for_one_wire_only && !all.contains(&ip) {
            all.push(ip);
        }
    }
    all
}

// ---- for str0m ----

fn add_codec(config: &mut str0m::format::CodecConfig, codec: &Codec) {
    use str0m::format::Codec as C;
    let (kind, clock) = match codec.name {
        "opus" => (C::Opus, Frequency::FORTY_EIGHT_KHZ),
        "G722" => (C::G722, Frequency::EIGHT_KHZ),
        "PCMU" => (C::PCMU, Frequency::EIGHT_KHZ),
        "PCMA" => (C::PCMA, Frequency::EIGHT_KHZ),
        "VP8" => (C::Vp8, Frequency::NINETY_KHZ),
        "VP9" => (C::Vp9, Frequency::NINETY_KHZ),
        "H264" => (C::H264, Frequency::NINETY_KHZ),
        _ => return,
    };
    config.add_config(codec.number.into(), codec.again.map(Into::into), kind, clock, (codec.channels > 1).then_some(codec.channels as u8), format(codec));
}

fn format(codec: &Codec) -> FormatParams {
    let of = |name| crate::sdp::parameter(codec.parameters, name);
    let mut format = FormatParams::default();
    match codec.name {
        "opus" => format.use_inband_fec = Some(true),
        "VP9" => format.profile_id = Some(0),
        "H264" => {
            format.level_asymmetry_allowed = Some(true);
            format.packetization_mode = Some(of("packetization-mode").and_then(|m| m.parse().ok()).unwrap_or(0));
            format.profile_level_id = of("profile-level-id").and_then(|id| u32::from_str_radix(id, 16).ok());
        }
        _ => {}
    }
    format
}

fn extension(name: &str) -> Option<Extension> {
    Some(match name {
        "urn:ietf:params:rtp-hdrext:ssrc-audio-level" => Extension::AudioLevel,
        "http://www.webrtc.org/experiments/rtp-hdrext/abs-send-time" => Extension::AbsoluteSendTime,
        "urn:ietf:params:rtp-hdrext:toffset" => Extension::TransmissionTimeOffset,
        "urn:3gpp:video-orientation" => Extension::VideoOrientation,
        codecs::MID => Extension::RtpMid,
        codecs::TRANSPORT_CC => Extension::TransportSequenceNumber,
        codecs::RID => Extension::RtpStreamId,
        codecs::RID_AGAIN => Extension::RepairedRtpStreamId,
        _ => return None,
    })
}

fn extension_map(plan: &Plan) -> ExtensionMap {
    let mut map = ExtensionMap::empty();
    let agreed = plan.lines.iter().flat_map(|l| if let Line::Media { extensions, .. } = l { &extensions[..] } else { &[] }).map(|(n, name)| (*n, &**name));
    let mut used: HashSet<u8> = HashSet::new();
    let mut named: HashSet<&str> = HashSet::new();
    for (number, name) in agreed.chain(plan.known_extensions.iter().map(|(n, name)| (*n, &**name))) {
        if let Some(extension) = extension(name).filter(|_| (1..15).contains(&number) && !used.contains(&number) && !named.contains(name)) {
            map.set(number, extension);
            used.insert(number);
            named.insert(name);
        }
    }
    // (Those that only lines to come may have.)
    for name in [codecs::RID, codecs::RID_AGAIN] {
        let free = (1..15).find(|n| !used.contains(n));
        if let (false, Some(number), Some(extension)) = (named.contains(name), free, extension(name)) {
            map.set(number, extension);
            used.insert(number);
        }
    }
    map
}

/// What was agreed, as if the other side had offered just that: the one thing `str0m` is told.
fn as_offer(plan: &Plan) -> String {
    use std::fmt::Write as _;
    let mids: Vec<&str> = plan
        .lines
        .iter()
        .filter_map(|l| match l {
            Line::Media { mid, .. } | Line::Data { mid, .. } => Some(&**mid),
            Line::Nothing { .. } => None,
        })
        .collect();
    let mut s = format!("v=0\r\no=- 1 1 IN IP4 127.0.0.1\r\ns=-\r\nt=0 0\r\na=group:BUNDLE {}\r\n", mids.join(" "));
    if plan.other_is_lite {
        s += "a=ice-lite\r\n";
    }
    let common = |s: &mut String, mid: &str| {
        let setup = if plan.begins { "passive" } else { "active" };
        let _ = write!(
            s,
            "c=IN IP4 0.0.0.0\r\na=ice-ufrag:{}\r\na=ice-pwd:{}\r\na=fingerprint:{}\r\na=setup:{setup}\r\na=mid:{mid}\r\n",
            plan.other.name, plan.other.word, plan.fingerprint
        );
    };
    for line in &plan.lines {
        match line {
            Line::Nothing { mid, kind } => {
                let rest = if kind == "application" { "UDP/DTLS/SCTP webrtc-datachannel" } else { "UDP/TLS/RTP/SAVPF 0" };
                let _ = write!(s, "m={kind} 0 {rest}\r\n");
                common(&mut s, mid);
                s += "a=inactive\r\n";
            }
            Line::Data { mid, largest } => {
                s += "m=application 9 UDP/DTLS/SCTP webrtc-datachannel\r\n";
                common(&mut s, mid);
                let _ = write!(s, "a=sctp-port:5000\r\na=max-message-size:{largest}\r\n");
            }
            Line::Media { mid, kind, way, codecs, extensions, comes, layers, sends } => {
                // (Those it has no word for aren't used either.)
                let codecs: Vec<&Codec> = codecs.iter().filter(|c| c.name != "telephone-event").collect();
                let numbers: Vec<String> = codecs.iter().flat_map(|c| [Some(c.number), c.again]).flatten().map(|n| n.to_string()).collect();
                let _ = write!(s, "m={} 9 UDP/TLS/RTP/SAVPF {}\r\n", kind.name(), numbers.join(" "));
                common(&mut s, mid);
                let direction = match way.turned() {
                    w if w.sends() && w.receives() => "sendrecv",
                    w if w.sends() => "sendonly",
                    w if w.receives() => "recvonly",
                    _ => "inactive",
                };
                let _ = write!(s, "a={direction}\r\na=rtcp-mux\r\na=rtcp-rsize\r\n");
                for (number, name) in extensions {
                    let _ = write!(s, "a=extmap:{number} {name}\r\n");
                }
                for c in &codecs {
                    let channels = if c.channels > 1 { format!("/{}", c.channels) } else { String::new() };
                    let _ = write!(s, "a=rtpmap:{} {}/{}{channels}\r\na=rtcp-fb:{0} transport-cc\r\n", c.number, c.name, c.clock);
                    if *kind == Kind::Video {
                        let _ = write!(s, "a=rtcp-fb:{0} nack\r\na=rtcp-fb:{0} nack pli\r\na=rtcp-fb:{0} ccm fir\r\n", c.number);
                    }
                    if !c.parameters.is_empty() && matches!(c.name, "opus" | "H264") {
                        let _ = write!(s, "a=fmtp:{} {}\r\n", c.number, c.parameters);
                    }
                    if let Some(again) = c.again {
                        let _ = write!(s, "a=rtpmap:{again} rtx/{}\r\na=fmtp:{again} apt={}\r\n", c.clock, c.number);
                    }
                }
                let own_layers: Vec<&str> = sends.iter().map(|(rid, ..)| &**rid).filter(|rid| !rid.is_empty()).collect();
                layers.iter().for_each(|rid| s += &format!("a=rid:{rid} send\r\n"));
                own_layers.iter().for_each(|rid| s += &format!("a=rid:{rid} recv\r\n"));
                s += &match (layers.is_empty(), own_layers.is_empty()) {
                    (true, true) => String::new(),
                    (false, true) => format!("a=simulcast:send {}\r\n", layers.join(";")),
                    (true, false) => format!("a=simulcast:recv {}\r\n", own_layers.join(";")),
                    _ => format!("a=simulcast:send {} recv {}\r\n", layers.join(";"), own_layers.join(";")),
                };
                for (ssrc, again) in comes {
                    let _ = write!(s, "a=ssrc:{ssrc} cname:x\r\n");
                    if let Some(again) = again {
                        let _ = write!(s, "a=ssrc:{again} cname:x\r\na=ssrc-group:FID {ssrc} {again}\r\n");
                    }
                }
            }
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn servers() {
        let of = |url| Server::parse(url).map(|s| (s.host, s.port, s.relays, s.tcp, s.tls));
        assert_eq!(of("stun:stun.example.org"), Some(("stun.example.org".into(), 3478, false, false, false)));
        assert_eq!(of("turn:1.2.3.4:80?transport=tcp"), Some(("1.2.3.4".into(), 80, true, true, false)));
        assert_eq!(of("turns:t.example"), Some(("t.example".into(), 5349, true, true, true)));
        assert_eq!(of("stun:[2001:db8::1]:19302"), Some(("2001:db8::1".into(), 19302, false, false, false)));
        for wrong in ["stun:", "http://a", "stun:a?transport=udp", "turn:a?transport=x", "stun://a", "stun:a:99999", "nothing"] {
            assert_eq!(of(wrong), None, "{wrong}");
        }
    }
}
