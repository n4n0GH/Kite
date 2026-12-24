//! The one question to a STUN server that is needed: how am I seen from there? (RFC 8489)

use std::net::{IpAddr, SocketAddr};

const COOKIE: [u8; 4] = [0x21, 0x12, 0xa4, 0x42];

pub type Id = [u8; 12];

pub fn new_id() -> Id {
    let mut id = [0; 12];
    id.copy_from_slice(&uuid::Uuid::new_v4().as_bytes()[..12]);
    id
}

pub fn question(id: &Id) -> Vec<u8> {
    [&[0, 1, 0, 0], &COOKIE[..], &id[..]].concat()
}

/// Whether it begins as STUN's messages do.
pub fn begins(data: &[u8]) -> bool {
    data.len() >= 20 && data[0] & 0xc0 == 0 && data[3] & 3 == 0 && data[4..8] == COOKIE
}

/// How long the message is that this begins with, if it is all there.
pub fn whole(data: &[u8]) -> Option<usize> {
    let length = begins(data).then(|| 20 + usize::from(u16::from_be_bytes([data[2], data[3]])))?;
    (data.len() >= length).then_some(length)
}

/// Whether a packet is a message of STUN's and nothing else.
pub fn is_one(data: &[u8]) -> bool {
    whole(data) == Some(data.len())
}

pub fn id(data: &[u8]) -> Option<Id> {
    data.get(8..20)?.try_into().ok()
}

/// The number of the question a packet answers, and the address in it (none if it was refused).
pub fn answer(packet: &[u8]) -> Option<(Id, Option<SocketAddr>)> {
    if packet.len() < 20 || packet[4..8] != COOKIE || packet[0] & 0xc0 != 0 {
        return None;
    }
    let id: Id = packet[8..20].try_into().ok()?;
    match (packet[0], packet[1]) {
        (1, 1) => {}
        (1, 0x11) => return Some((id, None)),
        _ => return None,
    }
    let mut at = 20;
    let mut plain = None;
    while at + 4 <= packet.len() {
        let (kind, length) = (u16::from_be_bytes([packet[at], packet[at + 1]]), u16::from_be_bytes([packet[at + 2], packet[at + 3]]) as usize);
        let value = packet.get(at + 4..at + 4 + length)?;
        match kind {
            0x20 => return Some((id, address(value, Some(&packet[4..20])))),
            1 => plain = address(value, None),
            _ => {}
        }
        at += 4 + length.next_multiple_of(4);
    }
    Some((id, plain))
}

fn address(value: &[u8], mask: Option<&[u8]>) -> Option<SocketAddr> {
    let masked = |at: usize, mask_at: usize| value.get(at).map(|byte| byte ^ mask.map_or(0, |mask| mask[mask_at]));
    let port = u16::from_be_bytes([masked(2, 0)?, masked(3, 1)?]);
    let ip: IpAddr = match value.get(1)? {
        1 => {
            let mut ip = [0; 4];
            for (i, byte) in ip.iter_mut().enumerate() {
                *byte = masked(4 + i, i)?;
            }
            ip.into()
        }
        2 => {
            let mut ip = [0; 16];
            for (i, byte) in ip.iter_mut().enumerate() {
                *byte = masked(4 + i, i)?;
            }
            ip.into()
        }
        _ => return None,
    };
    Some(SocketAddr::new(ip, port))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seen_from_there() {
        // (RFC 5769, 2.2 and 2.3, without what follows the address.)
        let id = [0xb7, 0xe7, 0xa7, 0x01, 0xbc, 0x34, 0xd6, 0x86, 0xfa, 0x87, 0xdf, 0xae];
        let head = |length: u8| [&[1, 1, 0, length], &COOKIE[..], &id[..]].concat();
        let four = [head(12), vec![0, 0x20, 0, 8, 0, 1, 0xa1, 0x47, 0xe1, 0x12, 0xa6, 0x43]].concat();
        assert_eq!(answer(&four), Some((id, Some("192.0.2.1:32853".parse().unwrap()))));
        let six =
            [head(24), vec![0, 0x20, 0, 20, 0, 2, 0xa1, 0x47, 0x01, 0x13, 0xa9, 0xfa, 0xa5, 0xd3, 0xf1, 0x79, 0xbc, 0x25, 0xf4, 0xb5, 0xbe, 0xd2, 0xb9, 0xd9]]
                .concat();
        assert_eq!(answer(&six), Some((id, Some("[2001:db8:1234:5678:11:2233:4455:6677]:32853".parse().unwrap()))));
        for length in 0..six.len() {
            let _ = answer(&six[..length]);
        }
        assert_eq!(answer(&question(&id)), None);
    }
}
