//! In Kite's process: plays what comes through a socket. Nothing but numbers and samples is
//! taken from the page's side, and each stream has a thread and a pipeline of its own.

use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use gst::prelude::*;
use gst_app::AppSrc;
use gst_audio::{AudioChannelPosition, AudioFormat, AudioInfo};
use gstreamer as gst;
use gstreamer_app as gst_app;
use gstreamer_audio as gst_audio;
use kweb_bridge::Handed;

use crate::{now, Answer, Shape, FORGET, MOST, PAUSE, RESUME, SAMPLES};

/// How much waits here to be heard, in nanoseconds. More would be heard later than need be, less
/// might come too late when the computer is busy.
pub(crate) const AHEAD: u64 = 120_000_000;
/// How much may wait at the very most, also while it is paused, in nanoseconds.
const MOST_WAITING: u64 = 30_000_000_000;
/// How much of that the sound server's sink has. (It begins to play when it has it all: that is
/// GStreamer's way, whose own 200 ms would never come together here.)
const SINK: Duration = Duration::from_millis(90);
/// What there is before the first sample after a gap.
const BEGINS: u64 = 25_000_000;
/// At once, of all pages.
const MOST_STREAMS: u32 = 400;
static STREAMS: AtomicU32 = AtomicU32::new(0);

pub(crate) fn begin(shape: Shape) -> Option<Handed> {
    if !shape.is_sound() || STREAMS.load(Ordering::Relaxed) >= MOST_STREAMS {
        return None;
    }
    let (ours, theirs) = UnixStream::pair().ok()?;
    STREAMS.fetch_add(1, Ordering::Relaxed);
    let started = std::thread::Builder::new().name("kweb-sound".into()).spawn(move || {
        Stream::new(ours, shape).run();
        STREAMS.fetch_sub(1, Ordering::Relaxed);
    });
    if started.is_err() {
        STREAMS.fetch_sub(1, Ordering::Relaxed);
        return None;
    }
    Some(Handed(theirs.into()))
}

/// A connection to the sound server that stays: GStreamer's `pulsesink` can hang when the last
/// one goes while another comes (Servo's workaround, for
/// <https://gitlab.freedesktop.org/gstreamer/gstreamer/-/merge_requests/12194>).
fn keep_connection() {
    static KEPT: std::sync::OnceLock<Option<gst::Element>> = std::sync::OnceLock::new();
    if std::env::var_os("KWEB_AUDIO_SINK").is_none() {
        KEPT.get_or_init(|| {
            let sink = gst::ElementFactory::make("pulsesink").build().ok()?;
            sink.set_state(gst::State::Ready).ok()?;
            Some(sink)
        });
    }
}

struct Stream {
    socket: UnixStream,
    shape: Shape,
    output: Option<Output>,
    /// When to try again, after the output failed.
    again: Option<Instant>,
    paused: bool,
}

struct Output {
    pipeline: gst::Pipeline,
    source: AppSrc,
    /// The time in the pipeline at which all it was given will have been played.
    until: u64,
    /// The next samples do not follow the last.
    gap: bool,
}

impl Drop for Output {
    fn drop(&mut self) {
        let _ = self.pipeline.set_state(gst::State::Null);
    }
}

impl Stream {
    fn new(socket: UnixStream, shape: Shape) -> Self {
        Self { socket, shape, output: None, again: None, paused: false }
    }

    /// Until the page's side is gone.
    fn run(mut self) {
        if gst::init().is_err() {
            return;
        }
        keep_connection();
        let mut samples = Vec::new();
        loop {
            let mut letter = [0];
            if self.socket.read_exact(&mut letter).is_err() {
                return;
            }
            let done = if letter[0] == SAMPLES { self.samples(&mut samples) } else { self.told(letter[0]) };
            if done.is_none() {
                return;
            }
        }
    }

    fn told(&mut self, letter: u8) -> Option<()> {
        match letter {
            PAUSE => {
                self.paused = true;
                self.set(gst::State::Paused);
            }
            RESUME => {
                self.paused = false;
                self.set(gst::State::Playing);
            }
            FORGET => {
                self.paused = false;
                if let Some(output) = &mut self.output {
                    // (The stream at the sound server ends, not the connection.)
                    let _ = output.pipeline.set_state(gst::State::Ready);
                    output.until = 0;
                    output.gap = true;
                }
            }
            _ => return None,
        }
        Some(())
    }

    fn set(&self, state: gst::State) {
        if let Some(output) = self.output.as_ref().filter(|output| output.until > 0) {
            let _ = output.pipeline.set_state(state);
        }
    }

    fn samples(&mut self, samples: &mut Vec<u8>) -> Option<()> {
        let mut length = [0; 4];
        self.socket.read_exact(&mut length).ok()?;
        let length = u32::from_le_bytes(length) as usize;
        if length == 0 || length > MOST || length % self.shape.frame() != 0 {
            return None;
        }
        samples.resize(length, 0);
        self.socket.read_exact(samples).ok()?;
        self.look_after_output();
        let lasts = self.shape.nanoseconds(length);
        let Some(output) = &mut self.output else {
            // (No sound, at the speed of one.)
            std::thread::sleep(Duration::from_nanos(lasts));
            return self.answer(Answer { runs: false, ahead: 0, at: now() });
        };
        // (Whoever writes waits for the answers, and stops when there is enough. One that doesn't
        // would fill the memory.)
        if self.shape.nanoseconds(output.source.current_level_bytes() as usize) > MOST_WAITING {
            log::warn!("kweb: a page's sound comes faster than it is played");
            return None;
        }
        output.push(samples, lasts);
        if !self.paused {
            self.set(gst::State::Playing);
        }
        // Answered once there is room for more; at once if something else is said meanwhile,
        // which may be that this is not to be waited for.
        loop {
            let answer = self.output.as_ref()?.answer(self.paused);
            if self.paused || answer.ahead <= AHEAD {
                return self.answer(answer);
            }
            let wait = if answer.runs { (answer.ahead - AHEAD).max(1_000_000) } else { 5_000_000 };
            if self.is_told_something(Duration::from_nanos(wait)) {
                return self.answer(self.output.as_ref()?.answer(self.paused));
            }
            if self.output.as_ref().is_some_and(Output::has_failed) {
                self.look_after_output();
                return self.answer(Answer { runs: false, ahead: 0, at: now() });
            }
        }
    }

