//! Text to speech for pages (`speechSynthesis`), by speech-dispatcher, the service the
//! desktop's screen reader speaks with too. It is spoken to in its own protocol (SSIP, lines
//! over a socket), so no library is needed that may not be there.
//!
//! Each window that speaks has a connection of its own: what is said to stop on one is that
//! window's alone. They are Kite's process's: a page's has none ([`afar`]).
//!
//! `SPEECHD_ADDRESS` is the service's own variable for where it listens. If it is set, the
//! service is not started from here; the tests use it with a stand-in that is silent.

mod afar;
pub use afar::known;

use kweb_bridge::Role;
use serde::{Deserialize, Serialize};
use std::collections::{HashSet, VecDeque};
use std::io::{BufRead, BufReader, Error, ErrorKind, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

/// A voice the service has.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Voice {
    pub name: String,
    /// "en-US"
    pub lang: String,
}

impl Voice {
    /// What pages know it by, as in Firefox.
    pub fn uri(&self) -> String {
        let mut uri = String::from("urn:moz-tts:speechd:");
        for byte in self.name.bytes() {
            if byte == b' ' || !byte.is_ascii() || byte.is_ascii_control() {
                uri.push_str(&format!("%{byte:02X}"));
            } else {
                uri.push(char::from(byte));
            }
        }
        uri + "?" + &self.lang
    }
}

/// Something to say. The numbers are those of the page's `SpeechSynthesisUtterance`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Utterance {
    pub text: String,
    /// The name of one of `voices`.
    pub voice: String,
    /// 0 to 1.
    pub volume: f32,
    /// 0.1 to 10, 1 is as fast as people speak.
    pub rate: f32,
    /// 0 to 2.
    pub pitch: f32,
}

/// What the service says of an utterance.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Said {
    Began,
    /// Said to its end, or told to stop.
    Ended,
    /// The service is not there, or no longer.
    Failed,
}

type Done = Box<dyn FnOnce() + Send>;

#[derive(Default)]
struct Voices {
    known: Option<Arc<[Voice]>>,
    /// Those who wait to hear that they are known; None: nobody has asked yet.
    waiting: Option<Vec<Done>>,
    /// When there were none.
    failed: Option<Instant>,
}

/// How long a service that had no voices is left alone: pages ask over and over.
const REST: Duration = Duration::from_secs(30);

fn all_voices() -> MutexGuard<'static, Voices> {
    static VOICES: OnceLock<Mutex<Voices>> = OnceLock::new();
    VOICES.get_or_init(Default::default).lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The voices, if they are known already. If they are not, they are asked for, and `done` is
/// called on another thread once they are.
pub fn voices(done: impl FnOnce() + Send + 'static) -> Option<Arc<[Voice]>> {
    let mut all = all_voices();
    if let Some(known) = &all.known {
        return Some(known.clone());
    }
    if let Some(waiting) = &mut all.waiting {
        waiting.push(Box::new(done));
        return None;
    }
    if all.failed.is_some_and(|when| when.elapsed() < REST) {
        return None;
    }
    all.waiting = Some(vec![Box::new(done)]);
    let ask = || {
        let found = match kweb_bridge::role() {
            Role::Page => Ok(afar::voices()),
            _ => Connection::open().and_then(|mut service| service.voices()),
        };
        let mut all = all_voices();
        let waiting = all.waiting.take();
        match found {
            Ok(found) if !found.is_empty() => {
                all.known = Some(found.into());
                drop(all);
                waiting.into_iter().flatten().for_each(|done| done());
            }
            // (Who asks later asks the service again: it may have been started.)
            _ => all.failed = Some(Instant::now()),
        }
    };
    if std::thread::Builder::new().name("kweb-voices".into()).spawn(ask).is_err() {
        all.waiting = None;
    }
    None
}

/// The voice for a language: the one of that very language, else of the longest part of its
/// name that a voice has: "de" for "de-AT". For one without a region it is the region the
/// language is at home in, or a list by the alphabet has "en" spoken as in the Caribbean.
pub fn best_voice<'a>(voices: &'a [Voice], lang: &str) -> Option<&'a Voice> {
    let of = |lang: &str| voices.iter().find(|voice| voice.lang.eq_ignore_ascii_case(lang));
    let mut part = lang.trim();
    while !part.is_empty() {
        // What pages say, and what the voices are called.
        let other = match part.to_ascii_lowercase().as_str() {
            "zh-hk" | "zh-mo" | "zh-yue" => "yue",
            "zh" => "cmn",
            "no" => "nb",
            "iw" => "he",
            "in" => "id",
            "en" => "en-US",
            _ => "",
        };
        let within =
            |voice: &&Voice| voice.lang.get(..part.len()).is_some_and(|start| start.eq_ignore_ascii_case(part)) && voice.lang[part.len()..].starts_with('-');
        let found = of(part)
            .or_else(|| of(other).filter(|_| !other.is_empty()))
            // ("fr-FR")
            .or_else(|| of(&format!("{part}-{part}")))
            .or_else(|| voices.iter().find(within));
        if found.is_some() {
            return found;
        }
        part = part.rfind('-').map_or("", |dash| &part[..dash]);
    }
    None
}

