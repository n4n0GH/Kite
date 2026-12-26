//! uBlock Origin's HTML filters: `example.com##^script:has-text(adblock)` takes the elements
//! it names out of a page as it is read, before they do anything. The scripts that notice a
//! blocker and close the page are answered by these where they come with the page itself:
//! there is no request to block, and what they do changes too often for a scriptlet.
//!
//! The `adblock` engine doesn't know them, so they are read here; `js/adblock_content.js`
//! applies them, from an isolated world, as the parser comes to each element.

use regex::Regex;
use std::collections::{HashMap, HashSet};

#[derive(Default)]
pub struct HtmlFilters {
    selectors: Vec<String>,
    /// By host, or `name.*` for a name under any public suffix: which selectors, and whether
    /// they apply there or are taken back (`~host`, `#@#^`).
    by_host: HashMap<String, Vec<(usize, bool)>>,
    by_pattern: Vec<(Regex, usize, bool)>,
    /// Taken back everywhere.
    nowhere: HashSet<usize>,
}

/// Does a selector ask that something is *not* in the page? As a page is read, that holds
/// until it comes, so such a rule would take out what it means to keep.
fn needs_whole_page(selector: &str) -> bool {
    static NOT_HAS: std::sync::LazyLock<Option<Regex>> = std::sync::LazyLock::new(|| Regex::new(r":not\([^()]*:has\(|:if-not\(|:not\(:has-text").ok());
    NOT_HAS.as_ref().is_none_or(|r| r.is_match(selector))
}

/// The hosts in front of a rule: a pattern (`/^ads\d+\./`) may have commas of its own.
fn hosts(mut text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    while !text.is_empty() {
        let pattern = text.trim_start_matches('~').starts_with('/');
        let end = if pattern { text.find("/,").map(|at| at + 1) } else { text.find(',') }.unwrap_or(text.len());
        let host = text[..end].trim();
        if !host.is_empty() {
            out.push(host);
        }
        text = text.get(end + 1..).unwrap_or("");
    }
    out
}

impl HtmlFilters {
    /// Reads a list's HTML filters (its `!#if` directives applied already).
    pub fn read(&mut self, list: &str) {
        let mut known: HashMap<String, usize> = self.selectors.iter().enumerate().map(|(i, s)| (s.clone(), i)).collect();
        for line in list.lines() {
            let line = line.trim();
            if line.starts_with('!') {
                continue;
            }
            let (places, selector, takes_out) = match (line.split_once("##^"), line.split_once("#@#^")) {
                (Some((places, selector)), _) => (places, selector.trim(), true),
                (None, Some((places, selector))) => (places, selector.trim(), false),
                _ => continue,
            };
            // (`responseheader(…)` is about the answer's headers, not the page.)
            if selector.is_empty() || selector.starts_with("responseheader(") || needs_whole_page(selector) {
                continue;
            }
            let places = hosts(places);
            // As in uBO: not for every page, or for every page but some.
            if takes_out && places.iter().all(|p| p.starts_with('~')) {
                continue;
            }
            let at = *known.entry(selector.to_owned()).or_insert_with(|| {
                self.selectors.push(selector.to_owned());
                self.selectors.len() - 1
            });
            if places.is_empty() {
                self.nowhere.insert(at);
            }
            for place in places {
                let (place, there) = match place.strip_prefix('~') {
                    Some(place) => (place, !takes_out),
                    None => (place, takes_out),
                };
                // (An exception to an exception isn't one, as in uBO.)
                if there && !takes_out {
                    continue;
                }
                match place.strip_prefix('/').and_then(|p| p.strip_suffix('/')) {
                    Some(pattern) => match Regex::new(pattern) {
                        Ok(pattern) => self.by_pattern.push((pattern, at, there)),
                        Err(e) => log::debug!("adblock: {line}: {e}"),
                    },
                    None => self.by_host.entry(place.to_ascii_lowercase()).or_default().push((at, there)),
                }
            }
        }
    }

    pub fn is_empty(&self) -> bool {
        self.selectors.is_empty()
    }

