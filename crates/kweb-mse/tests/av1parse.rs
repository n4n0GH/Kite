//! kweb's copy of GStreamer's AV1 parser, `kwebav1parse` (gst-mse/kweb/av1parse).
//!
//! GStreamer's own `av1parse` ends the program on a temporal unit that it cuts into frames
//! when a part after a frame it has sent on is damaged (an assertion in its parser base:
//! Kite 1.1.2 ended so on a video, 2026-12-17). Here a clip's temporal units with more than
//! one frame are damaged that way, after their first frame, and go through the copy as a
//! player's pipeline has them go to a decoder that takes frames (vaav1dec): the stream
//! ends as streams end, with the frames before the damage and the units after it.
//!
//! The clip (tests/data/av1-testsrc-64x48.ivf, 2.8 KB) is ffmpeg's test picture, 24 frames
//! of 64×48 in AV1 by libaom with alternate reference frames, so that some temporal units
//! hold two or three frames:
//! `ffmpeg -f lavfi -i testsrc2=size=64x48:rate=10 -frames:v 24 -c:v libaom-av1 -cpu-used 8
//! -lag-in-frames 16 -auto-alt-ref 1 -b:v 50k av1-testsrc-64x48.ivf`.

use gstreamer as gst;
use gstreamer::prelude::*;

/// The clip's temporal units, as IVF has them: (presentation number, bytes).
fn temporal_units() -> Vec<(u64, Vec<u8>)> {
    let data = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/av1-testsrc-64x48.ivf")).unwrap();
    assert_eq!(&data[..4], b"DKIF");
    let mut at = u16::from_le_bytes([data[6], data[7]]) as usize;
    let mut units = Vec::new();
    while at + 12 <= data.len() {
        let size = u32::from_le_bytes(data[at..at + 4].try_into().unwrap()) as usize;
        let pts = u64::from_le_bytes(data[at + 4..at + 12].try_into().unwrap());
        units.push((pts, data[at + 12..at + 12 + size].to_vec()));
        at += 12 + size;
    }
    units
}

/// The OBUs of a temporal unit: (where it starts, its type).
fn obus(unit: &[u8]) -> Vec<(usize, u8)> {
    let leb128 = |at: usize| {
        let (mut value, mut n) = (0usize, 0);
        loop {
            let byte = unit[at + n];
            value |= ((byte & 0x7f) as usize) << (7 * n);
            n += 1;
            if byte & 0x80 == 0 {
                return (value, n);
            }
        }
    };
    let mut list = Vec::new();
    let mut at = 0;
    while at < unit.len() {
        let header = unit[at];
        let (kind, extension, has_size) = ((header >> 3) & 15, (header >> 2) & 1, (header >> 1) & 1);
        let after = at + 1 + extension as usize;
        let (size, n) = if has_size == 1 { leb128(after) } else { (unit.len() - after, 0) };
        list.push((at, kind));
        at = after + n + size;
    }
    list
}

/// Frame OBUs (frame header 3, frame 6).
fn frames(unit: &[u8]) -> Vec<usize> {
    obus(unit).into_iter().filter(|(_, kind)| *kind == 3 || *kind == 6).map(|(at, _)| at).collect()
}

