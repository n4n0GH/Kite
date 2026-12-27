//! parakeet.cpp, by its C interface, and what makes utterances of the words it gives: the way
//! Firefox does it (`SpeechRecognitionParent::ProcessAudioStreaming` in its source, read for
//! how it behaves), so that the same speech gives the same words.
//!
//! All of this runs in the recognition process (`process.rs`) and nowhere else.

use std::ffi::{c_char, c_float, c_int, CStr, CString};
use std::fs::File;
use std::marker::PhantomData;
use std::os::fd::AsRawFd;

#[repr(C)]
struct Context {
    _private: [u8; 0],
}
#[repr(C)]
struct RawStream {
    _private: [u8; 0],
}
#[repr(C)]
struct Word {
    text: *const c_char,
    start: c_float,
    end: c_float,
    conf: c_float,
}

/// The model says that an utterance is over (`PARAKEET_EVENT_EOU`).
const END_OF_UTTERANCE: c_int = 1;

unsafe extern "C" {
    fn kweb_dictation_prepare(threads: c_int);
    fn kweb_dictation_threads(threads: c_int);
    fn parakeet_capi_load_fd(fd: c_int) -> *mut Context;
    fn parakeet_capi_free(context: *mut Context);
    fn parakeet_capi_free_string(text: *mut c_char);
    fn parakeet_capi_stream_begin_lang(context: *mut Context, language: *const c_char) -> *mut RawStream;
    fn parakeet_capi_stream_chunk_samples(stream: *mut RawStream) -> c_int;
    fn parakeet_capi_stream_has_eou(stream: *mut RawStream) -> c_int;
    fn parakeet_capi_stream_feed(stream: *mut RawStream, samples: *const c_float, count: c_int, events: *mut c_int) -> *mut c_char;
    fn parakeet_capi_stream_drain_words(stream: *mut RawStream, words: *mut *mut Word) -> c_int;
    fn parakeet_capi_free_words(words: *mut Word, count: c_int);
    fn parakeet_capi_stream_blank_seconds(stream: *mut RawStream) -> f64;
    fn parakeet_capi_stream_end_utterance(stream: *mut RawStream) -> *mut c_char;
    fn parakeet_capi_stream_finalize(stream: *mut RawStream) -> *mut c_char;
    fn parakeet_capi_stream_free(stream: *mut RawStream);
}

/// What was understood.
#[derive(Clone, Debug, PartialEq)]
pub struct Said {
    pub words: String,
    /// The utterance is over: nothing is added to it.
    pub over: bool,
    /// 0 to 1.
    pub confidence: f32,
}

/// How long nothing has to be said for an utterance to be over, where the model has no sign of
/// its own for it (Firefox's `media.webspeech.recognition.endpoint_blank_ms`).
const SILENCE: f64 = 0.8;

/// How many threads it works with at first, on a computer that can run `can_run` at once. More
/// than four make it no faster that anybody would see, and cost more in all; and somebody who
/// speaks to a page has other programs that want to go on.
pub fn threads(can_run: usize) -> usize {
    (can_run / 2).clamp(1, 4)
}

/// Before the first [`Engine::load`].
pub fn prepare(threads: usize) {
    // SAFETY: sets two numbers of the engine's.
    unsafe { kweb_dictation_prepare(threads as c_int) }
}

/// With how many threads it works from now on.
pub fn work_with(threads: usize) {
    // SAFETY: sets a number of the engine's, which it looks at before each piece of work.
    unsafe { kweb_dictation_threads(threads as c_int) }
}

/// Finds how many threads are best just now. The engine's wait for one another thousands of
/// times a second; on a computer that has more to do than this, some of them are always put
/// aside, and all of them together are many times slower than one alone.
pub struct Pace {
    /// (Each with half as many as the one before it, down to one.)
    of: Vec<Tried>,
    now: usize,
    /// In seconds: what was heard since the beginning, and of this part, and the work for that.
    heard: f64,
    part: f64,
    work: f64,
}

struct Tried {
    threads: usize,
    /// How much of the time it took, and when that was.
    took: Option<(f64, f64)>,
}