/// The service lists every voice over again with each of a hundred ways to alter it
/// ("Polish+male3"): fourteen thousand, of which the plain ones are of use to a page.
fn plain_ones(mut voices: Vec<Voice>) -> Vec<Voice> {
    let names: HashSet<String> = voices.iter().filter(|voice| !voice.name.contains('+')).map(|voice| voice.name.clone()).collect();
    voices.retain(|voice| voice.name.rsplit_once('+').is_none_or(|(plain, _)| !names.contains(plain)));
    voices
}

enum Order {
    Speak(u64, Utterance),
    Cancel,
}

/// (There is no pausing: the service has an order for it, but what is being said is said to
/// its end all the same, and that end is told only when it is to go on. Firefox doesn't use
/// it either.)
///
/// One who speaks, with a connection of its own, which is made at the first word and ends
/// with the last copy of this.
#[derive(Clone)]
pub struct Speaker(Arc<Who>);

enum Who {
    Here(Sender<Order>),
    InKite(afar::Afar),
}

impl Speaker {
    /// `tell` is called on another thread with an utterance's number and what became of it.
    pub fn new(tell: impl Fn(u64, Said) + Send + Sync + 'static) -> Self {
        if kweb_bridge::role() == Role::Page {
            return Self(Arc::new(Who::InKite(afar::Afar::new(Arc::new(tell)))));
        }
        Self::here(Arc::new(tell))
    }

    fn here(tell: Tell) -> Self {
        let (orders, from) = channel();
        // (If there can't be a thread, nobody takes the orders, and nothing is said.)
        let _ = std::thread::Builder::new().name("kweb-speech".into()).spawn(move || speak(&from, tell));
        Self(Arc::new(Who::Here(orders)))
    }

    pub fn speak(&self, number: u64, utterance: Utterance) {
        match &*self.0 {
            Who::Here(orders) => drop(orders.send(Order::Speak(number, utterance))),
            Who::InKite(afar) => afar.speak(number, utterance),
        }
    }

    /// Stops what is being said, and what waits.
    pub fn cancel(&self) {
        match &*self.0 {
            Who::Here(orders) => drop(orders.send(Order::Cancel)),
            Who::InKite(afar) => afar.cancel(),
        }
    }
}

type Tell = Arc<dyn Fn(u64, Said) + Send + Sync>;

fn speak(orders: &Receiver<Order>, tell: Tell) {
    let mut service: Option<Connection> = None;
    while let Ok(order) = orders.recv() {
        match order {
            Order::Speak(number, utterance) => {
                let mut said = match &mut service {
                    Some(service) => service.speak(number, &utterance),
                    None => Err(ErrorKind::NotConnected.into()),
                };
                // (It ends when nobody has spoken for a while: once more, with a new one.)
                if said.is_err() {
                    service = Connection::open_to_speak(&tell).ok();
                    said = service.as_mut().map_or(Err(ErrorKind::NotConnected.into()), |service| service.speak(number, &utterance));
                }
                if said.is_err() {
                    service = None;
                    tell(number, Said::Failed);
                }
            }
            Order::Cancel => {
                if let Some(service) = &mut service {
                    let _ = service.ask("CANCEL SELF");
                }
            }
        }
    }
    // The window is gone.
    if let Some(mut service) = service {
        let _ = service.ask("CANCEL SELF");
        let _ = service.ask("QUIT");
    }
}

/// The utterances that were given to the service, by our numbers and its own.
#[derive(Default)]
struct Given {
    /// Those it has not given a number yet, in order.
    new: VecDeque<u64>,
    /// (its number, ours)
    known: Vec<(u64, u64)>,
}

struct Connection {
    to: UnixStream,
    /// What it answers, without the news of utterances.
    answers: Receiver<Vec<String>>,
    given: Arc<Mutex<Given>>,
}

/// How long an answer may take.
const PATIENCE: Duration = Duration::from_secs(10);

