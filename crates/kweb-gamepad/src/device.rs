//! One input device of the kernel: found in sysfs, read as events (Documentation/input/).

use crate::layout::{Bits, Description, Layout, Range, Raw};
use std::ffi::CString;
use std::fs::{read_dir, read_to_string, File, OpenOptions};
use std::io::{Error, ErrorKind, Read};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;

const EV_SYN: u16 = 0;
const EV_KEY: u16 = 1;
const EV_ABS: u16 = 3;
const SYN_DROPPED: u16 = 3;
const KEY_MAX: u16 = 0x2ff;
const ABS_MAX: u16 = 0x3f;

/// `struct input_event`: the time, which is not looked at, what kind of thing it is about,
/// which one, and its value.
const EVENT: usize = size_of::<libc::input_event>();
const EVENT_TAIL: usize = 8;

/// A controller that was found.
pub(crate) struct Found {
    /// "event5"
    pub node: String,
    description: Description,
}

/// The controllers there are, by the kernel's numbers.
pub(crate) fn controllers(root: &Path) -> Vec<Found> {
    let Ok(list) = read_dir(root.join("dev/input")) else {
        return vec![];
    };
    let mut nodes: Vec<(u32, String)> = list
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter_map(|name| Some((name.strip_prefix("event")?.parse().ok()?, name)))
        .collect();
    nodes.sort();
    nodes.into_iter().map(|(_, node)| Found { description: describe(root, &node), node }).filter(|found| found.description.is_controller()).collect()
}

fn describe(root: &Path, node: &str) -> Description {
    let folder = root.join("sys/class/input").join(node).join("device");
    let text = |name: &str| read_to_string(folder.join(name)).unwrap_or_default();
    let number = |name: &str| u16::from_str_radix(text(name).trim(), 16).unwrap_or(0);
    Description {
        name: text("name").trim().to_owned(),
        vendor: number("id/vendor"),
        product: number("id/product"),
        keys: Bits::from_sysfs(&text("capabilities/key")),
        axes: Bits::from_sysfs(&text("capabilities/abs")),
        properties: Bits::from_sysfs(&text("properties")),
    }
}

pub(crate) struct Device {
    pub node: String,
    pub id: String,
    /// Its file's number, which no other one gets as long as the system runs.
    pub serial: u64,
    file: File,
    raw: Raw,
    layout: Layout,
    /// The start of an event of which the rest has not come. (The kernel gives whole ones.)
    rest: Vec<u8>,
    /// The kernel had more to say than it could keep: all of it is asked for anew.
    missed: bool,
}

