//! Installed extensions: on-disk layout, install/update/uninstall.
//!
//! ```text
//! extensions/
//!     registry.json            [{id, uuid, enabled, version, source, ...}]
//!     storage.db               browser.storage data (see storage.rs)
//!     <sanitized id>/          unpacked XPI
//! ```

use super::i18n::Messages;
use super::manifest::Manifest;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct InstallInfo {
    pub id: String,
    /// Host part of moz-extension:// URLs; random per install like Firefox.
    pub uuid: String,
    pub enabled: bool,
    pub version: String,
    /// "amo" | "file" | "temporary"
    pub source: String,
    #[serde(default)]
    pub amo_slug: String,
    #[serde(default)]
    pub installed_at: i64,
    #[serde(default)]
    pub updated_at: i64,
    /// Unpacked directory. For temporary add-ons this is the user's folder.
    pub path: PathBuf,
    /// Optional permissions the user granted at runtime.
    #[serde(default)]
    pub granted_optional: Vec<String>,
    #[serde(default)]
    pub allow_private: bool,
}

#[derive(Debug, Clone)]
pub struct Extension {
    pub info: InstallInfo,
    pub manifest: Manifest,
    pub messages: Messages,
}

impl Extension {
    pub fn load(info: InstallInfo) -> anyhow::Result<Self> {
        let text = std::fs::read_to_string(info.path.join("manifest.json"))?;
        let pre = Manifest::parse(&text, None)?;
        let messages = Messages::load(&info.path, pre.default_locale.as_deref());
        let manifest = Manifest::parse(&text, Some(&messages))?;
        Ok(Extension { info, manifest, messages })
    }
    pub fn id(&self) -> &str {
        &self.info.id
    }
    /// The manifest rules out private windows (`"incognito": "not_allowed"`).
    pub fn private_not_allowed(&self) -> bool {
        self.manifest.raw.get("incognito").and_then(|v| v.as_str()) == Some("not_allowed")
    }
    /// Whether it runs in private windows: only if the user allowed it.
    pub fn runs_in_private(&self) -> bool {
        self.info.allow_private && !self.private_not_allowed()
    }
    pub fn base_url(&self) -> String {
        format!("{}://{}/", super::SCHEME, self.info.uuid)
    }
    pub fn url(&self, path: &str) -> String {
        format!("{}{}", self.base_url(), super::manifest::norm_path(path))
    }
    /// Resolve a request path inside the extension, refusing traversal.
    pub fn resolve(&self, rel: &str) -> Option<PathBuf> {
        let rel = percent_encoding::percent_decode_str(rel.trim_start_matches('/')).decode_utf8().ok()?;
        let rel = rel.split(['?', '#']).next().unwrap_or("");
        self.file(rel)
    }
    /// The file at a path inside the extension that is already decoded, taken as it
    /// is: for a request, whose path is decoded once and then both checked against
    /// what other sites may load and looked up as that same text.
    pub fn file(&self, rel: &str) -> Option<PathBuf> {
        let mut p = self.info.path.clone();
        for comp in rel.split('/') {
            match comp {
                "" | "." => {}
                ".." => return None,
                c if c.contains(['\\', '\0']) => return None,
                c => p.push(c),
            }
        }
        Some(p)
    }
    pub fn icon_url(&self, size: u32) -> Option<String> {
        Manifest::icon_for(&self.manifest.icons, size).map(|p| self.url(&p))
    }
    /// Effective API permissions (manifest + granted optional ones).
    pub fn has_permission(&self, p: &str) -> bool {
        self.manifest.has_permission(p) || self.info.granted_optional.iter().any(|g| g == p)
    }
    pub fn host_patterns(&self) -> Vec<String> {
        let mut v = self.manifest.host_permissions.clone();
        v.extend(self.info.granted_optional.iter().filter(|p| super::matchpattern::is_host_pattern(p)).cloned());
        v
    }
}

pub struct Registry {
    dir: PathBuf,
    pub extensions: Vec<Extension>,
    /// Extensions that failed to load: (info, error).
    pub broken: Vec<(InstallInfo, String)>,
    /// Installed ones a temporary one of the same id stands in for: back once it goes.
    covered: Vec<Extension>,
}

