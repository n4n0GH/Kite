//! What a device can do, and which of it fits what a page would like
//! (<https://w3c.github.io/mediacapture-main/#dfn-selectsettings>).

use crate::{Device, Kind, Settings, Trouble, Wish};
use gstreamer as gst;
use gstreamer_audio as audio;
use gstreamer_video as video;

/// A number a page would like: what it may be, and what would be best.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Range {
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub ideal: Option<f64>,
}

impl Range {
    pub fn exactly(value: f64) -> Self {
        Self { min: Some(value), max: Some(value), ideal: Some(value) }
    }
    pub fn ideally(value: f64) -> Self {
        Self { ideal: Some(value), ..Self::default() }
    }
    fn takes(&self, value: f64) -> bool {
        self.min.is_none_or(|min| value >= min - 0.01) && self.max.is_none_or(|max| value <= max + 0.01)
    }
    /// How far a value is from the best one, `usual` where the page has none: 0 to 1.
    fn distance(&self, value: f64, usual: f64) -> f64 {
        let best = self.best(usual);
        if value == best {
            0.
        } else {
            (value - best).abs() / value.abs().max(best.abs())
        }
    }
    fn best(&self, usual: f64) -> f64 {
        let best = self.ideal.unwrap_or(usual);
        best.max(self.min.unwrap_or(best)).min(self.max.unwrap_or(f64::INFINITY))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Mode {
    /// What the device is told to give: format, width, height, pictures a second.
    input: Option<(String, i32, i32, gst::Fraction)>,
    /// The size it is made, if that is another: across and down.
    size: Option<(Side, Side)>,
    /// The most pictures a second that are handed on.
    pub most: Option<f64>,
    rate: i32,
}

/// How long a side of a picture is to be. What it is made to keeps its shape as far as the sides
/// let it, and is changed no more than it must be.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Side {
    Exactly(i32),
    Within(i32, i32),
    /// As the other has it.
    Open,
}

impl Side {
    fn of(wish: &Range) -> Self {
        let side = |value: f64| (value as i32).max(1);
        match (wish.ideal, wish.min, wish.max) {
            (Some(ideal), ..) => Self::Exactly(even(wish.best(ideal))),
            (None, None, None) => Self::Open,
            (None, min, max) => Self::Within(min.map_or(1, side), max.map_or(i32::MAX, side)),
        }
    }

    /// Of a screen: no longer than it is, whatever is wished.
    fn at_most(wish: &Range) -> Self {
        let most = wish.ideal.into_iter().chain(wish.max).reduce(f64::min);
        most.map_or(Self::Open, |most| Self::Within(1, (most as i32).max(1)))
    }

    /// The shortest it can be.
    fn least(self) -> i32 {
        match self {
            Self::Exactly(value) | Self::Within(value, _) => value,
            Self::Open => 1,
        }
    }

    fn into_caps(self, caps: gst::caps::Builder<gst::caps::NoFeature>, name: &str) -> gst::caps::Builder<gst::caps::NoFeature> {
        match self {
            Self::Exactly(value) => caps.field(name, value),
            Self::Within(min, max) if min < max => caps.field(name, gst::IntRange::new(min, max)),
            Self::Within(min, _) => caps.field(name, min),
            Self::Open => caps,
        }
    }
}

impl Mode {
    /// For a device that doesn't say what it can do.
    pub fn any(wish: &Wish) -> Result<Self, Trouble> {
        Ok(Self { input: None, size: Self::size(Side::of(&wish.width), Side::of(&wish.height)), most: None, rate: 0 })
    }

    /// For a shared screen or window, which has whatever size it has, and may get another: made
    /// smaller if the page would have it so, and never larger.
    pub fn of_screen(wish: &Wish) -> Self {
        let most = wish.frame_rate.ideal.into_iter().chain(wish.frame_rate.max).reduce(f64::min);
        Self { input: None, size: Self::size(Side::at_most(&wish.width), Side::at_most(&wish.height)), most: most.filter(|most| *most > 0.), rate: 0 }
    }

