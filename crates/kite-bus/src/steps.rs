//! A connection as the old bus proxies want it (xdg-dbus-proxy before 0.1.6). zbus itself did this
//! inside a Flatpak until its version 6. A socket like zbus's own, but one that
//!
//! - begins one step after the other. zbus sends all of the beginning at once: how it signs in,
//!   that it can take files, that this was it, and the first call. A bus takes that; such a proxy
//!   takes what follows the signing in for a broken message and hangs up
//!   (<https://github.com/flatpak/xdg-dbus-proxy/issues/21>). So the next line is sent only once
//!   the last one is answered.
//! - numbers the messages in the order they go out. zbus numbers them when they are made, and of
//!   two made at about the same time either can be sent first: such a proxy hangs up on a number
//!   lower than the last (<https://github.com/flatpak/xdg-dbus-proxy/issues/46>). So each gets the
//!   next number here, and in the answers it is changed back into zbus's.

use std::collections::HashMap;
use std::future::poll_fn;
use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex, MutexGuard};

use zbus::address::transport::{Transport, UnixSocket};
use zbus::connection::socket::{ReadHalf, Split, WriteHalf};
use zbus::export::async_trait::async_trait;
use zbus::message::{Flags, Message, Type};
use zbus::{Address, Error};
use zruntime::{Interest, Registration, Shared, SharedRuntime};

const LINE_END: &[u8] = b"\r\n";
/// The last line: what follows is messages, and isn't answered with a line.
const LAST: &[u8] = b"BEGIN\r\n";
/// No answer to a line is anywhere near this long.
const LONGEST_ANSWER: usize = 4096;
/// A message begins with this much of a fixed form: whose first byte says in which order the
/// bytes of its numbers are, the second what kind of message it is; its number is at 8, and at 12
/// the length of the fields that follow.
const FIXED: usize = 16;
/// More than this no message may have (the specification's limit for all of it is twice that).
const LONGEST_FIELDS: usize = 1 << 26;
/// The field that says which message this one answers.
const ANSWERS: u8 = 5;

#[derive(Debug)]
pub struct Socket(Arc<Inner>);

#[derive(Debug)]
struct Inner {
    stream: Arc<UnixStream>,
    ready: Registration<Shared>,
    /// Read while greeting, and still to be given to zbus.
    lines: Mutex<Vec<u8>>,
    /// zbus's numbers of the calls that wait for an answer, by those they were sent with.
    calls: Mutex<HashMap<u32, u32>>,
}

impl Socket {
    /// Connects to `address`, a socket in the file system: in a Flatpak it always is one.
    pub fn to(address: &Address) -> zbus::Result<Self> {
        let Transport::Unix(unix) = address.transport() else { return Err(Error::Unsupported) };
        let UnixSocket::File(path) = unix.path() else { return Err(Error::Unsupported) };
        Ok(Self::over(UnixStream::connect(path)?)?)
    }

    fn over(stream: UnixStream) -> io::Result<Self> {
        stream.set_nonblocking(true)?;
        let stream = Arc::new(stream);
        let ready = SharedRuntime::current()?.register(stream.clone())?;
        Ok(Self(Arc::new(Inner { stream, ready, lines: Mutex::default(), calls: Mutex::default() })))
    }
}

impl zbus::connection::Socket for Socket {
    type ReadHalf = Reader;
    type WriteHalf = Writer;

    fn split(self) -> Split<Reader, Writer> {
        let writer = Writer { inner: self.0.clone(), is_greeting: true, last: 0, unsent: Vec::new(), unsent_fds: Vec::new() };
        Split::new(Reader { inner: self.0, header: Vec::new(), given: 0, body: 0 }, writer)
    }
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

fn broken(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what)
}

