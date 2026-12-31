//! The words of a text, as far as a dictionary can say anything of them: not addresses,
//! names of files, numbers, or names with capitals within.

use std::ops::Range;

use unicode_script::{Script, UnicodeScript};
use unicode_segmentation::UnicodeSegmentation;

#[derive(Debug, PartialEq)]
pub struct Word {
    /// From which character of the text to which.
    pub at: Range<u32>,
    /// As dictionaries write it ([`plain`]).
    pub text: String,
    /// With the words it is joined to by hyphens, if it is to any.
    pub joined: Option<String>,
}

/// A word as dictionaries write it: with the straight apostrophe, and without the marks that
/// say only where it may be broken.
pub fn plain(word: &str) -> String {
    word.trim().chars().filter(|character| *character != '\u{ad}').map(|character| if matches!(character, '’' | 'ʼ') { '\'' } else { character }).collect()
}

/// The one script that a word is in; none for two, or for one whose words are not set apart by
/// spaces, which no dictionary helps to find.
pub fn script(word: &str) -> Option<Script> {
    let mut found = None;
    for script in word.chars().map(|character| character.script()) {
        match script {
            Script::Common | Script::Inherited => {}
            Script::Thai | Script::Lao | Script::Khmer | Script::Myanmar | Script::Tibetan | Script::Han | Script::Hiragana | Script::Katakana => return None,
            script if found.is_none_or(|found| found == script) => found = Some(script),
            _ => return None,
        }
    }
    found
}

pub fn words(text: &str) -> Vec<Word> {
    let mut words = vec![];
    let mut at = 0u32;
    for piece in text.split_inclusive(char::is_whitespace) {
        let bare = piece.trim_end_matches(char::is_whitespace);
        if !is_no_language(bare) {
            add_words(bare, at, &mut words);
        }
        at += piece.chars().count() as u32;
    }
    words
}

/// Whether what stands between two spaces is an address, a file, a handle or a tag.
fn is_no_language(piece: &str) -> bool {
    let piece = piece.trim_matches(|character: char| !character.is_alphanumeric() && !matches!(character, '@' | '#' | '/' | '~' | '\\'));
    if piece.contains("://") || piece.contains('\\') || piece.starts_with(['@', '#', '~']) {
        return true;
    }
    if piece.starts_with("www.") || (piece.starts_with('/') && piece.len() > 1) {
        return true;
    }
    if piece.split_once('@').is_some_and(|(name, host)| name.ends_with(char::is_alphanumeric) && host.starts_with(char::is_alphanumeric)) {
        return true;
    }
    // "example.org", "notes.txt", "example.org/page": a name with an ending in small letters.
    // ("end.Next" is a space that was forgotten.)
    let name = piece.split(['/', ':', '?']).next().unwrap_or("");
    let Some((before, ending)) = name.rsplit_once('.') else {
        return false;
    };
    !before.is_empty()
        && before.chars().all(|character| character.is_alphanumeric() || matches!(character, '.' | '-' | '_'))
        && (2..=24).contains(&ending.len())
        && ending.chars().all(|character| character.is_ascii_lowercase() || character.is_ascii_digit())
}

/// "getElementById", "GitHub", "iPhone": capitals within, each with small letters after it.
/// ("hELLO" is none.)
fn has_capitals_within(word: &str) -> bool {
    let mut small_before = false;
    let mut characters = word.chars().peekable();
    while let Some(character) = characters.next() {
        if character.is_uppercase() && small_before && characters.peek().is_some_and(|next| next.is_lowercase()) {
            return true;
        }
        small_before = character.is_lowercase();
    }
    false
}

fn add_words(piece: &str, start: u32, words: &mut Vec<Word>) {
    let found: Vec<(usize, &str)> = piece.unicode_word_indices().collect();
    // Which of them are joined by hyphens: from which on to which.
    let mut joined: Vec<Option<String>> = vec![None; found.len()];
    let is_joined = |at: usize| matches!(&piece[found[at].0 + found[at].1.len()..found[at + 1].0], "-" | "‐" | "‑");
    let mut first = 0;
    while first < found.len() {
        let mut last = first;
        while last + 1 < found.len() && is_joined(last) {
            last += 1;
        }
        if last > first {
            let whole = plain(&piece[found[first].0..found[last].0 + found[last].1.len()]).replace(['‐', '‑'], "-");
            joined[first..=last].fill(Some(whole));
        }
        first = last + 1;
    }
    // (Counted on from word to word: from the beginning each time, a long text takes minutes.)
    let mut counted = (0, start);
    for ((byte, word), joined) in found.into_iter().zip(joined) {
        // (An apostrophe may be a quotation mark.)
        let quoted = word.len() - word.trim_start_matches(['\'', '’']).len();
        let (byte, word) = (byte + quoted, word.trim_matches(['\'', '’']));
        if word.chars().nth(1).is_none() || word.contains(['.', '_', ':']) || word.chars().any(char::is_numeric) || has_capitals_within(word) {
            continue;
        }
        if !word.chars().any(char::is_alphabetic) {
            continue;
        }
        let from = counted.1 + piece[counted.0..byte].chars().count() as u32;
        let to = from + word.chars().count() as u32;
        counted = (byte + word.len(), to);
        words.push(Word { at: from..to, text: plain(word), joined });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(text: &str) -> Vec<String> {
        words(text).into_iter().map(|word| word.text).collect()
    }

    #[test]
    fn finds_words() {
        assert_eq!(texts("Hello, world! (It’s) \"fine\"."), ["Hello", "world", "It's", "fine"]);
        assert_eq!(texts("'quoted' rock'n'roll l'homme"), ["quoted", "rock'n'roll", "l'homme"]);
        assert_eq!(texts("naïve Straße überall"), ["naïve", "Straße", "überall"]);
        assert_eq!(texts("the end.Next line"), ["the", "line"]);
        assert_eq!(texts("hELLO GitHub iPhone"), ["hELLO"]);
    }

    /// (Counted from the beginning for each word, this takes minutes.)
    #[test]
    fn a_long_text_without_spaces() {
        let text = "ähm,".repeat(75_000);
        let words = words(&text);
        assert!(words.len() == 75_000 && words.iter().enumerate().all(|(at, word)| word.at == (at as u32 * 4..at as u32 * 4 + 3)));
    }

    #[test]
    fn counts_in_characters() {
        let text = "über 日本 größer\nzwei";
        let characters: Vec<char> = text.chars().collect();
        for word in words(text) {
            assert_eq!(characters[word.at.start as usize..word.at.end as usize].iter().collect::<String>(), word.text);
        }
        assert_eq!(words(text).last().map(|word| word.at.clone()), Some(15..19));
    }

    #[test]
    fn joins_by_hyphens() {
        let found = words("a well-known wi‑fi");
        assert_eq!(found.iter().map(|word| word.joined.as_deref()).collect::<Vec<_>>(), [Some("well-known"), Some("well-known"), Some("wi-fi"), Some("wi-fi")]);
    }
}
