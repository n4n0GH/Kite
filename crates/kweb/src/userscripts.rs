//! The scripts a browser wants run in pages: which pages each applies to.
//!
//! A script says so itself, in the header user scripts carry
//! (`// ==UserScript==` … `// ==/UserScript==`): `@match` lines hold match patterns
//! (`*://*.example.org/*`), `@include` and `@exclude` lines hold globs over the whole
//! address. A script applies where one of its patterns matches (or it has none), one of
//! its includes matches (or it has none) and none of its excludes does. That is how
//! Chromium reads the header, which is what Kite's scripts were written for.

use url::Url;

/// Which addresses a script applies to.
#[derive(Default)]
pub(crate) struct Applies {
    patterns: Vec<Pattern>,
    includes: Vec<String>,
    excludes: Vec<String>,
}

enum Pattern {
    All,
    Nothing,
    /// Scheme ("*": http or https), host ("*", "*.x.org" or a host), path glob.
    Parts(String, String, String),
}

impl Applies {
    pub(crate) fn of(source: &str) -> Applies {
        let mut applies = Applies::default();
        let mut inside = false;
        for line in source.lines() {
            let Some(line) = line.trim().strip_prefix("//") else {
                if inside {
                    break;
                }
                // (Only blank lines may come before the header.)
                if line.trim().is_empty() {
                    continue;
                }
                break;
            };
            let line = line.trim();
            if line == "==UserScript==" {
                inside = true;
                continue;
            }
            if line == "==/UserScript==" {
                break;
            }
            if !inside {
                continue;
            }
            let (key, value) = match line.split_once(char::is_whitespace) {
                Some((key, value)) => (key, value.trim()),
                None => continue,
            };
            match key {
                // (One that can't be read is for no page; left out, it would be for all.)
                "@match" => applies.patterns.push(Pattern::parse(value).unwrap_or(Pattern::Nothing)),
                "@include" => applies.includes.push(value.to_owned()),
                "@exclude" => applies.excludes.push(value.to_owned()),
                _ => {}
            }
        }
        applies
    }

    pub(crate) fn to(&self, address: &str) -> bool {
        let Ok(url) = Url::parse(address) else {
            return false;
        };
        (self.patterns.is_empty() || self.patterns.iter().any(|p| p.matches(&url)))
            && (self.includes.is_empty() || self.includes.iter().any(|g| glob(g, address)))
            && !self.excludes.iter().any(|g| glob(g, address))
    }
}

impl Pattern {
    fn parse(text: &str) -> Option<Pattern> {
        if text == "<all_urls>" {
            return Some(Pattern::All);
        }
        let (scheme, rest) = text.split_once("://")?;
        let (host, path) = match rest.find('/') {
            Some(at) => rest.split_at(at),
            None => (rest, "/"),
        };
        Some(Pattern::Parts(scheme.to_ascii_lowercase(), host.to_ascii_lowercase(), path.to_owned()))
    }

    fn matches(&self, url: &Url) -> bool {
        let Pattern::Parts(scheme, host, path) = self else {
            return matches!(self, Pattern::All);
        };
        let scheme_fits = match scheme.as_str() {
            "*" => matches!(url.scheme(), "http" | "https"),
            scheme => url.scheme() == scheme,
        };
        if !scheme_fits {
            return false;
        }
        let its_host = url.host_str().unwrap_or("");
        let host_fits = match host.as_str() {
            "*" => true,
            host => match host.strip_prefix("*.") {
                Some(domain) => its_host == domain || its_host.strip_suffix(domain).is_some_and(|sub| sub.ends_with('.')),
                None => its_host == host,
            },
        };
        if !host_fits {
            return false;
        }
        let mut its_path = url.path().to_owned();
        if let Some(query) = url.query() {
            its_path.push('?');
            its_path.push_str(query);
        }
        glob(path, &its_path)
    }
}

/// `*` stands for any run of characters, `?` for one.
fn glob(pattern: &str, text: &str) -> bool {
    let (pattern, text): (Vec<char>, Vec<char>) = (pattern.chars().collect(), text.chars().collect());
    let (mut p, mut t) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while t < text.len() {
        if p < pattern.len() && (pattern[p] == '?' || pattern[p] == text[t]) {
            p += 1;
            t += 1;
        } else if p < pattern.len() && pattern[p] == '*' {
            star = Some((p, t));
            p += 1;
        } else if let Some((at, taken)) = star {
            p = at + 1;
            t = taken + 1;
            star = Some((at, taken + 1));
        } else {
            return false;
        }
    }
    pattern[p..].iter().all(|c| *c == '*')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_script_without_a_header_applies_everywhere() {
        assert!(Applies::of("let a = 1;").to("https://example.org/a"));
    }

    #[test]
    fn match_patterns() {
        let applies = Applies::of("// ==UserScript==\n// @match *://*.example.org/docs/*\n// ==/UserScript==\n1");
        assert!(applies.to("https://example.org/docs/a"));
        assert!(applies.to("http://www.example.org/docs/a?b=1"));
        assert!(!applies.to("https://badexample.org/docs/a"));
        assert!(!applies.to("https://example.org/other"));
        assert!(!applies.to("file:///docs/a"));
    }

    #[test]
    fn includes_and_excludes() {
        let applies = Applies::of("// ==UserScript==\n// @name x\n// @match <all_urls>\n// @include *wiki*\n// @exclude *://*/private/*\n// ==/UserScript==");
        assert!(applies.to("https://en.wikipedia.org/wiki/Kite"));
        assert!(!applies.to("https://example.org/"));
        assert!(!applies.to("https://wiki.example.org/private/x"));
    }

    #[test]
    fn a_host_alone() {
        let applies = Applies::of("// ==UserScript==\n// @match *://accounts.google.com/*\n// ==/UserScript==");
        assert!(applies.to("https://accounts.google.com/signin"));
        assert!(!applies.to("https://google.com/"));
    }
}
