//! kweb's pages on paper: a page as a PDF file.
//!
//! The layout (servo-layout, `print.rs`) lays a document out once, for the medium `print`
//! and as wide as the paper has room for, as one page as tall as it comes out, and says
//! where it is cut into sheets. Its drawing list is WebRender's, the same as for the screen.
//! Here that list is played into a PDF, sheet by sheet: text stays text (so it can be marked
//! and searched, and is sharp at any size), boxes and lines are drawn as shapes, a JPEG goes
//! in as the file it came as. What a PDF has no word for is drawn as a picture (blurred
//! shadows) or left out (a `blur()` filter, `backdrop-filter`).
//!
//! The request travels by number ([`add`], [`take`]): the engine makes a [`Job`], the
//! document's script thread takes it, lays out, and has the file written on a thread of its
//! own, so that a long page is not held up by it.

mod border;
pub mod cuts;
mod draw;
mod list;
mod shadow;
mod shapes;
mod svg;

use std::collections::HashMap;
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Deserialize;
use webrender_api::units::{LayoutPoint, LayoutRect, LayoutVector2D};
use webrender_api::{BuiltDisplayList, ColorF, ExternalScrollId, ImageKey, PipelineId, SpatialId};

/// What is asked for. Lengths are CSS pixels (1/96 inch).
#[derive(Clone, Copy, Debug, Deserialize)]
pub struct Settings {
    /// The sheet, as it is held: wider than tall for landscape.
    pub width: f32,
    pub height: f32,
    /// Top, right, bottom, left.
    pub margins: [f32; 4],
    /// Whether the margins are the user's own choice; else the page may have others
    /// (`@page { margin: … }`).
    #[serde(default)]
    pub margins_chosen: bool,
    /// Whether the page may have a sheet of another size (`@page { size: … }`): for a file,
    /// not for the paper in a printer, which the page can only turn.
    #[serde(default)]
    pub free_size: bool,
    /// Whether the colours and pictures behind the text are printed too.
    #[serde(default = "yes")]
    pub backgrounds: bool,
}

fn yes() -> bool {
    true
}

pub struct Job {
    pub settings: Settings,
    pub done: Sender<Result<Vec<u8>, String>>,
}

static JOBS: Mutex<Vec<(u64, Job)>> = Mutex::new(Vec::new());

/// A new job: its number, and where its file comes out.
pub fn add(settings: Settings) -> (u64, Receiver<Result<Vec<u8>, String>>) {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let (done, file) = channel();
    JOBS.lock().unwrap_or_else(|e| e.into_inner()).push((id, Job { settings, done }));
    (id, file)
}

/// The job of this number, once: dropped without a file, its receiver finds that out.
pub fn take(id: u64) -> Option<Job> {
    let mut jobs = JOBS.lock().unwrap_or_else(|e| e.into_inner());
    let at = jobs.iter().position(|(known, _)| *known == id)?;
    Some(jobs.swap_remove(at).1)
}

/// A document laid out for paper.
pub struct Document {
    pub title: String,
    pub language: Option<String>,
    pub picture: Picture,
    pub sheets: Vec<Sheet>,
    /// How large a CSS pixel of the layout is on paper, in CSS pixels: below 1 where the
    /// page was too wide for the sheet and is made smaller.
    pub scale: f32,
}

/// One sheet, and which part of the document it shows.
#[derive(Clone, Debug)]
pub struct Sheet {
    /// In CSS pixels of the paper.
    pub width: f32,
    pub height: f32,
    /// Where the document's area begins on it.
    pub left: f32,
    pub top: f32,
    /// The part of the document, from its top, in the layout's own pixels, and how far
    /// down the area it is shown (below a table's heading that is shown again).
    pub from: f32,
    pub until: f32,
    pub at: f32,
    /// What is shown again at the top: the headings of tables that go on here.
    pub again: Vec<Again>,
    /// The lines of text that the sheet begins or ends within: each is on the sheet that has
    /// its middle, whole, with what stands above or below it.
    pub lines: Vec<LayoutRect>,
    /// What is in its margins.
    pub labels: Vec<Label>,
}