impl Inner {
    async fn read(&self, buffer: &mut [u8]) -> io::Result<(usize, Vec<OwnedFd>)> {
        let mut receive = || {
            let received = zocket::Socket::new(&*self.stream).recv(buffer)?;
            // (Files that didn't fit are lost, and with them what the message meant.)
            if received.is_control_truncated() {
                return Err(broken("more files than can be taken"));
            }
            Ok((received.bytes().len(), received.into_fds()))
        };
        poll_fn(|cx| self.ready.poll_io(cx, Interest::Readable, &mut receive)).await
    }

    async fn write(&self, bytes: &[u8], fds: &[BorrowedFd<'_>]) -> io::Result<usize> {
        let message = zocket::Message::new(bytes).with_fds(fds);
        poll_fn(|cx| self.ready.poll_io(cx, Interest::Writable, || zocket::Socket::new(&*self.stream).send(&message))).await
    }

    /// Reads the answer to a line, and keeps it for zbus.
    async fn answer(&self) -> io::Result<()> {
        let mut answer = Vec::new();
        while !answer.ends_with(LINE_END) {
            if answer.len() > LONGEST_ANSWER {
                return Err(broken("no answer to the greeting, but something endless"));
            }
            let mut buffer = [0; 256];
            let (read, _) = self.read(&mut buffer).await?;
            if read == 0 {
                return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "hung up on in the greeting"));
            }
            answer.extend_from_slice(&buffer[..read]);
        }
        locked(&self.lines).append(&mut answer);
        Ok(())
    }
}

/// A number in a message whose bytes are in the order its first byte says.
fn number(message: &[u8], at: usize) -> Option<u32> {
    let bytes = message.get(at..at + 4)?.try_into().ok()?;
    Some(if message[0] == b'B' { u32::from_be_bytes(bytes) } else { u32::from_le_bytes(bytes) })
}

fn set_number(message: &mut [u8], at: usize, to: u32) {
    let bytes = if message[0] == b'B' { to.to_be_bytes() } else { to.to_le_bytes() };
    message[at..at + 4].copy_from_slice(&bytes);
}

/// Where in `header` it says which message this one answers.
fn answers_at(header: &[u8]) -> Option<usize> {
    let mut at = FIXED;
    while at < header.len() {
        // A field: what it is, the type of its value (all there are have one of a single letter),
        // and the value.
        let (field, value) = (*header.get(at)?, at + 4);
        if header.get(at + 1)? != &1 {
            return None;
        }
        let end = match header.get(at + 2)? {
            b'u' if field == ANSWERS => return Some(value),
            b'u' => value + 4,
            b's' | b'o' => (value + 5).checked_add(number(header, value)? as usize)?,
            b'g' => value + 2 + usize::from(*header.get(value)?),
            _ => return None,
        };
        at = end.next_multiple_of(8);
    }
    None
}

#[derive(Debug)]
pub struct Reader {
    inner: Arc<Inner>,
    /// All of the next message before its body, and how much of that zbus has.
    header: Vec<u8>,
    given: usize,
    /// How much of the body is still to come.
    body: usize,
}

impl Reader {
    /// How long the header is, as far as that can be told by now.
    fn header_length(&self) -> io::Result<usize> {
        if self.header.len() < FIXED {
            return Ok(FIXED);
        }
        let fields = number(&self.header, 12).unwrap_or_default() as usize;
        if fields > LONGEST_FIELDS {
            return Err(broken("a message longer than there may be"));
        }
        Ok((FIXED + fields).next_multiple_of(8))
    }

    /// Gives the answer the number zbus knows the call by.
    fn change_back(&mut self) {
        if ![Type::MethodReturn as u8, Type::Error as u8].contains(&self.header[1]) {
            return;
        }
        let Some(at) = answers_at(&self.header) else { return };
        let call = number(&self.header, at).and_then(|sent| locked(&self.inner.calls).remove(&sent));
        if let Some(call) = call {
            set_number(&mut self.header, at, call);
        }
    }
}

