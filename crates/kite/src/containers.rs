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
    fn kite_cpp_clear(id: *const std::ffi::c_char, cookies: std::ffi::c_int, cache: std::ffi::c_int) -> std::ffi::c_int;
    fn kite_cpp_container_cookies(id: *const std::ffi::c_char) -> *const std::ffi::c_char;
    fn kite_cpp_delete_cookies_on(id: *const std::ffi::c_char, domains: *const std::ffi::c_char, under: std::ffi::c_int) -> std::ffi::c_int;
}

/// QtWebEngine's folder for the containers' profiles, one by its id each.
fn webengine_containers(profile_root: &Path) -> PathBuf {
    profile_root.join("webengine-containers")
}

/// QtWebEngine's folder for a container's profile ("": the one outside them).
fn webengine_dir(profile_root: &Path, id: &str) -> PathBuf {
    if id.is_empty() {
        profile_root.join("webengine")
    } else {
        webengine_containers(profile_root).join(id)
    }
}

/// Where a Kite profile's QtWebEngine profiles keep their disk caches (Main.qml's
/// `cachePath`): `default` for the main one, `container-<id>` for each container. One
/// of each profile's own: QtWebEngine's default is named by `storageName` alone, so all
/// Kite profiles shared one cache, by which sites could tell them for the same person.
pub(crate) fn profile_cache_dir(profile: &str) -> Option<PathBuf> {
    Some(kite_core::paths::profile_cache(&kite_core::paths::cache_dir()?, profile).join("QtWebEngine"))
}

/// QtWebEngine's disk cache of a container of this Kite's profile ("": outside them).
fn webengine_cache_dir(id: &str) -> Option<PathBuf> {
    let name = if id.is_empty() { "default".to_owned() } else { format!("container-{id}") };
    Some(profile_cache_dir(&app().shared.profile.name)?.join(name))
}