/// A text on a sheet that is not of the document (`@page { @bottom-center { … } }`), in the
/// sheet's CSS pixels.
#[derive(Clone, Debug)]
pub struct Label {
    /// Of [`Picture::texts`], after those of the list.
    pub text: usize,
    /// The number of each glyph and where it is.
    pub glyphs: Vec<(u32, f32, f32)>,
    pub color: ColorF,
}

/// A part of the document that is shown again.
#[derive(Clone, Copy, Debug)]
pub struct Again {
    pub part: LayoutRect,
    /// How far down the sheet's area.
    pub at: f32,
}

/// What one document draws.
pub struct Picture {
    pub list: BuiltDisplayList,
    pub pipeline: PipelineId,
    /// Of every text in the list, in its order.
    pub texts: Vec<Text>,
    pub fonts: Vec<Font>,
    pub images: HashMap<ImageKey, Image>,
    /// Shapes the list clips by as pictures.
    pub masks: HashMap<ImageKey, Mask>,
    /// The colour of the canvas: of the whole sheet, to its edges.
    pub canvas: Option<ColorF>,
    /// How far boxes that scroll are scrolled.
    pub scrolled: HashMap<ExternalScrollId, LayoutVector2D>,
    pub links: Vec<Link>,
    /// Places in the document that its links lead to.
    pub places: HashMap<usize, (SpatialId, LayoutPoint)>,
    /// The documents of its frames.
    pub frames: HashMap<PipelineId, Picture>,
    /// Those of other sites, which come from other threads.
    pub awaited: Vec<(PipelineId, Receiver<Picture>)>,
}

impl Picture {
    /// Has the frames that are awaited, those that come in time.
    fn wait_for_frames(&mut self, until: Instant) {
        for (id, frame) in std::mem::take(&mut self.awaited) {
            if let Ok(frame) = frame.recv_timeout(until.saturating_duration_since(Instant::now())) {
                self.frames.insert(id, frame);
            }
        }
        for frame in self.frames.values_mut() {
            frame.wait_for_frames(until);
        }
    }
}

/// The characters behind the glyphs of a text.
pub struct Text {
    pub font: usize,
    pub size: f32,
    pub text: String,
    /// For each glyph, its part of `text`.
    pub parts: Vec<Range<usize>>,
}

pub struct Font {
    pub data: Arc<dyn AsRef<[u8]> + Send + Sync>,
    pub index: u32,
    pub variations: Vec<([u8; 4], f32)>,
    /// Made bold or slanted, as the font has no such face.
    pub bold: bool,
    pub slanted: bool,
}

pub struct Pixels {
    pub width: u32,
    pub height: u32,
    /// Four bytes a pixel, the colours multiplied by the opacity.
    pub data: Vec<u8>,
    /// Blue first.
    pub bgra: bool,
}

pub enum Image {
    /// Pixels, had when they are drawn, and the file they came from if it is known.
    Raster { pixels: Box<dyn Fn() -> Option<Pixels> + Send>, file: Option<Arc<Vec<u8>>> },
    /// Shapes, to be as sharp as the paper lets them.
    Vector {
        tree: Arc<usvg::Tree>,
        /// From the tree's space to that of the picture, of this size.
        transform: [f32; 6],
        size: (f32, f32),
        /// Whether the tree is all of it.
        is_whole: bool,
        /// Its pixels, so many times as fine, for what a PDF has no word for.
        pixels: Box<dyn Fn(f32) -> Option<Pixels> + Send>,
    },
}

pub struct Mask {
    /// The corners, from the mask's top left.
    pub corners: Vec<(f32, f32)>,
    pub evenodd: bool,
}

pub struct Link {
    pub space: SpatialId,
    pub rect: LayoutRect,
    pub to: LinkTo,
}

#[derive(Clone, Debug)]
pub enum LinkTo {
    Address(String),
    /// A place of [`Picture::places`].
    Place(usize),
}

/// How long the frames of other sites are waited for.
const WAIT_FOR_FRAMES: Duration = Duration::from_secs(5);

/// The document as a PDF file.
pub fn write(document: &mut Document) -> Result<Vec<u8>, String> {
    document.picture.wait_for_frames(Instant::now() + WAIT_FOR_FRAMES);
    // (A font or a picture that the PDF library cannot take must not end the browser.)
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| draw::write(document))).unwrap_or_else(|_| Err("the PDF could not be written".into()))
}
