//! The folders an AppImage has beside its file, if the user made them (GitHub issue #15):
//! with a `kite.AppImage.home` there, the AppImage's runtime makes that the home folder
//! before Kite starts, and with a `kite.AppImage.config` the configuration folder. So all
//! that Kite keeps goes along with the file.
//!
//! But the desktop's own settings are not in there. Of a dark Plasma only the *name* of
//! its colors was found (in `kdedefaults`, which Plasma lists in `XDG_CONFIG_DIRS`), not
//! the colors themselves, which are in the `kdeglobals` of the user's home: Plasma's Qt
//! integration looked them up by the name, while the style of Kite's chrome (KColorScheme)
//! doesn't and went on with Breeze's light ones. So windows had dark text on a dark ground.
//! `see_the_desktop` has the user's own folders read as the system's are, after Kite's.
//!
//! It is also where the user can put programs that Kite uses, yt-dlp say, to have them
//! along: `programs`.

use std::ffi::{CStr, OsString};
use std::path::{Path, PathBuf};

const CONFIG: &str = ".config";
const DATA: &str = ".local/share";

/// The home folder an AppImage has beside it, if that is what Kite was given for a home.
/// (Kite's own AppImage's, or that of one that started Kite: Gear Lever, say, is one.)
pub fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from).filter(|home| beside_a_file(home, ".home"))
}

/// Whether `folder` is named as a file beside it is, with `ending` after that.
fn beside_a_file(folder: &Path, ending: &str) -> bool {
    folder.is_absolute() && folder.to_str().and_then(|name| name.strip_suffix(ending)).is_some_and(|file| Path::new(file).is_file())
}

/// Where Kite looks for a program of the user's before it looks on `PATH`: nowhere, other
/// than with a home folder beside the AppImage.
pub fn programs() -> Vec<PathBuf> {
    home().map(|home| vec![home.join(".local/bin"), home.join("bin"), home]).unwrap_or_default()
}

/// With a folder beside the AppImage: the user's own configuration and data folders come
/// first among the system's, so what isn't set in Kite's is as on the desktop: colors, icons
/// (the user's own themes, too), fonts, which program opens what. They are only ever read.
/// (Before anything looks at the environment, and any other thread is there.)
pub fn see_the_desktop() {
    let config_beside = std::env::var_os("XDG_CONFIG_HOME").is_some_and(|folder| beside_a_file(Path::new(&folder), CONFIG));
    if home().is_none() && !config_beside {
        return;
    }
    let Some(users) = users_home() else {
        log::warn!("the user's home folder isn't known, so the desktop's look may not be Kite's");
        return;
    };
    for (own, list, default, inside) in
        [("XDG_CONFIG_HOME", "XDG_CONFIG_DIRS", "/etc/xdg", CONFIG), ("XDG_DATA_HOME", "XDG_DATA_DIRS", "/usr/local/share:/usr/share", DATA)]
    {
        let set = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
        let own = set(own).map(PathBuf::from).or_else(|| Some(PathBuf::from(set("HOME")?).join(inside)));
        let folders = set(list).unwrap_or_else(|| default.into());
        if let Some(folders) = with_the_users(&users.join(inside), own.as_deref(), &folders) {
            std::env::set_var(list, folders);
        }
    }
}

/// The folders of `list` with `users` before them, or none if there is nothing to add.
fn with_the_users(users: &Path, own: Option<&Path>, list: &OsString) -> Option<OsString> {
    if own == Some(users) || !users.is_dir() {
        return None;
    }
    let others = std::env::split_paths(list).filter(|folder| folder != users);
    std::env::join_paths(std::iter::once(users.to_owned()).chain(others)).ok()
}

/// The user's home folder as the system knows it, whatever `HOME` says.
fn users_home() -> Option<PathBuf> {
    // (Tests have a home of their own: never the real one.)
    if let Some(home) = std::env::var_os("KITE_TEST_USERS_HOME") {
        return Some(home.into());
    }
    let mut buffer = vec![0 as libc::c_char; 4096];
    loop {
        // SAFETY: `passwd` is plain numbers and pointers, for which zeros are valid.
        let mut entry: libc::passwd = unsafe { std::mem::zeroed() };
        let mut found = std::ptr::null_mut();
        // SAFETY: the call writes to `entry`, to `found` and to at most the length given of
        // `buffer`, all of which outlive it.
        let error = unsafe { libc::getpwuid_r(libc::getuid(), &mut entry, buffer.as_mut_ptr(), buffer.len(), &mut found) };
        if error == libc::ERANGE && buffer.len() < 1 << 20 {
            buffer.resize(buffer.len() * 4, 0);
            continue;
        }
        if error != 0 || found.is_null() || entry.pw_dir.is_null() {
            return None;
        }
        // SAFETY: with an entry found, `pw_dir` is a string with a null at its end in `buffer`.
        let home = unsafe { CStr::from_ptr(entry.pw_dir) };
        use std::os::unix::ffi::OsStrExt;
        return Some(PathBuf::from(std::ffi::OsStr::from_bytes(home.to_bytes()))).filter(|home| home.is_absolute());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_home_beside_an_appimage_is_told_by_the_file() {
        let t = tempfile::tempdir().unwrap();
        let folder = t.path().join("kite.AppImage.home");
        std::fs::create_dir(&folder).unwrap();
        assert!(!beside_a_file(&folder, ".home"), "a folder that is only called so");
        std::fs::write(t.path().join("kite.AppImage"), "").unwrap();
        assert!(beside_a_file(&folder, ".home"));
        assert!(!beside_a_file(&folder, ".config"));
        assert!(!beside_a_file(t.path(), ".home"));
        assert!(!beside_a_file(Path::new(".home"), ".home"));
    }

    #[test]
    fn the_users_folder_comes_first_and_once() {
        let t = tempfile::tempdir().unwrap();
        let users = t.path().join(".config");
        let list = OsString::from(format!("{0}/.config/kdedefaults:{0}/.config:/etc/xdg", t.path().display()));
        assert_eq!(with_the_users(&users, None, &list), None, "there is none");
        std::fs::create_dir(&users).unwrap();
        let joined = with_the_users(&users, Some(Path::new("/elsewhere")), &list).unwrap();
        assert_eq!(joined, *format!("{0}/.config:{0}/.config/kdedefaults:/etc/xdg", t.path().display()));
        assert_eq!(with_the_users(&users, Some(&users), &list), None, "it is Kite's own already");
    }

    #[test]
    fn the_system_knows_the_users_home() {
        assert!(users_home().is_some_and(|home| home.is_absolute()));
    }
}
