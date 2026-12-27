//! The models that turn speech into text on this computer, for pages that listen
//! (`SpeechRecognition`, crates/kweb-dictation): which there are, for which languages, and
//! getting them.
//!
//! They are Firefox's, from Mozilla's model hub: one for English, one for all the others. Which
//! files they are is fixed here, with their size and SHA-256: what comes is that file, or it is
//! thrown away. (Firefox itself takes whatever is at the address, "main". When Mozilla puts
//! another file there, this has to be brought up to date with it.) A model is downloaded only
//! once the user has said yes to it (`crates/kite/src/dictation.rs`).
//!
//! They are kept in Kite's data folder, for all its profiles (`speech-models/`).

use anyhow::{anyhow, bail, Context};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

const HUB: &str = "https://model-hub.mozilla.org/";
const USER_AGENT: &str = concat!("Kite/", env!("CARGO_PKG_VERSION"));

#[derive(Debug, PartialEq)]
pub struct Model {
    pub id: &'static str,
    /// As its makers call it.
    pub name: &'static str,
    /// On the hub.
    path: &'static str,
    pub size: u64,
    sha256: &'static str,
    /// Spelled as the model wants them.
    languages: &'static [&'static str],
}

/// In the order in which they are asked for a language (as Firefox has them).
pub static MODELS: [Model; 2] = [
    Model {
        id: "english",
        name: "Parakeet Realtime EOU 120M v1",
        path: "speech-recognition/parakeet/main/realtime_eou_120m-v1-q5_k.gguf",
        size: 141_151_648,
        sha256: "e6e83c13a41751d6130cde836690304cbc143347bdf12577e419018df2235398",
        languages: &["en"],
    },
    Model {
        id: "multilingual",
        name: "Nemotron 3.5 ASR Streaming 0.6B",
        path: "speech-recognition/parakeet/main/nemotron-3.5-asr-streaming-0.6b-q5_k.gguf",
        size: 784_801_888,
        sha256: "7bb14605a707f821560952521034002c91653d676272a80dca0cd2aa886d0ab2",
        languages: MANY,
    },
];

#[rustfmt::skip]
const MANY: &[&str] = &[
    "en-US", "en", "en-GB", "es-ES", "es-US", "es", "zh-CN", "zh-ZH", "zh-TW", "hi-IN", "hi", "hi-HI", "ar-AR", "ar", "fr-FR", "fr", "de-DE", "de",
    "ja-JP", "ja-JA", "ru-RU", "ru", "pt-BR", "pt-PT", "pt", "ko-KR", "ko", "ko-KO", "it-IT", "it", "nl-NL", "nl", "pl-PL", "pl", "tr-TR", "tr",
    "uk-UA", "uk", "ro-RO", "ro", "el-GR", "el", "cs-CZ", "cs", "hu-HU", "hu", "sv-SE", "sv", "da-DK", "da", "fi-FI", "fi", "no-NO", "no", "nb-NO",
    "nb", "nn-NO", "nn", "sk-SK", "sk", "hr-HR", "hr", "bg-BG", "bg", "lt-LT", "lt", "et-EE", "et", "lv-LV", "lv", "sl-SI", "sl", "th-TH", "vi-VN",
    "id-ID", "ms-MY", "bn-IN", "ur-PK", "fa-IR", "ta-IN", "te-IN", "mr-IN", "gu-IN", "kn-IN", "ml-IN", "si-LK", "ne-NP", "km-KH", "sw-KE", "am-ET",
    "ha-NG", "zu-ZA", "yo-NG", "ig-NG", "af-ZA", "rw-RW", "so-SO", "ny-MW", "ln-CD", "or-KE", "he-IL", "ku-TR", "az-AZ", "ka-GE", "hy-AM", "uz-UZ",
    "tg-TJ", "ky-KG", "qu-PE", "ay-BO", "gn-PY", "nah-MX", "mi-NZ", "haw-US", "sm-WS", "to-TO", "fr-CA", "mt-MT",
];

pub fn model(id: &str) -> Option<&'static Model> {
    MODELS.iter().find(|model| model.id == id)
}

/// The model for a language (as BCP 47 has it), and what that calls it: as Firefox finds them.
pub fn for_language(language: &str) -> Option<(&'static Model, &'static str)> {
    MODELS.iter().find_map(|model| Some((model, model.calls(language)?)))
}

