//! kweb's C interface (kwebview.rs), called as C++ calls it: a view made, its events read
//! as JSON, its pictures taken, scripts run, loads and sizes changed, the answers to what
//! no longer exists, pointers that are null or not UTF-8, and a view freed while its page
//! is busy, after which C++ is not called again.
//!
//! The view needs Kite's state (`state::init`: a profile, its settings, the blocker) and
//! the one engine of a process, so the test runs in a process of its own: the test binary
//! again, with only `in_a_process_of_its_own`, in a throwaway home, with no wallet and no
//! session bus (nothing reaches the desktop). The engine paints in software: no display.

use super::*;
use std::ffi::CString;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

#[test]
fn the_c_interface_drives_a_view() {
    let home = tempfile::tempdir().unwrap();
    let at = |sub: &str| home.path().join(sub);
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "kwebview::ffi_tests::in_a_process_of_its_own", "--ignored", "--nocapture", "--test-threads=1"])
        .env("KITE_FFI_TEST_CHILD", "1")
        .env("HOME", home.path())
        .env("KITE_DATA_DIR", at("data/kite"))
        .env("XDG_DATA_HOME", at("data"))
        .env("XDG_CONFIG_HOME", at("config"))
        .env("XDG_CACHE_HOME", at("cache"))
        .env("XDG_RUNTIME_DIR", at("run"))
        .env("KITE_TEST_WALLET", "none")
        // (A page process is this program once more, and a program of tests cannot be one.)
        .env("KWEB_PROCESSES", "0")
        .env_remove("DBUS_SESSION_BUS_ADDRESS")
        .output()
        .unwrap();
    let said = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success() && said.contains("1 passed"), "the test in its own process:\n{said}");
}

/// How often the view has called C++'s notify function.
static NOTIFIED: AtomicUsize = AtomicUsize::new(0);

extern "C" fn notify(ctx: *mut c_void) {
    assert_eq!(ctx as usize, 0x5eed, "C++'s context, handed back as it was given");
    NOTIFIED.fetch_add(1, Ordering::SeqCst);
}

const PAGE: &str = "data:text/html,<!doctype html><title>coloured</title>\
<style>html, body { margin: 0; height: 100%; background: rgb(10, 200, 30) }</style>\
<script>document.title = 'coloured ' + (20 + 22)</script>";

/// The view's events, a JSON list each call, until one that `done` takes; the rest kept.
struct Events {
    h: *mut KwebHandle,
    pending: std::collections::VecDeque<serde_json::Value>,
}

