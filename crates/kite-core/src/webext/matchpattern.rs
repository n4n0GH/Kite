//! WebExtension match patterns and globs.
//! <https://developer.mozilla.org/docs/Mozilla/Add-ons/WebExtensions/Match_patterns>
//!
//! Patterns are compiled to a regular expression. (What a page is given to compare with,
//! `kite_core::webext::scripts` writes itself.)

use regex::Regex;

#[derive(Debug, Clone)]
pub struct MatchPattern {
    pub source: String,
    regex: Regex,
}

fn escape(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if "\\.+*?()|[]{}^$/".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

impl MatchPattern {
    pub fn parse(p: &str) -> Result<Self, String> {
        let regex = Regex::new(&Self::to_regex(p)?).map_err(|e| e.to_string())?;
        Ok(Self { source: p.to_owned(), regex })
    }

    fn to_regex(p: &str) -> Result<String, String> {
        if p == "<all_urls>" {
            return Ok(r"^(https?|wss?|ftp|file|data):".into());
        }
        let (scheme, rest) = p.split_once("://").ok_or_else(|| format!("invalid match pattern: {p}"))?;
        let scheme_re = match scheme {
            "*" => "(https?|wss?)".to_string(),
            "http" | "https" | "ws" | "wss" | "ftp" | "file" | "data" | "moz-extension" => escape(scheme),
            _ => return Err(format!("invalid scheme in match pattern: {p}")),
        };
        let (host, path) = match rest.find('/') {
            Some(i) => (&rest[..i], &rest[i..]),
            None if scheme == "file" => ("", "/*"),
            None => return Err(format!("match pattern without path: {p}")),
        };
        let host_re = if host == "*" {
            r"[^/]*".to_string()
        } else if let Some(h) = host.strip_prefix("*.") {
            format!(r"([^/@:]*\.)?{}(:[0-9]+)?", escape(h))
        } else if host.contains('*') {
            return Err(format!("invalid host in match pattern: {p}"));
        } else if host.is_empty() {
            String::new()
        } else {
            format!(r"{}(:[0-9]+)?", escape(host))
        };
        let path_re: String = path.split('*').map(escape).collect::<Vec<_>>().join(".*");
        Ok(format!("^{scheme_re}://{host_re}{path_re}$"))
    }

    pub fn matches(&self, url: &str) -> bool {
        // Patterns ignore the fragment.
        let url = url.split('#').next().unwrap_or(url);
        self.regex.is_match(url)
    }

    /// Does this host permission take in every page `other` can match? (A
    /// host permission's path doesn't count, as in browsers.)
    pub fn covers(&self, other: &MatchPattern) -> bool {
        if self.source == "<all_urls>" {
            return !other.source.starts_with("moz-extension:");
        }
        let split = |p: &str| -> Option<(String, String)> {
            let (scheme, rest) = p.split_once("://")?;
            let host = rest.split('/').next().unwrap_or("");
            Some((scheme.to_owned(), host.to_ascii_lowercase()))
        };
        let (Some((ss, sh)), Some((os, oh))) = (split(&self.source), split(&other.source)) else { return false };
        let scheme_ok = ss == os || (ss == "*" && ["http", "https", "ws", "wss"].contains(&os.as_str()));
        let host_ok = sh == "*"
            || sh == oh
            || sh.strip_prefix("*.").is_some_and(|d| {
                let o = oh.strip_prefix("*.").unwrap_or(&oh);
                o == d || o.ends_with(&format!(".{d}"))
            });
        scheme_ok && host_ok
    }

    /// Does this host permission take in a cookie? One for a domain (".example.org") is every
    /// host's under it, and so also the permission's for one of them; its path doesn't count.
    pub fn takes_cookie(&self, domain: &str, secure: bool) -> bool {
        if self.source == "<all_urls>" {
            return true;
        }
        let Some((scheme, rest)) = self.source.split_once("://") else { return false };
        if !(scheme == "*" || scheme == "https" || (scheme == "http" && !secure)) {
            return false;
        }
        let host = rest.split('/').next().unwrap_or("").to_ascii_lowercase();
        let (whole, name) = (domain.starts_with('.'), domain.trim_start_matches('.').to_ascii_lowercase());
        let under = |a: &str, b: &str| a == b || a.strip_suffix(b).is_some_and(|rest| rest.ends_with('.'));
        host == "*" || host == name || host.strip_prefix("*.").is_some_and(|h| under(&name, h)) || (whole && under(host.trim_start_matches("*."), &name))
    }
}

/// `include_globs` / `exclude_globs`: `*` any run, `?` one char, whole URL.
pub fn glob_to_regex(glob: &str) -> String {
    let mut out = String::from("^");
    for c in glob.chars() {
        match c {
            '*' => out.push_str(".*"),
            '?' => out.push('.'),
            c => out.push_str(&escape(&c.to_string())),
        }
    }
    out.push('$');
    out
}

#[derive(Debug, Clone, Default)]
pub struct MatchSet(pub Vec<MatchPattern>);

impl MatchSet {
    pub fn parse<'a>(patterns: impl IntoIterator<Item = &'a str>) -> Self {
        MatchSet(patterns.into_iter().filter_map(|p| MatchPattern::parse(p).ok()).collect())
    }
    pub fn matches(&self, url: &str) -> bool {
        self.0.iter().any(|p| p.matches(url))
    }
    /// Do these host permissions take in all that the pattern does? (No for one that is none.)
    pub fn covers(&self, pattern: &str) -> bool {
        MatchPattern::parse(pattern).is_ok_and(|p| self.0.iter().any(|h| h.covers(&p)))
    }
}

