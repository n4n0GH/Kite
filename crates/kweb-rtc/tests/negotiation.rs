//! Two sides, or one and Firefox's own words (recorded from Firefox), agree: no network.

use kweb_rtc::codecs;
use kweb_rtc::jsep::{Bundling, Line, Negotiator, Signaling, Told, Trouble, Type, Way};
use kweb_rtc::sdp::Description;
use kweb_rtc::Kind::{Audio, Video};

const FIREFOX_OFFERS: &str = include_str!("firefox-offer.sdp");
const FIREFOX_ANSWERS: &str = include_str!("firefox-answer.sdp");

fn side() -> Negotiator {
    Negotiator::new(codecs::ALL.to_vec(), "AA:BB".into())
}
fn sends(side: &mut Negotiator, kind: kweb_rtc::Kind, stream: &str) -> u32 {
    let id = side.add_transceiver(kind, Way::Both, true);
    side.transceiver_mut(id).unwrap().streams = vec![stream.into()];
    id
}
/// A whole round: `a` offers, `b` answers.
fn round(a: &mut Negotiator, b: &mut Negotiator) -> (kweb_rtc::jsep::Plan, kweb_rtc::jsep::Plan, Vec<Told>, Vec<Told>) {
    let offer = a.create_offer(false);
    assert_eq!(a.set_local(Type::Offer, &offer).unwrap(), None);
    let (none, b_told) = b.set_remote(Type::Offer, &offer).unwrap();
    assert_eq!(none, None);
    let answer = b.create_answer().unwrap();
    let b_plan = b.set_local(Type::Answer, &answer).unwrap().unwrap();
    let (a_plan, a_told) = a.set_remote(Type::Answer, &answer).unwrap();
    assert_eq!((a.state, b.state), (Signaling::Stable, Signaling::Stable));
    (a_plan.unwrap(), b_plan, a_told, b_told)
}
fn ways(plan: &kweb_rtc::jsep::Plan) -> Vec<(String, Way)> {
    plan.lines
        .iter()
        .map(|l| match l {
            Line::Media { mid, way, .. } => (mid.clone(), *way),
            Line::Data { mid, .. } => (mid.clone(), Way::Both),
            Line::Nothing { mid, .. } => (mid.clone(), Way::None),
        })
        .collect()
}

/// What is the same in every description of the kind: without ids and keys.
fn shape(text: &str) -> Vec<String> {
    let of = |l: &str| {
        let name = l.split([':', ' ']).next().unwrap_or_default().to_owned();
        match &*name {
            "a=fingerprint" | "a=ice-pwd" | "a=ice-ufrag" | "a=ssrc" | "a=ssrc-group" | "a=msid" | "o=mozilla...THIS_IS_SDPARTA-99.0" => name,
            _ => l.to_owned(),
        }
    };
    text.lines().map(of).collect()
}

fn same(mine: Vec<String>, theirs: Vec<String>) {
    let at = mine.iter().zip(&theirs).position(|(a, b)| a != b);
    assert!(at.is_none() && mine.len() == theirs.len(), "line {at:?}: {:?}, not {:?}", at.map(|i| &mine[i]), at.map(|i| &theirs[i]));
}

#[test]
fn offers_as_firefox_does() {
    let mut a = side();
    sends(&mut a, Audio, "{s}");
    sends(&mut a, Video, "{s}");
    a.wants_data = true;
    same(shape(&a.create_offer(false)), shape(FIREFOX_OFFERS));
}

