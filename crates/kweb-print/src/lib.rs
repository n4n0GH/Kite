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
mod carried;
pub mod cuts;
mod draw;
mod frames;
mod list;
mod shadow;
mod shapes;
mod svg;

use std::collections::HashMap;
use std::ops::Range;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use kweb_bridge::{role, Bytes, Known, Question, Role, Word};

pub use frames::{give_frame, want_frame, wanted_frame, FrameNumber, FrameWanted};
use serde::{Deserialize, Serialize};
use webrender_api::units::{LayoutPoint, LayoutRect, LayoutVector2D};
use webrender_api::{BuiltDisplayList, ColorF, ExternalScrollId, ImageKey, PipelineId, SpatialId};

/// What is asked for. Lengths are CSS pixels (1/96 inch).
#[derive(Clone, Debug, Deserialize, Serialize)]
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
    /// The sheets that are wanted, from and to, counted from 1; none given: all.
    #[serde(default)]
    pub pages: Vec<(usize, usize)>,
}

impl Settings {
    fn wants(&self, sheet: usize) -> bool {
        self.pages.is_empty() || self.pages.iter().any(|(from, to)| (*from..=*to).contains(&sheet))
    }
}

fn yes() -> bool {
    true
}

type Written = Result<Vec<u8>, String>;

pub struct Job {
    pub settings: Settings,
    pub done: Done,
}

/// Where a job's file goes. Dropped without one, its receiver finds that out.
#[derive(Clone)]
pub struct Done(Where);

#[derive(Clone)]
enum Where {
    Here(Sender<Written>),
    /// To Kite, from the page's process.
    There(std::sync::Arc<Away>),
}

struct Away {
    job: u64,
    sent: std::sync::atomic::AtomicBool,
}

impl Done {
    pub fn send(&self, written: Written) {
        match &self.0 {
            Where::Here(done) => {
                let _ = done.send(written);
            }
            Where::There(away) => {
                away.sent.store(true, Ordering::Relaxed);
                WRITTEN.tell((away.job, Some(written.map(Bytes))));
            }
        }
    }
}

impl Drop for Away {
    fn drop(&mut self) {
        if !self.sent.load(Ordering::Relaxed) {
            WRITTEN.tell((self.job, None));
        }
    }
}

/// What a page process has of this.
pub fn known(known: &mut Known) {
    known.heard.push(&TAKE);
    known.heard.push(&WRITTEN);
    known.heard.push(&carried::WRITE);
    frames::known(known);
}

/// The jobs that page processes have: each with the process.
static GIVEN: Mutex<Vec<(u64, u64, Sender<Written>)>> = Mutex::new(Vec::new());

static TAKE: Question<u64, Option<Settings>> = Question::with("print job", |id| {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| kweb_bridge::on_gone(|gone| GIVEN.lock().unwrap_or_else(|e| e.into_inner()).retain(|(_, process, _)| *process != gone)));
    let job = take_here(id)?;
    let (process, _) = kweb_bridge::caller()?;
    GIVEN.lock().unwrap_or_else(|e| e.into_inner()).push((id, process, job.1));
    Some(job.0)
});
static WRITTEN: Word<(u64, Option<Result<Bytes, String>>)> = Word::with("printed", |(id, written)| {
    if let (Some(done), Some(written)) = (given(id), written) {
        let _ = done.send(written.map(|bytes| bytes.0));
    }
});

/// Where the file of a job goes that the page process now heard was given.
fn given(id: u64) -> Option<Sender<Written>> {
    let process = kweb_bridge::caller().map(|(process, _)| process);
    let mut given = GIVEN.lock().unwrap_or_else(|e| e.into_inner());
    let at = given.iter().position(|(job, of, _)| *job == id && Some(*of) == process)?;
    Some(given.swap_remove(at).2)
}

static JOBS: Mutex<Vec<(u64, (Settings, Sender<Written>))>> = Mutex::new(Vec::new());

