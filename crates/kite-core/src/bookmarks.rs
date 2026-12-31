//! Bookmarks, stored in Falkon's `bookmarks.json` format so existing Falkon
//! bookmark files can be imported verbatim.
//!
//! Every node gets a runtime-only numeric id so QML and the WebExtension
//! `bookmarks` API can address it.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Folder,
    Url,
    Separator,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Node {
    #[serde(skip)]
    pub id: u64,
    #[serde(rename = "type")]
    pub kind: Kind,
    #[serde(default)]
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub url: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub keyword: String,
    #[serde(default)]
    pub description: String,
    #[serde(default, skip_serializing_if = "crate::util::is_zero")]
    pub visit_count: i64,
    #[serde(default, rename = "dateAdded", skip_serializing_if = "crate::util::is_zero")]
    pub date_added: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expanded: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expanded_sidebar: Option<bool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<Node>,
}

impl Node {
    pub fn folder(name: &str) -> Self {
        Node {
            id: 0,
            kind: Kind::Folder,
            name: name.into(),
            url: String::new(),
            keyword: String::new(),
            description: String::new(),
            visit_count: 0,
            date_added: crate::util::now_ms(),
            expanded: Some(true),
            expanded_sidebar: Some(true),
            children: vec![],
        }
    }
    pub fn url(name: &str, url: &str) -> Self {
        Node { kind: Kind::Url, url: url.into(), expanded: None, expanded_sidebar: None, ..Self::folder(name) }
    }
    pub fn separator() -> Self {
        Node { kind: Kind::Separator, expanded: None, expanded_sidebar: None, ..Self::folder("") }
    }
}

/// Root folder keys, in the order Falkon displays them.
pub const ROOTS: [(&str, &str); 3] = [("bookmark_bar", "Bookmarks Toolbar"), ("bookmark_menu", "Bookmarks Menu"), ("other", "Unsorted Bookmarks")];

pub struct Bookmarks {
    path: PathBuf,
    /// Synthetic root whose children are the three Falkon roots.
    pub root: Node,
    next_id: u64,
}

/// The three top folders of a file in Falkon's format, and how many entries in it had to
/// be left out (of a kind Kite doesn't know, or with something else where a text belongs).
/// An error if it isn't such a file.
pub fn parse(data: &[u8]) -> anyhow::Result<(Vec<Node>, usize)> {
    fn node(mut v: Value, left_out: &mut usize) -> Option<Node> {
        let children = v.as_object_mut().and_then(|o| o.remove("children"));
        let Ok(mut n) = serde_json::from_value::<Node>(v) else {
            *left_out += 1;
            return None;
        };
        n.children = nodes(children, left_out);
        Some(n)
    }
    fn nodes(children: Option<Value>, left_out: &mut usize) -> Vec<Node> {
        match children {
            Some(Value::Array(all)) => all.into_iter().filter_map(|c| node(c, left_out)).collect(),
            _ => vec![],
        }
    }
    let mut file: Value = serde_json::from_slice(data)?;
    let Some(roots) = file.get_mut("roots").and_then(Value::as_object_mut) else { anyhow::bail!("It holds no bookmarks in Falkon's format.") };
    let mut left_out = 0;
    let tops = ROOTS.iter().map(|(key, title)| {
        let children = roots.get_mut(*key).and_then(|r| r.as_object_mut()?.remove("children"));
        let top = roots.remove(*key).and_then(|r| serde_json::from_value::<Node>(r).ok()).unwrap_or_else(|| Node::folder(title));
        Node { name: (*title).into(), kind: Kind::Folder, children: nodes(children, &mut left_out), ..top }
    });
    Ok((tops.collect(), left_out))
}

