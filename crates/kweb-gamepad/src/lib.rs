//! Game controllers for pages (`navigator.getGamepads()`), from the kernel's input devices.
//!
//! One thread reads them, and only while a page wants them (`watch`): with the last watch
//! dropped, every device is closed. Whether a device is a controller is read in sysfs, so
//! that no other one, a keyboard, is ever opened. (Those are not the user's to open
//! anyway: the system lets the one at the screen have controllers and nothing else.)
//!
//! `KWEB_TEST_GAMEPADS` names a folder that stands in for `/`, for tests: the real devices
//! are not looked at then. It has `sys/class/input/event*/device/` as in sysfs, with a file
//! `absinfo` beside it ("axis value min max" by line), and pipes in `dev/input/`.

mod device;
mod layout;
mod shared;

use device::{Device, Found};
pub use shared::known;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

/// A controller as it is now.
#[derive(Clone, Debug, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct Pad {
    /// Another one for each time that one is plugged in; the same for one that stayed while
    /// nobody watched.
    pub serial: u64,
    /// "045e-028e-Microsoft X-Box 360 pad", as Firefox has it.
    pub id: String,
    /// Whether the buttons and axes are those of the "standard" layout.
    pub standard: bool,
    /// From 0 to 1.
    pub buttons: Vec<f64>,
    /// From -1 to 1.
    pub axes: Vec<f64>,
    /// When it last said something.
    #[serde(with = "shared::moment")]
    pub changed: Instant,
    /// When someone last pressed a button or pushed a stick well out of its middle.
    #[serde(with = "shared::maybe_moment")]
    pub used: Option<Instant>,
}

/// From where on a button counts as pressed (a trigger, pulled a little, does not): as in
/// Chromium.
pub const PRESSED: f64 = 30.0 / 255.0;
/// From where on a stick was moved by someone.
const PUSHED: f64 = 0.5;
/// How long the thread waits after it has told of changes: a stick says something a
/// thousand times a second, a page looks at it once a frame.
const PAUSE: Duration = Duration::from_millis(4);

type Changed = Arc<dyn Fn() + Send + Sync>;

#[derive(Default)]
struct Hub {
    watches: Vec<(u64, Changed)>,
    next: u64,
    pads: Vec<Option<Pad>>,
    /// To wake the thread there is, if there is one.
    thread: Option<Arc<OwnedFd>>,
}

fn hub() -> MutexGuard<'static, Hub> {
    static HUB: OnceLock<Mutex<Hub>> = OnceLock::new();
    HUB.get_or_init(Default::default).lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// As long as it is kept, the controllers are watched.
#[must_use]
pub struct Watch(u64);

/// Watches the controllers. `changed` is called on a thread of its own whenever one came,
/// went or said something, and is to do no more than to say so to whom it concerns.
pub fn watch(changed: impl Fn() + Send + Sync + 'static) -> Watch {
    let mut hub = hub();
    hub.next += 1;
    let id = hub.next;
    hub.watches.push((id, Arc::new(changed)));
    if kweb_bridge::role() == kweb_bridge::Role::Page {
        shared::watch(hub.watches.len() == 1);
    } else if hub.thread.is_none() {
        // SAFETY: no memory is passed; what comes back is ours if it is one.
        let wake = unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) };
        if wake >= 0 {
            // SAFETY: a file descriptor that was just made, owned by nobody else.
            let wake = Arc::new(unsafe { OwnedFd::from_raw_fd(wake) });
            let theirs = wake.clone();
            if std::thread::Builder::new().name("kweb-gamepads".into()).spawn(move || run(&theirs)).is_ok() {
                hub.thread = Some(wake);
            }
        }
    }
    Watch(id)
}

impl Drop for Watch {
    fn drop(&mut self) {
        let mut hub = hub();
        hub.watches.retain(|(id, _)| *id != self.0);
        if hub.watches.is_empty() {
            hub.pads.clear();
            if kweb_bridge::role() == kweb_bridge::Role::Page {
                shared::stop();
            }
            // (The thread sees that it is no longer the one that is known, and ends.)
            if let Some(wake) = hub.thread.take() {
                let one = 1u64.to_ne_bytes();
                // SAFETY: eight bytes that are there, to a file descriptor that is open.
                unsafe { libc::write(wake.as_raw_fd(), one.as_ptr().cast(), one.len()) };
            }
        }
    }
}

/// The controllers there are, by their number: one keeps its number until it is unplugged.
pub fn pads() -> Vec<Option<Pad>> {
    hub().pads.clone()
}

/// Where the devices are looked for.
fn root() -> PathBuf {
    std::env::var_os("KWEB_TEST_GAMEPADS").map_or_else(|| PathBuf::from("/"), PathBuf::from)
}

