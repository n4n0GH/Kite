//! What "copy" on Kite's error pages puts on the clipboard (the user's ask, 2026-12-20: "so
//! it's easier to paste issues into an agent for debugging"): a report in Markdown of a page
//! that could not be loaded, a tab that crashed or a certificate that was refused. What is
//! known of the failure, which Kite, engines and system these are, what the tab's console
//! and Kite's log said last, and for a crash where it happened.
//!
//! It is made when it is asked for and goes nowhere but to the clipboard. The home folder's
//! name is taken out; addresses are those on the page itself, and the log's, which a private
//! window has scrambled.

use kite_core::crashlog;
use serde_json::Value;
use std::path::Path;

const LOG_LINES: usize = 40;
const CONSOLE_LINES: usize = 30;
const CRASH_LINES: usize = 120;
/// A line of a log can be a whole page.
const LINE: usize = 600;

/// `given` (PostScreen.qml, WebTab.qml): `title`, `facts` (pairs of a label and what it
/// says), `crash` (whether a crash report belongs to it), `tab` (its number), `platform`
/// (Qt's name for the display) and `console` (`{level, text, url, line}` each).
pub fn text(given: &Value) -> String {
    let dir = crate::crash::dir();
    let read = |name: &str| dir.and_then(|dir| tail_of(&dir.join(name), 256 * 1024));
    let crash = if given["crash"] == true { read(crashlog::CRASH) } else { None };
    let mut engines = crate::ffi::engine_info().lines().map(str::to_owned).collect::<Vec<_>>();
    engines.retain(|line| !line.is_empty());
    let report = compose(given, &about_kite(), &engines, &about_system(given), read(crashlog::LOG).as_deref(), crash.as_deref());
    match std::env::var("HOME") {
        Ok(home) if home.len() > 1 => report.replace(&home, "~"),
        _ => report,
    }
}

fn compose(given: &Value, kite: &str, engines: &[String], system: &[(&str, String)], log: Option<&str>, crash: Option<&str>) -> String {
    let text_of = |v: &Value| v.as_str().unwrap_or("").trim().to_owned();
    let mut out = format!("# Kite: {}\n\n", text_of(&given["title"]));
    for fact in given["facts"].as_array().into_iter().flatten() {
        out.push_str(&format!("- {}: {}\n", text_of(&fact[0]), one_line(&text_of(&fact[1]))));
    }
    out.push_str(&format!("\n## Kite and the system\n\n- Kite: {kite}\n"));
    for engine in engines {
        out.push_str(&format!("- {engine}\n"));
    }
    for (name, value) in system.iter().filter(|(_, value)| !value.is_empty()) {
        out.push_str(&format!("- {name}: {value}\n"));
    }
    let console: Vec<String> = given["console"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|line| {
            let at = match (text_of(&line["url"]), line["line"].as_i64().unwrap_or(0)) {
                (url, _) if url.is_empty() => String::new(),
                (url, 0) => format!(" ({url})"),
                (url, n) => format!(" ({url}:{n})"),
            };
            format!("{}: {}{at}", text_of(&line["level"]), text_of(&line["text"]))
        })
        .collect();
    section(&mut out, "The page's console, last lines", &last(&console, CONSOLE_LINES));
    if let Some(crash) = crash {
        let lines: Vec<String> = last_panic(crash).lines().take(CRASH_LINES).map(str::to_owned).collect();
        section(&mut out, "Where it crashed", &lines);
    }
    if let Some(log) = log {
        let tab = given["tab"].as_i64().unwrap_or(-1);
        let lines: Vec<String> = log.lines().filter(|line| belongs(line, tab)).map(str::to_owned).collect();
        section(&mut out, "Kite's log, last lines", &last(&lines, LOG_LINES));
    }
    out
}

fn section(out: &mut String, title: &str, lines: &[String]) {
    if lines.iter().all(|line| line.trim().is_empty()) {
        return;
    }
    // (A fence longer than any in the text: nothing in it ends the block early.)
    let longest = lines.iter().map(|l| l.trim_start().chars().take_while(|c| *c == '`').count()).max().unwrap_or(0);
    let fence = "`".repeat(longest.max(2) + 1);
    out.push_str(&format!("\n## {title}\n\n{fence}\n"));
    for line in lines {
        out.push_str(&line[..line.floor_char_boundary(LINE)]);
        out.push_str(if line.len() > LINE { " …\n" } else { "\n" });
    }
    out.push_str(&format!("{fence}\n"));
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn last(lines: &[String], most: usize) -> Vec<String> {
    lines[lines.len().saturating_sub(most)..].to_vec()
}

/// Is a line of the log about this tab, or about Kite? What other tabs' pages wrote to their
/// consoles is neither.
fn belongs(line: &str, tab: i64) -> bool {
    if !line.contains(" console::") {
        return true;
    }
    line.split("tab ").skip(1).any(|rest| {
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        digits.parse() == Ok(tab)
    })
}

/// The last of the reports in `crash.txt`, where one follows the other.
fn last_panic(crash: &str) -> &str {
    let start = crash.rmatch_indices("Kite ").map(|(at, _)| at).find(|at| {
        let begins = *at == 0 || crash[..*at].ends_with('\n');
        begins && crash[*at..].lines().next().is_some_and(|line| line.ends_with(" panicked"))
    });
    &crash[start.unwrap_or(0)..]
}

/// The end of a file, from a line's beginning.
fn tail_of(path: &Path, most: u64) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path).ok()?;
    let length = file.metadata().ok()?.len();
    let from = length.saturating_sub(most);
    file.seek(SeekFrom::Start(from)).ok()?;
    let mut bytes = Vec::new();
    file.take(most).read_to_end(&mut bytes).ok()?;
    let text = String::from_utf8_lossy(&bytes).into_owned();
    Some(if from == 0 { text } else { text.split_once('\n').map(|(_, rest)| rest.to_owned()).unwrap_or_default() })
}