#[async_trait]
impl ReadHalf for Reader {
    async fn recvmsg(&mut self, buffer: &mut [u8]) -> io::Result<(usize, Vec<OwnedFd>)> {
        {
            let mut lines = locked(&self.inner.lines);
            if !lines.is_empty() {
                let many = lines.len().min(buffer.len());
                buffer[..many].copy_from_slice(&lines[..many]);
                lines.drain(..many);
                return Ok((many, Vec::new()));
            }
        }
        let is_given = self.given == self.header.len();
        if is_given && self.body > 0 {
            let many = self.body.min(buffer.len());
            let (read, fds) = self.inner.read(&mut buffer[..many]).await?;
            self.body -= read;
            return Ok((read, fds));
        }
        let mut fds = Vec::new();
        if is_given {
            self.header.clear();
            self.given = 0;
            loop {
                let missing = self.header_length()? - self.header.len();
                if missing == 0 {
                    break;
                }
                let mut more = [0; 1024];
                let many = missing.min(more.len());
                let (read, came) = self.inner.read(&mut more[..many]).await?;
                if read == 0 {
                    // (The end; also of what had begun.)
                    return Ok((0, fds));
                }
                self.header.extend_from_slice(&more[..read]);
                fds.extend(came);
            }
            self.body = number(&self.header, 4).unwrap_or_default() as usize;
            self.change_back();
        }
        let left = &self.header[self.given..];
        let many = left.len().min(buffer.len());
        buffer[..many].copy_from_slice(&left[..many]);
        self.given += many;
        Ok((many, fds))
    }

    fn can_pass_unix_fd(&self) -> bool {
        true
    }
}

#[derive(Debug)]
pub struct Writer {
    inner: Arc<Inner>,
    is_greeting: bool,
    /// The number of the last message sent.
    last: u32,
    /// Messages, or the rest of one, that are still to be written: if somebody stops waiting in
    /// the middle, the next one goes on with it.
    unsent: Vec<u8>,
    unsent_fds: Vec<OwnedFd>,
}

impl Writer {
    async fn write_unsent(&mut self) -> io::Result<()> {
        while !self.unsent.is_empty() {
            let fds: Vec<BorrowedFd> = self.unsent_fds.iter().map(AsFd::as_fd).collect();
            let written = self.inner.write(&self.unsent, &fds).await?;
            self.unsent_fds.clear();
            self.unsent.drain(..written);
        }
        Ok(())
    }
}

#[async_trait]
impl WriteHalf for Writer {
    async fn send_message(&mut self, message: &Message) -> zbus::Result<()> {
        // (First, so that files go with the message they belong to.)
        self.write_unsent().await?;
        let mut bytes = message.data().to_vec();
        // (Never 0, which no message may have.)
        self.last = self.last.checked_add(1).unwrap_or(1);
        let wants_answer = message.message_type() == Type::MethodCall && !message.primary_header().flags().contains(Flags::NO_REPLY_EXPECTED);
        if wants_answer {
            locked(&self.inner.calls).insert(self.last, message.primary_header().serial_num().get());
        }
        set_number(&mut bytes, 8, self.last);
        self.unsent_fds = message.data().fds().iter().map(|fd| fd.as_fd().try_clone_to_owned()).collect::<io::Result<_>>()?;
        self.unsent = bytes;
        Ok(self.write_unsent().await?)
    }

