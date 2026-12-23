//! Protected video that a CDM decodes itself (Widevine): encrypted samples in, pictures out. A
//! licence may ask for that ("SW_SECURE_DECODE"), and then the CDM gives no decrypted sample out
//! (Prime Video, 2026-12-23); Chromium and Firefox have it decode all video, as this does.
//!
//! Whose keys a page plays with is known once it has said so (`setMediaKeys`), often after the
//! stream's header has come, and what comes out of the element depends on it: so it keeps the caps
//! and what follows them until then (Firefox makes no decoder before either). With Clear Key, and
//! for a codec the CDM will not have, it decrypts for GStreamer's decoders, as `decryptor` does.
//!
//! `parsebin` takes it for a decryptor, and lets pictures through as it does a stream that needs
//! no decoder; so does `decodebin3`.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use glib::prelude::*;
use gst::prelude::*;
use gst::subclass::prelude::*;
use gstreamer as gst;
use gstreamer_video as gst_video;
use kweb_eme::widevine::{self, Picture, PictureFormat, Video, VideoCodec};

use crate::decryptor::{self, Encryption};

glib::wrapper! {
    pub struct VideoDecryptor(ObjectSubclass<imp::VideoDecryptor>) @extends gst::Element, gst::Object;
}

/// (Before `kwebdecrypt`, which takes these streams too.)
pub fn register() -> Result<(), glib::BoolError> {
    gst::Element::register(None, "kwebvideodecrypt", gst::Rank::PRIMARY + 1, VideoDecryptor::static_type())
}

/// The codecs a CDM decodes, by their media types.
const CODECS: [(&str, VideoCodec); 4] =
    [("video/x-h264", VideoCodec::H264), ("video/x-vp9", VideoCodec::Vp9), ("video/x-vp8", VideoCodec::Vp8), ("video/x-av1", VideoCodec::Av1)];

/// A stream, as its caps tell of it.
struct Stream {
    caps: gst::Caps,
    /// What is in it: its caps without the encryption.
    inside: gst::Structure,
    video: Option<Video>,
    /// H.264 whose samples have to get start codes.
    h264: Option<kweb_eme::h264::Header>,
}

impl Stream {
    fn new(caps: &gst::Caps) -> Option<Self> {
        let inside = decryptor::decrypted_caps(caps.structure(0)?)?;
        let codec = CODECS.iter().find(|(name, _)| *name == inside.name().as_str()).map(|(_, codec)| *codec);
        let header: Vec<u8> =
            inside.get::<gst::Buffer>("codec_data").ok().and_then(|data| data.map_readable().ok().map(|data| data.as_slice().to_vec())).unwrap_or_default();
        let mut h264 = None;
        let mut ten_bits = inside.get::<u32>("bit-depth-luma").is_ok_and(|bits| bits == 10);
        let video = codec.map(|codec| {
            let named = inside.get::<&str>("profile").ok();
            let profile = match codec {
                VideoCodec::H264 => {
                    if inside.get::<&str>("stream-format").is_ok_and(|format| format.starts_with("avc")) {
                        h264 = kweb_eme::h264::Header::read(&header);
                    }
                    h264.as_ref().map_or(100, |header| header.profile)
                }
                VideoCodec::Vp9 => {
                    let profile = named.and_then(|name| name.parse().ok()).unwrap_or(0);
                    ten_bits |= profile >= 2;
                    profile
                }
                // (`av1C`: marker and version, profile and level, tier and depth.)
                VideoCodec::Av1 => {
                    ten_bits |= header.get(2).is_some_and(|byte| byte & 0x40 != 0);
                    header.get(1).map_or(0, |byte| byte >> 5)
                }
                VideoCodec::Vp8 => 0,
            };
            Video {
                codec,
                profile,
                ten_bits,
                width: inside.get("width").unwrap_or(0),
                height: inside.get("height").unwrap_or(0),
                cbcs: caps.structure(0).is_some_and(|structure| structure.name() == "application/x-cbcs"),
            }
        });
        Some(Self { caps: caps.clone(), inside, video, h264 })
    }