fn about_kite() -> String {
    let build = if cfg!(debug_assertions) { "debug build" } else { "release build" };
    let from = if Path::new("/.flatpak-info").exists() {
        ", Flatpak"
    } else if std::env::var_os("APPIMAGE").is_some() {
        ", AppImage"
    } else {
        ""
    };
    format!("{} ({build}{from})", env!("CARGO_PKG_VERSION"))
}

fn about_system(given: &Value) -> Vec<(&'static str, String)> {
    // (In the Flatpak the system's own is at another place.)
    let os = ["/run/host/os-release", "/etc/os-release"].iter().find_map(|file| {
        let text = std::fs::read_to_string(file).ok()?;
        text.lines().find_map(|line| line.strip_prefix("PRETTY_NAME=")).map(|name| name.trim_matches('"').to_owned())
    });
    let kernel = std::fs::read_to_string("/proc/sys/kernel/osrelease").map(|v| v.trim().to_owned()).unwrap_or_default();
    let env = |name: &str| std::env::var(name).unwrap_or_default();
    let desktop = [env("XDG_CURRENT_DESKTOP"), env("KDE_SESSION_VERSION")].into_iter().filter(|v| !v.is_empty()).collect::<Vec<_>>().join(" ");
    vec![
        ("System", os.unwrap_or_default()),
        ("Kernel", kernel),
        ("Desktop", desktop),
        ("Display", given["platform"].as_str().unwrap_or("").to_owned()),
        ("Processor", crate::postscreen::cpu_line()),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const CRASHES: &str = "Kite 1.0.0 panicked\nthread: Script#1\nmessage: the first\n\nKite 1.0.0 panicked\nthread: Script#2\nmessage: Kite is named here\n\nBacktrace:\n   0: script::somewhere\n";
    const LOG: &str =
        "10:00:00 WARN  net::http_loader: slow\n10:00:01 ERROR console::page: tab 12: another's\n10:00:02 ERROR console::page: tab 1: this one's\n";

    #[test]
    fn a_report_holds_what_is_known_and_no_more() {
        let given = json!({"title": "a tab crashed", "tab": 1, "facts": [["Address", "https://a.example/"], ["Cause", "index out\n of bounds"]],
            "console": [{"level": "error", "text": "oops", "url": "https://a.example/x.js", "line": 7}, {"level": "log", "text": "plain"}]});
        let engines = ["Rendering engine: kweb".to_owned()];
        let report = compose(&given, "1.0.0 (debug build)", &engines, &[("System", "openSUSE".into()), ("Desktop", String::new())], Some(LOG), Some(CRASHES));
        for there in [
            "# Kite: a tab crashed\n\n- Address: https://a.example/\n- Cause: index out of bounds\n",
            "- Kite: 1.0.0 (debug build)\n- Rendering engine: kweb\n- System: openSUSE\n",
            "error: oops (https://a.example/x.js:7)\nlog: plain\n",
            "```\nKite 1.0.0 panicked\nthread: Script#2\n",
            "0: script::somewhere",
            "net::http_loader: slow",
            "this one's",
        ] {
            assert!(report.contains(there), "{there:?} is not in\n{report}");
        }
        for not in ["the first", "another's", "Desktop"] {
            assert!(!report.contains(not), "{not:?} is in\n{report}");
        }
        // Nothing known of a part: no such part.
        let report = compose(&json!({"title": "x", "facts": []}), "1", &[], &[], None, None);
        assert!(!report.contains("console") && !report.contains("log") && !report.contains("crashed"), "{report}");
    }

    #[test]
    fn a_fence_in_the_text_ends_nothing() {
        let given = json!({"title": "x", "facts": [], "console": [{"level": "log", "text": "a"}]});
        let report = compose(&given, "1", &[], &[], Some("```\nin the log\n````\n"), None);
        assert!(report.contains("\n`````\n```\nin the log\n````\n`````\n"), "{report}");
    }
}
