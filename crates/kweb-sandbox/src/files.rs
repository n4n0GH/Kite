//! Landlock (<https://docs.kernel.org/userspace-api/landlock.html>): which files can be opened.

use std::fs::OpenOptions;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::{FileTypeExt, OpenOptionsExt};
use std::path::Path;

use crate::Rules;

#[repr(C)]
struct Ruleset {
    files: u64,
    net: u64,
    scoped: u64,
}

#[repr(C, packed)]
struct PathRule {
    allowed: u64,
    parent: i32,
}

const VERSION: u32 = 1;
const PATH_BENEATH: i32 = 1;
const WRITE_FILE: u64 = 1 << 1;
const READ_FILE: u64 = 1 << 2;
const READ_FOLDER: u64 = 1 << 3;
const DELETE_FOLDER: u64 = 1 << 4;
const DELETE_FILE: u64 = 1 << 5;
const MAKE_FOLDER: u64 = 1 << 7;
const MAKE_FILE: u64 = 1 << 8;
const TRUNCATE: u64 = 1 << 14;
const IOCTL_DEVICE: u64 = 1 << 15;

/// All there is to forbid of files in a version: what it knows and is not allowed is refused.
fn all_of(version: i32) -> u64 {
    match version {
        ..=1 => (1 << 13) - 1,
        // (To link and move between folders.)
        2 => (1 << 14) - 1,
        // (To cut a file short.)
        3 | 4 => (1 << 15) - 1,
        _ => (1 << 16) - 1,
    }
}

/// Forbids all files but these. Landlock's version, or 0 where there is none.
pub(crate) fn forbid(rules: &Rules) -> io::Result<i32> {
    // SAFETY: only asks for the version; no memory is passed.
    let version = unsafe { libc::syscall(libc::SYS_landlock_create_ruleset, 0usize, 0usize, VERSION) } as i32;
    if version < 1 {
        return Ok(0);
    }
    let all = all_of(version);
    let ruleset = Ruleset {
        files: all,
        // (To bind and to connect by TCP: version 4.)
        net: if version >= 4 { 3 } else { 0 },
        // (Abstract sockets, and signals to those outside: version 6.)
        scoped: if version >= 6 { 3 } else { 0 },
    };
    let size = match version {
        ..=3 => 8usize,
        4 | 5 => 16,
        _ => 24,
    };
    // SAFETY: `ruleset` is as large as is said, or larger.
    let made = unsafe { libc::syscall(libc::SYS_landlock_create_ruleset, &ruleset, size, 0u32) } as i32;
    if made < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: just opened, and nobody else's.
    let made = unsafe { OwnedFd::from_raw_fd(made) };
    for path in &rules.read {
        allow(&made, path, READ_FILE | READ_FOLDER)?;
    }
    for path in &rules.list {
        allow(&made, path, READ_FOLDER)?;
    }
    for path in &rules.own {
        let anything = READ_FILE | READ_FOLDER | WRITE_FILE | MAKE_FILE | DELETE_FILE | MAKE_FOLDER | DELETE_FOLDER | TRUNCATE;
        allow(&made, path, anything & all)?;
    }
    for path in &rules.devices {
        allow(&made, path, (READ_FILE | READ_FOLDER | WRITE_FILE | IOCTL_DEVICE) & all)?;
    }
    // SAFETY: a descriptor that is open; no memory is passed.
    if unsafe { libc::syscall(libc::SYS_landlock_restrict_self, made.as_raw_fd(), 0u32) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(version)
}

fn allow(ruleset: &OwnedFd, path: &Path, what: u64) -> io::Result<()> {
    // (One that is not there needs no rule: not every system has all of them.)
    let Ok(file) = OpenOptions::new().read(true).custom_flags(libc::O_PATH | libc::O_CLOEXEC).open(path) else {
        return Ok(());
    };
    let kind = file.metadata()?.file_type();
    let what = if kind.is_dir() { what } else { what & !READ_FOLDER };
    if what == 0 {
        return Ok(());
    }
    let what = if kind.is_file() || kind.is_fifo() { what & !IOCTL_DEVICE } else { what };
    let rule = PathRule { allowed: what, parent: file.as_raw_fd() };
    // SAFETY: a rule of the kind that is named, and two descriptors that are open.
    if unsafe { libc::syscall(libc::SYS_landlock_add_rule, ruleset.as_raw_fd(), PATH_BENEATH, &rule, 0u32) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