    /// What is taken out of a page of this host; `domain` is the host's part that was
    /// registered (`example.co.uk`).
    pub fn for_host(&self, host: &str, domain: &str) -> Vec<String> {
        if self.selectors.is_empty() || host.is_empty() {
            return Vec::new();
        }
        let (mut on, mut off) = (Vec::new(), self.nowhere.clone());
        let mut note = |at: usize, there: bool| {
            if !there {
                off.insert(at);
            } else if !on.contains(&at) {
                on.push(at);
            }
        };
        let parents =
            |name: &str| -> Vec<String> { std::iter::successors(Some(name), |n| n.split_once('.').map(|(_, rest)| rest)).map(str::to_owned).collect() };
        let mut names = parents(host);
        // `example.*`: the host without its public suffix.
        if let Some(name) = domain.split_once('.').and_then(|(_, suffix)| host.strip_suffix(suffix)).and_then(|n| n.strip_suffix('.')) {
            names.extend(parents(name).into_iter().map(|n| n + ".*"));
        }
        for name in &names {
            for (at, there) in self.by_host.get(name).into_iter().flatten() {
                note(*at, *there);
            }
        }
        for (pattern, at, there) in &self.by_pattern {
            if pattern.is_match(host) {
                note(*at, *there);
            }
        }
        on.into_iter().filter(|at| !off.contains(at)).map(|at| self.selectors[at].clone()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(list: &str) -> HtmlFilters {
        let mut filters = HtmlFilters::default();
        filters.read(list);
        filters
    }

    #[test]
    fn by_host_with_what_is_under_it() {
        let f = read("news.test,other.test##^script[data-x]\nnews.test##.hidden\n! news.test##^b\nnews.test##+js(set, a, 1)\n");
        for host in ["news.test", "www.news.test", "a.b.news.test"] {
            assert_eq!(f.for_host(host, "news.test"), ["script[data-x]"], "{host}");
        }
        assert!(f.for_host("mynews.test", "mynews.test").is_empty());
        assert!(f.for_host("test", "").is_empty());
        assert!(f.for_host("", "").is_empty());
    }

    #[test]
    fn a_name_under_any_suffix() {
        let f = read("babla.*##^script:has-text(x)\n");
        assert_eq!(f.for_host("www.babla.co.uk", "babla.co.uk").len(), 1);
        assert_eq!(f.for_host("babla.de", "babla.de").len(), 1);
        assert!(f.for_host("babla.example.de", "example.de").is_empty(), "a subdomain's name isn't the site's");
    }

    #[test]
    fn what_is_taken_back() {
        let f = read("news.test,~shop.news.test##^script\nmail.news.test#@#^script\nnews.test##^b\n#@#^b\n");
        assert_eq!(f.for_host("news.test", "news.test"), ["script"]);
        assert!(f.for_host("shop.news.test", "news.test").is_empty());
        assert!(f.for_host("mail.news.test", "news.test").is_empty());
        assert_eq!(f.for_host("www.news.test", "news.test"), ["script"]);
    }

    #[test]
    fn never_for_all_pages() {
        let f = read("##^script\n~news.test##^script\n");
        assert!(f.for_host("any.test", "any.test").is_empty());
        assert!(f.is_empty());
    }

    #[test]
    fn hosts_by_pattern() {
        let f = read(r"/^ads(\d{0,1})?\.[a-z]{3,7}$/,plain.test##^script");
        assert_eq!(f.for_host("ads1.test", "ads1.test").len(), 1);
        assert_eq!(f.for_host("plain.test", "plain.test").len(), 1);
        assert!(f.for_host("bads1.test", "bads1.test").is_empty());
        assert!(read("/(/##^script\n").for_host("(", "").is_empty(), "one that can't be read");
    }

    #[test]
    fn left_out_what_needs_the_whole_page_or_is_about_headers() {
        let f = read("a.test##^html:not(:has(video)) > head > script\na.test##^responseheader(location)\na.test##^script:not([src]):min-text-length(5000)\n");
        assert_eq!(f.for_host("a.test", "a.test"), ["script:not([src]):min-text-length(5000)"]);
    }
}
