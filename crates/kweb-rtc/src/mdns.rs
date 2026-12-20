//! Names in place of this computer's own addresses: a page that isn't to know them gets
//! `<random>.local`, and whoever is in the same network can ask what is behind it (multicast DNS,
//! RFC 6762, as Firefox and Chromium do). One thread for the whole program, once it is needed.

use socket2::{Domain, Protocol, Socket, Type};
use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket};
use std::sync::{Mutex, MutexGuard, OnceLock};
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
    own: HashMap<String, IpAddr>,
    questions: Vec<Question>,
}

static DESK: OnceLock<Mutex<Desk>> = OnceLock::new();
static SOCKETS: OnceLock<Vec<(UdpSocket, SocketAddr)>> = OnceLock::new();

fn desk() -> MutexGuard<'static, Desk> {
    DESK.get_or_init(Mutex::default).lock().unwrap_or_else(|e| e.into_inner())
}

/// A name for the address, until it is dropped.
pub struct Name(pub String);

impl Name {
    pub fn new(address: IpAddr) -> Self {
        let name = format!("{}.local", uuid::Uuid::new_v4());
        desk().own.insert(name.clone(), address);
        sockets();
        Self(name)
    }
}

impl Drop for Name {
    fn drop(&mut self) {
        desk().own.remove(&self.0);
    }
}

/// Asks the network who has that name.
pub fn resolve(name: &str, answer: Answer) {
    let name = name.trim_end_matches('.').to_ascii_lowercase();
    // (Another page here, say.)
    let own = desk().own.get(&name).copied();
    if own.is_some() {
        return answer(own);
    }
    let now = Instant::now();
    desk().questions.push(Question { name, answer, until: now + PATIENCE, again: now });
    sockets();
}

fn sockets() -> &'static [(UdpSocket, SocketAddr)] {
    SOCKETS.get_or_init(|| {
        let mut all = Vec::new();
        for address in if_addrs::get_if_addrs().unwrap_or_default() {
            if address.is_loopback() {
                continue;
            }
            let made = match address.ip() {
                IpAddr::V4(ip) => open(Some(ip), 0).map(|s| (s, SocketAddr::from((GROUP, PORT)))),
                IpAddr::V6(_) => open(None, address.index.unwrap_or(0)).map(|s| (s, SocketAddr::from((GROUP6, PORT)))),
            };
            match made {
                Ok(made) => all.push(made),
                Err(e) => log::debug!("No names at {}: {e}", address.name),
            }
        }
        for at in 0..all.len() {
            let _ = std::thread::Builder::new().name("rtc-names".into()).spawn(move || listen(at));
        }
        let _ = std::thread::Builder::new().name("rtc-names-ask".into()).spawn(ask);
        all
    })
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
    Ok(socket.into())
}

fn ask() {
    loop {
        std::thread::sleep(Duration::from_millis(50));
        let now = Instant::now();
        let mut over = Vec::new();
        let mut send = Vec::new();
        {
            let mut desk = desk();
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
            for (socket, group) in sockets() {
                let _ = socket.send_to(&packet, group);
            }
        }
    }
}

fn listen(at: usize) {
    // (The sockets are there as soon as whoever started this is done.)
    while SOCKETS.get().is_none() {
        std::thread::sleep(Duration::from_millis(1));
    }
    let (socket, group) = &sockets()[at];
    let mut buffer = [0u8; 9000];
    loop {
        let Ok((length, _)) = socket.recv_from(&mut buffer) else {
            std::thread::sleep(Duration::from_secs(1));
            continue;
        };
        let Some(message) = read(&buffer[..length]) else { continue };
        match message {
            Message::Questions(names) => {
                let mut packet = vec![0, 0, 0x84, 0, 0, 0, 0, 0, 0, 0, 0, 0];
                let mut count = 0u8;
                for (name, address) in desk().own.iter().filter(|(name, _)| names.contains(name)) {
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
