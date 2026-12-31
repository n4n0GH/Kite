//! Kite's connections to D-Bus.
//!
//! zbus is asynchronous, Kite's code isn't: what has something to say on the bus says it within one
//! [`zbus::block_on`], on a thread that may wait. That thread then also does the connection's work.
//! (What is left of a connection between two `block_on`s, a helper thread of zbus's does.)
//!
//! In whatever thread something is, though, never one `block_on` within another, nor one in what
//! zbus calls (a method of an interface, say): zbus panics.
//!
//! Inside a Flatpak all goes through a proxy (xdg-dbus-proxy), which comes from the system. zbus
//! can't talk to those before 0.1.6, and Ubuntu 24.04 with all that is made of it has 0.1.5, Debian
//! 12 has 0.1.4: see [`steps`].

mod portal;
mod steps;

pub use portal::ask;

use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use zbus::connection::Builder;
use zbus::{Address, Connection, Error};

/// Which bus.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Bus {
    /// The user's.
    Session,
    /// The computer's.
    System,
}

/// Whether the proxy is an old one: found out with the first connection.
static IS_OLD: AtomicBool = AtomicBool::new(false);

/// Whether the bus is reached through a Flatpak's proxy.
fn is_proxied() -> bool {
    std::path::Path::new("/.flatpak-info").exists() || std::env::var_os("FLATPAK_ID").is_some()
}

pub async fn session() -> zbus::Result<Connection> {
    connect(Bus::Session, |builder| builder).await
}

pub async fn system() -> zbus::Result<Connection> {
    connect(Bus::System, |builder| builder).await
}

/// How long a service has for an answer, as with libdbus and Qt. (zbus itself waits for good.
/// Where a person is asked first, `with` gives more, or [`within`] is used on a call that says
/// no more than that it was heard.)
const ANSWER_WAIT: Duration = Duration::from_secs(25);

/// Connects. `with` says what the connection is to be like; it can be called twice.
pub async fn connect(bus: Bus, with: impl Fn(Builder<'static>) -> Builder<'static>) -> zbus::Result<Connection> {
    if !IS_OLD.load(Ordering::Relaxed) {
        let plain = match bus {
            Bus::Session => Builder::session(),
            Bus::System => Builder::system(),
        };
        match with(plain.method_timeout(ANSWER_WAIT)).build().await {
            // (It closes the connection in the middle of the greeting.)
            Err(Error::Handshake(_) | Error::InputOutput(_)) if is_proxied() => {}
            done => return done,
        }
    }
    let address = match bus {
        Bus::Session => Address::session(),
        Bus::System => Address::system(),
    }?;
    let connection = with(Builder::socket(steps::Socket::to(&address)?).method_timeout(ANSWER_WAIT)).build().await?;
    if !IS_OLD.swap(true, Ordering::Relaxed) {
        log::info!("D-Bus: the Flatpak's bus proxy is an old one, and is spoken to as those need it");
    }
    Ok(connection)
}

/// What `future` comes to, if it does so in time.
pub async fn within<T>(time: Duration, future: impl Future<Output = T>) -> Option<T> {
    zruntime::SharedRuntime::current().ok()?.timeout(time, future).await.ok()
}
