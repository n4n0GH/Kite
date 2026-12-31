//! A wire of its own between Kite and another helper process than those pages run in: each
//! side says one kind of thing and hears one, and neither can say anything else. (The
//! graphics process of a page process, servo-webgpu, is such a helper: what draws with the
//! graphics card for a page is no page process to Kite, and may not say what those may.)

use std::marker::PhantomData;
use std::os::fd::{AsRawFd, BorrowedFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::process::Command;
use std::sync::Arc;

use serde::de::DeserializeOwned;
use serde::Serialize;

use crate::wire::{self, Kind, Link};

/// This process's end. Dropping the last of its clones closes it.
pub struct Talk<Say> {
    link: Arc<Link>,
    say: PhantomData<fn(Say)>,
}

impl<Say> Clone for Talk<Say> {
    fn clone(&self) -> Self {
        Talk { link: self.link.clone(), say: PhantomData }
    }
}

impl<Say: Serialize> Talk<Say> {
    /// Over one of the two sockets of [`sockets`]. `heard` is called for all the other side
    /// says, on a thread of its own, and `gone` once it has closed its end or is no more.
    pub fn over<Hear: DeserializeOwned>(
        socket: OwnedFd,
        name: &str,
        mut heard: impl FnMut(Hear) + Send + 'static,
        gone: impl FnOnce() + Send + 'static,
    ) -> std::io::Result<Self> {
        let topic = name.to_owned();
        let heard = move |_: &Arc<Link>, packet: wire::Packet| {
            if let Some(said) = wire::unpack(&topic, &packet) {
                heard(said);
            }
        };
        Ok(Talk { link: Link::start(socket, name, None, heard, gone)?, say: PhantomData })
    }

    /// Never waits for the other side.
    pub fn say(&self, what: &Say) {
        if let Some((bytes, handed)) = wire::pack("a helper", what) {
            self.link.send(Kind::Word, "", 0, &bytes, handed);
        }
    }

    /// Waits until all that was said has left this process.
    pub fn flush(&self) {
        self.link.flush();
    }
}

/// Kite's end and that of the process to be started.
pub fn sockets() -> std::io::Result<(OwnedFd, OwnedFd)> {
    wire::pair()
}

/// Has the program `command` starts begin with `fd` open, and with its number there as an
/// argument, for [`crate::door_given`]. (The caller lets go of `fd` once it is started.)
pub fn hand_to(command: &mut Command, fd: &OwnedFd) {
    let fd = fd.as_raw_fd();
    command.arg(fd.to_string());
    // SAFETY: between fork and exec only a system call, on a file descriptor that is open.
    unsafe {
        command.pre_exec(move || Ok(rustix::io::fcntl_setfd(BorrowedFd::borrow_raw(fd), rustix::io::FdFlags::empty())?));
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::Duration;

    use super::*;
    use crate::Handed;

    #[test]
    fn both_sides_hear_and_know_the_end() {
        let (ours, theirs) = sockets().unwrap();
        let (told, hears) = mpsc::channel();
        let (over, is_over) = mpsc::channel();
        let kite = Talk::<u32>::over(ours, "helper", move |said: (String, Option<Handed>)| told.send(said).unwrap(), move || over.send(()).unwrap()).unwrap();
        let (told_too, hears_too) = mpsc::channel();
        let helper = Talk::<(String, Option<Handed>)>::over(theirs, "kite", move |said: u32| told_too.send(said).unwrap(), || {}).unwrap();
        kite.say(&7);
        assert_eq!(hears_too.recv_timeout(Duration::from_secs(5)).unwrap(), 7);
        let (one, _other) = sockets().unwrap();
        helper.say(&("a socket".to_owned(), Some(Handed(one))));
        let (text, socket) = hears.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(text, "a socket");
        assert!(socket.is_some());
        drop(helper);
        is_over.recv_timeout(Duration::from_secs(5)).unwrap();
    }

    #[test]
    fn nonsense_is_not_heard() {
        let (ours, theirs) = sockets().unwrap();
        let (told, hears) = mpsc::channel::<Vec<String>>();
        let _kite = Talk::<u32>::over(ours, "helper", move |said| told.send(said).unwrap(), || {}).unwrap();
        // (Says numbers where words are expected.)
        let helper = Talk::<u64>::over(theirs, "kite", |_: u32| {}, || {}).unwrap();
        helper.say(&u64::MAX);
        assert!(hears.recv_timeout(Duration::from_millis(300)).is_err());
    }
}
