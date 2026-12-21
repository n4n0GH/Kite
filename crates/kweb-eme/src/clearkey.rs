//! A Clear Key session, as Firefox's has it: `generateRequest` asks for the keys its init data
//! names, `update` gives them, `close` ends it. Its keys go to the key store of its `MediaKeys`
//! (`keys`), where the pipelines that play with those find them.

use crate::initdata;
use crate::{Key, KeyId};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// No request yet.
    New,
    /// Asked for keys, or has them.
    Active,
    Closed,
}

/// Why a step is refused: the DOMException or TypeError to reject with, and Firefox's words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    TypeError(&'static str),
    InvalidState(&'static str),
    NotSupported(&'static str),
    InvalidAccess(&'static str),
}

/// A key's status, as `keyStatuses` gives it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyStatus {
    Usable,
    Released,
}

impl KeyStatus {
    pub fn name(self) -> &'static str {
        match self {
            Self::Usable => "usable",
            Self::Released => "released",
        }
    }
}

pub struct Session {
    pub id: String,
    pub state: State,
    media_keys: u64,
    keys: Vec<(KeyId, KeyStatus)>,
}

/// Sessions are numbered as Firefox's are: "1", "2", … in this process.
static NEXT_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

impl Session {
    /// A session of the `MediaKeys` with this number in the key store.
    pub fn new(media_keys: u64) -> Self {
        Self { id: String::new(), state: State::New, media_keys, keys: Vec::new() }
    }

    /// `generateRequest`: the license request message to send to the page.
    pub fn generate_request(&mut self, kind: &str, data: &[u8]) -> Result<Vec<u8>, Refusal> {
        if self.state != State::New {
            return Err(Refusal::InvalidState("Session is already initialized in MediaKeySession.generateRequest()"));
        }
        let ids = initdata::key_ids(kind, data).map_err(|refusal| match refusal {
            initdata::Refusal::Empty => Refusal::TypeError("Empty initData passed to MediaKeySession.generateRequest()"),
            initdata::Refusal::Malformed => Refusal::TypeError("initData sanitization failed in MediaKeySession.generateRequest()"),
            initdata::Refusal::UnknownType => Refusal::NotSupported("Unsupported initDataType passed to MediaKeySession.generateRequest()"),
        })?;
        self.id = NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed).to_string();
        self.state = State::Active;
        Ok(initdata::license_request(&ids))
    }

    /// `update`: the license's keys taken; the key statuses after it.
    pub fn update(&mut self, response: &[u8]) -> Result<&[(KeyId, KeyStatus)], Refusal> {
        match self.state {
            State::New => return Err(Refusal::InvalidState("MediaKeySession.Update() called before sessionId set by CDM")),
            State::Closed => return Err(Refusal::InvalidState("Session is closed or was not properly initialized")),
            State::Active => {}
        }
        if response.is_empty() {
            return Err(Refusal::TypeError("Empty response buffer passed to MediaKeySession.update()"));
        }
        let keys: Vec<(KeyId, Key)> = initdata::license_keys(response).ok_or(Refusal::TypeError(""))?;
        for (id, key) in &keys {
            crate::keys::add(self.media_keys, &self.id, *id, *key);
            match self.keys.iter_mut().find(|(known, _)| known == id) {
                Some(known) => known.1 = KeyStatus::Usable,
                None => self.keys.push((*id, KeyStatus::Usable)),
            }
        }
        Ok(&self.keys)
    }

    /// `remove`: there is nothing kept to remove of a temporary session.
    pub fn remove(&self) -> Result<(), Refusal> {
        match self.state {
            State::New => Err(Refusal::InvalidState("MediaKeySession.remove() called before sessionId set by CDM")),
            State::Closed => Err(Refusal::InvalidState("Session is closed or was not properly initialized")),
            State::Active => Err(Refusal::InvalidAccess("Calling MediaKeySession.remove() on non-persistent session")),
        }
    }

    /// `close`, or the `MediaKeys` gone: its keys are no more.
    pub fn close(&mut self) {
        if self.state == State::Active {
            crate::keys::remove_session(self.media_keys, &self.id);
        }
        self.keys.clear();
        self.state = State::Closed;
    }

    pub fn key_statuses(&self) -> &[(KeyId, KeyStatus)] {
        &self.keys
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session() {
        let media_keys = crate::keys::new_media_keys();
        let mut session = Session::new(media_keys);
        assert_eq!(session.update(b"{}").err(), Some(Refusal::InvalidState("MediaKeySession.Update() called before sessionId set by CDM")));
        let message = session.generate_request("keyids", br#"{"kids":["AQIDBAUGBwgJCgsMDQ4PEA"]}"#).unwrap();
        assert_eq!(message, br#"{"kids":["AQIDBAUGBwgJCgsMDQ4PEA"],"type":"temporary"}"#);
        assert!(!session.id.is_empty());
        assert!(session.generate_request("keyids", b"{}").is_err());
        assert_eq!(session.update(b"not json").err(), Some(Refusal::TypeError("")));
        let statuses = session.update(br#"{"keys":[{"kty":"oct","k":"oKGio6SlpqeoqaqrrK2urw","kid":"AQIDBAUGBwgJCgsMDQ4PEA"}]}"#).unwrap();
        assert_eq!(statuses, &[([1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16], KeyStatus::Usable)]);
        let id = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16];
        assert!(crate::keys::find(media_keys, &id).is_some());
        assert_eq!(session.remove(), Err(Refusal::InvalidAccess("Calling MediaKeySession.remove() on non-persistent session")));
        session.close();
        assert!(crate::keys::find(media_keys, &id).is_none());
        assert!(session.key_statuses().is_empty());
    }
}
