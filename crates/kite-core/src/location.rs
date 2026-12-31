//! Where the user is, for pages the user lets know: from GeoClue, the desktop's location
//! service (`org.freedesktop.GeoClue2` on the system bus), which asks or refuses by the
//! system's own settings. Directly, not through Qt Positioning: that needs a plugin many
//! systems don't have installed.
//!
//! One client of GeoClue's for all pages, on a connection of its own, while any page waits;
//! with the last one it is closed, and GeoClue switches off what it used.

use futures_channel::mpsc::{unbounded, UnboundedReceiver, UnboundedSender};
use futures_util::future::{select, Either};
use futures_util::StreamExt;
use std::collections::HashMap;
use std::pin::pin;
use std::sync::Arc;
use zbus::proxy::SignalStream;
use zbus::{Connection, ObjectPath, OwnedObjectPath, Proxy};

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
    Want { who: u64, exact: bool, tell: Teller },
    Enough(u64),
}

/// Hands out places. Its thread is started by the first page that wants one.
#[derive(Default)]
pub struct Locator(std::sync::OnceLock<UnboundedSender<Word>>);

impl Locator {
    pub const fn new() -> Self {
        Self(std::sync::OnceLock::new())
    }

    /// `who` is told where the user is, now and whenever that changes, until `enough`. (Asked
    /// again, it is told again.)
    pub fn want(&self, who: u64, exact: bool, tell: Teller) {
        let _ = self.thread().unbounded_send(Word::Want { who, exact, tell });
    }

    pub fn enough(&self, who: u64) {
        if let Some(thread) = self.0.get() {
            let _ = thread.unbounded_send(Word::Enough(who));
        }
    }

    fn thread(&self) -> &UnboundedSender<Word> {
        self.0.get_or_init(|| {
            let (tx, rx) = unbounded();
            if let Err(e) = std::thread::Builder::new().name("location".into()).spawn(move || zbus::block_on(run(rx))) {
                log::warn!("No thread for the location: {e}");
            }
            tx
        })
    }
}

/// A client of GeoClue's that is at work.
struct Client {
    connection: Connection,
    path: OwnedObjectPath,
    exact: bool,
    last: Option<Fix>,
    moves: SignalStream<'static>,
}

impl Client {
    async fn start(exact: bool) -> Result<Self, zbus::Error> {
        // (The desktop may ask the user before it says yes to `Start`.)
        let connection = kite_bus::connect(kite_bus::Bus::System, |builder| builder.method_timeout(std::time::Duration::from_secs(5 * 60))).await?;
        let manager = Proxy::new(&connection, SERVICE, "/org/freedesktop/GeoClue2/Manager", "org.freedesktop.GeoClue2.Manager").await?;
        let path: OwnedObjectPath = manager.call("GetClient", &()).await?;
        let client = Proxy::new(&connection, SERVICE, path.clone(), "org.freedesktop.GeoClue2.Client").await?;
        client.set_property("DesktopId", DESKTOP_ID).await?;
        // (8: as exactly as it can; 6: the street.)
        client.set_property("RequestedAccuracyLevel", if exact { 8u32 } else { 6 }).await?;
        let moves = client.receive_signal("LocationUpdated").await?;
        client.call_method("Start", &()).await?;
        // (What it knows already is told with no signal.)
        let known: Option<OwnedObjectPath> = client.get_property("Location").await.ok();
        let last = match known.filter(|path| path.as_str() != "/") {
            Some(path) => fix(&connection, &path).await.ok(),
            None => None,
        };
        Ok(Self { connection, path, exact, last, moves })
    }

    /// Where the next place is to be read. None: the connection is gone.
    async fn moved(&mut self) -> Option<OwnedObjectPath> {
        loop {
            let moved = self.moves.next().await?;
            if let Ok((_, new)) = moved.body().deserialize::<(OwnedObjectPath, OwnedObjectPath)>() {
                return Some(new);
            }
        }
    }

    async fn stop(self) {
        if let Ok(client) = Proxy::new(&self.connection, SERVICE, self.path, "org.freedesktop.GeoClue2.Client").await {
            let _ = client.call_method("Stop", &()).await;
        }
        let _ = self.connection.close().await;
    }
}

async fn fix(connection: &Connection, path: &ObjectPath<'_>) -> zbus::Result<Fix> {
    let place = Proxy::new(connection, SERVICE, path.to_owned(), "org.freedesktop.GeoClue2.Location").await?;
    let number = async |name: &str| place.get_property::<f64>(name).await;
    // (GeoClue's words for not knowing: the least number there is, and less than nothing.)
    Ok(Fix {
        latitude: number("Latitude").await?,
        longitude: number("Longitude").await?,
        accuracy: number("Accuracy").await?.max(0.),
        altitude: number("Altitude").await.ok().filter(|metres| *metres > -1e6),
        heading: number("Heading").await.ok().filter(|degrees| *degrees >= 0.),
        speed: number("Speed").await.ok().filter(|speed| *speed >= 0.),
    })
}

fn trouble(e: &zbus::Error) -> Trouble {
    match e {
        zbus::Error::FDO(e) if matches!(**e, zbus::fdo::Error::AccessDenied(_)) => Trouble::Refused,
        e => Trouble::Unavailable(e.to_string()),
    }
}

/// What there is to do next: something was said, or the client that is there has a new place.
/// (Without a client only the first can happen. Whichever it is, nothing of the other is lost.)
async fn next(words: &mut UnboundedReceiver<Word>, client: &mut Option<Client>) -> Either<Option<Word>, Option<OwnedObjectPath>> {
    let moved = async {
        match client {
            Some(client) => client.moved().await,
            None => std::future::pending().await,
        }
    };
    match select(words.next(), pin!(moved)).await {
        Either::Left((word, _)) => Either::Left(word),
        Either::Right((place, _)) => Either::Right(place),
    }
}

async fn run(mut words: UnboundedReceiver<Word>) {
    let mut waiting: HashMap<u64, (bool, Teller)> = HashMap::new();
    let mut client: Option<Client> = None;
    loop {
        match next(&mut words, &mut client).await {
            Either::Left(None) => return,
            Either::Left(Some(Word::Want { who, exact, tell })) => {
                waiting.insert(who, (exact, tell.clone()));
                // (How exactly can be said only before it starts.)
                if client.as_ref().is_some_and(|client| exact && !client.exact) {
                    if let Some(client) = client.take() {
                        client.stop().await;
                    }
                }
                if client.is_none() {
                    match Client::start(waiting.values().any(|(exact, _)| *exact)).await {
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
            Either::Left(Some(Word::Enough(who))) => {
                waiting.remove(&who);
                if waiting.is_empty() {
                    if let Some(client) = client.take() {
                        client.stop().await;
                    }
                }
            }
            Either::Right(Some(place)) => {
                let Some(client) = &mut client else { continue };
                match fix(&client.connection, &place).await {
                    Ok(fix) => {
                        client.last = Some(fix);
                        for (_, tell) in waiting.values() {
                            tell(Ok(fix));
                        }
                    }
                    Err(e) => log::warn!("GeoClue's place can't be read: {e}"),
                }
            }
            // (The next that asks gets another.)
            Either::Right(None) => client = None,
        }
    }
}
