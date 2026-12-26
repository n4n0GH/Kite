//! Elements in a row without a pipeline: what goes in comes out within the call, on the
//! caller's thread, so that a page's chunk and what became of it stay together.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_video as gst_video;

/// Why a codec gave up.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Trouble {
    /// This machine has no codec for it, or none that takes these settings.
    Unsupported(String),
    /// The data can't be decoded, or the codec failed.
    Broken(String),
}

impl std::fmt::Display for Trouble {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (Self::Unsupported(what) | Self::Broken(what)) = self;
        write!(f, "{what}")
    }
}

pub(crate) fn broken<T>(what: impl Into<String>) -> Result<T, Trouble> {
    Err(Trouble::Broken(what.into()))
}

/// What came out: a buffer, and the caps it came with.
pub(crate) struct Piece {
    pub buffer: gst::Buffer,
    pub caps: gst::Caps,
}

#[derive(Default)]
struct Got {
    caps: Option<gst::Caps>,
    pieces: Vec<Piece>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) struct Chain {
    elements: Vec<gst::Element>,
    /// The pads at the ends are ours.
    input: gst::Pad,
    output: gst::Pad,
    got: Arc<Mutex<Got>>,
    bus: gst::Bus,
    caps: gst::Caps,
}

/// An element by its name, with those of these settings that it has.
pub(crate) fn element(name: &str, settings: &[(&str, &str)]) -> Result<gst::Element, Trouble> {
    let element = gst::ElementFactory::make(name).build().map_err(|error| Trouble::Unsupported(error.to_string()))?;
    for (setting, value) in settings {
        set(&element, setting, value);
    }
    Ok(element)
}

/// Sets one of an element's properties, if it has it and it takes the value. (Which ones
/// there are and what they allow changes between GStreamer's versions.)
pub(crate) fn set(element: &gst::Element, property: &str, value: &str) {
    let Some(spec) = element.find_property(property) else { return };
    match gst::glib::Value::deserialize(value, spec.value_type()) {
        Ok(value) => element.set_property_from_value(property, &value),
        Err(_) => log::warn!("{} has no {property} {value}", element.name()),
    }
}

impl Chain {
    /// `caps` is what goes in, `wanted` what is to come out.
    pub fn new(elements: Vec<gst::Element>, caps: gst::Caps, wanted: &gst::Caps) -> Result<Self, Trouble> {
        let got = Arc::new(Mutex::new(Got::default()));
        let input = gst::Pad::builder(gst::PadDirection::Src).name("in").build();
        let template = gst::PadTemplate::new("out", gst::PadDirection::Sink, gst::PadPresence::Always, wanted);
        let template = template.map_err(|error| Trouble::Unsupported(error.to_string()))?;
        let (buffers, events) = (got.clone(), got.clone());
        let output = gst::Pad::builder_from_template(&template)
            .name("out")
            .chain_function(move |_, _, buffer| {
                let mut got = lock(&buffers);
                let caps = got.caps.clone().ok_or(gst::FlowError::NotNegotiated)?;
                got.pieces.push(Piece { buffer, caps });
                Ok(gst::FlowSuccess::Ok)
            })
            .event_function(move |_, _, event| {
                if let gst::EventView::Caps(event) = event.view() {
                    lock(&events).caps = Some(event.caps_owned());
                }
                true
            })
            .query_function(|pad, parent, query| {
                if let gst::QueryViewMut::Allocation(allocation) = query.view_mut() {
                    // (Pictures may have room around them, and need not be copied out of it.)
                    allocation.add_allocation_meta::<gst_video::VideoMeta>(None);
                    return true;
                }
                gst::Pad::query_default(pad, parent, query)
            })
            .build();
        let chain = Self { elements, input, output, got, bus: gst::Bus::new(), caps };
        chain.start().map_err(|error| Trouble::Unsupported(error.to_string()))?;
        chain.failed().map_or(Ok(chain), |what| Err(Trouble::Unsupported(what)))
    }

    fn start(&self) -> Result<(), gst::glib::BoolError> {
        let no_pad = || gst::glib::bool_error!("An element without its pads");
        let (Some(first), Some(last)) = (self.elements.first(), self.elements.last()) else { return Err(no_pad()) };
        self.elements.iter().for_each(crate::guard::watch);
        for pair in self.elements.windows(2) {
            pair[0].link(&pair[1])?;
        }
        let failed = |error: gst::PadLinkError| gst::glib::bool_error!("Not linked: {error}");
        self.input.link(&first.static_pad("sink").ok_or_else(no_pad)?).map_err(failed)?;
        last.static_pad("src").ok_or_else(no_pad)?.link(&self.output).map_err(failed)?;
        self.output.set_active(true)?;
        for element in self.elements.iter().rev() {
            // (One error is enough: the page is told, and decides what comes next.)
            set(element, "max-errors", "0");
            element.set_bus(Some(&self.bus));
            element.set_state(gst::State::Playing).map_err(|error| gst::glib::bool_error!("{error}"))?;
        }
        self.input.set_active(true)?;
        self.input.push_event(gst::event::StreamStart::new("kweb"));
        self.begin()
    }

    /// Says what comes now; after a flush again, which forgets it.
    fn begin(&self) -> Result<(), gst::glib::BoolError> {
        if !self.input.push_event(gst::event::Caps::new(&self.caps)) {
            return Err(gst::glib::bool_error!("{} is refused", self.caps));
        }
        self.input.push_event(gst::event::Segment::new(&gst::FormattedSegment::<gst::ClockTime>::new()));
        Ok(())
    }

    /// The elements' errors; the first one if there are more.
    fn failed(&self) -> Option<String> {
        let mut first = None;
        while let Some(message) = self.bus.pop() {
            if let gst::MessageView::Error(error) = message.view() {
                first.get_or_insert_with(|| error.error().to_string());
            }
        }
        first
    }

    fn take(&self) -> Vec<Piece> {
        std::mem::take(&mut lock(&self.got).pieces)
    }

    pub fn push(&self, buffer: gst::Buffer) -> Result<Vec<Piece>, Trouble> {
        let flow = self.input.push(buffer);
        let failed = self.failed();
        match (flow, failed) {
            (Ok(_), None) => Ok(self.take()),
            (_, Some(what)) => broken(what),
            (Err(error), None) => broken(error.to_string()),
        }
    }

    /// What the elements still hold back; after it they start afresh.
    pub fn drain(&self) -> Result<Vec<Piece>, Trouble> {
        self.input.push_event(gst::event::Eos::new());
        let failed = self.failed();
        let pieces = self.take();
        self.input.push_event(gst::event::FlushStart::new());
        self.input.push_event(gst::event::FlushStop::builder(true).build());
        self.failed();
        self.begin().map_err(|error| Trouble::Broken(error.to_string()))?;
        failed.map_or(Ok(pieces), broken)
    }

    pub fn send(&self, event: gst::Event) -> bool {
        self.input.push_event(event)
    }
}

impl Drop for Chain {
    fn drop(&mut self) {
        for element in &self.elements {
            element.set_bus(None::<&gst::Bus>);
            if element.set_state(gst::State::Null).is_err() {
                log::warn!("{} doesn't stop", element.name());
            }
        }
        let _ = self.input.set_active(false);
        let _ = self.output.set_active(false);
    }
}

/// Bytes that are shared with script, as a buffer's memory.
pub(crate) struct Shared(pub Arc<Vec<u8>>);

impl AsRef<[u8]> for Shared {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}
