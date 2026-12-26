//! What sites have been answered when they asked for what is the user's to give: where they
//! are, notifications. Kite keeps it with the site's settings, for both engines.

use crate::state::app;
use std::sync::Mutex;

/// What sites were answered in private windows: until the last of them is closed.
static PRIVATE_ANSWERS: Mutex<std::collections::BTreeMap<(String, &str), i32>> = Mutex::new(std::collections::BTreeMap::new());

/// What a site has been answered when it asked for a permission Kite keeps itself ("geolocation",
/// "notifications"): 0 nothing yet, 1 yes, 2 no.
pub fn site_answer(host: &str, what: &str, private: bool) -> i32 {
    let Some(what) = ["geolocation", "notifications"].into_iter().find(|known| *known == what) else { return 0 };
    if private || app().private {
        return PRIVATE_ANSWERS.lock().unwrap_or_else(|e| e.into_inner()).get(&(host.to_owned(), what)).copied().unwrap_or(0);
    }
    let site = kite_core::sitesettings::get(&app().shared.db(), host).unwrap_or_default();
    (if what == "geolocation" { site.geolocation } else { site.notifications }) as i32
}

pub fn keep_site_answer(host: &str, what: &str, private: bool, answer: i32) {
    let Some(what) = ["geolocation", "notifications"].into_iter().find(|known| *known == what) else { return };
    if private || app().private {
        let mut answers = PRIVATE_ANSWERS.lock().unwrap_or_else(|e| e.into_inner());
        match answer {
            0 => answers.remove(&(host.to_owned(), what)),
            answer => answers.insert((host.to_owned(), what), answer),
        };
        return;
    }
    let db = app().shared.db();
    if let Err(e) = kite_core::sitesettings::set(&db, host, what, answer as i64) {
        log::warn!("A site's permission wasn't kept: {e}");
    }
    let _ = kite_core::sitesettings::clear_if_empty(&db, host);
    drop(db);
    #[cfg(feature = "kweb")]
    crate::push::permissions_changed();
}

pub fn forget_private_answers() {
    PRIVATE_ANSWERS.lock().unwrap_or_else(|e| e.into_inner()).clear();
}