#[test]
fn answers_firefox() {
    let mut b = side();
    sends(&mut b, Audio, "{s}");
    sends(&mut b, Video, "{s}");
    let (_, told) = b.set_remote(Type::Offer, FIREFOX_OFFERS).unwrap();
    assert_eq!(told.iter().map(|t| (t.fires, t.new, t.streams.len())).collect::<Vec<_>>(), [(true, false, 1), (true, false, 1)]);
    let answer = b.create_answer().unwrap();
    same(shape(&answer), shape(FIREFOX_ANSWERS));
    let plan = b.set_local(Type::Answer, &answer).unwrap().unwrap();
    assert!(plan.begins && !plan.offered && plan.fingerprint.starts_with("sha-256 A1:CE"));
    assert_eq!(ways(&plan), [("0".into(), Way::Both), ("1".into(), Way::Both), ("2".into(), Way::Both)]);
    let Line::Media { codecs, comes, .. } = &plan.lines[1] else { panic!() };
    assert_eq!((codecs[0].name, codecs[0].number, codecs[0].again, comes.len()), ("VP8", 120, Some(124), 1));
    assert!(!b.is_needed());
}

#[test]
fn both_ways_and_then_less() {
    let (mut a, mut b) = (side(), side());
    assert!(!a.is_needed());
    let (sound, video) = (sends(&mut a, Audio, "{one}"), sends(&mut a, Video, "{one}"));
    assert!(a.is_needed());
    let (plan, other, a_told, b_told) = round(&mut a, &mut b);
    assert_eq!((plan.offered, plan.begins, other.offered, other.begins), (true, false, false, true));
    assert_eq!((&plan.own, &plan.other), (&other.other, &other.own));
    // The other side takes it, and sends nothing itself.
    assert_eq!(ways(&plan), [("0".into(), Way::Send), ("1".into(), Way::Send)]);
    assert_eq!(a_told, []);
    assert_eq!(b_told.iter().map(|t| (t.new, t.comes, t.fires, t.streams[0].clone())).collect::<Vec<_>>(), vec![(true, true, true, "{one}".to_owned()); 2]);
    assert_eq!(
        b.transceivers.iter().map(|t| (t.kind, t.way, t.agreed)).collect::<Vec<_>>(),
        [(Audio, Way::Receive, Some(Way::Receive)), (Video, Way::Receive, Some(Way::Receive))]
    );
    assert!(!a.is_needed() && !b.is_needed());
    // It answers with its own picture on the same line.
    let back = b.transceivers[1].id;
    let t = b.transceiver_mut(back).unwrap();
    (t.way, t.streams) = (Way::Both, vec!["{two}".into()]);
    assert!(b.is_needed());
    let (plan, _, _, a_told) = round(&mut b, &mut a);
    assert_eq!(ways(&plan), [("0".into(), Way::Receive), ("1".into(), Way::Both)]);
    assert_eq!(a_told, [Told { id: video, new: false, comes: true, fires: true, streams: vec!["{two}".into()] }]);
    // The first stops sending sound: the other hears that it ended.
    a.transceiver_mut(sound).unwrap().way = Way::Receive;
    assert!(a.is_needed());
    let (_, _, _, b_told) = round(&mut a, &mut b);
    assert_eq!(b_told.iter().map(|t| (t.comes, t.fires)).collect::<Vec<_>>(), [(false, false)]);
    assert!(!a.is_needed() && !b.is_needed());
}

#[test]
fn stopped_and_the_line_used_again() {
    let (mut a, mut b) = (side(), side());
    let first = sends(&mut a, Audio, "{s}");
    let second = sends(&mut a, Video, "{s}");
    round(&mut a, &mut b);
    a.transceiver_mut(first).unwrap().stopping = true;
    assert!(a.is_needed());
    let (plan, ..) = round(&mut a, &mut b);
    assert!(matches!(&plan.lines[0], Line::Nothing { .. }));
    a.forget_stopped();
    b.forget_stopped();
    assert_eq!((a.transceivers.len(), b.transceivers.len()), (1, 1));
    assert!(!a.is_needed());
    sends(&mut a, Video, "{t}");
    let (plan, ..) = round(&mut a, &mut b);
    assert_eq!(ways(&plan), [("2".into(), Way::Send), ("1".into(), Way::Send)]);
    assert!(a.transceiver(second).unwrap().mid.as_deref() == Some("1"));
}

