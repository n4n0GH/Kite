//! Download history (Falkon's DownloadManager list).

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DownloadRecord {
    pub id: u64,
    pub url: String,
    pub path: String,
    pub mime: String,
    pub total: i64,
    pub received: i64,
    /// "in_progress" | "complete" | "interrupted" | "cancelled"
    pub state: String,
    pub started: i64,
    #[serde(default)]
    pub finished: i64,
    /// From a private window: listed while Kite runs, never saved, and
    /// not shown to extensions.
    #[serde(default)]
    pub private: bool,
    /// The plugin that does this download itself (its id; "": the engine's own), and what
    /// it needs to know to go on with it, in a later run too (Main.addDownload).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub by: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub how: String,
}

pub struct Downloads {
    path: PathBuf,
    pub items: Vec<DownloadRecord>,
}

impl Downloads {
    pub fn load(path: PathBuf) -> Self {
        let mut items: Vec<DownloadRecord> = crate::util::load_json(&path).unwrap_or_default();
        // Anything still "in progress" from a previous run was interrupted.
        let mut changed = false;
        for i in &mut items {
            if i.state == "in_progress" {
                i.state = "interrupted".into();
                i.finished = crate::util::now_ms();
                changed = true;
            }
        }
        let loaded = Self { path, items };
        if changed {
            let _ = loaded.save();
        }
        loaded
    }

    pub fn save(&self) -> anyhow::Result<()> {
        let saved: Vec<&DownloadRecord> = self.items.iter().filter(|i| !i.private).collect();
        crate::util::write_atomic(&self.path, serde_json::to_string_pretty(&saved)?.as_bytes())?;
        Ok(())
    }

    pub fn next_id(&self) -> u64 {
        self.items.iter().map(|i| i.id).max().unwrap_or(0) + 1
    }

    /// Adds one, or puts it in the place of the one with its id. (Not written down for
    /// how far it has got: that comes twice a second for each that runs, says nothing in
    /// the next run, and the disk is busy just then. Nor for a private one, which isn't
    /// saved at all.)
    pub fn upsert(&mut self, rec: DownloadRecord) {
        let unsaved = |old: &DownloadRecord| rec.private && old.private || DownloadRecord { received: rec.received, total: rec.total, ..old.clone() } == rec;
        let save = match self.items.iter_mut().find(|i| i.id == rec.id) {
            Some(i) => {
                let save = !unsaved(i);
                *i = rec;
                save
            }
            None => {
                let save = !rec.private;
                self.items.insert(0, rec);
                save
            }
        };
        if save {
            let _ = self.save();
        }
    }

    /// What downloads that failed left beside their files, of a run that did not clean
    /// up after itself (a crash, or a version that left them): the file with `.part`
    /// (kweb's) or `.download` (QtWebEngine's) after its name. Nothing can go on with
    /// those in a new run. For the start of a run, before any download of its own.
    /// (Not a plugin's: those can be gone on with, and go when they leave the list. Nor a
    /// file changed after the download ended: that is another program's, or another
    /// profile's, of the same name.)
    pub fn remove_parts(&self) {
        let of = |i: &DownloadRecord, m: &std::fs::Metadata| {
            let changed = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as i64);
            m.is_file() && changed <= i.finished + 60_000
        };
        for i in self.items.iter().filter(|i| i.state == "interrupted" && !i.path.is_empty() && i.by.is_empty()) {
            for ending in [".part", ".download"] {
                let part = format!("{}{ending}", i.path);
                if std::fs::symlink_metadata(&part).is_ok_and(|m| of(i, &m)) {
                    let _ = std::fs::remove_file(&part);
                }
            }
        }
    }

    pub fn remove(&mut self, ids: &[u64]) {
        self.drop_where(|i| ids.contains(&i.id));
        let _ = self.save();
    }

    /// Takes these off the list, and what a plugin's unfinished one kept of its file with
    /// it (unless another on the list is saving that file).
    fn drop_where(&mut self, goes: impl Fn(&DownloadRecord) -> bool) {
        let (gone, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut self.items).into_iter().partition(goes);
        self.items = kept;
        for i in gone.iter().filter(|i| !i.by.is_empty() && matches!(i.state.as_str(), "interrupted" | "cancelled")) {
            if !self.items.iter().any(|other| other.path == i.path && other.state != "complete") {
                remove_video_parts(Path::new(&i.path));
            }
        }
    }

    /// Finished downloads of private windows leave the list (running ones
    /// stay until they finish, to show their progress).
    pub fn forget_private(&mut self) {
        self.drop_where(|i| i.private && i.state != "in_progress");
    }

    /// Those that don't run any more, begun or ended at `since` or later (0: all).
    pub fn clear_finished(&mut self, since: i64) {
        self.drop_where(|i| i.state != "in_progress" && i.finished.max(i.started) >= since);
        let _ = self.save();
    }
}