impl Events {
    fn wait_for(&mut self, what: &str, mut done: impl FnMut(&serde_json::Value) -> bool) -> serde_json::Value {
        let end = Instant::now() + Duration::from_secs(30);
        let mut seen = Vec::new();
        loop {
            // SAFETY: a live handle of `kweb_view_new`'s; the buffer is freed once, here.
            let buf = unsafe { kweb_view_events(self.h) };
            // SAFETY: what `kweb_view_events` gave: `len` bytes at `ptr`.
            let bytes = unsafe { std::slice::from_raw_parts(buf.ptr, buf.len) }.to_vec();
            crate::ffi::kite_buf_free(buf);
            let list: Vec<serde_json::Value> =
                serde_json::from_slice(&bytes).unwrap_or_else(|e| panic!("events not a JSON list ({e}): {}", String::from_utf8_lossy(&bytes)));
            self.pending.extend(list);
            while let Some(event) = self.pending.pop_front() {
                assert_ne!(event["t"], "crashed", "{event}");
                if done(&event) {
                    return event;
                }
                seen.push(event["t"].as_str().unwrap_or("?").to_owned());
            }
            assert!(Instant::now() < end, "no {what}; the events were: {seen:?}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn evaluate(&mut self, script: *const c_char) -> serde_json::Value {
        // SAFETY: a live handle; `script` is null or a C string kept for the call.
        let id = unsafe { kweb_view_evaluate(self.h, script, 0, 0) }.to_string();
        self.wait_for("a script's answer", |e| e["t"] == "evaluated" && e["id"] == id.as_str())
    }

    fn run(&mut self, script: &str) -> serde_json::Value {
        let script = CString::new(script).unwrap();
        self.evaluate(script.as_ptr())
    }

    /// A picture of `width` × `height` whose middle is the page's colour, as C++ takes them.
    fn painted(&mut self, width: u32, height: u32) {
        let end = Instant::now() + Duration::from_secs(30);
        let mut last = None;
        loop {
            let (mut w, mut hgt) = (0u32, 0u32);
            // SAFETY: a live handle; the sizes are written for the call; the buffer freed once.
            let buf = unsafe { kweb_view_frame(self.h, &mut w, &mut hgt) };
            if buf.len > 0 {
                assert_eq!(buf.len, (w * hgt * 4) as usize, "four bytes a pixel, {w}×{hgt}");
                // SAFETY: what `kweb_view_frame` gave: `len` bytes at `ptr`.
                let pixels = unsafe { std::slice::from_raw_parts(buf.ptr, buf.len) };
                let at = ((hgt / 2 * w + w / 2) * 4) as usize;
                let middle = [pixels[at], pixels[at + 1], pixels[at + 2], pixels[at + 3]];
                let green = middle.iter().zip([10u8, 200, 30, 255]).all(|(a, b)| a.abs_diff(b) <= 12);
                crate::ffi::kite_buf_free(buf);
                if (w, hgt) == (width, height) && green {
                    return;
                }
                last = Some((w, hgt, middle));
            } else {
                crate::ffi::kite_buf_free(buf);
            }
            let events = events_now(self.h);
            self.pending.extend(events);
            assert!(Instant::now() < end, "no picture of {width}×{height} in the page's colour; the last: {last:?}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

/// The events of now, for keeping (while waiting for something else).
fn events_now(h: *mut KwebHandle) -> Vec<serde_json::Value> {
    // SAFETY: a live handle; the buffer is freed once, here.
    let buf = unsafe { kweb_view_events(h) };
    // SAFETY: what `kweb_view_events` gave: `len` bytes at `ptr`.
    let list = serde_json::from_slice(unsafe { std::slice::from_raw_parts(buf.ptr, buf.len) }).unwrap();
    crate::ffi::kite_buf_free(buf);
    list
}

#[test]
#[ignore = "run by the_c_interface_drives_a_view, in a process of its own"]
fn in_a_process_of_its_own() {
    assert!(std::env::var_os("KITE_FFI_TEST_CHILD").is_some(), "only in the process the_c_interface_drives_a_view starts");
    crate::state::init("default", Vec::new(), false).unwrap();

    // A view, its page loaded and titled, C++ told of it all.
    let url = CString::new(PAGE).unwrap();
    // SAFETY: C strings kept for the call (a null container: none); the context is C++'s.
    let h = unsafe { kweb_view_new(url.as_ptr(), 200, 100, 1.0, 0, 0, std::ptr::null(), notify, 0x5eed as *mut c_void) };
    assert!(!h.is_null(), "a view");
    let mut view = Events { h, pending: Default::default() };
    view.wait_for("the page's title", |e| e["t"] == "title" && e["title"] == "coloured 42");
    view.wait_for("the page loaded", |e| e["t"] == "load" && e["state"] == "finished");
    assert!(NOTIFIED.load(Ordering::SeqCst) > 0, "C++ was told there were events");
    view.painted(200, 100);

    // Scripts: an answer, an error, and a null or not-UTF-8 script taken as an empty one.
    assert_eq!(view.run("6 * 7")["value"], "42");
    assert!(view.run("throw new Error('on purpose')")["error"].is_string(), "an error");
    assert!(view.evaluate(std::ptr::null()).get("t").is_some(), "a null script has an answer");
    let not_utf8 = CString::new(vec![b'"', 0xff, 0xfe, b'"']).unwrap();
    assert!(view.evaluate(not_utf8.as_ptr()).get("t").is_some(), "so has one that isn't UTF-8");

    // A load to a null or broken address changes nothing; a size does.
    // SAFETY: a live handle; a null address, then a C string kept for the call.
    unsafe {
        kweb_view_load(h, std::ptr::null());
        kweb_view_load(h, not_utf8.as_ptr());
        kweb_view_resize(h, 120, 80, 1.0);
    }
    assert_eq!(view.run("document.title")["value"], "\"coloured 42\"", "still the page");
    view.painted(120, 80);

    // Answers to what isn't there (a list long closed, no options or a null list of them).
    // SAFETY: a live handle; null option lists, as C++ may give them.
    unsafe {
        kweb_view_answer_select(h, u64::MAX, std::ptr::null(), 3, 0);
        kweb_view_answer_select(h, u64::MAX, std::ptr::null(), 0, 0);
        kweb_view_answer_menu(h, u64::MAX, 1);
        kweb_view_replace_misspelled(h, u64::MAX, b"word".as_ptr(), 4);
        kweb_view_replace_misspelled(h, u64::MAX, std::ptr::null(), 4);
        kweb_view_answer_files(h, u64::MAX, std::ptr::null());
        kweb_view_answer_pick(h, u64::MAX, std::ptr::null());
        kweb_view_answer_dialog(h, u64::MAX, 1, std::ptr::null(), 1);
        kweb_view_print(h, std::ptr::null(), std::ptr::null(), 0);
        kweb_view_print(h, not_utf8.as_ptr(), not_utf8.as_ptr(), u64::MAX);
        kweb_view_answer_sign_in(h, u64::MAX, std::ptr::null(), std::ptr::null());
        // (Nothing has the focus: nothing to compose in.)
        kweb_view_compose(h, std::ptr::null(), 7, 9, 3);
        kweb_view_commit_text(h, not_utf8.as_ptr());
        kweb_view_commit_text(h, std::ptr::null());
    }
    let (mut received, mut total) = (7i64, 7i64);
    // SAFETY: the out-pointers are written for the call only if the download is known.
    assert_eq!(unsafe { kweb_download_state(u64::MAX, &mut received, &mut total) }, -1, "no such download");
    assert_eq!((received, total), (7, 7), "and nothing written");
    // SAFETY: a null path, as C++ may give it.
    assert_eq!(unsafe { kweb_download_accept(u64::MAX, std::ptr::null()) }, 0);
    kweb_download_cancel(u64::MAX);
    kweb_download_forget(u64::MAX);
    // SAFETY: the context is C++'s, not read.
    assert!(unsafe { kweb_view_adopt(u64::MAX, notify, 0x5eed as *mut c_void) }.is_null(), "no such opened view");
    kweb_view_refuse(u64::MAX);
    assert_eq!(view.run("1 + 1")["value"], "2", "the view is still well");

    // A busy page's view freed: C++ is not called for it again.
    view.run("setInterval(() => document.title = 'tick ' + Math.random(), 10); 0");
    let before = NOTIFIED.load(Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(300));
    assert!(NOTIFIED.load(Ordering::SeqCst) > before, "the busy page has events");
    // SAFETY: the handle, freed once; then a null one, as C++ may free.
    unsafe {
        kweb_view_free(h);
        kweb_view_free(std::ptr::null_mut());
    }
    std::thread::sleep(Duration::from_millis(100));
    let after_free = NOTIFIED.load(Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(NOTIFIED.load(Ordering::SeqCst), after_free, "no call after kweb_view_free");

    kweb_shutdown();
    assert!(!engine_left_running(), "the engine wound down");
}