    /// The caps of its pictures.
    fn picture_caps(&self, format: PictureFormat, width: u32, height: u32) -> gst::Caps {
        let format = match format {
            PictureFormat::I420 => "I420",
            PictureFormat::I42010 => "I420_10LE",
        };
        let said = self.h264.as_ref().and_then(|header| header.pictures()).unwrap_or_default();
        let mut caps = gst::Structure::builder("video/x-raw")
            .field("format", format)
            .field("width", width as i32)
            .field("height", height as i32)
            .field("interlace-mode", "progressive")
            .field("framerate", self.inside.get::<gst::Fraction>("framerate").unwrap_or(gst::Fraction::new(0, 1)))
            .build();
        let shape = self.inside.get::<gst::Fraction>("pixel-aspect-ratio").ok().or_else(|| {
            let (across, down) = said.shape?;
            Some(gst::Fraction::new(i32::try_from(across).ok()?, i32::try_from(down).ok()?))
        });
        caps.set("pixel-aspect-ratio", shape.unwrap_or(gst::Fraction::new(1, 1)));
        if let Ok(colours) = self.inside.get::<String>("colorimetry") {
            caps.set("colorimetry", colours);
        } else if let Some(colours) = said.colours.and_then(colorimetry) {
            caps.set("colorimetry", colours);
        }
        for field in ["mastering-display-info", "content-light-level"] {
            if let Ok(value) = self.inside.value(field) {
                caps.set_value(field, value.clone());
            }
        }
        gst::Caps::builder_full().structure(caps).build()
    }
}

/// Colours by their numbers (ISO/IEC 23001-8), as caps name them; `None` where they say nothing.
fn colorimetry((full, primaries, transfer, matrix): (bool, u8, u8, u8)) -> Option<String> {
    if primaries == 2 && transfer == 2 && matrix == 2 {
        return None;
    }
    let range = if full { gst_video::VideoColorRange::Range0_255 } else { gst_video::VideoColorRange::Range16_235 };
    let (matrix, transfer, primaries) = (
        gst_video::VideoColorMatrix::from_iso(matrix.into()),
        gst_video::VideoTransferFunction::from_iso(transfer.into()),
        gst_video::VideoColorPrimaries::from_iso(primaries.into()),
    );
    Some(gst_video::VideoColorimetry::new(range, matrix, transfer, primaries).to_string())
}

/// What the element does with the samples.
enum Way {
    /// The CDM decodes them (its instance).
    Decode(u64),
    /// They are decrypted for GStreamer's decoders.
    Decrypt,
}

/// A sample the CDM has, whose picture has not come yet.
struct Pending {
    /// As the CDM knows it (microseconds).
    timestamp: i64,
    at: Option<gst::ClockTime>,
    duration: Option<gst::ClockTime>,
    /// What came before it in the stream: given on before its picture.
    events: Vec<gst::Event>,
}

#[derive(Default)]
struct State {
    stream: Option<Arc<Stream>>,
    way: Option<Way>,
    /// The CDM's decoder is to be set up (again) before the next sample.
    to_start: bool,
    /// What goes on after the caps, or before the next sample's picture.
    events: Vec<gst::Event>,
    pending: Vec<Pending>,
    /// The size and kind of the last picture, whose caps have been given on.
    given: Option<(PictureFormat, u32, u32)>,
    /// Caps have been given on at all.
    has_caps: bool,
    segment: Option<gst::FormattedSegment<gst::ClockTime>>,
    discont: bool,
}

/// More samples than a decoder ever keeps back: the first is given up.
const MOST_PENDING: usize = 64;

mod imp {
    use super::*;

