//! Renders a page to a PNG file:
//! `cargo run -p kweb --example shot -- <url> <file.png> [width height [script [wait-ms]]]`.
//! Prints what the view reports on the way. With a script: what it evaluates to in the
//! page, asked `wait-ms` (1500) after the page has loaded.

use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

fn main() {
    env_logger::init();
    let mut args = std::env::args().skip(1);
    let url = args.next().unwrap_or_else(|| "https://example.org/".into());
    let out = args.next().unwrap_or_else(|| "shot.png".into());
    let width: u32 = args.next().and_then(|s| s.parse().ok()).unwrap_or(1280);
    let height: u32 = args.next().and_then(|s| s.parse().ok()).unwrap_or(800);
    let script = args.next();
    let wait = Duration::from_millis(args.next().and_then(|s| s.parse().ok()).unwrap_or(1500));
    let mut asked = false;
    let mut answered = script.is_none();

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
                kweb::Event::Evaluated { result, .. } => {
                    answered = true;
                    match result {
                        Ok(value) => println!("{at:>6} ms  script   {value}"),
                        Err(error) => println!("{at:>6} ms  script failed: {error}"),
                    }
                },
                _ => {},
            }
        }
        // A little time after the load for late pictures and fonts.
        let settled = finished.is_some_and(|t| t.elapsed() > wait);
        if settled && !asked {
            asked = true;
            if let Some(script) = &script {
                view.evaluate(script);
            }
        }
        if (settled && answered) || started.elapsed() > wait + Duration::from_secs(40) {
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
