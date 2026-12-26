//! A picture as a `VideoFrame` holds it: planes of samples, whoever's memory they are in.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

/// The pixel formats that WebCodecs names.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum PixelFormat {
    I420,
    I420P10,
    I420P12,
    I420A,
    I420AP10,
    I420AP12,
    I422,
    I422P10,
    I422P12,
    I422A,
    I422AP10,
    I422AP12,
    I444,
    I444P10,
    I444P12,
    I444A,
    I444AP10,
    I444AP12,
    Nv12,
    Rgba,
    Rgbx,
    Bgra,
    Bgrx,
}

impl PixelFormat {
    pub fn name(self) -> &'static str {
        use PixelFormat::*;
        match self {
            I420 => "I420",
            I420P10 => "I420P10",
            I420P12 => "I420P12",
            I420A => "I420A",
            I420AP10 => "I420AP10",
            I420AP12 => "I420AP12",
            I422 => "I422",
            I422P10 => "I422P10",
            I422P12 => "I422P12",
            I422A => "I422A",
            I422AP10 => "I422AP10",
            I422AP12 => "I422AP12",
            I444 => "I444",
            I444P10 => "I444P10",
            I444P12 => "I444P12",
            I444A => "I444A",
            I444AP10 => "I444AP10",
            I444AP12 => "I444AP12",
            Nv12 => "NV12",
            Rgba => "RGBA",
            Rgbx => "RGBX",
            Bgra => "BGRA",
            Bgrx => "BGRX",
        }
    }

    pub fn is_rgb(self) -> bool {
        matches!(self, Self::Rgba | Self::Rgbx | Self::Bgra | Self::Bgrx)
    }

    /// Bits of a sample.
    pub fn depth(self) -> u32 {
        use PixelFormat::*;
        match self {
            I420P10 | I420AP10 | I422P10 | I422AP10 | I444P10 | I444AP10 => 10,
            I420P12 | I420AP12 | I422P12 | I422AP12 | I444P12 | I444AP12 => 12,
            _ => 8,
        }
    }

    pub fn has_alpha(self) -> bool {
        use PixelFormat::*;
        matches!(self, I420A | I420AP10 | I420AP12 | I422A | I422AP10 | I422AP12 | I444A | I444AP10 | I444AP12 | Rgba | Bgra)
    }

    /// How many pixels a sample of U and V stands for, each way.
    fn chroma(self) -> (u32, u32) {
        use PixelFormat::*;
        match self {
            I420 | I420P10 | I420P12 | I420A | I420AP10 | I420AP12 | Nv12 => (2, 2),
            I422 | I422P10 | I422P12 | I422A | I422AP10 | I422AP12 => (2, 1),
            _ => (1, 1),
        }
    }

    /// The planes: each one's name, how many pixels a sample stands for each way, and a sample's bytes.
    pub fn planes(self) -> &'static [PlaneShape] {
        const fn shape(name: &'static str, across: u32, down: u32, bytes: u32) -> PlaneShape {
            PlaneShape { name, across, down, bytes }
        }
        macro_rules! yuv {
            ($across:expr, $down:expr, $bytes:expr) => {
                const { &[shape("Y", 1, 1, $bytes), shape("U", $across, $down, $bytes), shape("V", $across, $down, $bytes)] }
            };
        }
        macro_rules! yuva {
            ($across:expr, $down:expr, $bytes:expr) => {
                const { &[shape("Y", 1, 1, $bytes), shape("U", $across, $down, $bytes), shape("V", $across, $down, $bytes), shape("A", 1, 1, $bytes)] }
            };
        }
        use PixelFormat::*;
        match self {
            I420 => yuv!(2, 2, 1),
            I420P10 | I420P12 => yuv!(2, 2, 2),
            I420A => yuva!(2, 2, 1),
            I420AP10 | I420AP12 => yuva!(2, 2, 2),
            I422 => yuv!(2, 1, 1),
            I422P10 | I422P12 => yuv!(2, 1, 2),
            I422A => yuva!(2, 1, 1),
            I422AP10 | I422AP12 => yuva!(2, 1, 2),
            I444 => yuv!(1, 1, 1),
            I444P10 | I444P12 => yuv!(1, 1, 2),
            I444A => yuva!(1, 1, 1),
            I444AP10 | I444AP12 => yuva!(1, 1, 2),
            Nv12 => const { &[shape("Y", 1, 1, 1), shape("UV", 2, 2, 2)] },
            Rgba | Rgbx | Bgra | Bgrx => const { &[shape("RGBA", 1, 1, 4)] },
        }
    }

    /// The same without its alpha, whose plane is then not looked at.
    pub fn opaque(self) -> Self {
        use PixelFormat::*;
        match self {
            I420A => I420,
            I420AP10 => I420P10,
            I420AP12 => I420P12,
            I422A => I422,
            I422AP10 => I422P10,
            I422AP12 => I422P12,
            I444A => I444,
            I444AP10 => I444P10,
            I444AP12 => I444P12,
            Rgba => Rgbx,
            Bgra => Bgrx,
            other => other,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct PlaneShape {
    pub name: &'static str,
    /// How many pixels of the picture a sample is wide, and high.
    pub across: u32,
    pub down: u32,
    pub bytes: u32,
}

impl PlaneShape {
    /// The bytes of a row of `width` pixels.
    pub fn row(&self, width: u32) -> usize {
        width.div_ceil(self.across) as usize * self.bytes as usize
    }

    pub fn rows(&self, height: u32) -> usize {
        height.div_ceil(self.down) as usize
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Primaries {
    Bt709,
    Bt470bg,
    Smpte170m,
    Bt2020,
    Smpte432,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Transfer {
    Bt709,
    Smpte170m,
    Srgb,
    Linear,
    Pq,
    Hlg,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Matrix {
    Rgb,
    Bt709,
    Bt470bg,
    Smpte170m,
    Bt2020,
}

/// What a picture's numbers mean, as far as it is known.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ColorSpace {
    pub primaries: Option<Primaries>,
    pub transfer: Option<Transfer>,
    pub matrix: Option<Matrix>,
    pub full_range: Option<bool>,
}

impl ColorSpace {
    pub const BT709: Self = Self { primaries: Some(Primaries::Bt709), transfer: Some(Transfer::Bt709), matrix: Some(Matrix::Bt709), full_range: Some(false) };
    pub const SRGB: Self = Self { primaries: Some(Primaries::Bt709), transfer: Some(Transfer::Srgb), matrix: Some(Matrix::Rgb), full_range: Some(true) };
    pub const DISPLAY_P3: Self =
        Self { primaries: Some(Primaries::Smpte432), transfer: Some(Transfer::Srgb), matrix: Some(Matrix::Rgb), full_range: Some(true) };
}

/// Where the samples are. Each plane is a run of rows, `strides` apart.
pub trait Store: Send + Sync {
    fn plane(&self, index: usize) -> &[u8];

    /// What it keeps in memory, where that may be more than the samples are.
    fn bytes(&self) -> usize {
        0
    }
}

/// Planes in one run of bytes, each from its own place in it.
pub struct Packed {
    pub bytes: Vec<u8>,
    pub offsets: [usize; 4],
}

impl Store for Packed {
    fn plane(&self, index: usize) -> &[u8] {
        self.bytes.get(self.offsets[index]..).unwrap_or_default()
    }

    fn bytes(&self) -> usize {
        self.bytes.capacity()
    }
}

/// Planes that are a buffer each (what a `<video>` holds).
pub struct Apart(pub Vec<Arc<Vec<u8>>>);

impl Store for Apart {
    fn plane(&self, index: usize) -> &[u8] {
        self.0.get(index).map(|plane| plane.as_slice()).unwrap_or_default()
    }
}

/// A rectangle of a picture's pixels.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Area {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl Area {
    pub fn whole(width: u32, height: u32) -> Self {
        Self { x: 0, y: 0, width, height }
    }
}

/// Where a plane is written to.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Layout {
    pub offset: u32,
    pub stride: u32,
}

/// The samples of a frame. They don't change; frames share them.
pub struct Picture {
    format: PixelFormat,
    width: u32,
    height: u32,
    strides: [usize; 4],
    store: Box<dyn Store>,
    /// Colours that were multiplied by their alpha, as a canvas keeps them. (WebCodecs gives
    /// a canvas's frame to script like this, in every browser.)
    premultiplied: bool,
    bytes: usize,
}

impl std::fmt::Debug for Picture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Picture({} {}x{})", self.format.name(), self.width, self.height)
    }
}

/// The bytes of all pictures there are in this process.
static ALIVE: AtomicUsize = AtomicUsize::new(0);
/// Decoders that wait for pictures to go (`wait_for_room`).
static WAITING: AtomicUsize = AtomicUsize::new(0);
static ROOM: (Mutex<()>, Condvar) = (Mutex::new(()), Condvar::new());

/// The bytes of all pictures there are in this process.
pub fn alive() -> usize {
    ALIVE.load(Ordering::Relaxed)
}

/// How many bytes of pictures decoders fill before they wait for some to be closed: an
/// eighth of the machine's memory, from half a gigabyte to four. (A page may keep more that
/// it makes itself, as it may keep buffers.)
pub fn limit() -> usize {
    static LIMIT: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *LIMIT.get_or_init(|| {
        let of_test = std::env::var("KWEB_FRAME_LIMIT").ok().and_then(|megabytes| megabytes.parse::<usize>().ok());
        if let Some(megabytes) = of_test {
            return megabytes << 20;
        }
        let total = std::fs::read_to_string("/proc/meminfo").ok().and_then(|text| {
            let line = text.lines().find_map(|line| line.strip_prefix("MemTotal:"))?;
            line.split_whitespace().next()?.parse::<usize>().ok()
        });
        (total.unwrap_or(4 << 20) * 1024 / 8).clamp(512 << 20, 4 << 30)
    })
}

/// Waits up to `patience` for the pictures to be fewer than `limit`; whether they are.
pub fn wait_for_room(patience: Duration) -> bool {
    if alive() < limit() {
        return true;
    }
    WAITING.fetch_add(1, Ordering::SeqCst);
    let guard = ROOM.0.lock().unwrap_or_else(|e| e.into_inner());
    let room = ROOM.1.wait_timeout_while(guard, patience, |_| alive() >= limit()).map(|(_, timeout)| !timeout.timed_out());
    WAITING.fetch_sub(1, Ordering::SeqCst);
    room.unwrap_or(false)
}

impl Drop for Picture {
    fn drop(&mut self) {
        ALIVE.fetch_sub(self.bytes, Ordering::SeqCst);
        if WAITING.load(Ordering::SeqCst) > 0 {
            drop(ROOM.0.lock().unwrap_or_else(|e| e.into_inner()));
            ROOM.1.notify_all();
        }
    }
}

impl Picture {
    /// None where a plane is smaller than the format and the size need.
    pub fn new(format: PixelFormat, width: u32, height: u32, strides: [usize; 4], store: Box<dyn Store>, premultiplied: bool) -> Option<Self> {
        if width == 0 || height == 0 {
            return None;
        }
        let mut bytes = 0usize;
        for (index, shape) in format.planes().iter().enumerate() {
            let (row, rows, stride) = (shape.row(width), shape.rows(height), strides[index]);
            let needed = stride.checked_mul(rows - 1)?.checked_add(row)?;
            if stride < row || store.plane(index).len() < needed {
                return None;
            }
            bytes = bytes.saturating_add(stride.saturating_mul(rows));
        }
        let bytes = bytes.max(store.bytes());
        ALIVE.fetch_add(bytes, Ordering::SeqCst);
        Some(Self { format, width, height, strides, store, premultiplied, bytes })
    }

    /// A picture whose planes follow one another without gaps.
    pub fn packed(format: PixelFormat, width: u32, height: u32, bytes: Vec<u8>, premultiplied: bool) -> Option<Self> {
        let (mut offsets, mut strides, mut at) = ([0; 4], [0; 4], 0usize);
        for (index, shape) in format.planes().iter().enumerate() {
            (offsets[index], strides[index]) = (at, shape.row(width));
            at = at.checked_add(strides[index].checked_mul(shape.rows(height))?)?;
        }
        Self::new(format, width, height, strides, Box::new(Packed { bytes, offsets }), premultiplied)
    }

    pub fn format(&self) -> PixelFormat {
        self.format
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn premultiplied(&self) -> bool {
        self.premultiplied
    }

    /// What it takes of memory.
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    pub fn stride(&self, plane: usize) -> usize {
        self.strides[plane]
    }

    /// A plane's rows, the last of which may end where its pixels do.
    pub fn plane(&self, index: usize) -> &[u8] {
        self.store.plane(index)
    }

    /// `width` bytes of a row, from the byte `x` on.
    fn row(&self, plane: usize, y: usize, x: usize, width: usize) -> &[u8] {
        let start = y * self.strides[plane] + x;
        self.store.plane(plane).get(start..start + width).unwrap_or_default()
    }

    pub fn contains(&self, area: Area) -> bool {
        area.x.checked_add(area.width).is_some_and(|right| right <= self.width) && area.y.checked_add(area.height).is_some_and(|bottom| bottom <= self.height)
    }

    /// Copies the samples of `area` as they are, each plane to where `layouts` has it; as
    /// `format`, which is the picture's own or its opaque sibling. False where it doesn't fit.
    pub fn copy_to(&self, format: PixelFormat, area: Area, layouts: &[Layout], out: &mut [u8]) -> bool {
        let shapes = format.planes();
        if !self.contains(area) || layouts.len() != shapes.len() || shapes.len() > self.format.planes().len() {
            return false;
        }
        for (index, (shape, layout)) in shapes.iter().zip(layouts).enumerate() {
            let (width, left) = (shape.row(area.width), (area.x / shape.across * shape.bytes) as usize);
            let top = (area.y / shape.down) as usize;
            for y in 0..shape.rows(area.height) {
                let from = self.row(index, top + y, left, width);
                let start = layout.offset as usize + y * layout.stride as usize;
                match out.get_mut(start..start + width) {
                    Some(to) if from.len() == width => to.copy_from_slice(from),
                    _ => return false,
                }
                // (An opaque picture's fourth byte is nobody's: 255, as in Firefox.)
                if format.is_rgb() && !format.has_alpha() {
                    for pixel in out[start..start + width].chunks_exact_mut(4) {
                        pixel[3] = 255;
                    }
                }
            }
        }
        true
    }

    /// The pixels of `area` as four bytes each, blue first if `bgra`, in rows `stride` bytes
    /// apart. `space` says what YUV means; the colours stay in their own primaries. Alpha is
    /// 255 if the picture has none, or `opaque`. False where it doesn't fit.
    pub fn to_rgb(&self, area: Area, space: &ColorSpace, opaque: bool, bgra: bool, stride: usize, out: &mut [u8]) -> bool {
        let row_bytes = area.width as usize * 4;
        let fits = (area.height as usize).checked_sub(1).and_then(|rows| rows.checked_mul(stride)?.checked_add(row_bytes));
        if !self.contains(area) || area.width == 0 || stride < row_bytes || fits.is_none_or(|bytes| bytes > out.len()) {
            return false;
        }
        let opaque = opaque || !self.format.has_alpha();
        if self.format.is_rgb() {
            let swap = matches!(self.format, PixelFormat::Bgra | PixelFormat::Bgrx) != bgra;
            for y in 0..area.height as usize {
                let from = self.row(0, area.y as usize + y, area.x as usize * 4, row_bytes);
                let to = &mut out[y * stride..y * stride + row_bytes];
                match (swap, opaque) {
                    (false, false) => to.copy_from_slice(from),
                    (true, false) => rgb_row::<true, false>(from, to),
                    (false, true) => rgb_row::<false, true>(from, to),
                    (true, true) => rgb_row::<true, true>(from, to),
                }
            }
            return true;
        }
        let maths = Maths::new(self.format.depth(), space);
        let width = area.width as usize;
        let long = width.next_multiple_of(MANY);
        let mut rows = Rows { y: vec![0; long], u: vec![0; long], v: vec![0; long], a: vec![255; long], chroma: None };
        for line in 0..area.height {
            self.load(area, line, opaque, &mut rows);
            let to = &mut out[line as usize * stride..line as usize * stride + row_bytes];
            if bgra {
                maths.row::<true>(&rows, to);
            } else {
                maths.row::<false>(&rows, to);
            }
        }
        true
    }

    /// The samples of one row of `area`, one of each kind a pixel.
    fn load(&self, area: Area, line: u32, opaque: bool, rows: &mut Rows) {
        let deep = self.format.depth() > 8;
        let sample = if deep { 2 } else { 1 };
        let width = area.width as usize;
        let y = (area.y + line) as usize;
        widen(self.row(0, y, area.x as usize * sample, width * sample), deep, &mut rows.y);
        if !opaque {
            let from = self.row(3, y, area.x as usize * sample, width * sample);
            let down = self.format.depth() - 8;
            widen(from, deep, &mut rows.a);
            if down > 0 {
                rows.a.iter_mut().for_each(|a| *a = (*a >> down).min(255));
            }
        }
        let (across, down) = self.format.chroma();
        let chroma_row = y / down as usize;
        if rows.chroma == Some(chroma_row) {
            return;
        }
        rows.chroma = Some(chroma_row);
        let first = (area.x / across) as usize;
        let count = ((area.x + area.width).div_ceil(across)) as usize - first;
        if self.format == PixelFormat::Nv12 {
            let from = self.row(1, chroma_row, first * 2, count * 2);
            for (x, (u, v)) in rows.u[..width].iter_mut().zip(&mut rows.v).enumerate() {
                let at = ((area.x as usize + x) / 2 - first) * 2;
                (*u, *v) = (from[at] as i16, from[at + 1] as i16);
            }
            return;
        }
        for (plane, to) in [(1, &mut rows.u[..width]), (2, &mut rows.v[..width])] {
            let from = self.row(plane, chroma_row, first * sample, count * sample);
            if across == 1 {
                widen(from, deep, to);
            } else if area.x % 2 == 0 {
                double(from, deep, to);
            } else {
                for (x, to) in to.iter_mut().enumerate() {
                    let at = (area.x as usize + x) / 2 - first;
                    *to = if deep { deep_sample(&from[at * 2..]) } else { from[at] as i16 };
                }
            }
        }
    }
}

/// A row's samples, and some of no use after them, up to a multiple of `MANY`.
struct Rows {
    y: Vec<i16>,
    u: Vec<i16>,
    v: Vec<i16>,
    a: Vec<i16>,
    /// Which row of U and V is in there.
    chroma: Option<usize>,
}

/// A sample of more than eight bits; what is above them is not the picture's.
fn deep_sample(from: &[u8]) -> i16 {
    i16::from_le_bytes([from[0], from[1]]) & 0xfff
}

fn widen(from: &[u8], deep: bool, to: &mut [i16]) {
    if deep {
        for (to, from) in to.iter_mut().zip(from.chunks_exact(2)) {
            *to = deep_sample(from);
        }
    } else {
        for (to, from) in to.iter_mut().zip(from) {
            *to = *from as i16;
        }
    }
}

/// Every sample twice.
fn double(from: &[u8], deep: bool, to: &mut [i16]) {
    let sample = |at: usize| if deep { deep_sample(&from[at * 2..]) } else { from[at] as i16 };
    if !deep {
        for (to, from) in to.chunks_exact_mut(2).zip(from) {
            to.fill(*from as i16);
        }
    } else {
        for (to, from) in to.chunks_exact_mut(2).zip(from.chunks_exact(2)) {
            to.fill(deep_sample(from));
        }
    }
    if to.len() % 2 == 1 {
        let last = to.len() - 1;
        to[last] = sample(last / 2);
    }
}

fn rgb_row<const SWAP: bool, const OPAQUE: bool>(from: &[u8], to: &mut [u8]) {
    for (to, from) in to.chunks_exact_mut(4).zip(from.chunks_exact(4)) {
        let (first, third) = if SWAP { (from[2], from[0]) } else { (from[0], from[2]) };
        to.copy_from_slice(&[first, from[1], third, if OPAQUE { 255 } else { from[3] }]);
    }
}

/// How many pixels are worked on in one go.
const MANY: usize = 64;

/// How YUV becomes RGB. Everything is a number of sixteen bits, of which processors work on
/// many at once: a sample times 128, times a factor in 8192ths, and of that the upper half,
/// which is the colour in 16ths.
struct Maths {
    luma_off: i16,
    chroma_off: i16,
    luma: i16,
    red_v: i16,
    green_u: i16,
    green_v: i16,
    blue_u: i16,
    /// What makes a sample one of 15 bits.
    up: u32,
    identity: bool,
}

impl Maths {
    fn new(depth: u32, space: &ColorSpace) -> Self {
        let full = space.full_range.unwrap_or(false);
        let (kr, kb) = match space.matrix.unwrap_or(Matrix::Bt709) {
            Matrix::Bt709 | Matrix::Rgb => (0.2126, 0.0722),
            Matrix::Bt470bg | Matrix::Smpte170m => (0.299, 0.114),
            Matrix::Bt2020 => (0.2627, 0.0593),
        };
        let kg: f64 = 1. - kr - kb;
        // (A deeper sample's whole range is a bit more than the shift makes of it: 1023 / 4.)
        let deep = (1u32 << (depth - 8)) as f64;
        let most = ((1u32 << depth) - 1) as f64;
        let (luma, chroma) = if full { (255. * deep / most, 255. * deep / most) } else { (255. / 219., 255. / 224.) };
        let fixed = |value: f64| (value * 8192.).round() as i16;
        Self {
            luma_off: if full { 0 } else { 16 << (depth - 8) },
            chroma_off: 128 << (depth - 8),
            luma: fixed(luma),
            red_v: fixed(2. * (1. - kr) * chroma),
            green_u: fixed(-2. * (1. - kb) * kb / kg * chroma),
            green_v: fixed(-2. * (1. - kr) * kr / kg * chroma),
            blue_u: fixed(2. * (1. - kb) * chroma),
            up: 7 - (depth - 8),
            identity: space.matrix == Some(Matrix::Rgb),
        }
    }

    fn row<const BGRA: bool>(&self, rows: &Rows, out: &mut [u8]) {
        #[cfg(target_arch = "x86_64")]
        {
            /// (Nine times as fast as what every x86-64 processor can.)
            #[target_feature(enable = "avx2")]
            fn wide<const BGRA: bool>(maths: &Maths, rows: &Rows, out: &mut [u8]) {
                maths.blocks::<BGRA>(rows, out);
            }
            if std::arch::is_x86_feature_detected!("avx2") {
                // SAFETY: the processor has it.
                return unsafe { wide::<BGRA>(self, rows, out) };
            }
        }
        self.blocks::<BGRA>(rows, out);
    }

    #[inline(always)]
    fn blocks<const BGRA: bool>(&self, rows: &Rows, out: &mut [u8]) {
        let samples = rows.y.as_chunks().0.iter().zip(rows.u.as_chunks().0).zip(rows.v.as_chunks().0.iter().zip(rows.a.as_chunks().0));
        for (to, ((y, u), (v, a))) in out.chunks_mut(MANY * 4).zip(samples) {
            let pixels = self.pixels::<BGRA>(y, u, v, a);
            for (to, pixel) in to.as_chunks_mut::<4>().0.iter_mut().zip(pixels) {
                *to = pixel.to_le_bytes();
            }
        }
    }

    #[inline(always)]
    fn pixels<const BGRA: bool>(&self, y: &[i16; MANY], u: &[i16; MANY], v: &[i16; MANY], a: &[i16; MANY]) -> [u32; MANY] {
        // (Plain loops over blocks of a known size, which the compiler makes into the
        // processor's own instructions for many numbers at once.)
        let times = |samples: &[i16; MANY], less: i16, factor: i16| {
            let mut out = [0i16; MANY];
            for at in 0..MANY {
                out[at] = ((samples[at].wrapping_sub(less).wrapping_shl(self.up) as i32 * factor as i32) >> 16) as i16;
            }
            out
        };
        let done = |light: &[i16; MANY], one: &[i16; MANY], other: &[i16; MANY]| {
            let mut out = [0u16; MANY];
            for at in 0..MANY {
                out[at] = (light[at].wrapping_add(one[at]).wrapping_add(other[at]).wrapping_add(9) >> 4).clamp(0, 255) as u16;
            }
            out
        };
        let none = [0i16; MANY];
        let light = times(y, self.luma_off, self.luma);
        let (red, green, blue) = if self.identity {
            // (Green, blue and red are where Y, U and V are.)
            let (red, blue) = (times(v, self.luma_off, self.luma), times(u, self.luma_off, self.luma));
            (done(&red, &none, &none), done(&light, &none, &none), done(&blue, &none, &none))
        } else {
            let of_u = |factor| times(u, self.chroma_off, factor);
            let of_v = |factor| times(v, self.chroma_off, factor);
            (done(&light, &of_v(self.red_v), &none), done(&light, &of_u(self.green_u), &of_v(self.green_v)), done(&light, &of_u(self.blue_u), &none))
        };
        let (first, third) = if BGRA { (&blue, &red) } else { (&red, &blue) };
        let (mut low, mut high) = ([0u16; MANY], [0u16; MANY]);
        for at in 0..MANY {
            low[at] = first[at] | green[at] << 8;
            high[at] = third[at] | (a[at] as u16) << 8;
        }
        let mut out = [0u32; MANY];
        for at in 0..MANY {
            out[at] = low[at] as u32 | (high[at] as u32) << 16;
        }
        out
    }
}

/// Turns rows of sRGB pixels into Display P3's (the same curve, other primaries).
pub fn srgb_to_display_p3(pixels: &mut [u8], bgra: bool) {
    static LINEAR: std::sync::OnceLock<[f32; 256]> = std::sync::OnceLock::new();
    let linear = LINEAR.get_or_init(|| {
        std::array::from_fn(|value| {
            let value = value as f32 / 255.;
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        })
    });
    let curve = |value: f32| {
        let value = value.clamp(0., 1.);
        let value = if value <= 0.0031308 { value * 12.92 } else { 1.055 * value.powf(1. / 2.4) - 0.055 };
        (value * 255. + 0.5) as u8
    };
    let (red, blue) = if bgra { (2, 0) } else { (0, 2) };
    for pixel in pixels.chunks_exact_mut(4) {
        let (r, g, b) = (linear[pixel[red] as usize], linear[pixel[1] as usize], linear[pixel[blue] as usize]);
        pixel[red] = curve(0.822_462 * r + 0.177_538 * g);
        pixel[1] = curve(0.033_194 * r + 0.966_806 * g);
        pixel[blue] = curve(0.017_083 * r + 0.072_397 * g + 0.910_52 * b);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gray_ish(format: PixelFormat, width: u32, height: u32) -> Picture {
        let bytes = format.planes().iter().map(|plane| plane.row(width) * plane.rows(height)).sum();
        Picture::packed(format, width, height, (0..bytes).map(|i| (i * 37 + 11) as u8).collect(), false).unwrap()
    }

    #[test]
    fn colours_are_firefoxs() {
        // (bg/wcframe1.html's "matrix" cases, which Firefox and Chromium agree on. Their
        // factors have six bits, and blue is up to three off for it.)
        let picture = Picture::packed(PixelFormat::I420, 2, 2, vec![60, 90, 120, 200, 100, 180], false).unwrap();
        let mut out = [0; 16];
        let mut check = |matrix, full, wanted: [u8; 16]| {
            let space = ColorSpace { matrix: Some(matrix), full_range: Some(full), ..Default::default() };
            assert!(picture.to_rgb(Area::whole(2, 2), &space, false, false, 8, &mut out));
            assert!(out.iter().zip(wanted).all(|(a, b)| a.abs_diff(b) <= 3), "{matrix:?} {full}: {out:?}");
        };
        check(Matrix::Bt709, true, [142, 41, 8, 255, 172, 71, 38, 255, 202, 101, 68, 255, 255, 181, 148, 255]);
        check(Matrix::Bt709, false, [145, 30, 0, 255, 180, 65, 30, 255, 214, 100, 65, 255, 255, 193, 158, 255]);
        check(Matrix::Smpte170m, false, [134, 20, 0, 255, 169, 55, 30, 255, 204, 90, 65, 255, 255, 183, 158, 255]);
        check(Matrix::Bt2020, true, [136, 35, 7, 255, 166, 65, 37, 255, 196, 95, 67, 255, 255, 175, 147, 255]);
    }

    #[test]
    fn parts_are_parts_of_the_whole() {
        use PixelFormat::*;
        for format in [I420, I420P10, I420A, I422, I422P12, I444, I444AP10, Nv12, Rgba, Bgrx] {
            let picture = gray_ish(format, 7, 5);
            let mut whole = vec![0; 7 * 5 * 4];
            assert!(picture.to_rgb(Area::whole(7, 5), &ColorSpace::BT709, false, true, 28, &mut whole));
            for (x, y, width, height) in [(1, 1, 3, 2), (2, 0, 5, 5), (6, 4, 1, 1), (3, 2, 4, 3)] {
                let mut part = vec![0; (width * height * 4) as usize];
                assert!(picture.to_rgb(Area { x, y, width, height }, &ColorSpace::BT709, false, true, width as usize * 4, &mut part));
                for line in 0..height {
                    let from = ((y + line) * 28 + x * 4) as usize;
                    let row = width as usize * 4;
                    assert_eq!(part[line as usize * row..][..row], whole[from..from + row], "{} {x},{y}", format.name());
                }
            }
            assert!(!picture.to_rgb(Area { x: 1, y: 0, width: 7, height: 1 }, &ColorSpace::BT709, false, true, 28, &mut whole));
        }
    }

    #[test]
    fn all_that_is_kept_counts() {
        let store = Packed { bytes: vec![0; 1 << 20], offsets: [(1 << 20) - 64, 0, 0, 0] };
        let picture = Picture::new(PixelFormat::Rgba, 4, 4, [16, 0, 0, 0], Box::new(store), false).unwrap();
        assert!(picture.bytes() >= 1 << 20);
    }

    #[test]
    fn too_little_is_refused() {
        assert!(Picture::packed(PixelFormat::I420, 4, 4, vec![0; 23], false).is_none());
        assert!(Picture::packed(PixelFormat::Rgba, u32::MAX, u32::MAX, vec![0; 23], false).is_none());
        assert!(Picture::packed(PixelFormat::I420, 0, 4, vec![0; 23], false).is_none());
    }

    #[test]
    #[ignore = "a measurement"]
    fn how_fast() {
        for format in [PixelFormat::I420, PixelFormat::Nv12, PixelFormat::I444P10] {
            let picture = gray_ish(format, 1920, 1080);
            let mut out = vec![0; 1920 * 1080 * 4];
            let start = std::time::Instant::now();
            for _ in 0..50 {
                assert!(picture.to_rgb(Area::whole(1920, 1080), &ColorSpace::BT709, true, true, 1920 * 4, &mut out));
            }
            println!("{}: {:?} a picture of 1920x1080", format.name(), start.elapsed() / 50);
        }
    }

    #[test]
    fn deep_pictures_reach_white_and_black() {
        for (format, black, white) in [(PixelFormat::I444P10, 64u16, 940u16), (PixelFormat::I444P12, 256, 3760)] {
            let middle = 1u16 << (format.depth() - 1);
            let samples = [black, white, middle, middle, middle, middle];
            let picture = Picture::packed(format, 2, 1, samples.iter().flat_map(|s| s.to_le_bytes()).collect(), false).unwrap();
            let mut out = [0; 8];
            assert!(picture.to_rgb(Area::whole(2, 1), &ColorSpace::BT709, false, false, 8, &mut out));
            assert_eq!(out, [0, 0, 0, 255, 255, 255, 255, 255]);
        }
    }
}
