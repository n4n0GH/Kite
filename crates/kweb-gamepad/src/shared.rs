//! Pages that run in processes of their own: Kite's process reads the devices, and tells each
//! page process that watches them how the controllers are.

use std::sync::Mutex;

use kweb_bridge::{Known, Order, Word};

use crate::{hub, pads, Pad, Watch};

/// What a page process has of this.
pub fn known(known: &mut Known) {
    known.orders.push(&PADS);
    known.heard.push(&WATCHES);
}

/// The page processes that watch.
static WATCHING: Mutex<Vec<(u64, Watch)>> = Mutex::new(Vec::new());

static WATCHES: Word<bool> = Word::with("watch controllers", |watches| {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| kweb_bridge::on_gone(|gone| drop(take(gone))));
    let Some((process, _)) = kweb_bridge::caller() else { return };
    let before = take(process);
    if watches {
        let watch = crate::watch(move || PADS.give_to(process, pads()));
        WATCHING.lock().unwrap_or_else(|e| e.into_inner()).push((process, watch));
        // (Others may have been watching: then nothing new comes of itself.)
        PADS.give_to(process, pads());
    }
    drop(before);
});

/// (Dropped by the caller, without the lock.)
fn take(process: u64) -> Option<(u64, Watch)> {
    let mut watching = WATCHING.lock().unwrap_or_else(|e| e.into_inner());
    let at = watching.iter().position(|(of, _)| *of == process)?;
    Some(watching.swap_remove(at))
}

static PADS: Order<Vec<Option<Pad>>> = Order::new("controllers", |now| {
    let watches: Vec<_> = {
        let mut hub = hub();
        if hub.watches.is_empty() {
            return;
        }
        hub.pads = now;
        hub.watches.iter().map(|(_, changed)| changed.clone()).collect()
    };
    for changed in watches {
        changed();
    }
});

/// In a page process: one more watches, the `first`.
pub(crate) fn watch(first: bool) {
    if first {
        WATCHES.tell(true);
    }
}

/// In a page process: none watches any more.
pub(crate) fn stop() {
    WATCHES.tell(false);
}

/// The same moment in every process: nanoseconds of the system's own clock, which is what an
/// `Instant` is of.
pub(crate) mod moment {
    use std::sync::LazyLock;
    use std::time::{Duration, Instant};

    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    static BOTH: LazyLock<(Instant, u64)> = LazyLock::new(|| {
        let mut now = libc::timespec { tv_sec: 0, tv_nsec: 0 };
        // SAFETY: a place for the time that is there.
        unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut now) };
        (Instant::now(), now.tv_sec as u64 * 1_000_000_000 + now.tv_nsec as u64)
    });

    pub(super) fn to_number(at: Instant) -> u64 {
        let (instant, number) = *BOTH;
        match at.checked_duration_since(instant) {
            Some(after) => number + after.as_nanos() as u64,
            None => number.saturating_sub((instant - at).as_nanos() as u64),
        }
    }

    pub(super) fn from_number(at: u64) -> Instant {
        let (instant, number) = *BOTH;
        if at >= number {
            instant.checked_add(Duration::from_nanos(at - number)).unwrap_or(instant)
        } else {
            instant.checked_sub(Duration::from_nanos(number - at)).unwrap_or(instant)
        }
    }

    pub fn serialize<S: Serializer>(at: &Instant, serializer: S) -> Result<S::Ok, S::Error> {
        to_number(*at).serialize(serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Instant, D::Error> {
        u64::deserialize(deserializer).map(from_number)
    }
}

pub(crate) mod maybe_moment {
    use std::time::Instant;

    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer>(at: &Option<Instant>, serializer: S) -> Result<S::Ok, S::Error> {
        at.map(super::moment::to_number).serialize(serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Instant>, D::Error> {
        Ok(Option::<u64>::deserialize(deserializer)?.map(super::moment::from_number))
    }
}
