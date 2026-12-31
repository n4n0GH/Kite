// Every unsafe operation in an `unsafe` block of its own, with a `// SAFETY:` comment
// saying why it holds (the audit of 2026-12-17).
#![warn(unsafe_op_in_unsafe_fn, clippy::undocumented_unsafe_blocks)]
//! Media Source Extensions for kweb: what a page's `MediaSource` and `SourceBuffer`
//! objects stand on.
//!
//! A page hands over a stream piece by piece (`SourceBuffer.appendBuffer`). Something
//! has to take the pieces apart into frames, keep the frames by their time, say which
//! stretches of time it has, and feed a player from them wherever it plays or seeks to.
//! GStreamer has a library for exactly that, written to the Media Source standard. kweb
//! builds its own copy of it into itself (`gst-mse/`, made by `vendor.sh`), for two
//! reasons: the library as released locks up as soon as a page has two source buffers,
//! which every page with sound and picture apart has (README.md has kweb's changes); and
//! a system may not have the library at all, or an older one.
//!
//! The copy's names start with `Kweb` where GStreamer's start with `Gst`, and its source
//! element answers to `kwebmse://`, so a system's copy can be in the same process.
//!
//! What is here is that library's interface as Rust: [`MediaSource`], [`SourceBuffer`]
//! and what is to be known of the source element ([`register`], [`source_ready_state`]).

use std::ffi::{c_char, c_int, c_uint, CString};
use std::ops::Range;
use std::sync::{Arc, Mutex, Once};

use glib::prelude::*;
use glib::translate::*;
use gstreamer as gst;
use pieces::Pieces;

pub use clean::clean_memory;

mod cdm_video;
mod clean;
pub mod decryptor;
mod pieces;

mod ffi {
    use super::*;
    use glib::ffi::{gboolean, GArray, GError, GType};
    use glib::gobject_ffi::GObject;

    /// A stretch of time a source buffer has, in nanoseconds.
    #[repr(C)]
    pub struct Interval {
        pub start: u64,
        pub end: u64,
    }

    unsafe extern "C" {
        pub fn kweb_mse_src_get_type() -> GType;
        pub fn kweb_av1_parse_get_type() -> GType;
        pub fn kweb_mse_src_get_ready_state(element: *mut gst::ffi::GstElement) -> c_int;
        pub fn kweb_mse_src_get_decoder_delay(element: *mut gst::ffi::GstElement) -> u64;
        pub fn kweb_mse_src_start_at(element: *mut gst::ffi::GstElement, position: u64);
        pub fn kweb_media_source_get_ready_state(source: *mut GObject) -> c_int;

        pub fn kweb_media_source_new() -> *mut GObject;
        pub fn kweb_media_source_is_type_supported(kind: *const c_char) -> gboolean;
        pub fn kweb_media_source_attach(source: *mut GObject, element: *mut gst::ffi::GstElement);
        pub fn kweb_media_source_detach(source: *mut GObject);
        pub fn kweb_media_source_park(source: *mut GObject, position: u64);
        pub fn kweb_media_source_attach_again(source: *mut GObject, element: *mut gst::ffi::GstElement, position: u64);
        pub fn kweb_media_source_get_duration(source: *mut GObject) -> u64;
        pub fn kweb_media_source_set_duration(source: *mut GObject, duration: u64, error: *mut *mut GError) -> gboolean;
        pub fn kweb_media_source_add_source_buffer(source: *mut GObject, kind: *const c_char, error: *mut *mut GError) -> *mut GObject;
        pub fn kweb_media_source_remove_source_buffer(source: *mut GObject, buffer: *mut GObject, error: *mut *mut GError) -> gboolean;
        pub fn kweb_media_source_end_of_stream(source: *mut GObject, eos_error: c_int, error: *mut *mut GError) -> gboolean;

        pub fn kweb_source_buffer_append_buffer(buffer: *mut GObject, data: *mut gst::ffi::GstBuffer, error: *mut *mut GError) -> gboolean;
        pub fn kweb_source_buffer_restart_parser(buffer: *mut GObject, error: *mut *mut GError) -> gboolean;
        pub fn kweb_source_buffer_remove(buffer: *mut GObject, start: u64, end: u64, error: *mut *mut GError) -> gboolean;
        pub fn kweb_source_buffer_get_updating(buffer: *mut GObject) -> gboolean;
        pub fn kweb_source_buffer_get_buffered(buffer: *mut GObject, error: *mut *mut GError) -> *mut GArray;
        pub fn kweb_source_buffer_set_timestamp_offset(buffer: *mut GObject, offset: i64, error: *mut *mut GError) -> gboolean;
        pub fn kweb_source_buffer_set_append_window_start(buffer: *mut GObject, start: u64, error: *mut *mut GError) -> gboolean;
        pub fn kweb_source_buffer_set_append_window_end(buffer: *mut GObject, end: u64, error: *mut *mut GError) -> gboolean;
        pub fn kweb_source_buffer_set_append_mode(buffer: *mut GObject, mode: c_uint, error: *mut *mut GError) -> gboolean;
        pub fn kweb_source_buffer_change_content_type(buffer: *mut GObject, kind: *const c_char, error: *mut *mut GError) -> gboolean;
    }
}

