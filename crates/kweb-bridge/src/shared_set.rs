//! A set of strings that only grows, which Kite writes and every page process can look
//! things up in without asking: a table of their fingerprints in memory they share. (For the
//! links the user has visited: a page has hundreds, each looked up as it is made, and the
//! history can be a hundred thousand addresses, too much for a copy in each process.) A page
//! process cannot read the strings out of it, only try some; and it cannot write to it.

use std::hash::Hasher;
use std::os::fd::OwnedFd;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use siphasher::sip::SipHasher24;

use crate::{Handed, Setting};

/// The table: slots of 8 bytes, 0 for an empty one.
struct Map {
    start: *mut std::ffi::c_void,
    slots: usize,
}

// SAFETY: the memory is there as long as the `Map` is, and only used as atomics.
unsafe impl Send for Map {}
// SAFETY: as above.
unsafe impl Sync for Map {}

impl Map {
    fn new(file: &OwnedFd, slots: usize, writable: bool) -> std::io::Result<Map> {
        use rustix::mm::{mmap, MapFlags, ProtFlags};
        let access = if writable { ProtFlags::READ | ProtFlags::WRITE } else { ProtFlags::READ };
        let size = rustix::fs::fstat(file)?.st_size;
        if !slots.is_power_of_two() || size < 0 || (size as u64) < slots as u64 * 8 {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        // SAFETY: a new mapping, of a file that is as long and, being sealed, stays so.
        let start = unsafe { mmap(std::ptr::null_mut(), slots * 8, access, MapFlags::SHARED, file, 0) }?;
        Ok(Map { start, slots })
    }

    fn slots(&self) -> &[AtomicU64] {
        // SAFETY: mapped for as many, aligned to a page; others only write to it as atomics.
        unsafe { std::slice::from_raw_parts(self.start.cast::<AtomicU64>(), self.slots) }
    }

    fn contains(&self, fingerprint: u64) -> bool {
        let slots = self.slots();
        for step in 0..slots.len() {
            match slots[(fingerprint as usize).wrapping_add(step) & (slots.len() - 1)].load(Ordering::Relaxed) {
                0 => return false,
                there if there == fingerprint => return true,
                _ => {}
            }
        }
        false
    }

    /// Whether it was new. (One writer, and there is room.)
    fn insert(&self, fingerprint: u64) -> bool {
        let slots = self.slots();
        for step in 0..slots.len() {
            let slot = &slots[(fingerprint as usize).wrapping_add(step) & (slots.len() - 1)];
            match slot.load(Ordering::Relaxed) {
                0 => {
                    slot.store(fingerprint, Ordering::Relaxed);
                    return true;
                }
                there if there == fingerprint => return false,
                _ => {}
            }
        }
        false
    }
}

impl Drop for Map {
    fn drop(&mut self) {
        // SAFETY: what `new` mapped, which nobody has a reference to any more.
        let _ = unsafe { rustix::mm::munmap(self.start, self.slots * 8) };
    }
}

/// The set as it is handed to a page process, for a [`Setting`].
#[derive(Serialize)]
pub struct SharedSet {
    file: Handed,
    slots: u64,
    key: (u64, u64),
    #[serde(skip)]
    map: Map,
}

#[derive(Deserialize)]
struct Came {
    file: Handed,
    slots: u64,
    key: (u64, u64),
}

impl<'de> Deserialize<'de> for SharedSet {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let Came { file, slots, key } = Came::deserialize(deserializer)?;
        let map = Map::new(&file.0, slots as usize, false).map_err(serde::de::Error::custom)?;
        Ok(SharedSet { file, slots, key, map })
    }
}

impl SharedSet {
    fn new(slots: usize, key: (u64, u64)) -> std::io::Result<SharedSet> {
        use rustix::fs::{fcntl_add_seals, ftruncate, memfd_create, MemfdFlags, SealFlags};
        let file = memfd_create("kweb-set", MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING)?;
        ftruncate(&file, slots as u64 * 8)?;
        let map = Map::new(&file, slots, true)?;
        // (What is mapped already stays writable, and nobody else can come to write to it.)
        fcntl_add_seals(&file, SealFlags::SHRINK | SealFlags::GROW | SealFlags::FUTURE_WRITE | SealFlags::SEAL)?;
        Ok(SharedSet { file: Handed(file), slots: slots as u64, key, map })
    }

