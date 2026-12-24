//! What pages play. A page process has no way to the sound server (whoever has one can also
//! hear what the microphone hears): what is to be heard goes to Kite's process, ready mixed and
//! at the volume the page plays it, and is played there.
//!
//! In a page process the end of a player's pipeline is `kwebsoundsink` ([`sink`]), a sink like
//! any of GStreamer's, with a clock that goes by what is heard. It writes to a socket Kite's
//! process gives it, piece by piece; each is answered, once there is room, with the time it will
//! be heard until ([`play`]). Without page processes the pipeline ends at the sound server.

mod play;
mod sink;

use kweb_bridge::{Handed, Known, Question, Role};
use serde::{Deserialize, Serialize};

/// `KWEB_AUDIO_SINK` names what the sound goes to in place of the system's output, as the
/// description of a pipeline: for tests, which are not to be heard ("fakesink sync=true" plays
/// to nowhere, at the speed it would be heard).
pub(crate) fn output() -> String {
    std::env::var("KWEB_AUDIO_SINK").unwrap_or_else(|_| "autoaudiosink".to_owned())
}

/// What a page's sound goes to, as the description of a pipeline.
pub fn description() -> String {
    if kweb_bridge::role() == Role::Page {
        sink::register();
        return sink::NAME.to_owned();
    }
    output()
}

/// What the samples are like.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Shape {
    pub floats: bool,
    pub rate: u32,
    pub channels: u32,
    /// Which loudspeakers they are for, as GStreamer has it; 0: none in particular.
    pub places: u64,
}

pub(crate) const RATES: std::ops::RangeInclusive<u32> = 4000..=384_000;
pub(crate) const MOST_CHANNELS: u32 = 8;

impl Shape {
    pub(crate) fn frame(&self) -> usize {
        self.channels as usize * if self.floats { 4 } else { 2 }
    }

    pub(crate) fn nanoseconds(&self, bytes: usize) -> u64 {
        (bytes / self.frame()) as u64 * 1_000_000_000 / u64::from(self.rate)
    }

    pub(crate) fn is_sound(&self) -> bool {
        RATES.contains(&self.rate) && (1..=MOST_CHANNELS).contains(&self.channels)
    }
}

/// A page asks to play something: it gets the socket.
pub(crate) static PLAY: Question<Shape, Option<Handed>> = Question::with("play a sound", play::begin);

pub fn known(known: &mut Known) {
    known.heard.push(&PLAY);
}

/// What goes from the page to Kite's process: a letter, and a length for `SAMPLES`.
pub(crate) const SAMPLES: u8 = b's';
pub(crate) const PAUSE: u8 = b'p';
pub(crate) const RESUME: u8 = b'r';
/// All that has not been heard yet is not to be.
pub(crate) const FORGET: u8 = b'f';
/// The most samples at a time, in bytes.
pub(crate) const MOST: usize = 1 << 20;

/// The answer to samples: whether they are being played, and in how many nanoseconds the last of
/// them will have been heard if they are, or how much is waiting if not; and when that was, by
/// the clock all processes share.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Answer {
    pub runs: bool,
    pub ahead: u64,
    pub at: u64,
}

impl Answer {
    pub(crate) const LENGTH: usize = 17;

    pub(crate) fn bytes(&self) -> [u8; Self::LENGTH] {
        let mut bytes = [0; Self::LENGTH];
        bytes[0] = u8::from(self.runs);
        bytes[1..9].copy_from_slice(&self.ahead.to_le_bytes());
        bytes[9..].copy_from_slice(&self.at.to_le_bytes());
        bytes
    }

    pub(crate) fn of(bytes: &[u8; Self::LENGTH]) -> Self {
        let number = |at: usize| u64::from_le_bytes(std::array::from_fn(|i| bytes[at + i]));
        Self { runs: bytes[0] != 0, ahead: number(1), at: number(9) }
    }

    /// How much of it is still to be heard now.
    pub(crate) fn left(&self) -> u64 {
        if self.runs {
            self.ahead.saturating_sub(now().saturating_sub(self.at))
        } else {
            self.ahead
        }
    }
}

