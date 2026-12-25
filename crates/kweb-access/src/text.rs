//! The text of an element as AT-SPI has it: what is written in it, with [`OBJECT`] for each
//! element in it.

use unicode_segmentation::UnicodeSegmentation;

use crate::page::{Id, Rect, Text};

/// Stands for an element in a text.
pub const OBJECT: char = '\u{fffc}';

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    Text(Id),
    /// The element, and which of the children it is.
    Child(Id, u32),
}

/// A text or an element, in an element's text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Piece {
    pub what: What,
    pub start: usize,
    pub len: usize,
    /// It has lines of its own.
    pub block: bool,
    /// Where lines begin in it, from the piece's first character on.
    pub lines: Vec<usize>,
    /// For an element: lines begin further on in it, so that its end is in another line than
    /// its beginning.
    pub wraps: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Flow {
    pub chars: Vec<char>,
    pub pieces: Vec<Piece>,
}

/// AT-SPI's TextGranularity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    Character,
    Word,
    Sentence,
    Line,
    Paragraph,
}

impl Unit {
    pub fn of(granularity: u32) -> Option<Unit> {
        Some(match granularity {
            0 => Unit::Character,
            1 => Unit::Word,
            2 => Unit::Sentence,
            3 => Unit::Line,
            4 => Unit::Paragraph,
            _ => return None,
        })
    }
}

impl Flow {
    /// The characters, each with the child it stands for: by which one that is gone can be
    /// told from the one after it.
    pub fn marks(&self) -> Vec<(char, Id)> {
        let mut marks: Vec<(char, Id)> = self.chars.iter().map(|character| (*character, 0)).collect();
        for piece in &self.pieces {
            if let What::Child(id, _) = piece.what {
                marks[piece.start].1 = id;
            }
        }
        marks
    }

    pub fn add_text(&mut self, id: Id, text: &str, lines: Vec<usize>) {
        let start = self.chars.len();
        self.chars.extend(text.chars());
        self.pieces.push(Piece { what: What::Text(id), start, len: self.chars.len() - start, block: false, lines, wraps: false });
    }

    /// `index`: which of the children it is, texts counted.
    pub fn add_child(&mut self, id: Id, index: u32, block: bool, starts_line: bool, wraps: bool) {
        let lines = if block || starts_line { vec![0] } else { vec![] };
        self.pieces.push(Piece { what: What::Child(id, index), start: self.chars.len(), len: 1, block, lines, wraps });
        self.chars.push(OBJECT);
    }

    pub fn len(&self) -> usize {
        self.chars.len()
    }

    pub fn is_empty(&self) -> bool {
        self.chars.is_empty()
    }

