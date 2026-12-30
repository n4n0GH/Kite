//! Container tabs' data (Settings → Privacy, "Container Tabs"), in both engines:
//! clearing a container's cookies, site data and cache, and getting rid of what a
//! removed container kept.
//!
//! Where it is:
//! - QtWebEngine: `<profile>/webengine-containers/<id>` (cookies, storage), and the disk
//!   cache in the profile's cache folder's `container-<id>` (`profile_cache_dir`, Main.qml
//!   containerProfile()).
//! - kweb: `<profile>/kweb/containers/<id>` (kweb's `Engine::container_dir`).
//!
//! A container in use this session (one of its tabs opened) is cleared through its
//! engine; one that isn't, by deleting its files. A removed container's folders go at
//! Kite's next start, when nothing holds them (its cookies and cache are cleared at
//! once), as do the folders of containers no longer listed.

use std::path::{Path, PathBuf};

use crate::state::app;

extern "C" {
    fn kite_cpp_clear_container(id: *const std::ffi::c_char, cookies: std::ffi::c_int, cache: std::ffi::c_int) -> std::ffi::c_int;
    fn kite_cpp_container_cookies(id: *const std::ffi::c_char) -> *const std::ffi::c_char;
    fn kite_cpp_delete_cookies_on(id: *const std::ffi::c_char, domains: *const std::ffi::c_char) -> std::ffi::c_int;
}

/// QtWebEngine's folder for a container's profile.
fn webengine_dir(profile_root: &Path, id: &str) -> PathBuf {
    let mut dir = profile_root.join("webengine").into_os_string();
    dir.push("-containers");
    PathBuf::from(dir).join(id)
}

/// Kite's cache folder, as Qt names it (`QStandardPaths::CacheLocation`:
/// `$XDG_CACHE_HOME/kde/kite`).
pub(crate) fn cache_root() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))?;
    Some(base.join("kde").join("kite"))
}

/// Where a Kite profile's QtWebEngine profiles keep their disk caches (Main.qml's
/// `cachePath`): `default` for the main one, `container-<id>` for each container. One
/// of each profile's own: QtWebEngine's default is named by `storageName` alone, so all
/// Kite profiles shared one cache, by which sites could tell them for the same person.
pub(crate) fn profile_cache_dir(profile: &str) -> Option<PathBuf> {
    let name: String = profile.chars().map(|c| if c.is_alphanumeric() || c == '-' || c == '_' || c == '.' { c } else { '_' }).collect();
    Some(cache_root()?.join("profiles").join(name).join("QtWebEngine"))
}

/// QtWebEngine's disk cache of a container of this Kite's profile.
fn webengine_cache_dir(id: &str) -> Option<PathBuf> {
    Some(profile_cache_dir(&app().shared.profile.name)?.join(format!("container-{id}")))
}

/// At start: QtWebEngine's caches from before each profile had its own
/// (`QtWebEngine/default`, `QtWebEngine/container-<id>`), which no profile uses now.
pub(crate) fn remove_shared_caches() {
    let Some(old) = cache_root().map(|root| root.join("QtWebEngine")) else { return };
    let Ok(entries) = std::fs::read_dir(&old) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name == "default" || name.starts_with("container-") {
            log::info!("QtWebEngine: removing the cache all profiles shared ({name})");
            remove(&entry.path());
        }
    }
}

/// A container id as Kite makes them (`c…`, or the default ones): nothing that could
/// name another folder.
fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// QtWebEngine's cookies in its profile folder, its own and those Kite keeps sealed.
const WEBENGINE_COOKIES: &[&str] = &["Cookies", "Cookies-journal", "Cookies.sealed"];

/// What else of that folder is site data (not its permissions).
const WEBENGINE_SITE_DATA: &[&str] = &[
    "Local Storage",
    "Session Storage",
    "IndexedDB",
    "Service Worker",
    "WebStorage",
    "File System",
    "blob_storage",
    "databases",
    "Shared Dictionary",
    "SharedStorage",
    "shared_proto_db",
    "Trust Tokens",
    "Trust Tokens-journal",
    "InterestGroups",
    "InterestGroups-wal",
    "Network Persistent State",
    "TransportSecurity",
];

