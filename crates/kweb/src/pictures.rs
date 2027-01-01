//! Pictures and fonts that pages brought along, opened for the program's own windows: the
//! developer tools, and Copy Image. What reads such a file reads what a stranger wrote, and
//! Kite's process has all that is the user's: so each is opened in a process of its own, in the
//! sandbox (where a page's own are opened too, in the page's process). It is given the file, gives
//! back pixels, and ends.

use std::ffi::OsString;
use std::io::{Read, Write};
use std::net::Shutdown;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use resvg::tiny_skia::{FilterQuality, IntSize, Pixmap, PixmapPaint, Transform};
use resvg::usvg::{self, fontdb};
use serde::{Deserialize, Serialize};

/// What was made of a file.
#[derive(Debug, PartialEq)]
pub struct Drawn {
    /// How large the picture is by itself.
    pub natural: (u32, u32),
    /// How large it is here.
    pub width: u32,
    pub height: u32,
    /// RGBA, multiplied by the alpha.
    pub pixels: Vec<u8>,
}

/// What a font is to be shown with.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Sample {
    /// The first of these that the font has characters for is drawn, with those it has; if it
    /// has none of any (icons), some of its own.
    pub texts: Vec<String>,
    /// In pixels.
    pub size: f32,
    /// How a variable font is set: its axes by their tags.
    pub variations: Vec<(String, f32)>,
    /// Red, green and blue.
    pub color: [u8; 3],
    /// How many pixels wide it is at most.
    pub widest: u32,
}

#[derive(Debug, Serialize, Deserialize)]
enum Ask {
    Picture { most: u32, fonts: SystemFonts },
    Font(Sample),
}

/// For what is written in a drawing.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct SystemFonts {
    folders: Vec<PathBuf>,
    /// What `serif`, `sans-serif`, `cursive`, `fantasy` and `monospace` are, in small letters.
    generic: [String; 5],
}

impl SystemFonts {
    fn known() -> SystemFonts {
        static KNOWN: OnceLock<SystemFonts> = OnceLock::new();
        let look = || SystemFonts {
            folders: servo::system_font_folders().into_iter().filter(|folder| folder.to_str().is_some()).collect(),
            generic: fonts::generic_families(),
        };
        KNOWN.get_or_init(look).clone()
    }
}

/// The picture in this file (its first, if it moves), of every kind that pages can show. One
/// with a side longer than `most` may come smaller, but for a raster picture not below `most`.
/// None if it is none. Waits for it: not for the thread that has the windows.
pub fn picture(bytes: &[u8], most: u32) -> Option<Drawn> {
    ask(&Ask::Picture { most, fonts: SystemFonts::known() }, bytes)
}

/// A few words in the font in this file, on nothing, as large as they come out (but for
/// `widest`). None if it is no font that pages could use. Waits, as [`picture`] does.
pub fn font_sample(font: &[u8], sample: &Sample) -> Option<Drawn> {
    ask(&Ask::Font(sample.clone()), font)
}

// ---- Kite's side ----

/// How long one may take, from its start.
const PATIENCE: Duration = Duration::from_secs(20);
/// How many there are at once.
const MOST_AT_ONCE: usize = 3;
/// The most pixels one may give back: those of a picture 16384 wide and high.
const MOST_PIXELS: u64 = 1 << 28;

/// One of the [`MOST_AT_ONCE`] there may be.
struct Turn;

static TAKEN: Mutex<usize> = Mutex::new(0);
static FREE: Condvar = Condvar::new();

impl Turn {
    fn wait() -> Turn {
        let taken = TAKEN.lock().unwrap_or_else(|error| error.into_inner());
        let mut taken = FREE.wait_while(taken, |taken| *taken >= MOST_AT_ONCE).unwrap_or_else(|error| error.into_inner());
        *taken += 1;
        Turn
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        *TAKEN.lock().unwrap_or_else(|error| error.into_inner()) -= 1;
        FREE.notify_one();
    }
}

