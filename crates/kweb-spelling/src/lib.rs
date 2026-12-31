//! Spelling in what is typed in kweb's pages, by the Hunspell dictionaries that the system
//! has for all its programs.
//!
//! The browser says which dictionaries are used ([`configure`]); the document's script thread
//! asks which words of a text are not known ([`misspelled`]) as it is typed, and the menu for
//! such a word what it might have been ([`suggestions`]). Nothing leaves the computer. The
//! dictionaries are read once something is to be checked, on a thread of its own, since a
//! large one takes a moment; until then there is no answer, and it is asked again.
//!
//! They are read once, in the browser's own process: pages in processes of their own ask there.

pub mod dictionaries;
mod words;

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use dictionaries::Dictionary;
use kweb_bridge::{role, Known, Question, Role, Setting};

/// What is checked, and by what.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Settings {
    /// The dictionaries' files (`….dic`, with an `….aff` beside each). A word is right if one
    /// of them knows it.
    pub dictionaries: Vec<PathBuf>,
    /// Words of the user's own.
    pub words: Vec<String>,
}

enum Reading {
    NotYet,
    Now,
    Done(Arc<Vec<Dictionary>>),
}

struct State {
    settings: Option<Settings>,
    reading: Reading,
    checker: Option<Arc<Checker>>,
    /// Who waits to hear that the answers may be others, by the number each gave itself.
    waiting: Vec<(u64, Box<dyn FnOnce() + Send>)>,
}

static STATE: Mutex<State> = Mutex::new(State { settings: None, reading: Reading::NotYet, checker: None, waiting: vec![] });
/// (Asked for each time a page is drawn, so without the lock.) 0 while nothing is checked.
static GENERATION: AtomicU64 = AtomicU64::new(0);
static LAST_GENERATION: AtomicU64 = AtomicU64::new(0);

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// What a page process has of this.
pub fn known(known: &mut Known) {
    known.settings.push(&GENERATION_NOW);
    known.heard.push(&MISSPELLED);
}

/// [`GENERATION`], for page processes.
static GENERATION_NOW: Setting<u64> = Setting::with("spelling", |generation| {
    if role() == Role::Page {
        new_generation(state(), *generation);
    }
});
static MISSPELLED: Question<String, Option<Vec<Range<u32>>>> = Question::with_slow("misspelled words", |text| misspelled(&text));

/// The answers may be others from now on: whoever waits for that is told.
fn answers_changed(state: MutexGuard<State>) {
    let next = LAST_GENERATION.fetch_add(1, Ordering::Relaxed) + 1;
    let generation = if state.settings.is_some() { next } else { 0 };
    new_generation(state, generation);
    GENERATION_NOW.set(generation);
}

fn new_generation(mut state: MutexGuard<State>, generation: u64) {
    GENERATION.store(generation, Ordering::Release);
    let waiting = std::mem::take(&mut state.waiting);
    // (Told may be to ask at once.)
    drop(state);
    for (_, tell) in waiting {
        tell();
    }
}

/// What is checked from now on; `None`, or no dictionary, for nothing.
pub fn configure(settings: Option<Settings>) {
    let settings = settings.filter(|settings| !settings.dictionaries.is_empty());
    let mut state = state();
    if state.settings == settings {
        return;
    }
    let files = |settings: &Option<Settings>| settings.as_ref().map(|settings| settings.dictionaries.clone());
    if files(&state.settings) != files(&settings) {
        state.reading = Reading::NotYet;
    }
    state.settings = settings;
    state.checker = None;
    answers_changed(state);
}

/// Another number whenever the answers may be others than before; none while nothing is
/// checked at all.
pub fn generation() -> Option<u64> {
    Some(GENERATION.load(Ordering::Acquire)).filter(|generation| *generation != 0)
}

