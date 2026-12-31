//! What is played, for the echo canceller (`webrtcdsp`): it takes that out of what the microphone
//! hears. One probe for the program, while a microphone with the canceller is open; what calls
//! play (`Echo::push`) is mixed into it.

use crate::lock;
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app::AppSrc;
use kweb_bridge::Role;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};

/// The name `webrtcdsp` finds it by.
pub(crate) const PROBE: &str = "kweb-echo";

struct Probe {
    pipeline: gst::Pipeline,
    mixer: gst::Element,
    inputs: Vec<(u64, AppSrc, gst::Pad)>,
}

static PROBE_NOW: Mutex<Weak<Mutex<Probe>>> = Mutex::new(Weak::new());
static NEXT: AtomicU64 = AtomicU64::new(1);

/// Held by a microphone that cancels echoes: the probe is there for as long as one is.
pub(crate) struct Listening(#[allow(dead_code)] Arc<Mutex<Probe>>);

pub(crate) fn listen() -> Option<Listening> {
    let mut now = lock(&PROBE_NOW);
    if let Some(probe) = now.upgrade() {
        return Some(Listening(probe));
    }
    let make = |name: &str| gst::ElementFactory::make(name).build().ok();
    let pipeline = gst::Pipeline::new();
    let mixer = gst::ElementFactory::make("audiomixer").property("latency", 20_000_000u64).build().ok()?;
    let caps =
        gst::Caps::builder("audio/x-raw").field("format", "S16LE").field("layout", "interleaved").field("rate", 48000i32).field("channels", 1i32).build();
    let filter = gst::ElementFactory::make("capsfilter").property("caps", caps).build().ok()?;
    let probe = gst::ElementFactory::make("webrtcechoprobe").name(PROBE).build().ok()?;
    let sink = gst::ElementFactory::make("fakesink").property("sync", true).property("async", false).build().ok()?;
    let chain = [mixer.clone(), make("audioconvert")?, make("audioresample")?, filter, probe, sink];
    pipeline.add_many(&chain).ok()?;
    gst::Element::link_many(&chain).ok()?;
    // (Silence when nothing is played: the canceller wants to hear that too.)
    let quiet = gst::ElementFactory::make("audiotestsrc").property("is-live", true).property("volume", 0f64).build().ok()?;
    pipeline.add(&quiet).ok()?;
    quiet.link(&mixer).ok()?;
    pipeline.set_state(gst::State::Playing).ok()?;
    let probe = Arc::new(Mutex::new(Probe { pipeline, mixer, inputs: Vec::new() }));
    *now = Arc::downgrade(&probe);
    crate::afar::CANCELS.set(true);
    Some(Listening(probe))
}

impl Drop for Probe {
    fn drop(&mut self) {
        // (There may be another already.)
        crate::afar::CANCELS.set(lock(&PROBE_NOW).strong_count() > 0);
        let pipeline = self.pipeline.clone();
        let _ = std::thread::Builder::new().name("echo-end".into()).spawn(move || {
            let _ = pipeline.set_state(gst::State::Null);
        });
    }
}

/// What one source plays (the other side of a call), as interleaved F32LE sound.
pub struct Echo {
    id: u64,
}

impl Default for Echo {
    fn default() -> Self {
        Self::new()
    }
}

impl Echo {
    pub fn new() -> Self {
        Self { id: NEXT.fetch_add(1, Ordering::Relaxed) }
    }

    pub fn push(&self, sample: &gst::Sample) {
        if kweb_bridge::role() == Role::Page {
            return crate::afar::play(self.id, sample);
        }
        self.push_here(sample);
    }

    pub(crate) fn push_here(&self, sample: &gst::Sample) {
        let Some(probe) = lock(&PROBE_NOW).upgrade() else { return };
        let mut probe = lock(&probe);
        if !probe.inputs.iter().any(|(id, ..)| *id == self.id) {
            let source = AppSrc::builder().format(gst::Format::Time).is_live(true).do_timestamp(true).max_bytes(48000 * 8 / 5).build();
            source.set_property_from_str("leaky-type", "downstream");
            let convert = gst::ElementFactory::make("audioconvert").build();
            let Ok(convert) = convert else { return };
            let added = probe.pipeline.add_many([source.upcast_ref::<gst::Element>(), &convert]).is_ok() && source.link(&convert).is_ok();
            let pad = probe.mixer.request_pad_simple("sink_%u");
            let linked = added && pad.as_ref().zip(convert.static_pad("src")).is_some_and(|(pad, out)| out.link(pad).is_ok());
            let (true, Some(pad)) = (linked, &pad) else {
                // (Not left there: the next piece of sound tries again.)
                pad.iter().for_each(|pad| probe.mixer.release_request_pad(pad));
                let _ = probe.pipeline.remove_many([source.upcast_ref::<gst::Element>(), &convert]);
                return;
            };
            let _ = convert.sync_state_with_parent();
            let _ = source.sync_state_with_parent();
            probe.inputs.push((self.id, source, pad.clone()));
        }
        if let Some((_, source, _)) = probe.inputs.iter().find(|(id, ..)| *id == self.id) {
            if let (Some(caps), Some(buffer)) = (sample.caps(), sample.buffer()) {
                source.set_caps(Some(&caps.to_owned()));
                let mut buffer = buffer.to_owned();
                let b = buffer.make_mut();
                b.set_pts(None);
                b.set_dts(None);
                let _ = source.push_buffer(buffer);
            }
        }
    }
}

impl Drop for Echo {
    fn drop(&mut self) {
        if kweb_bridge::role() == Role::Page {
            return crate::afar::play_no_more(self.id);
        }
        let Some(probe) = lock(&PROBE_NOW).upgrade() else { return };
        let mut probe = lock(&probe);
        let Some(at) = probe.inputs.iter().position(|(id, ..)| *id == self.id) else { return };
        let (_, source, pad) = probe.inputs.swap_remove(at);
        let _ = source.end_of_stream();
        let (pipeline, mixer) = (probe.pipeline.clone(), probe.mixer.clone());
        // (Not here: the mixer may wait for the lock that is held.)
        let _ = std::thread::Builder::new().name("echo-input-end".into()).spawn(move || {
            let peer = pad.peer();
            mixer.release_request_pad(&pad);
            if let Some(convert) = peer.and_then(|p| p.parent_element()) {
                let _ = convert.set_state(gst::State::Null);
                let _ = pipeline.remove(&convert);
            }
            let _ = source.set_state(gst::State::Null);
            let _ = pipeline.remove(&source);
        });
    }
}