#[test]
fn both_offer_at_once() {
    let (mut a, mut b) = (side(), side());
    sends(&mut a, Audio, "{a}");
    sends(&mut b, Video, "{b}");
    let (from_a, from_b) = (a.create_offer(false), b.create_offer(false));
    a.set_local(Type::Offer, &from_a).unwrap();
    b.set_local(Type::Offer, &from_b).unwrap();
    // `b` gives way: its own offer is taken back.
    b.set_remote(Type::Offer, &from_a).unwrap();
    assert_eq!(b.state, Signaling::RemoteOffer);
    let answer = b.create_answer().unwrap();
    b.set_local(Type::Answer, &answer).unwrap();
    a.set_remote(Type::Answer, &answer).unwrap();
    assert!(b.is_needed(), "its picture is still to be offered");
    let (plan, _, _, told) = round(&mut b, &mut a);
    assert_eq!(ways(&plan), [("0".into(), Way::Receive), ("1".into(), Way::Send)]);
    assert!(told[0].fires);
}

#[test]
fn taken_back() {
    let (mut a, mut b) = (side(), side());
    sends(&mut a, Audio, "{a}");
    let offer = a.create_offer(false);
    let (_, told) = b.set_remote(Type::Offer, &offer).unwrap();
    assert!(told[0].fires && b.transceivers.len() == 1);
    let (_, told) = b.set_remote(Type::Rollback, "").unwrap();
    assert!(!told[0].comes && b.transceivers.is_empty() && b.state == Signaling::Stable);
    a.set_local(Type::Offer, &offer).unwrap();
    a.set_local(Type::Rollback, "").unwrap();
    assert!(a.state == Signaling::Stable && a.transceivers[0].mid.is_none() && a.is_needed());
    assert!(matches!(a.set_local(Type::Rollback, ""), Err(Trouble::State(_))));
    round(&mut a, &mut b);
}

#[test]
fn numbers_of_whoever_offers_first() {
    // As Chromium numbers them.
    let offer = "v=0\r\no=- 1 2 IN IP4 127.0.0.1\r\ns=-\r\nt=0 0\r\na=group:BUNDLE 0\r\nm=video 9 UDP/TLS/RTP/SAVPF 96 97 109 124\r\nc=IN IP4 0.0.0.0\r\na=ice-ufrag:abcd\r\na=ice-pwd:0123456789012345678901\r\na=fingerprint:sha-256 AA:BB\r\na=setup:actpass\r\na=mid:0\r\na=extmap:13 urn:3gpp:video-orientation\r\na=extmap:4 urn:ietf:params:rtp-hdrext:sdes:mid\r\na=sendrecv\r\na=msid:- t\r\na=rtcp-mux\r\na=rtpmap:96 VP8/90000\r\na=rtcp-fb:96 nack\r\na=rtcp-fb:96 nack pli\r\na=rtpmap:97 rtx/90000\r\na=fmtp:97 apt=96\r\na=rtpmap:109 H264/90000\r\na=fmtp:109 level-asymmetry-allowed=1;packetization-mode=1;profile-level-id=42e01f\r\na=rtpmap:124 rtx/90000\r\na=fmtp:124 apt=109\r\na=ssrc:11 cname:x\r\na=ssrc:12 cname:x\r\na=ssrc-group:FID 11 12\r\n";
    let mut b = side();
    let (_, told) = b.set_remote(Type::Offer, offer).unwrap();
    assert_eq!(told[0].streams, Vec::<String>::new());
    let answer = b.create_answer().unwrap();
    let plan = b.set_local(Type::Answer, &answer).unwrap().unwrap();
    let Line::Media { codecs, extensions, comes, .. } = &plan.lines[0] else { panic!() };
    assert_eq!(codecs.iter().map(|c| (c.name, c.number, c.again)).collect::<Vec<_>>(), [("VP8", 96, Some(97)), ("H264", 109, Some(124))]);
    assert_eq!((extensions.len(), comes), (2, &vec![(11, Some(12))]));
    // From then on they are this side's as well, and opus has got out of the way.
    sends(&mut b, Audio, "{s}");
    let next = Description::parse(&b.create_offer(false)).unwrap();
    let all: Vec<_> = next.sections.iter().flat_map(|s| s.media_formats()).map(|f| f.number).collect();
    let mut once = all.clone();
    once.sort();
    once.dedup();
    assert_eq!(once.len(), all.len(), "no number twice: {all:?}");
    assert_eq!(next.sections[0].formats[0], "96");
    let mut numbers: Vec<_> = next.sections.iter().flat_map(|s| s.extensions()).map(|(n, _, name)| (n, name)).collect();
    numbers.sort();
    numbers.dedup();
    let count = numbers.len();
    numbers.dedup_by_key(|(n, _)| *n);
    assert_eq!(numbers.len(), count, "one number, one extension");
}

