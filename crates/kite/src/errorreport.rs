//! What "copy" on Kite's error pages puts on the clipboard (the user's ask, 2026-12-20: "so
//! it's easier to paste issues into an agent for debugging"): a report in Markdown of a page
//! that could not be loaded, a tab that crashed or a certificate that was refused. What is
//! known of the failure, which Kite, engines and system these are, what the tab's console
//! and Kite's log said last, and for a crash where it happened.
//!
//! It is made when it is asked for and goes nowhere but to the clipboard. The home folder's
//! name is taken out, and so are the addresses and names of other sites than the tab's in
//! Kite's log, which is of all tabs. (What the engine itself has to say there often doesn't
//! say of which tab.) A private window's are scrambled in the log already.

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
        let lines = last(&of_tab(log, given["tab"].as_i64().unwrap_or(-1)), LOG_LINES);
        section(&mut out, "Kite's log, last lines", &without_other_sites(&lines, log, &sites_of(given)));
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

/// The log's lines about this tab, or about Kite: without what other tabs' pages wrote to their
/// consoles, all lines of it. (Lines that go on with one before them are indented, and only a
/// first line has the time before it.)
fn of_tab(log: &str, tab: i64) -> Vec<String> {
    let begins = |line: &str| line.as_bytes().get(..3).is_some_and(|b| b[0].is_ascii_digit() && b[1].is_ascii_digit() && b[2] == b':');
    let mut ours = false;
    let mut lines = vec![];
    for line in log.lines() {
        if begins(line) {
            ours = belongs(line, tab);
        }
        if ours {
            lines.push(line.to_owned());
        }
    }
    lines
}

/// The hosts that the tab's page has to do with, as far as the report says so itself: that of
/// its address, and those in its console.
fn sites_of(given: &Value) -> Vec<String> {
    let mut sites = vec![];
    let mut look = |text: &str| {
        crashlog::replace_urls(text, |address| {
            sites.extend(crashlog::host_in(address).map(|host| host.strip_prefix("www.").map(str::to_owned).unwrap_or(host)));
            None
        });
    };
    given["facts"].as_array().into_iter().flatten().for_each(|fact| look(fact[1].as_str().unwrap_or("")));
    for line in given["console"].as_array().into_iter().flatten() {
        look(line["url"].as_str().unwrap_or(""));
        look(line["text"].as_str().unwrap_or(""));
    }
    sites
}

fn is_of(host: &str, site: &str) -> bool {
    host.strip_suffix(site).is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
}

/// `lines` of the `log` with the addresses of other sites than these taken out, and their names
/// wherever they stand alone ("page process 20 (example.org)").
fn without_other_sites(lines: &[String], log: &str, sites: &[String]) -> Vec<String> {
    let ours = |host: &str| sites.iter().any(|site| is_of(host, site));
    let mut names = std::collections::BTreeSet::new();
    let mut note = |host: &str| {
        // (With the names above it: "www.example.org" is spoken of as "example.org" too. Not
        // those of numbers, and no single words, which are words of the log's own as well.)
        let mut name = host;
        while name.contains('.') && !name.contains(':') && !ours(name) && !sites.iter().any(|site| is_of(site, name)) {
            names.insert(name.to_owned());
            if name.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
                break;
            }
            name = name.split_once('.').map_or("", |(_, rest)| rest);
        }
    };
    crashlog::replace_urls(log, |address| {
        crashlog::host_in(address).iter().for_each(|host| note(host));
        None
    });
    for rest in log.split("page process ").skip(1) {
        let number = rest.trim_start_matches(|c: char| c.is_ascii_digit());
        if let Some((host, _)) = number.strip_prefix(" (").and_then(|rest| rest.split_once(')')) {
            note(host);
        }
    }
    let mut names: Vec<String> = names.into_iter().collect();
    names.sort_by_key(|name| std::cmp::Reverse(name.len()));
    lines
        .iter()
        .map(|line| {
            let line = crashlog::replace_urls(line, |address| (!stays(address, &ours)).then(|| "(an address of another site)".to_owned()));
            names.iter().fold(line, |line, name| without_name(&line, name))
        })
        .collect()
}

/// An address that may be seen: the tab's own site's, or of no site at all (Kite's pages, an
/// extension's, the system's files).
fn stays(address: &str, ours: &dyn Fn(&str) -> bool) -> bool {
    let scheme = address.split(':').next().unwrap_or("").to_ascii_lowercase();
    match scheme.as_str() {
        "about" | "kite" | "qrc" | "moz-extension" | "chrome-extension" => true,
        "file" => ["/usr/", "/app/"].iter().any(|system| address[scheme.len() + 1..].trim_start_matches("//").starts_with(system)),
        _ => crashlog::host_in(address).is_some_and(|host| ours(&host)),
    }
}