impl Bookmarks {
    /// The profile's bookmarks. A file that can't be read, or not all of it, is kept
    /// beside the new one (`util::set_aside`).
    pub fn load(path: PathBuf) -> Self {
        let (mut roots, lost) = match std::fs::read(&path) {
            Ok(data) => match parse(&data) {
                Ok((roots, 0)) => (roots, false),
                Ok((roots, left_out)) => (roots, crate::util::set_aside(&path, &format!("{left_out} of its entries are no bookmarks"))),
                Err(e) => {
                    crate::util::set_aside(&path, &e.to_string());
                    (vec![], false)
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (vec![], false),
            Err(e) => {
                crate::util::set_aside(&path, &e.to_string());
                (vec![], false)
            }
        };
        if roots.is_empty() {
            roots = ROOTS.iter().map(|(_, title)| Node::folder(title)).collect();
            roots[1].children = vec![
                Node::url("KDE Community", "https://kde.org/"),
                Node::url("KDE Apps", "https://apps.kde.org/"),
                Node::url("Firefox Add-ons", "https://addons.mozilla.org/firefox/"),
            ];
        }
        let mut root = Node::folder("root");
        root.children = roots;
        let mut b = Bookmarks { path, root, next_id: 1 };
        b.assign_ids();
        if lost {
            let _ = b.save();
        }
        b
    }

    fn assign_ids(&mut self) {
        fn walk(n: &mut Node, next: &mut u64) {
            n.id = *next;
            *next += 1;
            for c in &mut n.children {
                walk(c, next);
            }
        }
        let mut next = 0;
        walk(&mut self.root, &mut next);
        self.next_id = next;
    }

    pub fn save(&self) -> anyhow::Result<()> {
        let mut roots = serde_json::Map::new();
        for (i, (key, _)) in ROOTS.iter().enumerate() {
            let mut v = serde_json::to_value(&self.root.children[i])?;
            // Falkon always writes "children" for folders, even when empty.
            v["children"] = serde_json::to_value(&self.root.children[i].children)?;
            roots.insert((*key).into(), v);
        }
        let doc = json!({ "version": 1, "roots": roots });
        crate::util::write_atomic(&self.path, serde_json::to_string_pretty(&doc)?.as_bytes())?;
        Ok(())
    }

    pub fn toolbar_id(&self) -> u64 {
        self.root.children[0].id
    }
    pub fn menu_id(&self) -> u64 {
        self.root.children[1].id
    }
    pub fn unsorted_id(&self) -> u64 {
        self.root.children[2].id
    }

    pub fn find(&self, id: u64) -> Option<&Node> {
        fn f(n: &Node, id: u64) -> Option<&Node> {
            if n.id == id {
                return Some(n);
            }
            n.children.iter().find_map(|c| f(c, id))
        }
        f(&self.root, id)
    }

    fn find_mut(&mut self, id: u64) -> Option<&mut Node> {
        fn f(n: &mut Node, id: u64) -> Option<&mut Node> {
            if n.id == id {
                return Some(n);
            }
            n.children.iter_mut().find_map(|c| f(c, id))
        }
        f(&mut self.root, id)
    }

    /// (parent id, index) of a node.
    pub fn parent_of(&self, id: u64) -> Option<(u64, usize)> {
        fn f(n: &Node, id: u64) -> Option<(u64, usize)> {
            for (i, c) in n.children.iter().enumerate() {
                if c.id == id {
                    return Some((n.id, i));
                }
                if let Some(r) = f(c, id) {
                    return Some(r);
                }
            }
            None
        }
        f(&self.root, id)
    }

    /// A folder that can take bookmarks: not the one the three top folders are in, as
    /// only those are saved.
    fn folder_mut(&mut self, id: u64) -> anyhow::Result<&mut Node> {
        let top = self.root.id;
        self.find_mut(id).filter(|n| n.kind == Kind::Folder && id != top).ok_or_else(|| anyhow::anyhow!("no such folder"))
    }

    fn is_top_folder(&self, id: u64) -> bool {
        id == self.root.id || self.root.children.iter().any(|r| r.id == id)
    }

    pub fn insert(&mut self, parent: u64, index: Option<usize>, mut node: Node) -> anyhow::Result<u64> {
        fn renumber(n: &mut Node, next: &mut u64) {
            n.id = *next;
            *next += 1;
            for c in &mut n.children {
                renumber(c, next);
            }
        }
        let mut next = self.next_id;
        renumber(&mut node, &mut next);
        self.next_id = next;
        let id = node.id;
        let p = self.folder_mut(parent)?;
        let idx = index.unwrap_or(p.children.len()).min(p.children.len());
        p.children.insert(idx, node);
        self.save()?;
        Ok(id)
    }

    pub fn remove(&mut self, id: u64) -> anyhow::Result<Node> {
        if self.is_top_folder(id) {
            anyhow::bail!("cannot remove a root folder");
        }
        let (parent, idx) = self.parent_of(id).ok_or_else(|| anyhow::anyhow!("no such bookmark"))?;
        let n = self.find_mut(parent).unwrap().children.remove(idx);
        self.save()?;
        Ok(n)
    }

    pub fn update(&mut self, id: u64, name: Option<&str>, url: Option<&str>, keyword: Option<&str>, description: Option<&str>) -> anyhow::Result<()> {
        let n = self.find_mut(id).ok_or_else(|| anyhow::anyhow!("no such bookmark"))?;
        if let Some(v) = name {
            n.name = v.into();
        }
        if let Some(v) = url {
            n.url = v.into();
        }
        if let Some(v) = keyword {
            n.keyword = v.into();
        }
        if let Some(v) = description {
            n.description = v.into();
        }
        self.save()
    }

    pub fn move_to(&mut self, id: u64, parent: u64, index: Option<usize>) -> anyhow::Result<()> {
        if self.is_top_folder(id) {
            anyhow::bail!("cannot move a root folder");
        }
        // (Before anything is taken out: what has nowhere to go must stay where it is.)
        self.folder_mut(parent)?;
        // refuse moving a folder into itself
        if let Some(n) = self.find(id) {
            if self.subtree_contains(n, parent) {
                anyhow::bail!("cannot move a folder into itself");
            }
        }
        let (old_parent, old_idx) = self.parent_of(id).ok_or_else(|| anyhow::anyhow!("no such bookmark"))?;
        let node = self.find_mut(old_parent).unwrap().children.remove(old_idx);
        let p = self.folder_mut(parent)?;
        let mut idx = index.unwrap_or(p.children.len());
        if old_parent == parent && old_idx < idx {
            idx -= 1;
        }
        let idx = idx.min(p.children.len());
        p.children.insert(idx, node);
        self.save()
    }

    fn subtree_contains(&self, n: &Node, id: u64) -> bool {
        n.id == id || n.children.iter().any(|c| self.subtree_contains(c, id))
    }

    pub fn search(&self, text: &str) -> Vec<&Node> {
        let needle = text.to_lowercase();
        let mut out = vec![];
        fn walk<'a>(n: &'a Node, needle: &str, out: &mut Vec<&'a Node>) {
            if n.kind == Kind::Url && (n.name.to_lowercase().contains(needle) || n.url.to_lowercase().contains(needle) || n.keyword.to_lowercase() == needle) {
                out.push(n);
            }
            for c in &n.children {
                walk(c, needle, out);
            }
        }
        walk(&self.root, &needle, &mut out);
        out
    }

    pub fn find_by_url(&self, url: &str) -> Vec<&Node> {
        let mut out = vec![];
        fn walk<'a>(n: &'a Node, url: &str, out: &mut Vec<&'a Node>) {
            if n.kind == Kind::Url && n.url == url {
                out.push(n);
            }
            for c in &n.children {
                walk(c, url, out);
            }
        }
        walk(&self.root, url, &mut out);
        out
    }

