//! What uBlock Origin's lists say in ways the `adblock` engine doesn't read, said in ways it
//! does. A rule it can't read is dropped without a word, and there is a reason for each:
//! often a site that notices a blocker. (`adblock-check <folder> lost` counts what is left.)

use std::borrow::Cow;
use std::collections::HashSet;

/// Exceptions for all pages (`#@#.ad-slot`): what they take back, of every list. Mostly
/// things put into pages to see whether they get hidden.
pub fn unhidden_everywhere<'a>(lists: impl Iterator<Item = &'a str>) -> HashSet<String> {
    lists.flat_map(str::lines).filter_map(|l| l.trim().strip_prefix("#@#")).filter(|s| !s.starts_with(['+', '^'])).map(str::to_owned).collect()
}

/// A list as the engine reads it: without what `unhidden` takes back, and with the arguments
/// of scriptlets quoted its way.
pub fn for_engine(list: &str, unhidden: &HashSet<String>) -> String {
    let mut out = String::with_capacity(list.len() + 1024);
    for line in list.lines() {
        let mut line = Cow::Borrowed(line);
        if let Some((_, rule)) = line.split_once("##") {
            if unhidden.contains(rule.trim_end()) && !line.contains("#@#") {
                continue;
            }
            if rule.starts_with("+js(") && rule.contains(['"', '\'', '`']) {
                if let Some(requoted) = requote(&line) {
                    line = Cow::Owned(requoted);
                }
            }
        }
        out.push_str(&line);
        out.push('\n');
    }
    out
}

fn requote(line: &str) -> Option<String> {
    let (head, rest) = line.split_once("+js(")?;
    let args = rest.trim_end().strip_suffix(')')?;
    let args = scriptlet_args(args).iter().map(|a| quoted(a)).collect::<Option<Vec<_>>>()?;
    Some(format!("{head}+js({})", args.join(", ")))
}

/// Where the next `separator` is from `from` on that no backslash is in front of, or the end;
/// and whether one that is escaped was passed.
fn next_separator(text: &str, from: usize, separator: char) -> (usize, bool) {
    let mut escaped = false;
    for (at, _) in text[from..].match_indices(separator) {
        let before = &text[from..from + at];
        if (before.len() - before.trim_end_matches('\\').len()) % 2 == 0 {
            return (from + at, escaped);
        }
        escaped = true;
    }
    (text.len(), escaped)
}

/// Takes the backslash from in front of each escaped `separator`.
fn unescaped(text: &str, separator: char) -> String {
    let mut out = String::with_capacity(text.len());
    let mut slashes = 0;
    for c in text.chars() {
        if c == separator && slashes % 2 == 1 {
            out.pop();
        }
        slashes = if c == '\\' { slashes + 1 } else { 0 };
        out.push(c);
    }
    out
}

/// A scriptlet's arguments as uBO reads them (its arglist-parser.js): a quote in front counts
/// only if its other half ends the argument; otherwise it is a character like others
/// (`"enabled":true, "enabled":false`), where the engine drops the rule.
fn scriptlet_args(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut at = 0;
    let space = |from: usize| from + (text[from..].len() - text[from..].trim_start().len());
    while at < text.len() {
        let start = space(at);
        if let Some(quote) = text[start..].chars().next().filter(|c| matches!(c, '"' | '\'' | '`')) {
            let (end, escaped) = next_separator(text, start + 1, quote);
            if end < text.len() {
                let after = space(end + 1);
                if after == text.len() || text[after..].starts_with(',') {
                    let arg = &text[start + 1..end];
                    out.push(if escaped { unescaped(arg, quote) } else { arg.to_owned() });
                    at = after + 1;
                    continue;
                }
            }
        }
        let (end, escaped) = next_separator(text, start, ',');
        let arg = text[start..end].trim_end();
        out.push(if escaped { unescaped(arg, ',') } else { arg.to_owned() });
        at = end + 1;
    }
    out
}

/// An argument written so that the engine reads just that. None if it can't be.
fn quoted(arg: &str) -> Option<String> {
    let odd_end = (arg.len() - arg.trim_end_matches('\\').len()) % 2 == 1;
    let bare = !arg.starts_with(['"', '\'', '`']) && arg.trim() == arg && !odd_end;
    if bare && !arg.contains(',') {
        return Some(arg.to_owned());
    }
    if odd_end {
        return None;
    }
    if let Some(quote) = ['\'', '"', '`'].into_iter().find(|q| !arg.contains(*q)) {
        return Some(format!("{quote}{arg}{quote}"));
    }
    (bare && !arg.contains("\\,")).then(|| arg.replace(',', "\\,"))
}

/// `*$script,3p,denyallow=a.com|b.com,domain=x.com`: blocks, but not what goes to those. The
/// engine has no such option: the rule without it, and the hosts.
pub fn without_denyallow(line: &str) -> Option<(String, Vec<String>)> {
    let (pattern, options) = line.trim().rsplit_once('$')?;
    if line.starts_with(['!', '@']) || line.contains("##") {
        return None;
    }
    let mut hosts = Vec::new();
    let mut kept = Vec::new();
    for option in options.split(',') {
        match option.strip_prefix("denyallow=") {
            Some(list) => hosts.extend(list.split('|').map(str::to_owned)),
            None => kept.push(option),
        }
    }
    (!hosts.is_empty() && !kept.is_empty()).then(|| (format!("{pattern}${}", kept.join(",")), hosts))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_as_ubo_reads_them() {
        for (text, wanted) in [
            ("a, b,c", vec!["a", "b", "c"]),
            ("rpnt, script, \"x\":true, \"x\":false", vec!["rpnt", "script", "\"x\":true", "\"x\":false"]),
            ("nostif, '0x", vec!["nostif", "'0x"]),
            ("aeld, , '\\')", vec!["aeld", "", "'\\')"]),
            ("a, 'b, c' , d", vec!["a", "b, c", "d"]),
            ("a, 'it\\'s', x\\, y", vec!["a", "it's", "x, y"]),
            ("a, /\\,\\d/", vec!["a", "/,\\d/"]),
            ("a, 'b' c, d", vec!["a", "'b' c", "d"]),
        ] {
            assert_eq!(scriptlet_args(text), wanted, "{text}");
        }
    }

    #[test]
    fn written_the_engines_way() {
        assert_eq!(quoted("plain").unwrap(), "plain");
        assert_eq!(quoted("").unwrap(), "");
        assert_eq!(quoted("\"x\":1").unwrap(), "'\"x\":1'");
        assert_eq!(quoted("a, 'b'").unwrap(), "\"a, 'b'\"");
        assert_eq!(quoted("a, '\"`").unwrap(), "a\\, '\"`");
        assert!(quoted("a\\").is_none());
    }

    #[test]
    fn taken_back_everywhere() {
        let unhidden = unhidden_everywhere(["#@#.ad-slot\nx.test#@#.kept\n#@#+js()\n#@#^b\n"].into_iter());
        assert_eq!(for_engine("##.ad-slot\n##.kept\nx.test##.ad-slot\n||ads.test^\n", &unhidden), "##.kept\n||ads.test^\n");
    }

    #[test]
    fn denyallow_taken_apart() {
        assert_eq!(
            without_denyallow("*$script,3p,denyallow=a.test|b.test,domain=x.test"),
            Some(("*$script,3p,domain=x.test".into(), vec!["a.test".into(), "b.test".into()]))
        );
        assert_eq!(without_denyallow("*$script,3p,domain=x.test"), None);
        assert_eq!(without_denyallow("@@*$script,denyallow=a.test"), None);
    }
}
