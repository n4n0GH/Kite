//! The small window a page's video is shown in (picture-in-picture): the page's wishes for
//! the embedder ([`Event::SmallWindow`]), and the video's frames as pictures of about the
//! window's size, made on a thread of their own.

use std::sync::{Condvar, Mutex, Once};

use script::picture_in_picture::{self as engine, Wish};
pub use script::picture_in_picture::{Command as VideoCommand, State as VideoState};

use crate::{Event, View};

/// What a page wants of the small window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SmallWindow {
    /// It is to be there, for a video of this size; if it is there already it shows another
    /// video from now on. Answered with [`View::small_window_sized`], or
    /// [`View::small_window_closed`] when there can be none.
    Open { width: u32, height: u32 },
    /// There is a new picture: [`View::take_video_picture`].
    Picture,
    /// How the video stands.
    State(VideoState),
    /// It is to close.
    Close,
}

/// A frame of the video, in BGRA rows without gaps, opaque. About as large as the window's
/// picture: never smaller, unless the video is.
#[derive(Clone, Default)]
pub struct VideoPicture {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// Whose frame is to be made a picture, and how large the window's is, in its own pixels.
#[derive(Default)]
struct Work {
    of: Option<servo::WebViewId>,
    size: (u32, u32),
}

static WORK: (Mutex<Work>, Condvar) = (Mutex::new(Work { of: None, size: (0, 0) }), Condvar::new());

fn work() -> std::sync::MutexGuard<'static, Work> {
    WORK.0.lock().unwrap_or_else(|e| e.into_inner())
}

pub(crate) fn install() {
    engine::set_sink(Box::new(|id, wish| {
        let Some(shared) = crate::downloads::view(id) else {
            engine::refused(id, "The page is not shown");
            return;
        };
        match wish {
            Wish::Open { width, height } => {
                static STARTED: Once = Once::new();
                STARTED.call_once(|| {
                    let _ = std::thread::Builder::new().name("kweb video window".into()).spawn(make_pictures);
                });
                shared.push(Event::SmallWindow(SmallWindow::Open { width, height }));
            }
            Wish::Frame => {
                work().of = Some(id);
                WORK.1.notify_one();
            }
            Wish::State(state) => shared.push(Event::SmallWindow(SmallWindow::State(state))),
            Wish::Close => {
                *shared.video_picture.lock().unwrap_or_else(|e| e.into_inner()) = None;
                shared.push(Event::SmallWindow(SmallWindow::Close));
            }
        }
    }));
}

fn make_pictures() {
    loop {
        let (id, size) = {
            let mut work = WORK.1.wait_while(work(), |work| work.of.is_none()).unwrap_or_else(|e| e.into_inner());
            (work.of.take(), work.size)
        };
        let Some((id, frame)) = id.and_then(|id| Some((id, engine::take_frame(id)?))) else {
            continue;
        };
        let (Some((width, height, pixels)), Some(shared)) = (frame.to_small_bgra(size.0, size.1), crate::downloads::view(id)) else {
            continue;
        };
        let picture = VideoPicture { width, height, pixels };
        let untaken = shared.video_picture.lock().unwrap_or_else(|e| e.into_inner()).replace(picture).is_some();
        if !untaken {
            shared.push(Event::SmallWindow(SmallWindow::Picture));
        }
    }
}

/// Whether there is a small window for pages' videos (`document.pictureInPictureEnabled`):
/// not unless said so. From any thread, at any time.
pub fn set_small_window(available: bool) {
    engine::set_available(available);
}

impl View {
    /// The small window is there for this view's page, or has another size: that of the
    /// picture in it, in CSS pixels, and how many of the screen's a CSS pixel has.
    pub fn small_window_sized(&self, width: i32, height: i32, scale: f32) {
        if let Some(id) = self.shared.webview_id.get() {
            work().size = ((width.max(0) as f32 * scale).ceil() as u32, (height.max(0) as f32 * scale).ceil() as u32);
            engine::opened(*id, width, height);
        }
    }
    /// It is closed, and the video with it (`pause`), or back in the page.
    pub fn small_window_closed(&self, pause: bool) {
        if let Some(id) = self.shared.webview_id.get() {
            engine::closed(*id, pause);
        }
    }
    /// There can be no small window now ([`SmallWindow::Open`]).
    pub fn small_window_refused(&self, why: &str) {
        if let Some(id) = self.shared.webview_id.get() {
            engine::refused(*id, why);
        }
    }
    /// What the user does with the video in it.
    pub fn video_command(&self, command: VideoCommand) {
        if let Some(id) = self.shared.webview_id.get() {
            engine::command(*id, command);
        }
    }
    /// The newest picture, if there is one since the last call.
    pub fn take_video_picture(&self) -> Option<VideoPicture> {
        self.shared.video_picture.lock().unwrap_or_else(|e| e.into_inner()).take()
    }
}