/// The temporal units through `parser` to frames, pushed one by one; what came out (each
/// frame's bytes) and whether the stream ended as streams end (EOS, no error).
fn parse(parser: &str, units: &[(u64, Vec<u8>)]) -> (Vec<Vec<u8>>, bool) {
    let pipeline = gst::parse::launch(&format!(
        "appsrc name=in format=time caps=video/x-av1,stream-format=obu-stream,alignment=tu \
         ! {parser} ! video/x-av1,stream-format=obu-stream,alignment=frame \
         ! appsink name=out sync=false emit-signals=false"
    ))
    .unwrap()
    .downcast::<gst::Pipeline>()
    .unwrap();
    let source = pipeline.by_name("in").unwrap();
    let sink = pipeline.by_name("out").unwrap();
    pipeline.set_state(gst::State::Playing).unwrap();
    for (pts, bytes) in units {
        let mut buffer = gst::Buffer::from_mut_slice(bytes.clone());
        buffer.get_mut().unwrap().set_pts(gst::ClockTime::from_mseconds(pts * 100));
        let flow: gst::FlowReturn = source.emit_by_name("push-buffer", &[&buffer]);
        assert_eq!(flow, gst::FlowReturn::Ok, "pushing a temporal unit");
    }
    let _: gst::FlowReturn = source.emit_by_name("end-of-stream", &[]);
    let mut out = Vec::new();
    while let Some(sample) = sink.emit_by_name::<Option<gst::Sample>>("try-pull-sample", &[&gst::ClockTime::from_seconds(5)]) {
        out.push(sample.buffer().unwrap().map_readable().unwrap().to_vec());
    }
    let bus = pipeline.bus().unwrap();
    let ended = match bus.timed_pop_filtered(gst::ClockTime::from_seconds(5), &[gst::MessageType::Eos, gst::MessageType::Error]) {
        Some(message) => match message.view() {
            gst::MessageView::Eos(_) => true,
            gst::MessageView::Error(error) => panic!("{parser}: {} ({:?})", error.error(), error.debug()),
            _ => false,
        },
        None => false,
    };
    pipeline.set_state(gst::State::Null).unwrap();
    (out, ended)
}

fn init() -> bool {
    gst::init().unwrap();
    kweb_mse::register_parsers().unwrap();
    // (Without GStreamer's AV1 bitstream library and appsrc there is nothing to test with.)
    ["appsrc", "appsink"].iter().all(|name| gst::ElementFactory::find(name).is_some())
}

#[test]
fn a_damaged_frame_after_a_good_one_ends_nothing() {
    if !init() {
        eprintln!("no appsrc/appsink: not tested");
        return;
    }
    let mut units = temporal_units();
    assert_eq!(units.len(), 24);
    let intact = parse("kwebav1parse", &units);
    assert!(intact.1, "the intact clip ends");
    assert!(intact.0.len() >= 24, "a frame out for each shown one at least: {}", intact.0.len());

    // The second frame of each unit that has more than one, damaged (its OBU's forbidden bit set).
    let mut damaged = 0;
    for (_, unit) in units.iter_mut().skip(4) {
        if let Some(&second) = frames(unit).get(1) {
            unit[second] |= 0x80;
            damaged += 1;
        }
    }
    assert!(damaged >= 2, "the clip has units of several frames: {damaged}");
    let (out, ended) = parse("kwebav1parse", &units);
    assert!(ended, "the damaged clip ends as streams end");
    assert!(out.len() < intact.0.len(), "what was damaged is left out: {} of {}", out.len(), intact.0.len());
    assert!(out.len() >= intact.0.len() - 3 * damaged, "and not much more: {} of {}", out.len(), intact.0.len());
}

#[test]
fn the_copy_parses_as_gstreamers_own_does() {
    if !init() || gst::ElementFactory::find("av1parse").is_none() {
        eprintln!("no av1parse: not compared");
        return;
    }
    let units = temporal_units();
    let ours = parse("kwebav1parse", &units);
    let theirs = parse("av1parse", &units);
    assert!(ours.1 && theirs.1);
    assert_eq!(ours.0, theirs.0, "the same frames, byte for byte");
}

#[test]
fn players_take_the_copy_alone() {
    init();
    let caps = gst::Caps::builder("video/x-av1").field("stream-format", "obu-stream").field("alignment", "tu").build();
    let parsers = gst::ElementFactory::factories_with_type(gst::ElementFactoryType::PARSER, gst::Rank::MARGINAL);
    let mut parsers: Vec<_> = parsers.into_iter().filter(|f| f.can_sink_any_caps(&caps)).collect();
    parsers.sort_by_key(|f| std::cmp::Reverse(f.rank()));
    let names: Vec<String> = parsers.iter().map(|f| f.name().to_string()).collect();
    assert_eq!(names, ["kwebav1parse"], "the only AV1 parser players pick: GStreamer's would follow it");
}
