//! Where the user is, for pages the user lets know: from GeoClue, the desktop's location
//! service (`org.freedesktop.GeoClue2` on the system bus), which asks or refuses by the
//! system's own settings. Directly, not through Qt Positioning: that needs a plugin many
//! systems don't have installed.
//!
//! One client of GeoClue's for all pages, on a connection of its own, while any page waits;
//! with the last one it is closed, and GeoClue switches off what it used.

use std::collections::HashMap;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{ObjectPath, OwnedObjectPath};

const SERVICE: &str = "org.freedesktop.GeoClue2";
const DESKTOP_ID: &str = "io.github.n4n0gh.kite";

/// A place, as GeoClue has it. In metres and degrees; the speed in metres a second.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fix {
    pub latitude: f64,
    pub longitude: f64,
    pub accuracy: f64,
    pub altitude: Option<f64>,
    pub heading: Option<f64>,
    pub speed: Option<f64>,
}

/// Why there is none.
#[derive(Clone, Debug, PartialEq)]
pub enum Trouble {
    /// The service is there, and refused Kite: the system's settings.
    Refused,
    /// No such service, or it is out of order.
    Unavailable(String),
}

pub type Teller = Arc<dyn Fn(Result<Fix, Trouble>) + Send + Sync>;

enum Word {
    Want {
        who: u64,
        exact: bool,
        tell: Teller,
    },
    Enough(u64),
    /// From the client of this number.
    Moved(u64, Fix),
}

/// Hands out places. Its thread is started by the first page that wants one.
#[derive(Default)]
pub struct Locator(std::sync::OnceLock<Sender<Word>>);

impl Locator {
    pub const fn new() -> Self {
        Self(std::sync::OnceLock::new())
    }

    /// `who` is told where the user is, now and whenever that changes, until `enough`. (Asked
    /// again, it is told again.)
    pub fn want(&self, who: u64, exact: bool, tell: Teller) {
        let _ = self.thread().send(Word::Want { who, exact, tell });
    }

    pub fn enough(&self, who: u64) {
        if let Some(thread) = self.0.get() {
            let _ = thread.send(Word::Enough(who));
        }
    }

    fn thread(&self) -> &Sender<Word> {
        self.0.get_or_init(|| {
            let (tx, rx) = channel();
            let own = tx.clone();
            if let Err(e) = std::thread::Builder::new().name("location".into()).spawn(move || run(rx, own)) {
                log::warn!("No thread for the location: {e}");
            }
            tx
        })
    }
}

/// A client of GeoClue's that is at work.
struct Client {
    number: u64,
    connection: Connection,
    path: OwnedObjectPath,
    exact: bool,
    last: Option<Fix>,
}

impl Client {
    fn start(number: u64, exact: bool, words: Sender<Word>) -> Result<Self, zbus::Error> {
        let connection = Connection::system()?;
        let manager = Proxy::new(&connection, SERVICE, "/org/freedesktop/GeoClue2/Manager", "org.freedesktop.GeoClue2.Manager")?;
        let path: OwnedObjectPath = manager.call("GetClient", &())?;
        let client = Proxy::new(&connection, SERVICE, path.clone(), "org.freedesktop.GeoClue2.Client")?;
        client.set_property("DesktopId", DESKTOP_ID).map_err(zbus::Error::from)?;
        // (8: as exactly as it can; 6: the street.)
        client.set_property("RequestedAccuracyLevel", if exact { 8u32 } else { 6 }).map_err(zbus::Error::from)?;
        let moves = client.receive_signal("LocationUpdated")?;
        client.call_method("Start", &())?;
        let reader = connection.clone();
        // (It ends with the connection.)
        std::thread::Builder::new()
            .name("location-moves".into())
            .spawn(move || {
                for moved in moves {
                    let body = moved.body();
                    let Ok((_, new)) = body.deserialize::<(ObjectPath, ObjectPath)>() else { continue };
                    match fix(&reader, &new) {
                        Ok(fix) => drop(words.send(Word::Moved(number, fix))),
                        Err(e) => log::warn!("GeoClue's place can't be read: {e}"),
                    }
                }
            })
            .map_err(|e| zbus::Error::InputOutput(Arc::new(e)))?;
        // (What it knows already is told with no signal.)
        let known: Option<OwnedObjectPath> = client.get_property("Location").ok();
        let last = known.filter(|path| path.as_str() != "/").and_then(|path| fix(&connection, &path).ok());
        Ok(Self { number, connection, path, exact, last })
    }

    fn stop(self) {
        if let Ok(client) = Proxy::new(&self.connection, SERVICE, self.path, "org.freedesktop.GeoClue2.Client") {
            let _ = client.call_method("Stop", &());
        }
        let _ = self.connection.close();
    }
}

fn fix(connection: &Connection, path: &ObjectPath) -> zbus::Result<Fix> {
    let place = Proxy::new(connection, SERVICE, path.to_owned(), "org.freedesktop.GeoClue2.Location")?;
    let number = |name: &str| place.get_property::<f64>(name);
    // (GeoClue's words for not knowing: the least number there is, and less than nothing.)
    Ok(Fix {
        latitude: number("Latitude")?,
        longitude: number("Longitude")?,
        accuracy: number("Accuracy")?.max(0.),
        altitude: number("Altitude").ok().filter(|metres| *metres > -1e6),
        heading: number("Heading").ok().filter(|degrees| *degrees >= 0.),
        speed: number("Speed").ok().filter(|speed| *speed >= 0.),
    })
}

fn trouble(e: &zbus::Error) -> Trouble {
    match e {
        zbus::Error::MethodError(name, _, _) if name.as_str() == "org.freedesktop.DBus.Error.AccessDenied" => Trouble::Refused,
        e => Trouble::Unavailable(e.to_string()),
    }
}

fn run(words: Receiver<Word>, own: Sender<Word>) {
    let mut waiting: HashMap<u64, (bool, Teller)> = HashMap::new();
    let mut client: Option<Client> = None;
    let mut count = 0;
    while let Ok(word) = words.recv() {
        match word {
            Word::Want { who, exact, tell } => {
                waiting.insert(who, (exact, tell.clone()));
                // (How exactly can be said only before it starts.)
                if client.as_ref().is_some_and(|client| exact && !client.exact) {
                    client.take().into_iter().for_each(Client::stop);
                }
                if client.is_none() {
                    count += 1;
                    match Client::start(count, waiting.values().any(|(exact, _)| *exact), own.clone()) {
                        Ok(started) => client = Some(started),
                        Err(e) => {
                            log::warn!("No place from GeoClue: {e}");
                            // (Those that wait keep waiting for another try: the next one's.)
                            tell(Err(trouble(&e)));
                            continue;
                        }
                    }
                }
                if let Some(fix) = client.as_ref().and_then(|client| client.last) {
                    tell(Ok(fix));
                }
            }
            Word::Enough(who) => {
                waiting.remove(&who);
                if waiting.is_empty() {
                    client.take().into_iter().for_each(Client::stop);
                }
            }
            Word::Moved(number, fix) => {
                let Some(client) = client.as_mut().filter(|client| client.number == number) else { continue };
                client.last = Some(fix);
                for (_, tell) in waiting.values() {
                    tell(Ok(fix));
                }
            }
        }
    }
}
