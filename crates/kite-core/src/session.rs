//! Session store: open windows/tabs, plus recently closed tabs and windows
//! (Falkon's ClosedTabsManager / ClosedWindowsManager / RestoreManager).

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SavedTab {
    pub url: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub zoom: f64,
    /// "Mute Tab".
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub muted: bool,
    /// The engine chosen for it by hand ("kweb", "qtwebengine"; "" = as set).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub engine: String,
    /// Container tab id ("" = none).
    #[serde(default)]
    pub container: String,
    /// Split view: 0 = left, 1 = right.
    #[serde(default)]
    pub pane: i64,
    /// Tab group id ("" = none); see `SavedWindow::groups`.
    #[serde(default)]
    pub group: String,
    /// Tree-style tabs: the index of the parent tab in the window (-1 = none).
    #[serde(default = "no_parent", rename = "treeParent")]
    pub tree_parent: i64,
    #[serde(default, rename = "treeCollapsed")]
    pub tree_collapsed: bool,
    /// When it was closed (milliseconds since the epoch; 0: open, or closed by a Kite
    /// that didn't write it down).
    #[serde(default, rename = "closedAt", skip_serializing_if = "crate::util::is_zero")]
    pub closed_at: i64,
}

fn no_parent() -> i64 {
    -1
}

