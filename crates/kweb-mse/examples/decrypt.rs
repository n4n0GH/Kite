//! kweb's decryptor in a pipeline of its own: `decrypt <file> [key id hex] [key hex] [late ms]`
//! plays a file through playbin3 and prints a checksum of each video frame and how many came;
//! the key is given that late (or none: an unencrypted file).
use std::time::Duration;

use gstreamer as gst;
use gstreamer::prelude::*;

fn hex(text: &str) -> [u8; 16] {
    let bytes: Vec<u8> = (0..32).step_by(2).map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap()).collect();
    bytes.try_into().unwrap()
}

fn main() {
    gst::init().unwrap();
    kweb_mse::register_parsers().unwrap();
    let args: Vec<String> = std::env::args().collect();
    let playbin =
        gst::ElementFactory::make("playbin3").property("uri", format!("file://{}", std::fs::canonicalize(&args[1]).unwrap().display())).build().unwrap();
    let frames = std::sync::Arc::new(std::sync::Mutex::new(Vec::<u64>::new()));
    let video = gst::parse::bin_from_description("videoconvert ! video/x-raw,format=RGB ! fakesink name=sink signal-handoffs=true sync=false", true).unwrap();
    let sink = video.by_name("sink").unwrap();
    let seen = frames.clone();
    sink.connect("handoff", false, move |values| {
        let buffer = values[1].get::<gst::Buffer>().unwrap();
        let map = buffer.map_readable().unwrap();
        let sum = map.iter().fold(0xcbf29ce484222325u64, |hash, byte| (hash ^ *byte as u64).wrapping_mul(0x100000001b3));
        seen.lock().unwrap().push(sum);
        None
    });
    playbin.set_property("video-sink", &video);
    playbin.set_property("audio-sink", gst::ElementFactory::make("fakesink").property("sync", false).build().unwrap());
    kweb_mse::decryptor::mark_pipeline(&playbin, 7);
    if args.len() > 3 {
        let media_keys = kweb_eme::keys::new_media_keys();
        kweb_eme::keys::set_player_keys(7, Some(media_keys));
        let (id, key) = (hex(&args[2]), hex(&args[3]));
        let late = args.get(4).map_or(0, |late| late.parse().unwrap());
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(late));
            kweb_eme::keys::add(media_keys, "1", id, key);
        });
    }
    playbin.set_state(gst::State::Playing).unwrap();
    let bus = playbin.bus().unwrap();
    for message in bus.iter_timed(gst::ClockTime::from_seconds(20)) {
        match message.view() {
            gst::MessageView::Eos(_) => break,
            gst::MessageView::Error(error) => {
                println!("error {} {:?}", error.error(), error.debug());
                break;
            }
            gst::MessageView::Element(element) => println!("message {:?}", element.structure().map(|s| s.name().to_string())),
            _ => {}
        }
    }
    playbin.set_state(gst::State::Null).unwrap();
    let frames = frames.lock().unwrap();
    println!("frames {} first {:x?}", frames.len(), &frames[..frames.len().min(3)]);
    println!("all {:x}", frames.iter().fold(0u64, |all, frame| all.rotate_left(5) ^ frame));
}
