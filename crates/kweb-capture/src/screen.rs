//! A screen or a window, shared by the desktop's portal (`org.freedesktop.portal.ScreenCast`), as
//! Firefox does on Wayland: the desktop asks the user which (its picker is the question), and gives
//! the pictures by PipeWire. In the Flatpak and outside it alike. The session ends with the track's
//! source, or when the user stops it from the desktop (PipeWire's stream ends).
//!
//! Tests: `KWEB_TEST_SCREEN=monitor` (or `window`) shares a made-up screen without the portal,
//! `KWEB_TEST_SCREEN=cancel` is the user saying no.

use std::collections::HashMap;
use std::os::fd::{IntoRawFd, OwnedFd};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::channel;
use std::time::Duration;

use gstreamer as gst;
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value};

use crate::{modes, Device, Kind, Source, Track, Trouble, Wish};

const SERVICE: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
static NEXT: AtomicU64 = AtomicU64::new(1);

fn unreadable(e: impl std::fmt::Display) -> Trouble {
    Trouble::Unreadable(e.to_string())
}

/// Asks the portal (`call`, with `token` as the request's handle token) and waits for its answer:
/// the results, `Refused` if the user said no.
fn request(
    connection: &Connection,
    token: &str,
    wait: Duration,
    call: impl FnOnce() -> zbus::Result<OwnedObjectPath>,
) -> Result<HashMap<String, OwnedValue>, Trouble> {
    let name = connection.unique_name().map(|name| name.trim_start_matches(':').replace('.', "_")).unwrap_or_default();
    // (Listened to before it is asked: the answer may be there at once.)
    let request = Proxy::new(connection, SERVICE, format!("{PATH}/request/{name}/{token}"), "org.freedesktop.portal.Request").map_err(unreadable)?;
    let mut answers = request.receive_signal("Response").map_err(unreadable)?;
    call().map_err(unreadable)?;
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let answer = answers.next().and_then(|answer| answer.body().deserialize::<(u32, HashMap<String, OwnedValue>)>().ok());
        let _ = tx.send(answer);
    });
    match rx.recv_timeout(wait).ok().flatten() {
        Some((0, results)) => Ok(results),
        Some((1, _)) => Err(Trouble::Refused),
        Some((code, _)) => Err(Trouble::Unreadable(format!("the desktop could not share it ({code})"))),
        None => Err(Trouble::Unreadable("the desktop does not answer".into())),
    }
}

