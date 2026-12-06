//! Downloads: what a page saves (a response to save, a link with `download`, pdf.js's
//! save button), handed over by Servo's script crate as it comes (`script::downloads`,
//! kweb's patch). Each is written to a file of its own in a folder for files on their way
//! ([`set_folder`]); the view it is from is told ([`crate::Event::Download`]); the browser
//! names the place for it ([`accept`]), and the file is moved there, the rest written
//! after it, or calls it off ([`cancel`]).

use std::collections::HashMap;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};

use crate::{Event, Shared};

/// How a download stands ([`state`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum State {
    InProgress,
    Complete,
    Failed,
    Cancelled,
}

struct Download {
    file: Option<File>,
    /// Where the file is now: the folder for files on their way, then the place named.
    path: PathBuf,
    /// The place named for it, once it is.
    named: bool,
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
    *FOLDER.lock().unwrap() = Some(folder);
}

fn folder() -> PathBuf {
    FOLDER
        .lock()
        .unwrap()
        .clone()
        .unwrap_or_else(|| std::env::temp_dir().join(format!("kweb-downloads-{}", std::process::id())))
}

/// A view and its events, for telling it of the downloads its pages start.
pub(crate) fn register_view(id: servo::WebViewId, shared: &Arc<Shared>) {
    let mut views = VIEWS.lock().unwrap();
    views.retain(|(_, shared)| shared.strong_count() > 0);
    views.push((id, Arc::downgrade(shared)));
}

pub(crate) fn view(id: servo::WebViewId) -> Option<Arc<Shared>> {
    VIEWS.lock().unwrap().iter().find(|(view, _)| *view == id).and_then(|(_, shared)| shared.upgrade())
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
                downloads.insert(id, Download { file, path, named: false, received: 0, total, state: if failed { State::Failed } else { State::InProgress } })
            });
            match view(webview_id) {
                Some(shared) => shared.push(Event::Download { id, url, file_name, mime, total }),
                // (No view to ask where it goes: it is not kept.)
                None => cancel(id),
            }
        },
        DownloadEvent::Data { id, bytes } => with(|downloads| {
            if let Some(download) = downloads.get_mut(&id).filter(|download| download.state == State::InProgress) {
                match download.file.as_mut().map(|file| file.write_all(bytes)) {
                    Some(Ok(())) => download.received += bytes.len() as u64,
                    _ => {
                        download.state = State::Failed;
                        script::downloads::cancel_download(id);
                    },
                }
            }
        }),
        DownloadEvent::End { id, ok } => with(|downloads| {
            if let Some(download) = downloads.get_mut(&id).filter(|download| download.state == State::InProgress) {
                if let Some(mut file) = download.file.take() {
                    let _ = file.flush();
                }
                download.state = if ok { State::Complete } else { State::Failed };
                if !ok && !download.named {
                    let _ = std::fs::remove_file(&download.path);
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
        if download.state == State::Cancelled || download.state == State::Failed {
            return false;
        }
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        // (The file goes on being written where it is now, under its new name; across file
        // systems it is copied, and opened there to be written on.)
        if std::fs::rename(&download.path, path).is_err() {
            if std::fs::copy(&download.path, path).is_err() {
                return false;
            }
            let _ = std::fs::remove_file(&download.path);
            if download.file.is_some() {
                download.file = std::fs::OpenOptions::new().append(true).open(path).ok();
            }
        }
        download.path = path.to_owned();
        download.named = true;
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

/// The browser is done with a download: it is forgotten.
pub fn forget(id: u64) {
    with(|downloads| downloads.remove(&id));
}