/// It has given its answer, or isn't waited for any more.
struct Process(Child);

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn ask(ask: &Ask, bytes: &[u8]) -> Option<Drawn> {
    let _turn = Turn::wait();
    let answer = start(ask).and_then(|(_process, mut wire)| {
        wire.write_all(bytes)?;
        wire.stream.shutdown(Shutdown::Write)?;
        answer(&mut wire)
    });
    answer.inspect_err(|error| log::debug!("A picture or font could not be opened: {error}")).ok()
}

fn start(ask: &Ask) -> std::io::Result<(Process, Wire)> {
    let (ours, theirs) = UnixStream::pair()?;
    let theirs = OwnedFd::from(theirs);
    let mut command = kweb_bridge::this_program("kite-picture");
    command.arg("--picture-process");
    kweb_bridge::talk::hand_to(&mut command, &theirs);
    command.args(crate::page_sandbox::picture_arguments());
    let process = Process(command.spawn()?);
    // (Only the new process holds that end now, so that its end is noticed.)
    drop(theirs);
    let mut wire = Wire { stream: ours, until: Instant::now() + PATIENCE };
    let ask = serde_json::to_vec(ask)?;
    wire.write_all(&(ask.len() as u32).to_le_bytes())?;
    wire.write_all(&ask)?;
    Ok((process, wire))
}

/// The pixels, if that is what they can be. (Whoever wrote the file may be speaking here.)
fn answer(from: &mut impl Read) -> std::io::Result<Drawn> {
    let mut head = [0; 16];
    from.read_exact(&mut head)?;
    let [natural_width, natural_height, width, height] = numbers(head);
    let longest = i32::MAX as u32;
    let pixels = u64::from(width) * u64::from(height);
    if [natural_width, natural_height].iter().any(|side| *side == 0 || *side > longest) || pixels == 0 || pixels > MOST_PIXELS {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    let mut all = Vec::new();
    from.take(pixels * 4).read_to_end(&mut all)?;
    if all.len() as u64 != pixels * 4 {
        return Err(std::io::ErrorKind::UnexpectedEof.into());
    }
    Ok(Drawn { natural: (natural_width, natural_height), width, height, pixels: all })
}

fn numbers(head: [u8; 16]) -> [u32; 4] {
    std::array::from_fn(|at| u32::from_le_bytes(std::array::from_fn(|byte| head[at * 4 + byte])))
}

/// To the process, until its time is over.
struct Wire {
    stream: UnixStream,
    until: Instant,
}

impl Wire {
    fn left(&self) -> std::io::Result<Option<Duration>> {
        let left = self.until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(std::io::ErrorKind::TimedOut.into());
        }
        Ok(Some(left))
    }
}

impl Read for Wire {
    fn read(&mut self, to: &mut [u8]) -> std::io::Result<usize> {
        self.stream.set_read_timeout(self.left()?)?;
        self.stream.read(to)
    }
}

