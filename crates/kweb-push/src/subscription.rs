//! What a site is subscribed with, and how many messages it may send without showing any.
//!
//! The rules are Firefox's. A subscription begins with 16 messages it may stay silent about.
//! Each message after which none of the site's notifications is to be seen costs one of them.
//! A visit to the site gives them back, fewer the longer it was ago when the next message
//! comes; a site that is open in a tab has them all. At none, the subscription is over: its
//! server is told by the push service that it is gone, and the site's worker hears of it
//! (`pushsubscriptionchange`) when the user has been there again.

use serde::{Deserialize, Serialize};

use crate::secret::Keys;

pub const MOST_SILENT: u32 = 16;
/// Messages the distributor may hand over again (it had not heard that they arrived).
const KNOWN_MESSAGES: usize = 100;
const DAY: f64 = 24.0 * 60.0 * 60.0 * 1000.0;

/// Whose a subscription is: there is one to a registration of a service worker.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Who {
    /// The browser's number of the registration, which no other has, nor will.
    pub registration: u64,
    /// The registration's scope, an address.
    pub scope: String,
    /// The container it is in, or empty.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub container: String,
    /// It is in private windows: its subscription ends with them, and is not written down.
    #[serde(skip)]
    pub private: bool,
}

impl Who {
    /// The site, as an origin ("https://example.org"); empty for what has none.
    pub fn origin(&self) -> String {
        origin_of(&self.scope)
    }
}

pub(crate) fn origin_of(address: &str) -> String {
    url::Url::parse(address).ok().filter(|url| url.has_host()).map(|url| url.origin().ascii_serialization()).unwrap_or_default()
}

/// What a page is given of a subscription (`PushSubscription`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Told {
    pub endpoint: String,
    pub public: Vec<u8>,
    pub auth: Vec<u8>,
    pub server_key: Option<Vec<u8>>,
}

/// Times are in milliseconds since 1970.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Subscription {
    /// What the distributor knows it by.
    pub token: String,
    #[serde(flatten)]
    pub who: Who,
    pub endpoint: String,
    pub keys: Keys,
    /// The key its server signs with: the push service then takes messages from nobody else.
    #[serde(default, with = "crate::base64url::maybe", skip_serializing_if = "Option::is_none")]
    pub server_key: Option<Vec<u8>>,
    pub made: u64,
    /// When the user was last at the site, as far as Kite was told.
    pub visited: u64,
    #[serde(default)]
    pub last_push: u64,
    #[serde(default)]
    pub pushes: u64,
    /// How many more messages it may be silent about; at 0 it is over.
    pub silent_left: u32,
    /// It is over because the site may show no notifications any more.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    revoked: bool,
    /// The last messages' names, the newest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    known: Vec<String>,
}

impl Subscription {
    pub fn new(token: String, who: Who, endpoint: String, keys: Keys, server_key: Option<Vec<u8>>, now: u64) -> Self {
        Self {
            token,
            who,
            endpoint,
            keys,
            server_key,
            made: now,
            visited: now,
            last_push: 0,
            pushes: 0,
            silent_left: MOST_SILENT,
            revoked: false,
            known: Vec::new(),
        }
    }

    pub fn told(&self) -> Told {
        Told { endpoint: self.endpoint.clone(), public: self.keys.public.clone(), auth: self.keys.auth.clone(), server_key: self.server_key.clone() }
    }

    pub fn is_over(&self) -> bool {
        self.silent_left == 0
    }

    /// The site may show no notifications any more: it is over until it may again.
    pub fn revoke(&mut self) {
        self.silent_left = 0;
        self.revoked = true;
    }

    pub fn is_revoked(&self) -> bool {
        self.revoked
    }

    /// Whether the user was at the site after it was over, which has it begin anew.
    pub fn may_begin_anew(&self) -> bool {
        self.is_over() && !self.revoked && self.visited > self.last_push
    }

