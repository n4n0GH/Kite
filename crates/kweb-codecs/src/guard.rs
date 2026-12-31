//! What a decoder of GStreamer's is not to be given: headers of a page's file that it, or what
//! comes after it, does not get along with. Such a file ended the page's process, or took
//! gigabytes; Firefox plays or refuses it. (Looked for with some 600 files whose headers say
//! odd things, 2026-12-26: `kwebt/oddmedia.py`.)

use std::sync::atomic::{AtomicBool, Ordering};

use gstreamer as gst;
use gstreamer::prelude::*;

use crate::stream::{vp9_frames, vp9_size};

/// The most channels a sound may have that is decoded: GStreamer's elements have room for the
/// places of 64.
pub const MOST_CHANNELS: u32 = 64;
/// The most channels of a sound that no decoder has to do with: with these Firefox plays it still,
/// and the converter's table of channels × channels is a small one.
const MOST_UNCOMPRESSED: u32 = 256;
/// The most samples in a second, about what Firefox takes (and what the highest rates of
/// sound cards are).
pub const MOST_RATE: u32 = 768_000;
/// The most dots a picture may have to a side, as in Firefox, and in all: room for 16K, and
/// for all its bytes to be counted in an `int`.
pub const MOST_SIDE: u32 = 16_384;
pub const MOST_DOTS: u32 = 1 << 27;

/// Why a decoder is not to have a stream of these caps.
fn refused(caps: &gst::CapsRef) -> Option<String> {
    let structure = caps.structure(0)?;
    let number = |field| structure.get::<i32>(field).ok();
    if structure.name().starts_with("audio/") {
        // (The rate is not looked at where it is nothing, which some demuxers say of a stream
        // whose own header has it.)
        let most = if structure.name() == "audio/x-raw" { MOST_UNCOMPRESSED } else { MOST_CHANNELS };
        if number("channels").is_some_and(|channels| channels < 0 || channels > most as i32) {
            return Some(format!("{} channels", number("channels")?));
        }
        return number("rate").filter(|rate| *rate < 0 || *rate > MOST_RATE as i32).map(|rate| format!("A sound of {rate} samples in a second"));
    }
    let (width, height) = (number("width")?, number("height")?);
    // (Less than nothing is a very large number here.)
    picture_refused(width as u32, height as u32)
}

pub(crate) fn picture_refused(width: u32, height: u32) -> Option<String> {
    let fits = width.max(height) <= MOST_SIDE && width * height <= MOST_DOTS;
    (!fits).then(|| format!("A picture of {width} × {height}"))
}

/// Why a decoder is not to have this chunk of VP9. The caps have the size that the file says;
/// that of a frame which is larger all at once is in its own header only. (vavp9dec fell at
/// 65536 × 65536, libvpx took six gigabytes. With the other codecs a parser before the decoder
/// sees to it, and where there is none, `VideoDecoder::decode`.)
fn vp9_refused(buffer: &gst::BufferRef) -> Option<String> {
    let chunk = buffer.map_readable().ok()?;
    vp9_frames(&chunk).into_iter().filter_map(vp9_size).find_map(|(width, height)| picture_refused(width, height))
}

/// Why `vorbisdec` is not to have this packet. It takes any number of channels from the
/// stream's first header (which can come again within a stream), makes room for 64 places, and
/// goes on with what happened to be in memory where there are more; a rate that is no `int`
/// ended in a division by nothing. (GStreamer 1.26, 1.28 and its main branch.)
pub(crate) fn vorbis_refused(packet: &[u8]) -> Option<String> {
    // (Its first header: 1, "vorbis", a version, channels, rate, all in little endian.)
    let header = packet.strip_prefix(b"\x01vorbis")?;
    let channels = u32::from(*header.get(4)?);
    let rate = u32::from_le_bytes(header.get(5..9)?.try_into().ok()?);
    if channels > MOST_CHANNELS {
        return Some(format!("Vorbis with {channels} channels"));
    }
    (rate > MOST_RATE).then(|| format!("Vorbis with {rate} samples in a second"))
}

fn buffer_refused(buffer: &gst::BufferRef) -> Option<String> {
    let mut start = [0; 16];
    // (More than there is is not to be asked for: the binding panics.)
    let start = &mut start[..buffer.size().min(16)];
    buffer.copy_to_slice(0, start).ok()?;
    vorbis_refused(start)
}

fn headers_refused(caps: &gst::CapsRef) -> Option<String> {
    let headers = caps.structure(0)?.get::<gst::Array>("streamheader").ok()?;
    headers.iter().find_map(|header| buffer_refused(header.get::<gst::Buffer>().ok()?.as_ref()))
}