/// The scheme of the address a player is given to play a media source: `kwebmse://`.
pub const SCHEME: &str = "kwebmse";

/// Makes the source element known to GStreamer, so that a player given a `kwebmse://`
/// address makes one. To be called once GStreamer is initialised; calling it again does
/// nothing.
pub fn register() -> Result<(), glib::BoolError> {
    static ONCE: Once = Once::new();
    let mut result = Ok(());
    ONCE.call_once(|| {
        // SAFETY: the library's type function, with the C signature declared above; it
        // registers the type once and gives its GType.
        result = gst::Element::register(None, "kwebmsesrc", gst::Rank::PRIMARY, unsafe { glib::Type::from_glib(ffi::kweb_mse_src_get_type()) });
    });
    result
}

/// Makes kweb's own parsers known to GStreamer in place of GStreamer's, so that a player's
/// or an append pipeline's `parsebin` takes them. To be called once GStreamer is
/// initialised; calling it again does nothing.
///
/// `kwebav1parse`: GStreamer's `av1parse` (gst-mse/kweb/av1parse, see vendor.sh) with one
/// fault mended: when it cut a temporal unit into frames (for a decoder that takes frames,
/// vaav1dec) and part of the unit after a frame was damaged, it told GStreamer's parser
/// base both that it had used bytes and that it skipped the whole buffer, and the base
/// asserts that never happens: the program ended (Kite 1.1.2 on a video, 2026-12-17;
/// GStreamer 1.26 and 1.28 alike).
pub fn register_parsers() -> Result<(), glib::BoolError> {
    static ONCE: Once = Once::new();
    let mut result = Ok(());
    ONCE.call_once(|| {
        // (Above av1parse's SECONDARY, and below PRIMARY, so that a decoder's own parser,
        // were one ever ranked PRIMARY, still comes first.)
        let rank = gst::Rank::from(i32::from(gst::Rank::SECONDARY) + 1);
        // SAFETY: the parser's type function, with the C signature declared above; it
        // registers the type once and gives its GType.
        result = gst::Element::register(None, "kwebav1parse", rank, unsafe { glib::Type::from_glib(ffi::kweb_av1_parse_get_type()) });
        // (And kweb's decryptor, for protected media.)
        if result.is_ok() {
            result = decryptor::register();
        }
        // GStreamer's own is not to be picked at all: `parsebin` keeps a parser from
        // following itself, not another one that takes its output, and plugged it after
        // the copy, where it cut the stream into frames as before. (In this process only;
        // a pipeline that names it still has it.)
        if result.is_ok() {
            if let Some(theirs) = gst::Registry::get().lookup_feature("av1parse") {
                gst::prelude::PluginFeatureExtManual::set_rank(&theirs, gst::Rank::NONE);
            }
        }
    });
    result
}

/// Whether an element (the one a player made for a `kwebmse://` address) is the source
/// element a [`MediaSource`] attaches to.
pub fn is_source(element: &gst::Element) -> bool {
    // SAFETY: the library's type function, with the C signature declared above; it registers
    // the type once and gives its GType.
    element.type_() == unsafe { glib::Type::from_glib(ffi::kweb_mse_src_get_type()) }
}

/// How much of the media around the playback position a source element has: 0 nothing,
/// 1 what the media is (its tracks), 2 the frame at the position, 3 some more, 4 enough
/// to play on. The numbers are `HTMLMediaElement.readyState`'s.
pub fn source_ready_state(element: &gst::Element) -> u8 {
    debug_assert!(is_source(element));
    // SAFETY: the library's function, with the C signature declared above, on an element of
    // its type (checked in debug builds), borrowed for the call.
    unsafe { ffi::kweb_mse_src_get_ready_state(element.to_glib_none().0) as u8 }
}