    pub struct VideoDecryptor {
        sink: gst::Pad,
        src: gst::Pad,
        /// The streaming thread's; others look at it only once that has stopped.
        state: Mutex<State>,
        player: AtomicU64,
        waiting: AtomicBool,
        /// This element, for the CDM.
        decoder: u64,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for VideoDecryptor {
        const NAME: &'static str = "KwebVideoDecryptor";
        type Type = super::VideoDecryptor;
        type ParentType = gst::Element;

        fn with_class(class: &Self::Class) -> Self {
            let sink = gst::Pad::builder_from_template(&class.pad_template("sink").unwrap())
                .chain_function(|_, parent, buffer| Self::catch_panic_pad_function(parent, || Err(gst::FlowError::Error), |this| this.chain(buffer)))
                .event_function(|pad, parent, event| Self::catch_panic_pad_function(parent, || false, |this| this.sink_event(pad, event)))
                .build();
            let src = gst::Pad::from_template(&class.pad_template("src").unwrap());
            Self { sink, src, state: Default::default(), player: AtomicU64::new(0), waiting: AtomicBool::new(false), decoder: widevine::new_decoder() }
        }
    }

    impl ObjectImpl for VideoDecryptor {
        fn constructed(&self) {
            self.parent_constructed();
            let _ = self.obj().add_pad(&self.sink);
            let _ = self.obj().add_pad(&self.src);
        }
    }

    impl GstObjectImpl for VideoDecryptor {}

    impl ElementImpl for VideoDecryptor {
        fn metadata() -> Option<&'static gst::subclass::ElementMetadata> {
            static METADATA: std::sync::LazyLock<gst::subclass::ElementMetadata> = std::sync::LazyLock::new(|| {
                gst::subclass::ElementMetadata::new(
                    "kweb video decryptor",
                    "Decryptor/Video",
                    "Protected video, decoded by the page's CDM or decrypted with its keys",
                    "Kite",
                )
            });
            Some(&METADATA)
        }

        fn pad_templates() -> &'static [gst::PadTemplate] {
            static TEMPLATES: std::sync::LazyLock<Vec<gst::PadTemplate>> = std::sync::LazyLock::new(|| {
                let inside = gst::List::new(CODECS.iter().map(|(name, _)| *name));
                let mut sink = gst::Caps::new_empty();
                {
                    let sink = sink.get_mut().unwrap();
                    for name in ["application/x-cenc", "application/x-cbcs"] {
                        for system in decryptor::SYSTEMS {
                            sink.append_structure(
                                gst::Structure::builder(name).field("protection-system", system).field("original-media-type", inside.clone()).build(),
                            );
                        }
                    }
                    sink.append_structure(gst::Structure::builder("application/x-webm-enc").field("original-media-type", inside).build());
                }
                vec![
                    gst::PadTemplate::new("sink", gst::PadDirection::Sink, gst::PadPresence::Always, &sink).unwrap(),
                    gst::PadTemplate::new("src", gst::PadDirection::Src, gst::PadPresence::Always, &gst::Caps::new_any()).unwrap(),
                ]
            });
            TEMPLATES.as_ref()
        }