/// At start: QtWebEngine's caches from before each profile had its own
/// (`QtWebEngine/default`, `QtWebEngine/container-<id>`), which no profile uses now.
pub(crate) fn remove_shared_caches() {
    let Some(old) = kite_core::paths::cache_dir().map(|root| root.join("QtWebEngine")) else { return };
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
const WEBENGINE_COOKIES: &[&str] = &["Cookies", "Cookies-journal", "Cookies.sealed", "Cookies.sealed.old"];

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

/// The same with the cookies and the other site data (`storage`) apart; and with "" for
/// what is outside the containers.
pub(crate) fn clear_each(id: &str, cookies: bool, storage: bool, cache: bool) {
    if !(id.is_empty() || valid_id(id)) || !(cookies || storage || cache) {
        return;
    }
    // QtWebEngine: through its profile if in use (its stored site data can't be cleared
    // under it: QtWebEngine has no call for that), else its files.
    let c = std::ffi::CString::new(id).unwrap_or_default();
    // SAFETY: a function of Kite's C++ (`cpp/`), with the C signature declared above; `c`
    // is a NUL-terminated CString that lives through the call.
    let in_use = unsafe { kite_cpp_clear(c.as_ptr(), cookies as std::ffi::c_int, cache as std::ffi::c_int) } != 0;
    if cookies {
        crate::sealed::clear(id);
    }
    if !in_use {
        clear_webengine_files(id, cookies, storage, cache);
    }
    crate::kwebview::clear(id, cookies, storage, cache);
}

/// Clears these of the profile, its containers' included, as Firefox clears them along.
pub(crate) fn clear_all(cookies: bool, storage: bool, cache: bool) {
    clear_each("", cookies, storage, cache);
    for id in crate::browser::container_ids() {
        clear_each(&id, cookies, storage, cache);
    }
}

/// QtWebEngine's files, deleted by hand: nothing may hold them (in kweb mode QtWebEngine
/// starts when first needed).
fn clear_webengine_files(id: &str, cookies: bool, storage: bool, cache: bool) {
    let dir = webengine_dir(app().shared.profile.root(), id);
    for (wanted, names) in [(cookies, WEBENGINE_COOKIES), (storage, WEBENGINE_SITE_DATA)] {
        for name in names.iter().filter(|_| wanted) {
            remove(&dir.join(name));
        }
    }
    if let Some(cache_dir) = webengine_cache_dir(id).filter(|_| cache) {
        remove(&cache_dir);
    }
}

/// Clears cookies, site data and cache once more when Kite has ended ("Clear history,
/// cookies and cache when Kite closes").
static CLEAR_AT_END: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(crate) fn clear_at_end() {
    CLEAR_AT_END.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// For main(), after both engines have stopped: what `clear_at_end` asked for. While they
/// ran they could only be told to, not waited for, the pages were still there and could
/// store something as they went, and QtWebEngine clears no site data while it runs.
pub(crate) fn clear_if_asked() {
    if !CLEAR_AT_END.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    for id in std::iter::once(String::new()).chain(crate::browser::container_ids()) {
        if id.is_empty() || valid_id(&id) {
            clear_webengine_files(&id, true, true, true);
            crate::kwebview::clear_files(&id, true, true, true);
        }
    }
}

/// Deletes the cookies of these very domains, `under`: of the names under them too (and
/// nothing else of the sites), in a container, or outside them (`None`), in both engines.
pub(crate) fn forget_cookies_of(container: Option<&str>, domains: Vec<String>, under: bool) {
    if domains.is_empty() || container.is_some_and(|id| !valid_id(id)) {
        return;
    }
    forget_in_webengine(container, &domains, under);
    crate::kwebview::forget_cookies_of(container, domains, under);
}

/// The same in QtWebEngine alone, with those Kite keeps sealed for it.
pub(crate) fn forget_in_webengine(container: Option<&str>, domains: &[String], under: bool) {
    let id = container.unwrap_or_default();
    let (c, list) = (std::ffi::CString::new(id).unwrap_or_default(), std::ffi::CString::new(serde_json::to_string(domains).unwrap_or_default()));
    // SAFETY: a function of Kite's C++ (`cpp/`), with the C signature declared above; both are
    // NUL-terminated CStrings that live through the call.
    let in_use = unsafe { kite_cpp_delete_cookies_on(c.as_ptr(), list.unwrap_or_default().as_ptr(), under as std::ffi::c_int) } != 0;
    if under {
        crate::sealed::remove_hosts(id, domains);
    } else {
        crate::sealed::remove_domains(id, domains);
    }
    if !in_use {
        let dir = webengine_dir(app().shared.profile.root(), id);
        if let Err(e) = kite_core::sealed::forget_in_chromium(&dir, domains, under) {
            log::warn!("containers: QtWebEngine's cookies in {} couldn't be changed: {e}", dir.display());
        }
    }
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

/// A container was removed: its cookies and cache are cleared now, its folders go when
/// Kite next starts, as those of any that is not listed (`tidy`).
pub(crate) fn removed(id: &str) {
    if !valid_id(id) {
        return;
    }
    clear(id, true, true);
}

/// At start, before any container is in use: the folders of containers that are not listed
/// any more (`listed`) go, in both engines, their caches included (`profile_cache`: this
/// profile's cache folder).
pub(crate) fn tidy(profile_root: &Path, profile_cache: Option<&Path>, listed: &[String]) {
    // (Kites up to 1.1.17 wrote the removed ones down here.)
    let _ = std::fs::remove_file(profile_root.join("containers-removed.json"));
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
    for parent in [webengine_containers(profile_root), kweb_containers] {
        let Ok(entries) = std::fs::read_dir(&parent) else { continue };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !listed.contains(&name) {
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
        let qt = webengine_containers(root.path());
        let kw = root.path().join("kweb").join("containers");
        for id in ["work", "gone"] {
            std::fs::create_dir_all(qt.join(id)).unwrap();
            std::fs::create_dir_all(kw.join(id)).unwrap();
            std::fs::write(qt.join(id).join("Cookies"), b"x").unwrap();
        }
        let cache = root.path().join("cache");
        for id in ["work", "gone"] {
            std::fs::create_dir_all(cache.join(format!("container-{id}"))).unwrap();
        }
        std::fs::create_dir_all(cache.join("default")).unwrap();
        tidy(root.path(), Some(&cache), &["work".to_owned()]);
        assert!(qt.join("work").join("Cookies").exists() && kw.join("work").exists());
        assert!(!qt.join("gone").exists() && !kw.join("gone").exists());
        assert!(cache.join("container-work").exists() && cache.join("default").exists() && !cache.join("container-gone").exists());
    }
}