impl Write for Wire {
    fn write(&mut self, from: &[u8]) -> std::io::Result<usize> {
        self.stream.set_write_timeout(self.left()?)?;
        self.stream.write(from)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

// ---- the process ----

/// Is one: for `page_process::be_one_if_asked`.
pub(crate) fn be_one(mut arguments: impl Iterator<Item = OsString>) -> ! {
    use crate::page_process::{end, limit, limit_memory};
    let Some(door) = arguments.next().and_then(|door| kweb_bridge::door_given(door.to_str()?)) else {
        eprintln!("kweb: a picture process needs to be told whose it is");
        end(2);
    };
    limit_memory(3 << 30);
    limit(libc::RLIMIT_CPU, PATIENCE.as_secs());
    // (A file it breaks at is nothing to report: 1 is what the system takes for "no core",
    // also where a program is there to take them.)
    limit(libc::RLIMIT_CORE, 1);
    std::panic::set_hook(Box::new(|_| {}));
    if let Err(error) = crate::page_sandbox::enter(arguments) {
        eprintln!("kweb: a picture process has no sandbox: {error}");
    }
    let mut door = UnixStream::from(door);
    let drawn = heard(&mut door).ok().and_then(|(ask, bytes)| {
        std::panic::catch_unwind(|| match ask {
            Ask::Picture { most, fonts } => open_picture(&bytes, most, &fonts),
            Ask::Font(sample) => draw_sample(&bytes, &sample),
        })
        .ok()?
    });
    let said = drawn.is_some_and(|drawn| {
        let head = [drawn.natural.0, drawn.natural.1, drawn.width, drawn.height].map(u32::to_le_bytes);
        door.write_all(head.as_flattened()).and_then(|()| door.write_all(&drawn.pixels)).is_ok()
    });
    end(if said { 0 } else { 1 })
}

fn heard(door: &mut impl Read) -> std::io::Result<(Ask, Vec<u8>)> {
    let mut length = [0; 4];
    door.read_exact(&mut length)?;
    let mut ask = vec![0; u32::from_le_bytes(length) as usize];
    door.read_exact(&mut ask)?;
    let mut bytes = Vec::new();
    door.read_to_end(&mut bytes)?;
    Ok((serde_json::from_slice(&ask)?, bytes))
}

fn open_picture(bytes: &[u8], most: u32, fonts: &SystemFonts) -> Option<Drawn> {
    if let Some((width, height, pixels)) = crate::decode_picture(bytes) {
        return made_smaller(Drawn { natural: (width, height), width, height, pixels }, most);
    }
    // (Which takes a while, and few drawings have any text. One that isn't in UTF-8 may.)
    let has_text = bytes.windows(4).any(|part| part == b"text") || matches!(bytes, [0xff, 0xfe, ..] | [0xfe, 0xff, ..]);
    let fonts = if has_text { load(fonts) } else { fontdb::Database::new() };
    let drawn = net::image_cache::draw_svg(bytes, fonts, most)?;
    Some(Drawn { natural: drawn.natural, width: drawn.size.0, height: drawn.size.1, pixels: drawn.pixels })
}

/// Halved until it is less than twice as long as `most`: so the last step, to the size it is
/// shown in, is one that looks well, and there isn't much to hand over.
fn made_smaller(drawn: Drawn, most: u32) -> Option<Drawn> {
    let (mut width, mut height, mut pixels) = (drawn.width, drawn.height, drawn.pixels);
    while u64::from(width.max(height)) >= u64::from(most.max(1)) * 2 {
        let whole = Pixmap::from_vec(pixels, IntSize::from_wh(width, height)?)?;
        let mut half = Pixmap::new((width / 2).max(1), (height / 2).max(1))?;
        // (Each of its pixels lies in the middle of four.)
        let scale = Transform::from_scale(half.width() as f32 / width as f32, half.height() as f32 / height as f32);
        let paint = PixmapPaint { quality: FilterQuality::Bilinear, ..Default::default() };
        half.draw_pixmap(0, 0, whole.as_ref(), &paint, scale, None);
        (width, height, pixels) = (half.width(), half.height(), half.take());
    }
    Some(Drawn { natural: drawn.natural, width, height, pixels })
}

fn load(system: &SystemFonts) -> fontdb::Database {
    let mut fonts = fontdb::Database::new();
    // (Each is read with all that is in it.)
    let is_in_another = |folder: &Path| system.folders.iter().any(|other| other != folder && folder.starts_with(other));
    for folder in system.folders.iter().filter(|folder| !is_in_another(folder)) {
        fonts.load_fonts_dir(folder);
    }
    let all = || fonts.faces().flat_map(|face| &face.families).map(|(family, _)| family);
    let named = |name: &String| all().find(|family| family.to_lowercase() == *name).or_else(|| all().next()).cloned().unwrap_or_default();
    let [serif, sans, cursive, fantasy, mono] = system.generic.each_ref().map(named);
    fonts.set_serif_family(serif);
    fonts.set_sans_serif_family(sans);
    fonts.set_cursive_family(cursive);
    fonts.set_fantasy_family(fantasy);
    fonts.set_monospace_family(mono);
    fonts
}

fn draw_sample(font: &[u8], sample: &Sample) -> Option<Drawn> {
    // (Checked and written anew first, as the engine does with every font of a page's: this also
    // unpacks a WOFF.)
    let font = fontsan::process(font).ok()?;
    let mut fonts = fontdb::Database::new();
    let id = *fonts.load_font_source(fontdb::Source::Binary(Arc::new(font))).first()?;
    let text = fonts.with_face_data(id, |data, index| what_it_can_show(data, index, &sample.texts))??;
    let options = usvg::Options {
        fontdb: Arc::new(fonts),
        font_resolver: usvg::FontResolver { select_font: Box::new(move |_, _| Some(id)), select_fallback: Box::new(|_, _, _| None) },
        ..Default::default()
    };
    let tree = usvg::Tree::from_str(&as_drawing(&text, sample), &options).ok()?;
    // (Its first line stands at 0: as much room above and below as most fonts take, and more
    // for one that is taller.)
    let ink = tree.root().abs_bounding_box()?;
    let size = sample.size.max(1.0);
    let (left, top) = (ink.left().min(0.0).max(-size).floor(), ink.top().min(size * -0.95).max(size * -2.0).floor());
    let width = (ink.right() - left).ceil().clamp(1.0, sample.widest.max(1) as f32) as u32;
    let height = (ink.bottom().max(size * 0.3).min(size) - top).ceil().max(1.0) as u32;
    let mut pixmap = Pixmap::new(width, height)?;
    resvg::render(&tree, Transform::from_translate(-left, -top), &mut pixmap.as_mut());
    Some(Drawn { natural: (width, height), width, height, pixels: pixmap.take() })
}

/// The sample's text with the characters this font has.
fn what_it_can_show(font: &[u8], index: u32, texts: &[String]) -> Option<String> {
    use skrifa::MetadataProvider;
    let font = skrifa::FontRef::from_index(font, index).ok()?;
    let characters = font.charmap();
    let has = |character: char| characters.map(character).is_some_and(|glyph| glyph != skrifa::GlyphId::NOTDEF);
    let with_what_it_has = |text: &String| {
        let text: String = text.chars().filter(|character| *character == ' ' || (!character.is_control() && has(*character))).collect();
        Some(text.trim().to_owned()).filter(|text| !text.is_empty())
    };
    texts.iter().find_map(with_what_it_has).or_else(|| {
        let its_own = characters
            .mappings()
            .filter_map(|(character, _)| char::from_u32(character))
            .filter(|character| !character.is_control() && !character.is_whitespace());
        let some: Vec<String> = its_own.take(16).map(String::from).collect();
        (!some.is_empty()).then(|| some.join(" "))
    })
}

fn as_drawing(text: &str, sample: &Sample) -> String {
    let is_tag = |tag: &String| tag.len() == 4 && tag.bytes().all(|byte| byte.is_ascii_alphanumeric());
    let variations: Vec<String> = sample.variations.iter().filter(|(tag, _)| is_tag(tag)).map(|(tag, value)| format!("'{tag}' {value}")).collect();
    let variations = if variations.is_empty() { String::new() } else { format!(" font-variation-settings=\"{}\"", variations.join(", ")) };
    let mut escaped = String::new();
    for character in text.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            // (Not for XML.)
            '\0'..='\u{1f}' | '\u{fffe}' | '\u{ffff}' => {}
            other => escaped.push(other),
        }
    }
    let [red, green, blue] = sample.color;
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"10\"><text font-size=\"{}\" fill=\"#{red:02x}{green:02x}{blue:02x}\"{variations}>{escaped}</text></svg>",
        sample.size.clamp(1.0, 400.0)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(head: [u32; 4], pixels: usize) -> std::io::Result<Drawn> {
        let mut all = head.map(u32::to_le_bytes).as_flattened().to_vec();
        all.resize(16 + pixels, 7);
        answer(&mut all.as_slice())
    }