/// Firefox's rule for an add-on id: a `{GUID}` or an email-like name, at
/// most 80 characters. The id names the add-on's folder, so anything else
/// (`..`, `.`, an empty id) would point the install, and the removal of the
/// old copy that comes with it, somewhere else in the profile.
pub fn valid_id(id: &str) -> bool {
    let guid = id.len() == 38 && id.starts_with('{') && id.ends_with('}') && id[1..37].chars().all(|c| c.is_ascii_hexdigit() || c == '-');
    let email = id.split_once('@').is_some_and(|(local, domain)| {
        let ok = |s: &str| s.chars().all(|c| c.is_ascii_alphanumeric() || "-._".contains(c));
        ok(local) && !domain.is_empty() && ok(domain)
    });
    id.len() <= 80 && (guid || email) && !id.starts_with('.')
}

pub fn sanitize_id(id: &str) -> String {
    id.chars().map(|c| if c.is_ascii_alphanumeric() || "@.-_".contains(c) { c } else { '_' }).collect()
}

/// Firefox requires an id; unsigned extensions without one get a stable,
/// name-derived id so updates of a locally installed file replace it.
pub fn fallback_id(name: &str) -> String {
    let slug: String = name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .split('-')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    format!("{}@kite.local", if slug.is_empty() { "extension".into() } else { slug })
}

#[derive(Debug, Clone, Serialize)]
pub struct InstallResult {
    pub id: String,
    pub name: String,
    pub version: String,
    pub updated: bool,
}