/// The time since the computer started, in nanoseconds: the same in every process.
pub(crate) fn now() -> u64 {
    let mut time = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: fills the structure it is given.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut time) };
    time.tv_sec as u64 * 1_000_000_000 + time.tv_nsec as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_arrives_as_it_was() {
        let answer = Answer { runs: true, ahead: 61_000_000, at: 123_456_789_012 };
        assert_eq!(Answer::of(&answer.bytes()), answer);
        let answer = Answer { runs: true, ahead: 50_000_000, at: now() };
        std::thread::sleep(std::time::Duration::from_millis(10));
        assert!(answer.left() <= 40_000_000);
        assert_eq!(Answer { runs: false, ..answer }.left(), 50_000_000);
    }

    #[test]
    fn only_sound_is_played() {
        let shape = Shape { floats: true, rate: 48000, channels: 2, places: 3 };
        assert!(shape.is_sound());
        assert_eq!((shape.frame(), shape.nanoseconds(8 * 480)), (8, 10_000_000));
        assert!(!Shape { channels: 0, ..shape }.is_sound());
        assert!(!Shape { channels: 4000, ..shape }.is_sound());
        assert!(!Shape { rate: 0, ..shape }.is_sound());
    }

    /// A page's pipeline whose sound is written to a file at the end, in place of a sound
    /// server: what arrives is what was played, whole and in one piece, at its own speed.
    #[test]
    fn sound_arrives_whole() {
        use gst::prelude::*;
        use gstreamer as gst;
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let file = to_a_file("whole");
        let pipeline = gst::parse::launch(&format!(
            "audiotestsrc num-buffers=100 samplesperbuffer=480 wave=saw freq=100 volume=0.5 ! audio/x-raw,format=S16LE,rate=48000,channels=1 ! {}",
            sink::NAME
        ));
        let pipeline = pipeline.unwrap().downcast::<gst::Pipeline>().unwrap();
        let begun = std::time::Instant::now();
        pipeline.set_state(gst::State::Playing).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(400));
        // Where the page is by its clock: not further than what can have been heard.
        let at = pipeline.query_position::<gst::ClockTime>().unwrap().mseconds();
        assert!((250..=420).contains(&at), "{at} ms");
        pipeline.set_state(gst::State::Paused).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(100));
        let stood = pipeline.query_position::<gst::ClockTime>().unwrap().mseconds();
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert_eq!(pipeline.query_position::<gst::ClockTime>().unwrap().mseconds(), stood);
        pipeline.set_state(gst::State::Playing).unwrap();
        let ended = pipeline.bus().unwrap().timed_pop_filtered(gst::ClockTime::from_seconds(5), &[gst::MessageType::Eos, gst::MessageType::Error]);
        assert!(ended.is_some_and(|message| message.type_() == gst::MessageType::Eos));
        let took = begun.elapsed().as_millis();
        assert!((1250..1700).contains(&took), "{took} ms");
        std::thread::sleep(std::time::Duration::from_millis(100));
        pipeline.set_state(gst::State::Null).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(100));
        let bytes = std::fs::read(&file).unwrap();
        let _ = std::fs::remove_file(&file);
        let samples: Vec<i32> = bytes.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]).into()).collect();
        // A saw rises by the same each time, and falls once in 480 samples. (Where it was paused
        // GStreamer begins again at the next sample by the clock, give or take a few.)
        let falls: Vec<usize> = (1..samples.len()).filter(|at| (samples[*at] - samples[at - 1]).abs() > 100).collect();
        let wrong: Vec<_> = falls.windows(2).filter(|w| w[1] - w[0] != 480).collect();
        assert!((99..=101).contains(&falls.len()) && wrong.len() <= 1, "{} falls, {wrong:?}", falls.len());
        assert!(wrong.iter().all(|w| (w[1] - w[0]).abs_diff(480) < 20), "{wrong:?}");
        // (After the end a sink goes on with silence, until it is stopped.)
        assert!(samples[48020..].iter().all(|sample| *sample == 0), "more than there was");
    }

    /// What is live is heard too: not taken for something that comes too late.
    #[test]
    fn live_sound_is_not_late() {
        use gst::prelude::*;
        use gstreamer as gst;
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let file = to_a_file("live");
        let pipeline = gst::parse::launch(&format!(
            "audiotestsrc is-live=true wave=square freq=100 samplesperbuffer=480 ! audio/x-raw,format=S16LE,rate=48000,channels=1 ! {}",
            sink::NAME
        ));
        let pipeline = pipeline.unwrap();
        // (As a player does it: ready first, and then played.)
        pipeline.set_state(gst::State::Paused).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(200));
        pipeline.set_state(gst::State::Playing).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(1200));
        pipeline.set_state(gst::State::Null).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(100));
        let bytes = std::fs::read(&file).unwrap();
        let _ = std::fs::remove_file(&file);
        let heard = bytes.chunks_exact(2).filter(|b| i16::from_le_bytes([b[0], b[1]]).unsigned_abs() > 1000).count();
        assert!(heard > 48000 * 8 / 10, "{heard} samples of sound");
    }

    /// (`KWEB_AUDIO_SINK` is one for all tests: one at a time.)
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn to_a_file(name: &str) -> std::path::PathBuf {
        let file = std::env::temp_dir().join(format!("kweb-sound-{name}-{}", std::process::id()));
        // SAFETY: only the tests that hold `ONE` use the environment here.
        unsafe { std::env::set_var("KWEB_AUDIO_SINK", format!("filesink sync=true location={}", file.display())) };
        sink::register();
        file
    }
}
