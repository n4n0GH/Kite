//! What the Settings window's pages say, for searching it (the search field above its
//! sidebar, and the command palette): read from the QML of the pages as Kite has it
//! (`PreferencesWindow.qml` and the pages it shows), so that it says what they say.
//!
//! An entry is a text a page shows: a setting's label or text, a choice of a list, a
//! section's title or a hint under a setting, with the page it is on. The texts are the
//! string literals given to `text:`, `Kirigami.FormData.label:` and a list's `model: [ ]`,
//! in the components the window shows as pages (its `case "<page>": return <id>`).

use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Entry {
    /// The page's key ("browsing").
    pub page: String,
    pub text: String,
    /// "page", "section", "setting" or "hint".
    pub kind: &'static str,
    /// What to look for on the page to show it: the text itself, or (for what a
    /// plugin's settings say) the plugin's name, whose row holds them.
    pub anchor: String,
}

/// What comes before the next statement of a line: up to a `;` that stands outside a string.
fn statement(rest: &str) -> &str {
    let (mut quoted, mut escaped) = (false, false);
    for (at, c) in rest.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' if quoted => escaped = true,
            '"' => quoted = !quoted,
            ';' if !quoted => return &rest[..at],
            _ => {}
        }
    }
    rest
}

/// The string literals of a line, in order (with `\"` and `\\` in them as they read).
fn literals(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c != '"' {
            continue;
        }
        let mut s = String::new();
        let mut closed = false;
        while let Some(c) = chars.next() {
            match c {
                '\\' => {
                    if let Some(next) = chars.next() {
                        s.push(match next {
                            'n' => ' ',
                            other => other,
                        });
                    }
                }
                '"' => {
                    closed = true;
                    break;
                }
                other => s.push(other),
            }
        }
        if closed {
            out.push(s);
        }
    }
    out
}

/// A text worth finding: words, not a key, an icon name or a lone symbol.
fn is_text(s: &str) -> bool {
    let s = s.trim();
    s.chars().filter(|c| c.is_alphabetic()).count() >= 3
        && (s.contains(' ') || s.chars().next().is_some_and(|c| c.is_uppercase()))
        && !s.starts_with("qrc:")
        && !s.contains("://")
}

/// What follows `key:` on the line, if the key is there as a property.
fn after<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let mut from = 0;
    while let Some(at) = line[from..].find(key) {
        let at = from + at;
        let before = line[..at].chars().last();
        if !before.is_some_and(|c| c.is_alphanumeric() || c == '_') {
            return Some(&line[at + key.len()..]);
        }
        from = at + key.len();
    }
    None
}

/// The entries of one QML text, all of it on `page` (a page of its own, as
/// ParentalPage.qml, or a plugin's settings page with `anchor` its name).
fn entries_of(qml: &str, page: &str, anchor: Option<&str>, out: &mut Vec<Entry>) {
    let mut pending_hint = false;
    let mut continuing: Option<&'static str> = None;
    for line in qml.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("//") {
            continue;
        }
        let kind_of_line = if trimmed.contains("Hint {") || trimmed.starts_with("Hint") || trimmed.contains("SettingsHint") {
            "hint"
        } else if trimmed.contains("SectionHeader") {
            "section"
        } else if pending_hint {
            "hint"
        } else {
            "setting"
        };
        if trimmed.ends_with("Hint {") || trimmed == "SettingsHint {" {
            pending_hint = true;
        }
        let mut found: Vec<(String, &'static str)> = Vec::new();
        // A text given over several lines (`text: cond\n ? "a"\n : "b"`).
        if let Some(kind) = continuing {
            if trimmed.starts_with('?') || trimmed.starts_with(':') || trimmed.starts_with('+') || trimmed.starts_with('"') {
                found.extend(literals(trimmed).into_iter().map(|s| (s, kind)));
            } else {
                continuing = None;
            }
        }
        if let Some(rest) = after(line, "text:") {
            let rest = statement(rest);
            let lits = literals(rest);
            if lits.is_empty() && !rest.trim().is_empty() && !rest.contains('}') {
                continuing = Some(kind_of_line);
            }
            found.extend(lits.into_iter().map(|s| (s, kind_of_line)));
            if kind_of_line == "hint" {
                pending_hint = false;
            }
        }
        if let Some(rest) = after(line, "FormData.label:") {
            if let Some(label) = literals(statement(rest)).into_iter().next() {
                found.push((label, "setting"));
            }
        }
        if let Some(rest) = after(line, "model:").filter(|rest| rest.trim_start().starts_with('[')) {
            let list = rest.split(']').next().unwrap_or("");
            found.extend(literals(list).into_iter().map(|s| (s, "setting")));
        }
        for (text, kind) in found {
            let text = text.trim().trim_end_matches(':').trim().to_owned();
            if !is_text(&text) {
                continue;
            }
            if out.iter().any(|e| e.page == page && e.text == text) {
                continue;
            }
            out.push(Entry { page: page.to_owned(), anchor: anchor.map_or_else(|| text.clone(), str::to_owned), text, kind });
        }
    }
}

