//! What lets someone be the user on sites, sealed on disk ("privacy.sealCookies").
//!
//! A copy of a profile (a backup, a synced folder, a disk taken out) would otherwise
//! hand over every logged-in account: cookies are what sites know a visitor by. Sealed
//! with a key kept in KDE Wallet, as Chrome on Linux keeps its own there ("Chrome Safe
//! Storage"), a copy of the files is of no use without the wallet. A program running
//! as the user can still ask the open wallet for the key, as it can of Chrome's.
//!
//! - The key: 32 random bytes, in the network wallet's folder "Kite", entry "Kite Safe
//!   Storage" (base64), made when first needed.
//! - A sealed file: [`MAGIC`], a 24-byte nonce, then XChaCha20-Poly1305 ciphertext of
//!   the contents, with the file's name as associated data (a file can't be passed off
//!   as another). kweb's Servo writes its cookie jar the same way (servo-net
//!   `sealed.rs`).
//! - QtWebEngine's cookies ([`CookieStore`]): kept in memory by QtWebEngine
//!   (NoPersistentCookies), told to Kite as they change, written sealed by Kite and
//!   given back to QtWebEngine at start.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{Key, XChaCha20Poly1305, XNonce};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

pub const MAGIC: &[u8] = b"KITESEAL1\n";
pub type SealKey = Zeroizing<[u8; 32]>;

const WALLET_FOLDER: &str = "Kite";
const WALLET_ENTRY: &str = "Kite Safe Storage";

/// The key from KDE Wallet; made and stored there when missing and `create`. None when
/// there is no wallet to keep it in. May block while KWallet asks for its password.
pub fn key_from_wallet(create: bool, patience: std::time::Duration) -> anyhow::Result<Option<SealKey>> {
    use base64::Engine as _;
    if !crate::kwallet::KWallet::available_within(patience) {
        return Ok(None);
    }
    let wallet = crate::kwallet::KWallet::open_folder(0, WALLET_FOLDER)?;
    if let Some(stored) = wallet.read_password(WALLET_ENTRY)? {
        let bytes = Zeroizing::new(base64::engine::general_purpose::STANDARD.decode(stored.trim())?);
        let key: [u8; 32] = bytes.as_slice().try_into().map_err(|_| anyhow::anyhow!("the key in KDE Wallet is not 32 bytes"))?;
        return Ok(Some(Zeroizing::new(key)));
    }
    if !create {
        return Ok(None);
    }
    let key = Zeroizing::new(crate::passwords::random::<32>());
    wallet.write_password(WALLET_ENTRY, &base64::engine::general_purpose::STANDARD.encode(key.as_ref()))?;
    Ok(Some(key))
}

pub fn seal(key: &[u8; 32], name: &str, plain: &[u8]) -> Vec<u8> {
    let nonce = crate::passwords::random::<24>();
    let ct = XChaCha20Poly1305::new(Key::from_slice(key))
        .encrypt(XNonce::from_slice(&nonce), Payload { msg: plain, aad: name.as_bytes() })
        .expect("encryption cannot fail");
    let mut out = Vec::with_capacity(MAGIC.len() + 24 + ct.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&nonce);
    out.extend(ct);
    out
}

pub fn open(key: &[u8; 32], name: &str, data: &[u8]) -> anyhow::Result<Zeroizing<Vec<u8>>> {
    let rest = data.strip_prefix(MAGIC).ok_or_else(|| anyhow::anyhow!("not a sealed file"))?;
    if rest.len() < 24 {
        anyhow::bail!("a sealed file cut short");
    }
    let (nonce, ct) = rest.split_at(24);
    XChaCha20Poly1305::new(Key::from_slice(key))
        .decrypt(XNonce::from_slice(nonce), Payload { msg: ct, aad: name.as_bytes() })
        .map(Zeroizing::new)
        .map_err(|_| anyhow::anyhow!("a sealed file that this key doesn't open"))
}

/// Writes atomically, readable by the user alone (`util::write_private`).
pub fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    crate::util::write_private(path, bytes)
}

/// The file QtWebEngine's sealed cookies are kept in, in its profile folder.
pub const COOKIES_FILE: &str = "Cookies.sealed";
/// A store the key didn't open, put aside.
pub const COOKIES_FILE_OLD: &str = "Cookies.sealed.old";
/// QtWebEngine's own cookie database, plain.
const CHROMIUM_COOKIES: [&str; 2] = ["Cookies", "Cookies-journal"];