/// `tell` is called once [`generation`] is another than `known`, on whatever thread that
/// comes about: at once if it is already. `who` is a number of the caller's own, of whom only
/// the last such call counts.
pub fn when_changed(who: u64, known: Option<u64>, tell: Box<dyn FnOnce() + Send>) {
    let mut state = state();
    state.waiting.retain(|(waiting, _)| *waiting != who);
    if generation() == known {
        state.waiting.push((who, tell));
    } else {
        drop(state);
        tell();
    }
}

/// Whoever waits by this number no longer does.
pub fn forget(who: u64) {
    state().waiting.retain(|(waiting, _)| *waiting != who);
}

/// The words of a text that are not known: from which character to which. `None` while the
/// dictionaries are being read: [`generation`] is another once they are.
pub fn misspelled(text: &str) -> Option<Vec<Range<u32>>> {
    if role() == Role::Page {
        return MISSPELLED.ask(text.to_owned()).flatten();
    }
    match checker()? {
        Some(checker) => Some(checker.misspelled(text)),
        None => Some(vec![]),
    }
}

/// What a word that is not known might have been, the likeliest first. (It takes a while:
/// not for a thread that others wait for.)
pub fn suggestions(word: &str) -> Vec<String> {
    checker().flatten().map(|checker| checker.suggestions(word)).unwrap_or_default()
}

/// The same, for who won't wait longer than this: nothing then. (In the largest dictionaries
/// it can be a second for a word that is like no other.)
pub fn suggestions_within(word: &str, time: Duration) -> Vec<String> {
    let (tell, told) = std::sync::mpsc::channel();
    let word = word.to_owned();
    let think = move || {
        let _ = tell.send(suggestions(&word));
    };
    match std::thread::Builder::new().name("kweb-suggestions".into()).spawn(think) {
        Ok(_) => told.recv_timeout(time).unwrap_or_default(),
        Err(_) => vec![],
    }
}

/// `None` while the dictionaries are read, which this begins; `Some(None)` if nothing is
/// checked.
fn checker() -> Option<Option<Arc<Checker>>> {
    let mut state = state();
    let Some(settings) = state.settings.clone() else {
        return Some(None);
    };
    if let Some(checker) = &state.checker {
        return Some(Some(checker.clone()));
    }
    match &state.reading {
        Reading::Done(dictionaries) => {
            let checker = Arc::new(Checker::new(dictionaries.clone(), &settings.words));
            state.checker = Some(checker.clone());
            Some(Some(checker))
        }
        Reading::Now => None,
        Reading::NotYet => {
            state.reading = Reading::Now;
            let files = settings.dictionaries;
            let read = move || {
                let dictionaries: Vec<Dictionary> = files.iter().filter_map(|file| Dictionary::read(file)).collect();
                let mut state = self::state();
                // (Others may be wanted by now.)
                if state.settings.as_ref().is_some_and(|settings| settings.dictionaries == files) {
                    state.reading = Reading::Done(Arc::new(dictionaries));
                    answers_changed(state);
                }
            };
            if std::thread::Builder::new().name("kweb-spelling".into()).spawn(read).is_err() {
                state.reading = Reading::NotYet;
            }
            None
        }
    }
}

/// How many words' answers are kept: a text is asked for again with every letter typed in it.
const MOST_KEPT: usize = 20_000;
/// How many words are suggested.
const MOST_SUGGESTED: usize = 6;

struct Checker {
    dictionaries: Arc<Vec<Dictionary>>,
    own: HashSet<String>,
    known: Mutex<HashMap<Box<str>, bool>>,
}

impl Checker {
    fn new(dictionaries: Arc<Vec<Dictionary>>, own: &[String]) -> Self {
        Self { dictionaries, own: own.iter().map(|word| words::plain(word)).collect(), known: Default::default() }
    }

    fn misspelled(&self, text: &str) -> Vec<Range<u32>> {
        words::words(text)
            .into_iter()
            .filter(|word| self.is_wrong(&word.text) && word.joined.as_ref().is_none_or(|joined| self.is_wrong(joined)))
            .map(|word| word.at)
            .collect()
    }