/// How much of what a source element hands on its pipeline's decoders keep back, in seconds:
/// they show it when what follows it has come, or the stream has ended.
pub fn decoder_delay(element: &gst::Element) -> f64 {
    debug_assert!(is_source(element));
    // SAFETY: the library's function, with the C signature declared above, on an element of
    // its type (checked in debug builds), borrowed for the call.
    seconds(unsafe { ffi::kweb_mse_src_get_decoder_delay(element.to_glib_none().0) })
}

/// Has a source element whose pipeline has no first picture yet begin at `position`: that
/// picture is then the position's, and media before it is not waited for. The pipeline is not
/// flushed, and no thread of its waited for.
pub fn start_at(element: &gst::Element, position: gst::ClockTime) {
    debug_assert!(is_source(element));
    // SAFETY: the library's function, with the C signature declared above, on an element of
    // its type (checked in debug builds), borrowed for the call.
    unsafe { ffi::kweb_mse_src_start_at(element.to_glib_none().0, position.nseconds()) }
}

/// Calls `callback` whenever [`source_ready_state`] of the element changes. From a
/// thread of GStreamer's.
pub fn connect_source_ready_state(element: &gst::Element, callback: impl Fn(u8) + Send + Sync + 'static) {
    element.connect_notify(Some("ready-state"), move |element, _| callback(source_ready_state(element)));
}

fn seconds(nanoseconds: u64) -> f64 {
    nanoseconds as f64 / 1e9
}

/// A time as the library takes it. `None` for what it has no way to say: not a number,
/// negative.
fn nanoseconds(seconds: f64) -> Option<u64> {
    (seconds.is_finite() && seconds >= 0.0).then(|| (seconds * 1e9).round() as u64)
}

/// What a call of the library came to: done, refused, or its error.
///
/// # Safety
/// `error` is null or a `GError` the library made for the caller, which this takes (and
/// frees).
unsafe fn outcome(done: glib::ffi::gboolean, error: *mut glib::ffi::GError) -> Result<(), Error> {
    if error.is_null() {
        return if done != glib::ffi::GFALSE { Ok(()) } else { Err(Error::InvalidState("refused".into())) };
    }
    // SAFETY: not null, and the caller's to give (see above): taken over once.
    let error: glib::Error = unsafe { from_glib_full(error) };
    Err(Error::of(&error))
}

/// Why the library refused something. The kinds are the standard's exceptions.
#[derive(Clone, Debug, PartialEq)]
pub enum Error {
    InvalidState(String),
    Type(String),
    NotSupported(String),
    NotFound(String),
    QuotaExceeded(String),
}

impl Error {
    fn of(error: &glib::Error) -> Self {
        let message = error.message().to_owned();
        // (The numbers of KwebMediaSourceError.)
        // SAFETY: the `GError` that `error` holds, alive while it is borrowed.
        match unsafe { (*error.as_ptr()).code } {
            1 => Error::Type(message),
            2 => Error::NotSupported(message),
            3 => Error::NotFound(message),
            4 => Error::QuotaExceeded(message),
            _ => Error::InvalidState(message),
        }
    }
}

/// How a stream ends: as it should, or cut short by an error.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EndOfStream {
    Complete,
    NetworkError,
    DecodeError,
}

/// What a page's `MediaSource` stands on. It is closed until [`MediaSource::attach`]ed
/// to a source element, then open: source buffers can be added and fed.
#[derive(Clone, Debug)]
pub struct MediaSource(glib::Object);

// SAFETY: the library's objects are GstObjects whose C code guards its state with locks
// (GST_OBJECT_LOCK and mutexes of its own), as GStreamer's threads and the page's use
// them alike; reference counting is atomic.
unsafe impl Send for MediaSource {}
// SAFETY: as above.
unsafe impl Sync for MediaSource {}
// SAFETY: as above.
unsafe impl Send for SourceBuffer {}
// SAFETY: as above.
unsafe impl Sync for SourceBuffer {}

impl Default for MediaSource {
    fn default() -> Self {
        Self::new()
    }
}

impl MediaSource {
    pub fn new() -> Self {
        // SAFETY: the library's function, with the C signature declared above; it gives a new
        // object that is ours (transfer full).
        Self(unsafe { from_glib_full(ffi::kweb_media_source_new()) })
    }