/// The name of another site taken out where it stands alone, or as the end of a host's.
fn without_name(line: &str, name: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    let goes_on = |c: char| c.is_ascii_alphanumeric() || c == '-';
    while let Some(at) = rest.find(name) {
        let (before, after) = (&rest[..at], &rest[at + name.len()..]);
        let mut next = after.chars();
        let whole = !before.ends_with(goes_on) && !next.next().is_some_and(|c| goes_on(c) || (c == '.' && next.next().is_some_and(goes_on)));
        out.push_str(if whole && before.ends_with('.') { before.trim_end_matches(|c| goes_on(c) || c == '.') } else { before });
        out.push_str(if whole { "another site" } else { name });
        rest = after;
    }
    out + rest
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
        // ("Kite 1.2.3 panicked (a process for pages)"; "Kite 1.2.3 crashed", as crash.rs has them.)
        begins && crash[*at..].lines().next().and_then(|line| line.split(' ').nth(2)).is_some_and(|what| matches!(what, "panicked" | "crashed"))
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

    const CRASHES: &str = "Kite 1.0.0 panicked\nthread: Script#1\nmessage: the first\n\nKite 1.0.0 panicked (a process for pages)\nthread: Script#2\nmessage: Kite is named here\n\nBacktrace:\n   0: script::somewhere\n";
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
            "```\nKite 1.0.0 panicked (a process for pages)\nthread: Script#2\n",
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

    /// The report of 2026-12-28: a site that wasn't reached, with what was looked for in a shop
    /// in another tab.
    #[test]
    fn a_report_has_nothing_of_other_tabs_sites() {
        let log = r#"    at https://shop.example/before
14:54:37.381 WARN  script::document_loader: unknown completed load PageSource("https://www.shop.example/orders?search=secret")
14:54:43.833 ERROR kweb_bridge::theirs: kweb: page process 20 (shop.example) may not speak for another's page (ScriptMsg::BroadcastStorageEvent)
15:09:41.258 WARN  console::page: tab 7: it failed
    h@https://m.media.example/x.js:1:2
    secret words
15:09:41.260 WARN  net: Url { scheme: "https", host: Some(Domain("shop.example")), path: "/secret", query: None }, blob:https://shop.example/secret
15:09:41.261 WARN  net: cookies of images.shop.example and shop.example. Not of shop.example.net, webshop.example
15:09:41.262 WARN  net: https://www.site.example/a?b and https://cdn.site.example/x and https://img.other.example/y
15:09:41.263 WARN  qt: file:///usr/lib64/qt6/qml/a.qml:3 and file:///home/me/secret.pdf and kite:start and nas
15:09:41.264 WARN  net: at 10.0.0.7 as https://10.0.0.7/secret says
15:09:41.265 WARN  console::page: tab 1: this one's
    of two lines
"#;
        let given = json!({"title": "x", "tab": 1, "facts": [["Address", "https://www.site.example/"], ["Cause", "refused"]],
            "console": [{"level": "log", "text": "from https://img.other.example/z", "url": "", "line": 0}]});
        let report = compose(&given, "1", &[], &[], Some(log), None);
        for not in ["secret", "shop.example/", "(shop.example)", "www.shop", "m.media", "before", "tab 7", "10.0.0.7", "/home/me"] {
            assert!(!report.contains(not), "{not:?} is in\n{report}");
        }
        for there in [
            "unknown completed load PageSource(\"(an address of another site)\")",
            "page process 20 (another site) may not speak",
            "cookies of another site and another site. Not of shop.example.net, webshop.example",
            "https://www.site.example/a?b and https://cdn.site.example/x and https://img.other.example/y",
            "file:///usr/lib64/qt6/qml/a.qml:3 and (an address of another site) and kite:start and nas",
            "tab 1: this one's\n    of two lines\n",
        ] {
            assert!(report.contains(there), "{there:?} is not in\n{report}");
        }
    }

    #[test]
    fn a_fence_in_the_text_ends_nothing() {
        let given = json!({"title": "x", "facts": [], "console": [{"level": "log", "text": "a"}]});
        let report = compose(&given, "1", &[], &[], Some("10:00:00 WARN  net: this\n```\nin the log\n````\n"), None);
        assert!(report.contains("\n`````\n10:00:00 WARN  net: this\n```\nin the log\n````\n`````\n"), "{report}");
    }
}
