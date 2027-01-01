//! Shared browser data, used by both the GUI layer and the WebExtension
//! runtime (history, bookmarks, downloads, sessions, cookies mirror).

use crate::bookmarks::Bookmarks;
use crate::downloads::Downloads;
use crate::session::SessionStore;
use crate::settings::Settings;
use crate::Profile;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex, MutexGuard};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Cookie {
    pub name: String,
    pub value: String,
    pub domain: String,
    pub path: String,
    pub secure: bool,
    pub http_only: bool,
    pub session: bool,
    /// Seconds since epoch, 0 for session cookies.
    pub expiration_date: f64,
    #[serde(default)]
    pub same_site: String,
    /// Of a `Partitioned` cookie (kweb's only; QtWebEngine doesn't say): the site of the page at
    /// the top it is for, with "^" where that is its own site with another's between them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub partition: Option<String>,
}

/// Cookies by site, for showing: `site_of` says which site a domain belongs to.
/// Sites in order, and in each the cookies by domain, path and name.
pub fn cookies_by_site(cookies: &[Cookie], site_of: &dyn Fn(&str) -> String) -> Vec<(String, Vec<Cookie>)> {
    let mut sites: std::collections::BTreeMap<String, Vec<Cookie>> = Default::default();
    for c in cookies {
        let domain = c.domain.trim_start_matches('.');
        let site = site_of(domain);
        sites.entry(if site.is_empty() { domain.to_owned() } else { site }).or_default().push(c.clone());
    }
    let mut out: Vec<_> = sites.into_iter().collect();
    for (_, list) in &mut out {
        list.sort_by(|a, b| (&a.domain, &a.path, &a.name).cmp(&(&b.domain, &b.path, &b.name)));
    }
    out
}

/// Whether this host is that site, or a name under it.
fn under(host: &str, site: &str) -> bool {
    host.strip_suffix(site).is_some_and(|sub| sub.is_empty() || sub.ends_with('.'))
}

impl Cookie {
    pub fn host_only(&self) -> bool {
        !self.domain.starts_with('.')
    }
    pub fn matches_url(&self, url: &str) -> bool {
        let Ok(u) = url::Url::parse(url) else { return false };
        let host = u.host_str().unwrap_or("");
        let d = self.domain.trim_start_matches('.');
        let domain_ok = if self.host_only() { host == d } else { host == d || host.ends_with(&format!(".{d}")) };
        // ("/a" is for "/a" and "/a/b", not for "/ab".)
        let path_ok = u.path().strip_prefix(self.path.as_str()).is_some_and(|rest| rest.is_empty() || self.path.ends_with('/') || rest.starts_with('/'));
        domain_ok && path_ok && (!self.secure || u.scheme() == "https")
    }
    /// As the WebExtension API has it: null for one that isn't partitioned.
    pub fn partition_key(&self) -> serde_json::Value {
        let Some(partition) = &self.partition else { return serde_json::Value::Null };
        let site = partition.trim_end_matches('^');
        let own = under(self.domain.trim_start_matches('.'), site);
        serde_json::json!({"topLevelSite": format!("https://{site}"), "hasCrossSiteAncestor": !own || site != partition})
    }
    /// Whether an extension that gives this `partitionKey` means it: with none, those that aren't
    /// partitioned; with an empty one, all; else those of that site. (As Firefox; but kweb doesn't
    /// tell a site's http pages from its https ones.)
    pub fn is_of_partition(&self, asked: &serde_json::Value) -> bool {
        if !asked.is_object() {
            return self.partition.is_none();
        }
        match (asked["topLevelSite"].as_str(), &self.partition) {
            (None, _) => true,
            (Some(""), partition) => partition.is_none(),
            (Some(_), None) => false,
            (Some(page), Some(partition)) => {
                let site = partition.trim_end_matches('^');
                let of_ancestor = match asked["hasCrossSiteAncestor"].as_bool() {
                    None => !partition.ends_with('^'),
                    Some(asked) => self.partition_key()["hasCrossSiteAncestor"] == asked,
                };
                under(&crate::util::host_of(page), site) && of_ancestor
            }
        }
    }
    pub fn to_api(&self) -> serde_json::Value {
        let mut v = serde_json::json!({
            "name": self.name, "value": self.value, "domain": self.domain, "path": self.path,
            "secure": self.secure, "httpOnly": self.http_only, "session": self.session,
            "hostOnly": self.host_only(), "storeId": "firefox-default",
            "sameSite": if self.same_site.is_empty() { "no_restriction" } else { &self.same_site },
            "firstPartyDomain": "", "partitionKey": self.partition_key(),
        });
        if !self.session {
            v["expirationDate"] = self.expiration_date.into();
        }
        v
    }
}

#[derive(Clone)]
pub struct Shared {
    pub profile: Profile,
    pub db: Arc<Mutex<Connection>>,
    pub bookmarks: Arc<Mutex<Bookmarks>>,
    pub downloads: Arc<Mutex<Downloads>>,
    pub session: Arc<Mutex<SessionStore>>,
    pub settings: Arc<Mutex<Settings>>,
    pub cookies: Arc<Mutex<Vec<Cookie>>>,
}

impl Shared {
    pub fn open(profile: Profile) -> anyhow::Result<Self> {
        Ok(Shared {
            db: Arc::new(Mutex::new(crate::db::open(&profile.path("browsedata.db"))?)),
            bookmarks: Arc::new(Mutex::new(Bookmarks::load(profile.path("bookmarks.json")))),
            downloads: Arc::new(Mutex::new(Downloads::load(profile.path("downloads.json")))),
            session: Arc::new(Mutex::new(SessionStore::load(profile.path("session.json")))),
            settings: Arc::new(Mutex::new(Settings::load(profile.path("settings.json")))),
            cookies: Arc::new(Mutex::new(vec![])),
            profile,
        })
    }