    fn raw(&self) -> *mut glib::gobject_ffi::GObject {
        self.0.as_ptr()
    }

    /// Whether the library can take a stream of this type apart and there is a decoder
    /// for what is in it (`MediaSource.isTypeSupported`).
    pub fn is_type_supported(kind: &str) -> bool {
        let Ok(kind) = CString::new(kind) else {
            return false;
        };
        // SAFETY: the library's function, with the C signature declared above; `kind` is a
        // NUL-terminated CString that lives through the call.
        unsafe { ffi::kweb_media_source_is_type_supported(kind.as_ptr()) != glib::ffi::GFALSE }
    }

    /// Opens the media source on a source element ([`is_source`]). `on-source-open`
    /// follows.
    pub fn attach(&self, element: &gst::Element) {
        assert!(is_source(element));
        // SAFETY: the library's function, with the C signature declared above; on this object's
        // own GObject, a reference held while `self` lives; `element` is borrowed for the call.
        unsafe { ffi::kweb_media_source_attach(self.raw(), element.to_glib_none().0) }
    }

    pub fn detach(&self) {
        // SAFETY: the library's function, with the C signature declared above; on this object's
        // own GObject, a reference held while `self` lives.
        unsafe { ffi::kweb_media_source_detach(self.raw()) }
    }

    /// Lets go of the source element and stays as it is: open, with its source buffers
    /// and what they hold. For a player that frees its pipeline while it stands still
    /// at `position` (seconds); [`MediaSource::attach_again`] gives it the next one.
    /// (Detaching would close the media source and empty it.)
    pub fn park(&self, position: f64) {
        // SAFETY: the library's function, with the C signature declared above; on this object's
        // own GObject, a reference held while `self` lives.
        unsafe { ffi::kweb_media_source_park(self.raw(), nanoseconds(position).unwrap_or(0)) }
    }

    /// Gives a parked media source its new source element, to go on at `position`
    /// (seconds). No event follows: to the page nothing happened.
    pub fn attach_again(&self, element: &gst::Element, position: f64) {
        assert!(is_source(element));
        // SAFETY: the library's function, with the C signature declared above; on this object's
        // own GObject, a reference held while `self` lives; `element` is borrowed for the call.
        unsafe { ffi::kweb_media_source_attach_again(self.raw(), element.to_glib_none().0, nanoseconds(position).unwrap_or(0)) }
    }

    /// Calls `callback` when the media source has opened. From a thread of the
    /// library's, as all callbacks here.
    pub fn connect_open(&self, callback: impl Fn() + Send + Sync + 'static) {
        self.0.connect("on-source-open", false, move |_| {
            callback();
            None
        });
    }

    /// In seconds; not a number while unknown, and for a stream without an end.
    pub fn duration(&self) -> f64 {
        // SAFETY: the library's function, with the C signature declared above; on this object's
        // own GObject, a reference held while `self` lives.
        match unsafe { ffi::kweb_media_source_get_duration(self.raw()) } {
            u64::MAX => f64::NAN,
            duration => seconds(duration),
        }
    }

    /// Whether the page has said that it has given all there is.
    pub fn has_ended(&self) -> bool {
        // (KWEB_MEDIA_SOURCE_READY_STATE_ENDED: closed, open, ended.)
        const ENDED: c_int = 2;
        // SAFETY: the library's function, with the C signature declared above; on this object's
        // own GObject, a reference held while `self` lives.
        unsafe { ffi::kweb_media_source_get_ready_state(self.raw()) == ENDED }
    }

    pub fn set_duration(&self, duration: f64) -> Result<(), Error> {
        // (Infinity, a stream without an end, is the library's "none".)
        let duration = if duration == f64::INFINITY { Some(u64::MAX) } else { nanoseconds(duration) };
        let Some(duration) = duration else {
            return Err(Error::Type("not a duration".into()));
        };
        let mut error = std::ptr::null_mut();
        // SAFETY: the library's function, with the C signature declared above; on this object's
        // own GObject, a reference held while `self` lives; `error` is a null `GError` pointer it
        // may fill, which `outcome` then takes.
        unsafe { outcome(ffi::kweb_media_source_set_duration(self.raw(), duration, &mut error), error) }
    }