    /// The site may show notifications again, or still.
    pub fn allowed(&mut self) {
        if !self.is_over() {
            self.silent_left = MOST_SILENT;
        }
    }

    /// Whether this message was here before; if not, it is known from now on. (One without
    /// a name is always new.)
    pub fn knows(&mut self, message: &str) -> bool {
        if message.is_empty() {
            return false;
        }
        if self.known.iter().any(|known| known == message) {
            return true;
        }
        self.known.insert(0, message.to_owned());
        self.known.truncate(KNOWN_MESSAGES);
        false
    }

    /// A message has come. `open`: the site is open in a tab.
    pub fn pushed(&mut self, open: bool, now: u64) {
        if open {
            self.visited = now;
        }
        if self.visited > self.last_push {
            let days = now.saturating_sub(self.visited) as f64 / DAY;
            self.silent_left = (8.0 * days.powf(-0.8)).round().min(f64::from(MOST_SILENT)) as u32;
        }
        self.pushes += 1;
        self.last_push = now;
    }

    /// Some seconds after a message the site had shown nothing.
    pub fn was_silent(&mut self) {
        self.silent_left = self.silent_left.saturating_sub(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_800_000_000_000;
    const A_DAY: u64 = DAY as u64;

    fn one() -> Subscription {
        let who = Who { registration: 7, scope: "https://example.org/app/".into(), ..Who::default() };
        Subscription::new("t".into(), who, "https://push.example/1".into(), Keys::new().unwrap(), None, NOW)
    }

    /// Firefox's numbers: `PushRecord.updateQuota`.
    #[test]
    fn a_visit_gives_back_less_the_longer_it_is_ago() {
        for (days, left) in [(0, 16), (1, 8), (2, 5), (7, 2), (30, 1), (60, 0)] {
            let mut subscription = one();
            subscription.silent_left = 3;
            subscription.pushed(false, NOW + days * A_DAY);
            assert_eq!(subscription.silent_left, left, "{days} days");
        }
    }

    #[test]
    fn messages_that_show_nothing_use_it_up() {
        let mut subscription = one();
        for n in 1..=MOST_SILENT {
            subscription.pushed(false, NOW + u64::from(n));
            assert!(!subscription.is_over(), "message {n} still counts");
            subscription.was_silent();
        }
        assert!(subscription.is_over());
        assert!(!subscription.may_begin_anew());
        subscription.allowed();
        assert!(subscription.is_over(), "what is over stays over");
        subscription.visited = NOW + 1000;
        assert!(subscription.may_begin_anew());
    }

    #[test]
    fn a_site_that_is_open_has_all() {
        let mut subscription = one();
        for n in 1..100 {
            subscription.pushed(true, NOW + n * 40 * A_DAY);
            subscription.was_silent();
        }
        assert_eq!(subscription.silent_left, MOST_SILENT - 1);
    }

    #[test]
    fn a_message_is_new_once() {
        let mut subscription = one();
        assert!(!subscription.knows("a"));
        assert!(subscription.knows("a"));
        assert!(!subscription.knows("") && !subscription.knows(""));
        for n in 0..KNOWN_MESSAGES {
            assert!(!subscription.knows(&n.to_string()));
        }
        assert!(!subscription.knows("a"), "forgotten after so many others");
    }

    #[test]
    fn origins() {
        assert_eq!(one().who.origin(), "https://example.org");
        assert_eq!(origin_of("http://127.0.0.1:8080/a/b"), "http://127.0.0.1:8080");
        assert_eq!(origin_of("data:text/html,x"), "");
        assert_eq!(origin_of("nonsense"), "");
    }

    #[test]
    fn kept_and_read_again() {
        let mut subscription = one();
        subscription.server_key = Some(vec![4; 65]);
        subscription.knows("m");
        let text = serde_json::to_string(&subscription).unwrap();
        assert_eq!(serde_json::from_str::<Subscription>(&text).unwrap(), subscription);
        assert!(!text.contains("container"), "{text}");
    }
}