impl Connection {
    fn open() -> Result<Self, Error> {
        Self::with(None)
    }

    fn open_to_speak(tell: &Tell) -> Result<Self, Error> {
        let mut service = Self::with(Some(tell.clone()))?;
        for news in ["BEGIN", "END", "CANCEL"] {
            service.ask(&format!("SET SELF NOTIFICATION {news} ON"))?;
        }
        Ok(service)
    }

    fn with(tell: Option<Tell>) -> Result<Self, Error> {
        let to = connect()?;
        let from = BufReader::new(to.try_clone()?);
        let (answer, answers) = channel();
        let given = Arc::new(Mutex::new(Given::default()));
        let theirs = given.clone();
        std::thread::Builder::new().name("kweb-speech-in".into()).spawn(move || listen(from, &answer, &theirs, tell.as_ref()))?;
        let mut service = Self { to, answers, given };
        service.ask("SET SELF CLIENT_NAME \"user:kite:web\"")?;
        Ok(service)
    }

    /// Says a line; the lines of the answer.
    fn ask(&mut self, line: &str) -> Result<Vec<String>, Error> {
        self.to.write_all(line.as_bytes())?;
        self.to.write_all(b"\r\n")?;
        self.answer()
    }

    fn answer(&mut self) -> Result<Vec<String>, Error> {
        let Ok(answer) = self.answers.recv_timeout(PATIENCE) else {
            // (It may still come, and would then be taken for that of the next line: this
            // connection is of no more use. Whatever is said next fails, and gets another.)
            let _ = self.to.shutdown(std::net::Shutdown::Both);
            return Err(ErrorKind::TimedOut.into());
        };
        // (3xx to 5xx: it could not.)
        if answer.last().is_some_and(|line| line.starts_with('2')) {
            Ok(answer)
        } else {
            Err(ErrorKind::InvalidInput.into())
        }
    }

    fn voices(&mut self) -> Result<Vec<Voice>, Error> {
        let answer = self.ask("LIST SYNTHESIS_VOICES")?;
        let _ = self.ask("QUIT");
        let voices = answer.iter().filter_map(|line| line.strip_prefix("249-")).filter_map(|line| {
            let mut parts = line.split('\t');
            Some(Voice { name: parts.next()?.to_owned(), lang: parts.next()?.to_owned() })
        });
        Ok(plain_ones(voices.collect()))
    }

    fn speak(&mut self, number: u64, utterance: &Utterance) -> Result<(), Error> {
        // (A voice or a pitch that this voice's program does not know is no reason not to speak.)
        for setting in settings(utterance) {
            match self.ask(&setting) {
                Err(error) if error.kind() != ErrorKind::InvalidInput => return Err(error),
                _ => {}
            }
        }
        self.ask("SPEAK")?;
        self.given().new.push_back(number);
        self.to.write_all(as_data(&utterance.text).as_bytes())?;
        let taken = self.answer();
        if taken.is_err() {
            self.given().new.retain(|one| *one != number);
        }
        taken.map(drop)
    }

    fn given(&self) -> MutexGuard<'_, Given> {
        self.given.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        // (The listening thread has the other half.)
        let _ = self.to.shutdown(std::net::Shutdown::Both);
    }
}

fn settings(utterance: &Utterance) -> [String; 5] {
    // As Firefox reckons: the service's 100 is 2.5 times as fast, its -100 half as fast.
    let rate = if utterance.rate >= 1.0 { utterance.rate.min(2.5).log10() / 2.5f32.log10() } else { -utterance.rate.max(0.5).log10() / 0.5f32.log10() };
    let voice: String = utterance.voice.chars().filter(|c| !c.is_control()).collect();
    [
        format!("SET SELF SYNTHESIS_VOICE {voice}"),
        // From -100, which is silence. (Firefox has it from 0, which is half as loud.)
        format!("SET SELF VOLUME {}", (utterance.volume * 200.0 - 100.0) as i32),
        format!("SET SELF RATE {}", (rate * 100.0) as i32),
        format!("SET SELF PITCH {}", ((utterance.pitch - 1.0) * 100.0) as i32),
        "SET SELF PRIORITY MESSAGE".to_owned(),
    ]
}

/// A text as the protocol has it: lines, of which one that begins with a dot has another
/// before it, and a dot alone at the end. Whatever a page writes stays text.
fn as_data(text: &str) -> String {
    let mut data = String::with_capacity(text.len() + 8);
    for line in text.replace("\r\n", "\n").split(['\n', '\r']) {
        if line.starts_with('.') {
            data.push('.');
        }
        data.extend(line.chars().map(|c| if c == '\0' { ' ' } else { c }));
        data.push_str("\r\n");
    }
    data + ".\r\n"
}