    #[test]
    fn an_answer_is_pixels_or_nothing() {
        let drawn = said([40, 20, 2, 1], 8).unwrap();
        assert_eq!((drawn.natural, drawn.width, drawn.height, drawn.pixels), ((40, 20), 2, 1, vec![7; 8]));
        // (What comes after them is not looked at.)
        assert_eq!(said([40, 20, 2, 1], 50).unwrap().pixels.len(), 8);
        for (head, pixels) in [([40, 20, 2, 1], 7), ([40, 20, 0, 1], 8), ([0, 20, 2, 1], 8), ([40, u32::MAX, 2, 1], 8), ([1, 1, u32::MAX, u32::MAX], 8)] {
            assert!(said(head, pixels).is_err(), "{head:?}");
        }
        assert!(answer(&mut [1, 0, 0].as_slice()).is_err());
    }

    #[test]
    fn what_is_asked_arrives() {
        let ask = serde_json::to_vec(&Ask::Font(Sample { texts: vec!["ä".into()], variations: vec![("wght".into(), 350.5)], ..Default::default() })).unwrap();
        let all = [&(ask.len() as u32).to_le_bytes(), ask.as_slice(), b"the font"].concat();
        let (Ask::Font(sample), bytes) = heard(&mut all.as_slice()).unwrap() else { panic!() };
        assert_eq!((sample.texts, sample.variations, bytes), (vec!["ä".to_owned()], vec![("wght".to_owned(), 350.5)], b"the font".to_vec()));
    }

