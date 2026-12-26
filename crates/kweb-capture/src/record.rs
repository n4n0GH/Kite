//! Recording tracks into a file, for `MediaRecorder`: WebM (VP8 or VP9 pictures, Opus sound) or
//! Ogg (Opus), packed as they come and handed out piece by piece.

use crate::{Kind, Listener, Track};
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app::{AppSink, AppSinkCallbacks};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Container {
    WebM,
    Ogg,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pictures {
    Vp8,
    Vp9,
}

/// What a recording is made as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Format {
    pub container: Container,
    pub pictures: Option<Pictures>,
    pub sound: bool,
}

impl Format {
    /// Of a type as pages give it (`video/webm;codecs="vp8, opus"`), for these tracks: None if it
    /// can't be made. An empty type is Firefox's choice.
    pub fn of(mime: &str, has_pictures: bool, has_sound: bool) -> Option<Self> {
        let mime = mime.trim().to_ascii_lowercase();
        let (kind, parameters) = mime.split_once(';').map_or((&*mime, ""), |(kind, rest)| (kind.trim(), rest));
        let codecs: Vec<String> = parameters
            .split(';')
            .filter_map(|p| p.trim().strip_prefix("codecs="))
            .flat_map(|list| list.trim_matches(['"', '\'']).split(',').map(|c| c.trim().to_owned()).collect::<Vec<_>>())
            .collect();
        let pictures_named = codecs.iter().find_map(|c| match c.as_str() {
            "vp8" | "vp8.0" => Some(Pictures::Vp8),
            "vp9" | "vp9.0" => Some(Pictures::Vp9),
            _ => None,
        });
        // (VP9 too would do; Firefox records none.)
        if codecs.iter().any(|c| !matches!(c.as_str(), "vp8" | "vp8.0" | "opus")) {
            return None;
        }
        let format = match kind {
            "" => Format {
                container: if has_pictures { Container::WebM } else { Container::Ogg },
                pictures: has_pictures.then_some(Pictures::Vp8),
                sound: has_sound,
            },
            "video/webm" => Format { container: Container::WebM, pictures: has_pictures.then(|| pictures_named.unwrap_or(Pictures::Vp8)), sound: has_sound },
            "audio/webm" if pictures_named.is_none() => Format { container: Container::WebM, pictures: None, sound: true },
            "audio/ogg" | "application/ogg" if pictures_named.is_none() => Format { container: Container::Ogg, pictures: None, sound: true },
            _ => return None,
        };
        let elements = match format.pictures {
            Some(Pictures::Vp8) => &["vp8enc"][..],
            Some(Pictures::Vp9) => &["vp9enc"],
            None => &[],
        };
        let mux = if format.container == Container::WebM { "webmmux" } else { "oggmux" };
        // (Asked before anything else of GStreamer, it ended the page's process.)
        let all_there = gst::init().is_ok()
            && [mux, "opusenc", "audioconvert", "audioresample", "videoconvert"].iter().chain(elements).all(|name| gst::ElementFactory::find(name).is_some());
        all_there.then_some(format)
    }

    /// As Firefox writes it.
    pub fn mime(&self) -> String {
        match (self.container, self.pictures, self.sound) {
            (Container::Ogg, ..) => "audio/ogg; codecs=opus".into(),
            (Container::WebM, None, _) => "audio/webm; codecs=opus".into(),
            (Container::WebM, Some(p), sound) => {
                let name = if p == Pictures::Vp8 { "vp8" } else { "vp9" };
                if sound {
                    format!("video/webm; codecs=\"{name}, opus\"")
                } else {
                    format!("video/webm; codecs={name}")
                }
            }
        }
    }
}

fn lock<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(|e| e.into_inner())
}

pub struct Recorder {
    pipeline: gst::Pipeline,
    sources: Vec<(gstreamer_app::AppSrc, Listener)>,
    made: Arc<Mutex<Vec<u8>>>,
    stop: Mutex<Option<Sender<()>>>,
}

