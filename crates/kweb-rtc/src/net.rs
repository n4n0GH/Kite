//! The network, for calls. A page process has no sockets: Kite's process has them, and passes on
//! what comes and goes, through a pair of sockets that are only between the two. What it does not
//! pass on is anything but questions of STUN's to an address that has not answered in STUN's
//! words (as in Chromium): with a page that has been taken over, somebody could else talk to
//! whatever listens in the user's own network. Without page processes it goes the same way.

use std::collections::HashSet;
use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv6Addr, SocketAddr, TcpStream, ToSocketAddrs, UdpSocket};
use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use std::os::unix::net::UnixStream;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use kweb_bridge::{Handed, Known, Question};
use mio::event::Source;
use mio::unix::SourceFd;
use mio::{Interest, Registry, Token};
use socket2::{Domain, Protocol, Socket, Type};

use crate::{mdns, stun};

static ADDRESSES: Question<bool, Vec<IpAddr>> = Question::with("this computer's addresses", own_addresses_here);
static NAME: Question<(String, u16), Vec<SocketAddr>> = Question::with_slow("the addresses of a call's server", look_up_here);
static UDP: Question<IpAddr, Result<(Handed, SocketAddr), String>> =
    Question::with("a socket for a call", |address| open_udp(address).map_err(|error| error.to_string()));
type Secure = Option<String>;
static TCP: Question<(SocketAddr, Secure), Result<(Handed, SocketAddr), String>> =
    Question::with("a connection to a call's server", |(to, secure)| open_tcp(to, secure).map_err(|error| error.to_string()));

pub fn known(known: &mut Known) {
    known.heard.extend([&ADDRESSES as &dyn kweb_bridge::AnyHeard, &NAME, &UDP, &TCP]);
    mdns::known(known);
}

// ---- on the page's side ----

/// Where this computer can be reached: only the address the system itself goes out by (with a
/// VPN, the VPN's), or all there are.
pub(crate) fn own_addresses(only_the_usual: bool) -> Vec<IpAddr> {
    ADDRESSES.ask(only_the_usual).unwrap_or_default()
}

/// (It takes a while.)
pub(crate) fn look_up(host: &str, port: u16) -> Vec<SocketAddr> {
    NAME.ask((host.to_owned(), port)).unwrap_or_default()
}

/// A socket of Kite's, by its line.
pub(crate) struct Udp {
    line: Socket,
    pub local: SocketAddr,
}

/// (What comes and goes begins with the address it is from or for.)
const HEAD: usize = 18;

fn head(address: SocketAddr) -> [u8; HEAD] {
    let mut head = [0; HEAD];
    let ip = match address.ip() {
        IpAddr::V4(ip) => ip.to_ipv6_mapped(),
        IpAddr::V6(ip) => ip,
    };
    head[..16].copy_from_slice(&ip.octets());
    head[16..].copy_from_slice(&address.port().to_be_bytes());
    head
}

fn address_of(head: &[u8]) -> Option<SocketAddr> {
    let ip = Ipv6Addr::from(<[u8; 16]>::try_from(head.get(..16)?).ok()?);
    let port = u16::from_be_bytes([*head.get(16)?, *head.get(17)?]);
    Some(SocketAddr::new(ip.to_ipv4_mapped().map_or(IpAddr::V6(ip), IpAddr::V4), port))
}

fn no_answer() -> io::Error {
    io::Error::other("Kite does not answer")
}

impl Udp {
    pub(crate) fn new(address: IpAddr) -> io::Result<Self> {
        let (line, local) = UDP.ask(address).ok_or_else(no_answer)?.map_err(io::Error::other)?;
        let line = Socket::from(line.0);
        line.set_nonblocking(true)?;
        Ok(Self { line, local })
    }

    pub(crate) fn register(&self, registry: &Registry, token: Token) -> io::Result<()> {
        SourceFd(&self.line.as_raw_fd()).register(registry, token, Interest::READABLE)
    }

