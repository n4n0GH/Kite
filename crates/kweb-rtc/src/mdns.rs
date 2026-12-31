//! Names in place of this computer's own addresses: a page that isn't to know them gets
//! `<random>.local`, and whoever is in the same network can ask what is behind it (multicast DNS,
//! RFC 6762, as Firefox and Chromium do). In Kite's process, for all pages; some threads for the
//! whole program, once it is needed.

use kweb_bridge::Word;
use socket2::{Domain, Protocol, Socket, Type};
use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket};
use std::sync::{Arc, Condvar, LazyLock, Mutex, MutexGuard, Once};
use std::time::{Duration, Instant};

const PORT: u16 = 5353;
const GROUP: Ipv4Addr = Ipv4Addr::new(224, 0, 0, 251);
const GROUP6: Ipv6Addr = Ipv6Addr::new(0xff02, 0, 0, 0, 0, 0, 0, 0xfb);
const PATIENCE: Duration = Duration::from_secs(5);

type Answer = Box<dyn FnOnce(Option<IpAddr>) + Send>;

struct Question {
    name: String,
    answer: Answer,
    until: Instant,
    again: Instant,
}

#[derive(Default)]
struct Desk {
    /// With the page process that has it.
    own: HashMap<String, (IpAddr, u64)>,
    questions: Vec<Question>,
}

/// Where names are asked for and answered: by this address of the computer's, in its network.
struct Line {
    socket: UdpSocket,
    group: SocketAddr,
    of: IpAddr,
}

static DESK: LazyLock<Mutex<Desk>> = LazyLock::new(Mutex::default);
/// There is something to ask.
static ASKS: Condvar = Condvar::new();
static LINES: Mutex<Vec<Arc<Line>>> = Mutex::new(Vec::new());

fn desk() -> MutexGuard<'static, Desk> {
    DESK.lock().unwrap_or_else(|e| e.into_inner())
}

fn lines() -> MutexGuard<'static, Vec<Arc<Line>>> {
    LINES.lock().unwrap_or_else(|e| e.into_inner())
}

static NEW: kweb_bridge::Question<IpAddr, Option<String>> = kweb_bridge::Question::with("a name for this computer", name_here);
static OVER: Word<String> = Word::with("a name for this computer is over", |name| {
    let mut desk = desk();
    if desk.own.get(&name).is_some_and(|(_, whose)| *whose == asker()) {
        desk.own.remove(&name);
    }
});
static RESOLVE: kweb_bridge::Question<String, Option<IpAddr>> = kweb_bridge::Question::with_slow("who has a name", |name| {
    let (tell, told) = std::sync::mpsc::channel();
    resolve_here(
        &name,
        Box::new(move |address| {
            let _ = tell.send(address);
        }),
    );
    told.recv_timeout(PATIENCE * 2).ok().flatten()
});

pub(crate) fn known(known: &mut kweb_bridge::Known) {
    known.heard.extend([&NEW as &dyn kweb_bridge::AnyHeard, &OVER, &RESOLVE]);
}

/// The process of the page that asks.
fn asker() -> u64 {
    kweb_bridge::caller().map_or(0, |(number, _)| number)
}

fn name_here(address: IpAddr) -> Option<String> {
    // (A name is for an address of this computer, and not for whatever a page process says.)
    if !crate::net::own_addresses_here(false).contains(&address) {
        return None;
    }
    static CLEARS: Once = Once::new();
    CLEARS.call_once(|| kweb_bridge::on_gone(|process| desk().own.retain(|_, (_, whose)| *whose != process)));
    let name = format!("{}.local", uuid::Uuid::new_v4());
    desk().own.insert(name.clone(), (address, asker()));
    look_at_networks();
    Some(name)
}

/// A name for the address, until it is dropped.
pub struct Name(pub String);

impl Name {
    pub fn new(address: IpAddr) -> Option<Self> {
        NEW.ask(address).flatten().map(Self)
    }
}

impl Drop for Name {
    fn drop(&mut self) {
        OVER.tell(std::mem::take(&mut self.0));
    }
}

/// Asks the network who has that name.
pub fn resolve(name: &str, answer: Answer) {
    static NAMES: crate::Few = crate::Few::new();
    let name = name.to_owned();
    NAMES.run("rtc-name", Box::new(move || answer(RESOLVE.ask(name).flatten())));
}