/// A controller that is open, and which number it has.
struct Open {
    device: Device,
    number: usize,
}

fn run(wake: &Arc<OwnedFd>) {
    let root = root();
    let news = device::watch_folder(&root);
    let mut open: Vec<Open> = vec![];
    let mut look = true;
    loop {
        let mut told = false;
        if look {
            look = false;
            let there = device::controllers(&root);
            open.retain(|one| {
                there.iter().any(|found| found.node == one.device.node) || {
                    told |= leave(wake, one.number);
                    false
                }
            });
            for found in there {
                if !open.iter().any(|one| one.device.node == found.node) {
                    if let Some(one) = come(wake, &root, &found) {
                        told = true;
                        open.push(one);
                    }
                }
            }
        }
        if told && !tell(wake) {
            return;
        }

        let mut fds: Vec<libc::pollfd> = [Some(wake.as_raw_fd()), news.as_ref().map(AsRawFd::as_raw_fd)]
            .into_iter()
            .map(|fd| fd.unwrap_or(-1))
            .chain(open.iter().map(|one| one.device.fd()))
            .map(|fd| libc::pollfd { fd, events: libc::POLLIN, revents: 0 })
            .collect();
        // SAFETY: the list and its length.
        if unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, -1) } < 0 {
            if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return;
        }
        if fds[0].revents != 0 {
            return;
        }
        if fds[1].revents != 0 {
            device::drain(fds[1].fd);
            look = true;
        }
        let mut told = false;
        let mut ready = fds[2..].iter().map(|fd| fd.revents != 0);
        open.retain_mut(|one| {
            if !ready.next().unwrap_or(false) {
                return true;
            }
            match one.device.read() {
                Ok(false) => true,
                Ok(true) => {
                    told |= update(wake, one);
                    true
                }
                // (Unplugged.)
                Err(_) => {
                    told |= leave(wake, one.number);
                    false
                }
            }
        });
        if told {
            if !tell(wake) {
                return;
            }
            std::thread::sleep(PAUSE);
        }
    }
}

/// The hub, if this is its thread still.
fn mine(wake: &Arc<OwnedFd>) -> Option<MutexGuard<'static, Hub>> {
    let hub = hub();
    hub.thread.as_ref().is_some_and(|known| Arc::ptr_eq(known, wake)).then_some(hub)
}

fn come(wake: &Arc<OwnedFd>, root: &std::path::Path, found: &Found) -> Option<Open> {
    let device = Device::open(root, found)?;
    let mut hub = mine(wake)?;
    let pad = Pad {
        serial: device.serial,
        id: device.id.clone(),
        standard: device.standard(),
        buttons: device.buttons(),
        axes: device.axes(),
        changed: Instant::now(),
        used: None,
    };
    let number = hub.pads.iter().position(Option::is_none).unwrap_or(hub.pads.len());
    if number == hub.pads.len() {
        hub.pads.push(None);
    }
    hub.pads[number] = Some(pad);
    Some(Open { device, number })
}

fn leave(wake: &Arc<OwnedFd>, number: usize) -> bool {
    let Some(mut hub) = mine(wake) else { return false };
    if let Some(place) = hub.pads.get_mut(number) {
        *place = None;
    }
    while hub.pads.last().is_some_and(Option::is_none) {
        hub.pads.pop();
    }
    true
}

/// Whether something is another way than before.
fn update(wake: &Arc<OwnedFd>, one: &Open) -> bool {
    let (buttons, axes) = (one.device.buttons(), one.device.axes());
    let Some(mut hub) = mine(wake) else { return false };
    let Some(Some(pad)) = hub.pads.get_mut(one.number) else { return false };
    if pad.buttons == buttons && pad.axes == axes {
        return false;
    }
    pad.changed = Instant::now();
    let passed = |old: &[f64], new: &[f64], far: f64| old.iter().zip(new).any(|(old, new)| old.abs() < far && new.abs() >= far);
    if passed(&pad.buttons, &buttons, PRESSED) || passed(&pad.axes, &axes, PUSHED) {
        pad.used = Some(pad.changed);
    }
    pad.buttons = buttons;
    pad.axes = axes;
    true
}

/// Tells all that watch (without the lock: one may drop its watch over it).
fn tell(wake: &Arc<OwnedFd>) -> bool {
    let Some(watches) = mine(wake).map(|hub| hub.watches.iter().map(|(_, changed)| changed.clone()).collect::<Vec<_>>()) else {
        return false;
    };
    for changed in watches {
        changed();
    }
    true
}

#[cfg(test)]
mod tests;