    /// (What there is no room for is lost, as it is on the way.)
    pub(crate) fn send_to(&self, data: &[u8], to: SocketAddr) {
        let _ = self.line.send_vectored(&[io::IoSlice::new(&head(to)), io::IoSlice::new(data)]);
    }

    /// None: nothing more for now, or for good.
    pub(crate) fn receive<'a>(&self, buffer: &'a mut [u8]) -> Option<(&'a [u8], SocketAddr)> {
        let length = (&self.line).read(buffer).ok().filter(|length| *length >= HEAD)?;
        Some((&buffer[HEAD..length], address_of(buffer)?))
    }
}

/// A connection to a server that relays: a line to Kite's process, where the connection is, and
/// its encryption.
pub(crate) fn connect(to: SocketAddr, secure: Secure) -> io::Result<(mio::net::UnixStream, SocketAddr)> {
    let (line, local) = TCP.ask((to, secure)).ok_or_else(no_answer)?.map_err(io::Error::other)?;
    let line = UnixStream::from(line.0);
    line.set_nonblocking(true)?;
    Ok((mio::net::UnixStream::from_std(line), local))
}

// ---- on Kite's ----

pub(crate) fn own_addresses_here(only_the_usual: bool) -> Vec<IpAddr> {
    let usual = |to: &str, from: &str| {
        // (Nothing is sent: the system is asked which way it would go.)
        let socket = UdpSocket::bind(from).ok()?;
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

fn look_up_here((host, port): (String, u16)) -> Vec<SocketAddr> {
    (&*host, port).to_socket_addrs().map(|all| all.collect()).unwrap_or_default()
}

fn open_udp(address: IpAddr) -> io::Result<(Handed, SocketAddr)> {
    let at = SocketAddr::new(address, 0);
    let socket = Socket::new(Domain::for_address(at), Type::DGRAM, Some(Protocol::UDP))?;
    // (A picture comes in a burst of packets.)
    let _ = socket.set_recv_buffer_size(1 << 20);
    let _ = socket.set_send_buffer_size(1 << 20);
    socket.set_nonblocking(true)?;
    socket.bind(&at.into())?;
    let socket = UdpSocket::from(socket);
    let local = socket.local_addr()?;
    let (ours, theirs) = Socket::pair(Domain::UNIX, Type::SEQPACKET, None)?;
    for end in [&ours, &theirs] {
        let _ = end.set_send_buffer_size(1 << 20);
    }
    ours.set_nonblocking(true)?;
    std::thread::Builder::new().name("rtc-udp".into()).spawn(move || pass_packets(&ours, &socket))?;
    Ok((Handed(OwnedFd::from(theirs)), local))
}

/// Waits until one of them is ready: which are, in the order asked. (None: nothing came of it,
/// or one is gone, with nothing left to be read.)
fn wait<const N: usize>(asked: [(RawFd, bool, bool); N], patience: Option<Duration>) -> Option<[bool; N]> {
    let mut all =
        asked.map(|(fd, read, write)| libc::pollfd { fd, events: if read { libc::POLLIN } else { 0 } | if write { libc::POLLOUT } else { 0 }, revents: 0 });
    loop {
        let patience = patience.map_or(-1, |patience| patience.as_millis() as libc::c_int);
        // SAFETY: as many structures as is said.
        let ready = unsafe { libc::poll(all.as_mut_ptr(), N as libc::nfds_t, patience) };
        match ready {
            0 => return None,
            1.. => {
                let is_gone = |one: &libc::pollfd| one.revents & (libc::POLLHUP | libc::POLLERR | libc::POLLNVAL) != 0 && one.revents & libc::POLLIN == 0;
                return (!all.iter().any(is_gone)).then(|| all.map(|one| one.revents != 0));
            }
            _ if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted => {}
            _ => return None,
        }
    }
}

/// The addresses that have said something in STUN's words.
#[derive(Default)]
struct Answered(HashSet<SocketAddr>);

impl Answered {
    const MOST: usize = 4096;

    fn may_go(&self, to: SocketAddr, data: &[u8]) -> bool {
        self.0.contains(&to) || stun::is_one(data)
    }

    fn may_come(&mut self, from: SocketAddr, data: &[u8]) -> bool {
        self.0.contains(&from) || stun::is_one(data) && (self.0.len() < Self::MOST && self.0.insert(from))
    }
}

/// Until the page's side is gone.
fn pass_packets(line: &Socket, socket: &UdpSocket) {
    let mut answered = Answered::default();
    let mut buffer = vec![0; HEAD + 65536];
    loop {
        let Some([said, came]) = wait([(line.as_raw_fd(), true, false), (socket.as_raw_fd(), true, false)], None) else { return };
        for _ in 0..if said { 64 } else { 0 } {
            match (&*line).read(&mut buffer) {
                Ok(0) => return,
                Ok(length) if length > HEAD => {
                    let data = &buffer[HEAD..length];
                    if let Some(to) = address_of(&buffer).filter(|to| answered.may_go(*to, data)) {
                        let _ = socket.send_to(data, to);
                    }
                }
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                Err(_) => return,
            }
        }
        for _ in 0..if came { 64 } else { 0 } {
            let Ok((length, from)) = socket.recv_from(&mut buffer[HEAD..]) else { break };
            // (Without what an address of the sixth version may have beside it.)
            let from = SocketAddr::new(from.ip(), from.port());
            if !answered.may_come(from, &buffer[HEAD..HEAD + length]) {
                continue;
            }
            buffer[..HEAD].copy_from_slice(&head(from));
            while let Err(error) = (&*line).write(&buffer[..HEAD + length]) {
                // (The page is slow: what comes meanwhile waits in the socket.)
                if error.kind() != io::ErrorKind::WouldBlock || wait([(line.as_raw_fd(), false, true)], Some(Duration::from_secs(5))).is_none() {
                    break;
                }
            }
        }
    }
}

fn open_tcp(to: SocketAddr, secure: Secure) -> io::Result<(Handed, SocketAddr)> {
    let tls = match secure {
        Some(name) => {
            let name = name.try_into().map_err(|_| io::Error::other("not a name for a secure server"))?;
            Some(rustls::ClientConnection::new(tls_config()?, name).map_err(io::Error::other)?)
        }
        None => None,
    };
    let socket = Socket::new(Domain::for_address(to), Type::STREAM, Some(Protocol::TCP))?;
    socket.set_nonblocking(true)?;
    match socket.connect(&to.into()) {
        Err(error) if error.raw_os_error() != Some(libc::EINPROGRESS) => return Err(error),
        _ => {}
    }
    let tcp = TcpStream::from(socket);
    let _ = tcp.set_nodelay(true);
    let local = tcp.local_addr()?;
    let (ours, theirs) = UnixStream::pair()?;
    ours.set_nonblocking(true)?;
    std::thread::Builder::new().name("rtc-tcp".into()).spawn(move || {
        if let Err(error) = pass_stream(&ours, &tcp, tls) {
            log::debug!("A relay's connection: {error}");
        }
    })?;
    Ok((Handed(theirs.into()), local))
}

/// The first question to a server, until it has answered: only `Allocate` of TURN's.
#[derive(Default)]
struct Greeting {
    said: Vec<u8>,
    asked: Option<stun::Id>,
    heard: Vec<u8>,
    done: bool,
}

const ALLOCATE: [u8; 2] = [0, 3];

impl Greeting {
    /// What of it may go to the server now.
    fn say(&mut self, data: &[u8]) -> io::Result<Vec<u8>> {
        if self.done {
            return Ok(data.to_vec());
        }
        self.said.extend_from_slice(data);
        let Some(length) = stun::whole(&self.said).filter(|_| self.asked.is_none()) else {
            let is_wrong = self.asked.is_none() && self.said.len() >= 20 && !stun::begins(&self.said) || self.said.len() > 1 << 16;
            return if is_wrong { Err(io::Error::other("not a question to a relay")) } else { Ok(Vec::new()) };
        };
        if self.said[..2] != ALLOCATE {
            return Err(io::Error::other("not the first question to a relay"));
        }
        self.asked = stun::id(&self.said);
        Ok(self.said.drain(..length).collect())
    }

    /// The server's: what has waited for it, if this is its answer.
    fn hear(&mut self, data: &[u8]) -> io::Result<Vec<u8>> {
        if self.done {
            return Ok(Vec::new());
        }
        self.heard.extend_from_slice(data);
        if self.heard.len() < 20 {
            return Ok(Vec::new());
        }
        if !stun::begins(&self.heard) || self.asked.is_none() || stun::id(&self.heard) != self.asked {
            return Err(io::Error::other("the server is none that relays"));
        }
        self.done = true;
        Ok(std::mem::take(&mut self.said))
    }
}

fn is_later(error: &io::Error) -> bool {
    matches!(error.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted)
}

/// Writes what goes without waiting.
fn write_some(mut to: impl Write, data: &mut Vec<u8>) -> io::Result<()> {
    while !data.is_empty() {
        match to.write(data) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(length) => drop(data.drain(..length)),
            Err(error) if is_later(&error) => break,
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

/// Until one of the sides is gone.
fn pass_stream(line: &UnixStream, mut tcp: &TcpStream, mut tls: Option<rustls::ClientConnection>) -> io::Result<()> {
    const MUCH: usize = 1 << 20;
    let connected = wait([(tcp.as_raw_fd(), false, true)], Some(Duration::from_secs(12)));
    if let Some(error) = tcp.take_error()? {
        return Err(error);
    }
    connected.ok_or(io::ErrorKind::TimedOut)?;
    let mut greeting = Greeting::default();
    let (mut goes, mut comes) = (Vec::new(), Vec::new());
    let mut buffer = vec![0; 1 << 16];
    loop {
        // (It takes only so much at a time: the rest waits in `goes`.)
        let waits_to_go = !goes.is_empty() || tls.as_ref().is_some_and(|tls| tls.wants_write());
        let asked = [(line.as_raw_fd(), goes.len() < MUCH, !comes.is_empty()), (tcp.as_raw_fd(), comes.len() < MUCH, waits_to_go)];
        let Some([line_is_ready, tcp_is_ready]) = wait(asked, None) else { return Ok(()) };
        if line_is_ready {
            write_some(line, &mut comes)?;
            if goes.len() < MUCH {
                match (&*line).read(&mut buffer) {
                    Ok(0) => return Ok(()),
                    Ok(length) => goes.extend(greeting.say(&buffer[..length])?),
                    Err(error) if is_later(&error) => {}
                    Err(error) => return Err(error),
                }
            }
        }
        if tcp_is_ready && comes.len() < MUCH {
            let (length, over) = match &mut tls {
                None => match tcp.read(&mut buffer) {
                    Ok(length) => (length, length == 0),
                    Err(error) if is_later(&error) => (0, false),
                    Err(error) => return Err(error),
                },
                Some(tls) => {
                    let over = match tls.read_tls(&mut tcp) {
                        Ok(length) => length == 0,
                        Err(error) if is_later(&error) => false,
                        Err(error) => return Err(error),
                    };
                    tls.process_new_packets().map_err(io::Error::other)?;
                    let mut length = 0;
                    while let Ok(more @ 1..) = tls.reader().read(&mut buffer[length..]) {
                        length += more;
                    }
                    (length, over)
                }
            };
            goes.extend(greeting.hear(&buffer[..length])?);
            comes.extend_from_slice(&buffer[..length]);
            if over {
                let _ = write_some(line, &mut comes);
                return Ok(());
            }
        }
        match &mut tls {
            None => write_some(tcp, &mut goes)?,
            Some(tls) => {
                let taken = tls.writer().write(&goes)?;
                goes.drain(..taken);
                while tls.wants_write() {
                    match tls.write_tls(&mut tcp) {
                        Ok(_) => {}
                        Err(error) if is_later(&error) => break,
                        Err(error) => return Err(error),
                    }
                }
            }
        }
        write_some(line, &mut comes)?;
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

#[cfg(test)]
mod tests {
    use super::*;

    fn stun_message(kind: [u8; 2], id: u8) -> Vec<u8> {
        [&kind[..], &[0, 4, 0x21, 0x12, 0xa4, 0x42], &[id; 12], &[1, 2, 3, 4]].concat()
    }

    #[test]
    fn addresses_go_along() {
        for address in ["1.2.3.4:5", "[2001:db8::7]:65535"] {
            let address: SocketAddr = address.parse().unwrap();
            assert_eq!(address_of(&head(address)), Some(address));
        }
        assert_eq!(address_of(&[0; 17]), None);
    }

    /// To a neighbour that says nothing in STUN's words only STUN's questions go, and nothing
    /// else of his comes.
    #[test]
    fn only_who_answers_is_talked_to() {
        let neighbour = UdpSocket::bind("127.0.0.1:0").unwrap();
        neighbour.set_read_timeout(Some(Duration::from_millis(300))).unwrap();
        let at = neighbour.local_addr().unwrap();
        let (line, local) = open_udp("127.0.0.1".parse().unwrap()).unwrap();
        let line = Udp { line: Socket::from(line.0), local };
        line.line.set_read_timeout(Some(Duration::from_millis(300))).unwrap();
        let mut buffer = [0; 2000];
        line.send_to(b"GET / HTTP/1.0", at);
        assert!(neighbour.recv_from(&mut buffer).is_err());
        line.send_to(&stun_message([0, 1], 7), at);
        assert_eq!(neighbour.recv_from(&mut buffer).unwrap(), (24, local));
        neighbour.send_to(b"220 mail", local).unwrap();
        assert_eq!(line.receive(&mut buffer), None);
        neighbour.send_to(&stun_message([1, 1], 7), local).unwrap();
        assert_eq!(line.receive(&mut buffer), Some((&stun_message([1, 1], 7)[..], at)));
        line.send_to(b"sound", at);
        assert_eq!(neighbour.recv_from(&mut buffer).unwrap().0, 5);
        neighbour.send_to(b"sound too", local).unwrap();
        assert_eq!(line.receive(&mut buffer), Some((&b"sound too"[..], at)));
    }

    /// The same with a connection: a relay's first answer opens it, and what is no question to a
    /// relay never arrives.
    #[test]
    fn a_connection_begins_with_a_relays_answer() {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let talk = |first: &[u8]| {
            let (line, _) = open_tcp(server.local_addr().unwrap(), None).unwrap();
            let mut line = UnixStream::from(line.0);
            let (tcp, _) = server.accept().unwrap();
            for end in [line.set_read_timeout(Some(Duration::from_millis(400))), tcp.set_read_timeout(Some(Duration::from_millis(400)))] {
                end.unwrap();
            }
            line.write_all(first).unwrap();
            (line, tcp)
        };
        let mut buffer = [0; 2000];
        for wrong in [&b"GET / HTTP/1.0\r\nHost: localhost\r\n\r\n"[..], &stun_message([0, 1], 7)] {
            let (_line, mut tcp) = talk(wrong);
            assert_eq!(tcp.read(&mut buffer).unwrap_or(0), 0);
        }
        let ask = stun_message(ALLOCATE, 7);
        let (mut line, mut tcp) = talk(&[&ask[..], b"more"].concat());
        assert_eq!(tcp.read(&mut buffer).unwrap(), ask.len());
        assert!(tcp.read(&mut buffer).is_err(), "more before the answer");
        let answer = stun_message([1, 0x13], 7);
        tcp.write_all(&answer).unwrap();
        assert_eq!(line.read(&mut buffer).unwrap(), answer.len());
        assert_eq!(tcp.read(&mut buffer).unwrap(), 4);
        // Another's answer is none.
        let (mut line, mut tcp) = talk(&ask);
        assert_eq!(tcp.read(&mut buffer).unwrap(), ask.len());
        tcp.write_all(&stun_message([1, 0x13], 8)).unwrap();
        assert_eq!(line.read(&mut buffer).unwrap_or(0), 0);
    }
}
