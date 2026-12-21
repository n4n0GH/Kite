//! Hunspell's dictionaries: where the system has them, and reading one.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use spellbook::ParseDictionaryErrorSource;
use unicode_script::Script;

/// The folders that programs look for dictionaries in: those of `DICPATH`, the user's, the
/// system's.
fn folders() -> Vec<PathBuf> {
    let list = |name: &str| std::env::var_os(name).map(|value| std::env::split_paths(&value).filter(|path| path.is_absolute()).collect::<Vec<_>>());
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let mut folders = list("DICPATH").unwrap_or_default();
    let mut data = list("XDG_DATA_HOME").unwrap_or_default();
    if data.is_empty() {
        data.extend(home.map(|home| home.join(".local/share")));
    }
    data.extend(list("XDG_DATA_DIRS").unwrap_or_default());
    data.extend(["/usr/local/share", "/usr/share"].map(PathBuf::from));
    for data in data {
        folders.extend(["hunspell", "myspell", "myspell/dicts"].map(|name| data.join(name)));
    }
    folders
}

/// The dictionaries there are, by the name of their language as the files have it ("en_US"),
/// each with its file. (Links that lead nowhere are none: a Flatpak's runtime has those of all
/// languages, and the files of the ones that the system is set to.)
pub fn installed() -> BTreeMap<String, PathBuf> {
    in_folders(&folders())
}

fn in_folders(folders: &[PathBuf]) -> BTreeMap<String, PathBuf> {
    let mut found = BTreeMap::new();
    for entry in folders.iter().filter_map(|folder| std::fs::read_dir(folder).ok()).flatten().flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|extension| extension != "dic") || !path.is_file() || !path.with_extension("aff").is_file() {
            continue;
        }
        // (Those for hyphens are called alike: "hyph_en_US.dic".)
        if let Some(name) = path.file_stem().and_then(|name| name.to_str()).filter(|name| !name.starts_with("hyph")) {
            found.entry(name.to_owned()).or_insert(path);
        }
    }
    found
}

pub struct Dictionary {
    name: String,
    words: spellbook::Dictionary,
    /// The scripts its words are in: what is written in others it cannot say anything of.
    pub scripts: Vec<Script>,
}

impl Dictionary {
    pub fn read(file: &Path) -> Option<Self> {
        let name = file.file_stem()?.to_string_lossy().into_owned();
        let began = std::time::Instant::now();
        let read = |file: &Path| std::fs::read(file).inspect_err(|error| log::warn!("kweb: {}: {error}", file.display())).ok();
        let (affixes, words) = (read(&file.with_extension("aff"))?, read(file)?);
        let encoding = encoding_of(&affixes);
        let dictionary = Self::parse(&name, &encoding.decode(&affixes).0, &encoding.decode(&words).0)?;
        log::debug!("kweb: the dictionary {name} read in {} ms", began.elapsed().as_millis());
        Some(dictionary)
    }

    pub fn parse(name: &str, affixes: &str, words: &str) -> Option<Self> {
        let scripts = scripts_of(words);
        let (mut affixes, mut lines) = (Cow::Borrowed(affixes), Cow::Borrowed(words));
        let mut left_out = 0;
        loop {
            let error = match spellbook::Dictionary::new(&affixes, &lines) {
                Ok(words) => return Some(Self { name: name.to_owned(), words, scripts }),
                Err(error) => error,
            };
            // (A few dictionaries have a line that is wrong: "A/S" in the Danish one, where "S"
            // is no rule. Hunspell reads on, and so does this, without the line.)
            let is_words = matches!(error.source, ParseDictionaryErrorSource::Dic);
            let text = if is_words { &mut lines } else { &mut affixes };
            let left = error.line_number.filter(|_| left_out < MOST_LEFT_OUT).and_then(|number| without_line(text, number, is_words));
            let Some(left) = left else {
                log::warn!("kweb: the dictionary {name} cannot be read: {error}");
                return None;
            };
            *text = Cow::Owned(left);
            left_out += 1;
        }
    }

    pub fn knows(&self, word: &str) -> bool {
        self.words.check(word) || self.has_elision(word)
    }