/// Is this a permission string that is actually a host pattern?
pub fn is_host_pattern(p: &str) -> bool {
    p == "<all_urls>" || p.contains("://")
}

#[cfg(test)]
mod tests {

    #[test]
    fn host_permissions_cover_patterns() {
        let c = |h: &str, p: &str| MatchPattern::parse(h).unwrap().covers(&MatchPattern::parse(p).unwrap());
        assert!(c("<all_urls>", "https://a.b/*"));
        assert!(c("*://*/*", "https://a.b/x/*"));
        assert!(c("*://*.example.com/*", "https://example.com/*"));
        assert!(c("*://*.example.com/*", "https://*.mail.example.com/*"));
        assert!(c("https://a.b/only", "https://a.b/*"));
        assert!(!c("https://a.b/*", "http://a.b/*"));
        assert!(!c("*://*.example.com/*", "https://evilexample.com/*"));
        assert!(!c("https://a.b/*", "https://*/*"));
        assert!(!c("*://*/*", "<all_urls>"));
        assert!(!c("*://*/*", "file:///*"));
    }

    #[test]
    fn cookies_of_hosts() {
        let c = |h: &str, domain: &str, secure: bool| MatchPattern::parse(h).unwrap().takes_cookie(domain, secure);
        assert!(c("<all_urls>", "a.b", true) && c("*://*/*", ".a.b", false));
        assert!(c("https://shop.example/*", "shop.example", true) && c("https://shop.example/x", ".shop.example", false));
        assert!(c("https://www.shop.example/*", ".shop.example", true), "a cookie of all hosts under it");
        assert!(!c("https://www.shop.example/*", "shop.example", true), "of that host alone");
        assert!(c("*://*.shop.example/*", "www.shop.example", true) && !c("*://*.shop.example/*", "myshop.example", true));
        assert!(!c("http://shop.example/*", "shop.example", true) && c("http://shop.example/*", "shop.example", false));
        assert!(!c("https://shop.example/*", "bank.example", false));
    }

    use super::*;
    #[test]
    fn patterns() {
        let m = |p: &str, u: &str| MatchPattern::parse(p).unwrap().matches(u);
        assert!(m("<all_urls>", "https://a.b/"));
        assert!(m("<all_urls>", "file:///etc/hosts"));
        assert!(!m("<all_urls>", "kite:start"));
        assert!(m("*://*.mozilla.org/*", "https://mozilla.org/"));
        assert!(m("*://*.mozilla.org/*", "http://a.b.mozilla.org/x?y#z"));
        assert!(!m("*://*.mozilla.org/*", "https://notmozilla.org/"));
        assert!(!m("*://*.mozilla.org/*", "ftp://mozilla.org/"));
        assert!(m("https://example.com/foo*", "https://example.com:8443/foobar"));
        assert!(!m("https://example.com/foo*", "https://example.com/bar"));
        assert!(m("*://*/*", "https://anything.test/path"));
        assert!(m("file:///home/*", "file:///home/user/a.html"));
        assert!(m("https://example.com/*.js", "https://example.com/a/b.js"));
        assert!(MatchPattern::parse("https://*foo.com/*").is_err());
        assert!(MatchPattern::parse("chrome://x/*").is_err());
        let g = Regex::new(&glob_to_regex("*://*.example.com/a?c*")).unwrap();
        assert!(g.is_match("https://www.example.com/abcdef"));
    }
}