    fn size(width: Side, height: Side) -> Option<(Side, Side)> {
        ((width, height) != (Side::Open, Side::Open)).then_some((width, height))
    }

    pub fn sound(wish: &Wish) -> Result<Self, Trouble> {
        let rate = wish.sample_rate.best(48_000.);
        if !(8_000. ..=192_000.).contains(&rate) {
            return Err(Trouble::Unfit("sampleRate"));
        }
        Ok(Self { input: None, size: None, most: None, rate: rate as i32 })
    }

    /// The best of what the device offers.
    pub fn choose(caps: &gst::Caps, wish: &Wish) -> Result<Self, Trouble> {
        let mut offers = Vec::new();
        for structure in caps.iter() {
            let format = structure.name().to_string();
            if format != "video/x-raw" && format != "image/jpeg" {
                continue;
            }
            let (Some(width), Some(height)) = (number(structure, "width", wish.width.best(640.)), number(structure, "height", wish.height.best(480.))) else {
                continue;
            };
            for rate in rates(structure, wish.frame_rate.best(30.)) {
                offers.push((format.clone(), width, height, rate));
            }
        }
        if offers.is_empty() {
            return Self::any(wish);
        }
        let fps = |rate: &gst::Fraction| f64::from(rate.numer()) / f64::from(rate.denom().max(1));
        offers.retain(|(_, _, _, rate)| wish.frame_rate.takes(fps(rate)));
        if offers.is_empty() {
            return Err(Trouble::Unfit("frameRate"));
        }
        let cost = |(format, width, height, rate): &(String, i32, i32, gst::Fraction)| {
            wish.width.distance(f64::from(*width), 640.)
                + wish.height.distance(f64::from(*height), 480.)
                + wish.frame_rate.distance(fps(rate), 30.)
                // (Pictures that come packed take work.)
                + if format == "image/jpeg" { 0.01 } else { 0. }
        };
        let best = |offers: &[(String, i32, i32, gst::Fraction)]| offers.iter().min_by(|a, b| cost(a).total_cmp(&cost(b))).cloned();
        let as_it_is: Vec<_> = offers.iter().filter(|(_, w, h, _)| wish.width.takes(f64::from(*w)) && wish.height.takes(f64::from(*h))).cloned().collect();
        if let Some(offer) = best(&as_it_is) {
            return Ok(Self { input: Some(offer), size: None, most: None, rate: 0 });
        }
        // Made smaller, from a larger one.
        let size = (Side::of(&wish.width), Side::of(&wish.height));
        offers.retain(|(_, width, _, _)| *width >= size.0.least());
        if offers.is_empty() {
            return Err(Trouble::Unfit("width"));
        }
        offers.retain(|(_, _, height, _)| *height >= size.1.least());
        let offer = best(&offers).ok_or(Trouble::Unfit("height"))?;
        Ok(Self { input: Some(offer), size: Some(size), most: None, rate: 0 })
    }

    pub fn is_jpeg(&self) -> bool {
        self.input.as_ref().is_some_and(|(format, ..)| format == "image/jpeg")
    }

    pub fn input_caps(&self) -> Option<gst::Caps> {
        let (format, width, height, rate) = self.input.as_ref()?;
        Some(gst::Caps::builder(format.as_str()).field("width", *width).field("height", *height).field("framerate", *rate).build())
    }
}

fn even(value: f64) -> i32 {
    (value as i32).max(2) & !1
}

/// The number a device offers for a field, the one nearest to `best` of several.
fn number(structure: &gst::StructureRef, name: &str, best: f64) -> Option<i32> {
    if let Ok(value) = structure.get::<i32>(name) {
        return Some(value);
    }
    if let Ok(range) = structure.get::<gst::IntRange<i32>>(name) {
        return Some((best as i32).clamp(range.min(), range.max()));
    }
    let list = structure.get::<gst::List>(name).ok()?;
    let values = list.iter().filter_map(|value| value.get::<i32>().ok());
    values.min_by(|a, b| (f64::from(*a) - best).abs().total_cmp(&(f64::from(*b) - best).abs()))
}

fn rates(structure: &gst::StructureRef, best: f64) -> Vec<gst::Fraction> {
    if let Ok(rate) = structure.get::<gst::Fraction>("framerate") {
        return vec![rate];
    }
    if let Ok(list) = structure.get::<gst::List>("framerate") {
        return list.iter().filter_map(|value| value.get::<gst::Fraction>().ok()).collect();
    }
    if let Ok(range) = structure.get::<gst::FractionRange>("framerate") {
        let best = gst::Fraction::new(best as i32, 1);
        return vec![best.max(range.min()).min(range.max())];
    }
    Vec::new()
}

/// What comes after the device's own elements.
pub(crate) fn converters(kind: Kind, mode: &Mode) -> Vec<&'static str> {
    match kind {
        Kind::Microphone => vec!["audioconvert", "audioresample"],
        Kind::Camera if mode.size.is_some() => vec!["videoconvert", "videoscale"],
        Kind::Camera => vec!["videoconvert"],
    }
}

