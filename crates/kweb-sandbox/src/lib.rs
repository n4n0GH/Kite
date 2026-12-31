//! What a page process may do.
//!
//! A process that shows pages runs what strangers have written, in an engine of millions of
//! lines. If a page takes that over, it has the process; this is what keeps it from having
//! more. Two parts of the Linux kernel, both for programs without any rights of their own and
//! both there in a Flatpak, where namespaces are not:
//!
//! - **Landlock** ([`files`]): which files can be opened. Those a program needs to run, to read;
//!   nothing of the user's, and nothing to write but in a folder of the process's own.
//! - **seccomp** ([`calls`]): which system calls there are. None that open a socket, start a
//!   program, or look at another process.
//!
//! Both are for good, for this process and what it might start. So whatever a page needs beyond
//! them it has to ask Kite's process for, which can say no (`kweb-bridge`).
//!
//! [`Mode::Watch`] says what would have been forbidden and lets it be ([`watch`]): for finding out
//! what a change of the engine needs. (But for an `ioctl` that is not on the list, which is
//! refused there too, unsaid, and a file in a folder that may only be listed, which can be read
//! there, unsaid as well.)

mod calls;
mod files;
mod watch;

use std::io;
use std::path::PathBuf;

/// The files a page process can open.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rules {
    /// To read: files, and folders with all in them. (Links in them that lead out are not
    /// followed out.)
    pub read: Vec<PathBuf>,
    /// Folders of which the names in them can be read, and in the folders in them; no file.
    pub list: Vec<PathBuf>,
    /// Folders to do as it likes in: to make files, write and delete them.
    pub own: Vec<PathBuf>,
    /// Devices to use: the graphics card's, for video.
    pub devices: Vec<PathBuf>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// All is allowed.
    Off,
    /// All is allowed, and what would not be is said on the standard error.
    Watch,
    On,
}

/// What there is of a sandbox now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fence {
    /// Landlock's version; 0: this system has none (before Linux 5.13, or switched off).
    pub files: i32,
    pub calls: bool,
}

/// Goes into the sandbox, for good. At the beginning of the process, while it has one thread:
/// Landlock counts only for the thread that asks for it, and those it starts later.
pub fn enter(mode: Mode, rules: &Rules) -> io::Result<Fence> {
    if mode == Mode::Off {
        return Ok(Fence { files: 0, calls: false });
    }
    // SAFETY: a flag of this process; needed by both, and nothing here runs with more rights.
    if unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) } != 0 {
        return Err(io::Error::last_os_error());
    }
    if mode == Mode::Watch {
        watch::begin(rules)?;
        calls::forbid(calls::Refused::Watched, true)?;
        return Ok(Fence { files: 0, calls: false });
    }
    let files = files::forbid(rules);
    // (Without Landlock nothing says which files: then none can be written.)
    calls::forbid(calls::Refused::Refused, files.as_ref().is_ok_and(|files| *files > 0))?;
    Ok(Fence { files: files?, calls: true })
}

/// How many threads this process has. (More than one is too late for [`enter`].)
pub fn threads() -> usize {
    std::fs::read_dir("/proc/self/task").map_or(1, |tasks| tasks.count())
}
