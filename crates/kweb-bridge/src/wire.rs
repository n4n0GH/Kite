//! The socket between Kite and a page process: packets of a topic, some bytes and maybe file
//! descriptors, each way. Sending never waits for the other side: a thread for each
//! direction does, so that two that tell each other much cannot stop each other.

use std::cell::RefCell;
use std::io::{IoSlice, IoSliceMut, Read, Seek, Write};
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, OwnedFd};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;

use rustix::io::Errno;
use rustix::net::{RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, SendAncillaryBuffer, SendAncillaryMessage, SendFlags};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

/// What is longer than this goes in a file of memory that is handed over: a packet has to fit
/// into the socket's buffer.
const LONG: usize = 32 * 1024;
/// And nothing is as long as this.
const LONGEST: u64 = 2 << 30;
/// How many file descriptors one packet can have (Linux takes 253).
const MOST_HANDED: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    /// Kite's first packet to a page process: the process's number.
    Hello,
    /// The settings are all there.
    Ready,
    Setting,
    Order,
    Word,
    Question,
    Answer,
    NoAnswer,
}

pub struct Packet {
    pub kind: Kind,
    pub topic: String,
    pub number: u64,
    pub body: Vec<u8>,
    handed: RefCell<Vec<Option<OwnedFd>>>,
}

#[derive(Serialize, Deserialize)]
struct Head<'a> {
    kind: Kind,
    topic: &'a str,
    number: u64,
    /// The body is in the last file descriptor and not in the packet.
    apart: bool,
}

/// A file descriptor as part of what is told. The one who is told has one of their own.
#[derive(Debug)]
pub struct Handed(pub OwnedFd);

thread_local! {
    /// The file descriptors of what is being packed or unpacked on this thread.
    static HANDED: RefCell<Vec<Option<OwnedFd>>> = const { RefCell::new(Vec::new()) };
}

impl Serialize for Handed {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let own = self.0.try_clone().map_err(serde::ser::Error::custom)?;
        let place = HANDED.with(|handed| {
            let mut handed = handed.borrow_mut();
            handed.push(Some(own));
            handed.len() as u32 - 1
        });
        place.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Handed {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let place = u32::deserialize(deserializer)? as usize;
        let own = HANDED.with(|handed| handed.borrow_mut().get_mut(place).and_then(Option::take));
        own.map(Handed).ok_or_else(|| serde::de::Error::custom("a file descriptor is missing"))
    }
}

/// Many bytes, packed in one piece (a `Vec<u8>` is packed byte by byte).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Bytes(pub Vec<u8>);

impl Serialize for Bytes {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_bytes(&self.0)
    }
}

impl<'de> Deserialize<'de> for Bytes {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Piece;
        impl serde::de::Visitor<'_> for Piece {
            type Value = Bytes;
            fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
                formatter.write_str("bytes")
            }
            fn visit_bytes<E>(self, bytes: &[u8]) -> Result<Bytes, E> {
                Ok(Bytes(bytes.to_vec()))
            }
            fn visit_byte_buf<E>(self, bytes: Vec<u8>) -> Result<Bytes, E> {
                Ok(Bytes(bytes))
            }
        }
        deserializer.deserialize_bytes(Piece)
    }
}

pub fn pack<T: Serialize>(topic: &str, value: &T) -> Option<(Vec<u8>, Vec<OwnedFd>)> {
    // (A thread that ends has none any more, and may still log or panic, which goes over the
    // bridge: a panic here would then end the whole process.)
    let before = HANDED.try_with(|handed| std::mem::take(&mut *handed.borrow_mut())).ok()?;
    let bytes = postcard::to_stdvec(value);
    let handed = HANDED.with(|handed| std::mem::replace(&mut *handed.borrow_mut(), before));
    match bytes {
        Ok(bytes) => Some((bytes, handed.into_iter().flatten().collect())),
        Err(error) => {
            log::error!("kweb: \"{topic}\" could not be packed: {error}");
            None
        }
    }
}

pub fn unpack<T: DeserializeOwned>(topic: &str, packet: &Packet) -> Option<T> {
    let before = HANDED.with(|handed| std::mem::replace(&mut *handed.borrow_mut(), packet.handed.take()));
    let value = postcard::from_bytes(&packet.body);
    HANDED.with(|handed| *handed.borrow_mut() = before);
    match value {
        Ok(value) => Some(value),
        Err(error) => {
            log::error!("kweb: \"{topic}\" could not be unpacked: {error}");
            None
        }
    }
}