    pub fn add_source_buffer(&self, kind: &str) -> Result<SourceBuffer, Error> {
        let pieces = Arc::new(Mutex::new(Pieces::new(kind)));
        let kind = CString::new(kind).map_err(|_| Error::Type("not a type".into()))?;
        let mut error = std::ptr::null_mut();
        // SAFETY: the library's function, with the C signature declared above; on this object's
        // own GObject, a reference held while `self` lives; `kind` is a NUL-terminated CString
        // that lives through the call; `error` is a null `GError` pointer it may fill, which
        // `outcome` then takes.
        let buffer = unsafe { ffi::kweb_media_source_add_source_buffer(self.raw(), kind.as_ptr(), &mut error) };
        if buffer.is_null() {
            // SAFETY: the error the call above may have made, taken once.
            return Err(unsafe { outcome(glib::ffi::GFALSE, error) }.unwrap_err());
        }
        // SAFETY: not null, and given to us by the call above (transfer full).
        Ok(SourceBuffer(unsafe { from_glib_full(buffer) }, pieces))
    }

    pub fn remove_source_buffer(&self, buffer: &SourceBuffer) -> Result<(), Error> {
        let mut error = std::ptr::null_mut();
        // SAFETY: the library's function, with the C signature declared above; on this object's
        // own GObject, a reference held while `self` lives; `buffer` is a source buffer of it,
        // borrowed for the call; `error` is a null `GError` pointer it may fill, which `outcome`
        // then takes.
        unsafe { outcome(ffi::kweb_media_source_remove_source_buffer(self.raw(), buffer.raw(), &mut error), error) }
    }

    pub fn end_of_stream(&self, how: EndOfStream) -> Result<(), Error> {
        let how = match how {
            EndOfStream::Complete => 0,
            EndOfStream::NetworkError => 1,
            EndOfStream::DecodeError => 2,
        };
        let mut error = std::ptr::null_mut();
        // SAFETY: the library's function, with the C signature declared above; on this object's
        // own GObject, a reference held while `self` lives; `error` is a null `GError` pointer it
        // may fill, which `outcome` then takes.
        unsafe { outcome(ffi::kweb_media_source_end_of_stream(self.raw(), how, &mut error), error) }
    }
}

/// What became of something a source buffer was given to do (an append, a removal).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Update {
    /// It has begun.
    Start,
    /// It is done.
    Done,
    /// It failed: what was appended is not what the buffer's type says.
    Error,
    /// It was given up.
    Abort,
    /// It is over, however it went. Follows one of the three before.
    End,
}

/// What a page's `SourceBuffer` stands on: one stream of a media source, fed in pieces.
#[derive(Clone, Debug)]
pub struct SourceBuffer(glib::Object, Arc<Mutex<Pieces>>);

impl SourceBuffer {
    fn raw(&self) -> *mut glib::gobject_ffi::GObject {
        self.0.as_ptr()
    }

    /// Calls `callback` for each step of an append.
    pub fn connect_update(&self, callback: impl Fn(Update) + Send + Sync + 'static) {
        let callback = std::sync::Arc::new(callback);
        for (signal, update) in [
            ("on-update-start", Update::Start),
            ("on-update", Update::Done),
            ("on-error", Update::Error),
            ("on-abort", Update::Abort),
            ("on-update-end", Update::End),
        ] {
            let callback = callback.clone();
            self.0.connect(signal, false, move |_| {
                callback(update);
                None
            });
        }
    }

    /// Hands over the next piece of the stream. It is taken in the background:
    /// [`Update`]s follow.
    pub fn append(&self, data: Vec<u8>) -> Result<(), Error> {
        let mut pieces = self.1.lock().unwrap();
        // (Where it stands then: if it is taken.)
        let mut then = pieces.clone();
        then.caught_up();
        then.feed(&data);
        let before = pieces.before(&data);
        let data = if before.is_empty() { data } else { [before, &data].concat() };
        let mut data = gst::Buffer::from_slice(data);
        // (The library takes this for an append that failed. By itself it would wait for the rest
        // of a box that is none, and the page for the end of its append.)
        if then.is_nonsense() {
            if let Some(data) = data.get_mut() {
                data.set_flags(gst::BufferFlags::CORRUPTED);
            }
        }
        self.append_buffer(data)?;
        *pieces = then;
        Ok(())
    }