/// The index: `prefs` is PreferencesWindow.qml, `pages` its pages' titles (key, title),
/// `own_pages` pages of their own file (key, QML), `plugins` plugins' settings pages
/// (name, QML), which are shown on the Plugins & Extensions page.
pub fn build(prefs: &str, pages: &[(&str, &str)], own_pages: &[(&str, &str)], plugins: &[(&str, &str)]) -> Vec<Entry> {
    // Which component each page is: `case "<page>": return <id>` and `default: return <id>`.
    let mut page_of: Vec<(String, String)> = Vec::new();
    for line in prefs.lines() {
        let t = line.trim();
        if let Some((key, id)) = t.strip_prefix("case \"").and_then(|rest| rest.split_once("\": return ")) {
            page_of.push((id.trim().to_owned(), key.to_owned()));
        } else if let Some(id) = t.strip_prefix("default: return ") {
            page_of.push((id.trim().to_owned(), "general".to_owned()));
        }
    }
    let mut out: Vec<Entry> =
        pages.iter().map(|(key, title)| Entry { page: (*key).to_owned(), text: (*title).to_owned(), kind: "page", anchor: String::new() }).collect();
    // The window's text, cut at its components of four spaces in: each page's text is
    // that of its component.
    let lines: Vec<&str> = prefs.lines().collect();
    let mut i = 0;
    while i < lines.len() {
        if lines[i] == "    Component {" {
            let id = lines.get(i + 1).and_then(|l| l.trim().strip_prefix("id:")).map(|id| id.trim().to_owned());
            let start = i;
            i += 1;
            while i < lines.len() && lines[i] != "    }" {
                i += 1;
            }
            if let Some(page) = id.and_then(|id| page_of.iter().find(|(c, _)| *c == id).map(|(_, p)| p.clone())) {
                entries_of(&lines[start..i].join("\n"), &page, None, &mut out);
            }
        }
        i += 1;
    }
    for (page, qml) in own_pages {
        entries_of(qml, page, None, &mut out);
    }
    for (name, qml) in plugins {
        entries_of(qml, "extensions", Some(name), &mut out);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const PREFS: &str = r#"
    Component {
        id: general
        PageColumn {
            SectionHeader { text: "Startup" }
            Form {
                Check { Kirigami.FormData.label: "On start:"; text: "Open the last session"; key: "general.restore" }
                QQC2.ComboBox { Kirigami.FormData.label: "Theme:"; model: ["Like the system", "Light", "Dark"] }
            }
            Hint {
                text: enabled
                    ? "What this does when it is on."
                    : "Turn on something else first."
            }
            Hint { Layout.maximumWidth: -1; text: "A hint with \"quotes\" in it." }
            Hint { visible: true; text: "On: this; off: \"that\"; and more." ; opacity: 1 }
            QQC2.Button { icon.name: "edit-delete"; text: "Remove Everything" }
        }
    }
    Component {
        id: notAPage
        Label { text: "Not on a page" }
    }
    Loader {
        sourceComponent: {
            switch (w.page) {
            case "tabs": return tabsPage
            default: return general
            }
        }
    }
    "#;

    #[test]
    fn what_a_page_says() {
        let index = build(PREFS, &[("general", "General")], &[], &[]);
        let has = |kind: &str, text: &str| index.iter().any(|e| e.page == "general" && e.kind == kind && e.text == text);
        assert!(has("page", "General"));
        assert!(has("section", "Startup"));
        assert!(has("setting", "On start"), "a label, without its colon");
        assert!(has("setting", "Open the last session"));
        assert!(has("setting", "Like the system") && has("setting", "Light") && has("setting", "Dark"), "a list's choices");
        assert!(has("hint", "What this does when it is on.") && has("hint", "Turn on something else first."), "a hint over several lines");
        assert!(has("hint", "A hint with \"quotes\" in it."));
        assert!(has("hint", "On: this; off: \"that\"; and more."), "a hint with a semicolon");
        assert!(has("setting", "Remove Everything"));
        assert!(!index.iter().any(|e| e.text.contains("Not on a page")), "a component that is no page");
        assert!(!index.iter().any(|e| e.text.contains("general.restore") || e.text == "edit-delete"), "keys and icons");
    }

    #[test]
    fn plugins_and_pages_of_their_own() {
        let index = build(
            PREFS,
            &[],
            &[("parental", "Label { text: \"Websites for adults are blocked\" }")],
            &[("Vim Keys", "SettingsHint { text: \"Scroll with j and k\" }")],
        );
        assert!(index.iter().any(|e| e.page == "parental" && e.text == "Websites for adults are blocked"));
        let vim = index.iter().find(|e| e.text == "Scroll with j and k").unwrap();
        assert_eq!((vim.page.as_str(), vim.anchor.as_str(), vim.kind), ("extensions", "Vim Keys", "hint"));
    }
}
