//! Video chunks to pictures.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use gstreamer as gst;
use gstreamer_video as gst_video;
use gstreamer_video::prelude::*;
use kweb_eme::h264::Header;

use crate::chain::{broken, element, Chain, Piece, Shared, Trouble};
use crate::names::{VideoCodec, VideoName};
use crate::picture::{wait_for_room, ColorSpace, Matrix, Picture, PixelFormat, Primaries, Store, Transfer};
use crate::stream;
use crate::worker::Stop;

/// A chunk of a stream, of pictures or of sound.
#[derive(Clone, Debug)]
pub struct Chunk {
    pub key: bool,
    /// In microseconds; it may be anything, and needn't grow.
    pub timestamp: i64,
    pub duration: Option<u64>,
    pub data: Arc<Vec<u8>>,
}

/// Settings of a decoder, as the page gave them.
#[derive(Clone, Debug, Default)]
pub struct VideoDecoderSettings {
    pub codec: String,
    pub description: Option<Vec<u8>>,
    pub aspect: Option<(u32, u32)>,
    pub space: ColorSpace,
}

/// A picture out of a decoder.
pub struct Decoded {
    pub picture: Picture,
    pub timestamp: i64,
    pub duration: Option<u64>,
    pub space: ColorSpace,
    /// The size it is to be shown at.
    pub display: (u32, u32),
}

/// A picture in a buffer of the decoder's own, which is free for its next one only when
/// this is gone.
struct Mapped {
    frame: gst_video::VideoFrame<gst_video::video_frame::Readable>,
    /// Which of its planes are ours, in our order.
    order: [u32; 4],
}

impl Store for Mapped {
    fn plane(&self, index: usize) -> &[u8] {
        self.frame.plane_data(self.order[index]).unwrap_or_default()
    }
}

pub struct VideoDecoder {
    chain: Chain,
    codec: VideoCodec,
    settings: VideoDecoderSettings,
    /// Of H.264 whose units have their lengths before them.
    header: Option<Header>,
    /// What the stream says of its colours, and the shape of its points.
    said: ColorSpace,
    shape: Option<(u32, u32)>,
    /// The chunks whose pictures have not come: their numbers, times and durations.
    waiting: VecDeque<(u64, i64, Option<u64>)>,
    count: u64,
    marks: gst::Caps,
}

/// More than any decoder keeps back (some chunks never become a picture).
const MOST_WAITING: usize = 256;

/// Decoder threads: as many as there are processors, up to eight.
fn threads() -> usize {
    crate::worker::threads(std::thread::available_parallelism().map_or(2, |count| count.get().clamp(1, 8)))
}

impl VideoDecoder {
    pub fn new(settings: VideoDecoderSettings) -> Result<Self, Trouble> {
        let unsupported = || Trouble::Unsupported(format!("No decoder for {}", settings.codec));
        let name = VideoName::read(&settings.codec).ok_or_else(unsupported)?;
        let factory = name.decoder().ok_or_else(unsupported)?;
        let threads = threads().to_string();
        let mut chain = vec![element(
            factory,
            // (A thread for each picture would keep back as many pictures as there are.)
            &[("threads", &threads), ("n-threads", &threads), ("max-threads", &threads), ("thread-type", "slice"), ("max-frame-delay", "1")],
        )?];
        let mut caps = match name.codec {
            VideoCodec::Vp8 => gst::Caps::builder("video/x-vp8"),
            VideoCodec::Vp9 => gst::Caps::builder("video/x-vp9"),
            // (Without GStreamer's parser, which damaged streams make end the process.)
            VideoCodec::Av1 => gst::Caps::builder("video/x-av1").field("stream-format", "obu-stream").field("alignment", "tu"),
            VideoCodec::H264 => gst::Caps::builder("video/x-h264").field("stream-format", "byte-stream").field("alignment", "au"),
        };
        if factory == "openh264dec" {
            chain.insert(0, element("h264parse", &[])?);
        } else if factory.starts_with("avdec") {
            caps = caps.field("parsed", true);
        }
        let mut decoder = Self {
            chain: Chain::new(chain, caps.build(), &formats())?,
            codec: name.codec,
            said: ColorSpace::default(),
            shape: None,
            header: None,
            waiting: VecDeque::new(),
            count: 0,
            marks: gst::Caps::new_empty_simple("timestamp/x-kweb-chunk"),
            settings,
        };
        let description = decoder.settings.description.as_deref().filter(|description| !description.is_empty() && name.codec == VideoCodec::H264);
        if let Some(description) = description {
            let Some(header) = Header::read(description) else { return broken("The description is no avcC") };
            decoder.look(header.pictures());
            decoder.header = Some(header);
        }
        Ok(decoder)
    }