    /// Whether a word is of a language that is checked, and not known in any.
    fn is_wrong(&self, word: &str) -> bool {
        if let Some(wrong) = self.known().get(word) {
            return *wrong;
        }
        let wrong = self.look_up(word);
        let mut known = self.known();
        if known.len() >= MOST_KEPT {
            known.clear();
        }
        known.insert(word.into(), wrong);
        wrong
    }

    fn known(&self) -> MutexGuard<'_, HashMap<Box<str>, bool>> {
        self.known.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn look_up(&self, word: &str) -> bool {
        let Some(script) = words::script(word) else {
            return false;
        };
        let mut checked = false;
        for dictionary in self.dictionaries.iter().filter(|dictionary| dictionary.scripts.contains(&script)) {
            checked = true;
            if dictionary.knows(word) {
                return false;
            }
        }
        checked && !self.is_own(word)
    }

    /// Whether the user has added a word: as it is, in small letters, or, if this is all in
    /// capitals, in whatever letters; and of whatever. (A name that was added with its capital
    /// is still wrong without.)
    fn is_own(&self, word: &str) -> bool {
        let has = |word: &str| {
            self.own.contains(word)
                || self.own.contains(&word.to_lowercase())
                || !word.contains(char::is_lowercase) && self.own.iter().any(|own| own.to_uppercase() == word)
        };
        has(word) || word.strip_suffix("'s").is_some_and(has)
    }