    /// The elements in it, and where.
    pub fn children(&self) -> impl Iterator<Item = (Id, usize)> + '_ {
        self.pieces.iter().filter_map(|piece| match piece.what {
            What::Child(id, _) => Some((id, piece.start)),
            What::Text(_) => None,
        })
    }

    pub fn piece_at(&self, offset: usize) -> Option<&Piece> {
        let after = self.pieces.partition_point(|piece| piece.start <= offset);
        // (Past those with nothing in them.)
        self.pieces[..after].iter().rev().find(|piece| offset < piece.start + piece.len)
    }

    /// Where the text `id` begins.
    pub fn start_of_text(&self, id: Id) -> Option<usize> {
        self.pieces.iter().find(|piece| piece.what == What::Text(id)).map(|piece| piece.start)
    }

    pub fn start_of_child(&self, id: Id) -> Option<usize> {
        self.children().find(|child| child.0 == id).map(|child| child.1)
    }

    pub fn part(&self, start: usize, end: usize) -> String {
        let end = end.min(self.len());
        self.chars[start.min(end)..end].iter().collect()
    }

    /// The character, word … that `offset` is in: from where to where. At the very end, the
    /// last one (except that after a line break there is a line with nothing in it).
    pub fn unit_at(&self, offset: usize, unit: Unit) -> (usize, usize) {
        let len = self.len();
        if len == 0 {
            return (0, 0);
        }
        if unit == Unit::Line {
            return self.line_at(offset.min(len));
        }
        // (The caret after the last character is at none.)
        if unit == Unit::Character && offset >= len {
            return (len, len);
        }
        let at = offset.min(len - 1);
        let starts = match unit {
            Unit::Character => self.characters(),
            Unit::Word => self.words(),
            Unit::Sentence => self.sentences(),
            _ => self.paragraphs(),
        };
        around(&starts, at, len)
    }

    fn line_at(&self, offset: usize) -> (usize, usize) {
        let len = self.len();
        let (mut start, mut end) = (0, len);
        let mut begins = |at: usize| {
            if at <= offset {
                start = start.max(at);
            } else {
                end = end.min(at);
            }
        };
        for piece in &self.pieces {
            for line in &piece.lines {
                begins(piece.start + line);
            }
            if piece.block {
                begins(piece.start + piece.len);
            }
        }
        for (at, char) in self.chars.iter().enumerate() {
            if *char == '\n' {
                begins(at + 1);
            }
        }
        if start == len && self.chars[len - 1] != '\n' {
            return self.line_at(len - 1);
        }
        // An element that ends in another line than it begins in is in both.
        for piece in self.pieces.iter().filter(|piece| piece.wraps) {
            if piece.start >= start && piece.start < offset {
                start = piece.start;
            } else if piece.start >= offset {
                end = end.min(piece.start + 1);
            }
        }
        (start, end.max(start))
    }

    /// What a reader takes for one character may be several.
    fn characters(&self) -> Vec<usize> {
        let text: String = self.chars.iter().collect();
        let mut at = 0;
        text.graphemes(true)
            .map(|cluster| {
                let start = at;
                at += cluster.chars().count();
                start
            })
            .collect()
    }

    /// Where words begin. What is between two words belongs to the one before; a mark that a
    /// word begins with, to that.
    fn words(&self) -> Vec<usize> {
        #[derive(Clone, Copy, PartialEq)]
        enum Kind {
            Space,
            Object,
            Mark,
            Word,
        }
        let text: String = self.chars.iter().collect();
        let mut starts = vec![];
        let (mut at, mut before, mut only_marks) = (0, Kind::Space, false);
        for part in text.split_word_bounds() {
            let first = part.chars().next().unwrap_or(' ');
            let kind = match first {
                OBJECT => Kind::Object,
                c if c.is_whitespace() => Kind::Space,
                _ if part.chars().any(char::is_alphanumeric) => Kind::Word,
                _ => Kind::Mark,
            };
            let begins = match kind {
                Kind::Space => false,
                Kind::Object => true,
                Kind::Mark => matches!(before, Kind::Space | Kind::Object),
                Kind::Word => !(before == Kind::Mark && only_marks),
            };
            if begins || at == 0 {
                starts.push(at);
                only_marks = kind == Kind::Mark;
            } else if kind == Kind::Word {
                only_marks = false;
            }
            before = kind;
            at += part.chars().count();
        }
        starts
    }

    fn sentences(&self) -> Vec<usize> {
        let mut starts = vec![];
        let paragraphs = self.paragraphs();
        for (i, start) in paragraphs.iter().enumerate() {
            let end = paragraphs.get(i + 1).copied().unwrap_or(self.len());
            let text: String = self.chars[*start..end].iter().collect();
            let mut at = *start;
            for sentence in text.split_sentence_bounds() {
                starts.push(at);
                at += sentence.chars().count();
            }
        }
        starts
    }

    /// Where a line is ended by the page, or an element has lines of its own.
    fn paragraphs(&self) -> Vec<usize> {
        let mut starts = vec![0];
        starts.extend(self.pieces.iter().filter(|piece| piece.block).flat_map(|piece| [piece.start, piece.start + piece.len]));
        starts.extend(self.chars.iter().enumerate().filter(|(_, char)| **char == '\n').map(|(at, _)| at + 1));
        starts.retain(|start| *start < self.len());
        starts.sort_unstable();
        starts.dedup();
        starts
    }
}