fn remove(path: &Path) {
    let _ = if path.is_dir() { std::fs::remove_dir_all(path) } else { std::fs::remove_file(path) };
}

/// Clears a container's cookies and site data (`cookies`) and/or cache, in both engines.
pub(crate) fn clear(id: &str, cookies: bool, cache: bool) {
    clear_each(id, cookies, cookies, cache);
}

/// The same with the cookies and the other site data (`storage`) apart.
pub(crate) fn clear_each(id: &str, cookies: bool, storage: bool, cache: bool) {
    if !valid_id(id) || !(cookies || storage || cache) {
        return;
    }
    let root = app().shared.profile.root().to_owned();
    // QtWebEngine: through its profile if in use (its stored site data can't be cleared
    // under it: QtWebEngine has no call for that), else its files.
    let c = std::ffi::CString::new(id).unwrap_or_default();
    // SAFETY: a function of Kite's C++ (`cpp/`), with the C signature declared above; `c`
    // is a NUL-terminated CString that lives through the call.
    let in_use = unsafe { kite_cpp_clear_container(c.as_ptr(), cookies as std::ffi::c_int, cache as std::ffi::c_int) } != 0;
    if cookies {
        crate::sealed::clear(id);
    }
    if !in_use {
        let dir = webengine_dir(&root, id);
        for (wanted, names) in [(cookies, WEBENGINE_COOKIES), (storage, WEBENGINE_SITE_DATA)] {
            for name in names.iter().filter(|_| wanted) {
                remove(&dir.join(name));
            }
        }
        if cache {
            if let Some(cache_dir) = webengine_cache_dir(id) {
                remove(&cache_dir);
            }
        }
    }
    #[cfg(feature = "kweb")]
    crate::kwebview::clear_container(id, cookies, storage, cache);
}

/// Deletes the cookies of these very domains (and nothing else of the sites, nor of names
/// under them) in a container, or outside them (`None`), in both engines.
pub(crate) fn forget_cookies_of(container: Option<&str>, domains: Vec<String>) {
    let id = container.unwrap_or_default();
    if domains.is_empty() || (container.is_some() && !valid_id(id)) {
        return;
    }
    let (c, list) = (std::ffi::CString::new(id).unwrap_or_default(), std::ffi::CString::new(serde_json::to_string(&domains).unwrap_or_default()));
    // SAFETY: a function of Kite's C++ (`cpp/`), with the C signature declared above; both are
    // NUL-terminated CStrings that live through the call.
    let in_use = unsafe { kite_cpp_delete_cookies_on(c.as_ptr(), list.unwrap_or_default().as_ptr()) } != 0;
    crate::sealed::remove_domains(id, &domains);
    if !in_use {
        let root = app().shared.profile.root();
        let dir = if id.is_empty() { root.join("webengine") } else { webengine_dir(root, id) };
        if let Err(e) = kite_core::sealed::forget_in_chromium(&dir, &domains) {
            log::warn!("containers: QtWebEngine's cookies in {} couldn't be changed: {e}", dir.display());
        }
    }
    #[cfg(feature = "kweb")]
    crate::kwebview::forget_cookies_of(container, domains);
}

/// QtWebEngine's cookies of a container, for extensions (`cookies.getAll`): from its
/// profile if one of its tabs was opened this session, else those Kite keeps sealed.
pub(crate) fn cookies(id: &str) -> Vec<kite_core::shared::Cookie> {
    let c = std::ffi::CString::new(id).unwrap_or_default();
    // SAFETY: a function of Kite's C++ (`cpp/`), with the C signature declared above; `c` is a
    // NUL-terminated CString that lives through the call, and the string it gives back is
    // C++'s, kept until its next call, and copied here at once.
    let json = unsafe { crate::ffi::owned_text(kite_cpp_container_cookies(c.as_ptr())) };
    let list: Vec<serde_json::Value> = if json.is_empty() { crate::sealed::cookies(id) } else { serde_json::from_str(&json).unwrap_or_default() };
    list.into_iter().filter_map(|c| serde_json::from_value(c).ok()).collect()
}

