//! QtWebEngine's spelling dictionaries. It has a format of its own (`.bdic`), and finds
//! them in one folder, by the names of their files.
//!
//! A distribution that has QtWebEngine has such a folder, filled from its Hunspell packages,
//! and so does the Flatpak. On others an AppImage found none, and QtWebEngine's pages were
//! not checked (GitHub issue #15). But nearly every system has Hunspell's own dictionaries,
//! which kweb reads as they are. So the AppImage carries QtWebEngine's converter
//! (`qwebengine_convert_dict`), and Kite makes those it needs from them, in its cache folder:
//! once each (up to half a second, on a thread of its own), and again when the system's
//! has changed.

use std::path::Path;
#[cfg(feature = "kweb")]
use std::path::PathBuf;

const FOLDER: &str = "QTWEBENGINE_DICTIONARIES_PATH";

/// Names QtWebEngine the folder. (Before it starts, and any other thread is there.)
pub fn init() {
    if let Some(folder) = kite_core::util::spell_dictionary_dir() {
        std::env::set_var(FOLDER, folder);
        return;
    }
    #[cfg(feature = "kweb")]
    if let Some(own) = Converted::here() {
        std::env::set_var(FOLDER, &own.folder);
        let _ = OWN.set(own);
    }
}

/// The languages that QtWebEngine has a dictionary for, or can have one made for.
pub fn names() -> Vec<String> {
    #[cfg(feature = "kweb")]
    if OWN.get().is_some() {
        return kweb::spelling::dictionaries::installed().into_keys().collect();
    }
    kite_core::util::spell_dictionary_dir().map(|folder| kite_core::util::spell_dictionaries(&folder)).unwrap_or_default()
}

/// Those of `languages` (from `names`) whose dictionary is there. With `make`, the others
/// are made meanwhile, and `made` is called (on another thread) when there are more.
pub fn ready(languages: Vec<String>, make: bool, made: impl FnOnce() + Send + 'static) -> Vec<String> {
    #[cfg(feature = "kweb")]
    if let Some(own) = OWN.get() {
        return own.ready(languages, &kweb::spelling::dictionaries::installed(), make, made);
    }
    let _ = (make, made);
    languages
}

#[cfg(feature = "kweb")]
static OWN: std::sync::OnceLock<Converted> = std::sync::OnceLock::new();

/// Dictionaries made from Hunspell's. Each has the time of the one it was made from, by which
/// it is known to be of that one. (Not a later one: a package's files are as old as the
/// package, so an update can be older than what was made before it.)
#[cfg(feature = "kweb")]
struct Converted {
    converter: PathBuf,
    folder: PathBuf,
    /// Those made, or tried, since Kite started: once is enough, whatever became of it.
    tried: std::sync::Mutex<std::collections::HashSet<String>>,
}

#[cfg(feature = "kweb")]
impl Converted {
    /// With the converter that the AppImage has, if this is one.
    fn here() -> Option<Self> {
        // (`usr/bin/kite`, or the loader in `usr/glibc` on a system with an older glibc.)
        let converter = std::env::current_exe().ok()?.parent()?.parent()?.join("libexec/qwebengine_convert_dict");
        let folder = crate::containers::cache_root()?.join("dictionaries");
        if !converter.is_file() {
            return None;
        }
        // (QtWebEngine looks for the folder once.)
        std::fs::create_dir_all(&folder).inspect_err(|error| log::warn!("spelling: {}: {error}", folder.display())).ok()?;
        Some(Self::new(converter, folder))
    }

    fn new(converter: PathBuf, folder: PathBuf) -> Self {
        Self { converter, folder, tried: Default::default() }
    }

    fn file(&self, name: &str) -> PathBuf {
        self.folder.join(format!("{name}.bdic"))
    }

