//! The Media Source library on its own, without the engine: plays streams that are
//! handed over piece by piece, as a page does through Media Source Extensions, and
//! prints what happens. Nothing is shown or heard.
//!
//! `cargo run -p kweb-mse --example msetest -- <type> <file> [<type> <file>] [seek-seconds]`
//! with a type like `video/webm; codecs="vp9"`. Runs for nine seconds, seeks after four.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use glib::prelude::*;
use gstreamer as gst;
use gstreamer_play as play;
use kweb_mse::{EndOfStream, MediaSource, SourceBuffer, Update};

fn main() {
    gst::init().unwrap();
    kweb_mse::register().unwrap();
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let seek: Option<f64> = if args.len() % 2 == 1 { args.pop().and_then(|s| s.parse().ok()) } else { None };
    let streams: Vec<(String, Vec<u8>)> =
        args.chunks(2).map(|pair| (pair[0].clone(), std::fs::read(&pair[1]).expect("a readable file"))).collect();
    for (kind, _) in &streams {
        println!("supported {kind}: {}", MediaSource::is_type_supported(kind));
    }

    let started = Instant::now();
    let at = move || started.elapsed().as_millis();
    let player = play::Play::default();
    let adapter = play::PlaySignalAdapter::new_sync_emit(&player);
    adapter.connect_error(move |_, error, _| println!("{:>6} error {error}", at()));
    adapter.connect_state_changed(move |_, state| println!("{:>6} state {state:?}", at()));
    let positions = std::sync::atomic::AtomicU32::new(0);
    adapter.connect_position_updated(move |_, position| {
        // (Every fifth: they come ten times a second.)
        if positions.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % 5 == 0 {
            println!("{:>6} position {position:?}", at())
        }
    });
    adapter.connect_duration_changed(move |_, duration| println!("{:>6} duration {duration:?}", at()));
    adapter.connect_seek_done(move |_, position| println!("{:>6} seek done {position:?}", at()));
    adapter.connect_end_of_stream(move |_| println!("{:>6} end of stream", at()));
    let last_info = Mutex::new(String::new());
    adapter.connect_media_info_updated(move |_, info| {
        let text = format!(
            "{} video, {} audio, seekable {}, duration {:?}",
            info.number_of_video_streams(),
            info.number_of_audio_streams(),
            info.is_seekable(),
            info.duration()
        );
        let mut last = last_info.lock().unwrap();
        if *last != text {
            println!("{:>6} media info: {text}", at());
            *last = text;
        }
    });

    let source = MediaSource::new();
    let buffers: Arc<Mutex<Vec<SourceBuffer>>> = Default::default();
    {
        let buffers = buffers.clone();
        let pending = Arc::new(Mutex::new(streams.len()));
        let opened = source.clone();
        source.connect_open(move || {
            println!("{:>6} source open", at());
            if !buffers.lock().unwrap().is_empty() {
                return;
            }
            for (kind, data) in &streams {
                let buffer = match opened.add_source_buffer(kind) {
                    Ok(buffer) => buffer,
                    Err(error) => {
                        println!("{:>6} no source buffer for {kind}: {error:?}", at());
                        continue;
                    },
                };
                // Hands the file over in pieces, the next when the one before is taken.
                let rest = Arc::new(Mutex::new(data.clone()));
                let give = {
                    let kind = kind.clone();
                    let source = opened.clone();
                    let pending = pending.clone();
                    let buffer = buffer.clone();
                    move || {
                        let mut rest = rest.lock().unwrap();
                        if rest.is_empty() {
                            let mut pending = pending.lock().unwrap();
                            if *pending > 0 {
                                *pending -= 1;
                                println!("{:>6} all given of {kind}; buffered {:?}", at(), buffer.buffered());
                                // (MSE_NO_EOS: the stream is left open, as while a
                                // page is still loading more of it.)
                                if *pending == 0 && std::env::var_os("MSE_NO_EOS").is_none() {
                                    // (Not at once: the library says a piece is taken
                                    // before it has gone through it.)
                                    let source = source.clone();
                                    glib::timeout_add_once(Duration::from_secs(2), move || {
                                        println!("{:>6} end of stream: {:?}", at(), source.end_of_stream(EndOfStream::Complete));
                                    });
                                }
                            }
                            return;
                        }
                        let take = rest.len().min(48 * 1024);
                        let piece: Vec<u8> = rest.drain(..take).collect();
                        if let Err(error) = buffer.append(piece) {
                            println!("{:>6} append failed for {kind}: {error:?}", at());
                        }
                    }
                };
                let give_again = give.clone();
                let kind = kind.clone();
                buffer.connect_update(move |update| match update {
                    Update::End => give_again(),
                    Update::Error => println!("{:>6} buffer error {kind}", at()),
                    _ => {},
                });
                give();
                buffers.lock().unwrap().push(buffer);
            }
        });
    }

    let pipeline = player.pipeline();
    for sink in ["video-sink", "audio-sink"] {
        let fake = gst::ElementFactory::make("fakesink").property("sync", true).build().unwrap();
        pipeline.set_property(sink, &fake);
    }
    {
        let source = source.clone();
        pipeline.connect("source-setup", false, move |args| {
            let element = args[1].get::<gst::Element>().unwrap();
            println!("{:>6} source element: {}", at(), element.type_().name());
            if kweb_mse::is_source(&element) {
                kweb_mse::connect_source_ready_state(&element, move |state| println!("{:>6} ready state {state}", at()));
                source.attach(&element);
            }
            None
        });
    }
    player.set_uri(Some(&format!("{}://", kweb_mse::SCHEME)));
    player.play();

    let main_loop = glib::MainLoop::new(None, false);
    if let Some(seek) = seek {
        let player = player.clone();
        glib::timeout_add_once(Duration::from_secs(4), move || {
            println!("{:>6} seeking to {seek}", at());
            player.seek(gst::ClockTime::from_nseconds((seek * 1e9) as u64));
        });
    }
    {
        let main_loop = main_loop.clone();
        glib::timeout_add_once(Duration::from_secs(9), move || main_loop.quit());
    }
    main_loop.run();
    for buffer in buffers.lock().unwrap().iter() {
        println!("buffered at the end: {:?}", buffer.buffered());
    }
    println!("duration at the end: {}", source.duration());
    player.stop();
}