        fn change_state(&self, transition: gst::StateChange) -> Result<gst::StateChangeSuccess, gst::StateChangeError> {
            let changed = self.parent_change_state(transition);
            if transition == gst::StateChange::PausedToReady {
                // (The pads are stopped: no sample is under way.)
                let mut state = self.state();
                if let Some(Way::Decode(instance)) = state.way {
                    widevine::stop_video(instance, self.decoder);
                }
                *state = State::default();
                self.player.store(0, Ordering::Relaxed);
                self.waiting.store(false, Ordering::Relaxed);
            }
            changed
        }
    }

    impl VideoDecryptor {
        fn state(&self) -> MutexGuard<'_, State> {
            self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
        }

        fn player(&self) -> u64 {
            let known = self.player.load(Ordering::Relaxed);
            if known != 0 {
                return known;
            }
            let player = decryptor::player_of(self.obj().upcast_ref());
            self.player.store(player, Ordering::Relaxed);
            player
        }

        fn failed(&self, what: &str) -> gst::FlowError {
            gst::element_imp_error!(self, gst::StreamError::Decrypt, ["{}", what]);
            gst::FlowError::Error
        }

        fn chain(&self, mut buffer: gst::Buffer) -> Result<gst::FlowSuccess, gst::FlowError> {
            let mut state = self.state();
            let stream = state.stream.clone().ok_or(gst::FlowError::NotNegotiated)?;
            let encryption = Encryption::take(buffer.make_mut()).map_err(|()| self.failed("An encrypted sample without a key id"))?;
            if state.way.is_none() {
                state.way = Some(self.choose(&stream, encryption.is_some())?);
                state.to_start = false;
                if let Some(Way::Decrypt) = state.way {
                    self.give_inside_caps(&mut state, &stream);
                }
            }
            if let Some(Way::Decode(_)) = state.way {
                return self.decode(&mut state, &stream, encryption, buffer);
            }
            for event in std::mem::take(&mut state.events) {
                self.src.push_event(event);
            }
            if let Some(encryption) = encryption {
                encryption.decrypt(self.obj().upcast_ref(), self.player(), &self.waiting, buffer.make_mut())?;
            }
            self.src.push(buffer)
        }

        /// What is to be done with the stream's samples, once the page has keys for its player.
        fn choose(&self, stream: &Stream, encrypted: bool) -> Result<Way, gst::FlowError> {
            let flushing = || self.sink.pad_flags().contains(gst::PadFlags::FLUSHING);
            let player = self.player();
            let owner = match kweb_eme::keys::wait_for_owner(player, || false) {
                Some(owner) => owner,
                None => {
                    if encrypted {
                        decryptor::tell_waiting(self.obj().upcast_ref(), player, &self.waiting);
                    }
                    kweb_eme::keys::wait_for_owner(player, || !flushing()).ok_or(gst::FlowError::Flushing)?
                }
            };
            Ok(match (owner, stream.video) {
                (Some(instance), Some(video)) if widevine::start_video(instance, self.decoder, video).is_ok() => Way::Decode(instance),
                _ => Way::Decrypt,
            })
        }

        /// The CDM's decoder set up for the stream, by an instance of it.
        fn start(&self, state: &mut State, stream: &Stream, instance: u64) -> Result<(), gst::FlowError> {
            let started = stream.video.map(|video| widevine::start_video(instance, self.decoder, video));
            if started != Some(Ok(())) {
                return Err(self.failed(&format!("The CDM does not decode this video: {started:?}")));
            }
            state.way = Some(Way::Decode(instance));
            state.to_start = false;
            Ok(())
        }

        fn decode(&self, state: &mut State, stream: &Stream, encryption: Option<Encryption>, buffer: gst::Buffer) -> Result<gst::FlowSuccess, gst::FlowError> {
            let mut encryption = encryption;
            let mut data = buffer.map_readable().map_err(|_| gst::FlowError::Error)?.as_slice().to_vec();
            if let Some(header) = &stream.h264 {
                let key_frame = !buffer.flags().contains(gst::BufferFlags::DELTA_UNIT);
                let parts = encryption.as_ref().map(|encryption| encryption.subsamples.as_slice()).unwrap_or(&[]);
                if encryption.is_some() && parts.is_empty() {
                    return Err(self.failed("An H.264 sample encrypted as a whole"));
                }
                let (with_codes, parts) = header.with_start_codes(&data, parts, key_frame).ok_or_else(|| self.failed("An H.264 sample that is none"))?;
                data = with_codes;
                if let Some(encryption) = &mut encryption {
                    encryption.subsamples = parts;
                }
            }
            let timestamp = buffer.pts().or(buffer.dts()).map_or(0, |at| at.useconds() as i64);
            if state.pending.len() >= MOST_PENDING {
                let first = state.pending.remove(0);
                state.pending[0].events.splice(0..0, first.events);
            }
            let events = std::mem::take(&mut state.events);
            state.pending.push(Pending { timestamp, at: buffer.pts(), duration: buffer.duration(), events });
            if state.to_start {
                if let Some(Way::Decode(instance)) = state.way {
                    self.start(state, stream, instance)?;
                }
            }
            loop {
                let Some(Way::Decode(mut instance)) = state.way else {
                    return Err(gst::FlowError::Error);
                };
                let sample = match &encryption {
                    None => widevine::Sample { clear: true, data: data.clone(), timestamp, ..Default::default() },
                    Some(encryption) => {
                        match encryption.wait_for_key(self.obj().upcast_ref(), self.player(), &self.waiting).ok_or(gst::FlowError::Flushing)? {
                            kweb_eme::keys::Found::Cdm(has_it) if has_it == instance => {}
                            // (The page has given its player other keys.)
                            kweb_eme::keys::Found::Cdm(has_it) => {
                                self.start(state, stream, has_it)?;
                                instance = has_it;
                            }
                            kweb_eme::keys::Found::Key(_) => return Err(self.failed("The keys became those of another key system")),
                        }
                        encryption.sample(data.clone(), timestamp)
                    }
                };
                match widevine::decode(instance, self.decoder, Some(sample)) {
                    Ok(Some(picture)) => return self.give(state, stream, picture),
                    Ok(None) => return Ok(gst::FlowSuccess::Ok),
                    // (The key went between: waited for again.)
                    Err(decryptor::NO_KEY) if encryption.is_some() => std::thread::sleep(decryptor::NO_KEY_PAUSE),
                    // (Another pipeline of the player's decodes now; this one is on its way out.)
                    Err(widevine::TAKEN) => return Err(gst::FlowError::Flushing),
                    Err(status) => return Err(self.failed(&format!("The CDM could not decode a sample: its status {status}"))),
                }
            }
        }

        /// A picture given on, after its caps and what came before its sample.
        fn give(&self, state: &mut State, stream: &Stream, picture: Picture) -> Result<gst::FlowSuccess, gst::FlowError> {
            let kind = (picture.format, picture.width, picture.height);
            let caps = stream.picture_caps(picture.format, picture.width, picture.height);
            if state.given != Some(kind) {
                state.given = Some(kind);
                state.has_caps = true;
                self.src.push_event(gst::event::Caps::new(&caps));
            }
            // (Its sample's own times, to the nanosecond.)
            let (mut at, mut duration) = (Some(gst::ClockTime::from_useconds(picture.timestamp.max(0) as u64)), None);
            if let Some(index) = state.pending.iter().position(|pending| pending.timestamp == picture.timestamp) {
                let events: Vec<gst::Event> = state.pending[..=index].iter_mut().flat_map(|pending| std::mem::take(&mut pending.events)).collect();
                for event in events {
                    self.give_event(state, event);
                }
                let pending = state.pending.remove(index);
                (at, duration) = (pending.at, pending.duration);
            }
            // What is not in the part that is played is not shown (the way to a place between key frames).
            if let (Some(start), Some(segment)) = (at, &state.segment) {
                let Some((start, end)) = segment.clip(start, duration.map(|duration| start + duration)) else {
                    return Ok(gst::FlowSuccess::Ok);
                };
                if duration.is_some() {
                    duration = start.zip(end).map(|(start, end)| end.saturating_sub(start));
                }
                at = start;
            }
            let info = gst_video::VideoInfo::from_caps(&caps).map_err(|_| gst::FlowError::NotNegotiated)?;
            let mut buffer = gst::Buffer::with_size(info.size()).map_err(|_| gst::FlowError::Error)?;
            {
                let buffer = buffer.get_mut().unwrap();
                buffer.set_pts(at);
                buffer.set_duration(duration);
                if std::mem::take(&mut state.discont) {
                    buffer.set_flags(gst::BufferFlags::DISCONT);
                }
                let mut map = buffer.map_writable().map_err(|_| gst::FlowError::Error)?;
                for plane in 0..3 {
                    let (offset, stride) = (info.offset()[plane], info.stride()[plane] as usize);
                    for (row, points) in picture.rows(plane).enumerate() {
                        map[offset + row * stride..][..points.len()].copy_from_slice(points);
                    }
                }
            }
            drop(picture);
            self.src.push(buffer)
        }

        fn give_event(&self, state: &mut State, event: gst::Event) -> bool {
            if let gst::EventView::Segment(segment) = event.view() {
                state.segment = segment.segment().downcast_ref::<gst::ClockTime>().cloned();
            }
            self.src.push_event(event)
        }

        fn give_inside_caps(&self, state: &mut State, stream: &Stream) {
            state.has_caps = true;
            self.src.push_event(gst::event::Caps::new(&gst::Caps::builder_full().structure(stream.inside.clone()).build()));
        }

        /// The pictures the CDM still has, given on; and all that waited for one.
        fn drain(&self, state: &mut State) {
            if let (Some(Way::Decode(instance)), Some(stream)) = (&state.way, state.stream.clone()) {
                let instance = *instance;
                if !state.pending.is_empty() && !state.to_start {
                    while let Ok(Some(picture)) = widevine::decode(instance, self.decoder, None) {
                        if self.give(state, &stream, picture).is_err() {
                            break;
                        }
                    }
                    widevine::reset_video(instance, self.decoder);
                }
            }
            let mut events: Vec<gst::Event> = std::mem::take(&mut state.pending).into_iter().flat_map(|pending| pending.events).collect();
            events.append(&mut state.events);
            if state.has_caps {
                for event in events {
                    self.give_event(state, event);
                }
            } else {
                state.events = events;
            }
        }

        fn sink_event(&self, pad: &gst::Pad, event: gst::Event) -> bool {
            match event.view() {
                gst::EventView::FlushStart(_) => {
                    // (The sink pad is flushing already: whoever waits for a key sees it.)
                    kweb_eme::keys::wake();
                    self.src.push_event(event)
                }
                gst::EventView::FlushStop(_) => {
                    {
                        let mut state = self.state();
                        if let Some(Way::Decode(instance)) = state.way {
                            widevine::reset_video(instance, self.decoder);
                        }
                        // (What waited for a picture goes with it, but for what stays true of the
                        // stream, whose segment comes anew.)
                        let waited: Vec<gst::Event> = std::mem::take(&mut state.pending).into_iter().flat_map(|pending| pending.events).collect();
                        let waited: Vec<gst::Event> =
                            waited.into_iter().chain(std::mem::take(&mut state.events)).filter(|event| event.type_() == gst::EventType::Tag).collect();
                        state.events = waited;
                        state.segment = None;
                        state.discont = true;
                    }
                    self.src.push_event(event)
                }
                gst::EventView::Caps(caps) => {
                    let mut state = self.state();
                    if state.stream.as_ref().is_some_and(|stream| stream.caps.as_ref() == caps.caps()) {
                        return true;
                    }
                    let Some(stream) = Stream::new(&caps.caps_owned()) else {
                        return false;
                    };
                    // (The old stream's pictures first.)
                    self.drain(&mut state);
                    let stream = Arc::new(stream);
                    state.stream = Some(stream.clone());
                    state.to_start = true;
                    state.given = None;
                    if let Some(Way::Decrypt) = state.way {
                        self.give_inside_caps(&mut state, &stream);
                    }
                    true
                }
                gst::EventView::Eos(_) => {
                    let mut state = self.state();
                    self.drain(&mut state);
                    // (A stream that ends before it has begun: its caps, and what came after them.)
                    if let (false, Some(stream)) = (state.has_caps, state.stream.clone()) {
                        self.give_inside_caps(&mut state, &stream);
                        for event in std::mem::take(&mut state.events) {
                            self.give_event(&mut state, event);
                        }
                        state.way.get_or_insert(Way::Decrypt);
                    }
                    self.src.push_event(event)
                }
                // (These do not wait for the caps: what the stream is, and its siblings.)
                gst::EventView::StreamStart(_) | gst::EventView::StreamCollection(_) => self.src.push_event(event),
                _ if event.is_serialized() => {
                    let mut state = self.state();
                    let straight = match state.way {
                        Some(Way::Decrypt) => true,
                        Some(Way::Decode(_)) => state.has_caps && state.pending.is_empty() && state.events.is_empty(),
                        None => false,
                    };
                    if straight {
                        return self.give_event(&mut state, event);
                    }
                    state.events.push(event);
                    true
                }
                _ => gst::Pad::event_default(pad, Some(&*self.obj()), event),
            }
        }
    }
}