/// Looks at what a decoder is given, if this element is one. What it must not have does not
/// reach it: it fails with an error instead, as with any other damaged file.
///
/// And at what a converter is given, which is the first to have what a file holds uncompressed:
/// no decoder comes before it. `audioconvert` makes a table of channels × channels, and a file of
/// 21 KB that says it has 65535 took 17 GB.
pub fn watch(element: &gst::Element) {
    // (By their types' names, which are there once there is an element of the kind.)
    let is = |name| gst::glib::Type::from_name(name).is_some_and(|kind| element.type_().is_a(kind));
    if !["GstAudioDecoder", "GstVideoDecoder", "GstAudioConvert", "GstVideoConvertScale"].into_iter().any(is) {
        return;
    }
    let Some(pad) = element.static_pad("sink") else { return };
    let vorbis = element.type_().name() == "GstVorbisDec";
    let (failed, vp9) = (AtomicBool::new(false), AtomicBool::new(false));
    let look = move |buffer: &gst::BufferRef, vp9: bool| match (vorbis, vp9) {
        (true, _) => buffer_refused(buffer),
        (_, true) => vp9_refused(buffer),
        _ => None,
    };
    let kinds = gst::PadProbeType::EVENT_DOWNSTREAM | gst::PadProbeType::BUFFER | gst::PadProbeType::BUFFER_LIST;
    pad.add_probe(kinds, move |pad, info| {
        let why = match &info.data {
            Some(gst::PadProbeData::Event(event)) => match event.view() {
                gst::EventView::Caps(caps) => {
                    let why = refused(caps.caps()).or_else(|| headers_refused(caps.caps()).filter(|_| vorbis));
                    failed.store(why.is_some(), Ordering::Relaxed);
                    vp9.store(caps.caps().structure(0).is_some_and(|caps| caps.name() == "video/x-vp9"), Ordering::Relaxed);
                    why
                }
                _ => return gst::PadProbeReturn::Ok,
            },
            _ if failed.load(Ordering::Relaxed) => {
                info.flow_res = Err(gst::FlowError::Error);
                return gst::PadProbeReturn::Handled;
            }
            Some(gst::PadProbeData::Buffer(buffer)) => look(buffer, vp9.load(Ordering::Relaxed)),
            Some(gst::PadProbeData::BufferList(list)) => list.iter().find_map(|buffer| look(buffer, vp9.load(Ordering::Relaxed))),
            _ => None,
        };
        let Some(why) = why else { return gst::PadProbeReturn::Ok };
        failed.store(true, Ordering::Relaxed);
        if let Some(decoder) = pad.parent_element() {
            gst::element_error!(decoder, gst::StreamError::Decode, ("{why}"));
        }
        if matches!(info.data, Some(gst::PadProbeData::Event(_))) {
            return gst::PadProbeReturn::Drop;
        }
        info.flow_res = Err(gst::FlowError::Error);
        gst::PadProbeReturn::Handled
    });
}

/// Whether an element of this kind may take part in decoding what a page has in its hands. Not
/// those for files that are lists of others (HLS, DASH, Smooth Streaming): they fetch what the
/// list names on their own, past the browser, and a page got the sound of any server's files.
fn may_plug(kind: &str) -> bool {
    !["Adaptive", "Network", "Source"].iter().any(|word| kind.split('/').any(|part| part == *word))
}

