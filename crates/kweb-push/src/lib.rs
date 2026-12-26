//! Push messages for pages: what the Push API (<https://w3c.github.io/push-api/>) needs of
//! the browser. A site subscribes and is given an address at a push service, which it gives
//! its server; the server sends messages there, encrypted for this one subscription; they
//! come to the browser, which has the site's service worker hear them, whether or not the
//! site is open.
//!
//! The push service is the desktop's. UnifiedPush has one program on the desktop, the
//! distributor, keep the connection for all others, over D-Bus; which service it is the user
//! chooses in System Settings. (Browsers have services of their own: Chromium's is Google's,
//! Firefox's is Mozilla's.)
//!
//! - [`secret`]: a subscription's keys, and reading what was encrypted for them.
//! - [`subscription`]: a subscription, and how many messages it may send without showing
//!   any to the user.
//! - [`bus`]: the distributor.
//! - [`mailbox`], [`keeper`]: what it says, on its way to the profile it is for, also while
//!   Kite is closed.
//! - [`service`]: all of that for the profile that is open.
//!
//! Nothing in here knows of Servo or Qt.

pub mod base64url;
pub mod bus;
pub mod keeper;
pub mod mailbox;
pub mod secret;
pub mod service;
pub mod subscription;

pub use bus::{desktop, Desktop, Trouble};
pub use service::{write_private, Browser, Listed, Refused, Service, Word};
pub use subscription::{Subscription, Told, Who};

/// Milliseconds since 1970.
pub(crate) fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |time| time.as_millis() as u64)
}