/// Two ends of a new wire. (Each closed at `exec`.)
pub fn pair() -> std::io::Result<(OwnedFd, OwnedFd)> {
    use rustix::net::{socketpair, AddressFamily, SocketFlags, SocketType};
    // (Packets that arrive whole or not at all, in their order, and an end when the other
    // side is gone.)
    Ok(socketpair(AddressFamily::UNIX, SocketType::SEQPACKET, SocketFlags::CLOEXEC, None)?)
}

enum ToSend {
    Packet(Vec<u8>, Vec<OwnedFd>),
    /// Says when everything before it has been sent.
    Flush(mpsc::Sender<()>),
}

pub struct Link {
    out: mpsc::Sender<ToSend>,
    closed: AtomicBool,
    packets: AtomicU64,
}

impl Link {
    /// The threads that send and that hear. `gone` is called when the other side has closed
    /// its end, or is no more; or has not read what it was sent for as long as `patience`.
    pub fn start(
        socket: OwnedFd,
        name: &str,
        patience: Option<Duration>,
        mut heard: impl FnMut(&Arc<Link>, Packet) + Send + 'static,
        gone: impl FnOnce() + Send + 'static,
    ) -> std::io::Result<Arc<Link>> {
        rustix::net::sockopt::set_socket_timeout(&socket, rustix::net::sockopt::Timeout::Send, patience)?;
        let socket = Arc::new(socket);
        let (out, to_send) = mpsc::channel();
        let link = Arc::new(Link { out, closed: AtomicBool::new(false), packets: AtomicU64::new(0) });
        let own = socket.clone();
        std::thread::Builder::new().name(format!("to {name}")).stack_size(256 * 1024).spawn(move || {
            for next in to_send {
                match next {
                    ToSend::Packet(bytes, handed) => {
                        // (One left out, and the other side would wait for it for ever: then
                        // rather no more of it at all.)
                        if let Err(error) = send(&own, &bytes, &handed) {
                            if !matches!(error, Errno::PIPE | Errno::CONNRESET) {
                                log::error!("kweb: a packet of {} bytes was not sent: {error}", bytes.len());
                            }
                            break;
                        }
                    }
                    ToSend::Flush(done) => {
                        let _ = done.send(());
                    }
                }
            }
            // (Nobody can send any more: the other side learns of it.)
            let _ = rustix::net::shutdown(&*own, rustix::net::Shutdown::Both);
        })?;
        // (Weakly, so that a link nobody holds any more closes.)
        let weak = Arc::downgrade(&link);
        std::thread::Builder::new().name(format!("from {name}")).spawn(move || {
            let hears = std::panic::AssertUnwindSafe(|| {
                while let Ok(Some(packet)) = receive(&socket) {
                    let Some(link) = weak.upgrade() else { break };
                    heard(&link, packet);
                }
            });
            // (Whatever ends it, `gone` is told: who waits there would else wait for ever.)
            if std::panic::catch_unwind(hears).is_err() {
                log::error!("kweb: a bridge ended with a panic");
            }
            let _ = rustix::net::shutdown(&*socket, rustix::net::Shutdown::Both);
            if let Some(link) = weak.upgrade() {
                link.closed.store(true, Ordering::SeqCst);
            }
            gone();
        })?;
        Ok(link)
    }

    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    /// How many packets have been sent.
    pub fn packets(&self) -> u64 {
        self.packets.load(Ordering::SeqCst)
    }

    /// Whether it could be made into a packet.
    pub fn send(&self, kind: Kind, topic: &str, number: u64, body: &[u8], mut handed: Vec<OwnedFd>) -> bool {
        let apart = body.len() > LONG;
        if apart {
            match in_memory(body) {
                Ok(file) => handed.push(file),
                Err(error) => {
                    log::error!("kweb: no memory for \"{topic}\" ({} bytes): {error}", body.len());
                    return false;
                }
            }
        }
        if handed.len() > MOST_HANDED {
            log::error!("kweb: \"{topic}\" has too many file descriptors: {}", handed.len());
            return false;
        }
        let Ok(head) = postcard::to_stdvec(&Head { kind, topic, number, apart }) else { return false };
        let mut bytes = Vec::with_capacity(4 + head.len() + if apart { 0 } else { body.len() });
        bytes.extend((head.len() as u32).to_le_bytes());
        bytes.extend(head);
        if !apart {
            bytes.extend(body);
        }
        if self.out.send(ToSend::Packet(bytes, handed)).is_ok() {
            self.packets.fetch_add(1, Ordering::SeqCst);
        }
        true
    }