#[test]
fn what_is_not_one() {
    let mut a = side();
    assert!(matches!(a.set_remote(Type::Answer, FIREFOX_ANSWERS), Err(Trouble::State(_))));
    assert!(matches!(a.set_remote(Type::Offer, "nonsense"), Err(Trouble::Syntax(1, _))));
    assert!(matches!(a.set_remote(Type::Offer, "v=0\r\nm=audio\r\n"), Err(Trouble::Syntax(2, _))));
    assert!(matches!(a.set_remote(Type::Offer, &FIREFOX_OFFERS.replace("a=ice-pwd", "a=x-pwd")), Err(Trouble::Invalid(_))));
    assert!(matches!(a.create_answer(), Err(Trouble::State(_))));
    assert_eq!((a.state, a.transceivers.len()), (Signaling::Stable, 0));
    // Candidates come into the text the page reads, with the end of them.
    a.wants_data = true;
    let offer = a.create_offer(false);
    a.set_local(Type::Offer, &offer).unwrap();
    let secret = a.own_secret().name.clone();
    a.add_candidate(&secret, "candidate:0 1 UDP 1 x.local 5 typ host".into());
    a.no_more_candidates(&secret);
    let (kind, text) = a.local(true).unwrap();
    assert!(kind == Type::Offer && text.contains("a=candidate:0 1 UDP") && text.contains("a=end-of-candidates\r\n"));
    assert!(a.local(false).is_none());
}

#[test]
fn several_sizes() {
    let (mut a, mut b) = (side(), side());
    let id = sends(&mut a, Video, "{s}");
    a.transceiver_mut(id).unwrap().encodings = ["h", "m", "l"].map(kweb_rtc::jsep::Encoding::new).to_vec();
    let offer = a.create_offer(false);
    assert!(offer.contains("a=simulcast:send h;m;l\r\n") && offer.contains("a=rid:m send\r\n"));
    // Firefox takes no layers: its answer doesn't say so, and one is sent.
    let (plan, ..) = round(&mut a, &mut b);
    let (_, answer) = b.local(false).unwrap();
    assert!(!answer.contains("a=rid") && !answer.contains("simulcast"), "{answer}");
    let Line::Media { sends: goes, .. } = &plan.lines[0] else { panic!() };
    assert_eq!(goes.iter().map(|s| &*s.0).collect::<Vec<_>>(), [""]);

    // A server that passes on what each of many can take says which it wants.
    let mut a = side();
    let id = sends(&mut a, Video, "{s}");
    a.transceiver_mut(id).unwrap().encodings = ["h", "m", "l"].map(kweb_rtc::jsep::Encoding::new).to_vec();
    let offer = a.create_offer(false);
    a.set_local(Type::Offer, &offer).unwrap();
    let mut b = side();
    b.set_remote(Type::Offer, &offer).unwrap();
    let answer =
        b.create_answer().unwrap() + "a=rid:h recv\r\na=rid:l recv\r\na=simulcast:recv h;l\r\na=extmap:10 urn:ietf:params:rtp-hdrext:sdes:rtp-stream-id\r\n";
    let (plan, _) = a.set_remote(Type::Answer, &answer).unwrap();
    let Line::Media { sends, extensions, .. } = &plan.unwrap().lines[0] else { panic!() };
    assert_eq!(sends.iter().map(|s| &*s.0).collect::<Vec<_>>(), ["h", "l"]);
    assert!(extensions.iter().any(|(n, name)| *n == 10 && name == codecs::RID));
}

