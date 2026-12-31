//! What kweb keeps of edits in pages, apart from the DOM: the history of a text field's value,
//! for undo and redo. (Editable content keeps the changes to its DOM: servo-script
//! `dom/document/undo.rs`.)

/// What kind of edit it was: a run of one kind, without the caret moving elsewhere in between,
/// is one step to undo, as in other browsers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditKind {
    Typing,
    DeleteBackward,
    DeleteForward,
    /// Text that an input method composes: each change takes the place of the last.
    Composing,
    /// A paste, a cut, a drop: a step of its own.
    Other,
}

/// A selection by byte offsets into the text: where it was begun, and where it ends.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    pub anchor: usize,
    pub focus: usize,
}

impl Selection {
    pub fn caret(at: usize) -> Self {
        Self { anchor: at, focus: at }
    }

    pub fn is_collapsed(&self) -> bool {
        self.anchor == self.focus
    }
}

/// One edit: at `start`, `removed` became `inserted`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    pub start: usize,
    pub removed: String,
    pub inserted: String,
    /// The selection before and after it.
    pub before: Selection,
    pub after: Selection,
    pub kind: EditKind,
}

impl Edit {
    /// The same done the other way: what undoes it.
    pub fn reversed(&self) -> Edit {
        Edit { start: self.start, removed: self.inserted.clone(), inserted: self.removed.clone(), before: self.after, after: self.before, kind: self.kind }
    }

    /// Whether `next` goes on from this one, as one step.
    fn takes(&self, next: &Edit) -> bool {
        // (What is composed selects the text it takes the place of: the selection is not where
        // the last change left it.)
        if self.kind != next.kind || (self.kind != EditKind::Composing && self.after != next.before) {
            return false;
        }
        match self.kind {
            EditKind::Typing => next.removed.is_empty() && next.start == self.start + self.inserted.len(),
            EditKind::DeleteBackward => next.inserted.is_empty() && next.start + next.removed.len() == self.start,
            EditKind::DeleteForward => next.inserted.is_empty() && next.start == self.start,
            EditKind::Composing => next.start == self.start && next.removed == self.inserted,
            EditKind::Other => false,
        }
    }

    fn take(&mut self, next: Edit) {
        match self.kind {
            EditKind::Typing => self.inserted.push_str(&next.inserted),
            EditKind::DeleteBackward => {
                self.removed.insert_str(0, &next.removed);
                self.start = next.start;
            }
            EditKind::DeleteForward => self.removed.push_str(&next.removed),
            EditKind::Composing => self.inserted = next.inserted,
            EditKind::Other => return,
        }
        self.after = next.after;
    }

    fn size(&self) -> usize {
        self.removed.len() + self.inserted.len()
    }
}

/// How many steps are kept, and how much text in all: what is older goes.
const MOST_STEPS: usize = 200;
const MOST_TEXT: usize = 16 * 1024 * 1024;

/// A text field's edits, to undo and to redo.
#[derive(Debug, Default)]
pub struct TextHistory {
    undo: Vec<Edit>,
    redo: Vec<Edit>,
    /// The last step takes no more: something else happened in between.
    closed: bool,
}

impl TextHistory {
    /// An edit was made: it goes on from the last step if it can. What was undone can no
    /// longer be redone.
    pub fn record(&mut self, edit: Edit) {
        if edit.removed.is_empty() && edit.inserted.is_empty() {
            return;
        }
        self.redo.clear();
        match self.undo.last_mut() {
            Some(last) if !self.closed && last.takes(&edit) => {
                last.take(edit);
                // (What was composed was given up: there is nothing to undo.)
                if last.removed.is_empty() && last.inserted.is_empty() {
                    self.undo.pop();
                }
            }
            _ => self.undo.push(edit),
        }
        self.closed = false;
        let mut size: usize = self.undo.iter().map(Edit::size).sum();
        while self.undo.len() > MOST_STEPS || (size > MOST_TEXT && self.undo.len() > 1) {
            size -= self.undo.remove(0).size();
        }
    }

    /// The next edit is a step of its own (the caret was moved, the field left).
    pub fn close_step(&mut self) {
        self.closed = true;
    }

    /// What is to be done to undo the last step: to be done with [`Self::done_undo`], or
    /// [`Self::clear`] if it cannot be.
    pub fn next_undo(&self) -> Option<Edit> {
        self.undo.last().map(Edit::reversed)
    }

    pub fn done_undo(&mut self) {
        if let Some(edit) = self.undo.pop() {
            self.redo.push(edit);
        }
        self.closed = true;
    }

    /// What is to be done to redo what was undone last.
    pub fn next_redo(&self) -> Option<Edit> {
        self.redo.last().cloned()
    }

    pub fn done_redo(&mut self) {
        if let Some(edit) = self.redo.pop() {
            self.undo.push(edit);
        }
        self.closed = true;
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// The text was changed by other means (a script set it): nothing of this fits any more.
    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
    }
}

