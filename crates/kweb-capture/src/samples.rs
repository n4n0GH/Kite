//! What a track sounds like, as plain numbers, for those that work with it themselves
//! (`SpeechRecognition`).

use crate::{Kind, Listener, Track};
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app::{AppSink, AppSinkCallbacks};
use std::sync::{Arc, Mutex};

/// A track's sound, for as long as this is there. (Dropped, it is waited for until nobody is
/// told anything any more: not to be done where `heard` runs, nor while holding what it wants.)
pub struct Samples {
    pipeline: gst::Pipeline,
    _listener: Listener,
}

impl Samples {
    /// Has `heard` called with what comes: one channel, `rate` numbers a second from -1 to 1. With
    /// nothing at the track's end, once. (On a thread of its own.)
    pub fn of(track: &Track, rate: u32, heard: impl FnMut(Option<&[f32]>) + Send + 'static) -> Result<Self, String> {
        if track.kind() != Kind::Microphone {
            return Err("not a sound".into());
        }
        gst::init().map_err(|e| e.to_string())?;
        let make = |name: &str| gst::ElementFactory::make(name).build().map_err(|e| format!("{name}: {e}"));
        let pipeline = gst::Pipeline::new();
        let (source, listener) = track.listen();
        // (What is slow behind `heard` is not to lose anything of it for a while.)
        let queue = gst::ElementFactory::make("queue")
            .property("max-size-buffers", 0u32)
            .property("max-size-bytes", 0u32)
            .property("max-size-time", 5_000_000_000u64)
            .build()
            .map_err(|e| format!("queue: {e}"))?;
        let (convert, resample) = (make("audioconvert")?, make("audioresample")?);
        let caps = gst::Caps::builder("audio/x-raw")
            .field("format", if cfg!(target_endian = "little") { "F32LE" } else { "F32BE" })
            .field("rate", rate as i32)
            .field("channels", 1i32)
            .field("layout", "interleaved")
            .build();
        let sink = AppSink::builder().sync(false).caps(&caps).build();
        sink.set_property("async", false);
        let chain: [&gst::Element; 5] = [source.upcast_ref(), &queue, &convert, &resample, sink.upcast_ref()];
        pipeline.add_many(chain).map_err(|e| e.to_string())?;
        gst::Element::link_many(chain).map_err(|e| e.to_string())?;
        let (heard, mut room) = (Arc::new(Mutex::new(heard)), Vec::new());
        let at_end = heard.clone();
        sink.set_callbacks(
            AppSinkCallbacks::builder()
                .new_sample(move |sink| {
                    let sample = sink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                    if let Some(map) = sample.buffer().and_then(|buffer| buffer.map_readable().ok()) {
                        room.clear();
                        room.extend(map.chunks_exact(4).map(|bytes| f32::from_ne_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])));
                        crate::lock(&heard)(Some(&room));
                    }
                    Ok(gst::FlowSuccess::Ok)
                })
                .eos(move |_| crate::lock(&at_end)(None))
                .build(),
        );
        let this = Self { pipeline, _listener: listener };
        this.pipeline.set_state(gst::State::Playing).map_err(|e| e.to_string())?;
        Ok(this)
    }
}

impl Drop for Samples {
    fn drop(&mut self) {
        let _ = self.pipeline.set_state(gst::State::Null);
    }
}