#[test]
fn what_the_page_prefers() {
    let chosen = |names: &[&str], again: bool| {
        let all = codecs::ALL.iter().filter(|c| names.contains(&c.name));
        all.map(|c| codecs::Codec { again: c.again.filter(|_| again), ..*c }).collect::<Vec<_>>()
    };
    let formats = |text: &str| Description::parse(text).unwrap().sections[0].formats.join(" ");
    // Of the one who offers: the others aren't there, nor is what is sent again if it is left out.
    let (mut a, mut b) = (side(), side());
    let id = a.add_transceiver(Video, Way::Both, false);
    a.transceiver_mut(id).unwrap().preferred = chosen(&["AV1", "VP9"], true);
    assert_eq!(formats(&a.create_offer(false)), "121 125 99 100");
    a.transceiver_mut(id).unwrap().preferred = chosen(&["VP8", "red", "ulpfec"], false);
    let offer = a.create_offer(false);
    assert_eq!(formats(&offer), "120 123 122");
    let (_, plan, ..) = round(&mut a, &mut b);
    let Line::Media { codecs, .. } = &plan.lines[0] else { panic!() };
    assert_eq!(codecs.iter().map(|c| (c.name, c.again)).collect::<Vec<_>>(), [("VP8", None), ("ulpfec", None), ("red", None)]);
    // Of the one who answers: it takes only those, but may send what the other takes.
    let (mut a, mut b) = (side(), side());
    a.add_transceiver(Video, Way::Both, false);
    let offer = a.create_offer(false);
    a.set_local(Type::Offer, &offer).unwrap();
    b.set_remote(Type::Offer, &offer).unwrap();
    let t = &mut b.transceivers[0];
    (t.way, t.preferred) = (Way::Both, chosen(&["H264", "AV1"], false));
    let answer = b.create_answer().unwrap();
    assert_eq!(formats(&answer), "126 97 105 103 99");
    b.set_local(Type::Answer, &answer).unwrap();
    a.set_remote(Type::Answer, &answer).unwrap();
    let names = |codecs: &[codecs::Codec]| codecs.iter().map(|c| c.number).collect::<Vec<_>>();
    assert_eq!(names(&a.transceivers[0].send), [126, 97, 105, 103, 99]);
    assert_eq!(names(&a.transceivers[0].receive), [126, 97, 105, 103, 99, 120, 121, 123, 122], "all it offered may come");
    assert_eq!((b.transceivers[0].send[0].number, names(&b.transceivers[0].receive)), (126, vec![126, 97, 105, 103, 99]));
    // The next offer begins with what is used, and has the rest behind it.
    assert_eq!(formats(&a.create_offer(false)), "126 127 97 98 105 106 103 104 99 100 120 124 121 125 123 122 119");
}

#[test]
fn which_have_a_connection_of_their_own() {
    let ports = |bundling: Bundling| {
        let mut a = side();
        a.bundling = bundling;
        for kind in [Audio, Video, Video] {
            a.add_transceiver(kind, Way::Both, false);
        }
        let offer = Description::parse(&a.create_offer(false)).unwrap();
        assert!(offer.sections.iter().all(|s| !s.is_refused()) && offer.bundle().len() == 3);
        offer.sections.iter().map(|s| s.port).collect::<Vec<_>>()
    };
    assert_eq!((ports(Bundling::Balanced), ports(Bundling::All), ports(Bundling::First)), (vec![9, 9, 0], vec![9, 9, 9], vec![9, 0, 0]));
}
