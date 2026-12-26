//! What sites have been answered when they asked for what is the user's to give: where they
//! are, notifications. Kite keeps it with the site's settings, for both engines.

use crate::state::app;
use std::sync::Mutex;

const KEPT: [&str; 3] = ["geolocation", "notifications", "autoplay"];

/// What sites were answered in private windows: until the last of them is closed.
static PRIVATE_ANSWERS: Mutex<std::collections::BTreeMap<(String, &str), i32>> = Mutex::new(std::collections::BTreeMap::new());

/// What a site has been answered when it asked for a permission Kite keeps itself ("geolocation",
/// "notifications"): 0 nothing yet, 1 yes, 2 no. And what the user chose for it: "autoplay",
/// as `SiteSettings::autoplay`, which holds in private windows too, unless they have another.
pub fn site_answer(host: &str, what: &str, private: bool) -> i32 {
    let Some(what) = KEPT.into_iter().find(|known| *known == what) else { return 0 };
    if what == "autoplay" {
        return autoplay_choice(host, private);
    }
    if private || app().private {
        return PRIVATE_ANSWERS.lock().unwrap_or_else(|e| e.into_inner()).get(&(host.to_owned(), what)).copied().unwrap_or(0);
    }
    let site = kite_core::sitesettings::get(&app().shared.db(), host).unwrap_or_default();
    (if what == "geolocation" { site.geolocation } else { site.notifications }) as i32
}

pub fn keep_site_answer(host: &str, what: &str, private: bool, answer: i32) {
    let Some(what) = KEPT.into_iter().find(|known| *known == what) else { return };
    if private || app().private {
        let mut answers = PRIVATE_ANSWERS.lock().unwrap_or_else(|e| e.into_inner());
        match answer {
            // ("Like other sites" is a choice there: the site may have one that is kept.)
            0 if what != "autoplay" => answers.remove(&(host.to_owned(), what)),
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
    if what == "autoplay" {
        app().privacy.load_site_rules(&app().shared);
    }
    #[cfg(feature = "kweb")]
    crate::push::permissions_changed();
}

pub fn forget_private_answers() {
    PRIVATE_ANSWERS.lock().unwrap_or_else(|e| e.into_inner()).clear();
}

/// The site's own choice of what may play of itself, 0: like other sites.
fn autoplay_choice(host: &str, private: bool) -> i32 {
    if private || app().private {
        let answers = PRIVATE_ANSWERS.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(chosen) = answers.get(&(host.to_owned(), "autoplay")) {
            return *chosen;
        }
    }
    app().privacy.autoplay_rules.read().unwrap_or_else(|e| e.into_inner()).get(host).copied().unwrap_or(0) as i32
}

/// What may play of itself on a site: 1 = all, 2 = what is silent, 3 = nothing (its own choice,
/// else "web.autoplay"). (Asked often, and by kweb's pages as they wait: nothing is read from
/// the disk.)
pub fn autoplay(host: &str, private: bool) -> u8 {
    match autoplay_choice(host, private) {
        chosen @ 1..=3 => chosen as u8,
        _ => app().privacy.autoplay.load(std::sync::atomic::Ordering::Relaxed),
    }
}