impl Model {
    fn calls(&self, language: &str) -> Option<&'static str> {
        let mut parts = language.split('-').peekable();
        let base = parts.next().filter(|base| !base.is_empty())?.to_ascii_lowercase();
        // (With a calendar or something of somebody's own said as well there is none in Firefox.)
        if language.split('-').any(|part| part.len() == 1) {
            return None;
        }
        let script = parts.next_if(|part| part.len() == 4 && part.bytes().all(|c| c.is_ascii_alphabetic()));
        let region = parts.next_if(|part| part.len() == 2 || (part.len() == 3 && part.bytes().all(|c| c.is_ascii_digit())));
        let is = |wanted: &str| self.languages.iter().copied().find(|own| own.eq_ignore_ascii_case(wanted));
        if base == "zh" {
            // (Written in the way of Taiwan and Hong Kong, or of the mainland.)
            let traditional = match script {
                Some(script) => script.eq_ignore_ascii_case("Hant"),
                None => region.is_some_and(|region| ["TW", "HK", "MO"].iter().any(|one| one.eq_ignore_ascii_case(region))),
            };
            return is(if traditional { "zh-TW" } else { "zh-CN" });
        }
        region
            .and_then(|region| is(&format!("{base}-{region}")))
            .or_else(|| is(&base))
            .or_else(|| self.languages.iter().copied().find(|own| own.split('-').next() == Some(&base)))
    }

    /// (With what it is in it: another file of that name is another one here.)
    fn file(&self) -> String {
        format!("{}-{}", &self.sha256[..12], self.path.rsplit('/').next().unwrap_or(self.id))
    }
}

/// Where the models are.
pub struct Store(PathBuf);

/// What there is of one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Here {
    No,
    /// So many bytes, of a download that did not come to its end.
    Part(u64),
    Yes,
}

impl Store {
    pub fn of_kite() -> anyhow::Result<Self> {
        Ok(Self(crate::paths::base_dir()?.join("speech-models")))
    }

    pub fn at(folder: PathBuf) -> Self {
        Self(folder)
    }

    pub fn has(&self, model: &Model) -> Here {
        let size = |path: PathBuf| std::fs::metadata(path).ok().filter(|data| data.is_file()).map(|data| data.len());
        if size(self.place(model)) == Some(model.size) {
            return Here::Yes;
        }
        size(self.part(model)).filter(|size| *size > 0).map_or(Here::No, Here::Part)
    }

    pub fn open(&self, model: &Model) -> std::io::Result<File> {
        File::open(self.place(model))
    }

    fn place(&self, model: &Model) -> PathBuf {
        self.0.join(model.file())
    }

    fn part(&self, model: &Model) -> PathBuf {
        self.0.join(model.file() + ".part")
    }

    /// Removes the model, and what there is of a download of it.
    pub fn remove(&self, model: &Model) -> anyhow::Result<()> {
        for path in [self.place(model), self.part(model)] {
            match std::fs::remove_file(&path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e).with_context(|| format!("{} can't be removed", path.display())),
                _ => {}
            }
        }
        // (With its last file.)
        let _ = std::fs::remove_dir(&self.0);
        Ok(())
    }

    /// Removes models that an older Kite had and this one doesn't use.
    pub fn tidy(&self) {
        let ours: Vec<String> = MODELS.iter().flat_map(|model| [model.file(), model.file() + ".part"]).collect();
        for entry in std::fs::read_dir(&self.0).into_iter().flatten().flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if (name.ends_with(".gguf") || name.ends_with(".gguf.part")) && !ours.iter().any(|own| *own == name) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }

    /// Downloads a model. `progress(done, total)` in bytes as it goes; `stop` ends it, and then
    /// nothing is left of it. What a download that failed has got is kept for the next one.
    pub fn download(&self, model: &Model, progress: &mut dyn FnMut(u64, u64), stop: &AtomicBool) -> anyhow::Result<()> {
        // (A test's stand-in. The file has to be the right one all the same.)
        let test = std::env::var("KITE_TEST_SPEECH_MODELS").ok().filter(|hub| hub.starts_with("http://127.0.0.1:"));
        // (Through the proxy that is set, if one is. No one answer is waited for longer than a
        // minute: what has come by then is kept, and the rest is asked for again.)
        let agent = crate::net::config().timeout_global(Some(Duration::from_secs(60))).https_only(test.is_none()).build().into();
        self.fetch(&agent, test.as_deref().unwrap_or(HUB), model, Duration::from_secs(2), progress, stop)
    }

    fn fetch(
        &self,
        agent: &ureq::Agent,
        hub: &str,
        model: &Model,
        wait: Duration,
        progress: &mut dyn FnMut(u64, u64),
        stop: &AtomicBool,
    ) -> anyhow::Result<()> {
        crate::util::private_dir(&self.0).with_context(|| format!("{} can't be made", self.0.display()))?;
        let (url, part) = (format!("{hub}{}", model.path), self.part(model));
        let mut file = File::options().read(true).write(true).create(true).truncate(false).open(&part)?;
        if file.try_lock().is_err() {
            bail!("another Kite is downloading it just now");
        }
        if let Here::Yes = self.has(model) {
            let _ = std::fs::remove_file(&part);
            return Ok(());
        }
        let mut done = file.seek(SeekFrom::End(0))?;
        if done > model.size {
            (done, _) = (0, file.set_len(0)?);
        }
        progress(done, model.size);
        let mut failed_in_a_row = 0;
        while done < model.size {
            let before = done;
            let outcome = piece(agent, &url, model, &mut file, &mut done, progress, stop);
            if stop.load(Ordering::Relaxed) {
                let _ = std::fs::remove_file(&part);
                let _ = std::fs::remove_dir(&self.0);
                bail!("stopped");
            }
            let Err(trouble) = outcome else { continue };
            match trouble {
                Trouble::Here(why) => {
                    // (A full disk, most likely: not to be left so.)
                    let _ = std::fs::remove_file(&part);
                    return Err(why);
                }
                Trouble::There(why) => return Err(why),
                Trouble::OnTheWay(why) => {
                    failed_in_a_row = if done > before { 0 } else { failed_in_a_row + 1 };
                    log::info!("the speech model {}, at {done} of {}: {why:#}", model.id, model.size);
                    if failed_in_a_row >= 5 {
                        return Err(why);
                    }
                    if done == before {
                        sleep(wait * failed_in_a_row, stop);
                    }
                }
            }
        }
        file.sync_all()?;
        if hash(&mut file)? != model.sha256 {
            let _ = std::fs::remove_file(&part);
            bail!("what came is not the file expected: its SHA-256 is another");
        }
        std::fs::rename(&part, self.place(model)).with_context(|| format!("{} can't be made", self.place(model).display()))
    }
}