    fn look(&mut self, pictures: Option<kweb_eme::h264::Pictures>) {
        let Some(pictures) = pictures else { return };
        self.shape = pictures.shape;
        self.said = pictures.colours.map(|(full, primaries, transfer, matrix)| stream::by_number(full, primaries, transfer, matrix)).unwrap_or_default();
    }

    /// The pictures that this chunk makes complete. It waits while there are too many
    /// pictures about; `full` is then called now and then, to have forgotten ones collected.
    pub fn decode(&mut self, chunk: &Chunk, stop: &Stop, full: &dyn Fn()) -> Result<Vec<Decoded>, Trouble> {
        let mut patience = Duration::from_millis(50);
        while !wait_for_room(patience) {
            if stop.is_set() {
                return Ok(Vec::new());
            }
            full();
            patience = (patience * 2).min(Duration::from_secs(1));
        }
        if chunk.data.is_empty() {
            return broken("A chunk without data");
        }
        let mut data = chunk.data.clone();
        match self.codec {
            // (What isn't one at all, the decoders would pass over in silence.)
            VideoCodec::Vp8 if data[0] & 1 == 0 && data.get(3..6) != Some(&[0x9d, 0x01, 0x2a]) => return broken("Not a VP8 frame"),
            VideoCodec::Vp8 => {
                if let Some(why) = stream::vp8_size(&data).and_then(|(width, height)| crate::guard::picture_refused(width, height)) {
                    return broken(why);
                }
            }
            VideoCodec::Vp9 if data[0] >> 6 != 2 => return broken("Not a VP9 frame"),
            VideoCodec::H264 => {
                if let Some(header) = &self.header {
                    let Some((with_codes, _)) = header.with_start_codes(&data, &[], chunk.key).filter(|(data, _)| !data.is_empty()) else {
                        return broken("The chunk is not made of units with their lengths");
                    };
                    data = Arc::new(with_codes);
                } else {
                    if stream::units(&data).next().is_none() {
                        return broken("The chunk has no units with start codes");
                    }
                    if chunk.key {
                        self.look(stream::h264(&data));
                    }
                }
            }
            VideoCodec::Vp9 if chunk.key => self.said = stream::vp9(&data).unwrap_or(self.said),
            VideoCodec::Av1 => {
                if let Some((size, colours)) = stream::av1(&data) {
                    // (The most a frame may have, by the stream's own word: neither a parser nor
                    // the decoder looks whether that is too much.)
                    if let Some(why) = crate::guard::picture_refused(size.0, size.1) {
                        return broken(why);
                    }
                    if chunk.key {
                        self.said = colours.unwrap_or(self.said);
                    }
                }
            }
            _ => {}
        }
        self.count += 1;
        if self.waiting.len() >= MOST_WAITING {
            self.waiting.pop_front();
        }
        self.waiting.push_back((self.count, chunk.timestamp, chunk.duration));
        let mut buffer = gst::Buffer::from_slice(Shared(data));
        if let Some(buffer) = buffer.get_mut() {
            // (The time a page gives may go back or stand still, and decoders mend that. So
            // they are given the chunk's number, and a mark to know it by.)
            let number = gst::ClockTime::from_mseconds(self.count);
            buffer.set_pts(number);
            gst::ReferenceTimestampMeta::add(buffer, &self.marks, number, gst::ClockTime::NONE);
            if !chunk.key {
                buffer.set_flags(gst::BufferFlags::DELTA_UNIT);
            }
        }
        let pieces = self.chain.push(buffer)?;
        self.finish(pieces)
    }

