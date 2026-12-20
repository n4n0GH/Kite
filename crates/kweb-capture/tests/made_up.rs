//! Opening, sharing and letting go, with the made-up devices. (One test: they go by the
//! environment.)

use gstreamer as gst;
use gstreamer::prelude::*;
use kweb_capture::{devices, forget_track, name_track, open, track_named, Kind, Range, Track, Trouble, Wish};
use std::time::Duration;

/// What a listener gets within a second and a half: how many buffers, the last one's first and
/// last byte, and whether it came to an end.
fn hear(track: &Track, then: impl FnOnce()) -> (usize, Option<(u8, u8)>, bool) {
    let (source, listener) = track.listen();
    let pipeline = gst::Pipeline::new();
    let sink = gstreamer_app::AppSink::builder().sync(false).build();
    pipeline.add_many([source.upcast_ref::<gst::Element>(), sink.upcast_ref()]).unwrap();
    source.link(&sink).unwrap();
    pipeline.set_state(gst::State::Playing).unwrap();
    std::thread::sleep(Duration::from_millis(700));
    then();
    let (mut count, mut last) = (0, None);
    while let Some(sample) = sink.try_pull_sample(gst::ClockTime::from_mseconds(400)) {
        count += 1;
        let map = sample.buffer().unwrap().map_readable().unwrap();
        last = Some((map[0], map[map.len() - 1]));
        if count > 60 {
            break;
        }
    }
    let ended = sink.is_eos();
    pipeline.set_state(gst::State::Null).unwrap();
    drop(listener);
    (count, last, ended)
}

#[test]
fn opened_once_heard_by_all_and_let_go() {
    std::env::set_var("KWEB_TEST_CAPTURE", "1");
    assert_eq!(devices().len(), 3);
    let camera = open(Kind::Camera, &Wish::default()).unwrap();
    let settings = camera.settings();
    assert_eq!((settings.label.as_str(), settings.width, settings.height, settings.frame_rate), ("Test Camera", 640, 480, 30.));
    // Red, as I420 has it: the first byte is the brightness, the last one the red of it.
    let (count, last, ended) = hear(&camera, || {});
    assert!(count > 15, "{count} pictures");
    assert!(last.is_some_and(|(y, v)| (60..100).contains(&y) && v > 200), "{last:?}");
    assert!(!ended);

    // Another track of the same: switched off for itself.
    let other = camera.another();
    other.set_enabled(false);
    assert_eq!(hear(&other, || {}).1, Some((16, 128)), "black");
    assert!(hear(&camera, || {}).1.is_some_and(|(y, _)| y > 50), "not the first one");

    // Asked for with another wish while it is open: as it is.
    let again = open(Kind::Camera, &Wish { width: Range::ideally(1280.), height: Range::ideally(720.), ..Wish::default() }).unwrap();
    assert_eq!(again.settings().width, 640);

    // Its listeners come to the end with it, the others don't.
    let (_, _, ended) = hear(&other, || other.stop());
    assert!(ended && other.ended() && !camera.ended());
    camera.stop();
    again.stop();
    std::thread::sleep(Duration::from_millis(100));
    let afresh = open(Kind::Camera, &Wish { width: Range::ideally(1280.), height: Range::ideally(720.), ..Wish::default() }).unwrap();
    assert_eq!(afresh.settings().width, 1280, "it was let go, and is opened as asked for");

    let smaller =
        open(Kind::Camera, &Wish { device: Some("other-camera".into()), width: Range::exactly(160.), height: Range::exactly(120.), ..Wish::default() })
            .unwrap();
    assert_eq!((smaller.settings().label.as_str(), smaller.settings().width), ("Other Camera", 160));
    assert_eq!(
        open(Kind::Camera, &Wish { device: Some("other-camera".into()), width: Range::exactly(4000.), ..Wish::default() }).err(),
        Some(Trouble::Unfit("width")),
        "not even with one that is open"
    );
    assert_eq!(open(Kind::Camera, &Wish { device: Some("gone".into()), ..Wish::default() }).err(), Some(Trouble::NoDevice));

    let microphone = open(Kind::Microphone, &Wish::default()).unwrap();
    assert_eq!((microphone.settings().sample_rate, microphone.settings().channels), (48_000, 1));
    assert!(hear(&microphone, || {}).0 > 10);
    microphone.set_enabled(false);
    assert_eq!(hear(&microphone, || {}).1, Some((0, 0)), "silence");

    name_track(7, microphone.clone());
    assert!(track_named(7).is_some());
    drop(microphone);
    forget_track(7);
    assert!(track_named(7).is_none());

    std::env::set_var("KWEB_TEST_CAPTURE", "busy");
    assert!(matches!(open(Kind::Microphone, &Wish::default()), Err(Trouble::Unreadable(_))));
    std::env::set_var("KWEB_TEST_CAPTURE", "none");
    assert_eq!((devices().len(), open(Kind::Camera, &Wish::default()).err()), (0, Some(Trouble::NoDevice)));
}