/// One cookie as QtWebEngine tells it (glue.cpp `cookieJson`).
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Cookie {
    pub name: String,
    pub value: String,
    /// With a leading dot for a cookie of the domain and its subdomains; without, for
    /// the one host that set it.
    pub domain: String,
    pub path: String,
    pub secure: bool,
    #[serde(rename = "httpOnly")]
    pub http_only: bool,
    /// Unix seconds.
    #[serde(rename = "expirationDate")]
    pub expires: i64,
    #[serde(rename = "sameSite")]
    pub same_site: String,
}

/// (Without the value, which may be a login: a `{:?}` of a cookie, in a log or a panic
/// message, doesn't give it away.)
impl std::fmt::Debug for Cookie {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Cookie")
            .field("name", &self.name)
            .field("value", &"<redacted>")
            .field("domain", &self.domain)
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

impl Cookie {
    fn id(&self) -> (String, String, String) {
        (self.domain.clone(), self.path.clone(), self.name.clone())
    }

    /// What glue.cpp `cookieFromJson` takes to give it back to QtWebEngine: a host's
    /// own cookie goes without a domain, set from its host (a domain would widen it to
    /// the subdomains); over https if it is secure, as QtWebEngine's own default does.
    fn restore_json(&self) -> serde_json::Value {
        let host = self.domain.trim_start_matches('.');
        let scheme = if self.secure { "https" } else { "http" };
        let mut v = serde_json::json!({
            "name": self.name, "value": self.value, "path": self.path, "secure": self.secure,
            "httpOnly": self.http_only, "expirationDate": self.expires as f64, "sameSite": self.same_site,
            "url": format!("{scheme}://{host}/"),
        });
        if self.domain.starts_with('.') {
            v["domain"] = self.domain.clone().into();
        }
        v
    }
}

/// QtWebEngine's lasting cookies of one of its profiles, kept by Kite.
pub struct CookieStore {
    path: PathBuf,
    cookies: BTreeMap<(String, String, String), Cookie>,
    dirty: bool,
}

/// Deletes the cookies of these very domains (`under`: and of the names under them) from
/// QtWebEngine's own database in its profile folder `dir`, if there is one. Not while
/// QtWebEngine has that profile open.
pub fn forget_in_chromium(dir: &Path, domains: &[String], under: bool) -> anyhow::Result<()> {
    let path = dir.join(CHROMIUM_COOKIES[0]);
    if !path.exists() {
        return Ok(());
    }
    let db = rusqlite::Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    for d in domains {
        let what = if under { "substr(host_key, -length(?2)) = ?2" } else { "host_key = ?2" };
        db.execute(&format!("DELETE FROM cookies WHERE host_key = ?1 OR {what}"), [d, &format!(".{d}")])?;
    }
    Ok(())
}

/// The same for one cookie, by its domain (with its leading dot, if it has one), path and name.
pub fn forget_one_in_chromium(dir: &Path, domain: &str, path: &str, name: &str) -> anyhow::Result<()> {
    let db_path = dir.join(CHROMIUM_COOKIES[0]);
    if !db_path.exists() {
        return Ok(());
    }
    let db = rusqlite::Connection::open_with_flags(&db_path, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    db.execute("DELETE FROM cookies WHERE host_key = ?1 AND path = ?2 AND name = ?3", [domain, path, name])?;
    Ok(())
}

/// The lasting cookies in QtWebEngine's own plain database of its profile folder `dir`.
fn in_chromium(dir: &Path) -> anyhow::Result<Vec<Cookie>> {
    let db_path = dir.join(CHROMIUM_COOKIES[0]);
    if !db_path.exists() {
        return Ok(vec![]);
    }
    let db = rusqlite::Connection::open_with_flags(&db_path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut q =
        db.prepare("SELECT host_key, name, value, length(encrypted_value), path, expires_utc, is_secure, is_httponly, is_persistent, samesite FROM cookies")?;
    let rows = q.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, Option<i64>>(3)?.unwrap_or(0),
            r.get::<_, String>(4)?,
            r.get::<_, i64>(5)?,
            r.get::<_, i64>(6)?,
            r.get::<_, i64>(7)?,
            r.get::<_, i64>(8)?,
            r.get::<_, i64>(9)?,
        ))
    })?;
    let t = now();
    let mut out = vec![];
    for row in rows.flatten() {
        let (domain, name, value, encrypted, path, expires_utc, secure, http_only, persistent, same_site) = row;
        // (Chromium counts microseconds from 1601.)
        let expires = expires_utc / 1_000_000 - 11_644_473_600;
        if persistent == 0 || expires <= t || (value.is_empty() && encrypted > 0) {
            continue;
        }
        let same_site = match same_site {
            0 => "no_restriction",
            1 => "lax",
            2 => "strict",
            _ => "unspecified",
        }
        .to_owned();
        out.push(Cookie { name, value, domain, path, secure: secure != 0, http_only: http_only != 0, expires, same_site });
    }
    Ok(out)
}