    /// The pictures still held back. The next chunk must be a key frame.
    pub fn drain(&mut self) -> Result<Vec<Decoded>, Trouble> {
        let pieces = self.chain.drain()?;
        let decoded = self.finish(pieces);
        self.waiting.clear();
        decoded
    }

    fn finish(&mut self, pieces: Vec<Piece>) -> Result<Vec<Decoded>, Trouble> {
        pieces.into_iter().map(|piece| self.picture(piece)).collect()
    }

    fn picture(&mut self, piece: Piece) -> Result<Decoded, Trouble> {
        let failed = |what: &str| Trouble::Broken(format!("{what}: {}", piece.caps));
        let mark = piece.buffer.iter_meta::<gst::ReferenceTimestampMeta>().find(|meta| meta.reference() == &*self.marks).map(|meta| meta.timestamp());
        let number = mark.or(piece.buffer.pts()).map(|time| time.mseconds());
        let index = self.waiting.iter().position(|(count, ..)| Some(*count) == number).unwrap_or(0);
        let (_, timestamp, duration) = self.waiting.remove(index).unwrap_or_default();

        let info = gst_video::VideoInfo::from_caps(&piece.caps).map_err(|_| failed("No picture"))?;
        let shape = (info.par().numer().max(1) as u32, info.par().denom().max(1) as u32);
        let frame = gst_video::VideoFrame::from_buffer_readable(piece.buffer, &info).map_err(|_| failed("No picture in the buffer"))?;
        let (picture, rgb) = picture_of(frame).ok_or_else(|| failed("Not a picture to be had"))?;
        let (width, height) = (picture.width(), picture.height());

        let mut space = self.settings.space.or(self.said);
        if rgb && self.settings.space.matrix.is_none() {
            space.matrix = Some(Matrix::Rgb);
        }
        let space = space.or(guess(space.matrix));
        let display = match self.settings.aspect {
            Some(aspect) => shown(width, height, aspect),
            None => {
                let (across, down) = self.shape.unwrap_or(shape);
                shown(width, height, (width.saturating_mul(across), height.saturating_mul(down)))
            }
        };
        Ok(Decoded { picture, timestamp, duration, space, display })
    }
}

/// What a stream's colours are if it says no more than this of them: BT.709's in every
/// browser, whatever the pictures' size.
fn guess(matrix: Option<Matrix>) -> ColorSpace {
    match matrix {
        Some(Matrix::Bt2020) => ColorSpace { primaries: Some(Primaries::Bt2020), transfer: Some(Transfer::Pq), ..ColorSpace::BT709 },
        Some(Matrix::Rgb) => ColorSpace { transfer: Some(Transfer::Srgb), ..ColorSpace::BT709 },
        _ => ColorSpace::BT709,
    }
}

/// The size of a picture with this shape: one side as it is, the other grown.
fn shown(width: u32, height: u32, (across, down): (u32, u32)) -> (u32, u32) {
    if across == 0 || down == 0 {
        return (width, height);
    }
    let shape = f64::from(across) / f64::from(down);
    let (mut w, mut h) = (f64::from(width), f64::from(height));
    if shape >= w / h {
        w = (shape * h).round();
    } else {
        h = (w / shape).round();
    }
    let fits = |side: f64| (1. ..=f64::from(i32::MAX)).contains(&side);
    if fits(w) && fits(h) {
        (w as u32, h as u32)
    } else {
        (width, height)
    }
}

