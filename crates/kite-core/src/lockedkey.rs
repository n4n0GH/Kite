//! A key that is in memory for as long as Kite runs (the master password's,
//! `passwords.rs`), in a page of memory of its own: never written to swap, left out of
//! core dumps, not there in a process forked from this one, and wiped when let go.
//!
//! What it does not cover: what is made with the key for a moment (the cipher's own copy,
//! a login being filled in), and hibernation, which writes all of memory to disk.

use std::ops::Deref;
use std::ptr::NonNull;
use zeroize::Zeroize;

pub const KEY_LEN: usize = 32;

pub struct LockedKey {
    /// The page's start, where the key is.
    page: NonNull<[u8; KEY_LEN]>,
    /// The page's size.
    size: usize,
    /// Whether the system keeps the page out of swap (it may refuse: `RLIMIT_MEMLOCK`).
    locked: bool,
}

// SAFETY: the page is this value's alone, as a `Box`'s memory is; nothing about it belongs
// to the thread that made it.
unsafe impl Send for LockedKey {}
// SAFETY: as above; a shared `LockedKey` only gives the key to read.
unsafe impl Sync for LockedKey {}

impl LockedKey {
    /// A key that `write` fills in. It is written in its place: no copy of it is left
    /// elsewhere by handing it over.
    ///
    /// Where the system won't lock the page, the key is kept in it all the same and the log
    /// says so: not to unlock the logins would help nobody.
    pub fn new(write: impl FnOnce(&mut [u8; KEY_LEN]) -> anyhow::Result<()>) -> anyhow::Result<Self> {
        // SAFETY: `sysconf` with a constant; it only reads.
        let size = usize::try_from(unsafe { libc::sysconf(libc::_SC_PAGESIZE) }).unwrap_or(4096);
        // SAFETY: a new mapping, at a place the kernel chooses, of no file.
        let page = unsafe { libc::mmap(std::ptr::null_mut(), size, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS, -1, 0) };
        if page == libc::MAP_FAILED {
            anyhow::bail!("no memory for the key: {}", std::io::Error::last_os_error());
        }
        // SAFETY: the page just mapped, whole. Locked before anything is written to it.
        let locked = unsafe { libc::mlock(page, size) } == 0;
        if !locked {
            log::warn!("passwords: the master password's key can't be kept out of swap: {}", std::io::Error::last_os_error());
        }
        for (advice, what) in [(libc::MADV_DONTDUMP, "core dumps"), (libc::MADV_WIPEONFORK, "forked processes")] {
            // SAFETY: the same page; neither advice changes what is in it for this process.
            if unsafe { libc::madvise(page, size, advice) } != 0 {
                log::warn!("passwords: the master password's key can't be kept out of {what}: {}", std::io::Error::last_os_error());
            }
        }
        let page = NonNull::new(page.cast()).ok_or_else(|| anyhow::anyhow!("no memory for the key"))?;
        // (Made before it is written: a `write` that fails leaves nothing behind either.)
        let mut key = LockedKey { page, size, locked };
        // SAFETY: mapped, zeroed by the kernel, aligned (a page's start), longer than the
        // key, and borrowed from `key`, which nobody else has yet.
        write(unsafe { key.page.as_mut() })?;
        Ok(key)
    }

    /// Whether the key is kept out of swap.
    pub fn is_locked(&self) -> bool {
        self.locked
    }
}

impl Deref for LockedKey {
    type Target = [u8; KEY_LEN];
    fn deref(&self) -> &Self::Target {
        // SAFETY: mapped and filled in for as long as `self` is there, and written by nobody
        // meanwhile (only `new` and `drop` do).
        unsafe { self.page.as_ref() }
    }
}

impl Drop for LockedKey {
    fn drop(&mut self) {
        // SAFETY: mapped until the next line, and nobody else has it any more.
        unsafe { self.page.as_mut() }.zeroize();
        // SAFETY: the mapping `new` made, whole; nothing points into it after this. (It
        // unlocks the page too.)
        unsafe { libc::munmap(self.page.as_ptr().cast(), self.size) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the kernel says of the mapping at `at` (`VmFlags` in /proc/self/smaps), or
    /// nothing if there is none.
    fn flags(at: usize) -> Option<Vec<String>> {
        let smaps = std::fs::read_to_string("/proc/self/smaps").unwrap();
        let mut here = false;
        for line in smaps.lines() {
            let range = line.split(' ').next().and_then(|r| r.split_once('-'));
            if let Some((from, to)) = range.and_then(|(a, b)| Some((usize::from_str_radix(a, 16).ok()?, usize::from_str_radix(b, 16).ok()?))) {
                here = (from..to).contains(&at);
            } else if let (true, Some(f)) = (here, line.strip_prefix("VmFlags:")) {
                return Some(f.split_whitespace().map(str::to_owned).collect());
            }
        }
        None
    }

    #[test]
    fn the_key_has_a_page_out_of_swap_and_dumps() {
        let key = LockedKey::new(|k| {
            k.copy_from_slice(&[7; KEY_LEN]);
            Ok(())
        })
        .unwrap();
        assert_eq!(*key, [7; KEY_LEN]);
        let has = flags(key.page.as_ptr() as usize).unwrap();
        // "lo": locked, "dd": not dumped, "wf": wiped on fork. (Where so little memory may be
        // locked that the system refuses, the key still works and says that it isn't locked:
        // `prlimit --memlock=0 <the test program> lockedkey`.)
        assert_eq!(has.iter().any(|f| f == "lo"), key.is_locked(), "{has:?}");
        assert!(has.iter().any(|f| f == "dd") && has.iter().any(|f| f == "wf"), "{has:?}");
    }

    #[test]
    fn a_key_that_could_not_be_made_is_an_error() {
        assert!(LockedKey::new(|_| anyhow::bail!("no")).is_err());
    }
}