impl Default for SavedTab {
    fn default() -> Self {
        Self {
            url: String::new(),
            title: String::new(),
            pinned: false,
            zoom: 0.0,
            muted: false,
            engine: String::new(),
            container: String::new(),
            pane: 0,
            group: String::new(),
            tree_parent: no_parent(),
            tree_collapsed: false,
            closed_at: 0,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct SavedWindow {
    pub tabs: Vec<SavedTab>,
    #[serde(default)]
    pub current: usize,
    #[serde(default)]
    pub geometry: Option<[i32; 4]>,
    #[serde(default)]
    pub maximized: bool,
    /// Split view: each pane's current tab (index, -1 = none).
    #[serde(default, rename = "paneCurrent")]
    pub pane_current: Vec<i64>,
    /// Split view: the right pane's width as dragged (0 = half).
    #[serde(default, rename = "splitWidth")]
    pub split_width: f64,
    /// Tab groups: id → {name, color, collapsed}.
    #[serde(default)]
    pub groups: serde_json::Map<String, serde_json::Value>,
    /// As a tab's `closed_at`.
    #[serde(default, rename = "closedAt", skip_serializing_if = "crate::util::is_zero")]
    pub closed_at: i64,
}

impl SavedWindow {
    /// Tabs sent here from an open window: after the tabs it has, the pinned ones
    /// after its pinned ones. A tab's `tree_parent` counts among the tabs sent
    /// (-1: none of them). `groups` are the groups that come with them, by the ids
    /// the tabs name: one whose id is in use here gets another, and a tab naming
    /// a group that didn't come is in none.
    pub fn take_tabs(&mut self, tabs: Vec<SavedTab>, groups: &serde_json::Map<String, serde_json::Value>) {
        let mut group_ids = std::collections::HashMap::new();
        for t in tabs.iter().filter(|t| !t.pinned && !t.group.is_empty()) {
            let Some(group) = groups.get(&t.group) else { continue };
            if group_ids.contains_key(&t.group) {
                continue;
            }
            let mut id = t.group.clone();
            let mut n = 2;
            while self.groups.contains_key(&id) {
                id = format!("{}-{n}", t.group);
                n += 1;
            }
            self.groups.insert(id.clone(), group.clone());
            group_ids.insert(t.group.clone(), id);
        }

        // The tabs here make room for the pinned ones, and what counts them follows.
        let pinned_here = self.tabs.iter().take_while(|t| t.pinned).count();
        let pinned_sent = tabs.iter().filter(|t| t.pinned).count();
        let moved = |i: i64| if i >= pinned_here as i64 { i + pinned_sent as i64 } else { i };
        for t in &mut self.tabs {
            t.tree_parent = moved(t.tree_parent);
        }
        self.current = moved(self.current as i64) as usize;
        for c in &mut self.pane_current {
            *c = moved(*c);
        }

        // Where each tab sent ends up.
        let (mut next_pinned, mut next) = (pinned_here, self.tabs.len() + pinned_sent);
        let place: Vec<usize> = tabs
            .iter()
            .map(|t| {
                let at = if t.pinned { &mut next_pinned } else { &mut next };
                *at += 1;
                *at - 1
            })
            .collect();
        let is_pinned: Vec<bool> = tabs.iter().map(|t| t.pinned).collect();
        let parents: Vec<i64> = tabs.iter().map(|t| t.tree_parent).collect();
        let (mut pinned, mut rest) = (Vec::new(), Vec::new());
        for (i, mut t) in tabs.into_iter().enumerate() {
            // (A parent is a tab above its child, and pinned tabs are in no tree or group.)
            let parent = usize::try_from(t.tree_parent).ok().filter(|p| *p < i && !is_pinned[*p] && !t.pinned);
            t.tree_parent = parent.map_or(-1, |p| place[p] as i64);
            t.tree_collapsed = t.tree_collapsed && !t.pinned && parents.iter().enumerate().any(|(j, p)| *p == i as i64 && j > i && !is_pinned[j]);
            t.group = if t.pinned { String::new() } else { group_ids.get(&t.group).cloned().unwrap_or_default() };
            // (Split view is the window's it was in.)
            t.pane = 0;
            if t.pinned {
                pinned.push(t)
            } else {
                rest.push(t)
            }
        }
        self.tabs.splice(pinned_here..pinned_here, pinned);
        self.tabs.extend(rest);
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SessionFile {
    #[serde(default)]
    pub windows: Vec<SavedWindow>,
    #[serde(default)]
    pub closed_tabs: Vec<SavedTab>,
    #[serde(default)]
    pub closed_windows: Vec<SavedWindow>,
    /// Set while running; if still set at startup the previous run crashed.
    #[serde(default)]
    pub running: bool,
}

pub const MAX_CLOSED: usize = 25;

pub struct SessionStore {
    path: PathBuf,
    pub data: SessionFile,
}

impl SessionStore {
    pub fn load(path: PathBuf) -> Self {
        let data = crate::util::load_json(&path).unwrap_or_default();
        Self { path, data }
    }

    pub fn save(&self) -> anyhow::Result<()> {
        crate::util::write_atomic(&self.path, serde_json::to_string(&self.data)?.as_bytes())?;
        Ok(())
    }

    pub fn crashed_last_time(&self) -> bool {
        self.data.running
    }

    /// (Told every few seconds: written down only if something is new.)
    pub fn set_windows(&mut self, windows: Vec<SavedWindow>) -> anyhow::Result<()> {
        if self.data.windows == windows && self.path.exists() {
            return Ok(());
        }
        self.data.windows = windows;
        self.save()
    }

    pub fn push_closed_tab(&mut self, tab: SavedTab) {
        if !crate::history::is_recordable(&tab.url) {
            return;
        }
        self.data.closed_tabs.insert(0, SavedTab { closed_at: crate::util::now_ms(), ..tab });
        self.data.closed_tabs.truncate(MAX_CLOSED);
        let _ = self.save();
    }

    pub fn pop_closed_tab(&mut self, index: usize) -> Option<SavedTab> {
        if index < self.data.closed_tabs.len() {
            let t = self.data.closed_tabs.remove(index);
            let _ = self.save();
            Some(t)
        } else {
            None
        }
    }

    pub fn push_closed_window(&mut self, w: SavedWindow) {
        if w.tabs.is_empty() {
            return;
        }
        self.data.closed_windows.insert(0, SavedWindow { closed_at: crate::util::now_ms(), ..w });
        self.data.closed_windows.truncate(MAX_CLOSED);
        let _ = self.save();
    }

    pub fn pop_closed_window(&mut self, index: usize) -> Option<SavedWindow> {
        if index < self.data.closed_windows.len() {
            let w = self.data.closed_windows.remove(index);
            let _ = self.save();
            Some(w)
        } else {
            None
        }
    }

    /// Forgets the tabs and windows closed at `since` or later (0: all). One whose time
    /// isn't known goes too.
    pub fn clear_closed(&mut self, since: i64) {
        self.data.closed_tabs.retain(|t| t.closed_at != 0 && t.closed_at < since);
        self.data.closed_windows.retain(|w| w.closed_at != 0 && w.closed_at < since);
        let _ = self.save();
    }
}

/// A session kept under a name: a snapshot of windows, changed only on request.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct NamedSession {
    pub name: String,
    /// When it was saved (milliseconds since the epoch).
    pub saved: i64,
    pub windows: Vec<SavedWindow>,
}

/// What lists show of one.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct NamedSessionInfo {
    pub name: String,
    pub saved: i64,
    pub windows: usize,
    pub tabs: usize,
}

pub struct NamedSessions {
    path: PathBuf,
    items: Vec<NamedSession>,
}

fn same_name(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

impl NamedSessions {
    pub fn load(path: PathBuf) -> Self {
        let items = crate::util::load_json(&path).unwrap_or_default();
        Self { path, items }
    }

    fn store(&self) -> anyhow::Result<()> {
        crate::util::write_atomic(&self.path, serde_json::to_string(&self.items)?.as_bytes())?;
        Ok(())
    }

    fn clean_name(name: &str) -> anyhow::Result<String> {
        let name = name.trim();
        if name.is_empty() {
            anyhow::bail!("A session needs a name.");
        }
        if name.chars().count() > 80 {
            anyhow::bail!("That name is too long.");
        }
        Ok(name.to_owned())
    }

    /// Most recently saved first.
    pub fn list(&self) -> Vec<NamedSessionInfo> {
        let mut out: Vec<NamedSessionInfo> = self
            .items
            .iter()
            .map(|s| NamedSessionInfo { name: s.name.clone(), saved: s.saved, windows: s.windows.len(), tabs: s.windows.iter().map(|w| w.tabs.len()).sum() })
            .collect();
        out.sort_by(|a, b| b.saved.cmp(&a.saved).then_with(|| a.name.cmp(&b.name)));
        out
    }

    pub fn get(&self, name: &str) -> Option<&NamedSession> {
        self.items.iter().find(|s| same_name(&s.name, name))
    }

    /// Under a name in use, it replaces that session.
    pub fn save(&mut self, name: &str, windows: Vec<SavedWindow>, now: i64) -> anyhow::Result<()> {
        let name = Self::clean_name(name)?;
        if windows.iter().all(|w| w.tabs.is_empty()) {
            anyhow::bail!("There are no windows to save: private windows aren't kept.");
        }
        self.items.retain(|s| !same_name(&s.name, &name));
        self.items.push(NamedSession { name, saved: now, windows });
        self.store()
    }

    /// Tabs sent to a session from an open window (`SavedWindow::take_tabs`): its
    /// first window takes them. A session that isn't there is made of them.
    pub fn add_tabs(&mut self, name: &str, tabs: Vec<SavedTab>, groups: &serde_json::Map<String, serde_json::Value>, now: i64) -> anyhow::Result<()> {
        let name = Self::clean_name(name)?;
        if tabs.is_empty() {
            anyhow::bail!("There are no tabs to send.");
        }
        let at = match self.items.iter().position(|s| same_name(&s.name, &name)) {
            Some(at) => at,
            None => {
                self.items.push(NamedSession { name, saved: now, windows: Vec::new() });
                self.items.len() - 1
            }
        };
        let session = &mut self.items[at];
        session.saved = now;
        if session.windows.is_empty() {
            session.windows.push(SavedWindow::default());
        }
        session.windows[0].take_tabs(tabs, groups);
        self.store()
    }

    pub fn rename(&mut self, from: &str, to: &str) -> anyhow::Result<()> {
        let to = Self::clean_name(to)?;
        if !same_name(from, &to) && self.get(&to).is_some() {
            anyhow::bail!("There is already a session named “{to}”.");
        }
        let Some(s) = self.items.iter_mut().find(|s| same_name(&s.name, from)) else {
            anyhow::bail!("There is no session named “{from}”.");
        };
        s.name = to;
        self.store()
    }

    pub fn delete(&mut self, name: &str) -> anyhow::Result<()> {
        let before = self.items.len();
        self.items.retain(|s| !same_name(&s.name, name));
        if self.items.len() == before {
            anyhow::bail!("There is no session named “{name}”.");
        }
        self.store()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(urls: &[&str]) -> SavedWindow {
        SavedWindow { tabs: urls.iter().map(|u| SavedTab { url: (*u).into(), ..Default::default() }).collect(), ..Default::default() }
    }

    #[test]
    fn what_was_closed_is_forgotten_from_a_time_on() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = SessionStore::load(dir.path().join("session.json"));
        for url in ["https://a.example/", "https://b.example/", "https://c.example/"] {
            s.push_closed_tab(tab(url));
        }
        s.push_closed_window(window(&["https://d.example/"]));
        assert!(s.data.closed_tabs.iter().all(|t| t.closed_at > 0) && s.data.closed_windows[0].closed_at > 0);
        s.data.closed_tabs[0].closed_at = 900;
        s.data.closed_tabs[1].closed_at = 0;
        s.data.closed_tabs[2].closed_at = 100;
        s.data.closed_windows[0].closed_at = 100;
        s.clear_closed(500);
        // (One closed at a time nobody wrote down may be a recent one.)
        assert_eq!(s.data.closed_tabs.iter().map(|t| t.url.as_str()).collect::<Vec<_>>(), ["https://a.example/"]);
        assert_eq!(s.data.closed_windows.len(), 1);
        s.clear_closed(0);
        assert!(s.data.closed_tabs.is_empty() && s.data.closed_windows.is_empty());
    }

    #[test]
    fn a_session_that_cant_be_read_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.json");
        std::fs::write(&path, "{\"windows\": [").unwrap();
        let mut s = SessionStore::load(path.clone());
        assert!(s.data.windows.is_empty());
        s.set_windows(vec![window(&["https://a.example/"])]).unwrap();
        assert_eq!(std::fs::read_to_string(path.with_file_name("session.json.damaged")).unwrap(), "{\"windows\": [");
        // The same windows again: nothing to write.
        std::fs::write(&path, "x").unwrap();
        s.set_windows(vec![window(&["https://a.example/"])]).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "x");
    }

    #[test]
    fn named_sessions_are_kept_with_everything_in_them() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sessions.json");
        let mut all = NamedSessions::load(path.clone());
        let mut w = window(&["https://a.example/", "https://b.example/"]);
        w.tabs[1].tree_parent = 0;
        w.tabs[1].group = "g1".into();
        w.tabs[0].container = "c1".into();
        w.pane_current = vec![1, -1];
        w.groups.insert("g1".into(), serde_json::json!({"name": "Work", "color": "#3daee9", "collapsed": true}));
        all.save("Work", vec![w.clone(), window(&["https://c.example/"])], 100).unwrap();

        let again = NamedSessions::load(path);
        let s = again.get("work").expect("found whatever the case");
        assert_eq!(s.windows[0], w);
        assert_eq!(again.list(), [NamedSessionInfo { name: "Work".into(), saved: 100, windows: 2, tabs: 3 }]);
    }

    #[test]
    fn named_sessions_list_newest_first_and_replace_by_name() {
        let dir = tempfile::tempdir().unwrap();
        let mut all = NamedSessions::load(dir.path().join("s.json"));
        all.save("Old", vec![window(&["https://a.example/"])], 1).unwrap();
        all.save("New", vec![window(&["https://b.example/"])], 2).unwrap();
        assert_eq!(all.list().iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["New", "Old"]);
        // Updating it: the new contents, and first again.
        all.save("OLD", vec![window(&["https://c.example/", "https://d.example/"])], 3).unwrap();
        let list = all.list();
        assert_eq!((list.len(), list[0].name.as_str(), list[0].tabs), (2, "OLD", 2));
    }

    #[test]
    fn named_sessions_refuse_what_makes_no_sense() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.json");
        let mut all = NamedSessions::load(path.clone());
        let w = || vec![window(&["https://a.example/"])];
        assert!(all.save("   ", w(), 1).is_err());
        assert!(all.save(&"x".repeat(81), w(), 1).is_err());
        assert!(all.save("Nothing", vec![], 1).is_err());
        assert!(all.save("Empty", vec![window(&[])], 1).is_err());
        assert!(!path.exists(), "nothing written");
        all.save("One", w(), 1).unwrap();
        all.save("Two", w(), 2).unwrap();
        assert!(all.rename("One", "two").is_err());
        assert!(all.rename("Missing", "Three").is_err());
        assert!(all.delete("Missing").is_err());
        all.rename("One", "ONE").unwrap();
        all.rename("ONE", "  Three ").unwrap();
        assert!(all.get("Three").is_some() && all.get("One").is_none());
        all.delete("three").unwrap();
        assert_eq!(all.list().len(), 1);
        assert_eq!(NamedSessions::load(path).list().len(), 1);
    }