    pub fn flush(&self) {
        let (done, is_done) = mpsc::channel();
        if self.out.send(ToSend::Flush(done)).is_ok() {
            let _ = is_done.recv();
        }
    }
}

fn in_memory(body: &[u8]) -> std::io::Result<OwnedFd> {
    let file = rustix::fs::memfd_create("kweb", rustix::fs::MemfdFlags::CLOEXEC)?;
    let mut file = std::fs::File::from(file);
    file.write_all(body)?;
    file.rewind()?;
    Ok(file.into())
}

fn send(socket: &OwnedFd, bytes: &[u8], handed: &[OwnedFd]) -> Result<(), rustix::io::Errno> {
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(MOST_HANDED))];
    let handed: Vec<_> = handed.iter().map(|fd| fd.as_fd()).collect();
    let mut short = 0;
    loop {
        let mut with = SendAncillaryBuffer::new(&mut space);
        if !handed.is_empty() {
            with.push(SendAncillaryMessage::ScmRights(&handed));
        }
        match rustix::net::sendmsg(socket, &[IoSlice::new(bytes)], &mut with, SendFlags::NOSIGNAL) {
            Err(Errno::INTR) => {}
            // (Of memory, or with too much under way: that passes.)
            Err(Errno::NOBUFS | Errno::NOMEM | Errno::TOOMANYREFS) if short < 500 => {
                short += 1;
                std::thread::sleep(Duration::from_millis(10));
            }
            sent => return sent.map(|_| ()),
        }
    }
}

/// What a file has that a packet came with, unless it is none or larger than any body. (It is
/// the other side's: a pipe that says nothing, or a file of a size that no memory has, costs it
/// nothing.)
fn whole(file: std::fs::File) -> Option<std::io::Result<Vec<u8>>> {
    let about = file.metadata().ok()?;
    if !about.is_file() || about.len() > LONGEST {
        return None;
    }
    let mut body = Vec::with_capacity(about.len() as usize);
    // (It may grow meanwhile.)
    Some(file.take(about.len()).read_to_end(&mut body).map(|_| body))
}

/// The next packet; `None` when the other side is gone.
fn receive(socket: &OwnedFd) -> std::io::Result<Option<Packet>> {
    let mut bytes = vec![0; LONG + 4096];
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(MOST_HANDED))];
    let mut handed = Vec::new();
    let length = loop {
        let mut with = RecvAncillaryBuffer::new(&mut space);
        match rustix::net::recvmsg(socket, &mut [IoSliceMut::new(&mut bytes)], &mut with, RecvFlags::CMSG_CLOEXEC) {
            Err(rustix::io::Errno::INTR) => continue,
            Err(error) => return Err(error.into()),
            Ok(got) => {
                for message in with.drain() {
                    if let RecvAncillaryMessage::ScmRights(fds) = message {
                        handed.extend(fds.map(Some));
                    }
                }
                break got.bytes;
            }
        }
    };
    if length == 0 {
        return Ok(None);
    }
    bytes.truncate(length);
    let bad = || std::io::Error::new(std::io::ErrorKind::InvalidData, "not a packet");
    let head_length = u32::from_le_bytes(bytes.get(..4).ok_or_else(bad)?.try_into().map_err(|_| bad())?) as usize;
    let head: Head = postcard::from_bytes(bytes.get(4..).and_then(|rest| rest.get(..head_length)).ok_or_else(bad)?).map_err(|_| bad())?;
    let (kind, topic, number, apart) = (head.kind, head.topic.to_owned(), head.number, head.apart);
    let body = if apart { whole(std::fs::File::from(handed.pop().flatten().ok_or_else(bad)?)).ok_or_else(bad)?? } else { bytes.split_off(4 + head_length) };
    Ok(Some(Packet { kind, topic, number, body, handed: RefCell::new(handed) }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_handed_over_is_a_file_of_a_size() {
        assert_eq!(whole(in_memory(b"a body").unwrap().into()).unwrap().unwrap(), b"a body");
        let endless: std::fs::File = in_memory(b"").unwrap().into();
        endless.set_len(LONGEST + 1).unwrap();
        assert!(whole(endless).is_none());
        // (Nobody ever writes into it: whoever read it would wait for good.)
        let (read, _write) = std::io::pipe().unwrap();
        assert!(whole(OwnedFd::from(read).into()).is_none());
    }
}
