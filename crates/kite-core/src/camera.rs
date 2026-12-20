//! The camera in the Flatpak, which doesn't see the devices: by the desktop's portal
//! (`org.freedesktop.portal.Camera`), which asks the user by itself the first time and gives a
//! connection to PipeWire with nothing on it but cameras.

use std::collections::HashMap;
use std::os::fd::OwnedFd;
use std::sync::mpsc::channel;
use std::time::Duration;
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

const SERVICE: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";

fn portal(connection: &Connection) -> zbus::Result<Proxy<'_>> {
    Proxy::new(connection, SERVICE, PATH, "org.freedesktop.portal.Camera")
}

/// Whether there is a camera.
pub fn present() -> bool {
    Connection::session().and_then(|connection| portal(&connection)?.get_property("IsCameraPresent")).unwrap_or(false)
}

/// The connection to PipeWire, once the user lets Kite have the camera.
pub fn open() -> anyhow::Result<OwnedFd> {
    let connection = Connection::session()?;
    let portal = portal(&connection)?;
    let token = format!("kite{}", std::process::id());
    let name = connection.unique_name().map(|name| name.trim_start_matches(':').replace('.', "_")).unwrap_or_default();
    // (Listened to before it is asked: the answer may be there at once.)
    let request = Proxy::new(&connection, SERVICE, format!("/org/freedesktop/portal/desktop/request/{name}/{token}"), "org.freedesktop.portal.Request")?;
    let mut answers = request.receive_signal("Response")?;
    let options: HashMap<&str, Value> = HashMap::from([("handle_token", Value::from(token.as_str()))]);
    let _: OwnedObjectPath = portal.call("AccessCamera", &(options,))?;
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let answer = answers.next().and_then(|answer| answer.body().deserialize::<(u32, HashMap<String, OwnedValue>)>().ok());
        let _ = tx.send(answer.map(|(outcome, _)| outcome));
    });
    let outcome = rx.recv_timeout(Duration::from_secs(120)).ok().flatten();
    anyhow::ensure!(outcome == Some(0), "the system has refused the camera");
    let fd: zbus::zvariant::OwnedFd = portal.call("OpenPipeWireRemote", &(HashMap::<&str, Value>::new(),))?;
    Ok(fd.into())
}