/// What listeners get.
pub(crate) fn output_caps(kind: Kind, mode: &Mode) -> gst::Caps {
    match kind {
        Kind::Microphone => {
            gst::Caps::builder("audio/x-raw").field("format", "F32LE").field("layout", "interleaved").field("channels", 1i32).field("rate", mode.rate).build()
        }
        Kind::Camera => {
            let mut caps = gst::Caps::builder("video/x-raw").field("format", "I420");
            if let Some((width, height)) = mode.size {
                caps = height.into_caps(width.into_caps(caps, "width"), "height").field("pixel-aspect-ratio", gst::Fraction::new(1, 1));
            }
            caps.build()
        }
    }
}

pub(crate) fn settings(device: &Device, caps: &gst::Caps) -> Settings {
    let mut settings = Settings { device: device.id.clone(), label: device.label.clone(), ..Settings::default() };
    if let Ok(info) = video::VideoInfo::from_caps(caps) {
        (settings.width, settings.height) = (info.width(), info.height());
        settings.frame_rate = f64::from(info.fps().numer()) / f64::from(info.fps().denom().max(1));
    } else if let Ok(info) = audio::AudioInfo::from_caps(caps) {
        (settings.sample_rate, settings.channels) = (info.rate(), info.channels());
    }
    settings
}

/// As much of nothing as there is in this: a black picture, or silence.
pub(crate) fn nothing_like(sample: &gst::Sample) -> gst::Buffer {
    let size = sample.buffer().map_or(0, |buffer| buffer.size());
    let mut bytes = vec![0u8; size];
    if let Some(info) = sample.caps().and_then(|caps| video::VideoInfo::from_caps(caps).ok()) {
        let colours = info.offset().get(1).copied().unwrap_or(0).min(size);
        bytes[..colours].fill(16);
        bytes[colours..].fill(128);
    }
    let mut buffer = gst::Buffer::from_mut_slice(bytes);
    if let (Some(buffer), Some(like)) = (buffer.get_mut(), sample.buffer()) {
        buffer.set_duration(like.duration());
    }
    buffer
}

#[cfg(test)]
mod tests {
    use super::*;
    use gstreamer::prelude::*;

    /// What comes out of a picture of this size.
    fn made(from: (i32, i32), mode: &Mode) -> (i32, i32) {
        gst::init().unwrap();
        let source = gst::ElementFactory::make("videotestsrc").property("num-buffers", 1i32).build().unwrap();
        let caps = gst::Caps::builder("video/x-raw").field("width", from.0).field("height", from.1).build();
        let filter = gst::ElementFactory::make("capsfilter").property("caps", caps).build().unwrap();
        let mut chain = vec![source, filter];
        chain.extend(converters(Kind::Camera, mode).iter().map(|name| gst::ElementFactory::make(name).build().unwrap()));
        let sink = gstreamer_app::AppSink::builder().caps(&output_caps(Kind::Camera, mode)).sync(false).build();
        chain.push(sink.clone().upcast());
        let pipeline = gst::Pipeline::new();
        pipeline.add_many(&chain).unwrap();
        gst::Element::link_many(&chain).unwrap();
        pipeline.set_state(gst::State::Playing).unwrap();
        let info = video::VideoInfo::from_caps(sink.pull_sample().unwrap().caps().unwrap()).unwrap();
        pipeline.set_state(gst::State::Null).unwrap();
        (info.width() as i32, info.height() as i32)
    }