    fn ready(
        &'static self,
        languages: Vec<String>,
        installed: &std::collections::BTreeMap<String, PathBuf>,
        make: bool,
        made: impl FnOnce() + Send + 'static,
    ) -> Vec<String> {
        let is_there = |name: &String| self.file(name).is_file();
        let is_of = |name: &String, source: &Path| std::fs::metadata(self.file(name)).and_then(|file| file.modified()).ok() == changed(source);
        if make {
            let mut tried = self.tried.lock().unwrap_or_else(|e| e.into_inner());
            let mut missing = Vec::new();
            for name in &languages {
                if let Some(source) = installed.get(name).filter(|source| !is_of(name, source)) {
                    if tried.insert(name.clone()) {
                        missing.push((name.clone(), source.clone()));
                    }
                }
            }
            if !missing.is_empty() {
                std::thread::spawn(move || {
                    let done = missing.iter().filter(|(name, source)| self.convert(name, source)).count();
                    if done > 0 {
                        made();
                    }
                });
            }
        }
        languages.into_iter().filter(is_there).collect()
    }

    /// Whether there is a dictionary `name` now, made from `source` (its `.dic`).
    fn convert(&self, name: &str, source: &Path) -> bool {
        let began = std::time::Instant::now();
        match self.make(name, source) {
            Ok(()) => log::info!("spelling: the dictionary {name} made for QtWebEngine in {} ms", began.elapsed().as_millis()),
            Err(error) => {
                log::warn!("spelling: no dictionary for QtWebEngine from {}: {error}", source.display());
                return false;
            }
        }
        true
    }

    fn make(&self, name: &str, source: &Path) -> std::io::Result<()> {
        let work = tempfile::tempdir()?;
        let (words, made) = (work.path().join(format!("{name}.dic")), work.path().join(format!("{name}.bdic")));
        std::os::unix::fs::symlink(source, &words)?;
        std::fs::write(words.with_extension("aff"), for_the_converter(&std::fs::read(source.with_extension("aff"))?))?;
        let said = std::process::Command::new(&self.converter).args([&words, &made]).stdin(std::process::Stdio::null()).output()?;
        if !said.status.success() {
            let text = [said.stdout, said.stderr].concat();
            let last = String::from_utf8_lossy(&text).lines().rfind(|line| !line.trim().is_empty()).unwrap_or_default().to_owned();
            return Err(std::io::Error::other(format!("{}: {last}", said.status)));
        }
        let file = self.file(name);
        kite_core::util::write_atomic(&file, &std::fs::read(made)?)?;
        changed(source).map_or(Ok(()), |time| std::fs::File::options().write(true).open(&file)?.set_modified(time))
    }
}

/// An `.aff` file without what the converter ends at. (All 99 of LibreOffice's dictionaries
/// can be made so.) `IGNORE`, in the Arabic, Hungarian and Ukrainian ones, names accents and
/// the like that people mostly leave out: a word written with them is then taken for a wrong
/// one. And between the parts of a `REP` it knows a space only, where the Bengali one has tabs.
#[cfg(feature = "kweb")]
fn for_the_converter(affixes: &[u8]) -> Vec<u8> {
    let mut kept = Vec::with_capacity(affixes.len());
    for line in affixes.split_inclusive(|byte| *byte == b'\n').filter(|line| !line.starts_with(b"IGNORE")) {
        let spaces = line.starts_with(b"REP");
        kept.extend(line.iter().map(|byte| if spaces && *byte == b'\t' { b' ' } else { *byte }));
    }
    kept
}

/// When a Hunspell dictionary was last changed: the later of its two files.
#[cfg(feature = "kweb")]
fn changed(source: &Path) -> Option<std::time::SystemTime> {
    let time = |file: &Path| std::fs::metadata(file).and_then(|file| file.modified()).ok();
    time(source).max(time(&source.with_extension("aff")))
}