    pub fn find_by_keyword(&self, kw: &str) -> Option<&Node> {
        fn walk<'a>(n: &'a Node, kw: &str) -> Option<&'a Node> {
            if n.kind == Kind::Url && !n.keyword.is_empty() && n.keyword == kw {
                return Some(n);
            }
            n.children.iter().find_map(|c| walk(c, kw))
        }
        walk(&self.root, kw)
    }

    /// JSON for QML / the WebExtension API (`bookmarks.BookmarkTreeNode`-like).
    pub fn to_json(&self, n: &Node, parent: Option<u64>, index: usize, recursive: bool) -> Value {
        let mut v = json!({
            "id": n.id.to_string(),
            "title": n.name,
            "type": match n.kind { Kind::Folder => "folder", Kind::Url => "bookmark", Kind::Separator => "separator" },
            "index": index,
            "dateAdded": n.date_added,
        });
        if let Some(p) = parent {
            v["parentId"] = p.to_string().into();
        }
        if n.kind == Kind::Url {
            v["url"] = n.url.clone().into();
            v["keyword"] = n.keyword.clone().into();
            v["description"] = n.description.clone().into();
        }
        if n.kind == Kind::Folder {
            v["children"] = if recursive {
                Value::Array(n.children.iter().enumerate().map(|(i, c)| self.to_json(c, Some(n.id), i, true)).collect())
            } else {
                Value::Array(vec![])
            };
        }
        v
    }

    pub fn node_json(&self, id: u64, recursive: bool) -> Option<Value> {
        let n = self.find(id)?;
        let (parent, index) = self.parent_of(id).map(|(p, i)| (Some(p), i)).unwrap_or((None, 0));
        Some(self.to_json(n, parent, index, recursive))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn falkon_roundtrip_and_ops() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("bookmarks.json");
        std::fs::write(&p, r#"{"roots":{"bookmark_bar":{"children":[{"type":"url","name":"KDE","url":"https://kde.org/","keyword":"kde","description":"","visit_count":3}],"type":"folder","name":"x","expanded":true},"bookmark_menu":{"children":[],"type":"folder"},"other":{"children":[],"type":"folder"}},"version":1}"#).unwrap();
        let mut b = Bookmarks::load(p.clone());
        let tb = b.toolbar_id();
        assert_eq!(b.find(tb).unwrap().children[0].url, "https://kde.org/");
        assert_eq!(b.find_by_keyword("kde").unwrap().name, "KDE");
        let f = b.insert(tb, None, Node::folder("Dev")).unwrap();
        let rust = b.insert(f, None, Node::url("Rust", "https://rust-lang.org/")).unwrap();
        assert!(b.move_to(f, f, None).is_err());
        b.move_to(rust, b.unsorted_id(), Some(0)).unwrap();
        assert_eq!(b.parent_of(rust).unwrap().0, b.unsorted_id());
        assert!(b.remove(tb).is_err());
        b.remove(f).unwrap();
        let b2 = Bookmarks::load(p);
        assert_eq!(b2.search("rust").len(), 1);
        assert_eq!(b2.find(b2.toolbar_id()).unwrap().children.len(), 1);
    }

    #[test]
    fn nothing_is_moved_where_it_would_be_lost() {
        let dir = tempfile::tempdir().unwrap();
        let mut b = Bookmarks::load(dir.path().join("bookmarks.json"));
        let (bar, menu) = (b.toolbar_id(), b.menu_id());
        let page = b.insert(bar, None, Node::url("a", "https://a.example/")).unwrap();
        let other = b.insert(bar, None, Node::url("b", "https://b.example/")).unwrap();
        // A folder that isn't there, one that is none, and the one around the top folders.
        for to in [999, other, b.root.id] {
            assert!(b.move_to(page, to, None).is_err());
            assert_eq!(b.parent_of(page), Some((bar, 0)));
            assert!(b.insert(to, None, Node::folder("x")).is_err());
        }
        for top in [bar, menu, b.unsorted_id(), b.root.id] {
            assert!(b.move_to(top, menu, None).is_err());
        }
        assert_eq!(b.root.children.len(), 3);
        b.save().unwrap();
    }

    #[test]
    fn a_bookmark_that_cant_be_read_costs_itself_only() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bookmarks.json");
        let text = r#"{"roots":{"bookmark_menu":{"type":"folder","children":[
            {"type":"url","name":"A","url":"https://a.example/"},{"type":"smart","name":"new kind"},
            {"type":"folder","name":"F","children":[{"type":"url","name":7},{"type":"url","name":"B","url":"https://b.example/"}]}]}}}"#;
        std::fs::write(&path, text).unwrap();
        for _ in 0..2 {
            let b = Bookmarks::load(path.clone());
            assert_eq!(b.search("example").iter().map(|n| n.name.as_str()).collect::<Vec<_>>(), ["A", "B"]);
        }
        // The file as it was is beside it, once.
        assert_eq!(std::fs::read_to_string(dir.path().join("bookmarks.json.damaged")).unwrap(), text);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
        // Another program's file isn't one of Kite's own with the links a new profile gets.
        assert!(parse(br#"{"name": "something else"}"#).is_err());
        assert!(parse(b"").is_err());
    }
}