fn resolve_here(name: &str, answer: Answer) {
    let name = name.trim_end_matches('.').to_ascii_lowercase();
    // (Another page here, say.)
    let own = desk().own.get(&name).map(|(address, _)| *address);
    if own.is_some() {
        return answer(own);
    }
    look_at_networks();
    let now = Instant::now();
    desk().questions.push(Question { name, answer, until: now + PATIENCE, again: now });
    ASKS.notify_all();
}

/// Has a line in each network there is now. (The computer may have moved to another since.)
fn look_at_networks() {
    static ASKER: Once = Once::new();
    ASKER.call_once(|| drop(std::thread::Builder::new().name("rtc-names-ask".into()).spawn(ask)));
    // (If they can't be told just now, those there are stay.)
    let Ok(there) = if_addrs::get_if_addrs() else { return };
    let mut lines = lines();
    lines.retain(|line| there.iter().any(|address| address.ip() == line.of));
    for address in there.iter().filter(|address| !address.is_loopback()) {
        let of = address.ip();
        if lines.iter().any(|line| line.of == of) {
            continue;
        }
        let (made, group) = match of {
            IpAddr::V4(ip) => (open(Some(ip), 0), SocketAddr::from((GROUP, PORT))),
            IpAddr::V6(_) => (open(None, address.index.unwrap_or(0)), SocketAddr::from((GROUP6, PORT))),
        };
        match made {
            Ok(socket) => {
                let line = Arc::new(Line { socket, group, of });
                lines.push(line.clone());
                let _ = std::thread::Builder::new().name("rtc-names".into()).spawn(move || listen(&line));
            }
            Err(e) => log::debug!("No names at {}: {e}", address.name),
        }
    }
}

fn open(v4: Option<Ipv4Addr>, interface: u32) -> io::Result<UdpSocket> {
    let socket = Socket::new(if v4.is_some() { Domain::IPV4 } else { Domain::IPV6 }, Type::DGRAM, Some(Protocol::UDP))?;
    socket.set_reuse_address(true)?;
    socket.set_reuse_port(true)?;
    match v4 {
        Some(ip) => {
            socket.bind(&SocketAddr::from((GROUP, PORT)).into())?;
            socket.join_multicast_v4(&GROUP, &ip)?;
            socket.set_multicast_if_v4(&ip)?;
            socket.set_multicast_loop_v4(true)?;
        }
        None => {
            socket.set_only_v6(true)?;
            socket.bind(&SocketAddr::from((GROUP6, PORT)).into())?;
            socket.join_multicast_v6(&GROUP6, interface)?;
            socket.set_multicast_if_v6(interface)?;
            socket.set_multicast_loop_v6(true)?;
        }
    }
    // (Now and then it is looked whether the network is still there.)
    socket.set_read_timeout(Some(Duration::from_secs(60)))?;
    Ok(socket.into())
}