/// What yt-dlp left of a video that is given up: `path` is where the whole one was to be,
/// "Title [id].mp4", and its pieces are beside it, named after it ("Title [id].f398.mp4.part").
/// The whole file, or anything else named like it, stays.
pub fn remove_video_parts(path: &Path) {
    let Some(((stem, _), folder)) = path.file_name().and_then(|n| n.to_str()?.rsplit_once('.')).zip(path.parent()) else { return };
    // (Only what is named as the runner has yt-dlp name it: with the video's id at the end.)
    if !folder.is_absolute() || !stem.ends_with(']') {
        return;
    }
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let rest = name.to_str().and_then(|n| n.strip_prefix(stem)?.strip_prefix('.'));
        if rest.is_some_and(is_video_part) && entry.file_type().is_ok_and(|t| t.is_file()) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Whether this is what follows "Title [id]." in the name of a piece: "mp4.part",
/// "f398.mp4.part-Frag12", "f398.mp4.ytdl"; "f398.mp4" (whole, not yet joined with its
/// sound); "temp.mp4" (being joined).
fn is_video_part(rest: &str) -> bool {
    let fragment = |(_, n): (&str, &str)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit());
    if rest.ends_with(".part") || rest.ends_with(".ytdl") || rest.rsplit_once(".part-Frag").is_some_and(fragment) {
        return true;
    }
    let format = |f: &str| f.starts_with(|c: char| c.is_ascii_digit()) || f.starts_with("hls-") || f.starts_with("http-");
    matches!(rest.split_once('.'), Some((piece, ext)) if !ext.contains('.') && (piece == "temp" || piece.strip_prefix('f').is_some_and(format)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(id: u64, url: &str, private: bool, state: &str) -> DownloadRecord {
        DownloadRecord {
            id,
            url: url.into(),
            path: "/tmp/x".into(),
            mime: String::new(),
            total: 0,
            received: 0,
            state: state.into(),
            started: 0,
            finished: 0,
            private,
            by: String::new(),
            how: String::new(),
        }
    }

    #[test]
    fn a_given_up_video_takes_its_pieces_along_and_nothing_else() {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name).to_string_lossy().into_owned();
        let left = || {
            let mut l: Vec<String> = std::fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
            l.retain(|n| n != "downloads.json");
            l.sort();
            l
        };
        let pieces =
            ["mp4.part", "f398.mp4", "f398.mp4.part", "fhls-3352.mp4.part-Frag148", "fhls-3352.mp4.part-Frag148.part", "fhls-3352.mp4.ytdl", "temp.mp4"];
        let others = ["A [1] b.mp4.part", "A [1].final.mp4", "A [1].mp4", "A [1].srt", "A [12].mp4.part", "A.mp4.part"];
        let fill = || {
            pieces.iter().map(|p| format!("A [1].{p}")).chain(others.iter().map(|o| o.to_string())).for_each(|n| std::fs::write(at(&n), b"x").unwrap());
        };
        fill();
        std::fs::create_dir(at("A [1].f9.part")).unwrap();
        let mut with_folder: Vec<String> = others.iter().map(|o| o.to_string()).chain(["A [1].f9.part".to_owned()]).collect();
        with_folder.sort();
        remove_video_parts(Path::new(&at("A [1].mp4")));
        assert_eq!(left(), with_folder);
        // One named otherwise, or not in full: nothing.
        for no in [at("A.mp4"), "A [1].mp4".into(), String::new()] {
            fill();
            remove_video_parts(Path::new(&no));
            assert_eq!(left().len(), pieces.len() + with_folder.len(), "{no}");
        }

        // As they leave the list; not at the start of a run, nor while another saves the same.
        let mut d = Downloads::load(dir.path().join("downloads.json"));
        let video = |id: u64, state: &str| DownloadRecord {
            path: at("A [1].mp4"),
            by: "youtube-download".into(),
            ..rec(id, "https://x.com/i/status/20", false, state)
        };
        d.upsert(video(1, "interrupted"));
        d.upsert(video(2, "in_progress"));
        d.remove_parts();
        d.remove(&[1]);
        assert_eq!(left().len(), pieces.len() + with_folder.len());
        d.upsert(video(2, "interrupted"));
        d.clear_finished(0);
        assert_eq!(left(), with_folder);
    }

    #[test]
    fn private_downloads_are_listed_but_never_saved() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("downloads.json");
        let mut d = Downloads::load(path.clone());
        d.upsert(rec(1, "https://regular.example/a", false, "complete"));
        d.upsert(rec(2, "https://secret.example/b", true, "complete"));
        d.upsert(rec(3, "https://secret.example/c", true, "in_progress"));
        assert_eq!(d.items.len(), 3);

        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("regular.example"));
        assert!(!text.contains("secret.example"), "{text}");
        assert_eq!(Downloads::load(path).items.len(), 1);

        d.forget_private();
        assert_eq!(d.items.iter().map(|i| i.id).collect::<Vec<_>>(), [3, 1]);
    }

    #[test]
    fn how_far_a_download_has_got_isnt_written_down() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("downloads.json");
        let mut d = Downloads::load(path.clone());
        d.upsert(rec(1, "https://a.example/a", false, "in_progress"));
        std::fs::remove_file(&path).unwrap();
        d.upsert(DownloadRecord { received: 10, total: 20, ..rec(1, "https://a.example/a", false, "in_progress") });
        d.upsert(rec(2, "https://secret.example/b", true, "in_progress"));
        d.upsert(rec(2, "https://secret.example/b", true, "complete"));
        assert!(!path.exists());
        assert_eq!(d.items[1].received, 10);
        d.upsert(DownloadRecord { received: 20, total: 20, ..rec(1, "https://a.example/a", false, "complete") });
        assert_eq!(Downloads::load(path).items[0].received, 20);
    }

    #[test]
    fn the_list_is_cleared_from_a_time_on() {
        let dir = tempfile::tempdir().unwrap();
        let mut d = Downloads::load(dir.path().join("downloads.json"));
        let at = |id: u64, state: &str, started: i64, finished: i64| DownloadRecord { started, finished, ..rec(id, "https://a.example/", false, state) };
        d.upsert(at(1, "complete", 10, 20));
        d.upsert(at(2, "complete", 10, 60));
        d.upsert(at(3, "interrupted", 55, 0));
        d.upsert(at(4, "in_progress", 55, 0));
        d.clear_finished(50);
        assert_eq!(d.items.iter().map(|i| i.id).collect::<Vec<_>>(), [4, 1]);
        d.clear_finished(0);
        assert_eq!(d.items.iter().map(|i| i.id).collect::<Vec<_>>(), [4]);
    }

    #[test]
    fn parts_of_failed_downloads_go_and_nothing_else() {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name).to_string_lossy().into_owned();
        for name in ["a.bin.part", "b.bin.download", "c.bin", "c.bin.part", "d.bin.part", "other.part"] {
            std::fs::write(at(name), b"x").unwrap();
        }
        let path = dir.path().join("downloads.json");
        let mut d = Downloads::load(path.clone());
        let with = |id: u64, name: &str, state: &str| DownloadRecord {
            path: at(name),
            finished: crate::util::now_ms(),
            ..rec(id, "https://x.example/", false, state)
        };
        d.upsert(with(1, "a.bin", "in_progress"));
        d.upsert(with(2, "b.bin", "interrupted"));
        d.upsert(with(3, "c.bin", "complete"));
        d.upsert(with(4, "d.bin", "cancelled"));
        // (One that failed yesterday: what has its name today is not of it.)
        d.upsert(DownloadRecord { finished: crate::util::now_ms() - 86_400_000, ..with(5, "other", "interrupted") });
        // (As the next run finds them: what was under way has failed.)
        let d = Downloads::load(path);
        d.remove_parts();
        let mut left: Vec<String> = std::fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        left.sort();
        assert_eq!(left, ["c.bin", "c.bin.part", "d.bin.part", "downloads.json", "other.part"]);
    }
}