impl Registry {
    pub fn open(dir: PathBuf) -> Self {
        let infos: Vec<InstallInfo> = std::fs::read_to_string(dir.join("registry.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        let mut r = Registry { dir, extensions: vec![], broken: vec![], covered: vec![] };
        for mut info in infos {
            // (Granted by a Kite that didn't refuse it yet.)
            info.granted_optional.retain(|g| !super::manifest::REFUSED.contains(&g.as_str()));
            // Temporary add-ons only live for one session, as in Firefox.
            if info.source == "temporary" {
                continue;
            }
            match Extension::load(info.clone()) {
                Ok(e) => r.extensions.push(e),
                Err(err) => r.broken.push((info, err.to_string())),
            }
        }
        r
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn save(&self) -> anyhow::Result<()> {
        let kept = self.extensions.iter().chain(&self.covered).map(|e| &e.info).filter(|i| i.source != "temporary");
        let infos: Vec<&InstallInfo> = kept.chain(self.broken.iter().map(|(i, _)| i)).collect();
        crate::util::write_atomic(&self.dir.join("registry.json"), serde_json::to_string_pretty(&infos)?.as_bytes())?;
        Ok(())
    }

    pub fn get(&self, id: &str) -> Option<&Extension> {
        self.extensions.iter().find(|e| e.info.id == id)
    }
    pub fn get_mut(&mut self, id: &str) -> Option<&mut Extension> {
        self.extensions.iter_mut().find(|e| e.info.id == id)
    }
    pub fn by_uuid(&self, uuid: &str) -> Option<&Extension> {
        self.extensions.iter().find(|e| e.info.uuid.eq_ignore_ascii_case(uuid))
    }
    pub fn enabled(&self) -> impl Iterator<Item = &Extension> {
        self.extensions.iter().filter(|e| e.info.enabled)
    }

    /// Validate an XPI and return its manifest without installing.
    pub fn inspect(bytes: &[u8]) -> anyhow::Result<Manifest> {
        let text = super::xpi::read_manifest(bytes)?;
        let m = Manifest::parse(&text, None)?;
        if let Some(id) = &m.gecko_id {
            anyhow::ensure!(valid_id(id), "the add-on's id {id:?} isn't a valid add-on id");
        }
        Ok(m)
    }

    /// The folder for an add-on: always directly inside the extensions folder.
    fn folder_for(&self, id: &str) -> anyhow::Result<PathBuf> {
        let name = sanitize_id(id);
        anyhow::ensure!(valid_id(id) && !name.starts_with('.'), "the add-on's id {id:?} isn't a valid add-on id");
        Ok(self.dir.join(name))
    }

    /// Whether `path` is an add-on folder this registry may delete.
    fn owns(&self, path: &Path) -> bool {
        path.parent() == Some(self.dir.as_path()) && path.file_name().and_then(|n| n.to_str()).is_some_and(|n| !n.starts_with('.') && n != "registry.json")
    }

    /// Install or update from XPI bytes.
    pub fn install_xpi(&mut self, bytes: &[u8], source: &str, amo_slug: &str) -> anyhow::Result<InstallResult> {
        let pre = Self::inspect(bytes)?;
        let id = pre.gecko_id.clone().unwrap_or_else(|| fallback_id(&pre.name));
        let dest = self.folder_for(&id)?;
        let staging = self.dir.join(format!(".staging-{}", uuid::Uuid::new_v4()));
        let result = super::xpi::extract(bytes, &staging).and_then(|()| self.install_from(&staging, &dest, id, &pre.version, source, amo_slug));
        if result.is_err() {
            let _ = std::fs::remove_dir_all(&staging);
        }
        result
    }

    /// Puts what lies in `staging` in place. Nothing is changed until all that can go wrong
    /// with the add-on itself has been tried.
    fn install_from(&mut self, staging: &Path, dest: &Path, id: String, version: &str, source: &str, amo_slug: &str) -> anyhow::Result<InstallResult> {
        let now = crate::util::now_ms();
        let existing = self.covered.iter().chain(&self.extensions).find(|e| e.info.id == id);
        let mut info = match existing {
            Some(old) => {
                let mut info = InstallInfo { updated_at: now, ..old.info.clone() };
                // From somewhere else than the one it replaces: it is that only by the id it
                // gives itself. It is listed as what it is, and what the user allowed the
                // other (optional permissions, private windows) isn't this one's.
                if info.source != source {
                    info.source = source.into();
                    info.amo_slug = amo_slug.into();
                    info.granted_optional.clear();
                    info.allow_private = false;
                }
                info
            }
            None => InstallInfo {
                id: id.clone(),
                uuid: uuid::Uuid::new_v4().to_string(),
                enabled: true,
                version: String::new(),
                source: source.into(),
                amo_slug: amo_slug.into(),
                installed_at: now,
                updated_at: now,
                path: dest.into(),
                granted_optional: vec![],
                allow_private: false,
            },
        };
        let updated = existing.is_some();
        info.path = staging.into();
        info.version = version.into();
        if !amo_slug.is_empty() {
            info.amo_slug = amo_slug.into();
            info.source = source.into();
        }
        let mut ext = Extension::load(info)?;
        if dest.exists() && self.owns(dest) {
            std::fs::remove_dir_all(dest)?;
        }
        std::fs::rename(staging, dest)?;
        ext.info.path = dest.into();
        let result = InstallResult { id: id.clone(), name: ext.manifest.name.clone(), version: ext.manifest.version.clone(), updated };
        self.broken.retain(|(i, _)| i.id != id);
        self.covered.retain(|e| e.info.id != id);
        self.extensions.retain(|e| e.info.id != id);
        self.extensions.push(ext);
        self.save()?;
        Ok(result)
    }

    /// Load an unpacked extension from a folder for this session only
    /// (Firefox's "Load Temporary Add-on").
    pub fn load_temporary(&mut self, dir: &Path) -> anyhow::Result<InstallResult> {
        let text = std::fs::read_to_string(dir.join("manifest.json")).map_err(|_| anyhow::anyhow!("{} contains no manifest.json", dir.display()))?;
        let pre = Manifest::parse(&text, None)?;
        let id = pre.gecko_id.clone().unwrap_or_else(|| fallback_id(&pre.name));
        let uuid = self.get(&id).map(|e| e.info.uuid.clone()).unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        let now = crate::util::now_ms();
        let ext = Extension::load(InstallInfo {
            id: id.clone(),
            uuid,
            enabled: true,
            version: pre.version.clone(),
            source: "temporary".into(),
            amo_slug: String::new(),
            installed_at: now,
            updated_at: now,
            path: dir.to_path_buf(),
            granted_optional: vec![],
            allow_private: false,
        })?;
        if let Some(i) = self.extensions.iter().position(|e| e.info.id == id) {
            let old = self.extensions.remove(i);
            if old.info.source != "temporary" {
                self.covered.push(old);
            }
        }
        let r = InstallResult { id, name: ext.manifest.name.clone(), version: ext.manifest.version.clone(), updated: false };
        self.extensions.push(ext);
        Ok(r)
    }

    pub fn uninstall(&mut self, id: &str) -> anyhow::Result<()> {
        if let Some(i) = self.extensions.iter().position(|e| e.info.id == id) {
            let e = self.extensions.remove(i);
            if e.info.source != "temporary" && self.owns(&e.info.path) {
                let _ = std::fs::remove_dir_all(&e.info.path);
            }
            if let Some(i) = self.covered.iter().position(|e| e.info.id == id) {
                let covered = self.covered.remove(i);
                self.extensions.push(covered);
            }
        } else if let Some(i) = self.broken.iter().position(|(e, _)| e.id == id) {
            let (info, _) = self.broken.remove(i);
            if info.source != "temporary" && self.owns(&info.path) {
                let _ = std::fs::remove_dir_all(&info.path);
            }
        } else {
            anyhow::bail!("extension {id} is not installed");
        }
        self.save()
    }

    pub fn set_enabled(&mut self, id: &str, enabled: bool) -> anyhow::Result<()> {
        let e = self.get_mut(id).ok_or_else(|| anyhow::anyhow!("extension {id} is not installed"))?;
        e.info.enabled = enabled;
        self.save()
    }

    pub fn set_allow_private(&mut self, id: &str, allow: bool) -> anyhow::Result<()> {
        let e = self.get_mut(id).ok_or_else(|| anyhow::anyhow!("extension {id} is not installed"))?;
        e.info.allow_private = allow;
        self.save()
    }

    pub fn grant_optional(&mut self, id: &str, perms: &[String], grant: bool) -> anyhow::Result<()> {
        let e = self.get_mut(id).ok_or_else(|| anyhow::anyhow!("extension {id} is not installed"))?;
        for p in perms {
            e.info.granted_optional.retain(|g| g != p);
            if grant && !super::manifest::REFUSED.contains(&p.as_str()) {
                e.info.granted_optional.push(p.clone());
            }
        }
        self.save()
    }
}

/// Simple dotted version comparison (Firefox's toolkit version format is
/// richer, but AMO versions are almost always plain dotted numbers).
pub fn version_newer(candidate: &str, current: &str) -> bool {
    let parse = |v: &str| -> Vec<(u64, String)> {
        v.split('.')
            .map(|p| {
                let n: String = p.chars().take_while(|c| c.is_ascii_digit()).collect();
                (n.parse().unwrap_or(0), p[n.len()..].to_owned())
            })
            .collect()
    };
    let (a, b) = (parse(candidate), parse(current));
    for i in 0..a.len().max(b.len()) {
        let x = a.get(i).cloned().unwrap_or((0, String::new()));
        let y = b.get(i).cloned().unwrap_or((0, String::new()));
        if x.0 != y.0 {
            return x.0 > y.0;
        }
        if x.1 != y.1 {
            // "1.0" > "1.0b1": empty suffix is a release, which sorts later.
            return match (x.1.is_empty(), y.1.is_empty()) {
                (true, false) => true,
                (false, true) => false,
                _ => x.1 > y.1,
            };
        }
    }
    false
}

#[cfg(test)]
mod tests {

    #[test]
    fn ids_cannot_leave_the_extensions_folder() {
        for good in ["uBlock0@raymondhill.net", "{446900e4-71c2-419f-a6a7-df9c091e268b}", "my-ext@kite.local", "a.b_c-d@e.f"] {
            assert!(valid_id(good), "{good}");
        }
        for bad in ["..", ".", "", "../x@y", "x@", "@", ".x@y", "a/b@c", "x@y/..", "{not-a-guid}", &format!("{}@x", "a".repeat(80))] {
            assert!(!valid_id(bad), "{bad}");
        }
        let r = Registry { dir: PathBuf::from("/p/extensions"), extensions: vec![], broken: vec![], covered: vec![] };
        assert!(r.owns(Path::new("/p/extensions/x@y")));
        assert!(!r.owns(Path::new("/p/extensions/..")));
        assert!(!r.owns(Path::new("/p/extensions")));
        assert!(!r.owns(Path::new("/p/extensions/.staging-1")));
        assert!(!r.owns(Path::new("/p/extensions/a/b")));
    }

    use super::*;
    use crate::webext::xpi::make_xpi;
    #[test]
    fn one_from_elsewhere_doesnt_inherit_what_the_other_was_allowed() {
        let d = tempfile::tempdir().unwrap();
        let mut r = Registry::open(d.path().into());
        let xpi = |version: &str| {
            make_xpi(&[(
                "manifest.json",
                format!(r#"{{"manifest_version":2,"name":"T","version":"{version}","browser_specific_settings":{{"gecko":{{"id":"t@x"}}}}}}"#).as_str(),
            )])
        };
        r.install_xpi(&xpi("1.0"), "amo", "t-slug").unwrap();
        r.set_allow_private("t@x", true).unwrap();
        r.get_mut("t@x").unwrap().info.granted_optional = vec!["history".into()];
        // Its update from the same place keeps what it was allowed.
        r.install_xpi(&xpi("1.1"), "amo", "t-slug").unwrap();
        let e = r.get("t@x").unwrap();
        assert_eq!((e.info.source.as_str(), e.info.allow_private, e.info.granted_optional.len()), ("amo", true, 1));
        // A file saying it is that add-on: listed as a file's, and allowed nothing yet.
        r.install_xpi(&xpi("9.0"), "file", "").unwrap();
        let e = r.get("t@x").unwrap();
        assert_eq!((e.info.source.as_str(), e.info.amo_slug.as_str(), e.info.allow_private, e.info.granted_optional.len()), ("file", "", false, 0));
    }

    #[test]
    fn install_update_uninstall() {
        let d = tempfile::tempdir().unwrap();
        let mut r = Registry::open(d.path().into());
        let v1 = make_xpi(&[
            (
                "manifest.json",
                r#"{"manifest_version":2,"name":"__MSG_n__","version":"1.0","default_locale":"en","browser_specific_settings":{"gecko":{"id":"t@x"}}}"#,
            ),
            ("_locales/en/messages.json", r#"{"n":{"message":"Test Ext"}}"#),
        ]);
        let res = r.install_xpi(&v1, "file", "").unwrap();
        assert_eq!((res.name.as_str(), res.updated), ("Test Ext", false));
        let uuid = r.get("t@x").unwrap().info.uuid.clone();
        r.set_enabled("t@x", false).unwrap();
        let v2 = make_xpi(&[("manifest.json", r#"{"manifest_version":2,"name":"T2","version":"2.0","browser_specific_settings":{"gecko":{"id":"t@x"}}}"#)]);
        let res = r.install_xpi(&v2, "file", "").unwrap();
        assert!(res.updated);
        let e = r.get("t@x").unwrap();
        assert_eq!((e.info.uuid.as_str(), e.info.enabled, e.info.version.as_str()), (uuid.as_str(), false, "2.0"));
        assert!(e.info.path.join("manifest.json").exists());
        assert!(e.resolve("../../etc/passwd").is_none());
        // A path that is decoded already is taken as it is.
        assert!(e.file("manifest.json").unwrap().exists());
        assert!(e.file("a/../../manifest.json").is_none());
        assert_eq!(e.file("%2e%2e/x").unwrap().file_name().unwrap(), "x", "not decoded again");
        assert!(e.file("a\\b").is_none());
        assert!(e.resolve("manifest.json").unwrap().exists());
        let r2 = Registry::open(d.path().into());
        assert_eq!(r2.extensions.len(), 1);
        r.uninstall("t@x").unwrap();
        assert!(!d.path().join("t@x").exists());
        assert_eq!(Registry::open(d.path().into()).extensions.len(), 0);
    }
    #[test]
    fn versions() {
        assert!(version_newer("1.10", "1.9"));
        assert!(!version_newer("1.9", "1.9.0"));
        assert!(version_newer("1.0", "1.0b1"));
        assert!(!version_newer("1.0b1", "1.0"));
        assert_eq!(fallback_id("My Great Ext!"), "my-great-ext@kite.local");
    }
}