    /// "l'acqua", "dell'arte", "qu'il": two words, in the languages that write them as one.
    fn has_elision(&self, word: &str) -> bool {
        const LANGUAGES: [&str; 6] = ["fr", "it", "ca", "oc", "co", "fur"];
        let language = self.name.split(['_', '-']).next().unwrap_or("");
        LANGUAGES.contains(&language)
            && word
                .split_once('\'')
                .is_some_and(|(before, after)| (1..=6).contains(&before.chars().count()) && before.chars().all(char::is_alphabetic) && self.words.check(after))
    }

    pub fn suggestions(&self, word: &str) -> Vec<String> {
        let mut suggestions = vec![];
        self.words.suggester().with_ngram_suggestions(false).suggest(word, &mut suggestions);
        // (By what words have in common, only where nothing is one or two letters away: it goes
        // through the whole dictionary, a fifth of a second in a large one, and what it finds
        // beside a better word is far off: "effeminately" for "definately".)
        if suggestions.is_empty() {
            self.words.suggest(word, &mut suggestions);
        }
        suggestions
    }
}

/// How many wrong lines of a dictionary are left out: more, and it is something else.
const MOST_LEFT_OUT: usize = 60;

/// The text with nothing in the line of this number (from 1), if that takes nothing from the
/// others: a word (`is_words`), or a rule for the ends of words, but not a line of a table,
/// whose lines are counted.
fn without_line(text: &str, number: usize, is_words: bool) -> Option<String> {
    let start = text.split_inclusive('\n').take(number.checked_sub(1)?).map(str::len).sum::<usize>();
    let line = text[start..].lines().next().filter(|line| !line.trim().is_empty())?;
    let is_rule = line.starts_with("SFX") || line.starts_with("PFX");
    (is_words || is_rule).then(|| [&text[..start], &text[start + line.len()..]].concat())
}

/// The encoding that a dictionary says it is in, by Hunspell's names.
fn encoding_of(affixes: &[u8]) -> &'static encoding_rs::Encoding {
    let named = affixes
        .split(|byte| *byte == b'\n')
        .find_map(|line| line.trim_ascii().strip_prefix(b"\xef\xbb\xbf".as_slice()).unwrap_or(line.trim_ascii()).strip_prefix(b"SET"))
        .map(|name| String::from_utf8_lossy(name).trim().to_ascii_lowercase());
    // (Without a name it is Latin 1. It need not be at the top: the Arabic one has it after
    // some hundred lines of others.)
    let name = match named.as_deref() {
        None => "iso-8859-1".to_owned(),
        Some("microsoft-cp1251") => "windows-1251".to_owned(),
        Some("tis620-2533") => "windows-874".to_owned(),
        // ("ISO8859-15")
        Some(name) => name.strip_prefix("iso8859").map_or(name.to_owned(), |rest| format!("iso-8859{rest}")),
    };
    encoding_rs::Encoding::for_label(name.as_bytes()).unwrap_or(encoding_rs::UTF_8)
}

