//! The camera in the Flatpak, which doesn't see the devices: by the desktop's portal
//! (`org.freedesktop.portal.Camera`), which asks the user by itself the first time and gives a
//! connection to PipeWire with nothing on it but cameras.

use std::collections::HashMap;
use std::os::fd::OwnedFd;
use std::time::Duration;
use zbus::{Connection, Proxy, Variant};

const SERVICE: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";

async fn portal(connection: &Connection) -> zbus::Result<Proxy<'_>> {
    Proxy::new(connection, SERVICE, PATH, "org.freedesktop.portal.Camera").await
}

/// Whether there is a camera.
pub fn present() -> bool {
    let present = async { portal(&kite_bus::session().await?).await?.get_property("IsCameraPresent").await };
    zbus::block_on(present).unwrap_or(false)
}

/// The connection to PipeWire, once the user lets Kite have the camera.
pub fn open() -> anyhow::Result<OwnedFd> {
    zbus::block_on(async {
        let connection = kite_bus::session().await?;
        let portal = portal(&connection).await?;
        let token = format!("kite{}", std::process::id());
        let options: HashMap<&str, Variant> = HashMap::from([("handle_token", Variant::from(token.as_str()))]);
        let body = (options,);
        let answer = kite_bus::ask(&connection, &token, Duration::from_secs(120), portal.call("AccessCamera", &body)).await?;
        anyhow::ensure!(answer.is_some_and(|(outcome, _)| outcome == 0), "the system has refused the camera");
        let fd: zbus::OwnedFd = portal.call("OpenPipeWireRemote", &(HashMap::<&str, Variant>::new(),)).await?;
        Ok(fd.into())
    })
}