fn ask() {
    loop {
        let mut over = Vec::new();
        let mut send = Vec::new();
        {
            let mut desk = ASKS.wait_while(desk(), |desk| desk.questions.is_empty()).unwrap_or_else(|e| e.into_inner());
            let now = Instant::now();
            let mut at = 0;
            while at < desk.questions.len() {
                let q = &mut desk.questions[at];
                if q.until <= now {
                    over.push(desk.questions.swap_remove(at));
                    continue;
                }
                if q.again <= now {
                    q.again = now + Duration::from_millis(700);
                    send.push(q.name.clone());
                }
                at += 1;
            }
        }
        for q in over {
            (q.answer)(None);
        }
        for name in send {
            let mut packet = vec![0, 0, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0];
            for kind in [1u8, 28] {
                write_name(&mut packet, &name);
                packet.extend([0, kind, 0, 1]);
            }
            for line in lines().iter() {
                let _ = line.socket.send_to(&packet, line.group);
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Until its network is gone.
fn listen(line: &Arc<Line>) {
    let Line { socket, group, .. } = &**line;
    let mut buffer = [0u8; 9000];
    loop {
        let length = match socket.recv_from(&mut buffer) {
            Ok((length, _)) => length,
            Err(error) => {
                if !lines().iter().any(|there| Arc::ptr_eq(there, line)) {
                    return;
                }
                if !matches!(error.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) {
                    std::thread::sleep(Duration::from_secs(1));
                }
                continue;
            }
        };
        let Some(message) = read(&buffer[..length]) else { continue };
        match message {
            Message::Questions(names) => {
                let mut packet = vec![0, 0, 0x84, 0, 0, 0, 0, 0, 0, 0, 0, 0];
                let mut count = 0u8;
                for (name, (address, _)) in desk().own.iter().filter(|(name, _)| names.contains(name)) {
                    write_name(&mut packet, name);
                    let (kind, data) = match address {
                        IpAddr::V4(ip) => (1u8, ip.octets().to_vec()),
                        IpAddr::V6(ip) => (28, ip.octets().to_vec()),
                    };
                    packet.extend([0, kind, 0x80, 1, 0, 0, 0, 120, 0, data.len() as u8]);
                    packet.extend(data);
                    count += 1;
                }
                if count > 0 {
                    packet[7] = count;
                    let _ = socket.send_to(&packet, group);
                }
            }
            Message::Answers(answers) => {
                let mut done = Vec::new();
                {
                    let mut desk = desk();
                    for (name, address) in answers {
                        while let Some(at) = desk.questions.iter().position(|q| q.name == name) {
                            done.push((desk.questions.swap_remove(at), address));
                        }
                    }
                }
                for (q, address) in done {
                    (q.answer)(Some(address));
                }
            }
        }
    }
}

fn write_name(packet: &mut Vec<u8>, name: &str) {
    for part in name.split('.').filter(|p| !p.is_empty() && p.len() < 64) {
        packet.push(part.len() as u8);
        packet.extend(part.as_bytes());
    }
    packet.push(0);
}

enum Message {
    Questions(Vec<String>),
    Answers(Vec<(String, IpAddr)>),
}

fn read(packet: &[u8]) -> Option<Message> {
    let number = |at: usize| Some(u16::from_be_bytes([*packet.get(at)?, *packet.get(at + 1)?]));
    let is_answer = packet.get(2)? & 0x80 != 0;
    let (questions, answers) = (number(4)?, number(6)?.saturating_add(number(8)?).saturating_add(number(10)?));
    let mut at = 12;
    let mut names = Vec::new();
    for _ in 0..questions {
        let (name, next) = read_name(packet, at)?;
        names.push(name);
        at = next + 4;
    }
    if !is_answer {
        return Some(Message::Questions(names));
    }
    let mut found = Vec::new();
    for _ in 0..answers {
        let (name, next) = read_name(packet, at)?;
        let (kind, length) = (number(next)?, number(next + 8)? as usize);
        let data = packet.get(next + 10..next + 10 + length)?;
        match kind {
            1 => found.push((name, IpAddr::from(<[u8; 4]>::try_from(data).ok()?))),
            28 => found.push((name, IpAddr::from(<[u8; 16]>::try_from(data).ok()?))),
            _ => {}
        }
        at = next + 10 + length;
    }
    Some(Message::Answers(found))
}

fn read_name(packet: &[u8], mut at: usize) -> Option<(String, usize)> {
    let mut name = String::new();
    let mut end = None;
    // (A name may point to another place in the packet, but not round and round.)
    for _ in 0..40 {
        let length = *packet.get(at)? as usize;
        if length & 0xc0 == 0xc0 {
            end.get_or_insert(at + 2);
            at = (length & 0x3f) << 8 | *packet.get(at + 1)? as usize;
            continue;
        }
        at += 1;
        if length == 0 {
            return Some((name.to_ascii_lowercase(), end.unwrap_or(at)));
        }
        if !name.is_empty() {
            name.push('.');
        }
        name.push_str(&String::from_utf8_lossy(packet.get(at..at + length)?));
        at += length;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packets() {
        let mut packet = vec![0, 0, 0x84, 0, 0, 0, 0, 2, 0, 0, 0, 0];
        write_name(&mut packet, "Abc-1.local");
        packet.extend([0, 1, 0x80, 1, 0, 0, 0, 120, 0, 4, 10, 0, 0, 7]);
        packet.extend([0xc0, 12, 0, 28, 0x80, 1, 0, 0, 0, 120, 0, 16]);
        packet.extend(Ipv6Addr::LOCALHOST.octets());
        let Some(Message::Answers(found)) = read(&packet) else { panic!() };
        assert_eq!(found, [("abc-1.local".into(), IpAddr::from([10, 0, 0, 7])), ("abc-1.local".into(), IpAddr::from(Ipv6Addr::LOCALHOST))]);
        // Cut off anywhere, or pointing at itself: no more than nothing comes of it.
        for length in 0..packet.len() {
            let _ = read(&packet[..length]);
        }
        assert!(read(&[0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0xc0, 12]).is_none());
    }
}
