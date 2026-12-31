//! The folder the private pages' storage keeps its files in while the engine runs (the
//! registry of their storage, their IndexedDB databases and their Cache API's caches,
//! servo-script's `cache_api`; their local storage is in memory only). It is in a folder that
//! is in the computer's memory (`Config::private_dir`), under a name of kweb's, and goes when
//! the engine shuts down ([`release`]); one left by a run that did not shut down (a crash)
//! goes when the next engine starts ([`claim`]). Without such a folder it is in the system's
//! temporary one, which may be on a disk.
//!
//! In memory there is beside it what else private pages need a file for ([`in_memory`]): the
//! parts of videos that are there already, and downloads that have no place yet.
//!
//! Servo made a nameless temporary folder for it and never removed it (its guard was
//! dropped at once, and the storage thread then made the folder anew): every run left
//! one in `/tmp`.
//!
//! A folder in use is known by the lock its engine holds on the `lock` file in it for as
//! long as its process lives, so a run that ended in any way no longer holds it.

use std::fs::File;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

const PREFIX: &str = "kweb-private-";

/// This engine's folder, and the lock that says it is in use.
static HELD: Mutex<Option<Held>> = Mutex::new(None);

struct Held {
    folder: PathBuf,
    in_memory: bool,
    _lock: File,
}

/// Makes this engine's folder in `memory`, or without that in `temp` (the system's temporary
/// folder), after removing those that no running engine holds. None if it cannot be made; the
/// engine then does as Servo did.
pub(crate) fn claim(memory: Option<&Path>, temp: &Path) -> Option<PathBuf> {
    let made = memory.and_then(|memory| make(memory, true));
    if made.is_some() && memory != Some(temp) {
        // (Up to 1.1.17 it was there.)
        if let Some(user) = made.as_ref().and_then(|folder| Some(std::fs::symlink_metadata(folder).ok()?.uid())) {
            remove_stale(temp, user);
        }
    }
    made.or_else(|| make(temp, false))
}

fn make(temp: &Path, in_memory: bool) -> Option<PathBuf> {
    let unique = format!("{}-{:x}", std::process::id(), SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |since| since.as_nanos()));
    // Made under another name, and given its own only once the lock is held: an engine
    // that starts at the same moment never finds it without one.
    let making = temp.join(format!(".{PREFIX}{unique}.making"));
    std::fs::DirBuilder::new().mode(0o700).create(&making).ok()?;
    let made = (|| {
        let lock = File::create(making.join("lock")).ok()?;
        lock.try_lock().ok()?;
        let user = std::fs::symlink_metadata(&making).ok()?.uid();
        remove_stale(temp, user);
        let folder = temp.join(format!("{PREFIX}{unique}"));
        std::fs::rename(&making, &folder).ok()?;
        Some((folder, lock))
    })();
    let Some((folder, lock)) = made else {
        let _ = std::fs::remove_dir_all(&making);
        return None;
    };
    *HELD.lock().unwrap_or_else(|e| e.into_inner()) = Some(Held { folder: folder.clone(), in_memory, _lock: lock });
    Some(folder)
}

/// A folder of that name for something else of private pages, if it is in memory; it goes with
/// the engine at the latest. The caller makes it.
pub(crate) fn in_memory(name: &str) -> Option<PathBuf> {
    let held = HELD.lock().unwrap_or_else(|e| e.into_inner());
    held.as_ref().filter(|held| held.in_memory).map(|held| held.folder.join(name))
}

/// The folders of engines that no longer run: this user's own, real folders (no links),
/// whose lock nobody holds. One without a lock file is half made or half removed, and
/// goes once it is a minute old.
fn remove_stale(temp: &Path, user: u32) {
    let Ok(entries) = std::fs::read_dir(temp) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let ours = name.starts_with(PREFIX) || (name.starts_with(&format!(".{PREFIX}")) && name.ends_with(".making"));
        if !ours {
            continue;
        }
        let path = entry.path();
        let Ok(metadata) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if !metadata.is_dir() || metadata.uid() != user {
            continue;
        }
        let stale = match File::open(path.join("lock")) {
            Ok(lock) => lock.try_lock().is_ok(),
            Err(_) => metadata.modified().ok().and_then(|modified| modified.elapsed().ok()).is_some_and(|age| age > Duration::from_secs(60)),
        };
        if stale {
            let _ = std::fs::remove_dir_all(&path);
        }
    }
}

/// The engine has shut down: its folder goes.
pub(crate) fn release() {
    if let Some(held) = HELD.lock().unwrap_or_else(|e| e.into_inner()).take() {
        let _ = std::fs::remove_dir_all(&held.folder);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_is_made_and_goes_and_what_a_dead_engine_left_goes_too() {
        struct Scratch(PathBuf);
        impl Scratch {
            fn path(&self) -> &Path {
                &self.0
            }
        }
        impl Drop for Scratch {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let temp = Scratch(std::env::temp_dir().join(format!("kweb-test-private-storage-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(temp.path());
        std::fs::create_dir(temp.path()).unwrap();
        // What a run that crashed left: its lock file is there, nobody holds it.
        let dead = temp.path().join(format!("{PREFIX}999-dead"));
        std::fs::create_dir_all(dead.join("clientstorage")).unwrap();
        std::fs::write(dead.join("lock"), b"").unwrap();
        // One of an engine that runs: its lock is held.
        let alive = temp.path().join(format!("{PREFIX}998-alive"));
        std::fs::create_dir(&alive).unwrap();
        let held = File::create(alive.join("lock")).unwrap();
        held.try_lock().unwrap();
        // One being made this moment, without a lock file yet; and what is not kweb's.
        let fresh = temp.path().join(format!("{PREFIX}997-fresh"));
        std::fs::create_dir(&fresh).unwrap();
        let other = temp.path().join(".tmpAbCdEf");
        std::fs::create_dir(&other).unwrap();
        // A link under kweb's name is not followed.
        let target = temp.path().join("somebody-elses");
        std::fs::create_dir(&target).unwrap();
        std::os::unix::fs::symlink(&target, temp.path().join(format!("{PREFIX}996-link"))).unwrap();

        let folder = claim(None, temp.path()).expect("a folder");
        assert!(folder.is_dir());
        assert_eq!(std::fs::metadata(&folder).unwrap().mode() & 0o777, 0o700);
        assert!(!dead.exists(), "what the dead engine left is gone");
        assert!(alive.exists() && fresh.exists() && other.exists() && target.exists());
        assert_eq!(in_memory("pages"), None, "it is not in memory, as far as is known");

        std::fs::write(folder.join("something"), b"x").unwrap();
        release();
        assert!(!folder.exists(), "its own folder is gone after the shutdown");
        assert!(alive.exists());

        // In memory; and what an engine left in the other place goes too.
        let memory = temp.path().join("memory");
        std::fs::create_dir(&memory).unwrap();
        std::fs::create_dir_all(dead.join("clientstorage")).unwrap();
        std::fs::write(dead.join("lock"), b"").unwrap();
        let folder = claim(Some(&memory), temp.path()).expect("a folder");
        assert!(folder.starts_with(&memory) && !dead.exists() && alive.exists());
        assert_eq!(in_memory("pages"), Some(folder.join("pages")));
        release();
        assert!(!folder.exists());
        assert_eq!(in_memory("pages"), None);
        // (That can't be written to.)
        let folder = claim(Some(&temp.path().join("not there")), temp.path()).expect("a folder");
        assert_eq!((folder.parent(), in_memory("pages")), (Some(temp.path()), None));
        release();
        drop(held);
    }
}