fn around(starts: &[usize], at: usize, len: usize) -> (usize, usize) {
    let next = starts.partition_point(|start| *start <= at);
    (next.checked_sub(1).map_or(0, |i| starts[i]), starts.get(next).copied().unwrap_or(len))
}

/// How two texts differ: how many characters are the same at the beginning, and of what
/// follows, how many were taken away and how many put there.
pub fn difference<T: PartialEq>(before: &[T], after: &[T]) -> Option<(usize, usize, usize)> {
    if before == after {
        return None;
    }
    let same = before.iter().zip(after).take_while(|(a, b)| a == b).count();
    let end = before[same..].iter().rev().zip(after[same..].iter().rev()).take_while(|(a, b)| a == b).count();
    Some((same, before.len() - same - end, after.len() - same - end))
}

impl Text {
    pub fn len(&self) -> usize {
        self.text.chars().count()
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// Where a character is in the page as laid out; the one after the last is where a caret
    /// there would be.
    pub fn character(&self, index: usize) -> Rect {
        let after = self.lines.partition_point(|line| line.start as usize <= index);
        let Some(line) = after.checked_sub(1).and_then(|i| self.lines.get(i)).or(self.lines.first()) else {
            return Rect::default();
        };
        let width = |i: usize| f32::from(line.widths.get(i).copied().unwrap_or(0)) / 64.;
        let at = index.saturating_sub(line.start as usize);
        let before: f32 = (0..at.min(line.widths.len())).map(width).sum();
        let own = width(at);
        let x = if line.right_to_left { line.rect.x + line.rect.width - before - own } else { line.rect.x + before };
        Rect { x, y: line.rect.y, width: own, height: line.rect.height }
    }

    /// The same for some of them: a rectangle in each line.
    pub fn characters(&self, start: usize, end: usize) -> Vec<Rect> {
        let mut rects = vec![];
        for (i, line) in self.lines.iter().enumerate() {
            let (first, next) = (line.start as usize, self.lines.get(i + 1).map_or(usize::MAX, |next| next.start as usize));
            let (from, to) = (start.max(first), end.min(next));
            if from < to {
                rects.push(self.character(from).around(self.character((to - 1).min(first + line.widths.len().max(1) - 1))));
            }
        }
        rects
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn units(flow: &Flow, unit: Unit) -> Vec<String> {
        let (mut at, mut found) = (0, vec![]);
        while at < flow.len() {
            let (start, end) = flow.unit_at(at, unit);
            assert!(start <= at && at < end, "{unit:?} at {at}: {start} to {end}");
            found.push(flow.part(start, end));
            at = end;
        }
        found
    }

    /// (`lines.html` of the harness, as Firefox has it.)
    fn paragraph() -> Flow {
        let mut flow = Flow::default();
        flow.add_text(1, "The quick brown fox jumps over the ", vec![0, 31]);
        flow.add_child(2, 1, false, false, false);
        flow.add_text(3, " asleep; it didn't wake up (at all). ", vec![9]);
        flow.add_text(4, "End.", vec![0]);
        flow
    }

    #[test]
    fn lines() {
        assert_eq!(units(&paragraph(), Unit::Line), ["The quick brown fox jumps over ", "the \u{fffc} asleep; ", "it didn't wake up (at all). ", "End."]);
        assert_eq!(paragraph().unit_at(77, Unit::Line), (73, 77));
        let mut flow = Flow::default();
        flow.add_text(1, "before", vec![0]);
        flow.add_child(2, 1, true, true, false);
        flow.add_text(3, "after ", vec![0]);
        flow.add_child(4, 3, false, false, false);
        flow.add_text(5, " img", vec![]);
        assert_eq!(units(&flow, Unit::Line), ["before", "\u{fffc}", "after \u{fffc} img"]);
    }

    #[test]
    fn broken_by_the_page() {
        let mut flow = Flow::default();
        flow.add_text(1, "pre 1\n  pre 2\n\nlast\n", vec![0, 6, 14, 15]);
        assert_eq!(units(&flow, Unit::Line), ["pre 1\n", "  pre 2\n", "\n", "last\n"]);
        assert_eq!(flow.unit_at(20, Unit::Line), (20, 20));
        assert_eq!(units(&flow, Unit::Paragraph), units(&flow, Unit::Line));
    }

    /// A link that ends in the next line is in both.
    #[test]
    fn wrapped_element() {
        let mut flow = Flow::default();
        flow.add_text(1, "see ", vec![0]);
        flow.add_child(2, 1, false, false, true);
        flow.add_text(3, " and more", vec![4]);
        assert_eq!(flow.unit_at(1, Unit::Line), (0, 5));
        assert_eq!(flow.unit_at(4, Unit::Line), (0, 5));
        assert_eq!(flow.unit_at(6, Unit::Line), (4, 9));
        assert_eq!(flow.unit_at(10, Unit::Line), (9, 14));
    }

    #[test]
    fn words() {
        let found = units(&paragraph(), Unit::Word);
        assert_eq!(found[..8], ["The ", "quick ", "brown ", "fox ", "jumps ", "over ", "the ", "\u{fffc} "]);
        assert_eq!(found[8..], ["asleep; ", "it ", "didn't ", "wake ", "up ", "(at ", "all). ", "End."]);
        let mut flow = Flow::default();
        flow.add_text(1, "e\u{301}a 👨\u{200d}👩\u{200d}👧 z, and-more", vec![0]);
        assert_eq!(units(&flow, Unit::Word), ["e\u{301}a ", "👨\u{200d}👩\u{200d}👧 ", "z, ", "and-", "more"]);
        assert_eq!(units(&flow, Unit::Character)[..5], ["e\u{301}", "a", " ", "👨\u{200d}👩\u{200d}👧", " "]);
    }

    #[test]
    fn sentences() {
        let mut flow = Flow::default();
        flow.add_text(1, "One is here. Two is not! Three", vec![0]);
        assert_eq!(units(&flow, Unit::Sentence), ["One is here. ", "Two is not! ", "Three"]);
    }

    #[test]
    fn nothing_in_it() {
        assert_eq!(Flow::default().unit_at(0, Unit::Line), (0, 0));
        assert_eq!(Flow::default().unit_at(3, Unit::Word), (0, 0));
        assert!(Flow::default().piece_at(0).is_none());
    }

    #[test]
    fn differences() {
        let chars = |text: &str| text.chars().collect::<Vec<_>>();
        assert_eq!(difference(&chars("one two"), &chars("one two")), None);
        assert_eq!(difference(&chars("one two"), &chars("one big two")), Some((4, 0, 4)));
        assert_eq!(difference(&chars("aaa"), &chars("aa")), Some((2, 1, 0)));
        assert_eq!(difference(&chars("abc"), &chars("xyz")), Some((0, 3, 3)));
    }

    #[test]
    fn places_of_characters() {
        let line = |start, y, right_to_left| crate::page::Line {
            start,
            rect: Rect::new(10., y, 30., 20.),
            starts_line: true,
            right_to_left,
            widths: vec![640, 640, 640],
        };
        let text = Text { text: "abcdef".into(), lines: vec![line(0, 0., false), line(3, 20., true)], ..Default::default() };
        assert_eq!(text.character(1), Rect::new(20., 0., 10., 20.));
        assert_eq!(text.character(3), Rect::new(30., 20., 10., 20.));
        assert_eq!(text.character(6), Rect::new(10., 20., 0., 20.));
        assert_eq!(text.characters(1, 5), [Rect::new(20., 0., 20., 20.), Rect::new(20., 20., 20., 20.)]);
    }
}
