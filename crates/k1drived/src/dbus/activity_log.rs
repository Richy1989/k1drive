use k1drive_dbus::rows::Event;
use zbus::object_server::SignalEmitter;
use zbus::interface;

use crate::dbus::ActivityLog;
use crate::dbus::fault::Result;

#[interface(name = "io.github.kartas39.K1Drive.ActivityLog")]
impl ActivityLog {
    /// The newest `limit` events, newest first: (unix time, kind, full path,
    /// detail).
    async fn recent(&self, limit: u32) -> Result<Vec<Event>> {
        let events = self.service.folder_activity().recent_activity(limit).await?;
        Ok(events.into_iter().map(|e| Event { at: e.at, kind: e.kind.as_str().to_owned(), path: e.path, detail: e.detail }).collect())
    }

    /// One per event, as it is recorded; the same fields as `Recent`.
    #[zbus(signal)]
    pub(crate) async fn added(emitter: &SignalEmitter<'_>, time: i64, kind: &str, path: &str, detail: &str) -> zbus::Result<()>;
}