    fn tab(url: &str) -> SavedTab {
        SavedTab { url: url.into(), ..Default::default() }
    }

    #[test]
    fn tabs_sent_to_a_session_join_its_first_window() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.json");
        let mut all = NamedSessions::load(path.clone());
        all.save("Work", vec![window(&["https://a.example/", "https://b.example/"]), window(&["https://c.example/"])], 1).unwrap();
        all.save("Other", vec![window(&["https://o.example/"])], 2).unwrap();
        let none = serde_json::Map::new();
        all.add_tabs("work", vec![tab("https://d.example/"), tab("https://e.example/")], &none, 3).unwrap();

        let again = NamedSessions::load(path);
        let s = again.get("Work").unwrap();
        assert_eq!(
            s.windows[0].tabs.iter().map(|t| t.url.as_str()).collect::<Vec<_>>(),
            ["https://a.example/", "https://b.example/", "https://d.example/", "https://e.example/"]
        );
        assert_eq!(s.windows[1], window(&["https://c.example/"]));
        // It is the one changed last, and the other is as it was.
        assert_eq!(again.list().iter().map(|s| (s.name.as_str(), s.tabs)).collect::<Vec<_>>(), [("Work", 5), ("Other", 1)]);
    }

    #[test]
    fn tabs_sent_to_no_session_make_one() {
        let dir = tempfile::tempdir().unwrap();
        let mut all = NamedSessions::load(dir.path().join("s.json"));
        let none = serde_json::Map::new();
        assert!(all.add_tabs("  ", vec![tab("https://a.example/")], &none, 1).is_err());
        assert!(all.add_tabs("Later", vec![], &none, 1).is_err());
        assert!(all.list().is_empty());
        all.add_tabs(" Later ", vec![tab("https://a.example/")], &none, 1).unwrap();
        assert_eq!(all.list(), [NamedSessionInfo { name: "Later".into(), saved: 1, windows: 1, tabs: 1 }]);
    }

    #[test]
    fn tabs_sent_keep_their_tree_group_and_pin() {
        // Here: a pinned tab, a tab and its child (the current one), in a group "g1".
        let mut w = window(&["https://pin.example/", "https://a.example/", "https://b.example/"]);
        w.tabs[0].pinned = true;
        w.tabs[1].group = "g1".into();
        w.tabs[2].group = "g1".into();
        w.tabs[2].tree_parent = 1;
        w.current = 2;
        w.pane_current = vec![2, -1];
        w.groups.insert("g1".into(), serde_json::json!({"name": "Here"}));

        // Sent: a pinned tab, a collapsed parent with two children in a group that
        // is also called "g1", a tab of a group that didn't come, a tab from the
        // right pane with a collapsed mark and no children.
        let mut sent = vec![
            tab("https://p.example/"),
            tab("https://x.example/"),
            tab("https://y.example/"),
            tab("https://z.example/"),
            tab("https://q.example/"),
            tab("https://r.example/"),
        ];
        sent[0].pinned = true;
        sent[0].group = "g1".into();
        for tab in &mut sent[1..4] {
            tab.group = "g1".into();
        }
        sent[1].tree_collapsed = true;
        sent[2].tree_parent = 1;
        sent[3].tree_parent = 2;
        sent[4].group = "gone".into();
        sent[5].pane = 1;
        sent[5].tree_collapsed = true;
        let mut groups = serde_json::Map::new();
        groups.insert("g1".into(), serde_json::json!({"name": "Sent"}));
        w.take_tabs(sent, &groups);

        assert_eq!(
            w.tabs.iter().map(|t| t.url.as_str()).collect::<Vec<_>>(),
            [
                "https://pin.example/",
                "https://p.example/",
                "https://a.example/",
                "https://b.example/",
                "https://x.example/",
                "https://y.example/",
                "https://z.example/",
                "https://q.example/",
                "https://r.example/"
            ]
        );
        assert_eq!(w.tabs.iter().map(|t| t.pinned).collect::<Vec<_>>(), [true, true, false, false, false, false, false, false, false]);
        // What was here is as it was, one further along.
        assert_eq!((w.current, &w.pane_current, w.tabs[3].tree_parent), (3, &vec![3, -1], 2));
        assert_eq!(w.tabs.iter().map(|t| t.group.as_str()).collect::<Vec<_>>(), ["", "", "g1", "g1", "g1-2", "g1-2", "g1-2", "", ""]);
        assert_eq!((w.groups["g1"]["name"].as_str(), w.groups["g1-2"]["name"].as_str(), w.groups.len()), (Some("Here"), Some("Sent"), 2));
        assert_eq!(w.tabs.iter().map(|t| t.tree_parent).collect::<Vec<_>>(), [-1, -1, -1, 2, -1, 4, 5, -1, -1]);
        assert_eq!(w.tabs.iter().map(|t| t.tree_collapsed).collect::<Vec<_>>(), [false, false, false, false, true, false, false, false, false]);
        assert!(w.tabs.iter().all(|t| t.pane == 0));
    }

    // What BrowserWindow.saveState() sends: everything it holds has to come
    // back after a restart.
    #[test]
    fn window_state_survives_saving() {
        let json = r##"[{"tabs":[
            {"url":"https://a.example/","title":"A","pinned":false,"zoom":1.25,"history":[],"history_index":0,"container":"c1","pane":0,"group":"g1","treeParent":-1,"treeCollapsed":true},
            {"url":"https://b.example/","title":"B","pinned":false,"zoom":1,"history":[],"history_index":0,"container":"","pane":1,"group":"","treeParent":0,"treeCollapsed":false}],
            "current":1,"paneCurrent":[0,1],"splitWidth":640.5,"groups":{"g1":{"name":"Work","color":"#3daee9","collapsed":false}},
            "geometry":[1,2,3,4],"maximized":true}]"##;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.json");
        let mut store = SessionStore::load(path.clone());
        store.set_windows(serde_json::from_str(json).unwrap()).unwrap();

        let w = &SessionStore::load(path).data.windows[0];
        assert_eq!(w.pane_current, [0, 1]);
        assert_eq!(w.split_width, 640.5);
        assert_eq!(w.groups["g1"]["name"], "Work");
        assert_eq!((w.tabs[0].container.as_str(), w.tabs[0].group.as_str(), w.tabs[0].tree_collapsed), ("c1", "g1", true));
        assert_eq!((w.tabs[1].pane, w.tabs[1].tree_parent), (1, 0));
        // QML reads these names back.
        let out = serde_json::to_value(w).unwrap();
        assert_eq!(out["paneCurrent"], serde_json::json!([0, 1]));
        assert_eq!(out["tabs"][1]["treeParent"], 0);
    }

    #[test]
    fn older_session_files_still_load() {
        let w: SavedWindow = serde_json::from_str(r#"{"tabs":[{"url":"https://a.example/"}]}"#).unwrap();
        assert_eq!((w.tabs[0].tree_parent, w.tabs[0].pane), (-1, 0));
    }
}
