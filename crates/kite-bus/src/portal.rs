//! Asking the desktop's portals, which answer later and with a signal.

use futures_util::StreamExt;
use std::collections::HashMap;
use std::future::Future;
use std::time::Duration;
use zbus::{Connection, OwnedObjectPath, OwnedVariant, Proxy};

/// Makes `call` and waits for the portal's answer to it: 0 for yes, 1 for no, else something went
/// wrong; and what comes with it. None: no answer in time. The call is to have `token` as its
/// `handle_token`.
pub async fn ask(
    connection: &Connection,
    token: &str,
    time: Duration,
    call: impl Future<Output = zbus::Result<OwnedObjectPath>>,
) -> zbus::Result<Option<(u32, HashMap<String, OwnedVariant>)>> {
    let name = connection.unique_name().map(|name| name.trim_start_matches(':').replace('.', "_")).unwrap_or_default();
    let path = format!("/org/freedesktop/portal/desktop/request/{name}/{token}");
    let request = Proxy::new(connection, "org.freedesktop.portal.Desktop", path, "org.freedesktop.portal.Request").await?;
    // (Listened to before it is asked: the answer may be there at once.)
    let mut answers = request.receive_signal("Response").await?;
    call.await?;
    let answer = crate::within(time, answers.next()).await.flatten();
    Ok(answer.and_then(|answer| answer.body().deserialize().ok()))
}