    #[test]
    fn a_screen_keeps_its_shape() {
        let most = |value| Range { max: Some(value), ..Range::default() };
        let of = |from, width, height| made(from, &Mode::of_screen(&Wish { width, height, ..Wish::default() }));
        let any = Range::default();
        assert_eq!(of((2560, 1440), any, any), (2560, 1440));
        assert_eq!(of((2560, 1440), most(1920.), most(1080.)), (1920, 1080));
        assert_eq!(of((2560, 1440), Range::ideally(1280.), any), (1280, 720));
        assert_eq!(of((3440, 1440), most(1920.), most(1080.)), (1920, 804), "a wide one");
        assert_eq!(of((1080, 1920), most(1920.), most(1080.)), (608, 1080), "one that stands");
        assert_eq!(of((801, 603), Range::ideally(1920.), Range::ideally(1080.)), (801, 603), "a window is not blown up");
        assert_eq!(Mode::of_screen(&Wish { frame_rate: Range { max: Some(5.), ideal: Some(30.), ..any }, ..Wish::default() }).most, Some(5.));
    }

    #[test]
    fn a_side_the_page_leaves_open() {
        let mode = |width, height| Mode::any(&Wish { width, height, ..Wish::default() }).unwrap();
        let any = Range::default();
        assert_eq!(made((640, 480), &mode(Range::exactly(320.), any)), (320, 240));
        assert_eq!(made((1280, 720), &mode(any, Range::ideally(360.))), (640, 360));
        assert_eq!(made((1920, 1080), &mode(Range { max: Some(1280.), ..any }, any)), (1280, 720));
        assert_eq!(made((640, 480), &mode(Range::exactly(320.), Range::exactly(320.))), (320, 320));
    }

    fn choose(wish: Wish) -> Result<((i32, i32), bool), Trouble> {
        gst::init().unwrap();
        let caps: gst::Caps = "video/x-raw,width=640,height=480,framerate=30/1;video/x-raw,width=1280,height=720,framerate={30/1,10/1};image/jpeg,width=1920,height=1080,framerate=30/1;video/x-raw,width=1920,height=1080,framerate=5/1"
            .parse()
            .unwrap();
        Mode::choose(&caps, &wish).map(|mode| (made(mode.input.as_ref().map(|(_, w, h, _)| (*w, *h)).unwrap(), &mode), mode.is_jpeg()))
    }

    #[test]
    fn the_mode_that_fits_best() {
        let wide = |value| Wish { width: value, ..Wish::default() };
        assert_eq!(choose(Wish::default()), Ok(((640, 480), false)));
        assert_eq!(choose(Wish { width: Range::ideally(1280.), height: Range::ideally(720.), ..Wish::default() }), Ok(((1280, 720), false)));
        // (Rather packed than five pictures a second.)
        assert_eq!(choose(Wish { width: Range::ideally(1920.), height: Range::ideally(1080.), ..Wish::default() }), Ok(((1920, 1080), true)));
        assert_eq!(choose(wide(Range { min: Some(1000.), ..Range::default() })), Ok(((1280, 720), false)));
        assert_eq!(choose(Wish { width: Range::exactly(320.), height: Range::exactly(240.), ..Wish::default() }), Ok(((320, 240), false)), "made smaller");
        assert_eq!(choose(wide(Range::exactly(320.))), Ok(((320, 240), false)), "in its shape");
        assert_eq!(choose(wide(Range { min: Some(4000.), ..Range::default() })), Err(Trouble::Unfit("width")));
        assert_eq!(choose(Wish { frame_rate: Range { min: Some(60.), ..Range::default() }, ..Wish::default() }), Err(Trouble::Unfit("frameRate")));
    }
}
