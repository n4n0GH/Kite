//! Profile directory layout.
//!
//! ```text
//! ~/.local/share/kite/profiles/<name>/
//!     settings.json        user preferences
//!     browsedata.db        history, icons, search engines, site settings (Falkon schema)
//!     bookmarks.json       bookmark tree (Falkon format)
//!     session.json         last session, closed tabs/windows
//!     downloads.json       download history
//!     adblock/             filter subscriptions
//!     extensions/          installed WebExtensions (unpacked) + registry
//!     webengine/           QtWebEngine's cookies and what sites stored in it
//!     webengine-containers/<id>/   the same of each container
//!     kweb/                kweb's (containers/<id>/ of each container)
//! ```
//!
//! QtWebEngine's disk caches are in `~/.cache/kde/kite/profiles/<name>/` (`profile_cache`).

use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct Profile {
    pub name: String,
    pub root: PathBuf,
}

/// What holds the `profiles` directory.
pub fn base_dir() -> anyhow::Result<PathBuf> {
    match std::env::var_os("KITE_DATA_DIR") {
        Some(d) => Ok(PathBuf::from(d)),
        None => directories::ProjectDirs::from("org", "kde", "kite").map(|d| d.data_dir().to_path_buf()).ok_or_else(|| anyhow::anyhow!("no home directory")),
    }
}

/// Kite's cache folder, as Qt names it (`QStandardPaths::CacheLocation`:
/// `$XDG_CACHE_HOME/kde/kite`).
pub fn cache_dir() -> Option<PathBuf> {
    let set = |name: &str| std::env::var_os(name).filter(|d| !d.is_empty()).map(PathBuf::from);
    let base = set("XDG_CACHE_HOME").or_else(|| Some(set("HOME")?.join(".cache")))?;
    Some(base.join("kde").join("kite"))
}

/// Where in `cache` (`cache_dir`) a profile's caches are. No two names lead to one place:
/// what a folder's name can't have is written as %XX.
pub fn profile_cache(cache: &Path, profile: &str) -> PathBuf {
    let plain = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_' | '.');
    let mut name = String::new();
    for c in profile.chars() {
        if plain(c) {
            name.push(c);
        } else {
            c.encode_utf8(&mut [0; 4]).bytes().for_each(|b| name += &format!("%{b:02X}"));
        }
    }
    cache.join("profiles").join(name)
}

impl Profile {
    /// Open (and create if needed) a profile under the user data dir.
    pub fn open(name: &str) -> anyhow::Result<Self> {
        Self::open_at(base_dir()?.join("profiles").join(name), name)
    }

    /// The throwaway one of a `kite --private`: in memory, so that nothing of it is ever on a
    /// disk (beside the others, where a computer has no such place).
    pub fn open_private(name: &str) -> anyhow::Result<Self> {
        match crate::util::memory_dir() {
            Some(memory) => Self::open_at(memory.join(format!("{}{name}", crate::profiles::IN_MEMORY)), name),
            None => Self::open(name),
        }
    }

    pub fn open_at(root: PathBuf, name: &str) -> anyhow::Result<Self> {
        // History, cookies, passwords and settings are the user's alone. The
        // files are made with the usual umask (0644), so it's the folders that
        // keep others out: the one holding all profiles, and the profile's. (One
        // that can't be made private, on a file system without Unix permissions,
        // is used all the same, with a warning: refusing would lock the user out.)
        if let Some(all) = root.parent().filter(|p| p.file_name().is_some_and(|n| n == "profiles")) {
            if let Err(e) = crate::util::private_dir(all) {
                log::warn!("{} can't be made private, so others may read it: {e}", all.display());
            }
        }
        if let Err(e) = crate::util::private_dir(&root) {
            log::warn!("the profile folder {} can't be made private, so others may read it: {e}", root.display());
            std::fs::create_dir_all(&root)?;
        }
        for sub in ["adblock", "extensions", "webengine"] {
            std::fs::create_dir_all(root.join(sub))?;
        }
        Ok(Self { name: name.to_owned(), root })
    }

    pub fn path(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }
    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn extensions_dir(&self) -> PathBuf {
        self.root.join("extensions")
    }
    pub fn webengine_dir(&self) -> PathBuf {
        self.root.join("webengine")
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn a_profile_is_the_users_alone() {
        let dir = tempfile::tempdir().unwrap();
        let profiles = dir.path().join("kite/profiles");
        std::fs::create_dir_all(&profiles).unwrap();
        std::fs::set_permissions(&profiles, std::fs::Permissions::from_mode(0o755)).unwrap();
        let profile = super::Profile::open_at(profiles.join("default"), "default").unwrap();
        let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(profile.root()), 0o700);
        assert_eq!(mode(&profiles), 0o700, "the folder of all profiles");
    }
}