/// A new job: its number, and where its file comes out.
pub fn add(settings: Settings) -> (u64, Receiver<Result<Vec<u8>, String>>) {
    // (Whoever knows it can write the file: only the page that is told to.)
    let id = kweb_bridge::secret_number();
    let (done, file) = channel();
    JOBS.lock().unwrap_or_else(|e| e.into_inner()).push((id, (settings, done)));
    (id, file)
}

/// The job of this number, once: dropped without a file, its receiver finds that out.
pub fn take(id: u64) -> Option<Job> {
    if role() == Role::Page {
        let settings = TAKE.ask(id).flatten()?;
        return Some(Job { settings, done: Done(Where::There(std::sync::Arc::new(Away { job: id, sent: false.into() }))) });
    }
    take_here(id).map(|(settings, done)| Job { settings, done: Done(Where::Here(done)) })
}

fn take_here(id: u64) -> Option<(Settings, Sender<Written>)> {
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
#[derive(Clone, Debug, Deserialize, Serialize)]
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
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Label {
    /// Of [`Picture::texts`], after those of the list.
    pub text: usize,
    /// The number of each glyph and where it is.
    pub glyphs: Vec<(u32, f32, f32)>,
    pub color: ColorF,
}

/// A part of the document that is shown again.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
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
    pub awaited: Vec<(PipelineId, FrameNumber)>,
}

impl Picture {
    /// Has the frames that are awaited, those that come in time.
    fn wait_for_frames(&mut self, until: Instant) {
        for (id, frame) in std::mem::take(&mut self.awaited) {
            if let Some(frame) = frames::wait_for(frame, until) {
                self.frames.insert(id, frame);
            }
        }
        for frame in self.frames.values_mut() {
            frame.wait_for_frames(until);
        }
    }
}

/// The characters behind the glyphs of a text.
#[derive(Deserialize, Serialize)]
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

#[derive(Deserialize, Serialize)]
pub struct Mask {
    /// The corners, from the mask's top left.
    pub corners: Vec<(f32, f32)>,
    pub evenodd: bool,
}

#[derive(Deserialize, Serialize)]
pub struct Link {
    pub space: SpatialId,
    pub rect: LayoutRect,
    pub to: LinkTo,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub enum LinkTo {
    Address(String),
    /// A place of [`Picture::places`].
    Place(usize),
}

/// How long the frames of other sites are waited for.
const WAIT_FOR_FRAMES: Duration = Duration::from_secs(5);

/// Writes the document for a job. (It takes a while.) Always in Kite's process, where the
/// frames of other sites are too: none of the pages' processes sees what is in them.
pub fn write_for(job: Job, mut document: Document) {
    let mut sheet = 0;
    document.sheets.retain(|_| {
        sheet += 1;
        job.settings.wants(sheet)
    });
    match &job.done.0 {
        Where::There(away) => {
            let id = away.job;
            if carried::WRITE.ask((id, carried::Document::of(document))).is_some() {
                away.sent.store(true, Ordering::Relaxed);
            }
        }
        Where::Here(_) => job.done.send(write(&mut document)),
    }
}

/// The stack a document is written on: it goes as deep as the page's groups are in one another.
/// (Only what is used of it takes memory.)
const STACK: usize = 256 * 1024 * 1024;

/// The document as a PDF file.
fn write(document: &mut Document) -> Result<Vec<u8>, String> {
    document.picture.wait_for_frames(Instant::now() + WAIT_FOR_FRAMES);
    // (A font or a picture that the PDF library cannot take must not end the browser.)
    // (`move`: a document may go to another thread, but not be seen from two.)
    let write = move || std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| draw::write(document))).ok();
    let written = std::thread::scope(|scope| {
        let thread = std::thread::Builder::new().name("kweb-print".into()).stack_size(STACK).spawn_scoped(scope, write);
        thread.ok().and_then(|thread| thread.join().ok()).flatten()
    });
    written.unwrap_or_else(|| Err("the PDF could not be written".into()))
}
