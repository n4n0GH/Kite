//! `kwebsoundsink`, in a page process: the end of a pipeline whose sound Kite's process plays.

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex, MutexGuard};

use glib::subclass::prelude::*;
use gst_audio::ffi;
use gst_audio::subclass::prelude::*;
use gstreamer as gst;
use gstreamer_audio as gst_audio;
use gstreamer_base::subclass::prelude::*;

use crate::{Answer, Shape, FORGET, MOST, PAUSE, PLAY, RESUME, SAMPLES};

pub(crate) const NAME: &str = "kwebsoundsink";

pub(crate) fn register() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let made = gst::init().map_err(|error| error.to_string()).and_then(|()| {
            gst::Element::register(None, NAME, gst::Rank::NONE, <SoundSink as glib::prelude::StaticType>::static_type()).map_err(|error| error.to_string())
        });
        if let Err(error) = made {
            log::error!("kweb: {NAME} cannot be used: {error}");
        }
    });
}

glib::wrapper! {
    pub struct SoundSink(ObjectSubclass<Sink>)
        @extends gst_audio::AudioSink, gst_audio::AudioBaseSink, gstreamer_base::BaseSink, gst::Element, gst::Object;
}

fn lock<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(|e| e.into_inner())
}

/// The way to Kite's process.
struct Line {
    /// (One lock for writing: a pause is told while samples wait for their answer.)
    writes: Mutex<UnixStream>,
    reads: UnixStream,
}

#[derive(Default)]
struct State {
    line: Option<Arc<Line>>,
    shape: Option<Shape>,
    /// The last answer.
    heard: Answer,
    /// Something was said since all was forgotten.
    any: bool,
    paused: bool,
}

impl State {
    /// (An answer from before the pause may come after it: the clock stands all the same.)
    fn hear(&mut self, answer: Answer) {
        self.heard = if self.paused { Answer { runs: false, ahead: answer.left(), ..answer } } else { answer };
    }
}

#[derive(Default)]
pub struct Sink(Mutex<State>);

#[glib::object_subclass]
impl ObjectSubclass for Sink {
    const NAME: &'static str = "KwebSoundSink";
    type Type = SoundSink;
    type ParentType = gst_audio::AudioSink;

    fn class_init(class: &mut Self::Class) {
        // (What the bindings have no names for.)
        static MORE: ffi::GstAudioSinkClassExtension = ffi::GstAudioSinkClassExtension { clear_all: Some(clear_all) };
        // SAFETY: this type's own class, which begins with its parent's, while it is being made.
        // `extension` is only read, and lives for ever.
        unsafe {
            let class = &mut *std::ptr::from_mut(class).cast::<ffi::GstAudioSinkClass>();
            class.pause = Some(pause);
            class.resume = Some(resume);
            class.stop = Some(stop);
            class.extension = std::ptr::from_ref(&MORE).cast_mut();
        }
    }
}

/// # Safety
/// `sink` is a `kwebsoundsink`.
unsafe fn of<'a>(sink: *mut ffi::GstAudioSink) -> &'a Sink {
    // SAFETY: as promised: GStreamer calls these with the element whose class they are in, which
    // is there until they are done.
    unsafe { &*sink.cast::<<Sink as ObjectSubclass>::Instance>() }.imp()
}
unsafe extern "C" fn pause(sink: *mut ffi::GstAudioSink) {
    // SAFETY: see `of`.
    let sink = unsafe { of(sink) };
    // (It stands still from now on, whatever is still on its way.)
    {
        let mut state = lock(&sink.0);
        // (At the beginning of what is live there is a pause that nothing ends.)
        if !state.any {
            return;
        }
        state.paused = true;
        let heard = state.heard;
        state.hear(heard);
    }
    sink.tell(PAUSE);
}
unsafe extern "C" fn resume(sink: *mut ffi::GstAudioSink) {
    // SAFETY: see `of`.
    let sink = unsafe { of(sink) };
    lock(&sink.0).paused = false;
    sink.tell(RESUME);
}
unsafe extern "C" fn stop(sink: *mut ffi::GstAudioSink) {
    // SAFETY: see `of`.
    unsafe { of(sink) }.forget();
}
unsafe extern "C" fn clear_all(sink: *mut ffi::GstAudioSink) {
    // SAFETY: see `of`.
    unsafe { of(sink) }.forget();
}

impl Sink {
    fn line(&self) -> Option<Arc<Line>> {
        lock(&self.0).line.clone()
    }

    fn tell(&self, letter: u8) {
        if let Some(line) = self.line() {
            let _ = lock(&line.writes).write_all(&[letter]);
        }
    }

    fn forget(&self) {
        let any = {
            let mut state = lock(&self.0);
            state.heard = Answer::default();
            state.paused = false;
            std::mem::take(&mut state.any)
        };
        if any {
            self.tell(FORGET);
        }
    }
}

