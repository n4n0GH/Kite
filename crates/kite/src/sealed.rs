//! Cookies sealed on disk ("privacy.sealCookies", kite_core::sealed): decided once at
//! start, for this Kite's run.
//!
//! - Sealing on and a key from KDE Wallet: QtWebEngine's profiles keep cookies in
//!   memory only (Main.qml asks `Browser.cookiesSealed`), glue.cpp gives each its
//!   stored cookies back as it is made and tells every change here; a thread writes
//!   the stores that changed every few seconds, and the last time at exit. QtWebEngine's
//!   own plain databases are taken in and deleted at start. kweb seals its jar with the
//!   same key (servo-net `sealed.rs`).
//! - No key (no wallet, or it refused): as before, QtWebEngine keeps its cookies
//!   itself; sealed stores are left as they are, and taken in with whatever was set
//!   meanwhile at the next start that has the key.
//! - Sealing off but sealed stores there: they are given back to QtWebEngine, which
//!   then keeps them itself, and deleted at exit.
//!
//! A store is named by its QtWebEngine profile: "" the main one, else a container's id.

use std::collections::HashMap;
use std::ffi::c_char;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use kite_core::sealed::{CookieStore, SealKey};

use crate::ffi::KiteBuf;

struct State {
    key: Option<SealKey>,
    /// Sealing is on and has its key.
    seal: bool,
    /// Why sealing is on but can't be (said once in the first window).
    trouble: String,
    profile_root: PathBuf,
    stores: HashMap<String, CookieStore>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn state() -> std::sync::MutexGuard<'static, Option<State>> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether kweb keeps sealed cookies in this profile: its own jar, or a container's.
fn kweb_has_sealed(profile_root: &Path) -> bool {
    let is_there = |dir: &Path| dir.join("cookie_jar.json.sealed").exists();
    let kweb = profile_root.join("kweb");
    is_there(&kweb) || std::fs::read_dir(kweb.join("containers")).is_ok_and(|dirs| dirs.flatten().any(|dir| is_there(&dir.path())))
}

/// QtWebEngine's folder for a store.
fn store_dir(profile_root: &Path, store: &str) -> PathBuf {
    if store.is_empty() {
        profile_root.join("webengine")
    } else {
        profile_root.join("webengine-containers").join(store)
    }
}

fn valid_store(store: &str) -> bool {
    store.is_empty() || (store.len() <= 64 && store.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'))
}

/// Every QtWebEngine folder of the profile that may hold cookies.
fn all_stores(profile_root: &Path) -> Vec<String> {
    let mut out = vec![String::new()];
    if let Ok(entries) = std::fs::read_dir(profile_root.join("webengine-containers")) {
        out.extend(entries.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|s| !s.is_empty() && valid_store(s)));
    }
    out
}

/// At start, before QML. `private`: a `--private` run keeps nothing (its folder goes at
/// exit), so nothing is sealed or asked of the wallet.
pub fn init(profile_root: &Path, wanted: bool, private: bool) {
    let stores = all_stores(profile_root);
    let any_sealed = stores.iter().any(|s| CookieStore::exists(&store_dir(profile_root, s))) || kweb_has_sealed(profile_root);
    let mut st = State { key: None, seal: false, trouble: String::new(), profile_root: profile_root.to_owned(), stores: HashMap::new() };
    if !private && (wanted || any_sealed) {
        // No window is there before this is known. Sealed cookies are worth waiting for, as
        // all sites have you logged out without them. With none yet, a wallet that hangs is
        // done without this time, and what is set meanwhile is sealed at the next start.
        let patience = if any_sealed { kite_core::kwallet::ANSWER_WAIT } else { std::time::Duration::from_secs(3) };
        match kite_core::sealed::key_from_wallet(wanted, patience) {
            Ok(Some(key)) => st.key = Some(key),
            Ok(None) if wanted => {
                log::warn!("cookies: KDE Wallet is not available, so they are kept unsealed");
                if any_sealed {
                    st.trouble = "KDE Wallet isn't available, so the cookies Kite keeps sealed can't be opened: sites will have you logged out until the wallet is back.".into();
                }
            }
            Ok(None) => log::warn!("cookies: sealed ones are there but KDE Wallet has no key for them"),
            Err(e) => {
                log::warn!("cookies: no key from KDE Wallet: {e}");
                if any_sealed {
                    st.trouble = format!("KDE Wallet didn't give Kite the key to its sealed cookies ({e}), so sites will have you logged out this time. They are kept, and back at the next start with the wallet open.");
                }
            }
        }
    }
    st.seal = wanted && st.key.is_some();
    if let Some(key) = st.key.as_ref() {
        for store in stores {
            let dir = store_dir(profile_root, &store);
            let mut cookies = match CookieStore::load(&dir, key) {
                Ok(c) => c,
                Err(e) => {
                    // (Left as it is: perhaps the wallet's key was replaced.)
                    log::warn!("cookies: the sealed store of {dir:?} doesn't open: {e}");
                    continue;
                }
            };
            if st.seal {
                match cookies.take_in_chromium(&dir) {
                    Ok(0) => {}
                    Ok(n) => log::info!("cookies: sealed {n} of QtWebEngine's from {dir:?}"),
                    Err(e) => log::warn!("cookies: QtWebEngine's own in {dir:?} couldn't be taken in: {e}"),
                }
                if cookies.dirty() {
                    if let Err(e) = cookies.save(key) {
                        log::warn!("cookies: couldn't write {dir:?}'s sealed store: {e}");
                    }
                }
            }
            if st.seal || CookieStore::exists(&dir) {
                st.stores.insert(store, cookies);
            }
        }
    }
    log::info!("cookies: {}", if st.seal { "sealed, the key in KDE Wallet" } else { "kept by QtWebEngine, unsealed" });
    #[cfg(feature = "kweb")]
    kweb::set_storage_key(st.key.as_ref().map(|k| **k), st.seal);
    let seal = st.seal;
    *state() = Some(st);
    if seal {
        std::thread::Builder::new()
            .name("kite-cookies".into())
            .spawn(|| loop {
                std::thread::sleep(std::time::Duration::from_secs(3));
                save_all(false);
            })
            .ok();
    }
}

/// QtWebEngine's profiles keep cookies in memory only, Kite keeps them.
pub fn sealed() -> bool {
    state().as_ref().is_some_and(|s| s.seal)
}

/// Why sealing can't be done this run ("" when it can, or is off).
pub fn trouble() -> String {
    state().as_ref().map(|s| s.trouble.clone()).unwrap_or_default()
}

/// Writes the stores that changed. `exit`: the last time; with sealing off, the sealed
/// stores were given to QtWebEngine at start and go.
pub fn save_all(exit: bool) {
    let mut guard = state();
    let Some(st) = guard.as_mut() else { return };
    let Some(key) = st.key.as_ref() else { return };
    for (store, cookies) in st.stores.iter_mut() {
        if !st.seal {
            if exit {
                cookies.remove_file();
            }
        } else if cookies.dirty() {
            if let Err(e) = cookies.save(key) {
                log::warn!("cookies: couldn't write the sealed store {store:?}: {e}");
            }
        }
    }
}

/// A store's cookies go (Clear Browsing Data, a container cleared): at once here, as
/// QtWebEngine's own telling of it may come after Kite has gone. Without the key they go
/// with their file, or they would be back at the next start that has it.
pub fn clear(store: &str) {
    if let Some(s) = state().as_mut() {
        if let Some(c) = s.stores.get_mut(store) {
            c.clear();
        } else if s.key.is_none() && valid_store(store) {
            let _ = std::fs::remove_file(store_dir(&s.profile_root, store).join(kite_core::sealed::COOKIES_FILE));
        }
    }
    save_all(false);
}

pub fn remove_hosts(store: &str, hosts: &[String]) {
    if let Some(c) = state().as_mut().and_then(|s| s.stores.get_mut(store)) {
        c.remove_hosts(hosts);
    }
    save_all(false);
}

/// The same for these very domains, not what is under them.
pub fn remove_domains(store: &str, domains: &[String]) {
    if let Some(c) = state().as_mut().and_then(|s| s.stores.get_mut(store)) {
        c.remove_domains(domains);
    }
    save_all(false);
}

/// The lasting cookies a profile that isn't in use has, sealed or in QtWebEngine's own
/// database (which can't be read once QtWebEngine has it open), each as glue.cpp's
/// `cookieJson` has it.
pub fn cookies(store: &str) -> Vec<serde_json::Value> {
    let guard = state();
    let Some(st) = guard.as_ref().filter(|_| valid_store(store)) else { return vec![] };
    let dir = store_dir(&st.profile_root, store);
    kite_core::sealed::known(st.stores.get(store), (!st.seal).then_some(dir.as_path())).unwrap_or_else(|e| {
        log::warn!("cookies: those in {dir:?} couldn't be read: {e}");
        vec![]
    })
}

/// The same for glue.cpp, which asks as it is given a new profile (a JSON array).
#[no_mangle]
pub unsafe extern "C" fn kite_known_cookies(store: *const c_char) -> KiteBuf {
    crate::ffi::guard("kite_known_cookies", || {
        // SAFETY: `store` is null or a NUL-terminated string C++ keeps for the call.
        let store = unsafe { crate::ffi::owned_text(store) };
        KiteBuf::from_vec(serde_json::Value::Array(cookies(&store)).to_string().into_bytes())
    })
}

/// The cookies to give a QtWebEngine profile as it is made (a JSON array).
#[no_mangle]
pub unsafe extern "C" fn kite_sealed_cookies(store: *const c_char) -> KiteBuf {
    crate::ffi::guard("kite_sealed_cookies", || {
        // SAFETY: `store` is null or a NUL-terminated string C++ keeps for the call.
        unsafe {
            let store = crate::ffi::owned_text(store);
            let json = state().as_ref().and_then(|s| s.stores.get(store.as_str())).map(CookieStore::restore_json).unwrap_or_else(|| "[]".into());
            KiteBuf::from_vec(json.into_bytes())
        }
    })
}

#[no_mangle]
pub extern "C" fn kite_cookies_sealed() -> i32 {
    crate::ffi::guard("kite_cookies_sealed", || sealed() as i32)
}

/// A cookie of a QtWebEngine profile changed (glue.cpp `cookieJson`).
#[no_mangle]
pub unsafe extern "C" fn kite_sealed_cookie_event(store: *const c_char, json: *const c_char, removed: i32) {
    crate::ffi::guard("kite_sealed_cookie_event", || {
        // SAFETY: `store` is null or a NUL-terminated string C++ keeps for the call; `json` is
        // null or a NUL-terminated string C++ keeps for the call.
        unsafe {
            let store = crate::ffi::owned_text(store);
            if !valid_store(&store) {
                return;
            }
            let json = crate::ffi::owned_text(json);
            let mut guard = state();
            let Some(st) = guard.as_mut() else { return };
            if !st.seal {
                return;
            }
            let Some(key) = st.key.as_ref() else { return };
            if !st.stores.contains_key(store.as_str()) {
                let dir = store_dir(&st.profile_root, &store);
                match CookieStore::load(&dir, key) {
                    Ok(c) => {
                        st.stores.insert(store.to_string(), c);
                    }
                    Err(e) => {
                        log::warn!("cookies: the sealed store of {dir:?} doesn't open: {e}");
                        return;
                    }
                }
            }
            if let Some(c) = st.stores.get_mut(store.as_str()) {
                c.event(&json, removed != 0);
            }
        }
    })
}