impl Recorder {
    /// Records the tracks; `every` hands out what has been made at such a pace, `ended` is told once
    /// it is all made (`None`), or why it couldn't go on.
    pub fn start(
        tracks: &[Track],
        format: Format,
        bits: (Option<u32>, Option<u32>),
        every: Option<Duration>,
        give: Box<dyn Fn(Vec<u8>) + Send>,
        ended: Box<dyn FnOnce(Option<String>) + Send>,
    ) -> Result<Self, String> {
        gst::init().map_err(|e| e.to_string())?;
        let make = |name: &str| gst::ElementFactory::make(name).build().map_err(|e| format!("{name}: {e}"));
        let pipeline = gst::Pipeline::new();
        let mux = make(if format.container == Container::WebM { "webmmux" } else { "oggmux" })?;
        if format.container == Container::WebM {
            mux.set_property("streamable", true);
        }
        let sink = AppSink::builder().sync(false).build();
        sink.set_property("async", false);
        pipeline.add_many([&mux, sink.upcast_ref()]).map_err(|e| e.to_string())?;
        mux.link(&sink).map_err(|e| e.to_string())?;
        let mut sources = Vec::new();
        let pictures = tracks.iter().find(|t| t.kind() == Kind::Camera && !t.ended()).filter(|_| format.pictures.is_some());
        let sound = tracks.iter().find(|t| t.kind() == Kind::Microphone && !t.ended()).filter(|_| format.sound);
        for track in pictures.into_iter().chain(sound) {
            let (source, listener) = track.listen();
            let mut chain: Vec<gst::Element> = vec![source.clone().upcast()];
            let queue = gst::ElementFactory::make("queue")
                .property("max-size-buffers", 0u32)
                .property("max-size-bytes", 0u32)
                .property("max-size-time", 2_000_000_000u64);
            chain.push(queue.build().map_err(|e| e.to_string())?);
            if track.kind() == Kind::Camera {
                chain.push(make("videoconvert")?);
                let encoder = make(if format.pictures == Some(Pictures::Vp9) { "vp9enc" } else { "vp8enc" })?;
                encoder.set_property("deadline", 1i64);
                encoder.set_property("cpu-used", 8i32);
                encoder.set_property("lag-in-frames", 0i32);
                encoder.set_property("target-bitrate", bits.0.unwrap_or(2_500_000).clamp(100_000, 8_000_000) as i32);
                encoder.set_property("keyframe-max-dist", 60i32);
                encoder.set_property("threads", 2i32);
                chain.push(encoder);
            } else {
                chain.extend([make("audioconvert")?, make("audioresample")?]);
                let encoder = make("opusenc")?;
                encoder.set_property("bitrate", bits.1.unwrap_or(128_000).clamp(6_000, 510_000) as i32);
                chain.push(encoder);
            }
            pipeline.add_many(&chain).map_err(|e| e.to_string())?;
            gst::Element::link_many(&chain).map_err(|e| e.to_string())?;
            chain.last().unwrap_or(&mux).link(&mux).map_err(|e| format!("not in this container: {e}"))?;
            sources.push((source, listener));
        }
        if sources.is_empty() {
            return Err("nothing to record".into());
        }
        let made: Arc<Mutex<Vec<u8>>> = Arc::default();
        let into = made.clone();
        sink.set_callbacks(
            AppSinkCallbacks::builder()
                .new_sample(move |sink| {
                    let sample = sink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                    if let Some(map) = sample.buffer().and_then(|b| b.map_readable().ok()) {
                        lock(&into).extend_from_slice(&map);
                    }
                    Ok(gst::FlowSuccess::Ok)
                })
                .build(),
        );
        pipeline.set_state(gst::State::Playing).map_err(|e| e.to_string())?;
        // What is made, handed out as asked, until the end of all of it.
        let (stop, stopping) = channel::<()>();
        let (bus, made_by_now, pipeline_end) = (pipeline.bus(), made.clone(), pipeline.clone());
        std::thread::Builder::new()
            .name("recorder".into())
            .spawn(move || {
                let pace = every.unwrap_or(Duration::from_millis(250));
                let mut asked_to_stop = false;
                let outcome = loop {
                    if let Some(message) =
                        bus.as_ref().and_then(|bus| bus.timed_pop_filtered(gst::ClockTime::from_mseconds(5), &[gst::MessageType::Eos, gst::MessageType::Error]))
                    {
                        match message.view() {
                            gst::MessageView::Error(e) => break Some(e.error().to_string()),
                            _ => break None,
                        }
                    }
                    match stopping.recv_timeout(if asked_to_stop { Duration::from_millis(5) } else { pace }) {
                        Ok(()) | Err(RecvTimeoutError::Disconnected) if !asked_to_stop => asked_to_stop = true,
                        _ => {}
                    }
                    if every.is_some() && !asked_to_stop {
                        let piece = std::mem::take(&mut *lock(&made_by_now));
                        if !piece.is_empty() {
                            give(piece);
                        }
                    }
                };
                let _ = pipeline_end.set_state(gst::State::Null);
                give(std::mem::take(&mut *lock(&made_by_now)));
                ended(outcome);
            })
            .map_err(|e| e.to_string())?;
        Ok(Self { pipeline, sources, made, stop: Mutex::new(Some(stop)) })
    }

    /// What has been made since it was last asked (`requestData()`).
    pub fn take(&self) -> Vec<u8> {
        std::mem::take(&mut *lock(&self.made))
    }

    pub fn pause(&self) {
        let _ = self.pipeline.set_state(gst::State::Paused);
    }
    pub fn resume(&self) {
        let _ = self.pipeline.set_state(gst::State::Playing);
    }

    /// The end: what is still on its way is packed, handed out, and `ended` told.
    pub fn stop(&self) {
        for (source, _) in &self.sources {
            let _ = source.end_of_stream();
        }
        if let Some(stop) = lock(&self.stop).take() {
            let _ = stop.send(());
        }
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn types() {
        let _ = gst::init();
        let of = |mime, pictures, sound| Format::of(mime, pictures, sound).map(|f| f.mime());
        assert_eq!(of("", true, true).as_deref(), Some("video/webm; codecs=\"vp8, opus\""));
        assert_eq!(of("", false, true).as_deref(), Some("audio/ogg; codecs=opus"));
        assert_eq!(of("video/webm;codecs=vp9", true, false), None);
        assert_eq!(of("audio/webm", false, true).as_deref(), Some("audio/webm; codecs=opus"));
        assert_eq!(of("video/mp4", true, true), None);
        assert_eq!(of("video/webm;codecs=h264", true, false), None);
        assert_eq!(of("audio/ogg;codecs=vp8", false, true), None);
    }
}
