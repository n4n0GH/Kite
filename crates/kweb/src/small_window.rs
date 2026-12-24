//! The small window a page's video is shown in (picture-in-picture): the page's wishes for
//! the embedder ([`Event::SmallWindow`]), and the video's frames as pictures of about the
//! window's size.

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

pub(crate) fn install() {
    engine::set_sink(
        Box::new(|id, wish| {
            let Some(shared) = crate::downloads::view(id) else {
                engine::refused(id, "The page is not shown");
                return;
            };
            match wish {
                Wish::Open { width, height } => shared.push(Event::SmallWindow(SmallWindow::Open { width, height })),
                Wish::State(state) => shared.push(Event::SmallWindow(SmallWindow::State(state))),
                Wish::Close => {
                    *shared.video_picture.lock().unwrap_or_else(|e| e.into_inner()) = None;
                    shared.push(Event::SmallWindow(SmallWindow::Close));
                }
            }
        }),
        Box::new(|id, width, height, pixels| {
            let Some(shared) = crate::downloads::view(id) else { return };
            let picture = VideoPicture { width, height, pixels };
            let untaken = shared.video_picture.lock().unwrap_or_else(|e| e.into_inner()).replace(picture).is_some();
            if !untaken {
                shared.push(Event::SmallWindow(SmallWindow::Picture));
            }
        }),
    );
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
            let pixels = ((width.max(0) as f32 * scale).ceil() as u32, (height.max(0) as f32 * scale).ceil() as u32);
            engine::opened(*id, width, height, pixels);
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