    fn append_buffer(&self, data: gst::Buffer) -> Result<(), Error> {
        let mut error = std::ptr::null_mut();
        // SAFETY: the library's function, with the C signature declared above; on this object's
        // own GObject, a reference held while `self` lives; the buffer's reference is handed over
        // (transfer full); `error` is a null `GError` pointer it may fill, which `outcome` then
        // takes.
        unsafe { outcome(ffi::kweb_source_buffer_append_buffer(self.raw(), data.into_glib_ptr(), &mut error), error) }
    }

    /// Forgets a piece that was not whole: what is appended next is read from its beginning.
    /// Not while an append is under way.
    pub fn abort(&self) -> Result<(), Error> {
        let mut pieces = self.1.lock().unwrap();
        if !pieces.is_cut() {
            return Ok(());
        }
        let mut error = std::ptr::null_mut();
        // SAFETY: the library's function, with the C signature declared above; on this object's
        // own GObject, a reference held while `self` lives; `error` is a null `GError` pointer it
        // may fill, which `outcome` then takes.
        unsafe { outcome(ffi::kweb_source_buffer_restart_parser(self.raw(), &mut error), error) }?;
        pieces.restarted();
        pieces.may_leave_out();
        Ok(())
    }

    /// Takes out the media from `start` to `end` (infinity: to the end), in whole
    /// groups of frames. [`Update`]s follow, as for an append.
    pub fn remove(&self, start: f64, end: f64) -> Result<(), Error> {
        let (Some(start), Some(end)) = (nanoseconds(start), if end == f64::INFINITY { Some(u64::MAX) } else { nanoseconds(end) }) else {
            return Err(Error::Type("not a time".into()));
        };
        self.1.lock().unwrap().may_leave_out();
        let mut error = std::ptr::null_mut();
        // SAFETY: the library's function, with the C signature declared above; on this object's
        // own GObject, a reference held while `self` lives; `error` is a null `GError` pointer it
        // may fill, which `outcome` then takes.
        unsafe { outcome(ffi::kweb_source_buffer_remove(self.raw(), start, end, &mut error), error) }
    }

    /// Whether an append is under way.
    pub fn updating(&self) -> bool {
        // SAFETY: the library's function, with the C signature declared above; on this object's
        // own GObject, a reference held while `self` lives.
        unsafe { ffi::kweb_source_buffer_get_updating(self.raw()) != glib::ffi::GFALSE }
    }

    /// Whether whole media came and nothing of it could be read: its header describes sound that
    /// is none, or its pictures are nonsense. The library's parsers say nothing of that; by
    /// itself the page would wait for ever.
    pub fn came_to_nothing(&self) -> bool {
        let must = self.1.lock().unwrap().must_give_something();
        must && !self.updating() && self.buffered().is_empty()
    }

    /// The stretches of time the buffer has media for, in seconds, in order.
    pub fn buffered(&self) -> Vec<Range<f64>> {
        // SAFETY: the library's function on this object's own GObject; the error it may
        // give is freed once; the array it gives (transfer full) holds `len` intervals of
        // the C layout `ffi::Interval` mirrors, read before it is unreferenced once.
        unsafe {
            let mut error = std::ptr::null_mut();
            let array = ffi::kweb_source_buffer_get_buffered(self.raw(), &mut error);
            if !error.is_null() {
                glib::ffi::g_error_free(error);
            }
            if array.is_null() {
                return vec![];
            }
            let intervals = std::slice::from_raw_parts((*array).data as *const ffi::Interval, (*array).len as usize);
            let ranges = intervals.iter().map(|interval| seconds(interval.start)..seconds(interval.end)).collect();
            glib::ffi::g_array_unref(array);
            ranges
        }
    }

    /// Moves what is appended from here on by so many seconds, forwards or back (hls.js
    /// moves an MPEG-TS stream back by its first time). A frame moved before 0 is dropped.
    pub fn set_timestamp_offset(&self, offset: f64) -> Result<(), Error> {
        if !offset.is_finite() {
            return Err(Error::Type("not a time".into()));
        }
        let offset = (offset * 1e9).round() as i64;
        self.1.lock().unwrap().may_leave_out();
        let mut error = std::ptr::null_mut();
        // SAFETY: the library's function, with the C signature declared above; on this object's
        // own GObject, a reference held while `self` lives; `error` is a null `GError` pointer it
        // may fill, which `outcome` then takes.
        unsafe { outcome(ffi::kweb_source_buffer_set_timestamp_offset(self.raw(), offset, &mut error), error) }
    }