impl Pace {
    /// So much is looked at to know how it goes, in seconds.
    const PART: f64 = 0.5;
    /// As long as less of the time than this goes into the work, all is well.
    const WELL: f64 = 0.5;
    /// For so long, at least, it is known how it goes with a number of threads.
    const KNOWN: f64 = 20.0;

    pub fn new(most: usize) -> Self {
        let halves = std::iter::successors(Some(most.max(1)), |threads| (*threads > 1).then_some(threads / 2));
        Self { of: halves.map(|threads| Tried { threads, took: None }).collect(), now: 0, heard: 0.0, part: 0.0, work: 0.0 }
    }

    /// `heard` seconds have taken `work` seconds: with how many threads to go on, if with others.
    pub fn went(&mut self, heard: f64, work: f64) -> Option<usize> {
        self.heard += heard;
        self.part += heard;
        self.work += work;
        if self.part < Self::PART && self.work < Self::PART {
            return None;
        }
        let took = self.work / self.part;
        (self.part, self.work) = (0.0, 0.0);
        self.of[self.now].took = Some((took, self.heard));
        if took <= Self::WELL {
            return None;
        }
        // (The worse it went with so many, the longer they are left alone.)
        let least = self.of.iter().filter_map(|tried| tried.took).map(|(took, _)| took).fold(f64::INFINITY, f64::min);
        for tried in &mut self.of {
            tried.took = tried.took.filter(|(took, when)| self.heard - when < Self::KNOWN * (took / least.max(0.01)));
        }
        let known = self.of.iter().enumerate().filter_map(|(at, tried)| Some((at, tried.took?.0)));
        let (best, _) = known.min_by(|one, other| one.1.total_cmp(&other.1))?;
        // The best that is known; or if that is this, one beside it, to know how it goes with that.
        let beside = || [self.now + 1, self.now.wrapping_sub(1)].into_iter().find(|at| self.of.get(*at).is_some_and(|tried| tried.took.is_none()));
        let next = if best == self.now { beside()? } else { best };
        self.now = next;
        Some(self.of[next].threads)
    }
}

/// A model, in memory.
pub struct Engine(*mut Context);

impl Engine {
    pub fn load(model: &File) -> Option<Engine> {
        // SAFETY: the descriptor is open for as long as this takes, and stays the caller's.
        let context = unsafe { parakeet_capi_load_fd(model.as_raw_fd()) };
        (!context.is_null()).then_some(Engine(context))
    }

    /// Begins to listen, for a language as the model calls it. One it does not know after all
    /// is left to it to find out.
    pub fn listen(&self, language: &str) -> Option<Listening<'_>> {
        let begin = |language: &str| {
            let language = CString::new(language).ok()?;
            // SAFETY: the context is there for as long as `self`, and the stream no longer.
            let stream = unsafe { parakeet_capi_stream_begin_lang(self.0, language.as_ptr()) };
            (!stream.is_null()).then_some(stream)
        };
        let stream = begin(language).or_else(|| begin("auto"))?;
        // SAFETY: a stream that has just begun.
        let (chunk, marks_ends) = unsafe { (parakeet_capi_stream_chunk_samples(stream), parakeet_capi_stream_has_eou(stream) == 1) };
        Some(Listening { stream, chunk: usize::try_from(chunk).unwrap_or(0).max(160), marks_ends, now: Utterance::default(), of: PhantomData })
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        // SAFETY: made by `load`; no stream outlives it (`Listening` borrows it).
        unsafe { parakeet_capi_free(self.0) }
    }
}

#[derive(Default)]
struct Utterance {
    words: String,
    count: usize,
    confidence: f32,
}

impl Utterance {
    fn add(&mut self, word: &str, confidence: f32) -> bool {
        let word = without_marks(word);
        let word = word.trim_matches([' ', '\t', '\n', '\r']);
        if word.is_empty() {
            return false;
        }
        if !self.words.is_empty() {
            self.words.push(' ');
        }
        self.words.push_str(word);
        self.count += 1;
        self.confidence += confidence;
        true
    }

    fn said(&self, over: bool) -> Option<Said> {
        // (Nothing is no result.)
        (self.count > 0).then(|| Said { words: self.words.clone(), over, confidence: self.confidence / self.count as f32 })
    }
}