    fn suggestions(&self, word: &str) -> Vec<String> {
        let plain = words::plain(word);
        let Some(script) = words::script(&plain) else {
            return vec![];
        };
        let by_each: Vec<Vec<String>> =
            self.dictionaries.iter().filter(|dictionary| dictionary.scripts.contains(&script)).map(|dictionary| dictionary.suggestions(&plain)).collect();
        let mut suggestions: Vec<String> = vec![];
        // (The best of each language, then the second, …)
        for rank in 0..by_each.iter().map(Vec::len).max().unwrap_or(0) {
            for suggestion in by_each.iter().filter_map(|list| list.get(rank)) {
                // (With the kind of apostrophe the word has.)
                let suggestion = if word.contains('’') { suggestion.replace('\'', "’") } else { suggestion.clone() };
                if suggestions.len() < MOST_SUGGESTED && !suggestions.contains(&suggestion) {
                    suggestions.push(suggestion);
                }
            }
        }
        suggestions
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn checker(own: &[&str]) -> Checker {
        // A little English, and a little German and Russian.
        let english = Dictionary::parse(
            "en_XX",
            "SET UTF-8\nTRY esiarntolcdugmphbyfvkwz'\nREP 1\nREP ie ei\nSFX S Y 1\nSFX S 0 s .\nSFX M Y 1\nSFX M 0 's .\n",
            "14\nthe\nquick\nbrown\nfox/SM\nreceive/S\nword/SM\ndon't\nwell\nknown\nwi-fi\nParis/M\ndocument/SM\nis\na\n",
        );
        let german = Dictionary::parse("de_XX", "SET UTF-8\nTRY esianrtolcdugmphbyfvkwäüöß\n", "4\nStraße\nüber\nder\nWort\n");
        let russian = Dictionary::parse("ru_XX", "SET UTF-8\n", "2\nслово\nдом\n");
        Checker::new(Arc::new([english, german, russian].into_iter().flatten().collect()), &own.iter().map(|word| word.to_string()).collect::<Vec<_>>())
    }

    fn wrong(checker: &Checker, text: &str) -> Vec<String> {
        let characters: Vec<char> = text.chars().collect();
        checker.misspelled(text).into_iter().map(|at| characters[at.start as usize..at.end as usize].iter().collect()).collect()
    }

    #[test]
    fn finds_what_is_wrong() {
        let checker = checker(&[]);
        assert_eq!(wrong(&checker, "The quik brown foxes recieve a wrod."), ["quik", "foxes", "recieve", "wrod"]);
        assert_eq!(wrong(&checker, "THE FOX is well-known; the fox's document"), [""; 0]);
        assert_eq!(wrong(&checker, "don't don’t dont"), ["dont"]);
        assert_eq!(wrong(&checker, "über der Strase, über der Straße"), ["Strase"]);
        assert_eq!(wrong(&checker, "слово слвоо"), ["слвоо"]);
    }

    #[test]
    fn leaves_alone_what_is_no_word_of_a_language() {
        let checker = checker(&[]);
        assert_eq!(
            wrong(
                &checker,
                "https://exampel.org/qwert www.qwert.de qwert@asdf.org /usr/lib/qwert qwert.txt @qwert #asdf x86 mp3 foo_bar getElementById iPhone"
            ),
            [""; 0]
        );
        assert_eq!(wrong(&checker, "日本語 ελληνικά עברית"), [""; 0]);
        assert_eq!(wrong(&checker, "wi-fi wi"), ["wi"]);
    }

    #[test]
    fn the_users_own_words() {
        let checker = checker(&["kweb", "Плазма", "Kubernetes"]);
        assert_eq!(wrong(&checker, "kweb Kweb KWEB kweb's kwebs Плазма"), ["kwebs"]);
        assert_eq!(wrong(&checker, "Kubernetes KUBERNETES Kubernetes's kubernetes ПЛАЗМА плазма"), ["kubernetes", "плазма"]);
    }

    /// The whole way: read when first asked, and told when read, when changed and when off.
    /// (One test: there is one state for all.)
    #[test]
    fn reads_and_tells() {
        use std::sync::mpsc::channel;
        let folder = std::env::temp_dir().join(format!("kweb-spelling-reads-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        // (In Latin 1, as many are.)
        std::fs::write(folder.join("en_XX.aff"), "SET ISO8859-1\n").unwrap();
        std::fs::write(folder.join("en_XX.dic"), b"3\nhello\nworld\ncaf\xe9\n").unwrap();
        assert_eq!((generation(), misspelled("helo")), (None, Some(vec![])));

        let settings =
            |words: &[&str]| Some(Settings { dictionaries: vec![folder.join("en_XX.dic")], words: words.iter().map(|word| word.to_string()).collect() });
        configure(settings(&[]));
        let before = generation();
        assert!(before.is_some());
        let (told, tells) = channel();
        let listen = |who: u64, known| {
            let told = told.clone();
            when_changed(who, known, Box::new(move || told.send(who).unwrap()));
        };
        listen(1, before);
        listen(2, before);
        forget(2);
        assert_eq!(misspelled("helo café"), None);
        assert_eq!(tells.recv_timeout(std::time::Duration::from_secs(20)), Ok(1));
        assert_eq!(misspelled("helo café wrold"), Some(vec![0..4, 10..15]));
        assert_eq!(suggestions("helo").first().map(String::as_str), Some("hello"));
        assert_eq!(suggestions_within("helo", Duration::from_secs(20)), suggestions("helo"));
        assert_eq!(suggestions_within("helo", Duration::ZERO), [""; 0]);

        // Too late to wait for: told at once.
        listen(3, before);
        assert_eq!(tells.try_recv(), Ok(3));
        // Another word of the user's own: the dictionaries are not read again for it.
        listen(4, generation());
        configure(settings(&["helo"]));
        assert_eq!(tells.try_recv(), Ok(4));
        assert_eq!(misspelled("helo wrold"), Some(vec![5..10]));
        listen(5, generation());
        configure(None);
        assert_eq!(tells.try_recv(), Ok(5));
        assert_eq!((generation(), misspelled("wrold"), suggestions("wrold")), (None, Some(vec![]), vec![]));
        assert!(tells.try_recv().is_err());
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn suggests() {
        let checker = checker(&[]);
        assert_eq!(checker.suggestions("recieve").first().map(String::as_str), Some("receive"));
        assert!(checker.suggestions("Strase").contains(&"Straße".to_owned()));
        assert!(checker.suggestions("dont").contains(&"don't".to_owned()));
    }
}