    #[test]
    fn a_large_picture_is_halved() {
        let drawn = |width: u32, height: u32| Drawn { natural: (width, height), width, height, pixels: [200, 100, 0, 255].repeat((width * height) as usize) };
        let small = made_smaller(drawn(1000, 7), 100).unwrap();
        assert_eq!((small.natural, small.width, small.height), ((1000, 7), 125, 1));
        assert_eq!(small.pixels[240..244], [200, 100, 0, 255]);
        assert_eq!(made_smaller(drawn(199, 3), 100), Some(drawn(199, 3)));
        assert_eq!(made_smaller(drawn(30, 30), u32::MAX), Some(drawn(30, 30)));
    }

    #[test]
    fn a_drawing_is_drawn_by_itself() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="300" height="100"><rect width="300" height="100" fill="#0000ff"/></svg>"##;
        let drawn = open_picture(svg, 150, &SystemFonts::default()).unwrap();
        assert_eq!((drawn.natural, drawn.width, drawn.height, &drawn.pixels[..4]), ((300, 100), 150, 50, &[0, 0, 255, 255][..]));
        assert_eq!(open_picture(b"<html>no picture</html>", 150, &SystemFonts::default()), None);
        assert_eq!(open_picture(b"", 150, &SystemFonts::default()), None);
    }

    #[test]
    fn a_sample_says_nothing_but_its_text() {
        let sample = Sample { size: 20.0, color: [255, 0, 16], variations: vec![("wght".into(), 350.0), ("\"/>".into(), 1.0)], ..Default::default() };
        let svg = as_drawing("</text><image href='x'/>&\u{1}", &sample);
        assert!(svg.contains(r##"fill="#ff0010" font-variation-settings="'wght' 350">&lt;/text&gt;&lt;image href='x'/&gt;&amp;</text>"##), "{svg}");
        assert!(draw_sample(b"no font", &sample).is_none());
    }
}