/// Without what the model says of the text itself, as `<en-US>`.
fn without_marks(word: &str) -> String {
    let mut word = word.to_owned();
    while let Some(open) = word.find('<') {
        let Some(length) = word[open..].find('>') else { break };
        word.replace_range(open..=open + length, "");
    }
    word
}

/// Somebody is listened to.
pub struct Listening<'a> {
    stream: *mut RawStream,
    chunk: usize,
    marks_ends: bool,
    now: Utterance,
    of: PhantomData<&'a Engine>,
}

impl Listening<'_> {
    /// How much is best given at once, in samples: the model looks at that much at a time. (With
    /// more, the ends of two utterances in it would be told as one.)
    pub fn chunk(&self) -> usize {
        self.chunk
    }

    /// Hears `samples` (16000 a second, one channel), at most a [`Listening::chunk`] of them.
    pub fn hear(&mut self, samples: &[f32]) -> Option<Said> {
        let samples = &samples[..samples.len().min(self.chunk)];
        let mut events = 0;
        // SAFETY: as many samples as are said, for the call; the text is freed as its owner
        // wants (the words come by `take_words`).
        unsafe {
            let text = parakeet_capi_stream_feed(self.stream, samples.as_ptr(), samples.len() as c_int, &mut events);
            parakeet_capi_free_string(text);
        }
        let more = self.take_words();
        if events & END_OF_UTTERANCE != 0 {
            return self.end();
        }
        // SAFETY: the stream is there.
        if !self.marks_ends && unsafe { parakeet_capi_stream_blank_seconds(self.stream) } >= SILENCE {
            // SAFETY: as above.
            unsafe { parakeet_capi_free_string(parakeet_capi_stream_end_utterance(self.stream)) };
            // (Without a word since the last one that is nothing.)
            self.take_words();
            return self.end();
        }
        more.then(|| self.now.said(false)).flatten()
    }

    /// No more is to come: what was held back for it.
    pub fn finish(mut self) -> Option<Said> {
        // SAFETY: the stream is there, and hears nothing after this.
        unsafe { parakeet_capi_free_string(parakeet_capi_stream_finalize(self.stream)) };
        self.take_words();
        self.end()
    }

    fn end(&mut self) -> Option<Said> {
        std::mem::take(&mut self.now).said(true)
    }

    fn take_words(&mut self) -> bool {
        let mut words: *mut Word = std::ptr::null_mut();
        // SAFETY: `words` is there for it to be filled in.
        let count = unsafe { parakeet_capi_stream_drain_words(self.stream, &mut words) }.max(0);
        let mut more = false;
        if !words.is_null() {
            // SAFETY: that many are there, until they are freed below.
            for word in unsafe { std::slice::from_raw_parts(words, count as usize) } {
                if !word.text.is_null() {
                    // SAFETY: a text that ends with a zero.
                    let text = unsafe { CStr::from_ptr(word.text) }.to_string_lossy();
                    more |= self.now.add(&text, word.conf);
                }
            }
            // SAFETY: what `drain_words` gave, once.
            unsafe { parakeet_capi_free_words(words, count) };
        }
        more
    }
}