/// Takes what the service says until it is gone.
fn listen(from: impl BufRead, answers: &Sender<Vec<String>>, given: &Mutex<Given>, tell: Option<&Tell>) {
    let given = || given.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut lines = vec![];
    for line in from.split(b'\n') {
        let Ok(line) = line else { break };
        let line = String::from_utf8_lossy(&line).trim_end_matches('\r').to_owned();
        let last = line.as_bytes().get(3) != Some(&b'-');
        lines.push(line);
        if !last {
            continue;
        }
        let whole = std::mem::take(&mut lines);
        let number = || whole[0].get(4..).and_then(|number| number.trim().parse::<u64>().ok());
        match whole[0].get(..3) {
            // "701-its number", "701-whose", "701 BEGIN".
            Some(code @ ("701" | "702" | "703")) => {
                let Some(theirs) = number() else { continue };
                let said = match code {
                    "701" => Said::Began,
                    // (702 END, 703 CANCELED)
                    _ => Said::Ended,
                };
                let ours = {
                    let mut given = given();
                    let at = given.known.iter().position(|(number, _)| *number == theirs);
                    at.map(|at| if said == Said::Ended { given.known.remove(at).1 } else { given.known[at].1 })
                };
                if let (Some(ours), Some(tell)) = (ours, tell) {
                    tell(ours, said);
                }
            }
            Some(code) if code.starts_with('7') => {}
            code => {
                // "225-its number", "225 OK MESSAGE QUEUED"
                if code == Some("225") {
                    let mut given = given();
                    if let (Some(theirs), Some(ours)) = (number(), given.new.pop_front()) {
                        given.known.push((theirs, ours));
                    }
                }
                if answers.send(whole).is_err() {
                    break;
                }
            }
        }
    }
    let left: Vec<u64> = given().known.drain(..).map(|(_, ours)| ours).collect();
    if let Some(tell) = tell {
        left.into_iter().for_each(|ours| tell(ours, Said::Failed));
    }
}

/// Where the service listens, and whether that is for others to say.
fn address() -> Option<(PathBuf, bool)> {
    if let Ok(address) = std::env::var("SPEECHD_ADDRESS") {
        // (Another computer's, "inet_socket:…", is not gone to.)
        return Some((address.strip_prefix("unix_socket:")?.into(), true));
    }
    let folder = std::env::var_os("XDG_RUNTIME_DIR").filter(|folder| !folder.is_empty())?;
    Some((PathBuf::from(folder).join("speech-dispatcher/speechd.sock"), false))
}

