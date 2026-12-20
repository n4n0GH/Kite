//! A whole call between two sides in this program, over this computer's own address: made-up
//! devices (`KWEB_TEST_CAPTURE`), nothing leaves the computer.

use gstreamer as gst;
use gstreamer::prelude::*;
use kweb_capture::{Kind as Device, Track, Wish};
use kweb_rtc::jsep::{Type, Way};
use kweb_rtc::peer::{Happened, Peer};
use kweb_rtc::transport::{Channel, Config, Ice, Identity, News};
use kweb_rtc::Kind;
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
