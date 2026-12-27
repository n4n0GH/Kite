//! Downloads: what a page saves (a response to save, a link with `download`, pdf.js's
//! save button), handed over by Servo's script crate as it comes (`script::downloads`,
//! kweb's patch). Each is written to a file of its own in a folder for files on their way
//! ([`set_folder`]); the view it is from is told ([`crate::Event::Download`]); the browser
//! names the place for it ([`accept`]), and the file is moved there, the rest written
//! after it, or calls it off ([`cancel`]).
//!
//! Until it has all come the file there has `.part` after its name: a file under the
//! name asked for is a whole one. One that fails partway keeps its part, so that it can
//! be fetched again from where it broke off ([`retry`]); the part goes when the browser
//! is done with the download ([`forget`]), calls it off, or the engine shuts down.

use std::collections::HashMap;
use std::fs::File;
use std::io::{Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};

use crate::{Event, Shared};

/// How a download stands ([`state`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum State {
    InProgress,
    Complete,
    /// The connection was lost, or the server would not give it.
    Failed,
    Cancelled,
    /// Its file could not be written.
    FailedToWrite,
}

struct Download {
    file: Option<File>,
    /// Where the file is now: the folder for files on their way; once a place is named,
    /// there with `.part` after its name; that place itself when it has all come.
    path: PathBuf,
    /// The place named for it, once it is.
    named: Option<PathBuf>,
    received: u64,
    total: Option<u64>,
    state: State,
}

static DOWNLOADS: Mutex<Option<HashMap<u64, Download>>> = Mutex::new(None);
static FOLDER: Mutex<Option<PathBuf>> = Mutex::new(None);
static VIEWS: Mutex<Vec<(servo::WebViewId, Weak<Shared>)>> = Mutex::new(Vec::new());

fn with<T>(f: impl FnOnce(&mut HashMap<u64, Download>) -> T) -> T {
    f(DOWNLOADS.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_default())
}