/// What decoders may give, as it is here.
const FORMATS: &[(gst_video::VideoFormat, PixelFormat, [u32; 4])] = {
    use gst_video::VideoFormat as F;
    const AS_IT_IS: [u32; 4] = [0, 1, 2, 3];
    &[
        (F::I420, PixelFormat::I420, AS_IT_IS),
        (F::Yv12, PixelFormat::I420, [0, 2, 1, 3]),
        (F::Nv12, PixelFormat::Nv12, AS_IT_IS),
        (F::A420, PixelFormat::I420A, AS_IT_IS),
        (F::Y42b, PixelFormat::I422, AS_IT_IS),
        (F::Y444, PixelFormat::I444, AS_IT_IS),
        // (Green, blue and red, in this order, both there and here.)
        (F::Gbr, PixelFormat::I444, AS_IT_IS),
        (F::I42010le, PixelFormat::I420P10, AS_IT_IS),
        (F::I42210le, PixelFormat::I422P10, AS_IT_IS),
        (F::Y44410le, PixelFormat::I444P10, AS_IT_IS),
        (F::Gbr10le, PixelFormat::I444P10, AS_IT_IS),
        (F::I42012le, PixelFormat::I420P12, AS_IT_IS),
        (F::I42212le, PixelFormat::I422P12, AS_IT_IS),
        (F::Y44412le, PixelFormat::I444P12, AS_IT_IS),
        (F::Gbr12le, PixelFormat::I444P12, AS_IT_IS),
    ]
};

const GREY: &str = "GRAY8";
/// (Newer than the GStreamer that kweb needs at least, so its bindings have no name for it.)
const DEEP_GREY: &str = "GRAY10_LE16";

fn formats() -> gst::Caps {
    let names = FORMATS.iter().map(|(format, ..)| format.to_str().as_str()).chain([GREY, DEEP_GREY]);
    gst::Caps::builder("video/x-raw").field("format", gst::List::new(names)).build()
}

/// The picture in a buffer, and whether its three planes are colours as they are.
fn picture_of(frame: gst_video::VideoFrame<gst_video::video_frame::Readable>) -> Option<(Picture, bool)> {
    let (width, height, format) = (frame.width(), frame.height(), frame.format());
    let stride = |plane: u32| frame.plane_stride().get(plane as usize).and_then(|stride| usize::try_from(*stride).ok());
    if let Some((_, own, order)) = FORMATS.iter().find(|(name, ..)| *name == format) {
        let mut strides = [0; 4];
        for (index, _) in own.planes().iter().enumerate() {
            strides[index] = stride(order[index])?;
        }
        let rgb = matches!(format, gst_video::VideoFormat::Gbr | gst_video::VideoFormat::Gbr10le | gst_video::VideoFormat::Gbr12le);
        return Some((Picture::new(*own, width, height, strides, Box::new(Mapped { frame, order: *order }), false)?, rgb));
    }
    // Without colours: with planes that say there are none.
    let (own, none) = match format.to_str().as_str() {
        GREY => (PixelFormat::I420, vec![128u8]),
        DEEP_GREY => (PixelFormat::I420P10, 512u16.to_le_bytes().to_vec()),
        _ => return None,
    };
    let (row, grey, stride) = (own.planes()[0].row(width), frame.plane_data(0).ok()?, stride(0)?);
    let mut bytes = Vec::with_capacity(row * height as usize * 3 / 2);
    for line in grey.chunks(stride.max(1)).take(height as usize) {
        bytes.extend_from_slice(line.get(..row)?);
    }
    let whole = bytes.len() + own.planes()[1..].iter().map(|plane| plane.row(width) * plane.rows(height)).sum::<usize>();
    while bytes.len() < whole {
        bytes.extend_from_slice(&none);
    }
    Some((Picture::packed(own, width, height, bytes, false)?, false))
}
