//! KWallet client over D-Bus (kwalletd6, falling back to kwalletd5).
//!
//! Uses the same layout as Falkon's KDE Frameworks Integration plugin so both
//! browsers share saved logins: network wallet, folder `FalkonPasswords`,
//! one map entry per login keyed by a UUID with the fields
//! `host`, `username`, `password`, `updated`, `data`.

use std::collections::{BTreeMap, HashMap};
use std::time::{Duration, Instant};
use zbus::{Connection, OwnedVariant};

pub const FOLDER: &str = "FalkonPasswords";
const APP_ID: &str = "Kite";
/// How long the wallet's service may take to say whether it is there: as long as Qt's
/// programs wait. (Nobody is asked anything for that, unlike for opening it.) Without a
/// limit it is the bus's, two minutes for each service: one that is started for the
/// question and hangs, or ends without a word, is waited for that long.
pub const ANSWER_WAIT: Duration = Duration::from_secs(25);
/// How long an open wallet may take to answer.
const OPEN_ANSWER_WAIT: Duration = Duration::from_secs(10);
const SERVICES: [(&str, &str); 2] = [("org.kde.kwalletd6", "/modules/kwalletd6"), ("org.kde.kwalletd5", "/modules/kwalletd5")];

// ---- QDataStream encoding of QMap<QString, QString> -------------------------

fn put_qstring(out: &mut Vec<u8>, s: &str) {
    let utf16: Vec<u16> = s.encode_utf16().collect();
    out.extend(((utf16.len() * 2) as u32).to_be_bytes());
    for u in utf16 {
        out.extend(u.to_be_bytes());
    }
}

fn get_qstring(b: &[u8], pos: &mut usize) -> anyhow::Result<String> {
    let len = u32::from_be_bytes(b.get(*pos..*pos + 4).ok_or_else(|| anyhow::anyhow!("truncated"))?.try_into()?);
    *pos += 4;
    if len == 0xFFFF_FFFF {
        return Ok(String::new()); // null QString
    }
    let bytes = b.get(*pos..*pos + len as usize).ok_or_else(|| anyhow::anyhow!("truncated"))?;
    *pos += len as usize;
    let units: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
    Ok(String::from_utf16_lossy(&units))
}

pub fn encode_map(map: &BTreeMap<String, String>) -> Vec<u8> {
    let mut out = (map.len() as u32).to_be_bytes().to_vec();
    for (k, v) in map {
        put_qstring(&mut out, k);
        put_qstring(&mut out, v);
    }
    out
}

pub fn decode_map(b: &[u8]) -> anyhow::Result<BTreeMap<String, String>> {
    let mut pos = 0;
    let n = u32::from_be_bytes(b.get(0..4).ok_or_else(|| anyhow::anyhow!("truncated"))?.try_into()?);
    pos += 4;
    let mut m = BTreeMap::new();
    for _ in 0..n {
        let k = get_qstring(b, &mut pos)?;
        let v = get_qstring(b, &mut pos)?;
        m.insert(k, v);
    }
    Ok(m)
}

// ---- client -----------------------------------------------------------------

/// The bus the wallet is looked for on: the session's. For tests, so a test Kite never
/// reaches the real wallet: `KITE_TEST_WALLET=none`, no wallet at all;
/// `KITE_TEST_WALLET_BUS=<address>`, a stand-in's on a private bus (the rest of Kite
/// stays on the session's).
fn bus() -> anyhow::Result<Connection> {
    if std::env::var("KITE_TEST_WALLET").is_ok_and(|v| v == "none") {
        anyhow::bail!("no wallet (KITE_TEST_WALLET=none)");
    }
    if let Ok(address) = std::env::var("KITE_TEST_WALLET_BUS") {
        return Ok(zbus::block_on(zbus::connection::Builder::address(address.as_str()).build())?);
    }
    // (Opening the wallet asks the user for its password: that may take its time.)
    const PASSWORD_WAIT: Duration = Duration::from_secs(60 * 60);
    Ok(zbus::block_on(kite_bus::connect(kite_bus::Bus::Session, |builder| builder.method_timeout(PASSWORD_WAIT)))?)
}

/// Asks the wallet's service, and waits for as long as that takes.
fn ask(conn: &Connection, (service, path): (&str, &str), method: &str, body: &(impl serde::Serialize + zbus::DynamicType)) -> zbus::Result<zbus::Message> {
    zbus::block_on(conn.call_method(Some(service), path, Some("org.kde.KWallet"), method, body))
}

pub struct KWallet {
    conn: Connection,
    service: &'static str,
    path: &'static str,
    handle: i32,
    folder: &'static str,
}

impl KWallet {
    /// Is a KWallet daemon available and enabled?
    pub fn available() -> bool {
        Self::available_within(ANSWER_WAIT)
    }

    /// The same, known after `time` at the latest: a wallet that hasn't answered by then
    /// counts as none.
    pub fn available_within(time: Duration) -> bool {
        let Ok(conn) = bus() else { return false };
        let until = Instant::now() + time;
        for (service, path) in SERVICES {
            let question = conn.call_method(Some(service), path, Some("org.kde.KWallet"), "isEnabled", &());
            match zbus::block_on(kite_bus::within(until.saturating_duration_since(Instant::now()), question)) {
                Some(Ok(answer)) if answer.body().deserialize::<bool>().unwrap_or(false) => return true,
                Some(_) => {}
                None => {
                    log::warn!("KDE Wallet: {service} didn't answer within {time:?}");
                    return false;
                }
            }
        }
        false
    }