    /// The greeting, which isn't messages; but the first call comes with it.
    async fn sendmsg(&mut self, buffer: &[u8], fds: &[BorrowedFd<'_>]) -> io::Result<usize> {
        if !self.is_greeting {
            return self.inner.write(buffer, fds).await;
        }
        // (zbus calls again with what is left.)
        let line = buffer.windows(LINE_END.len()).position(|two| two == LINE_END).map_or(buffer.len(), |at| at + LINE_END.len());
        if &buffer[..line] == LAST {
            self.is_greeting = false;
            // (It keeps its number, and what follows goes on from there.)
            self.last = buffer.get(line..).filter(|call| call.len() >= FIXED).and_then(|call| number(call, 8)).unwrap_or_default();
            return self.inner.write(buffer, fds).await;
        }
        let written = self.inner.write(&buffer[..line], fds).await?;
        if written == line {
            self.inner.answer().await?;
        }
        Ok(written)
    }

    async fn flush(&mut self) -> io::Result<()> {
        self.write_unsent().await
    }

    async fn close(&mut self) -> io::Result<()> {
        self.inner.stream.shutdown(std::net::Shutdown::Both)
    }

    fn can_pass_unix_fd(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::os::fd::AsFd;
    use std::time::Duration;
    use zbus::connection::Builder;
    use zbus::Message;

    /// Reads as an old bus proxy does: what comes together is one line.
    fn line(stream: &mut UnixStream) -> String {
        let mut buffer = [0; 512];
        let read = stream.read(&mut buffer).unwrap();
        // (Nothing follows before the answer.)
        stream.set_read_timeout(Some(Duration::from_millis(50))).unwrap();
        assert!(stream.read(&mut [0; 1]).is_err(), "something follows the line");
        stream.set_read_timeout(None).unwrap();
        String::from_utf8(buffer[..read].to_vec()).unwrap()
    }

    fn message(stream: &mut UnixStream, mut bytes: Vec<u8>) -> Message {
        loop {
            if let Ok(message) = Message::from_parts(bytes.clone(), &mut Vec::new()) {
                return message;
            }
            let mut buffer = [0; 512];
            let read = stream.read(&mut buffer).unwrap();
            assert!(read > 0, "the end, in the middle of a message");
            bytes.extend_from_slice(&buffer[..read]);
        }
    }

    #[test]
    fn a_line_is_sent_when_the_last_is_answered() {
        let (ours, mut theirs) = UnixStream::pair().unwrap();
        let proxy = std::thread::spawn(move || {
            assert!(line(&mut theirs).starts_with("\0AUTH EXTERNAL "));
            // (An answer can come in pieces.)
            theirs.write_all(b"OK 1234567890abcdef").unwrap();
            std::thread::sleep(Duration::from_millis(20));
            theirs.write_all(b"1234567890abcdef\r\n").unwrap();
            assert_eq!(line(&mut theirs), "NEGOTIATE_UNIX_FD\r\n");
            theirs.write_all(b"AGREE_UNIX_FD\r\n").unwrap();
            let mut last = [0; LAST.len()];
            theirs.read_exact(&mut last).unwrap();
            assert_eq!(last, LAST);
            let hello = message(&mut theirs, Vec::new());
            assert_eq!(hello.header().member().unwrap().as_str(), "Hello");
            let answer = Message::method_return(&hello.header()).sender("org.freedesktop.DBus").build(&":1.7").unwrap();
            theirs.write_all(answer.data()).unwrap();
            // A call with a file, answered with its number and one of the proxy's own.
            let mut buffer = [0; 1024];
            let received = zocket::Socket::new(&theirs).recv(&mut buffer).unwrap();
            let bytes = received.bytes().to_vec();
            let mut fds = received.into_fds();
            assert_eq!(fds.len(), 1);
            let call = Message::from_parts(bytes, &mut fds).unwrap();
            let file = std::fs::File::open("/dev/null").unwrap();
            let answer = Message::method_return(&call.header()).sender(":1.8").build(&zbus::Fd::from(file.as_fd())).unwrap();
            zocket::Socket::new(&theirs).send(&zocket::Message::new(answer.data()).with_fds(&[file.as_fd()])).unwrap();
        });
        zbus::block_on(async {
            let connection = Builder::socket(Socket::over(ours).unwrap()).build().await.unwrap();
            assert_eq!(connection.unique_name().unwrap().as_str(), ":1.7");
            let file = std::fs::File::open("/dev/null").unwrap();
            let answer = connection.call_method(Some(":1.8"), "/a", Some("a.b"), "Take", &zbus::Fd::from(file.as_fd())).await.unwrap();
            let _: zbus::OwnedFd = answer.body().deserialize().unwrap();
        });
        proxy.join().unwrap();
    }

    #[test]
    fn who_hangs_up_is_not_waited_for() {
        let (ours, mut theirs) = UnixStream::pair().unwrap();
        let proxy = std::thread::spawn(move || line(&mut theirs));
        let made = zbus::block_on(async { Builder::socket(Socket::over(ours).unwrap()).build().await });
        assert!(made.is_err());
        proxy.join().unwrap();
    }

    /// Two calls made at once: the numbers go up, and each gets its own answer, whichever comes
    /// first and however it is cut up.
    #[test]
    fn numbers_go_up_and_answers_find_their_calls() {
        let (ours, mut theirs) = UnixStream::pair().unwrap();
        zbus::block_on(async {
            let (mut read, mut write) = zbus::connection::Socket::split(Socket::over(ours).unwrap()).take();
            write.is_greeting = false;
            write.last = 6;
            let call = |member: &'static str| Message::method_call("/a", member).destination(":1.8").build(&"x").unwrap();
            // (Made first, sent last.)
            let (first, second) = (call("First"), call("Second"));
            write.send_message(&second).await.unwrap();
            write.send_message(&first).await.unwrap();
            let quiet = Message::method_call("/a", "Quiet").with_flags(Flags::NO_REPLY_EXPECTED).build(&()).unwrap();
            write.send_message(&quiet).await.unwrap();
            let mut bytes = vec![0; 1024];
            let many = theirs.read(&mut bytes).unwrap();
            let mut left = &bytes[..many];
            let mut came = Vec::new();
            while !left.is_empty() {
                let whole = (FIXED + number(left, 12).unwrap() as usize).next_multiple_of(8) + number(left, 4).unwrap() as usize;
                came.push(Message::from_parts(left[..whole].to_vec(), &mut Vec::new()).unwrap());
                left = &left[whole..];
            }
            let numbers: Vec<u32> = came.iter().map(|m| m.primary_header().serial_num().get()).collect();
            assert_eq!(numbers, [7, 8, 9]);
            assert_eq!(locked(&read.inner.calls).len(), 2);

            for (call, zbus_has) in [(&came[1], &first), (&came[0], &second)] {
                let name = call.header().member().unwrap().to_string();
                let answer = Message::method_return(&call.header()).destination(":1.7").sender(":1.8").build(&name).unwrap();
                for piece in answer.data().chunks(7) {
                    theirs.write_all(piece).unwrap();
                }
                let got = read.receive_message(1, &mut Vec::new(), &mut Vec::new()).await.unwrap();
                assert_eq!(got.header().reply_serial(), Some(zbus_has.primary_header().serial_num()));
                assert_eq!(got.body().deserialize::<String>().unwrap(), name);
                assert_eq!(got.header().sender().unwrap().as_str(), ":1.8");
            }
            assert!(locked(&read.inner.calls).is_empty());
        });
    }

    #[test]
    fn the_answered_call_is_found_among_the_fields() {
        for endian in [zbus::wire::Endian::Little, zbus::wire::Endian::Big] {
            let call = Message::method_call("/a", "B").endian(endian).build(&()).unwrap();
            for sender in [":1.2", ":1.23", "org.freedesktop.DBus"] {
                let answer = Message::method_return(&call.header()).sender(sender).destination(":1.77").endian(endian).build(&(1u8, "a")).unwrap();
                let at = answers_at(&answer.data()[..FIXED + number(answer.data(), 12).unwrap() as usize]).unwrap();
                assert_eq!(number(answer.data(), at), Some(call.primary_header().serial_num().get()));
            }
        }
        // Not where nothing is answered, nor in what isn't a header.
        let signal = Message::signal("/a", "a.b", "C").build(&()).unwrap();
        assert_eq!(answers_at(&signal.data()[..FIXED + number(signal.data(), 12).unwrap() as usize]), None);
        for nonsense in [vec![0; 24], vec![255; 64], b"l\x02\0\x01\0\0\0\0\x01\0\0\0\x08\0\0\0\x06\x01s\0\xff\xff\xff\xff".to_vec()] {
            assert_eq!(answers_at(&nonsense), None);
        }
    }
}