    fn fingerprint(&self, what: &str) -> u64 {
        let mut hasher = SipHasher24::new_with_keys(self.key.0, self.key.1);
        hasher.write(what.as_bytes());
        hasher.finish().max(1)
    }

    pub fn contains(&self, what: &str) -> bool {
        self.map.contains(self.fingerprint(what))
    }
}

/// Kite's side of a [`SharedSet`]: what puts something into it.
pub struct SharedSetOfKite {
    setting: &'static Setting<SharedSet>,
    /// How many are in it.
    count: Mutex<usize>,
}

const SLOTS_AT_FIRST: usize = 4096;

impl SharedSetOfKite {
    pub const fn new(setting: &'static Setting<SharedSet>) -> Self {
        SharedSetOfKite { setting, count: Mutex::new(0) }
    }

    /// Whether it was not in it yet.
    pub fn insert(&self, what: &str) -> bool {
        let mut count = crate::locked(&self.count);
        let slots = self.setting.read(|set| set.map_or(0, |set| set.map.slots));
        // (Never more than half full, so that a search is short.)
        if (*count + 1) * 2 > slots {
            if let Err(error) = self.grow((slots * 2).max(SLOTS_AT_FIRST)) {
                log::error!("kweb: no room for a shared set: {error}");
                return false;
            }
        }
        let new = self.setting.read(|set| set.is_some_and(|set| set.map.insert(set.fingerprint(what))));
        *count += usize::from(new);
        new
    }

    fn grow(&self, slots: usize) -> std::io::Result<()> {
        let key = match self.setting.read(|set| set.map(|set| set.key)) {
            Some(key) => key,
            None => new_key(),
        };
        let larger = SharedSet::new(slots, key)?;
        self.setting.read(|set| {
            for fingerprint in set.into_iter().flat_map(|set| set.map.slots()).map(|slot| slot.load(Ordering::Relaxed)) {
                if fingerprint != 0 {
                    larger.map.insert(fingerprint);
                }
            }
        });
        self.setting.set(larger);
        Ok(())
    }

    /// Empties it.
    pub fn clear(&self) {
        let mut count = crate::locked(&self.count);
        if *count > 0 {
            match SharedSet::new(SLOTS_AT_FIRST, new_key()) {
                Ok(empty) => self.setting.set(empty),
                Err(error) => log::error!("kweb: a shared set could not be emptied: {error}"),
            }
            *count = 0;
        }
    }
}

/// (Std's own random keys, by what they make of nothing: no more is needed to keep a page
/// from choosing addresses that fall together.)
fn new_key() -> (u64, u64) {
    use std::hash::{BuildHasher, RandomState};
    (RandomState::new().build_hasher().finish(), RandomState::new().build_hasher().finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grows_and_is_emptied() {
        static SETTING: Setting<SharedSet> = Setting::new("set");
        static SET: SharedSetOfKite = SharedSetOfKite::new(&SETTING);
        let has = |what: &str| SETTING.read(|set| set.is_some_and(|set| set.contains(what)));
        assert!(!has("0"));
        assert!((0..10_000).all(|n| SET.insert(&n.to_string())));
        assert!((0..10_000).all(|n| has(&n.to_string())));
        assert!((10_000..20_000).all(|n| !has(&n.to_string())));
        assert!(!SET.insert("77"));
        SET.clear();
        assert!(!has("77"));
        assert!(SET.insert("77") && has("77"));
    }

    #[test]
    fn others_only_read_it() {
        let set = SharedSet::new(64, (1, 2)).unwrap();
        assert!(set.map.insert(set.fingerprint("a")));
        let (bytes, handed) = crate::wire::pack("set", &set).unwrap();
        assert_eq!(handed.len(), 1);
        assert!(Map::new(&handed[0], 64, true).is_err(), "it can be mapped to be written to");
        assert!(rustix::io::write(&handed[0], &[1]).is_err(), "it can be written to");
        assert!(Map::new(&handed[0], 128, false).is_err(), "more can be mapped than there is");
        let theirs = Map::new(&handed[0], 64, false).unwrap();
        assert!(theirs.contains(set.fingerprint("a")) && !theirs.contains(set.fingerprint("b")));
        set.map.insert(set.fingerprint("b"));
        assert!(theirs.contains(set.fingerprint("b")));
        assert!(!bytes.is_empty());
    }
}