impl Device {
    pub(crate) fn open(root: &Path, found: &Found) -> Option<Self> {
        let path = root.join("dev/input").join(&found.node);
        let file = OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK | libc::O_CLOEXEC).open(path).ok()?;
        let mut device = Self {
            node: found.node.clone(),
            id: found.description.id(),
            serial: file.metadata().ok()?.ino(),
            file,
            raw: Raw::default(),
            layout: Layout::of(&found.description),
            rest: vec![],
            missed: false,
        };
        device.ask(&found.description);
        if device.raw.ranges.is_empty() {
            device.told(&root.join("sys/class/input").join(&found.node).join("device/absinfo"));
        }
        Some(device)
    }

    pub(crate) fn fd(&self) -> RawFd {
        self.file.as_raw_fd()
    }

    pub(crate) fn standard(&self) -> bool {
        self.layout.standard
    }

    pub(crate) fn buttons(&self) -> Vec<f64> {
        self.layout.buttons(&self.raw)
    }

    pub(crate) fn axes(&self) -> Vec<f64> {
        self.layout.axes(&self.raw)
    }

    /// Asks the kernel how all of it is.
    fn ask(&mut self, description: &Description) {
        for axis in (0..=ABS_MAX).filter(|axis| description.axes.has(*axis)) {
            self.ask_axis(axis);
        }
        self.ask_keys();
    }

    fn ask_axis(&mut self, axis: u16) {
        // (`struct input_absinfo`: value, minimum, maximum, fuzz, flat, resolution.)
        let mut info = [0i32; 6];
        // SAFETY: EVIOCGABS writes no more than the size that is part of its number.
        let done = unsafe { libc::ioctl(self.fd(), read_request(0x40 + u32::from(axis), size_of_val(&info)), info.as_mut_ptr()) };
        if done >= 0 {
            self.raw.axes.insert(axis, info[0]);
            self.raw.ranges.insert(axis, Range { min: info[1], max: info[2] });
        }
    }

    fn ask_keys(&mut self) {
        let mut keys = [0u8; KEY_MAX as usize / 8 + 1];
        // SAFETY: EVIOCGKEY, as above.
        let done = unsafe { libc::ioctl(self.fd(), read_request(0x18, keys.len()), keys.as_mut_ptr()) };
        if done >= 0 {
            self.raw.keys = (0..=KEY_MAX).filter(|key| keys[usize::from(key / 8)] >> (key % 8) & 1 == 1).collect();
        }
    }

    /// The axes of a made-up device, which is a pipe that can be asked nothing.
    fn told(&mut self, file: &Path) {
        for line in read_to_string(file).unwrap_or_default().lines() {
            let numbers: Vec<i32> = line.split_whitespace().filter_map(|word| word.parse().ok()).collect();
            if let [axis, value, min, max] = numbers[..] {
                self.raw.axes.insert(axis as u16, value);
                self.raw.ranges.insert(axis as u16, Range { min, max });
            }
        }
    }

    /// Reads what there is. Whether something whole was said; an error if it is gone.
    pub(crate) fn read(&mut self) -> Result<bool, Error> {
        let mut said = false;
        let mut buffer = [0u8; EVENT * 64];
        loop {
            let length = match self.file.read(&mut buffer) {
                Ok(0) => return Err(ErrorKind::UnexpectedEof.into()),
                Ok(length) => length,
                Err(error) if error.kind() == ErrorKind::WouldBlock => return Ok(said),
                Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                Err(error) => return Err(error),
            };
            self.rest.extend_from_slice(&buffer[..length]);
            let whole = self.rest.len() / EVENT * EVENT;
            let events: Vec<u8> = self.rest.drain(..whole).collect();
            for event in events.chunks_exact(EVENT) {
                let tail = &event[EVENT - EVENT_TAIL..];
                let kind = u16::from_ne_bytes([tail[0], tail[1]]);
                let code = u16::from_ne_bytes([tail[2], tail[3]]);
                let value = i32::from_ne_bytes([tail[4], tail[5], tail[6], tail[7]]);
                said |= self.event(kind, code, value);
            }
        }
    }

    /// Takes one event. Whether it ends a group that belongs together.
    fn event(&mut self, kind: u16, code: u16, value: i32) -> bool {
        match kind {
            EV_SYN if code == SYN_DROPPED => {
                self.missed = true;
                false
            }
            EV_SYN => {
                if std::mem::take(&mut self.missed) {
                    self.ask_keys();
                    for axis in self.raw.ranges.keys().copied().collect::<Vec<_>>() {
                        self.ask_axis(axis);
                    }
                }
                true
            }
            _ if self.missed => false,
            EV_KEY => {
                if value == 0 {
                    self.raw.keys.remove(&code);
                } else {
                    self.raw.keys.insert(code);
                }
                false
            }
            EV_ABS => {
                self.raw.axes.insert(code, value);
                false
            }
            _ => false,
        }
    }
}

/// `_IOC(_IOC_READ, 'E', number, size)`
fn read_request(number: u32, size: usize) -> libc::Ioctl {
    (2 << 30 | (size as u32) << 16 | u32::from(b'E') << 8 | number) as libc::Ioctl
}

/// Tells of devices that come and go, and of ones that become the user's to read, which is
/// a moment after they came.
pub(crate) fn watch_folder(root: &Path) -> Option<OwnedFd> {
    let folder = CString::new(root.join("dev/input").as_os_str().as_bytes()).ok()?;
    // SAFETY: no memory is passed; what comes back is ours if it is one.
    let news = unsafe {
        let news = libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC);
        (news >= 0).then(|| OwnedFd::from_raw_fd(news))?
    };
    // SAFETY: a string that ends in 0 and lives through the call.
    let watched = unsafe { libc::inotify_add_watch(news.as_raw_fd(), folder.as_ptr(), libc::IN_CREATE | libc::IN_ATTRIB | libc::IN_DELETE) };
    (watched >= 0).then_some(news)
}

/// Takes what a file descriptor has to say without listening.
pub(crate) fn drain(fd: RawFd) {
    let mut buffer = [0u8; 4096];
    // SAFETY: the buffer and its length.
    while unsafe { libc::read(fd, buffer.as_mut_ptr().cast(), buffer.len()) } > 0 {}
}
