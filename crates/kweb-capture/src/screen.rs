//! A screen or a window, shared by the desktop's portal (`org.freedesktop.portal.ScreenCast`), as
//! Firefox does on Wayland: the desktop asks the user which (its picker is the question), and gives
//! the pictures by PipeWire. In the Flatpak and outside it alike. The session ends with the track's
//! source, or when the user stops it from the desktop (PipeWire's stream ends).
//!
//! Tests: `KWEB_TEST_SCREEN=monitor` (or `window`) shares a made-up screen without the portal,
//! `KWEB_TEST_SCREEN=cancel` is the user saying no.

use std::collections::HashMap;
use std::future::Future;
use std::os::fd::{IntoRawFd, OwnedFd};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use gstreamer as gst;
use zbus::{Connection, ObjectPath, OwnedObjectPath, OwnedVariant, Proxy, Variant};

use crate::{modes, Device, Kind, Source, Track, Trouble, Wish};

const SERVICE: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
static NEXT: AtomicU64 = AtomicU64::new(1);

fn unreadable(e: impl std::fmt::Display) -> Trouble {
    Trouble::Unreadable(e.to_string())
}

/// Asks the portal (`call`, with `token` as the request's handle token) and waits for its answer:
/// the results, `Refused` if the user said no.
async fn request(
    connection: &Connection,
    token: &str,
    wait: Duration,
    call: impl Future<Output = zbus::Result<OwnedObjectPath>>,
) -> Result<HashMap<String, OwnedVariant>, Trouble> {
    match kite_bus::ask(connection, token, wait, call).await.map_err(unreadable)? {
        Some((0, results)) => Ok(results),
        Some((1, _)) => Err(Trouble::Refused),
        Some((code, _)) => Err(Trouble::Unreadable(format!("the desktop could not share it ({code})"))),
        None => Err(Trouble::Unreadable("the desktop does not answer".into())),
    }
}

/// What the desktop shares.
struct Shared {
    /// PipeWire's number of it, and the connection to PipeWire it is on.
    node: u32,
    fd: OwnedFd,
    surface: &'static str,
    connection: Connection,
    session: OwnedObjectPath,
}

/// Has the user pick. `id` is what the session is called.
async fn picked(id: &str) -> Result<Shared, Trouble> {
    let connection = kite_bus::session().await.map_err(unreadable)?;
    let portal = Proxy::new(&connection, SERVICE, PATH, "org.freedesktop.portal.ScreenCast").await.map_err(unreadable)?;

    let token = format!("{id}a");
    let body = (HashMap::from([("handle_token", Variant::from(token.as_str())), ("session_handle_token", Variant::from(id))]),);
    let made = request(&connection, &token, Duration::from_secs(30), portal.call("CreateSession", &body)).await?;
    let session: String = made.get("session_handle").and_then(|v| String::try_from(v.try_clone().ok()?).ok()).ok_or_else(|| unreadable("no session"))?;
    let session = OwnedObjectPath::try_from(session).map_err(unreadable)?;
    let shared = async {
        // Screens and windows; the pointer drawn into the pictures where the desktop can.
        let types: u32 = portal.get_property::<u32>("AvailableSourceTypes").await.unwrap_or(3) & 3;
        let cursors: u32 = portal.get_property::<u32>("AvailableCursorModes").await.unwrap_or(1);
        let token = format!("{id}b");
        let options = HashMap::from([
            ("handle_token", Variant::from(token.as_str())),
            ("types", Variant::from(if types == 0 { 1 } else { types })),
            ("multiple", Variant::from(false)),
            ("cursor_mode", Variant::from(if cursors & 2 != 0 { 2u32 } else { 1 })),
        ]);
        let body = (ObjectPath::from(&session), options);
        request(&connection, &token, Duration::from_secs(30), portal.call("SelectSources", &body)).await?;
        // (The user picks: as long as it takes.)
        let token = format!("{id}c");
        let body = (ObjectPath::from(&session), "", HashMap::from([("handle_token", Variant::from(token.as_str()))]));
        let started = request(&connection, &token, Duration::from_secs(600), portal.call("Start", &body)).await?;
        let streams = started.get("streams").ok_or_else(|| unreadable("nothing shared"))?;
        let streams: Vec<(u32, HashMap<String, OwnedVariant>)> = streams.try_clone().map_err(unreadable)?.try_into().map_err(unreadable)?;
        let (node, about) = streams.into_iter().next().ok_or_else(|| unreadable("nothing shared"))?;
        let surface = match about.get("source_type").and_then(|v| u32::try_from(v.try_clone().ok()?).ok()) {
            Some(2) => "window",
            _ => "monitor",
        };
        let body = (ObjectPath::from(&session), HashMap::<&str, Variant>::new());
        let fd: zbus::OwnedFd = portal.call("OpenPipeWireRemote", &body).await.map_err(unreadable)?;
        Ok((node, surface, OwnedFd::from(fd)))
    }
    .await;
    match shared {
        Ok((node, surface, fd)) => Ok(Shared { node, fd, surface, connection, session }),
        Err(trouble) => {
            end(&connection, &session).await;
            Err(trouble)
        }
    }
}

async fn end(connection: &Connection, session: &OwnedObjectPath) {
    if let Ok(proxy) = Proxy::new(connection, SERVICE, session, "org.freedesktop.portal.Session").await {
        let _: zbus::Result<()> = proxy.call("Close", &()).await;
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
    let Shared { node, fd, surface, connection, session } = zbus::block_on(picked(&id))?;
    let end = move || zbus::block_on(end(&connection, &session));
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
