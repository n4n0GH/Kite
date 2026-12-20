//! kweb as Kite drives it, end to end: an engine with nothing kept on disk, views on a
//! page of a server of the test's own (127.0.0.1, a free port), in software painting, so
//! it runs without a display (as in CI).
//!
//! There is one engine in a process, so this is one test that goes through its parts in
//! turn: a view loads, reports and paints; scripts answer; a view is resized and loads
//! again; a page's dialogs are told, answered, and closed when their page goes; text is
//! composed as by an input method; an SVG picture's `<foreignObject>` (foreign.rs) is painted onto a canvas, and
//! nothing in it runs or loads anything.

use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// What the server was asked for, by path.
type Asked = Arc<Mutex<Vec<String>>>;

/// A view's events, those not looked at yet kept for the next wait.
struct Watched {
    view: kweb::View,
    pending: std::collections::VecDeque<kweb::Event>,
}

impl Watched {
    /// The events until `done` says so; panics with what came after `secs`.
    fn wait_for(&mut self, secs: u64, what: &str, mut done: impl FnMut(&kweb::Event) -> bool) {
        let end = Instant::now() + Duration::from_secs(secs);
        let mut seen = Vec::new();
        while Instant::now() < end {
            self.pending.extend(self.view.take_events());
            while let Some(event) = self.pending.pop_front() {
                if let kweb::Event::Crashed(reason) = &event {
                    panic!("the page crashed waiting for {what}: {reason}");
                }
                if done(&event) {
                    return;
                }
                seen.push(describe(&event));
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        seen.dedup();
        panic!("no {what} in {secs} s; the events were: {seen:#?}");
    }
}

/// An event, for a failure's message.
fn describe(event: &kweb::Event) -> String {
    match event {
        kweb::Event::Load(load) => format!(
            "load {}",
            match load {
                kweb::Load::Started => "started",
                kweb::Load::Showing => "showing",
                kweb::Load::Finished => "finished",
                kweb::Load::Stopped => "stopped",
            }
        ),
        kweb::Event::Title(title) => format!("title {title:?}"),
        kweb::Event::Url(url) => format!("url {url}"),
        kweb::Event::LoadFailed { url, reason, .. } => format!("load failed: {url}: {reason}"),
        kweb::Event::Console { message, .. } => format!("console: {}", message.chars().take(160).collect::<String>()),
        kweb::Event::Evaluated { result, .. } => format!("evaluated {result:?}"),
        kweb::Event::Frame => "frame".into(),
        _ => "(another event)".into(),
    }
}

fn loaded(view: &mut Watched, what: &str) {
    view.wait_for(30, what, |e| matches!(e, kweb::Event::Load(kweb::Load::Finished)));
}

/// What a script evaluates to (its answer as the engine gives it: JSON).
fn evaluate(view: &mut Watched, script: &str) -> Result<String, String> {
    let id = view.view.evaluate(script);
    let mut answer = None;
    view.wait_for(30, &format!("the answer to {script:?}"), |e| match e {
        kweb::Event::Evaluated { id: got, result } if *got == id => {
            answer = Some(result.clone());
            true
        }
        _ => false,
    });
    answer.unwrap()
}

/// The next dialog of the view's page.
fn dialog(view: &mut Watched) -> kweb::DialogRequest {
    let mut asked = None;
    view.wait_for(30, "a dialog", |e| {
        if let kweb::Event::Dialog(d) = e {
            asked = Some(d.clone());
        }
        asked.is_some()
    });
    asked.unwrap()
}

/// What a script that asks one thing evaluates to, answered so.
fn answered(view: &mut Watched, script: &str, accepted: bool, text: &str, no_more: bool) -> (kweb::DialogRequest, Result<String, String>) {
    let id = view.view.evaluate(script);
    let asked = dialog(view);
    view.view.answer_dialog(asked.id, accepted, text.into(), no_more);
    let mut answer = None;
    view.wait_for(30, "the script to go on", |e| match e {
        kweb::Event::Evaluated { id: got, result } if *got == id => {
            answer = Some(result.clone());
            true
        }
        _ => false,
    });
    (asked, answer.unwrap())
}

/// Waits until a script evaluates to `want`. (What is typed goes to the page with its next
/// update; a script is run at once.)
fn until(view: &mut Watched, script: &str, want: &str) {
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        let got = evaluate(view, script);
        if got.as_deref() == Ok(want) {
            return;
        }
        assert!(Instant::now() < end, "{script} is {got:?}, not {want:?}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A page that asks before it is left (`beforeunload`), once something was done in it.
fn leaving(view: &mut Watched, base: &str) {
    view.view.load(&format!("{base}/coloured"));
    loaded(view, "a page to leave");
    view.view.evaluate("addEventListener('beforeunload', e => e.preventDefault())");
    view.wait_for(30, "word that it asks", |e| matches!(e, kweb::Event::AsksToLeave(true)));
    let may = |view: &mut Watched, id: u64| {
        let mut may = None;
        view.wait_for(30, "its answer", |e| match e {
            kweb::Event::Evaluated { id: got, result } if *got == id => {
                may = Some(result.clone());
                true
            }
            _ => false,
        });
        may.unwrap()
    };
    let id = view.view.ask_to_leave(kweb::Leaving::For);
    assert_eq!(may(view, id), Ok("true".into()), "nothing was done in it");
    evaluate(view, "addEventListener('keydown', () => window.pressed = true)").unwrap();
    for down in [true, false] {
        view.view.key(kweb::KeyInput {
            down,
            key: kweb::keys::Key::Character("a".into()),
            code: kweb::keys::Code::KeyA,
            location: kweb::keys::Location::Standard,
            modifiers: kweb::keys::Modifiers::empty(),
            repeat: false,
        });
    }
    until(view, "window.pressed", "true");
    for stays in [true, false] {
        let id = view.view.ask_to_leave(kweb::Leaving::For);
        let asked = dialog(view);
        assert_eq!(asked.kind, kweb::DialogKind::Leave);
        view.view.answer_dialog(asked.id, !stays, String::new(), false);
        assert_eq!(may(view, id), Ok((!stays).to_string()));
    }
    view.view.load(&format!("{base}/again"));
    view.wait_for(30, "another page, which does not ask", |e| matches!(e, kweb::Event::AsksToLeave(false)));
    loaded(view, "that page");
}

/// Requests whose fate takes time to find out: they wait, side by side, and no other does.
fn slow_decisions(view: &mut Watched, base: &str, asked: &Asked) {
    view.view.load(&format!("{base}/coloured"));
    loaded(view, "a page that fetches");
    evaluate(
        view,
        "window.got = {}; window.order = [];
         const t = performance.now();
         const ask = n => fetch('/' + n).then(r => got[n] = r.status + ' ' + r.url.replace(location.origin, ''), () => got[n] = 'refused').then(() => { order.push(n); });
         Promise.all(['slow-yes1', 'slow-yes2', 'slow-yes3', 'slow-no', 'slow-there', 'again'].map(ask)).then(() => { window.took = performance.now() - t; }); 0",
    )
    .unwrap();
    until(view, "typeof took", "\"number\"");
    assert_eq!(evaluate(view, "order[0]").unwrap(), "\"again\"", "the one that is decided at once does not wait");
    let got = evaluate(view, "JSON.stringify([got['slow-yes1'], got['slow-no'], got['slow-there'], got['again']])").unwrap();
    assert_eq!(serde_json::from_str::<String>(&got).unwrap(), r#"["404 /slow-yes1","refused","200 /again","200 /again"]"#);
    let took: f64 = evaluate(view, "took").unwrap().parse().unwrap();
    assert!(took < 1500.0, "one after the other: {took} ms");
    // One the page's own policy refuses is told of, and no answer undoes that.
    view.view.evaluate(
        "const policy = document.createElement('meta'); policy.httpEquiv = 'Content-Security-Policy'; policy.content = \"img-src 'none'\"; document.head.append(policy);
         new Image().src = '/slow-there-refused'",
    );
    view.wait_for(30, "word of the refused one", |e| matches!(e, kweb::Event::Request { url, blocked: true, .. } if url.ends_with("/slow-there-refused")));
    std::thread::sleep(Duration::from_millis(700));
    let asked = asked.lock().unwrap().clone();
    assert!(!asked.iter().any(|p| p.contains("refused")), "{asked:?}");
    assert!(!asked.iter().any(|p| p.contains("-no") || p.contains("-there")), "{asked:?}");
}

/// What an input method does: in a text field, and in editable content.
fn composed_text(view: &mut Watched) {
    for (field, read) in [("<input id=f value='ab'>", "f.value"), ("<div id=f contenteditable>ab</div>", "f.textContent")] {
        let begin = format!(
            "document.body.innerHTML = {field:?}; f.focus(); window.told = []; \
             for (const t of ['compositionstart', 'compositionupdate', 'compositionend', 'input']) f.addEventListener(t, e => told.push(t[0] == 'i' ? e.inputType : t)); \
             'value' in f ? f.setSelectionRange(1, 1) : getSelection().collapse(f.firstChild, 1)"
        );
        // (Not waited for with `evaluate`, which passes over what is told before the answer.)
        view.view.evaluate(&begin);
        let mut told = None;
        view.wait_for(30, "the field", |e| {
            if let kweb::Event::TextField(Some(field)) = e {
                told = Some(*field);
            }
            told.is_some()
        });
        let told = told.unwrap();
        assert_eq!((told.kind, told.multiline), (kweb::FieldKind::Text, field.starts_with("<div")));
        assert!(told.caret[2] > 0.0 && told.caret[3] > 5.0, "a caret as high as a letter: {told:?}");
        view.view.compose("ni".into(), 2, None);
        until(view, read, "\"anib\"");
        view.view.compose("nih".into(), 1, Some((0, 2)));
        until(view, read, "\"anihb\""); // (In the place of what was.)
        view.view.commit_text("你".into());
        view.view.compose("x".into(), 1, None);
        view.view.compose(String::new(), 0, None);
        view.view.commit_text("😀".into());
        until(view, read, "\"a你😀b\"");
        assert_eq!(
            evaluate(view, "told.join(' ')"),
            Ok("\"compositionstart compositionupdate insertCompositionText compositionupdate insertCompositionText \
                compositionupdate insertCompositionText compositionend compositionstart compositionupdate insertCompositionText \
                compositionupdate insertCompositionText compositionend insertText\""
                .into())
        );
        // The page moves the focus while something is composed: it stays.
        view.view.compose("z".into(), 1, None);
        until(view, read, "\"a你😀zb\"");
        view.view.evaluate("f.blur()");
        view.wait_for(30, "the field gone", |e| matches!(e, kweb::Event::TextField(None)));
        view.view.compose("nowhere".into(), 1, None);
        until(view, read, "\"a你😀zb\"");
        assert_eq!(evaluate(view, "told.at(-1)"), Ok("\"compositionend\"".into()));
    }
}

/// `alert`, `confirm` and `prompt` (the view shows a page of the server at `base`).
fn dialogs(view: &mut Watched, base: &str) {
    let (asked, answer) = answered(view, "String(alert('one\\ntwo'))", true, "", false);
    assert_eq!((asked.kind, asked.message.as_str(), asked.origin.as_str(), asked.again), (kweb::DialogKind::Alert, "one\ntwo", base, false));
    assert_eq!(answer, Ok("\"undefined\"".into()));
    let (asked, answer) = answered(view, "confirm('sure?')", true, "", false);
    assert_eq!((asked.kind, asked.again), (kweb::DialogKind::Confirm, true));
    assert_eq!(answer, Ok("true".into()));
    assert_eq!(answered(view, "confirm('sure?')", false, "", false).1, Ok("false".into()));
    let (asked, answer) = answered(view, "prompt('who?', 'nobody')", true, "Ada", false);
    assert_eq!((asked.kind, asked.value.as_str()), (kweb::DialogKind::Prompt, "nobody"));
    assert_eq!(answer, Ok("\"Ada\"".into()));
    assert_eq!(answered(view, "prompt('who?', 'nobody')", false, "Ada", false).1, Ok("null".into()));

    // No more of them: the next is answered no, and nobody is asked.
    assert_eq!(answered(view, "confirm('sure?')", true, "", true).1, Ok("true".into()));
    assert_eq!(evaluate(view, "confirm('sure?')"), Ok("false".into()));

    // Loaded again, it may ask again; and where it asks without end and is to have no more
    // of them, it can be left.
    view.view.reload();
    std::thread::sleep(Duration::from_millis(500));
    assert!(!answered(view, "confirm('once more?')", true, "", false).0.again, "a page loaded again has shown none yet");
    view.view.evaluate("while (true) alert('endless')");
    let open = dialog(view);
    view.view.answer_dialog(open.id, true, String::new(), true);
    std::thread::sleep(Duration::from_millis(800));

    // The page left for another of the same server, on the same thread, while it goes from
    // one dialog to the next: what is shown closes, the other page comes, and may ask.
    view.view.load(&format!("{base}/coloured"));
    loaded(view, "the page again");
    view.view.evaluate("while (true) alert('endless')");
    let open = dialog(view);
    view.view.answer_dialog(open.id, true, String::new(), false);
    let open = dialog(view);
    assert!(open.again);
    view.view.load(&format!("{base}/again"));
    view.wait_for(30, "the dialog closed", |e| matches!(e, kweb::Event::ControlClosed(id) if *id == open.id));
    loaded(view, "the page after the endless dialogs");
    assert_eq!(evaluate(view, "document.title"), Ok("\"again 42\"".into()));
    assert!(!answered(view, "confirm('new?')", true, "", false).0.again, "a new page has shown none yet");
}

/// A picture of the view's of `width` × `height` that `good` takes, as the view paints
/// (its first ones may be from before the page's own); panics with the last one's middle.
fn frame(view: &mut Watched, width: u32, height: u32, good: impl Fn(&kweb::Frame) -> bool) -> kweb::Frame {
    let end = Instant::now() + Duration::from_secs(30);
    let mut last = None;
    loop {
        let events = view.view.take_events();
        view.pending.extend(events);
        if let Some(f) = view.view.take_frame() {
            if (f.width, f.height) == (width, height) && f.pixels.len() == (width * height * 4) as usize {
                if good(&f) {
                    return f;
                }
                last = Some(pixel(&f, width / 2, height / 2));
            }
        }
        assert!(Instant::now() < end, "no good picture of {width}×{height}; the last one's middle: {last:?}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn pixel(f: &kweb::Frame, x: u32, y: u32) -> [u8; 4] {
    let at = ((y * f.width + x) * 4) as usize;
    f.pixels[at..at + 4].try_into().unwrap()
}

fn near(a: [u8; 4], b: [u8; 4]) -> bool {
    a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 12)
}

const COLOURED: &str = r#"<!doctype html><title>coloured</title>
<style>html, body { margin: 0; height: 100%; background: rgb(10, 200, 30) }</style>
<script>document.title = "coloured " + (20 + 22)</script>"#;

/// An SVG picture: its left half an HTML box (red, a blue strip at its top) in a
/// `<foreignObject>`, its right half nothing but a green circle. In the box: what would
/// load or run something, each asking the server for a path of its own.
fn foreign_page(port: u16) -> String {
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100">
<foreignObject x="0" y="0" width="100" height="100">
<div xmlns="http://www.w3.org/1999/xhtml" style="background: rgb(220, 0, 0); width: 100px; height: 100px">
<div style="background: rgb(0, 0, 230); height: 20px"></div>
<img src="http://127.0.0.1:{port}/from-img"/>
<img src="x" onerror="new Image().src = 'http://127.0.0.1:{port}/from-onerror'"/>
<div style="width: 10px; height: 10px; background-image: url(http://127.0.0.1:{port}/from-css)"></div>
<script>new Image().src = 'http://127.0.0.1:{port}/from-script'</script>
<iframe src="http://127.0.0.1:{port}/from-frame"></iframe>
</div>
</foreignObject>
<circle cx="185" cy="50" r="10" fill="rgb(0, 200, 0)"/>
</svg>"#
    );
    // (As a script's string: quoted, and without "</" that would end the page's <script>.)
    let svg = format!("{svg:?}").replace("</", "<\\/");
    format!(
        r#"<!doctype html><title>foreign</title>
<canvas id=c width=200 height=100></canvas>
<script>
window.result = null;
const img = new Image();
img.onload = () => {{
  const c = document.getElementById('c').getContext('2d');
  c.drawImage(img, 0, 0);
  const at = (x, y) => Array.from(c.getImageData(x, y, 1, 1).data);
  window.result = {{ box: at(50, 70), strip: at(50, 10), empty: at(150, 20), circle: at(185, 50) }};
}};
img.onerror = () => window.result = 'the picture did not load';
img.src = 'data:image/svg+xml;charset=utf-8,' + encodeURIComponent({svg});
</script>"#
    )
}

#[test]
fn views_scripts_and_foreign_objects() {
    // (The page with the picture names the server's port, so it is made once that is known:
    // the server takes it through a slot filled in below.)
    let foreign: Arc<Mutex<String>> = Default::default();
    let pages = vec![("/coloured", COLOURED.to_owned()), ("/again", COLOURED.replace("coloured", "again"))];
    let (port, asked) = serve(pages, foreign.clone());
    *foreign.lock().unwrap() = foreign_page(port);
    let base = format!("http://127.0.0.1:{port}");

    let filter: kweb::RequestFilter = Arc::new(|request| {
        let url = request.url.to_owned();
        if url.contains("/slow-") {
            // (Found out elsewhere: the engine and the other requests go on meanwhile.)
            return kweb::Decision::Later(Box::new(move || {
                std::thread::sleep(Duration::from_millis(400));
                if url.contains("-no") {
                    kweb::Verdict::Block
                } else if url.contains("-there") {
                    kweb::Verdict::Change { url: Some(url.replace("/slow-there", "/again")), headers: vec![("X-Added".into(), "1".into())] }
                } else {
                    kweb::Verdict::Allow
                }
            }));
        }
        kweb::Verdict::Allow.into()
    });
    let engine = kweb::Engine::start(kweb::Config { painting: kweb::Painting::Software, request_filter: Some(filter), ..Default::default() });

    // A view loads its page, says so, takes its title from the page's script, and paints it.
    let view = engine.new_view(200, 100, 1.0, &format!("{base}/coloured"), Some(false), false, None);
    let mut watched = Watched { view, pending: Default::default() };
    let view = &mut watched;
    let mut title = String::new();
    view.wait_for(30, "the page's title", |e| {
        if let kweb::Event::Title(t) = e {
            title = t.clone();
        }
        title == "coloured 42"
    });
    loaded(view, "the first page");
    // (Its colour, in the middle and in a corner.)
    let green = |f: &kweb::Frame| near(pixel(f, 100, 50), [10, 200, 30, 255]) && near(pixel(f, 0, 0), [10, 200, 30, 255]);
    frame(view, 200, 100, green);

    // Scripts answer, or say what went wrong.
    assert_eq!(evaluate(view, "6 * 7"), Ok("42".into()));
    assert_eq!(evaluate(view, "document.title"), Ok("\"coloured 42\"".into()));
    assert!(evaluate(view, "throw new Error('on purpose')").is_err(), "a thrown error is an error");

    // Resized, it paints at its new size; and it goes to another page.
    view.view.resize(120, 80, 1.0);
    frame(view, 120, 80, |f| near(pixel(f, 119, 79), [10, 200, 30, 255]));
    view.view.load(&format!("{base}/again"));
    loaded(view, "the second page");
    assert_eq!(evaluate(view, "document.title"), Ok("\"again 42\"".into()));

    dialogs(view, &base);
    composed_text(view);
    leaving(view, &base);
    slow_decisions(view, &base, &asked);
    // A name whose server is looked for under another's (the test's own server, for a site
    // that is nowhere): the page still goes by the name that was asked for.
    kweb::set_connect_names(vec![("www.mapped.*".into(), "127.0.0.1".into())]);
    view.view.load(&format!("http://www.mapped.example:{port}/again"));
    loaded(view, "a page by another server's name");
    assert_eq!(evaluate(view, "location.hostname + ' ' + document.title").unwrap(), "\"www.mapped.example again 42\"");
    kweb::set_connect_names(Vec::new());

    // An SVG picture's <foreignObject>, drawn on a canvas: the HTML in it is painted, what
    // is around it stays transparent, the SVG's own shapes are there too.
    view.view.load(&format!("{base}/foreign"));
    loaded(view, "the page with the picture");
    let end = Instant::now() + Duration::from_secs(30);
    let result = loop {
        // (Until the page is this one and its picture has been drawn.)
        let r = evaluate(view, "document.title == 'foreign' && window.result ? JSON.stringify(window.result) : 'wait'").unwrap();
        if r != "\"wait\"" {
            break r;
        }
        if Instant::now() >= end {
            let state = evaluate(view, "location.href + ' | ' + document.title + ' | ' + String(window.result) + ' | ' + document.readyState");
            panic!("the picture was not drawn: {state:?}");
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let result: serde_json::Value = serde_json::from_str(&serde_json::from_str::<String>(&result).unwrap()).unwrap();
    let colour = |name: &str| -> [u8; 4] {
        let v: Vec<u8> = result[name].as_array().unwrap_or_else(|| panic!("{result}")).iter().map(|c| c.as_u64().unwrap() as u8).collect();
        v.try_into().unwrap()
    };
    assert!(near(colour("box"), [220, 0, 0, 255]), "the HTML box: {result}");
    assert!(near(colour("strip"), [0, 0, 230, 255]), "the strip in it: {result}");
    assert_eq!(colour("empty")[3], 0, "nothing around it: {result}");
    assert!(near(colour("circle"), [0, 200, 0, 255]), "the SVG circle: {result}");

    // Nothing in the object loaded or ran: the server was asked for the pages alone.
    std::thread::sleep(Duration::from_millis(500));
    let asked: BTreeSet<String> = asked.lock().unwrap().iter().cloned().collect();
    let from_the_object: Vec<&String> = asked.iter().filter(|p| p.starts_with("/from-")).collect();
    assert!(from_the_object.is_empty(), "the <foreignObject> asked for {from_the_object:?}");
    for page in ["/coloured", "/again", "/foreign"] {
        assert!(asked.contains(page), "{page} was asked for: {asked:?}");
    }

    // A view closed while its page goes from one dialog to the next: the page ends.
    watched.view.evaluate("while (true) alert('endless')");
    dialog(&mut watched);
    drop(watched);
    assert!(engine.shutdown(), "the engine winds down");
}

/// A server of the pages, by path, and of `/foreign`, whose content is filled in once the
/// port is known; any other path is answered with 404. What it was asked for is kept.
fn serve(mut pages: Vec<(&'static str, String)>, foreign: Arc<Mutex<String>>) -> (u16, Asked) {
    // (A placeholder, replaced on each request by the slot's content.)
    pages.push(("/foreign", String::new()));
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let asked: Asked = Default::default();
    let kept = asked.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            if reader.read_line(&mut line).is_err() {
                continue;
            }
            let mut header = String::new();
            while reader.read_line(&mut header).is_ok_and(|n| n > 2) {
                header.clear();
            }
            let path = line.split_whitespace().nth(1).unwrap_or("").to_owned();
            kept.lock().unwrap().push(path.clone());
            let body = match pages.iter().find(|(p, _)| *p == path) {
                Some(("/foreign", _)) => Some(foreign.lock().unwrap().clone()),
                Some((_, body)) => Some(body.clone()),
                None => None,
            };
            let (status, body) = match body {
                Some(body) => ("200 OK", body),
                None => ("404 Not Found", String::new()),
            };
            let mut stream = stream;
            let _ = write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    (port, asked)
}
