//! Takes what the distributor says while no Kite runs, and puts it into the profiles'
//! mailboxes ([`crate::mailbox`]): a program without windows that the desktop starts for it
//! and that ends some seconds later. The messages are dealt with when Kite is started, as
//! Firefox gets from its push service then what came in the meantime.

use std::path::Path;
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::time::{Duration, Instant};

use crate::bus::{Address, Bus, Claim};
use crate::mailbox::PostOffice;

/// How the program is told to be the keeper; the folder that holds the profiles follows.
pub const ARGUMENT: &str = "--keep-push-messages";
/// How long it stays after the last word. (Several messages often come together.)
const IDLE: Duration = Duration::from_secs(10);
/// How often it looks whether a Kite was started, which takes the name.
const LOOK: Duration = Duration::from_millis(500);

/// Runs until nothing has come for a while, or a Kite is there. False: it could not.
pub fn keep(base: &Path) -> bool {
    let address = Address::of(base, Path::new(""));
    let office = PostOffice::at(base);
    let (came, words) = channel();
    let bus = match Bus::connect(&address.name, Claim::Keeper, office.clone(), came) {
        Ok(bus) => bus,
        Err(error) => {
            log::info!("push: not needed, or no bus: {error}");
            return false;
        }
    };
    let mut last = Instant::now();
    while last.elapsed() < IDLE && bus.has_name(&address.name) {
        match words.recv_timeout(LOOK) {
            // (For a profile that was deleted: the site's server is to hear that it is gone.)
            Ok(unknown) if !unknown.is_empty() && base.join("profiles").is_dir() => {
                bus.unregister(&unknown);
            }
            Ok(_) => last = Instant::now(),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    bus.release_name(&address.name);
    // What was on its way to this program by then still comes.
    std::thread::sleep(LOOK);
    office.tidy(crate::now());
    true
}