    /// The stretch of time outside of which appended frames are dropped. An end of
    /// infinity for none.
    pub fn set_append_window(&self, start: f64, end: f64) -> Result<(), Error> {
        let (Some(start), Some(end)) = (nanoseconds(start), if end == f64::INFINITY { Some(u64::MAX) } else { nanoseconds(end) }) else {
            return Err(Error::Type("not a time".into()));
        };
        self.1.lock().unwrap().may_leave_out();
        let mut error = std::ptr::null_mut();
        // SAFETY: the library's functions, with the C signatures declared above, on this
        // object's own GObject; each `error` is a null `GError` pointer it may fill, which
        // `outcome` then takes.
        // (The end out of the way first, then the start, then the end: whatever the window was,
        // the start is set below an end, and the end above the start.)
        unsafe {
            outcome(ffi::kweb_source_buffer_set_append_window_end(self.raw(), u64::MAX, &mut error), error)?;
            let mut error = std::ptr::null_mut();
            outcome(ffi::kweb_source_buffer_set_append_window_start(self.raw(), start, &mut error), error)?;
            let mut error = std::ptr::null_mut();
            outcome(ffi::kweb_source_buffer_set_append_window_end(self.raw(), end, &mut error), error)
        }
    }

    /// Whether pieces follow one another in time whatever their own times say
    /// (`mode = "sequence"`), or are placed by their own times ("segments").
    pub fn set_sequence_mode(&self, sequence: bool) -> Result<(), Error> {
        let mut error = std::ptr::null_mut();
        // SAFETY: the library's function, with the C signature declared above; on this object's
        // own GObject, a reference held while `self` lives; `error` is a null `GError` pointer it
        // may fill, which `outcome` then takes.
        unsafe { outcome(ffi::kweb_source_buffer_set_append_mode(self.raw(), sequence as c_uint, &mut error), error) }
    }

    pub fn change_type(&self, kind: &str) -> Result<(), Error> {
        let kind = CString::new(kind).map_err(|_| Error::Type("not a type".into()))?;
        self.1.lock().unwrap().may_leave_out();
        let mut error = std::ptr::null_mut();
        // SAFETY: the library's function, with the C signature declared above; on this object's
        // own GObject, a reference held while `self` lives; `kind` is a NUL-terminated CString
        // that lives through the call; `error` is a null `GError` pointer it may fill, which
        // `outcome` then takes.
        unsafe { outcome(ffi::kweb_source_buffer_change_content_type(self.raw(), kind.as_ptr(), &mut error), error) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_go_to_the_library_and_back() {
        assert_eq!(nanoseconds(1.5), Some(1_500_000_000));
        assert_eq!(nanoseconds(0.0), Some(0));
        // (What it has no way to say: no time at all.)
        assert_eq!(nanoseconds(-0.1), None);
        assert_eq!(nanoseconds(f64::NAN), None);
        assert_eq!(nanoseconds(f64::INFINITY), None);
        assert_eq!(seconds(2_250_000_000), 2.25);
        assert_eq!(nanoseconds(seconds(123_456_789)), Some(123_456_789));
    }

    #[test]
    fn the_librarys_errors_are_the_standards_exceptions() {
        let of = |code: i32| {
            // SAFETY: a new GError of glib's own making, taken over by `glib::Error` (which
            // frees it); the domain is any quark, the message a NUL-terminated literal.
            let error: glib::Error =
                unsafe { from_glib_full(glib::ffi::g_error_new_literal(glib::ffi::g_quark_from_static_string(c"kweb-test".as_ptr()), code, c"why".as_ptr())) };
            Error::of(&error)
        };
        assert_eq!(of(1), Error::Type("why".into()));
        assert_eq!(of(2), Error::NotSupported("why".into()));
        assert_eq!(of(3), Error::NotFound("why".into()));
        assert_eq!(of(4), Error::QuotaExceeded("why".into()));
        assert_eq!(of(0), Error::InvalidState("why".into()));
        assert_eq!(of(99), Error::InvalidState("why".into()));
    }

    #[test]
    fn no_error_is_done_or_refused() {
        // SAFETY: no error to take.
        assert_eq!(unsafe { outcome(glib::ffi::GTRUE, std::ptr::null_mut()) }, Ok(()));
        // SAFETY: as above.
        assert!(matches!(unsafe { outcome(glib::ffi::GFALSE, std::ptr::null_mut()) }, Err(Error::InvalidState(_))));
    }
}