/// The scripts that a good part of a dictionary's words are in. (Most have a few words of
/// another.)
fn scripts_of(words: &str) -> Vec<Script> {
    let lines = words.lines().count();
    let mut counts: HashMap<Script, usize> = HashMap::new();
    let mut looked_at = 0;
    for line in words.lines().skip(1).step_by((lines / 4000).max(1)) {
        if let Some(script) = crate::words::script(line.split('/').next().unwrap_or("")) {
            *counts.entry(script).or_default() += 1;
            looked_at += 1;
        }
    }
    counts.into_iter().filter(|(_, count)| *count * 20 >= looked_at).map(|(script, _)| script).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_encodings() {
        assert_eq!(encoding_of(b"# a comment\nSET ISO8859-2\r\n"), encoding_rs::ISO_8859_2);
        assert_eq!(encoding_of(b"\xef\xbb\xbfSET UTF-8\n"), encoding_rs::UTF_8);
        assert_eq!(encoding_of(b"SET microsoft-cp1251\n"), encoding_rs::WINDOWS_1251);
        assert_eq!(encoding_of(b"SET KOI8-R\n"), encoding_rs::KOI8_R);
        assert_eq!(encoding_of(b"TRY abc\n"), encoding_rs::WINDOWS_1252);
        assert_eq!(encoding_of(&[b"AF TbTc\n".repeat(400).as_slice(), b"SET UTF-8\n"].concat()), encoding_rs::UTF_8);
    }

    #[test]
    fn wrong_lines_are_left_out() {
        // As in the Danish dictionary ("A/S" needs its slash escaped) and in the Turkish one
        // (a rule numbered 0).
        let affixes = "SET UTF-8\nFLAG num\nSFX 0 N 1\nSFX 0 0 en .\nSFX 5 Y 1\nSFX 5 0 er .\n";
        let dictionary = Dictionary::parse("da_XX", affixes, "4\n\"A/S\"\nbil/5\nhus/0\nskib\n").unwrap();
        assert_eq!(["bil", "biler", "skib", "hus", "bilen"].map(|word| dictionary.knows(word)), [true, true, true, false, false]);
        // A table with a line that is wrong is not read as if it had none.
        assert!(Dictionary::parse("xx", "SET UTF-8\nFLAG num\nAF 2\nAF 5\nAF x\n", "1\nbil/1\n").is_none());
    }

    #[test]
    fn those_there_are() {
        let folder = std::env::temp_dir().join(format!("kweb-spelling-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        for name in ["en_US.dic", "en_US.aff", "de_DE.dic", "hyph_en_US.dic", "hyph_en_US.aff"] {
            std::fs::write(folder.join(name), "").unwrap();
        }
        std::os::unix::fs::symlink("nowhere.dic", folder.join("fr_FR.dic")).unwrap();
        std::fs::write(folder.join("fr_FR.aff"), "").unwrap();
        let found = in_folders(&[folder.join("missing"), folder.clone()]);
        std::fs::remove_dir_all(&folder).unwrap();
        assert_eq!(found.keys().collect::<Vec<_>>(), ["en_US"]);
    }

    /// The dictionaries of this computer: `KWEB_DICTIONARIES=<folder> cargo test -p
    /// kweb-spelling -- --ignored --nocapture`, or the system's.
    #[test]
    #[ignore = "looks at this computer's dictionaries"]
    fn the_systems() {
        let found = match std::env::var_os("KWEB_DICTIONARIES") {
            Some(folder) => in_folders(&[folder.into()]),
            None => installed(),
        };
        let mut failed = vec![];
        for (name, file) in &found {
            let began = std::time::Instant::now();
            let dictionary = Dictionary::read(file);
            let took = began.elapsed().as_millis();
            let words = String::from_utf8_lossy(&std::fs::read(file).unwrap()).lines().count();
            println!("{name}: {words} words, {took} ms, {:?}", dictionary.as_ref().map(|dictionary| &dictionary.scripts));
            let Some(dictionary) = dictionary else {
                failed.push(name.clone());
                continue;
            };
            // Its own words are known, and nothing asked of it ends the program: those words
            // cut, doubled, turned round, in capitals, joined.
            let bytes = std::fs::read(file).unwrap();
            let text = encoding_of(&std::fs::read(file.with_extension("aff")).unwrap()).decode(&bytes).0.into_owned();
            let stems: Vec<&str> = text
                .lines()
                .skip(1)
                .step_by((words / 3000).max(1))
                .filter_map(|line| line.split(['/', '\t', ' ']).next())
                .filter(|word| !word.is_empty())
                .collect();
            let known = stems.iter().filter(|word| dictionary.knows(word)).count();
            for (index, word) in stems.iter().enumerate() {
                let characters: Vec<char> = word.chars().collect();
                let next = stems[(index * 7 + 1) % stems.len()];
                let turned: String = characters.iter().rev().collect();
                let cut: String = characters.iter().skip(1).collect();
                for odd in [
                    &turned,
                    &cut,
                    &word.to_uppercase(),
                    &format!("{word}{word}"),
                    &format!("{word}{next}"),
                    &format!("{word}-{next}'{word}"),
                    &format!("{word}\u{301}İß\u{1F600}"),
                ] {
                    dictionary.knows(odd);
                }
                if index % 150 == 0 {
                    dictionary.suggestions(&turned);
                    dictionary.suggestions(&format!("{word}{cut}"));
                }
            }
            println!("    {known} of {} of its words known, {} ms in all", stems.len(), began.elapsed().as_millis());
        }
        println!("{} dictionaries, not read: {failed:?}", found.len());
    }
}