fn connect() -> Result<UnixStream, Error> {
    let (socket, given) = address().ok_or(ErrorKind::NotFound)?;
    match UnixStream::connect(&socket) {
        Err(error) if given => return Err(error),
        Err(_) => {}
        connected => return connected,
    }
    // It is started by the first who wants it (and ends by itself). In the Flatpak it is not
    // there to be started.
    let _ = Command::new("speech-dispatcher")
        .args(["--spawn", "--communication-method", "unix_socket", "--socket-path"])
        .arg(&socket)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    for _ in 0..20 {
        if let Ok(connected) = UnixStream::connect(&socket) {
            return Ok(connected);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    UnixStream::connect(&socket)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn voice(name: &str, lang: &str) -> Voice {
        Voice { name: name.into(), lang: lang.into() }
    }

    #[test]
    fn names_for_pages() {
        assert_eq!(voice("Norwegian Bokmål", "nb").uri(), "urn:moz-tts:speechd:Norwegian%20Bokm%C3%A5l?nb");
        assert_eq!(voice("English (America)", "en-US").uri(), "urn:moz-tts:speechd:English%20(America)?en-US");
    }

    #[test]
    fn a_voice_for_a_language() {
        let voices = [voice("a", "en-US"), voice("b", "en-GB"), voice("c", "de"), voice("d", "enm"), voice("e", "zh-Hans-CN"), voice("f", "en")];
        let best = |lang: &str| best_voice(&voices, lang).map(|voice| voice.name.as_str());
        assert_eq!(best("en-gb"), Some("b"));
        assert_eq!(best("de-AT"), Some("c"));
        assert_eq!(best("en"), Some("f"));
        assert_eq!(best("en-AU"), Some("f"));
        assert_eq!(best("zh-Hans"), Some("e"));
        assert_eq!(best("zh-Hant-TW"), Some("e"));
        assert_eq!((best("xx"), best(""), best("-"), best("ü-x")), (None, None, None, None));
        assert_eq!(best_voice(&voices[..3], "en").map(|voice| voice.name.as_str()), Some("a"));

        // As espeak has them, by the alphabet.
        let voices = ["cmn", "en-029", "en-GB", "en-US", "fr-BE", "fr-CH", "fr-FR", "he", "nb", "pt", "pt-BR", "yue"].map(|lang| voice(lang, lang));
        let best = |lang: &str| best_voice(&voices, lang).map(|voice| voice.name.as_str());
        assert_eq!(
            [best("en"), best("en-NZ"), best("fr"), best("fr-CA"), best("fr-ch")],
            [Some("en-US"), Some("en-US"), Some("fr-FR"), Some("fr-FR"), Some("fr-CH")]
        );
        assert_eq!(
            [best("zh"), best("zh-CN"), best("zh-HK"), best("no"), best("iw"), best("pt-PT")],
            [Some("cmn"), Some("cmn"), Some("yue"), Some("nb"), Some("he"), Some("pt")]
        );
    }

    #[test]
    fn the_plain_voices() {
        let left = plain_ones(["Polish", "Polish+male3", "C++", "Robot+1", "Polish+a+b"].map(|name| voice(name, "pl")).into());
        assert_eq!(left.iter().map(|voice| voice.name.as_str()).collect::<Vec<_>>(), ["Polish", "C++", "Robot+1", "Polish+a+b"]);
    }

    #[test]
    fn a_text_stays_a_text() {
        assert_eq!(as_data("Hello"), "Hello\r\n.\r\n");
        assert_eq!(as_data(""), "\r\n.\r\n");
        // A page that wants to end it early and give an order.
        assert_eq!(as_data("a\r\n.\r\nSTOP ALL"), "a\r\n..\r\nSTOP ALL\r\n.\r\n");
        assert_eq!(as_data("a\r.\rSTOP ALL\n.\n..b"), "a\r\n..\r\nSTOP ALL\r\n..\r\n...b\r\n.\r\n");
        assert_eq!(as_data(".\0"), ".. \r\n.\r\n");
    }

    #[test]
    fn numbers_as_firefox_reckons() {
        let of = |volume, rate, pitch| settings(&Utterance { text: String::new(), voice: "A\r\nSTOP".into(), volume, rate, pitch });
        assert_eq!(
            of(1.0, 1.0, 1.0),
            ["SET SELF SYNTHESIS_VOICE ASTOP", "SET SELF VOLUME 100", "SET SELF RATE 0", "SET SELF PITCH 0", "SET SELF PRIORITY MESSAGE"]
        );
        assert_eq!(of(0.0, 2.0, 0.0)[1..4], ["SET SELF VOLUME -100", "SET SELF RATE 75", "SET SELF PITCH -100"]);
        assert_eq!(of(0.5, 10.0, 1.5)[1..4], ["SET SELF VOLUME 0", "SET SELF RATE 100", "SET SELF PITCH 50"]);
        assert_eq!(of(0.5, 0.1, 2.0)[2..4], ["SET SELF RATE -100", "SET SELF PITCH 100"]);
    }

    #[test]
    fn what_the_service_says() {
        let given = Mutex::new(Given { new: VecDeque::from([7, 8]), known: vec![] });
        let (answer, answers) = channel();
        let said = Arc::new(Mutex::new(vec![]));
        let heard = said.clone();
        let tell: Tell = Arc::new(move |number, what| heard.lock().unwrap().push((number, what)));
        let text = "208 OK CLIENT NAME SET\r\n225-41\r\n225 OK MESSAGE QUEUED\r\n701-41\r\n701-1\r\n701 BEGIN\r\n225-42\r\n225 OK MESSAGE QUEUED\r\n\
                    700-41\r\n700-1\r\n700-mark\r\n700 INDEX MARK\r\n704-41\r\n704-1\r\n704 PAUSED\r\n705-41\r\n705-1\r\n705 RESUMED\r\n702-41\r\n702-1\r\n702 END\r\n703-99\r\n703-1\r\n703 CANCELED\r\n\r\n";
        listen(text.as_bytes(), &answer, &given, Some(&tell));
        // (The second is still to be said when the service goes.)
        assert_eq!(*said.lock().unwrap(), [(7, Said::Began), (7, Said::Ended), (8, Said::Failed)]);
        assert_eq!(answers.try_iter().map(|lines| lines.len()).collect::<Vec<_>>(), [1, 2, 2, 1]);
    }
}