/// `edit` done to `text`, if the text is as it expects: what is to be removed is there.
pub fn apply(text: &mut String, edit: &Edit) -> bool {
    let end = edit.start + edit.removed.len();
    if text.get(edit.start..end) != Some(edit.removed.as_str()) {
        return false;
    }
    text.replace_range(edit.start..end, &edit.inserted);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Typed, deleted and composed into a text as a text field does, each recorded.
    struct Field {
        text: String,
        caret: usize,
        history: TextHistory,
    }

    impl Field {
        fn new(text: &str) -> Self {
            Self { text: text.into(), caret: text.len(), history: TextHistory::default() }
        }

        fn edit(&mut self, start: usize, end: usize, inserted: &str, kind: EditKind) {
            let before = Selection::caret(self.caret);
            let removed = self.text[start..end].to_owned();
            self.text.replace_range(start..end, inserted);
            self.caret = start + inserted.len();
            let after = Selection::caret(self.caret);
            self.history.record(Edit { start, removed, inserted: inserted.into(), before, after, kind });
        }

        fn typed(&mut self, text: &str) {
            for character in text.chars() {
                self.edit(self.caret, self.caret, &character.to_string(), EditKind::Typing);
            }
        }

        fn backspace(&mut self) {
            let start = self.text[..self.caret].char_indices().last().map_or(0, |(at, _)| at);
            self.edit(start, self.caret, "", EditKind::DeleteBackward);
        }

        fn undo(&mut self) -> bool {
            let Some(edit) = self.history.next_undo() else { return false };
            assert!(apply(&mut self.text, &edit));
            self.caret = edit.after.focus;
            self.history.done_undo();
            true
        }

        fn redo(&mut self) -> bool {
            let Some(edit) = self.history.next_redo() else { return false };
            assert!(apply(&mut self.text, &edit));
            self.caret = edit.after.focus;
            self.history.done_redo();
            true
        }
    }

    #[test]
    fn typing_is_one_step() {
        let mut field = Field::new("Hi ");
        field.typed("there, ünd more");
        assert!(field.undo());
        assert_eq!((field.text.as_str(), field.caret), ("Hi ", 3));
        assert!(!field.undo());
        assert!(field.redo());
        assert_eq!(field.text, "Hi there, ünd more");
        assert!(!field.redo());
    }

    #[test]
    fn kinds_and_caret_moves_part_steps() {
        let mut field = Field::new("");
        field.typed("abc");
        field.backspace();
        field.backspace();
        field.typed("xy");
        assert_eq!(field.text, "axy");
        field.undo();
        assert_eq!(field.text, "a");
        field.undo();
        assert_eq!(field.text, "abc");
        field.undo();
        assert_eq!(field.text, "");
        // The caret elsewhere: a step of its own.
        let mut field = Field::new("");
        field.typed("ab");
        field.caret = 0;
        field.typed("X");
        field.undo();
        assert_eq!(field.text, "ab");
        field.history.close_step();
        field.caret = 2;
        field.typed("c");
        field.history.close_step();
        field.typed("d");
        field.undo();
        assert_eq!(field.text, "abc");
    }

    #[test]
    fn a_new_edit_ends_what_could_be_redone() {
        let mut field = Field::new("");
        field.typed("one");
        field.history.close_step();
        field.typed(" two");
        field.undo();
        field.typed(" 2");
        assert!(!field.redo());
        field.undo();
        field.undo();
        assert_eq!(field.text, "");
    }

    #[test]
    fn composing_is_one_step() {
        let mut field = Field::new("a");
        let edits = [(1, 1, "k"), (1, 2, "か"), (1, 4, "かn"), (1, 5, "かな")];
        for (start, end, text) in edits {
            // (Each selects what the last put in.)
            field.caret = end;
            field.history.record(Edit {
                start,
                removed: field.text[start..end].to_owned(),
                inserted: text.into(),
                before: Selection { anchor: start, focus: end },
                after: Selection::caret(start + text.len()),
                kind: EditKind::Composing,
            });
            field.text.replace_range(start..end, text);
        }
        assert_eq!(field.text, "aかな");
        field.undo();
        assert_eq!(field.text, "a");
    }

    #[test]
    fn what_was_composed_and_given_up_is_no_step() {
        let mut field = Field::new("");
        field.edit(0, 0, "abc", EditKind::Typing);
        field.edit(3, 3, "k", EditKind::Composing);
        field.edit(3, 4, "", EditKind::Composing);
        field.undo();
        assert_eq!(field.text, "");
    }

    #[test]
    fn a_text_that_was_changed_is_not_undone_wrongly() {
        let mut field = Field::new("");
        field.typed("abc");
        field.text = "zzz".into();
        let edit = field.history.next_undo().unwrap();
        assert!(!apply(&mut field.text, &edit));
        assert_eq!(field.text, "zzz");
    }

    #[test]
    fn what_is_kept() {
        let mut history = TextHistory::default();
        for at in 0..MOST_STEPS + 10 {
            history.record(Edit {
                start: at,
                removed: String::new(),
                inserted: "x".into(),
                before: Selection::caret(at),
                after: Selection::caret(at + 1),
                kind: EditKind::Other,
            });
        }
        assert_eq!(history.undo.len(), MOST_STEPS);
        history.record(Edit {
            start: 0,
            removed: String::new(),
            inserted: "y".repeat(MOST_TEXT),
            before: Selection::default(),
            after: Selection::default(),
            kind: EditKind::Other,
        });
        assert_eq!(history.undo.len(), 1);
    }
}