    /// Open the network wallet. May block while KWallet asks for the wallet
    /// password, so call it off the UI thread.
    pub fn open(window_id: i64) -> anyhow::Result<Self> {
        Self::open_folder(window_id, FOLDER)
    }

    /// Open the network wallet on another folder (created when missing).
    pub fn open_folder(window_id: i64, folder: &'static str) -> anyhow::Result<Self> {
        let conn = bus()?;
        let mut last_err = anyhow::anyhow!("KWallet is not available");
        for (service, path) in SERVICES {
            let wallet: String = match ask(&conn, (service, path), "networkWallet", &()) {
                Ok(m) => m.body().deserialize()?,
                Err(e) => {
                    last_err = e.into();
                    continue;
                }
            };
            let handle: i32 = ask(&conn, (service, path), "open", &(wallet.as_str(), window_id, APP_ID))?.body().deserialize()?;
            if handle < 0 {
                anyhow::bail!("the wallet could not be opened (access denied or cancelled)");
            }
            let w = KWallet { conn, service, path, handle, folder };
            if !w.call::<bool>("hasFolder", &(handle, folder, APP_ID))? {
                w.call::<bool>("createFolder", &(handle, folder, APP_ID))?;
            }
            return Ok(w);
        }
        Err(last_err)
    }

    /// Asks the open wallet. Nobody has to be asked for that any more, so the answer is
    /// waited for only so long: the interface's thread asks, too.
    fn call<R: for<'d> serde::Deserialize<'d> + zbus::Type>(&self, method: &str, body: &(impl serde::Serialize + zbus::DynamicType)) -> anyhow::Result<R> {
        let question = self.conn.call_method(Some(self.service), self.path, Some("org.kde.KWallet"), method, body);
        match zbus::block_on(kite_bus::within(OPEN_ANSWER_WAIT, question)) {
            Some(answer) => Ok(answer?.body().deserialize()?),
            None => anyhow::bail!("KDE Wallet didn't answer"),
        }
    }

    pub fn has_entry(&self, key: &str) -> anyhow::Result<bool> {
        self.call("hasEntry", &(self.handle, self.folder, key, APP_ID))
    }

    /// All entries of the folder: key -> field map.
    pub fn entries(&self) -> anyhow::Result<Vec<(String, BTreeMap<String, String>)>> {
        let list: HashMap<String, OwnedVariant> = self.call("mapList", &(self.handle, self.folder, APP_ID))?;
        let mut out = vec![];
        for (key, v) in list {
            // (Wiped once read: an entry holds a password.)
            let bytes = match Vec::<u8>::try_from(v) {
                Ok(b) => zeroize::Zeroizing::new(b),
                Err(_) => continue,
            };
            if let Ok(map) = decode_map(&bytes) {
                out.push((key, map));
            }
        }
        out.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(out)
    }

    pub fn write(&self, key: &str, map: &BTreeMap<String, String>) -> anyhow::Result<()> {
        // (The encoded entry holds a password: wiped once sent.)
        let bytes = zeroize::Zeroizing::new(encode_map(map));
        let rc: i32 = self.call("writeMap", &(self.handle, self.folder, key, bytes.as_slice(), APP_ID))?;
        if rc != 0 {
            anyhow::bail!("KWallet refused to store the entry ({rc})");
        }
        Ok(())
    }

    /// A password entry of the folder; None when there is none.
    pub fn read_password(&self, key: &str) -> anyhow::Result<Option<String>> {
        if !self.has_entry(key)? {
            return Ok(None);
        }
        Ok(Some(self.call::<String>("readPassword", &(self.handle, self.folder, key, APP_ID))?))
    }

    pub fn write_password(&self, key: &str, value: &str) -> anyhow::Result<()> {
        let rc: i32 = self.call("writePassword", &(self.handle, self.folder, key, value, APP_ID))?;
        if rc != 0 {
            anyhow::bail!("KWallet refused to store the entry ({rc})");
        }
        Ok(())
    }

    /// Removes an entry. One that is gone already is fine.
    pub fn remove(&self, key: &str) -> anyhow::Result<()> {
        match self.call::<i32>("removeEntry", &(self.handle, self.folder, key, APP_ID))? {
            0 => Ok(()),
            // (-1: the wallet isn't open any more. Others: this entry couldn't be removed.)
            rc if rc != -1 && !self.has_entry(key)? => Ok(()),
            rc => anyhow::bail!("KWallet refused to remove the entry ({rc})"),
        }
    }
}

impl Drop for KWallet {
    fn drop(&mut self) {
        let _ = self.call::<i32>("close", &(self.handle, false, APP_ID));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn qdatastream_map_roundtrip() {
        let mut m = BTreeMap::new();
        m.insert("host".to_string(), "kde.org".to_string());
        m.insert("password".to_string(), "pä$$ 🔑".to_string());
        m.insert("data".to_string(), String::new());
        let b = encode_map(&m);
        // QDataStream: count, then (len-prefixed UTF-16BE) pairs
        assert_eq!(&b[..4], &[0, 0, 0, 3]);
        assert_eq!(decode_map(&b).unwrap(), m);
        // null QString values decode as empty
        let mut raw = vec![0, 0, 0, 1];
        put_qstring(&mut raw, "k");
        raw.extend([0xFF, 0xFF, 0xFF, 0xFF]);
        assert_eq!(decode_map(&raw).unwrap()["k"], "");
    }
}
