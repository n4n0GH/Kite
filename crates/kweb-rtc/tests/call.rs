//! A whole call between two sides in this program, over this computer's own address: made-up
//! devices (`KWEB_TEST_CAPTURE`), nothing leaves the computer.

use gstreamer as gst;
use gstreamer::prelude::*;
use kweb_capture::{Kind as Device, Track, Wish};
use kweb_rtc::codecs::{Codec, ALL};
use kweb_rtc::jsep::{Type, Way};
use kweb_rtc::peer::{Happened, Peer};
use kweb_rtc::transform::Transform;
use kweb_rtc::transport::{Channel, Config, Ice, Identity, News};
use kweb_rtc::Kind;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

struct Side {
    peer: Peer,
    news: Receiver<Happened>,
    seen: Vec<String>,
    said: Vec<(u32, bool, Vec<u8>)>,
}

impl Side {
    fn new() -> Self {
        let (tx, news) = channel();
        let tx = std::sync::Mutex::new(tx);
        let tell = Arc::new(move |h| drop(tx.lock().unwrap().send(h)));
        let config = Config { hides_addresses: true, ..Default::default() };
        Self { peer: Peer::new(config, Identity::new().unwrap(), tell), news, seen: Vec::new(), said: Vec::new() }
    }
    fn listen(&mut self, other: &mut Side) {
        while let Ok(h) = self.news.try_recv() {
            match h {
                Happened::News(News::Candidate { candidate, .. }) => {
                    assert!(candidate.contains(".local "), "no address is shown: {candidate}");
                    other.peer.add_candidate(candidate);
                }
                Happened::News(News::Message { id, binary, data }) => self.said.push((id, binary, data)),
                Happened::News(News::Gone { .. }) => {}
                other => self.seen.push(format!("{other:?}")),
            }
        }
    }
}