    fn answer(&mut self, answer: Answer) -> Option<()> {
        self.socket.write_all(&answer.bytes()).ok()
    }

    /// Whether there is something to read, or the other side is gone, within a time.
    fn is_told_something(&self, wait: Duration) -> bool {
        let mut asked = libc::pollfd { fd: self.socket.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        let wait = wait.as_micros().div_ceil(1000).min(50) as libc::c_int;
        // SAFETY: one structure, as is said, with a descriptor that is open.
        unsafe { libc::poll(&mut asked, 1, wait) > 0 }
    }

    /// Makes the output, or another if it has failed (the sound server went away): now and then.
    fn look_after_output(&mut self) {
        if self.output.as_ref().is_some_and(Output::has_failed) {
            self.output = None;
            self.again = Some(Instant::now() + Duration::from_secs(2));
        }
        if self.output.is_none() && self.again.is_none_or(|again| again <= Instant::now()) {
            match Output::new(&self.shape) {
                Ok(output) => self.output = Some(output),
                Err(error) => {
                    log::warn!("kweb: no sound: {error}");
                    self.again = Some(Instant::now() + Duration::from_secs(10));
                }
            }
        }
    }
}

/// Sets how much a sink of a sound server's has at a time.
fn shorten(element: &gst::Element) {
    if element.is::<gst_audio::AudioBaseSink>() {
        element.set_property("buffer-time", SINK.as_micros() as i64);
        element.set_property("latency-time", 10_000i64);
    }
}

impl Output {
    fn new(shape: &Shape) -> Result<Self, glib::BoolError> {
        let format = if shape.floats { AudioFormat::F32le } else { AudioFormat::S16le };
        let mut places = [AudioChannelPosition::None; crate::MOST_CHANNELS as usize];
        let places = &mut places[..shape.channels as usize];
        let mut info = AudioInfo::builder(format, shape.rate, shape.channels);
        if shape.places != 0 && AudioChannelPosition::positions_from_mask(shape.places, places).is_ok() {
            info = info.positions(places);
        }
        let caps = info.build()?.to_caps()?;
        let source = AppSrc::builder().caps(&caps).format(gst::Format::Time).max_bytes(0).build();
        let make = |name: &str| gst::ElementFactory::make(name).build();
        let sink = gst::parse::bin_from_description(&crate::output(), true).map_err(|error| glib::bool_error!("{error}"))?;
        let chain = [source.clone().upcast(), make("audioconvert")?, make("audioresample")?, sink.upcast()];
        let pipeline = gst::Pipeline::new();
        // (The sink may be one that finds the right one first.)
        pipeline.connect_deep_element_added(|_, _, element| shorten(element));
        pipeline.add_many(&chain)?;
        pipeline.iterate_recurse().into_iter().flatten().for_each(|element| shorten(&element));
        gst::Element::link_many(&chain)?;
        Ok(Self { pipeline, source, until: 0, gap: true })
    }

    /// The pipeline's time; None while it does not run (it is the sink's: before the first sample
    /// is heard it stands at 0).
    fn time(&self) -> Option<u64> {
        let plays = self.pipeline.current_state() == gst::State::Playing;
        plays.then(|| self.pipeline.current_running_time().map(gst::ClockTime::nseconds)).flatten().filter(|time| *time > 0)
    }

    fn push(&mut self, samples: &[u8], lasts: u64) {
        let time = self.time().unwrap_or(0);
        if self.until <= time {
            self.until = if time == 0 { 0 } else { time + BEGINS };
            self.gap = true;
        }
        let mut buffer = gst::Buffer::from_slice(samples.to_vec());
        if let Some(buffer) = buffer.get_mut() {
            buffer.set_pts(gst::ClockTime::from_nseconds(self.until));
            buffer.set_duration(gst::ClockTime::from_nseconds(lasts));
            if std::mem::take(&mut self.gap) {
                buffer.set_flags(gst::BufferFlags::DISCONT);
            }
        }
        self.until += lasts;
        let _ = self.source.push_buffer(buffer);
    }

    fn answer(&self, paused: bool) -> Answer {
        let time = self.time();
        Answer { runs: time.is_some() && !paused, ahead: self.until.saturating_sub(time.or_else(|| self.stands_at()).unwrap_or(0)), at: now() }
    }

    /// The pipeline's time while it is paused.
    fn stands_at(&self) -> Option<u64> {
        Some(self.pipeline.start_time()?.nseconds())
    }

    fn has_failed(&self) -> bool {
        let Some(bus) = self.pipeline.bus() else { return false };
        while let Some(message) = bus.pop() {
            if let gst::MessageView::Error(error) = message.view() {
                log::warn!("kweb: the sound stopped: {} ({:?})", error.error(), error.debug());
                return true;
            }
        }
        false
    }
}