impl Drop for Listening<'_> {
    fn drop(&mut self) {
        // SAFETY: made by `listen`, and freed here only.
        unsafe { parakeet_capi_stream_free(self.stream) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One table of what is to run before `main`: with the engine's beside it the program could
    /// be given that one alone (build.rs, `ordinary`).
    #[test]
    fn one_table_of_what_runs_first() {
        const INIT_ARRAY: usize = 14;
        let file = std::fs::read(std::env::current_exe().unwrap()).unwrap();
        let number = |at: usize, size: usize| file[at..at + size].iter().rev().fold(0, |sum, byte| sum << 8 | *byte as usize);
        let (table, each, count) = (number(0x28, 8), number(0x3a, 2), number(0x3c, 2));
        assert_eq!((0..count).filter(|index| number(table + index * each + 4, 4) == INIT_ARRAY).count(), 1);
    }

    #[test]
    fn words_become_utterances() {
        let mut utterance = Utterance::default();
        assert_eq!(utterance.said(true), None);
        assert!(utterance.add(" Guten", 0.5));
        assert!(utterance.add("Tag.<de-DE>", 1.0));
        assert!(!utterance.add(" <de-DE> ", 1.0));
        assert_eq!(utterance.said(false), Some(Said { words: "Guten Tag.".into(), over: false, confidence: 0.75 }));
        assert_eq!(without_marks("a<b"), "a<b");
        assert_eq!(without_marks("<a>b<c>"), "b");
    }

    #[test]
    fn a_computer_stays_usable() {
        assert_eq!([1, 2, 4, 8, 24].map(threads), [1, 1, 2, 4, 4]);
    }

    /// With a model and a recording (WAV, 16000 samples a second, one channel, 16 bits):
    /// What it takes with so many threads; how many are chosen for a while of it.
    fn chosen(pace: &mut Pace, seconds: usize, took: impl Fn(usize) -> f64) -> Vec<usize> {
        let mut now = pace.of[pace.now].threads;
        let mut all = vec![now];
        for _ in 0..seconds * 10 {
            if let Some(threads) = pace.went(0.1, 0.1 * took(now)) {
                now = threads;
                all.push(now);
            }
        }
        all
    }

    #[test]
    fn as_many_threads_as_are_best() {
        // All is well.
        assert_eq!(chosen(&mut Pace::new(4), 60, |threads| 0.5 / threads as f64), [4]);
        // A computer that has too much to do: one alone is best. Then it hasn't any more.
        let mut pace = Pace::new(4);
        assert_eq!(chosen(&mut pace, 10, |threads| [0.0, 0.6, 1.4, 0.0, 3.0][threads]), [4, 2, 1]);
        assert_eq!(chosen(&mut pace, 60, |threads| 0.4 / threads as f64), [1]);
        // One that is slow: as many as there are, and now and then a look at fewer.
        let all = chosen(&mut Pace::new(2), 60, |threads| 1.2 / threads as f64);
        assert!(all.len() <= 8 && all.iter().step_by(2).all(|threads| *threads == 2), "{all:?}");
        assert_eq!(chosen(&mut Pace::new(1), 60, |_| 2.0), [1]);
    }

    /// `KWEB_TEST_MODEL=<gguf> KWEB_TEST_WAV=<wav> KWEB_TEST_LANG=en cargo test -p kweb-dictation
    /// -- --ignored --nocapture recording` (`KWEB_TEST_THREADS`: with so many.)
    #[test]
    #[ignore]
    fn a_recording() {
        let variable = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("{name}"));
        let given = std::env::var("KWEB_TEST_THREADS").ok().and_then(|threads| threads.parse().ok());
        prepare(given.unwrap_or_else(|| threads(std::thread::available_parallelism().map_or(1, usize::from))));
        let begun = std::time::Instant::now();
        let engine = Engine::load(&File::open(variable("KWEB_TEST_MODEL")).unwrap()).expect("the model");
        eprintln!("loaded in {:?}", begun.elapsed());
        let wav = std::fs::read(variable("KWEB_TEST_WAV")).unwrap();
        let samples: Vec<f32> = wav[44..].chunks_exact(2).map(|two| f32::from(i16::from_le_bytes([two[0], two[1]])) / 32768.0).collect();
        let mut listening = engine.listen(&variable("KWEB_TEST_LANG")).unwrap();
        let (begun, chunk) = (std::time::Instant::now(), listening.chunk());
        let mut pace = Pace::new(given.unwrap_or(4));
        for part in samples.chunks(chunk) {
            let now = std::time::Instant::now();
            if let Some(said) = listening.hear(part) {
                eprintln!("{said:?}");
            }
            if let Some(threads) = pace.went(part.len() as f64 / 16000.0, now.elapsed().as_secs_f64()).filter(|_| given.is_none()) {
                eprintln!("goes on with {threads} threads");
                work_with(threads);
            }
        }
        eprintln!("{:?}", listening.finish());
        eprintln!("{:.1} s in {:?}", samples.len() as f64 / 16000.0, begun.elapsed());
    }
}
