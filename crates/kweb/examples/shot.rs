//! Renders a page to a PNG file: `cargo run -p kweb --example shot -- <url> <file.png> [width height]`.
//! Prints what the view reports on the way.

use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

fn main() {
    env_logger::init();
    let mut args = std::env::args().skip(1);
    let url = args.next().unwrap_or_else(|| "https://example.org/".into());
    let out = args.next().unwrap_or_else(|| "shot.png".into());
    let width: u32 = args.next().and_then(|s| s.parse().ok()).unwrap_or(1280);
    let height: u32 = args.next().and_then(|s| s.parse().ok()).unwrap_or(800);

    let engine = kweb::Engine::start(kweb::Config::default());
    let view = engine.new_view(width, height, 1.0, &url, None);
    let (tx, rx) = channel();
    view.set_notify(Some(Box::new(move || {
        let _ = tx.send(());
    })));

    let started = Instant::now();
    let mut finished: Option<Instant> = None;
    let mut last = None;
    let mut frames = 0;
    loop {
        let _ = rx.recv_timeout(Duration::from_millis(100));
        for event in view.take_events() {
            let at = started.elapsed().as_millis();
            match event {
                kweb::Event::Frame => {
                    if let Some(frame) = view.take_frame() {
                        frames += 1;
                        last = Some(frame);
                    }
                },
                kweb::Event::Url(url) => println!("{at:>6} ms  url      {url}"),
                kweb::Event::Title(title) => println!("{at:>6} ms  title    {title}"),
                kweb::Event::Load(load) => {
                    println!("{at:>6} ms  load     {load:?}");
                    if load == kweb::Load::Finished {
                        finished = Some(Instant::now());
                    }
                },
                kweb::Event::History { can_go_back, can_go_forward } => println!("{at:>6} ms  history  back {can_go_back}, forward {can_go_forward}"),
                kweb::Event::Console { level, message } => println!("{at:>6} ms  console  {level}: {message}"),
                kweb::Event::Crashed(reason) => println!("{at:>6} ms  crashed  {reason}"),
                kweb::Event::Favicon => println!("{at:>6} ms  favicon"),
                _ => {},
            }
        }
        // A little time after the load for late pictures and fonts.
        if finished.is_some_and(|t| t.elapsed() > Duration::from_millis(1500)) || started.elapsed() > Duration::from_secs(40) {
            break;
        }
    }
    println!("{frames} frames in {} ms", started.elapsed().as_millis());
    match last {
        Some(frame) => {
            image::save_buffer(&out, &frame.pixels, frame.width, frame.height, image::ColorType::Rgba8).expect("write the picture");
            println!("wrote {out} ({}x{})", frame.width, frame.height);
        },
        None => {
            println!("no frame was painted");
            std::process::exit(1);
        },
    }
    engine.shutdown();
}