/// Has a `decodebin` pass over what is not to take part ([`may_plug`]).
pub fn choose(decodebin: &gst::Element) {
    decodebin.connect("autoplug-select", false, |args| {
        let factory = args.get(3)?.get::<gst::ElementFactory>().ok()?;
        let how = if factory.metadata(gst::ELEMENT_METADATA_KLASS).is_some_and(may_plug) { "try" } else { "skip" };
        let choices = gst::glib::EnumClass::with_type(gst::glib::Type::from_name("GstAutoplugSelectResult")?)?;
        choices.to_value_by_nick(how)
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_of_files_are_not_plugged() {
        assert!(may_plug("Codec/Demuxer") && may_plug("Codec/Decoder/Audio") && may_plug("Codec/Parser/Converter/Audio"));
        assert!(!may_plug("Codec/Demuxer/Adaptive") && !may_plug("Codec/Demuxer/Network/RTP") && !may_plug("Source/File"));
    }

    fn header(channels: u8, rate: u32) -> Vec<u8> {
        [&b"\x01vorbis\0\0\0\0"[..], &[channels], &rate.to_le_bytes(), &[0; 14]].concat()
    }

    #[test]
    fn vorbis_headers() {
        assert_eq!(vorbis_refused(&header(2, 48_000)), None);
        assert_eq!(vorbis_refused(&header(64, 192_000)), None);
        assert!(vorbis_refused(&header(65, 48_000)).is_some());
        assert!(vorbis_refused(&header(2, 0x8000_0000)).is_some());
        // Not the first header, cut off, or nothing.
        assert_eq!(vorbis_refused(b"\x03vorbis\0\0\0\0\xff\0\0\0\0"), None);
        assert_eq!(vorbis_refused(&header(200, 0)[..13]), None);
        assert_eq!(vorbis_refused(b""), None);
        if gst::init().is_ok() {
            for length in 0..20 {
                assert_eq!(buffer_refused(&gst::Buffer::from_slice(header(2, 48_000)[..length].to_vec())), None);
            }
            assert!(buffer_refused(&gst::Buffer::from_slice(header(65, 48_000))).is_some());
        }
    }

    #[test]
    fn caps() {
        if gst::init().is_err() {
            return;
        }
        let sound = |channels: i32, rate: i32| refused(&gst::Caps::builder("audio/x-opus").field("channels", channels).field("rate", rate).build());
        assert_eq!(sound(2, 48_000), None);
        assert_eq!(sound(0, 0), None);
        assert!(sound(65, 48_000).is_some());
        assert!(sound(2, -5).is_some());
        let picture = |width: i32, height: i32| refused(&gst::Caps::builder("video/x-vp9").field("width", width).field("height", height).build());
        assert_eq!(picture(7680, 4320), None);
        assert_eq!(picture(15360, 8640), None);
        assert_eq!(picture(0, 0), None);
        assert!(picture(-1, 1).is_some());
        assert!(picture(16_384, 16_384).is_some());
        assert!(picture(65_536, 1).is_some());
        assert_eq!(refused(&gst::Caps::new_empty_simple("video/x-vp9")), None);
    }

    /// Uncompressed, there is no decoder: the converter is the first to have it.
    #[test]
    fn uncompressed_sound_with_too_many_channels() {
        if gst::init().is_err() || gst::ElementFactory::find("audioconvert").is_none() {
            return;
        }
        for (channels, passes) in [(2, true), (256, true), (257, false), (65_535, false)] {
            let converter = gst::ElementFactory::make("audioconvert").build().unwrap();
            watch(&converter);
            let bus = gst::Bus::new();
            converter.set_bus(Some(&bus));
            converter.set_state(gst::State::Playing).unwrap();
            let pad = gst::Pad::builder(gst::PadDirection::Src).name("in").build();
            pad.link(&converter.static_pad("sink").unwrap()).unwrap();
            pad.set_active(true).unwrap();
            pad.push_event(gst::event::StreamStart::new("test"));
            let caps = gst::Caps::builder("audio/x-raw").field("format", "S16LE").field("layout", "interleaved").field("rate", 48_000);
            pad.push_event(gst::event::Caps::new(
                &caps.field("channels", channels).field("channel-mask", gst::Bitmask::new(if channels == 2 { 3 } else { 0 })).build(),
            ));
            let error = bus.pop_filtered(&[gst::MessageType::Error]);
            assert_eq!(error.is_none(), passes, "{channels} channels");
            converter.set_state(gst::State::Null).unwrap();
        }
    }

    /// The decoder is not reached, and the pipeline fails as with any other damaged file.
    #[test]
    fn a_vorbis_decoder_that_would_fall() {
        if gst::init().is_err() || gst::ElementFactory::find("vorbisdec").is_none() {
            return;
        }
        for in_caps in [false, true] {
            let decoder = gst::ElementFactory::make("vorbisdec").build().unwrap();
            watch(&decoder);
            let bus = gst::Bus::new();
            decoder.set_bus(Some(&bus));
            decoder.set_state(gst::State::Playing).unwrap();
            let pad = gst::Pad::builder(gst::PadDirection::Src).name("in").build();
            pad.link(&decoder.static_pad("sink").unwrap()).unwrap();
            pad.set_active(true).unwrap();
            pad.push_event(gst::event::StreamStart::new("test"));
            let buffer = gst::Buffer::from_slice(header(200, 48_000));
            let mut caps = gst::Caps::builder("audio/x-vorbis");
            if in_caps {
                caps = caps.field("streamheader", gst::Array::new([buffer.clone()]));
            }
            pad.push_event(gst::event::Caps::new(&caps.build()));
            pad.push_event(gst::event::Segment::new(&gst::FormattedSegment::<gst::ClockTime>::new()));
            assert_eq!(pad.push(buffer), Err(gst::FlowError::Error));
            let message = bus.pop_filtered(&[gst::MessageType::Error]).expect("an error");
            let gst::MessageView::Error(error) = message.view() else { panic!() };
            assert_eq!(error.error().to_string(), "Vorbis with 200 channels");
            decoder.set_state(gst::State::Null).unwrap();
        }
    }
}
