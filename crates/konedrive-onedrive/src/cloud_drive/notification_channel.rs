//! OneDrive's push channel: Graph's notification socket ([`crate::drive::socket`]), kept open
//! as `konedrive_cloud::PushChannel` asks (`docs/design/sync.md` §5.2).
//!
//! - The endpoint is fetched again, and a new connection opened before the old one is
//!   closed, [`RENEW_EARLY`](crate::drive::socket::RENEW_EARLY) before it expires, and never
//!   sooner than [`RENEW_FLOOR`] after it was fetched; the renewal is heard as a change, since
//!   the old socket was not read while the new one opened. The deadline is also kept as
//!   wall-clock time, so a machine that slept past it renews at its first wake-up.
//! - The socket goes through the drive's proxy (`docs/design/accounts.md` §12): a change of
//!   the proxy renews it at once, as above.
//!
//! **State owned:** the socket open now, its endpoint and when it is renewed.
//!
//! **Tested without the rest:** nothing here decides alone; the socket is tested in
//! `drive::socket`, and the channel with the daemon's listening over the fake Graph's socket.

use std::time::{Duration, SystemTime};

use async_trait::async_trait;
use konedrive_cloud::{PushChannel, PushHeard};
use konedrive_proxy::proxy_setting::ProxySetting;
use tokio::sync::watch;
use tokio::time::Instant;

use crate::drive::socket::{Heard, NotificationSocket, SocketEndpoint};
use crate::drive::DriveClient;

/// The shortest time an endpoint is kept before it is renewed, whatever its expiry says: an
/// endpoint that expires within `RENEW_EARLY` would otherwise be renewed in a loop.
const RENEW_FLOOR: Duration = Duration::from_secs(60);

/// How long a socket is given to close as the server asks; dropped after that.
const CLOSE_TIMEOUT: Duration = Duration::from_secs(5);

/// Graph's notification socket of one drive.
pub(crate) struct NotificationChannel {
    client: DriveClient,
    endpoint: SocketEndpoint,
    socket: NotificationSocket,
    /// When the endpoint is renewed, on the runtime's clock and on the wall clock.
    renew: Instant,
    renew_wall: SystemTime,
    proxy: watch::Receiver<ProxySetting>,
}

impl NotificationChannel {
    /// Fetches the drive's endpoint and connects to it, through the proxy `client` goes
    /// through now.
    pub(crate) async fn open(client: &DriveClient) -> Result<Self, String> {
        let mut proxy = client.http().resolver().changes();
        proxy.borrow_and_update();
        let (endpoint, socket) = connect(client).await?;
        let (renew, renew_wall) = deadlines(&endpoint);
        Ok(Self { client: client.clone(), endpoint, socket, renew, renew_wall, proxy })
    }

    /// Opens a new connection before the old one is closed.
    async fn renew(&mut self) -> Result<(), String> {
        let (endpoint, fresh) = connect(&self.client).await.map_err(|why| format!("the notification endpoint could not be renewed: {why}"))?;
        close(std::mem::replace(&mut self.socket, fresh)).await;
        self.endpoint = endpoint;
        (self.renew, self.renew_wall) = deadlines(&self.endpoint);
        tracing::debug!(host = %self.endpoint.host(), "the notification endpoint was renewed");
        Ok(())
    }
}

#[async_trait]
impl PushChannel for NotificationChannel {
    /// Dropped while it renews, it renews again at the next call: the deadline is past.
    async fn hear(&mut self) -> Result<PushHeard, String> {
        loop {
            if SystemTime::now() >= self.renew_wall {
                self.renew = Instant::now();
            }
            tokio::select! {
                got = self.socket.heard() => return match got {
                    Ok(Heard::Notification) => Ok(PushHeard::Change),
                    Ok(Heard::Ping) => Ok(PushHeard::Alive),
                    Err(why) => Err(why.to_string()),
                },
                () = tokio::time::sleep_until(self.renew) => {
                    self.renew().await?;
                    return Ok(PushHeard::Change);
                }
                Ok(()) = self.proxy.changed() => {
                    tracing::info!(host = %self.endpoint.host(), "the proxy changed: the notification socket is opened again");
                    self.renew = Instant::now();
                }
            }
        }
    }

    fn host(&self) -> String {
        self.endpoint.host().to_owned()
    }

    async fn close(self: Box<Self>) {
        close(self.socket).await;
    }
}

/// Closes `socket`, or drops it after [`CLOSE_TIMEOUT`].
async fn close(socket: NotificationSocket) {
    if tokio::time::timeout(CLOSE_TIMEOUT, socket.close()).await.is_err() {
        tracing::debug!("the notification socket did not close within {CLOSE_TIMEOUT:?}; dropped");
    }
}

/// The drive's endpoint, and a connection to it.
async fn connect(client: &DriveClient) -> Result<(SocketEndpoint, NotificationSocket), String> {
    let endpoint = client.socket_endpoint().await.map_err(|e| format!("cannot get the notification endpoint: {e}"))?;
    let socket = NotificationSocket::connect(&endpoint.notification_url, client.http()).await.map_err(|e| e.to_string())?;
    Ok((endpoint, socket))
}

/// When `endpoint` is renewed: on the runtime's clock, and on the wall clock.
fn deadlines(endpoint: &SocketEndpoint) -> (Instant, SystemTime) {
    let wait = endpoint.renew_after(SystemTime::now()).max(RENEW_FLOOR);
    (Instant::now() + wait, SystemTime::now() + wait)
}