impl ObjectImpl for Sink {}
impl GstObjectImpl for Sink {}

impl ElementImpl for Sink {
    fn metadata() -> Option<&'static gst::subclass::ElementMetadata> {
        static ABOUT: std::sync::LazyLock<gst::subclass::ElementMetadata> = std::sync::LazyLock::new(|| {
            gst::subclass::ElementMetadata::new("Kite's sound", "Sink/Audio", "Has Kite's process play the sound of a page", "Kite")
        });
        Some(&*ABOUT)
    }

    fn pad_templates() -> &'static [gst::PadTemplate] {
        static PADS: std::sync::LazyLock<Vec<gst::PadTemplate>> = std::sync::LazyLock::new(|| {
            let caps = gst_audio::AudioCapsBuilder::new_interleaved()
                .format_list([gst_audio::AudioFormat::F32le, gst_audio::AudioFormat::S16le])
                .rate_range(*crate::RATES.start() as i32..=*crate::RATES.end() as i32)
                .channels_range(1..=crate::MOST_CHANNELS as i32)
                .build();
            gst::PadTemplate::new("sink", gst::PadDirection::Sink, gst::PadPresence::Always, &caps).into_iter().collect()
        });
        &PADS
    }
}

impl BaseSinkImpl for Sink {}
impl AudioBaseSinkImpl for Sink {}

impl AudioSinkImpl for Sink {
    fn prepare(&self, spec: &mut gst_audio::AudioRingBufferSpec) -> Result<(), gst::LoggableError> {
        let info = spec.audio_info();
        let places =
            info.positions().filter(|_| !info.is_unpositioned()).and_then(|places| gst_audio::AudioChannelPosition::positions_to_mask(places, true).ok());
        let shape = Shape { floats: info.format() == gst_audio::AudioFormat::F32le, rate: info.rate(), channels: info.channels(), places: places.unwrap_or(0) };
        // Pieces of 10 ms, as many as wait in Kite's process and six more. (What is live is
        // played later by as much as all pieces are long, and no more: with fewer of them it
        // would come when its time in Kite's process is past already, and be dropped.)
        let piece = (shape.rate / 100).max(1) * shape.frame() as u32;
        spec.set_segsize((piece as i32).min(MOST as i32));
        spec.set_segtotal((crate::play::AHEAD / 10_000_000) as i32 + 2 + 6);
        let mut state = lock(&self.0);
        let line = PLAY.ask(shape).flatten().and_then(|socket| {
            let socket = UnixStream::from(socket.0);
            Some(Line { reads: socket.try_clone().ok()?, writes: Mutex::new(socket) })
        });
        if line.is_none() {
            log::warn!("kweb: the sound of a page has nowhere to go");
        }
        *state = State { line: line.map(Arc::new), shape: Some(shape), ..Default::default() };
        Ok(())
    }

    fn unprepare(&self) -> Result<(), gst::LoggableError> {
        *lock(&self.0) = State::default();
        Ok(())
    }

    fn open(&self) -> Result<(), gst::LoggableError> {
        Ok(())
    }

    fn close(&self) -> Result<(), gst::LoggableError> {
        Ok(())
    }

    fn write(&self, samples: &[u8]) -> Result<i32, gst::LoggableError> {
        let samples = &samples[..samples.len().min(MOST)];
        let (line, shape) = {
            let mut state = lock(&self.0);
            state.any = true;
            (state.line.clone(), state.shape)
        };
        let Some(shape) = shape else { return Ok(samples.len() as i32) };
        let answer = line.as_ref().and_then(|line| {
            {
                let mut writes = lock(&line.writes);
                let mut head = [SAMPLES; 5];
                head[1..].copy_from_slice(&(samples.len() as u32).to_le_bytes());
                writes.write_all(&head).ok()?;
                writes.write_all(samples).ok()?;
            }
            let mut answer = [0; Answer::LENGTH];
            (&line.reads).read_exact(&mut answer).ok()?;
            Some(Answer::of(&answer))
        });
        match answer {
            Some(answer) => lock(&self.0).hear(answer),
            // (Kite's side is gone, or never was: on without sound, at the speed of one.)
            None => {
                let mut state = lock(&self.0);
                state.line = None;
                state.heard = Answer::default();
                drop(state);
                std::thread::sleep(std::time::Duration::from_nanos(shape.nanoseconds(samples.len())));
            }
        }
        Ok(samples.len() as i32)
    }

    fn delay(&self) -> u32 {
        let state = lock(&self.0);
        let Some(shape) = state.shape else { return 0 };
        (state.heard.left() * u64::from(shape.rate) / 1_000_000_000) as u32
    }

    fn reset(&self) {
        self.forget();
    }
}
