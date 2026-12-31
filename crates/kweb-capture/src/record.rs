//! Recording tracks into a file, for `MediaRecorder`: WebM (VP8 pictures, Opus sound) or
//! Ogg (Opus), packed as they come and handed out piece by piece.

use crate::{lock, Kind, Listener, Track};
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app::{AppSink, AppSinkCallbacks};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Container {
    WebM,
    Ogg,
}

/// What a recording is made as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Format {
    pub container: Container,
    /// VP8 (VP9 would do too; Firefox records none).
    pub pictures: bool,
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
        let names_pictures = codecs.iter().any(|c| matches!(c.as_str(), "vp8" | "vp8.0"));
        if codecs.iter().any(|c| !matches!(c.as_str(), "vp8" | "vp8.0" | "opus")) {
            return None;
        }
        let format = match kind {
            "" => Format { container: if has_pictures { Container::WebM } else { Container::Ogg }, pictures: has_pictures, sound: has_sound },
            "video/webm" => Format { container: Container::WebM, pictures: has_pictures, sound: has_sound },
            "audio/webm" if !names_pictures => Format { container: Container::WebM, pictures: false, sound: true },
            "audio/ogg" | "application/ogg" if !names_pictures => Format { container: Container::Ogg, pictures: false, sound: true },
            _ => return None,
        };
        let elements = if format.pictures { &["vp8enc"][..] } else { &[] };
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
            (Container::WebM, false, _) => "audio/webm; codecs=opus".into(),
            (Container::WebM, true, true) => "video/webm; codecs=\"vp8, opus\"".into(),
            (Container::WebM, true, false) => "video/webm; codecs=vp8".into(),
        }
    }
}

/// What the thread that hands out a recording is told.
enum Word {
    Pause,
    Resume,
    Stop,
    /// All is made (`None`), or why it can't go on.
    Over(Option<String>),
}

pub struct Recorder {
    sources: Vec<(gstreamer_app::AppSrc, Listener)>,
    made: Arc<Mutex<Vec<u8>>>,
    /// (A thread that has come to its end hears no more: nothing starts the pipeline again.)
    tell: Sender<Word>,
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
        let pictures = tracks.iter().find(|t| t.kind() == Kind::Camera && !t.ended()).filter(|_| format.pictures);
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
                let encoder = make("vp8enc")?;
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
        let (tell, told) = channel();
        if let Some(bus) = pipeline.bus() {
            let tell = tell.clone();
            bus.set_sync_handler(move |_, message| {
                match message.view() {
                    gst::MessageView::Error(e) => drop(tell.send(Word::Over(Some(e.error().to_string())))),
                    gst::MessageView::Eos(_) => drop(tell.send(Word::Over(None))),
                    _ => {}
                }
                gst::BusSyncReply::Drop
            });
        }
        let halt = |pipeline: &gst::Pipeline| {
            let _ = pipeline.set_state(gst::State::Null);
            if let Some(bus) = pipeline.bus() {
                bus.unset_sync_handler();
            }
        };
        if let Err(e) = pipeline.set_state(gst::State::Playing) {
            halt(&pipeline);
            return Err(e.to_string());
        }
        // What is made, handed out as asked, until the end of all of it.
        let made_by_now = made.clone();
        std::thread::Builder::new()
            .name("recorder".into())
            .spawn(move || {
                let mut next = every.map(|pace| Instant::now() + pace);
                let mut stopping = false;
                let outcome = loop {
                    let word = match next {
                        Some(when) => told.recv_timeout(when.saturating_duration_since(Instant::now())),
                        None => told.recv().map_err(|_| RecvTimeoutError::Disconnected),
                    };
                    match word {
                        Ok(Word::Over(outcome)) => break outcome,
                        Ok(Word::Pause) if !stopping => drop(pipeline.set_state(gst::State::Paused)),
                        Ok(Word::Resume) if !stopping => drop(pipeline.set_state(gst::State::Playing)),
                        Ok(Word::Pause | Word::Resume) => {}
                        Ok(Word::Stop) | Err(RecvTimeoutError::Disconnected) => {
                            (stopping, next) = (true, None);
                            // (One that rests never comes to the end of its stream.)
                            let _ = pipeline.set_state(gst::State::Playing);
                        }
                        Err(RecvTimeoutError::Timeout) => {
                            next = every.map(|pace| Instant::now() + pace);
                            let piece = std::mem::take(&mut *lock(&made_by_now));
                            if !piece.is_empty() {
                                give(piece);
                            }
                        }
                    }
                };
                halt(&pipeline);
                give(std::mem::take(&mut *lock(&made_by_now)));
                ended(outcome);
            })
            .map_err(|e| e.to_string())?;
        Ok(Self { sources, made, tell })
    }

    /// What has been made since it was last asked (`requestData()`).
    pub fn take(&self) -> Vec<u8> {
        std::mem::take(&mut *lock(&self.made))
    }

    pub fn pause(&self) {
        let _ = self.tell.send(Word::Pause);
    }
    pub fn resume(&self) {
        let _ = self.tell.send(Word::Resume);
    }

    /// The end: what is still on its way is packed, handed out, and `ended` told.
    pub fn stop(&self) {
        for (source, _) in &self.sources {
            let _ = source.end_of_stream();
        }
        let _ = self.tell.send(Word::Stop);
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