/// The folder for files on their way (the engine's profile, else the system's temporary
/// folder).
pub(crate) fn set_folder(folder: PathBuf) {
    // (What an engine that did not shut down left there, a crash's: nothing can go on
    // with those.)
    if let Ok(entries) = std::fs::read_dir(&folder) {
        for entry in entries.flatten() {
            if entry.path().extension().is_some_and(|extension| extension == "part") {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
    *FOLDER.lock().unwrap_or_else(|e| e.into_inner()) = Some(folder);
}

/// The name a file has while it comes: the name asked for with `.part` after it.
fn part_of(path: &Path) -> PathBuf {
    let mut name = path.file_name().map(|name| name.to_owned()).unwrap_or_default();
    name.push(".part");
    path.with_file_name(name)
}

fn folder() -> PathBuf {
    FOLDER.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_else(|| std::env::temp_dir().join(format!("kweb-downloads-{}", std::process::id())))
}

/// A view and its events, for telling it of the downloads its pages start.
pub(crate) fn register_view(id: servo::WebViewId, shared: &Arc<Shared>) {
    let mut views = VIEWS.lock().unwrap_or_else(|e| e.into_inner());
    views.retain(|(_, shared)| shared.strong_count() > 0);
    views.push((id, Arc::downgrade(shared)));
}

pub(crate) fn view(id: servo::WebViewId) -> Option<Arc<Shared>> {
    VIEWS.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|(view, _)| *view == id).and_then(|(_, shared)| shared.upgrade())
}

/// The one that this number is for (`net_traits::theirs::packed_view`).
pub(crate) fn view_numbered(number: u64) -> Option<Arc<Shared>> {
    let views = VIEWS.lock().unwrap_or_else(|e| e.into_inner());
    views.iter().find(|(view, _)| net_traits::theirs::packed_view(*view) == number).and_then(|(_, shared)| shared.upgrade())
}

/// A thread of the painter with this number (`PainterId`) ended: its view is told, once.
pub(crate) fn painting_lost(painter: &str, message: &str) {
    let of_it = |id: &servo::WebViewId| servo_base::id::PainterId::from(*id).to_string() == format!("PainterId: {painter}");
    let views = VIEWS.lock().unwrap_or_else(|e| e.into_inner());
    for shared in views.iter().filter(|(id, _)| of_it(id)).filter_map(|(_, shared)| shared.upgrade()) {
        if !shared.painting_lost.swap(true, std::sync::atomic::Ordering::Relaxed) {
            shared.push(crate::Event::PaintingLost(message.to_owned()));
        }
    }
}

/// The engine ended: every view is told, and none is heard any more (nothing would stop its
/// players: the pages' threads run on).
pub(crate) fn engine_ended(message: &str) {
    let views: Vec<_> = VIEWS.lock().unwrap_or_else(|e| e.into_inner()).iter().map(|(id, shared)| (*id, shared.upgrade())).collect();
    for (id, shared) in views {
        script::view_sound::set_view_muted(id, true);
        if let Some(shared) = shared {
            shared.push(crate::Event::EngineEnded(message.to_owned()));
        }
    }
}

/// What Servo's script crate hands over (`script::set_download_sink`). On its thread.
pub(crate) fn sink(event: script::downloads::DownloadEvent<'_>) {
    use script::downloads::DownloadEvent;
    match event {
        DownloadEvent::Start { id, webview_id, url, file_name, mime, total } => {
            let folder = folder();
            let _ = std::fs::create_dir_all(&folder);
            let path = folder.join(format!("{id}.part"));
            let file = File::create(&path).ok();
            let failed = file.is_none();
            with(|downloads| {
                downloads
                    .insert(id, Download { file, path, named: None, received: 0, total, state: if failed { State::FailedToWrite } else { State::InProgress } })
            });
            match view(webview_id) {
                Some(shared) => shared.push(Event::Download { id, url, file_name, mime, total }),
                // (No view to ask where it goes: it is not kept.)
                None => cancel(id),
            }
        }
        DownloadEvent::Data { id, bytes } => with(|downloads| {
            if let Some(download) = downloads.get_mut(&id).filter(|download| download.state == State::InProgress) {
                match download.file.as_mut().map(|file| file.write_all(bytes)) {
                    Some(Ok(())) => download.received += bytes.len() as u64,
                    _ => {
                        download.state = State::FailedToWrite;
                        download.file = None;
                        script::downloads::cancel_download(id);
                    }
                }
            }
        }),
        DownloadEvent::End { id, ok } => with(|downloads| {
            if let Some(download) = downloads.get_mut(&id).filter(|download| download.state == State::InProgress) {
                let flushed = download.file.take().is_none_or(|mut file| file.flush().is_ok());
                download.state = if !ok {
                    State::Failed
                } else if !flushed {
                    State::FailedToWrite
                } else {
                    State::Complete
                };
                match (&download.named, download.state) {
                    // It has all come: the file takes the name asked for.
                    (Some(named), State::Complete) => {
                        if std::fs::rename(&download.path, named).is_ok() {
                            download.path = named.clone();
                        } else {
                            download.state = State::FailedToWrite;
                        }
                    }
                    // (Its part stays, to go on from: `retry`.)
                    (Some(_), _) => {}
                    (None, State::Complete) => {}
                    (None, _) => {
                        let _ = std::fs::remove_file(&download.path);
                    }
                }
            }
        }),
        // Fetched again, it comes from its start: what there was of it goes.
        DownloadEvent::Restart { id, total } => with(|downloads| {
            if let Some(download) = downloads.get_mut(&id).filter(|download| download.state == State::InProgress) {
                let emptied = download.file.as_mut().is_some_and(|file| file.set_len(0).is_ok() && file.rewind().is_ok());
                download.received = 0;
                download.total = total;
                if !emptied {
                    download.state = State::FailedToWrite;
                    download.file = None;
                    script::downloads::cancel_download(id);
                }
            }
        }),
    }
}

/// The browser names the place for a download: the file is moved there (written on
/// there if it is still coming). False if it could not be.
pub fn accept(id: u64, path: &Path) -> bool {
    with(|downloads| {
        let Some(download) = downloads.get_mut(&id) else {
            return false;
        };
        if !matches!(download.state, State::InProgress | State::Complete) || download.named.is_some() {
            return false;
        }
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        // While it comes the file is there as a part (see the top); one that has all come
        // already takes the name itself.
        let to = if download.state == State::Complete { path.to_owned() } else { part_of(path) };
        // (The file goes on being written where it is now, under its new name; across file
        // systems it is copied, and opened there to be written on.)
        if std::fs::rename(&download.path, &to).is_err() {
            if std::fs::copy(&download.path, &to).is_err() {
                return false;
            }
            let _ = std::fs::remove_file(&download.path);
            if download.file.is_some() {
                download.file = std::fs::OpenOptions::new().append(true).open(&to).ok();
            }
        }
        download.path = to;
        download.named = Some(path.to_owned());
        true
    })
}

/// The browser asks for a download that failed to be fetched again: the rest of it, after
/// the part there is, where the server allows that, else from its start. False if it
/// cannot be (it never had a place, its part is gone, the engine cannot ask for it again:
/// `script::downloads::resume_download`); then it stays failed.
pub fn retry(id: u64) -> bool {
    with(|downloads| {
        let Some(download) = downloads.get_mut(&id) else {
            return false;
        };
        if !matches!(download.state, State::Failed | State::FailedToWrite) || download.named.is_none() {
            return false;
        }
        let Ok(file) = std::fs::OpenOptions::new().append(true).create(true).open(&download.path) else {
            return false;
        };
        // (What is in the file, not what was counted: a write that failed may have left less.)
        let have = file.metadata().map_or(0, |metadata| metadata.len());
        let before = (download.received, download.state);
        download.received = have;
        download.file = Some(file);
        download.state = State::InProgress;
        if !script::downloads::resume_download(id, have) {
            (download.received, download.state) = before;
            download.file = None;
            return false;
        }
        true
    })
}

/// The browser calls a download off: no more is fetched, and its file goes.
pub fn cancel(id: u64) {
    script::downloads::cancel_download(id);
    with(|downloads| {
        if let Some(download) = downloads.get_mut(&id).filter(|download| download.state != State::Complete) {
            download.state = State::Cancelled;
            download.file = None;
            let _ = std::fs::remove_file(&download.path);
        }
    });
}

/// How far a download is: what has come, its size if known, and its state.
pub fn state(id: u64) -> Option<(u64, Option<u64>, State)> {
    with(|downloads| downloads.get(&id).map(|download| (download.received, download.total, download.state)))
}

/// The browser is done with a download: it is forgotten, and what is left of one that
/// did not all come goes.
pub fn forget(id: u64) {
    script::downloads::forget_download(id);
    if let Some(download) = with(|downloads| downloads.remove(&id)).filter(|download| download.state != State::Complete) {
        let _ = std::fs::remove_file(&download.path);
    }
}

/// The engine shuts down: nothing goes on with the downloads that have not all come, and
/// their files go (a part is of no use to the next run).
pub(crate) fn shut_down() {
    with(|downloads| {
        for download in downloads.values_mut().filter(|download| download.state != State::Complete) {
            download.file = None;
            if download.state == State::InProgress {
                download.state = State::Failed;
            }
            let _ = std::fs::remove_file(&download.path);
        }
    });
}