/// Shares what the user picks: a track of its pictures. (It takes as long as the user does: not
/// for a page's thread.)
pub fn share(wish: &Wish) -> Result<Track, Trouble> {
    if kweb_bridge::role() == kweb_bridge::Role::Page {
        return crate::afar::open(crate::afar::Wanted::Screen(wish.clone()));
    }
    gst::init().map_err(unreadable)?;
    if let Ok(test) = std::env::var("KWEB_TEST_SCREEN") {
        return made_up(&test, wish);
    }
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let id = format!("kweb{}_{n}", std::process::id());
    let connection = Connection::session().map_err(unreadable)?;
    let portal = Proxy::new(&connection, SERVICE, PATH, "org.freedesktop.portal.ScreenCast").map_err(unreadable)?;

    let token = format!("{id}a");
    let made = request(&connection, &token, Duration::from_secs(30), || {
        let options = HashMap::from([("handle_token", Value::from(token.as_str())), ("session_handle_token", Value::from(id.as_str()))]);
        portal.call("CreateSession", &(options,))
    })?;
    let session: String = made.get("session_handle").and_then(|v| String::try_from(v.try_clone().ok()?).ok()).ok_or_else(|| unreadable("no session"))?;
    let session = OwnedObjectPath::try_from(session).map_err(unreadable)?;
    let end = {
        let (connection, session) = (connection.clone(), session.clone());
        move || {
            if let Ok(proxy) = Proxy::new(&connection, SERVICE, session, "org.freedesktop.portal.Session") {
                let _: zbus::Result<()> = proxy.call("Close", &());
            }
        }
    };
    let shared = (|| {
        // Screens and windows; the pointer drawn into the pictures where the desktop can.
        let types: u32 = portal.get_property::<u32>("AvailableSourceTypes").unwrap_or(3) & 3;
        let cursors: u32 = portal.get_property::<u32>("AvailableCursorModes").unwrap_or(1);
        let token = format!("{id}b");
        request(&connection, &token, Duration::from_secs(30), || {
            let options = HashMap::from([
                ("handle_token", Value::from(token.as_str())),
                ("types", Value::from(if types == 0 { 1 } else { types })),
                ("multiple", Value::from(false)),
                ("cursor_mode", Value::from(if cursors & 2 != 0 { 2u32 } else { 1 })),
            ]);
            portal.call("SelectSources", &(ObjectPath::from(&session), options))
        })?;
        // (The user picks: as long as it takes.)
        let token = format!("{id}c");
        let started = request(&connection, &token, Duration::from_secs(600), || {
            let options = HashMap::from([("handle_token", Value::from(token.as_str()))]);
            portal.call("Start", &(ObjectPath::from(&session), "", options))
        })?;
        let streams = started.get("streams").ok_or_else(|| unreadable("nothing shared"))?;
        let streams: Vec<(u32, HashMap<String, OwnedValue>)> = streams.try_clone().map_err(unreadable)?.try_into().map_err(unreadable)?;
        let (node, about) = streams.into_iter().next().ok_or_else(|| unreadable("nothing shared"))?;
        let surface = match about.get("source_type").and_then(|v| u32::try_from(v.try_clone().ok()?).ok()) {
            Some(2) => "window",
            _ => "monitor",
        };
        let fd: zbus::zvariant::OwnedFd =
            portal.call("OpenPipeWireRemote", &(ObjectPath::from(&session), HashMap::<&str, Value>::new())).map_err(unreadable)?;
        Ok::<_, Trouble>((node, surface, OwnedFd::from(fd)))
    })();
    let (node, surface, fd) = match shared {
        Ok(shared) => shared,
        Err(trouble) => {
            end();
            return Err(trouble);
        }
    };
    // (A still screen sends no pictures: the last again each second, for calls and recordings.)
    let source = gst::ElementFactory::make("pipewiresrc")
        .property("fd", fd.into_raw_fd())
        .property("path", node.to_string())
        .property("keepalive-time", 1000i32)
        .property("do-timestamp", true)
        .build()
        .map_err(unreadable)?;
    let label = if surface == "window" { "Window" } else { "Screen" };
    let device = Device { kind: Kind::Camera, id: format!("screen {id}"), label: label.into(), is_default: false };
    let mode = modes::Mode::any(wish)?;
    Source::open_made(Kind::Camera, wish, (device, vec![source], mode), Some((surface.into(), Box::new(end)))).map(Track::of)
}

/// A made-up screen, for tests.
fn made_up(test: &str, wish: &Wish) -> Result<Track, Trouble> {
    if test == "cancel" {
        return Err(Trouble::Refused);
    }
    let surface = if test == "window" { "window" } else { "monitor" };
    let source = gst::ElementFactory::make("videotestsrc").property("is-live", true).property_from_str("pattern", "green").build().map_err(unreadable)?;
    let caps: gst::Caps = "video/x-raw,width=1280,height=720,framerate=30/1".parse().map_err(|_| unreadable("caps"))?;
    let filter = gst::ElementFactory::make("capsfilter").property("caps", caps).build().map_err(unreadable)?;
    let id = format!("screen made-up {}", NEXT.fetch_add(1, Ordering::Relaxed));
    let label = if surface == "window" { "Window" } else { "Screen" };
    let device = Device { kind: Kind::Camera, id, label: label.into(), is_default: false };
    let mode = modes::Mode::any(wish)?;
    let ended: Box<dyn FnOnce() + Send> = Box::new(|| {});
    Source::open_made(Kind::Camera, wish, (device, vec![source, filter], mode), Some((surface.into(), ended))).map(Track::of)
}