#[cfg(all(test, feature = "kweb"))]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::os::unix::fs::PermissionsExt;
    use std::sync::mpsc;
    use std::time::{Duration, SystemTime};

    /// A stand-in for the converter: both files in one, and "de" is one it can't do.
    const CONVERTER: &str = "#!/bin/sh\ncase \"$1\" in */de.dic) echo 'not that one' >&2; exit 1;; esac\ncat \"${1%.dic}.aff\" \"$1\" > \"$2\"\n";

    struct Place {
        _folder: tempfile::TempDir,
        installed: BTreeMap<String, PathBuf>,
        converted: &'static Converted,
    }

    fn place() -> Place {
        let folder = tempfile::tempdir().unwrap();
        let (hunspell, own, converter) = (folder.path().join("hunspell"), folder.path().join("own"), folder.path().join("convert"));
        for folder in [&hunspell, &own] {
            std::fs::create_dir(folder).unwrap();
        }
        std::fs::write(&converter, CONVERTER).unwrap();
        std::fs::set_permissions(&converter, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut installed = BTreeMap::new();
        for name in ["en_US", "de", "uk_UA"] {
            let words = hunspell.join(format!("{name}.dic"));
            std::fs::write(&words, "1\nword\n").unwrap();
            std::fs::write(words.with_extension("aff"), "SET UTF-8\nIGNORE '\nMAP\t1\nREP\ta\tb\n").unwrap();
            installed.insert(name.to_owned(), words);
        }
        Place { installed, converted: Box::leak(Box::new(Converted::new(converter, own))), _folder: folder }
    }

    impl Place {
        /// What is ready at once, and whether more is made after that.
        fn ask(&self, languages: &[&str]) -> (Vec<String>, bool) {
            let (tell, told) = mpsc::channel();
            let languages = languages.iter().map(|name| name.to_string()).collect();
            let ready = self.converted.ready(languages, &self.installed, true, move || tell.send(()).unwrap());
            (ready, told.recv_timeout(Duration::from_secs(20)).is_ok())
        }
        /// The same, as at Kite's next start.
        fn start_again(&mut self) {
            self.converted = Box::leak(Box::new(Converted::new(self.converted.converter.clone(), self.converted.folder.clone())));
        }
    }

    #[test]
    fn a_dictionary_is_made_once_and_again_when_the_systems_has_changed() {
        let mut place = place();
        assert_eq!(place.ask(&["en_US"]), (vec![], true), "none yet, and one in a moment");
        assert_eq!(
            std::fs::read_to_string(place.converted.file("en_US")).unwrap(),
            "SET UTF-8\nMAP\t1\nREP a b\n1\nword\n",
            "without what the converter can't do"
        );
        assert_eq!(place.ask(&["en_US"]), (vec!["en_US".to_owned()], false));
        place.start_again();
        assert_eq!(place.ask(&["en_US"]), (vec!["en_US".to_owned()], false), "it is kept");

        // An update of the system's, from a package older than what was made here.
        let words = &place.installed["en_US"];
        std::fs::write(words, "2\nword\nother\n").unwrap();
        let old = SystemTime::now() - Duration::from_secs(1_000_000);
        for file in [words.clone(), words.with_extension("aff")] {
            std::fs::File::options().write(true).open(file).unwrap().set_modified(old).unwrap();
        }
        place.start_again();
        assert_eq!(place.ask(&["en_US"]), (vec!["en_US".to_owned()], true), "the old one until the new one is made");
        assert!(std::fs::read_to_string(place.converted.file("en_US")).unwrap().contains("other"));
    }

    #[test]
    fn one_that_cant_be_made_is_tried_once_a_start() {
        let mut place = place();
        assert_eq!(place.ask(&["de", "uk_UA"]), (vec![], true), "the other one is made");
        assert_eq!(place.ask(&["de", "uk_UA"]), (vec!["uk_UA".to_owned()], false));
        place.start_again();
        assert_eq!(place.ask(&["de"]), (vec![], false));
    }

    #[test]
    fn nothing_is_made_that_isnt_asked_for() {
        let place = place();
        let ready = place.converted.ready(vec!["en_US".to_owned()], &place.installed, false, || panic!("made, with the check off"));
        assert!(ready.is_empty() && std::fs::read_dir(&place.converted.folder).unwrap().next().is_none());
        // (A folder that is gone, say: no dictionary, and no trying without end.)
        std::fs::remove_dir(&place.converted.folder).unwrap();
        std::fs::write(&place.converted.folder, "").unwrap();
        assert_eq!(place.ask(&["en_US"]), (vec![], false));
        assert_eq!(place.ask(&["en_US"]), (vec![], false));
    }
}