    pub fn db(&self) -> MutexGuard<'_, Connection> {
        self.db.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn bookmarks(&self) -> MutexGuard<'_, Bookmarks> {
        self.bookmarks.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn downloads(&self) -> MutexGuard<'_, Downloads> {
        self.downloads.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn session(&self) -> MutexGuard<'_, SessionStore> {
        self.session.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn settings(&self) -> MutexGuard<'_, Settings> {
        self.settings.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn cookies(&self) -> MutexGuard<'_, Vec<Cookie>> {
        self.cookies.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Forgets a part of the history, and with it the icons of sites that aren't anywhere
    /// else (a bookmark, a tile of the start page): those are kept by site, so a list of
    /// them is one of where someone has been. The addresses that went.
    pub fn forget_history(&self, what: &crate::history::Forget) -> anyhow::Result<Vec<String>> {
        let kept = self.sites_with_icons();
        let db = self.db();
        let gone = crate::history::delete(&db, what)?;
        crate::favicons::forget_unused(&db, &kept)?;
        Ok(gone)
    }

    /// The sites (as `favicons::key`) whose icons stay without any history.
    fn sites_with_icons(&self) -> std::collections::HashSet<String> {
        fn walk(n: &crate::bookmarks::Node, out: &mut std::collections::HashSet<String>) {
            out.extend(crate::favicons::key(&n.url));
            n.children.iter().for_each(|c| walk(c, out));
        }
        let mut sites = std::collections::HashSet::new();
        walk(&self.bookmarks().root, &mut sites);
        let tiles = self.settings().get("speeddial.pinned");
        sites.extend(tiles.as_array().into_iter().flatten().filter_map(|t| crate::favicons::key(t["url"].as_str()?)));
        sites
    }

    /// Keeps a site's icon (PNG) for the start page; with "Remember browsing history" off,
    /// only that of a site that is there anyway.
    pub fn save_icon(&self, page_url: &str, png: &[u8]) -> anyhow::Result<()> {
        let remembers = self.settings().get_bool("privacy.saveHistory");
        if !remembers && !crate::favicons::key(page_url).is_some_and(|site| self.sites_with_icons().contains(&site)) {
            return Ok(());
        }
        crate::favicons::save(&self.db(), page_url, png)
    }

    /// Everything in a temp dir.
    #[cfg(test)]
    pub fn temporary(dir: &std::path::Path) -> anyhow::Result<Self> {
        Self::open(Profile::open_at(dir.to_path_buf(), "test")?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cookie(name: &str, domain: &str) -> Cookie {
        Cookie {
            name: name.into(),
            value: String::new(),
            domain: domain.into(),
            path: "/".into(),
            secure: false,
            http_only: false,
            session: true,
            expiration_date: 0.0,
            same_site: String::new(),
            partition: None,
        }
    }

    #[test]
    fn the_icons_of_forgotten_sites_go_too() {
        use crate::history::{add_visit, Forget};
        use serde_json::json;
        let dir = tempfile::tempdir().unwrap();
        let s = Shared::temporary(dir.path()).unwrap();
        let sites = ["https://seen.example/", "https://marked.example/", "https://tile.example/", "https://stays.example/"];
        for site in sites {
            s.save_icon(site, b"png").unwrap();
            add_visit(&s.db(), site, "").unwrap();
        }
        add_visit(&s.db(), "https://stays.example/other", "").unwrap();
        let unsorted = s.bookmarks().unsorted_id();
        s.bookmarks().insert(unsorted, None, crate::bookmarks::Node::url("m", "https://marked.example/page")).unwrap();
        s.settings().set("speeddial.pinned", json!([{"url": "https://tile.example/", "title": "t"}])).unwrap();
        let icons = || sites.map(|site| crate::favicons::for_url(&s.db(), site).unwrap().is_some());

        s.forget_history(&Forget::Address("https://stays.example/".into())).unwrap();
        assert_eq!(icons(), [true; 4], "another page of that site is still there");
        s.forget_history(&Forget::All).unwrap();
        assert_eq!(icons(), [false, true, true, false]);
        // With the history off none is kept but theirs.
        s.settings().set("privacy.saveHistory", json!(false)).unwrap();
        for site in sites {
            s.save_icon(site, b"new").unwrap();
        }
        assert_eq!(icons(), [false, true, true, false]);
        assert_eq!(crate::favicons::for_url(&s.db(), sites[2]).unwrap().unwrap(), b"new");
    }

    #[test]
    fn cookies_go_with_their_site() {
        let site = |d: &str| d.rsplit('.').take(2).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join(".");
        let all = [cookie("b", ".kde.org"), cookie("a", "www.kde.org"), cookie("z", ".bbc.com"), cookie("c", "kde.org")];
        let sites = cookies_by_site(&all, &site);
        assert_eq!(sites.iter().map(|(s, _)| s.as_str()).collect::<Vec<_>>(), ["bbc.com", "kde.org"]);
        assert_eq!(sites[1].1.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["b", "c", "a"]);
    }

    #[test]
    fn a_domain_without_a_site_stands_for_itself() {
        let sites = cookies_by_site(&[cookie("a", "127.0.0.1"), cookie("b", ".localhost")], &|_| String::new());
        assert_eq!(sites.iter().map(|(s, _)| s.as_str()).collect::<Vec<_>>(), ["127.0.0.1", "localhost"]);
    }
}