fn sleep(time: Duration, stop: &AtomicBool) {
    let until = std::time::Instant::now() + time;
    while std::time::Instant::now() < until && !stop.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn hash(file: &mut File) -> std::io::Result<String> {
    file.seek(SeekFrom::Start(0))?;
    let mut hash = Sha256::new();
    std::io::copy(file, &mut hash)?;
    Ok(hash.finalize().iter().map(|byte| format!("{byte:02x}")).collect())
}

enum Trouble {
    /// It is no use to ask again.
    There(anyhow::Error),
    /// The connection broke, or the server is not well: it may go on in a moment.
    OnTheWay(anyhow::Error),
    /// With the file.
    Here(anyhow::Error),
}

/// Asks for what is still missing, and takes as much of it as comes.
fn piece(
    agent: &ureq::Agent,
    url: &str,
    model: &Model,
    file: &mut File,
    done: &mut u64,
    progress: &mut dyn FnMut(u64, u64),
    stop: &AtomicBool,
) -> Result<(), Trouble> {
    let mut request = agent.get(url).header("User-Agent", USER_AGENT);
    if *done > 0 {
        request = request.header("Range", &format!("bytes={done}-"));
    }
    let mut response = request.call().map_err(|e| match e {
        ureq::Error::StatusCode(code) if (400..500).contains(&code) && ![408, 425, 429].contains(&code) => Trouble::There(e.into()),
        e => Trouble::OnTheWay(e.into()),
    })?;
    // (All of it again, from a server that has no parts.)
    let from = if response.status().as_u16() == 206 {
        let range = response.headers().get("Content-Range").and_then(|range| range.to_str().ok()).unwrap_or_default();
        let from = range.strip_prefix("bytes ").and_then(|range| range.split('-').next()).and_then(|from| from.parse().ok());
        from.filter(|from: &u64| *from <= *done).ok_or_else(|| Trouble::There(anyhow!("the server gives another part: {range}")))?
    } else {
        0
    };
    file.seek(SeekFrom::Start(from)).map_err(|e| Trouble::Here(e.into()))?;
    *done = from;
    let mut reader = response.body_mut().with_config().limit(u64::MAX).reader();
    let mut buffer = vec![0u8; 256 * 1024];
    loop {
        if stop.load(Ordering::Relaxed) {
            return Ok(());
        }
        let n = reader.read(&mut buffer).map_err(|e| Trouble::OnTheWay(e.into()))?;
        if n == 0 {
            break;
        }
        if *done + n as u64 > model.size {
            let _ = file.set_len(0);
            return Err(Trouble::There(anyhow!("what comes is not the file expected: it is longer than {} bytes", model.size)));
        }
        file.write_all(&buffer[..n]).map_err(|e| Trouble::Here(e.into()))?;
        *done += n as u64;
        progress(*done, model.size);
    }
    if *done < model.size {
        return Err(Trouble::OnTheWay(anyhow!("the connection ended at {done} of {} bytes", model.size)));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    #[test]
    fn languages_find_their_model() {
        let of = |language: &str| for_language(language).map(|(model, own)| (model.id, own));
        for english in ["en", "en-US", "EN-gb", "en-Latn-AU", "en-US-posix"] {
            assert_eq!(of(english), Some(("english", "en")), "{english}");
        }
        for (asked, own) in [
            ("de", "de"),
            ("de-DE", "de-DE"),
            ("de-AT", "de"),
            ("de-CH-1996", "de"),
            ("es-MX", "es"),
            ("es-us", "es-US"),
            ("fr-CA", "fr-CA"),
            ("pt-AO", "pt"),
            ("no", "no"),
            ("zh", "zh-CN"),
            ("zh-SG", "zh-CN"),
            ("zh-HK", "zh-TW"),
            ("zh-Hant", "zh-TW"),
            ("zh-Hans-HK", "zh-CN"),
            ("th", "th-TH"),
            ("bn-BD", "bn-IN"),
            ("sw-TZ", "sw-KE"),
            ("he", "he-IL"),
            ("nah", "nah-MX"),
        ] {
            assert_eq!(of(asked), Some(("multilingual", own)), "{asked}");
        }
        for none in ["", "tlh", "ca", "is", "deu", "x-de", "und", "iw", "en-US-x-twain", "en-u-ca-buddhist"] {
            assert_eq!(of(none), None, "{none}");
        }
    }

    #[test]
    fn what_is_offered_is_whole() {
        for model in &MODELS {
            assert!(model.sha256.len() == 64 && model.size > 100_000_000 && model.path.ends_with(".gguf"));
        }
        assert_ne!(MODELS[0].file(), MODELS[1].file());
    }

    fn a_model(bytes: &[u8]) -> Model {
        let sha256: String = Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect();
        Model { id: "test", name: "Test", path: "models/test.gguf", size: bytes.len() as u64, sha256: sha256.leak(), languages: &["en"] }
    }

    /// What the server does with one request: how much of the rest it sends before it hangs up,
    /// or a status alone.
    enum Does {
        Sends(usize),
        NoParts,
        Says(&'static str),
    }

    /// The address, and the ranges asked for.
    fn serve(bytes: Vec<u8>, answers: Vec<Does>) -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/", listener.local_addr().unwrap());
        let asked: Arc<Mutex<Vec<String>>> = Arc::default();
        let notes = asked.clone();
        std::thread::spawn(move || {
            for answer in answers {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = [0; 4096];
                let n = stream.read(&mut request).unwrap_or(0);
                let request = String::from_utf8_lossy(&request[..n]).to_ascii_lowercase();
                assert!(request.starts_with("get /models/test.gguf ") && request.contains("user-agent: kite/"), "{request}");
                let range = request.lines().find_map(|line| line.strip_prefix("range: bytes=")).unwrap_or("").to_owned();
                let from: usize = range.trim_end_matches('-').parse().unwrap_or(0);
                notes.lock().unwrap().push(range);
                let rest = &bytes[from..];
                let _ = match answer {
                    Does::Sends(most) => {
                        let (status, more) = if from > 0 {
                            ("206 Partial Content", format!("Content-Range: bytes {from}-{}/{}\r\n", bytes.len() - 1, bytes.len()))
                        } else {
                            ("200 OK", String::new())
                        };
                        let _ = write!(stream, "HTTP/1.1 {status}\r\n{more}Content-Length: {}\r\nConnection: close\r\n\r\n", rest.len());
                        stream.write_all(&rest[..most.min(rest.len())])
                    }
                    Does::NoParts => {
                        let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", bytes.len());
                        stream.write_all(&bytes)
                    }
                    Does::Says(status) => write!(stream, "HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"),
                };
            }
        });
        (address, asked)
    }

    fn get(store: &Store, hub: &str, model: &Model) -> anyhow::Result<Vec<(u64, u64)>> {
        let mut seen = Vec::new();
        store.fetch(&ureq::Agent::new_with_defaults(), hub, model, Duration::ZERO, &mut |done, total| seen.push((done, total)), &AtomicBool::new(false))?;
        Ok(seen)
    }

    fn names(store: &Store) -> Vec<String> {
        let mut names: Vec<_> = std::fs::read_dir(&store.0).into_iter().flatten().flatten().map(|entry| entry.file_name().into_string().unwrap()).collect();
        names.sort();
        names
    }

    fn bytes() -> Vec<u8> {
        (0..700_000u32).map(|n| (n.wrapping_mul(7919) >> 5) as u8).collect()
    }

    #[test]
    fn a_broken_download_goes_on() {
        let base = tempfile::tempdir().unwrap();
        let store = Store::at(base.path().join("speech-models"));
        let (bytes, model) = (bytes(), a_model(&bytes()));
        assert_eq!(store.has(&model), Here::No);
        let (hub, asked) = serve(bytes.clone(), vec![Does::Sends(300_000), Does::Says("503 Busy"), Does::Sends(100_000), Does::Sends(1 << 30)]);
        let seen = get(&store, &hub, &model).unwrap();
        assert_eq!((seen.first(), seen.last()), (Some(&(0, model.size)), Some(&(model.size, model.size))));
        assert_eq!(*asked.lock().unwrap(), ["", "300000-", "300000-", "400000-"]);
        assert_eq!((store.has(&model), names(&store)), (Here::Yes, vec![model.file()]));
        assert_eq!(hash(&mut store.open(&model).unwrap()).unwrap(), model.sha256);
        // Asked for once more, it is just there.
        assert!(get(&store, "http://127.0.0.1:1/", &model).is_ok());
        store.remove(&model).unwrap();
        assert!(!store.0.exists() && store.has(&model) == Here::No);
        store.remove(&model).unwrap();
    }

    #[test]
    fn what_failed_is_kept_for_the_next_time() {
        let base = tempfile::tempdir().unwrap();
        let store = Store::at(base.path().join("speech-models"));
        let (bytes, model) = (bytes(), a_model(&bytes()));
        let mut answers = vec![Does::Sends(250_000)];
        answers.extend((0..5).map(|_| Does::Says("500 No")));
        let (hub, _) = serve(bytes.clone(), answers);
        assert!(get(&store, &hub, &model).is_err());
        assert_eq!(store.has(&model), Here::Part(250_000));
        // From a server that has no parts, all of it.
        let (hub, asked) = serve(bytes.clone(), vec![Does::NoParts]);
        get(&store, &hub, &model).unwrap();
        assert_eq!((asked.lock().unwrap().as_slice(), store.has(&model)), (["250000-".to_owned()].as_slice(), Here::Yes));
        // One that isn't there is not asked for again and again.
        store.remove(&model).unwrap();
        let (hub, asked) = serve(bytes, vec![Does::Says("404 Not Found")]);
        assert!(get(&store, &hub, &model).is_err() && asked.lock().unwrap().len() == 1);
    }

    #[test]
    fn another_file_is_thrown_away() {
        let base = tempfile::tempdir().unwrap();
        let store = Store::at(base.path().join("speech-models"));
        let (bytes, model) = (bytes(), a_model(&bytes()));
        let mut damaged = bytes.clone();
        damaged[1000] ^= 1;
        for (what, words) in [(damaged, "SHA-256"), ([bytes.clone(), vec![0; 10]].concat(), "longer")] {
            let (hub, _) = serve(what, vec![Does::Sends(1 << 30)]);
            let e = get(&store, &hub, &model).unwrap_err();
            assert!(e.to_string().contains(words), "{e}");
            assert_eq!(store.has(&model), Here::No);
        }
    }

    #[test]
    fn stopped_it_leaves_nothing() {
        let base = tempfile::tempdir().unwrap();
        let store = Store::at(base.path().join("speech-models"));
        let (bytes, model) = (bytes(), a_model(&bytes()));
        let (hub, _) = serve(bytes, vec![Does::Sends(1 << 30)]);
        let stop = AtomicBool::new(false);
        let mut progress = |done, _| stop.store(done > 0, Ordering::Relaxed);
        assert!(store.fetch(&ureq::Agent::new_with_defaults(), &hub, &model, Duration::ZERO, &mut progress, &stop).is_err());
        assert!(!store.0.exists());
    }

    #[test]
    fn two_do_not_download_the_same() {
        let base = tempfile::tempdir().unwrap();
        let store = Store::at(base.path().join("speech-models"));
        let model = a_model(&bytes());
        std::fs::create_dir_all(&store.0).unwrap();
        let other = File::create(store.part(&model)).unwrap();
        other.try_lock().unwrap();
        assert!(get(&store, "http://127.0.0.1:1/", &model).unwrap_err().to_string().contains("another Kite"));
        // Files of an older Kite's are cleared away, others not.
        std::fs::write(store.0.join("0123-old.gguf"), "x").unwrap();
        std::fs::write(store.0.join("notes.txt"), "x").unwrap();
        store.tidy();
        assert_eq!(names(&store), ["notes.txt"]);
    }
}