fn until(a: &mut Side, b: &mut Side, what: &str, done: impl Fn(&Side, &Side) -> bool) {
    let began = Instant::now();
    while !done(a, b) {
        a.listen(b);
        b.listen(a);
        assert!(began.elapsed() < Duration::from_secs(12), "{what}: not yet.\n{:?}\n{:?}", a.seen, b.seen);
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// What a track gives: the middle of a picture, or how loud and how high a sound is.
fn look(track: &Track) -> (u8, u8, u8) {
    let (source, _listener) = track.listen();
    let pipeline = gst::Pipeline::new();
    let sink = gstreamer_app::AppSink::builder().sync(false).max_buffers(1).drop(true).build();
    pipeline.add_many([source.upcast_ref::<gst::Element>(), sink.upcast_ref()]).unwrap();
    source.link(&sink).unwrap();
    pipeline.set_state(gst::State::Playing).unwrap();
    let mut last = None;
    for _ in 0..25 {
        last = sink.try_pull_sample(gst::ClockTime::from_seconds(5)).or(last);
    }
    let sample = last.expect("something comes");
    let map = sample.buffer().unwrap().map_readable().unwrap();
    let result = match gstreamer_video::VideoInfo::from_caps(sample.caps().unwrap()) {
        Ok(info) => {
            let at = |plane: usize, by: u32| {
                map[info.offset()[plane] + info.stride()[plane] as usize * (info.height() / 2 / by) as usize + (info.width() / 2 / by) as usize]
            };
            (at(0, 1), at(1, 2), at(2, 2))
        }
        Err(_) => {
            let top = map.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).fold(0f32, f32::max);
            ((top * 100.) as u8, 0, 0)
        }
    };
    pipeline.set_state(gst::State::Null).unwrap();
    result
}

#[test]
fn seen_heard_and_written() {
    std::env::set_var("KWEB_TEST_CAPTURE", "1");
    let _ = env_logger::builder().is_test(true).try_init();
    let _ = gst::init();
    let (mut a, mut b) = (Side::new(), Side::new());
    let camera = kweb_capture::open(Device::Camera, &Wish::default()).unwrap();
    let microphone = kweb_capture::open(Device::Microphone, &Wish::default()).unwrap();
    for (kind, track) in [(Kind::Audio, microphone.clone()), (Kind::Video, camera.clone())] {
        let id = a.peer.negotiator.add_transceiver(kind, Way::Both, true);
        a.peer.set_track(id, Some(track));
    }
    let chat = a.peer.open_channel(Channel { label: "chat".into(), protocol: "p".into(), ordered: true, ..Default::default() });
    let offer = a.peer.negotiator.create_offer(false);
    a.peer.set_local(Type::Offer, &offer).unwrap();
    let told = b.peer.set_remote(Type::Offer, &offer).unwrap();
    assert_eq!(told.len(), 2);
    let answer = b.peer.negotiator.create_answer().unwrap();
    b.peer.set_local(Type::Answer, &answer).unwrap();
    a.peer.set_remote(Type::Answer, &answer).unwrap();

    let has = |s: &Side, what: &str| s.seen.iter().any(|n| n.contains(what));
    until(&mut a, &mut b, "a connection", |a, b| has(a, "Secure") && has(b, "Secure") && has(b, "ChannelOpen") && has(a, "ChannelOpen"));
    until(&mut a, &mut b, "the first packets", |_, b| has(b, "Began(\"0\")") && has(b, "Began(\"1\")"));
    let ids: Vec<u32> = b.peer.negotiator.transceivers.iter().map(|t| t.id).collect();
    let (sound, pictures) = (b.peer.received(ids[0]).unwrap(), b.peer.received(ids[1]).unwrap());
    let (loud, ..) = look(&sound);
    assert!((60..=100).contains(&loud), "the tone: {loud}");
    let (y, u, v) = look(&pictures);
    assert!((70..95).contains(&y) && (80..100).contains(&u) && v > 225, "red: {y} {u} {v}");
    assert_eq!((pictures.settings().width, pictures.settings().height), (640, 480));

    // Data: words, bytes, and much at once.
    a.peer.send(chat, false, "hello ö".into());
    a.peer.send(chat, true, vec![7; 200_000]);
    for n in 0..200u32 {
        a.peer.send(chat, true, vec![n as u8; 16_000]);
    }
    until(&mut a, &mut b, "the messages", |_, b| b.said.len() == 202);
    assert_eq!((b.said[0].1, &*b.said[0].2, b.said[1].2.len()), (false, "hello ö".as_bytes(), 200_000));
    assert!(b.said[2..].iter().enumerate().all(|(n, m)| m.2 == vec![n as u8; 16_000]));
    let back = b.said[0].0;
    b.peer.send(back, false, b"and back".to_vec());
    until(&mut a, &mut b, "an answer", |a, _| a.said.len() == 1);

    // Switched off: black. Another track in its place: blue, without a new round.
    camera.set_enabled(false);
    std::thread::sleep(Duration::from_millis(600));
    let (y, ..) = look(&pictures);
    assert!(y < 22, "black: {y}");
    let other = Wish { device: Some("other-camera".into()), ..Default::default() };
    let other = kweb_capture::open(Device::Camera, &other).unwrap();
    let id = a.peer.negotiator.transceivers[1].id;
    a.peer.set_track(id, Some(other));
    std::thread::sleep(Duration::from_millis(900));
    let (_, u, v) = look(&pictures);
    assert!(u > 225 && (95..125).contains(&v), "blue: {u} {v}");
    assert_eq!(pictures.settings().width, 320);

    // The other side now sends as well, on the same line.
    let id = ids[1];
    b.peer.negotiator.transceiver_mut(id).unwrap().way = Way::Both;
    camera.set_enabled(true);
    b.peer.set_track(id, Some(camera.another()));
    let offer = b.peer.negotiator.create_offer(false);
    b.peer.set_local(Type::Offer, &offer).unwrap();
    let told = a.peer.set_remote(Type::Offer, &offer).unwrap();
    assert!(told[0].fires);
    let answer = a.peer.negotiator.create_answer().unwrap();
    a.peer.set_local(Type::Answer, &answer).unwrap();
    b.peer.set_remote(Type::Answer, &answer).unwrap();
    until(&mut a, &mut b, "pictures the other way", |a, _| has(a, "Began(\"1\")"));
    let id = a.peer.negotiator.transceivers[1].id;
    let back = a.peer.received(id).unwrap();
    assert!(look(&back).2 > 225);

    // A whole picture, asked for: the other side hears so.
    for _ in 0..3 {
        b.peer.ask_whole("1");
        std::thread::sleep(Duration::from_millis(450));
    }
    std::thread::sleep(Duration::from_millis(1100));
    let plis = a.peer.statistics().unwrap().lock().unwrap().goes[&("1".to_owned(), String::new())].plis;
    let asked = b.peer.statistics().unwrap().lock().unwrap().comes["1"].plis;
    assert!(plis >= 3, "whole pictures asked for: {plis} (asked {asked})");
    let statistics = b.peer.statistics().unwrap();
    let s = statistics.lock().unwrap();
    assert!(s.comes["1"].packets > 20 && s.peer.as_ref().unwrap().selected_candidate_pair.is_some());
    drop(s);
    assert!(!has(&a, &format!("{:?}", Ice::Failed)) && !has(&a, "SecurityFailed") && !has(&b, "SecurityFailed"), "{:?} {:?}", a.seen, b.seen);

    b.peer.close();
    until(&mut a, &mut b, "the end", |a, _| has(a, "Closed"));
    assert!(!back.ended(), "that is the page's to say");
    a.peer.close();
    assert!(back.ended() && pictures.ended());
}

/// Two sides that are connected, one of which sends a camera (red) as `codec` and a tone.
fn call(codec: Codec, prepare: impl FnOnce(&mut Side, &mut Side)) -> (Side, Side) {
    std::env::set_var("KWEB_TEST_CAPTURE", "1");
    let _ = env_logger::builder().is_test(true).try_init();
    let _ = gst::init();
    let (mut a, mut b) = (Side::new(), Side::new());
    for (kind, device) in [(Kind::Audio, Device::Microphone), (Kind::Video, Device::Camera)] {
        let id = a.peer.negotiator.add_transceiver(kind, Way::Both, true);
        a.peer.set_track(id, Some(kweb_capture::open(device, &Wish::default()).unwrap()));
        if codec.kind == kind {
            let line = a.peer.negotiator.transceiver_mut(id).unwrap();
            line.preferred = ALL.iter().copied().filter(|c| c.is_same(&codec) || c.name == "telephone-event").collect();
        }
    }
    let offer = a.peer.negotiator.create_offer(false);
    a.peer.set_local(Type::Offer, &offer).unwrap();
    b.peer.set_remote(Type::Offer, &offer).unwrap();
    prepare(&mut a, &mut b);
    let answer = b.peer.negotiator.create_answer().unwrap();
    b.peer.set_local(Type::Answer, &answer).unwrap();
    a.peer.set_remote(Type::Answer, &answer).unwrap();
    until(&mut a, &mut b, "a connection and what comes", |_, b| b.seen.iter().filter(|n| n.contains("Began")).count() == 2);
    (a, b)
}

/// A page's worker that turns every bit from the 10th byte on around, so that only another can
/// make something of it. How many frames it has had, and how many whole pictures.
fn turn_around(transform: &Arc<Transform>) -> Arc<(AtomicU32, AtomicU32)> {
    let had = Arc::new((AtomicU32::new(0), AtomicU32::new(0)));
    let (wake, woken) = channel();
    let wake = std::sync::Mutex::new(wake);
    transform.begin(Arc::new(move || {
        let _ = wake.lock().unwrap().send(());
    }));
    let (transform, count) = (transform.clone(), had.clone());
    std::thread::spawn(move || {
        while woken.recv().is_ok() && !transform.is_over() {
            while let Some(mut frame) = transform.take() {
                let clear = if frame.codec.kind == Kind::Audio { 1 } else { 10 };
                frame.data.iter_mut().skip(clear).for_each(|b| *b = !*b);
                count.0.fetch_add(1, Ordering::Relaxed);
                count.1.fetch_add(frame.look.whole as u32, Ordering::Relaxed);
                transform.put(frame);
            }
        }
    });
    had
}

fn is_red((y, u, v): (u8, u8, u8)) -> bool {
    (70..95).contains(&y) && (80..100).contains(&u) && v > 225
}

#[test]
fn every_codec() {
    let _ = gst::init();
    let pictures = ["VP8", "VP9", "H264", "AV1"];
    let sound = ["opus", "G722", "PCMU", "PCMA"];
    for codec in pictures.iter().chain(&sound).filter_map(|name| ALL.iter().find(|c| c.name == *name)) {
        if !kweb_rtc::media::available().contains(codec) {
            eprintln!("{} can't be tried here", codec.name);
            continue;
        }
        let (mut a, mut b) = call(*codec, |_, _| {});
        let ids: Vec<u32> = b.peer.negotiator.transceivers.iter().map(|t| t.id).collect();
        let used = a.peer.negotiator.transceivers.iter().any(|t| t.send.first().is_some_and(|c| c.is_same(codec)));
        assert!(used, "{} is what is agreed on", codec.name);
        let (loud, ..) = look(&b.peer.received(ids[0]).unwrap());
        assert!((40..=100).contains(&loud), "the tone, with {}: {loud}", codec.name);
        let seen = look(&b.peer.received(ids[1]).unwrap());
        assert!(is_red(seen), "red, with {}: {seen:?}", codec.name);
        a.peer.close();
        b.peer.close();
    }
}

#[test]
fn through_workers() {
    let codec = *ALL.iter().find(|c| c.name == "VP8").unwrap();
    let all: Vec<Arc<Transform>> = (0..4).map(|_| Arc::default()).collect();
    let had: Vec<_> = all.iter().map(turn_around).collect();
    let (mut a, mut b) = call(codec, |a, b| {
        for (n, side) in [(0, a), (2, b)] {
            let ids: Vec<u32> = side.peer.negotiator.transceivers.iter().map(|t| t.id).collect();
            for (i, id) in ids.iter().enumerate() {
                assert!(side.peer.set_transform(*id, n == 0, Some(all[n + i].clone())));
            }
        }
    });
    let ids: Vec<u32> = b.peer.negotiator.transceivers.iter().map(|t| t.id).collect();
    let (sound, pictures) = (b.peer.received(ids[0]).unwrap(), b.peer.received(ids[1]).unwrap());
    let seen = look(&pictures);
    assert!(is_red(seen), "red: {seen:?}");
    assert!((60..=100).contains(&look(&sound).0));
    assert!(had.iter().all(|h| h.0.load(Ordering::Relaxed) > 10), "{had:?}");

    // A whole picture, from either end.
    all[1].take_made();
    for by_sender in [true, false] {
        let before = had[1].1.load(Ordering::Relaxed);
        let asked = if by_sender { all[1].make_whole(None) } else { all[3].ask_whole() };
        assert_eq!(asked, Ok(()));
        until(&mut a, &mut b, "a whole picture", |_, _| had[1].1.load(Ordering::Relaxed) > before);
    }
    assert!(all[1].take_made().iter().all(|(rid, first, _)| rid.is_empty() && *first));
    assert!(all[0].make_whole(None).is_err() && all[3].make_whole(None).is_err() && all[1].ask_whole().is_err());

    // The one that reads it gone: what comes is of no use. The other gone as well: clear again.
    let id = a.peer.negotiator.transceivers[1].id;
    assert!(b.peer.set_transform(ids[1], false, None) && a.peer.set_transform(id, true, None));
    assert!(all[1].is_over() && all[3].is_over());
    std::thread::sleep(Duration::from_millis(900));
    let seen = look(&pictures);
    assert!(is_red(seen), "red again: {seen:?}");
    a.peer.close();
    b.peer.close();
}

#[test]
fn a_telephones_keys() {
    let codec = *ALL.iter().find(|c| c.name == "opus").unwrap();
    let (mut a, mut b) = call(codec, |_, _| {});
    let (from, to) = (a.peer.negotiator.transceivers[0].id, b.peer.negotiator.transceivers[0].id);
    let track = b.peer.received(to).unwrap();
    let (source, _listener) = track.listen();
    let pipeline = gst::Pipeline::new();
    let sink = gstreamer_app::AppSink::builder().sync(false).build();
    pipeline.add_many([source.upcast_ref::<gst::Element>(), sink.upcast_ref()]).unwrap();
    source.link(&sink).unwrap();
    pipeline.set_state(gst::State::Playing).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    assert!(a.peer.has_keys(from) && a.peer.press(from, 5, 600));
    let mut wave: Vec<f32> = Vec::new();
    let began = Instant::now();
    while began.elapsed() < Duration::from_millis(1600) {
        if let Some(sample) = sink.try_pull_sample(gst::ClockTime::from_mseconds(100)) {
            let map = sample.buffer().unwrap().map_readable().unwrap();
            wave.extend(map.as_chunks::<4>().0.iter().step_by(2).map(|b| f32::from_le_bytes(*b)));
        }
    }
    // How much of a tone there is in each 20 ms.
    let of = |hz: f32, part: &[f32]| {
        let (mut x, mut y) = (0f32, 0f32);
        for (n, v) in part.iter().enumerate() {
            let turn = std::f32::consts::TAU * hz * n as f32 / 48_000.;
            (x, y) = (x + v * turn.cos(), y + v * turn.sin());
        }
        x.hypot(y) * 2. / part.len() as f32
    };
    let key = wave.chunks_exact(960).filter(|p| of(770., p) > 0.1 && of(1336., p) > 0.15).count();
    let other = wave.chunks_exact(960).filter(|p| of(941., p) > 0.12 && of(1209., p) > 0.12).count();
    assert!((26..=32).contains(&key) && other == 0, "the key 5 for 0.6 s: {key} parts of 20 ms; others {other}");
    pipeline.set_state(gst::State::Null).unwrap();
    a.peer.close();
    b.peer.close();
}

/// An offer of one side's and the other's answer.
fn agree(a: &mut Side, b: &mut Side, restart: bool) -> (String, String) {
    let offer = a.peer.negotiator.create_offer(restart);
    a.peer.set_local(Type::Offer, &offer).unwrap();
    b.peer.set_remote(Type::Offer, &offer).unwrap();
    let answer = b.peer.negotiator.create_answer().unwrap();
    b.peer.set_local(Type::Answer, &answer).unwrap();
    a.peer.set_remote(Type::Answer, &answer).unwrap();
    (offer, answer)
}

fn secret(description: &str) -> &str {
    description.lines().find_map(|line| line.strip_prefix("a=ice-ufrag:")).unwrap()
}

#[test]
fn channels_that_close() {
    let (mut a, mut b) = (Side::new(), Side::new());
    let channel = |label: &str, negotiated| Channel { label: label.into(), ordered: true, negotiated, ..Default::default() };
    let files = a.peer.open_channel(channel("files", None));
    // Closed before there is a connection, and its number given to another.
    let early = a.peer.open_channel(channel("early", Some(7)));
    a.peer.close_channel(early);
    let late = a.peer.open_channel(channel("late", Some(7)));
    b.peer.open_channel(channel("late", Some(7)));
    let first = agree(&mut a, &mut b, false);
    // Closed while it is being opened.
    let never = a.peer.open_channel(channel("never", None));
    a.peer.close_channel(never);
    let has = |s: &Side, what: &str| s.seen.iter().any(|n| n.contains(what));
    let opens = |id: u32| format!("ChannelOpen {{ id: {id}, ");
    until(&mut a, &mut b, "channels", |a, b| has(a, &opens(files)) && has(a, &opens(late)) && has(b, "label: \"files\""));
    assert!(!has(&a, &opens(never)) && !has(&a, &opens(early)) && !has(&a, "theirs: Some"), "{:?}", a.seen);

    // All that was sent before it was closed comes: more than the line takes at once.
    for n in 0..40u8 {
        a.peer.send(files, true, vec![n; 200_000]);
    }
    a.peer.send(files, true, vec![1; 1 << 20]);
    a.peer.close_channel(files);
    until(&mut a, &mut b, "the end of a channel", |a, b| has(a, &format!("ChannelClosed({files})")) && has(b, "ChannelClosed"));
    let sizes: Vec<usize> = b.said.iter().map(|(.., data)| data.len()).collect();
    assert_eq!(sizes, [vec![200_000; 40], vec![1 << 20]].concat());

    // Over again: both have other secrets, and what goes over it still does.
    let begun = a.seen.len();
    a.peer.negotiator.restart_ice();
    let second = agree(&mut a, &mut b, false);
    assert!(secret(&first.0) != secret(&second.0) && secret(&first.1) != secret(&second.1));
    a.peer.send(late, false, b"still there".to_vec());
    until(&mut a, &mut b, "a message after it", |a, b| {
        b.said.len() == 42 && a.seen[begun..].iter().any(|n| n.contains("Connected") || n.contains("Completed"))
    });
    // An offer that never was set changes nothing.
    b.peer.negotiator.create_offer(true);
    let third = agree(&mut a, &mut b, false);
    assert_eq!((secret(&second.0), secret(&second.1)), (secret(&third.0), secret(&third.1)));
    a.peer.send(late, false, b"and still".to_vec());
    until(&mut a, &mut b, "a message after that", |_, b| b.said.len() == 43);
    assert!(!has(&a, "SecurityFailed") && !has(&b, "SecurityFailed") && !has(&a, "Ice(Failed)"), "{:?} {:?}", a.seen, b.seen);
}
