//! The keys that sessions made usable, by the `MediaKeys` they are of, for the pipelines that
//! play with those: a decryptor finds its sample's key here, or waits for it.

use std::collections::HashMap;
use std::sync::{Condvar, LazyLock, Mutex};
use std::time::Duration;

use crate::{Key, KeyId};

#[derive(Default)]
struct Store {
    next: u64,
    /// By `MediaKeys`: each key with the session that gave it.
    keys: HashMap<u64, Vec<(String, KeyId, Key)>>,
    /// Which pipelines play with which `MediaKeys`: by the player's number.
    players: HashMap<u64, u64>,
    /// What a player does when its decryptor waits for a key.
    waiting: HashMap<u64, std::sync::Arc<dyn Fn() + Send + Sync>>,
    /// Players that said so, until a key comes: once for all their decryptors, as Firefox.
    told: std::collections::HashSet<u64>,
}

static STORE: LazyLock<(Mutex<Store>, Condvar)> = LazyLock::new(Default::default);

fn store() -> std::sync::MutexGuard<'static, Store> {
    STORE.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// A number for new `MediaKeys`.
pub fn new_media_keys() -> u64 {
    let mut store = store();
    store.next += 1;
    store.next
}

pub fn add(media_keys: u64, session: &str, id: KeyId, key: Key) {
    let mut store = store();
    let keys = store.keys.entry(media_keys).or_default();
    keys.retain(|(from, known, _)| !(from == session && *known == id));
    keys.push((session.to_owned(), id, key));
    let players: Vec<u64> = store.players.iter().filter(|(_, keys)| **keys == media_keys).map(|(player, _)| *player).collect();
    for player in players {
        store.told.remove(&player);
    }
    drop(store);
    STORE.1.notify_all();
}

pub fn remove_session(media_keys: u64, session: &str) {
    if let Some(keys) = store().keys.get_mut(&media_keys) {
        keys.retain(|(from, _, _)| from != session);
    }
}

/// The `MediaKeys` are gone.
pub fn forget(media_keys: u64) {
    let mut store = store();
    store.keys.remove(&media_keys);
    store.players.retain(|_, keys| *keys != media_keys);
}

pub fn find(media_keys: u64, id: &KeyId) -> Option<Key> {
    store().keys.get(&media_keys)?.iter().rev().find(|(_, known, _)| known == id).map(|(_, _, key)| *key)
}

/// The player with this number plays with these `MediaKeys` (`setMediaKeys`), or none.
pub fn set_player_keys(player: u64, media_keys: Option<u64>) {
    let mut store = store();
    match media_keys {
        Some(media_keys) => store.players.insert(player, media_keys),
        None => store.players.remove(&player),
    };
    drop(store);
    STORE.1.notify_all();
}

pub fn player_keys(player: u64) -> Option<u64> {
    store().players.get(&player).copied()
}

/// What to do when a decryptor of the player waits for a key (the page hears `waitingforkey`).
pub fn on_waiting(player: u64, told: Box<dyn Fn() + Send + Sync>) {
    store().waiting.insert(player, told.into());
}

/// A decryptor of the player waits for a key.
pub fn tell_waiting(player: u64) {
    let told = {
        let mut store = store();
        if !store.told.insert(player) {
            return;
        }
        store.waiting.get(&player).cloned()
    };
    if let Some(told) = told {
        told();
    }
}

/// The player is gone.
pub fn forget_player(player: u64) {
    let mut store = store();
    store.players.remove(&player);
    store.waiting.remove(&player);
    store.told.remove(&player);
}

/// The key of a player's sample, when there is one: waits while `go_on` says so (a pipeline
/// that is flushed or stopped says no), looking again whenever keys come.
pub fn wait_for(player: u64, id: &KeyId, go_on: impl Fn() -> bool) -> Option<Key> {
    let mut store = store();
    loop {
        if let Some(key) =
            store.players.get(&player).and_then(|media_keys| store.keys.get(media_keys)).and_then(|keys| keys.iter().rev().find(|(_, known, _)| known == id))
        {
            return Some(key.2);
        }
        if !go_on() {
            return None;
        }
        store = STORE.1.wait_timeout(store, Duration::from_millis(100)).map(|(store, _)| store).unwrap_or_else(|poisoned| poisoned.into_inner().0);
    }
}

/// Wakes whoever waits (a pipeline is being flushed).
pub fn wake() {
    STORE.1.notify_all();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waiting_for_a_key() {
        let media_keys = new_media_keys();
        set_player_keys(900, Some(media_keys));
        let waiter = std::thread::spawn(|| wait_for(900, &[5; 16], || true));
        std::thread::sleep(Duration::from_millis(50));
        add(media_keys, "1", [5; 16], [6; 16]);
        assert_eq!(waiter.join().unwrap(), Some([6; 16]));
        assert_eq!(wait_for(900, &[7; 16], || false), None);
        forget(media_keys);
        assert_eq!(player_keys(900), None);
    }
}