/// QtWebEngine's files of the main profile, deleted by hand when QtWebEngine hasn't been
/// started this run (in kweb mode it starts when first needed): nothing holds them.
pub(crate) fn remove_main_files(names: &[&str]) {
    let dir = app().shared.profile.root().join("webengine");
    for name in names {
        remove(&dir.join(name));
    }
}

/// The same for the main profile's disk cache.
pub(crate) fn remove_main_cache() {
    if let Some(dir) = profile_cache_dir(&app().shared.profile.name) {
        remove(&dir.join("default"));
    }
}

/// The file listing removed containers whose folders go at the next start.
fn removed_list(root: &Path) -> PathBuf {
    root.join("containers-removed.json")
}

/// A container was removed: its cookies and cache are cleared now, its folders go when
/// Kite next starts.
pub(crate) fn removed(id: &str) {
    if !valid_id(id) {
        return;
    }
    clear(id, true, true);
    let root = app().shared.profile.root().to_owned();
    let path = removed_list(&root);
    let mut ids: Vec<String> = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    if !ids.iter().any(|i| i == id) {
        ids.push(id.to_owned());
    }
    if let Err(e) = kite_core::util::write_atomic(&path, &serde_json::to_vec(&ids).unwrap_or_default()) {
        log::warn!("containers: the list of removed ones couldn't be written: {e}");
    }
}

/// At start, before any container is in use: the folders of removed containers, and of
/// containers no longer listed (`listed`), in both engines, their caches included
/// (`profile_cache`: this profile's cache folder).
pub(crate) fn tidy(profile_root: &Path, profile_cache: Option<&Path>, listed: &[String]) {
    let _ = std::fs::remove_file(removed_list(profile_root));
    if let Some(Ok(entries)) = profile_cache.map(std::fs::read_dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if let Some(id) = name.strip_prefix("container-") {
                if !listed.iter().any(|l| l == id) {
                    remove(&entry.path());
                }
            }
        }
    }
    let kweb_containers = profile_root.join("kweb").join("containers");
    for parent in [webengine_dir(profile_root, ""), kweb_containers] {
        let Ok(entries) = std::fs::read_dir(&parent) else { continue };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !listed.iter().any(|id| *id == name) {
                log::info!("containers: removing what container {name} kept ({})", parent.display());
                remove(&entry.path());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_name_no_other_folder() {
        assert!(valid_id("work") && valid_id("c1abc2") && valid_id("my_box-2"));
        for bad in ["", "..", "a/b", "../x", ".hidden", "a b"] {
            assert!(!valid_id(bad), "{bad}");
        }
    }

    #[test]
    fn tidy_removes_only_unlisted_containers() {
        let root = tempfile::tempdir().unwrap();
        let qt = webengine_dir(root.path(), "");
        let kw = root.path().join("kweb").join("containers");
        for id in ["work", "gone"] {
            std::fs::create_dir_all(qt.join(id)).unwrap();
            std::fs::create_dir_all(kw.join(id)).unwrap();
            std::fs::write(qt.join(id).join("Cookies"), b"x").unwrap();
        }
        std::fs::write(removed_list(root.path()), b"[\"gone\"]").unwrap();
        let cache = root.path().join("cache");
        for id in ["work", "gone"] {
            std::fs::create_dir_all(cache.join(format!("container-{id}"))).unwrap();
        }
        std::fs::create_dir_all(cache.join("default")).unwrap();
        tidy(root.path(), Some(&cache), &["work".to_owned()]);
        assert!(qt.join("work").join("Cookies").exists() && kw.join("work").exists());
        assert!(!qt.join("gone").exists() && !kw.join("gone").exists());
        assert!(cache.join("container-work").exists() && cache.join("default").exists() && !cache.join("container-gone").exists());
        assert!(!removed_list(root.path()).exists());
    }
}