/// The cookies a profile of QtWebEngine starts with, each as glue.cpp's `cookieJson` has it:
/// the sealed ones, and those of its own database in `dir`, where it keeps them itself (it
/// sends them to sites, but tells no one that they are there).
pub fn known(sealed: Option<&CookieStore>, dir: Option<&Path>) -> anyhow::Result<Vec<serde_json::Value>> {
    let mut all: BTreeMap<_, _> = dir.map(in_chromium).transpose()?.into_iter().flatten().map(|c| (c.id(), c)).collect();
    let t = now();
    all.extend(sealed.into_iter().flat_map(|s| &s.cookies).filter(|(_, c)| c.expires > t).map(|(id, c)| (id.clone(), c.clone())));
    let of = |c: &Cookie| {
        let mut v = serde_json::to_value(c).unwrap_or_default();
        v["session"] = false.into();
        v
    };
    Ok(all.values().map(of).collect())
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

impl CookieStore {
    /// The sealed store in QtWebEngine's profile folder `dir`. An empty one when there is
    /// none; an error when there is one this key doesn't open (it is then left alone).
    pub fn load(dir: &Path, key: &[u8; 32]) -> anyhow::Result<Self> {
        let path = dir.join(COOKIES_FILE);
        let mut store = CookieStore { path, cookies: BTreeMap::new(), dirty: false };
        match std::fs::read(&store.path) {
            Ok(data) => {
                let plain = open(key, COOKIES_FILE, &data)?;
                let list: Vec<Cookie> = serde_json::from_slice(&plain)?;
                let t = now();
                for c in list.into_iter().filter(|c| c.expires > t) {
                    store.cookies.insert(c.id(), c);
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        Ok(store)
    }

    /// The same, but a store the key doesn't open (KDE Wallet has another one by now, or
    /// the file is damaged) is put aside for an empty one: true then. Left where it is, it
    /// would keep any new cookies from being kept, at every start.
    pub fn load_or_put_aside(dir: &Path, key: &[u8; 32]) -> anyhow::Result<(Self, bool)> {
        let error = match Self::load(dir, key) {
            Ok(store) => return Ok((store, false)),
            Err(e) => e,
        };
        // (One that can't be read at all may be there again the next time.)
        if error.is::<std::io::Error>() {
            return Err(error);
        }
        log::warn!("cookies: the sealed store in {dir:?} doesn't open ({error}): put aside");
        std::fs::rename(dir.join(COOKIES_FILE), dir.join(COOKIES_FILE_OLD))?;
        Ok((Self::load(dir, key)?, true))
    }

    /// Deletes a store and one put aside, without opening them.
    pub fn remove_files(dir: &Path) {
        for name in [COOKIES_FILE, COOKIES_FILE_OLD] {
            let _ = std::fs::remove_file(dir.join(name));
        }
    }

    pub fn exists(dir: &Path) -> bool {
        dir.join(COOKIES_FILE).exists()
    }

    pub fn len(&self) -> usize {
        self.cookies.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cookies.is_empty()
    }

    /// Takes in QtWebEngine's own plain cookie database of `dir`, if there is one, and
    /// deletes it. Of a cookie in both, the database's counts: it was set since, while
    /// QtWebEngine kept them itself. How many were taken in.
    pub fn take_in_chromium(&mut self, dir: &Path) -> anyhow::Result<usize> {
        let cookies = in_chromium(dir)?;
        let n = cookies.len();
        for c in cookies {
            self.add(c);
        }
        for name in CHROMIUM_COOKIES {
            let _ = std::fs::remove_file(dir.join(name));
        }
        Ok(n)
    }

    fn add(&mut self, c: Cookie) {
        self.cookies.insert(c.id(), c);
        self.dirty = true;
    }

    /// A change QtWebEngine told of (`cookieJson`). Cookies for the session only are not
    /// kept, as QtWebEngine doesn't keep them either.
    pub fn event(&mut self, json: &str, removed: bool) {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else { return };
        let session = v["session"].as_bool().unwrap_or(false);
        let Ok(mut c) = serde_json::from_value::<Cookie>(serde_json::json!({
            "name": v["name"], "value": v["value"], "domain": v["domain"], "path": v["path"],
            "secure": v["secure"], "httpOnly": v["httpOnly"],
            "expirationDate": v["expirationDate"].as_f64().unwrap_or(0.0) as i64, "sameSite": v["sameSite"],
        })) else {
            return;
        };
        if c.path.is_empty() {
            c.path = "/".into();
        }
        if removed || session || c.expires <= now() {
            if self.cookies.remove(&c.id()).is_some() {
                self.dirty = true;
            }
        } else if self.cookies.get(&c.id()) != Some(&c) {
            self.add(c);
        }
    }

    /// What to give QtWebEngine at start (a JSON array for glue.cpp).
    pub fn restore_json(&self) -> String {
        let t = now();
        serde_json::Value::Array(self.cookies.values().filter(|c| c.expires > t).map(Cookie::restore_json).collect()).to_string()
    }

    pub fn clear(&mut self) {
        if !self.cookies.is_empty() {
            self.cookies.clear();
            self.dirty = true;
        }
    }

    /// One cookie goes: that of this domain (with its leading dot, if it has one), path and name.
    pub fn remove_one(&mut self, domain: &str, path: &str, name: &str) {
        self.dirty |= self.cookies.remove(&(domain.to_owned(), path.to_owned(), name.to_owned())).is_some();
    }

    /// The cookies of these hosts and their subdomains go.
    pub fn remove_hosts(&mut self, hosts: &[String]) {
        let before = self.cookies.len();
        self.cookies.retain(|_, c| {
            let d = c.domain.trim_start_matches('.');
            !hosts.iter().any(|h| d == h || d.ends_with(&format!(".{h}")))
        });
        self.dirty |= self.cookies.len() != before;
    }

    /// Those of these very domains go (a leading dot or not), none of names under them.
    pub fn remove_domains(&mut self, domains: &[String]) {
        let before = self.cookies.len();
        self.cookies.retain(|_, c| !domains.iter().any(|d| d == c.domain.trim_start_matches('.')));
        self.dirty |= self.cookies.len() != before;
    }

    pub fn dirty(&self) -> bool {
        self.dirty
    }

    pub fn save(&mut self, key: &[u8; 32]) -> anyhow::Result<()> {
        self.to_write(key)?.write().inspect_err(|_| self.not_written())
    }

    /// What `save` writes, sealed: to be written where that holds nothing up. The store
    /// counts as saved, unless it is told `not_written`.
    pub fn to_write(&mut self, key: &[u8; 32]) -> anyhow::Result<ToWrite> {
        let t = now();
        let list: Vec<&Cookie> = self.cookies.values().filter(|c| c.expires > t).collect();
        let plain = Zeroizing::new(serde_json::to_vec(&list)?);
        self.dirty = false;
        Ok(ToWrite { path: self.path.clone(), bytes: seal(key, COOKIES_FILE, &plain) })
    }

    pub fn not_written(&mut self) {
        self.dirty = true;
    }

    /// The sealed file goes (sealing turned off: QtWebEngine keeps them itself again).
    pub fn remove_file(&self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// A store as it goes to disk.
pub struct ToWrite {
    path: PathBuf,
    bytes: Vec<u8>,
}

impl ToWrite {
    pub fn write(&self) -> anyhow::Result<()> {
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        Ok(write_private(&self.path, &self.bytes)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_store_another_key_sealed_is_put_aside() {
        let dir = tempfile::tempdir().unwrap();
        let (mut s, aside) = CookieStore::load_or_put_aside(dir.path(), &[1u8; 32]).unwrap();
        assert!(!aside, "none there yet");
        s.event(&cookie_json("a", "a.example", now() + 1000, false), false);
        s.save(&[1u8; 32]).unwrap();
        assert!(!CookieStore::load_or_put_aside(dir.path(), &[1u8; 32]).unwrap().1);
        // The wallet has another key: it starts empty, and keeps what comes.
        let (mut s, aside) = CookieStore::load_or_put_aside(dir.path(), &[2u8; 32]).unwrap();
        assert!(aside && s.is_empty() && dir.path().join(COOKIES_FILE_OLD).exists());
        s.event(&cookie_json("b", "b.example", now() + 1000, false), false);
        s.save(&[2u8; 32]).unwrap();
        let (s, aside) = CookieStore::load_or_put_aside(dir.path(), &[2u8; 32]).unwrap();
        assert_eq!((s.len(), aside), (1, false));
        CookieStore::remove_files(dir.path());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn a_store_that_couldnt_be_written_is_written_again() {
        let dir = tempfile::tempdir().unwrap();
        let blocked = dir.path().join("file");
        std::fs::write(&blocked, "").unwrap();
        let mut s = CookieStore::load(dir.path(), &[1u8; 32]).unwrap();
        s.event(&cookie_json("a", "a.example", now() + 1000, false), false);
        // (A folder whose name a file has.)
        s.path = blocked.join("x").join(COOKIES_FILE);
        assert!(s.save(&[1u8; 32]).is_err() && s.dirty());
        s.path = dir.path().join(COOKIES_FILE);
        assert!(s.save(&[1u8; 32]).is_ok() && !s.dirty());
    }

    #[test]
    fn sealed_files_open_with_their_key_and_name_only() {
        let key = [7u8; 32];
        let data = seal(&key, "a", b"secret");
        assert!(!data.windows(6).any(|w| w == b"secret"));
        assert_eq!(&**open(&key, "a", &data).unwrap(), b"secret");
        assert!(open(&[8u8; 32], "a", &data).is_err());
        assert!(open(&key, "b", &data).is_err());
    }

    fn cookie_json(name: &str, domain: &str, expires: i64, session: bool) -> String {
        serde_json::json!({"name": name, "value": "v", "domain": domain, "path": "/", "secure": true, "httpOnly": true,
            "session": session, "expirationDate": expires as f64, "sameSite": "lax"})
        .to_string()
    }

    #[test]
    fn store_keeps_lasting_cookies_sealed() {
        let dir = tempfile::tempdir().unwrap();
        let key = [3u8; 32];
        let later = now() + 3600;
        let mut s = CookieStore::load(dir.path(), &key).unwrap();
        s.event(&cookie_json("SID", ".google.com", later, false), false);
        s.event(&cookie_json("host", "accounts.google.com", later, false), false);
        s.event(&cookie_json("sess", ".google.com", 0, true), false);
        s.event(&cookie_json("old", ".google.com", now() - 10, false), false);
        assert_eq!(s.len(), 2);
        s.save(&key).unwrap();
        let raw = std::fs::read(dir.path().join(COOKIES_FILE)).unwrap();
        assert!(!raw.windows(3).any(|w| w == b"SID"));
        let s = CookieStore::load(dir.path(), &key).unwrap();
        assert_eq!(s.len(), 2);
        let back: Vec<serde_json::Value> = serde_json::from_str(&s.restore_json()).unwrap();
        let host = back.iter().find(|c| c["name"] == "host").unwrap();
        assert!(host.get("domain").is_none() && host["url"] == "https://accounts.google.com/");
        let sid = back.iter().find(|c| c["name"] == "SID").unwrap();
        assert_eq!(sid["domain"], ".google.com");
        assert!(CookieStore::load(dir.path(), &[4u8; 32]).is_err());
    }

    /// An extension's "forget this site": the very domains, in both of the places a
    /// container that isn't open has its cookies in.
    #[test]
    fn the_cookies_of_a_domain_go_alone() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = CookieStore::load(dir.path(), &[1u8; 32]).unwrap();
        let hosts = [".a.example", "a.example", "www.a.example", "b.example"];
        for (n, d) in hosts.iter().enumerate() {
            s.event(&cookie_json(&format!("c{n}"), d, now() + 3600, false), false);
        }
        s.remove_domains(&["a.example".into()]);
        let mut left: Vec<String> = known(Some(&s), None).unwrap().iter().map(|c| c["domain"].as_str().unwrap().to_owned()).collect();
        left.sort();
        assert_eq!(left, ["b.example", "www.a.example"]);
        assert!(s.dirty());

        // (No database: nothing to do.)
        forget_in_chromium(dir.path(), &["a.example".into()], false).unwrap();
        let db = rusqlite::Connection::open(dir.path().join(CHROMIUM_COOKIES[0])).unwrap();
        db.execute("CREATE TABLE cookies(host_key TEXT)", []).unwrap();
        for d in hosts {
            db.execute("INSERT INTO cookies VALUES (?1)", [d]).unwrap();
        }
        forget_in_chromium(dir.path(), &["a.example".into()], false).unwrap();
        let left: i64 = db.query_row("SELECT count(*) FROM cookies WHERE host_key IN ('b.example', 'www.a.example')", [], |r| r.get(0)).unwrap();
        let all: i64 = db.query_row("SELECT count(*) FROM cookies", [], |r| r.get(0)).unwrap();
        assert_eq!((left, all), (2, 2));
    }

    #[test]
    fn removals_and_hosts() {
        let dir = tempfile::tempdir().unwrap();
        let key = [1u8; 32];
        let later = now() + 3600;
        let mut s = CookieStore::load(dir.path(), &key).unwrap();
        s.event(&cookie_json("a", ".example.com", later, false), false);
        s.event(&cookie_json("b", "www.example.com", later, false), false);
        s.event(&cookie_json("c", ".other.org", later, false), false);
        s.event(&cookie_json("a", ".example.com", later, false), true);
        assert_eq!(s.len(), 2);
        s.remove_one("example.com", "/", "b");
        assert_eq!(s.len(), 2);
        s.remove_hosts(&["example.com".into()]);
        assert_eq!(s.len(), 1);
    }

    #[test]
    fn takes_in_chromiums_database() {
        let dir = tempfile::tempdir().unwrap();
        let db = rusqlite::Connection::open(dir.path().join("Cookies")).unwrap();
        db.execute_batch("CREATE TABLE cookies (host_key TEXT, name TEXT, value TEXT, encrypted_value BLOB, path TEXT, expires_utc INTEGER, is_secure INTEGER, is_httponly INTEGER, is_persistent INTEGER, samesite INTEGER)").unwrap();
        let chromium = |unix: i64| (unix + 11_644_473_600) * 1_000_000;
        db.execute("INSERT INTO cookies VALUES ('.youtube.com', 'LOGIN', 'x', x'', '/', ?1, 1, 1, 1, 0)", [chromium(now() + 3600)]).unwrap();
        db.execute("INSERT INTO cookies VALUES ('.youtube.com', 'S', 'x', x'', '/', 0, 1, 1, 0, 1)", []).unwrap();
        db.execute("INSERT INTO cookies VALUES ('.youtube.com', 'QUIET', 'x', x'', '/', ?1, 1, 1, 1, -1)", [chromium(now() + 3600)]).unwrap();
        db.execute("INSERT INTO cookies VALUES ('.youtube.com', 'OLD', 'x', x'', '/', ?1, 1, 1, 1, 1)", [chromium(now() - 5)]).unwrap();
        db.execute("INSERT INTO cookies VALUES ('.youtube.com', 'GONE', 'x', x'', '/', ?1, 1, 1, 1, 1)", [chromium(now() + 3600)]).unwrap();
        drop(db);
        // (Of another domain, and then this one's.)
        forget_one_in_chromium(dir.path(), "youtube.com", "/", "LOGIN").unwrap();
        forget_one_in_chromium(dir.path(), ".youtube.com", "/", "GONE").unwrap();
        let key = [2u8; 32];
        let mut s = CookieStore::load(dir.path(), &key).unwrap();
        assert_eq!(s.take_in_chromium(dir.path()).unwrap(), 2);
        assert!(!dir.path().join("Cookies").exists());
        let back: Vec<serde_json::Value> = serde_json::from_str(&s.restore_json()).unwrap();
        let same_site = |name: &str| back.iter().find(|c| c["name"] == name).unwrap()["sameSite"].clone();
        assert_eq!(same_site("LOGIN"), "no_restriction");
        assert_eq!(same_site("QUIET"), "unspecified");
    }
}
