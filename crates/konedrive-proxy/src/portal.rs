//! The desktop portal's proxy resolver (`org.freedesktop.portal.ProxyResolver`): the system's
//! proxy settings for one URL, as the portal reads them (GNOME's settings; elsewhere libproxy's
//! answer, KDE's settings where it reads them; a PAC script), with none of the desktop's own
//! files read here.
//!
//! **State owned:** none; [`ask_portal`] is one call on the session bus, with a time limit.
//!
//! **Tested without the rest:** none alone; `crate::proxy_resolver`'s tests ask a portal of
//! their own on a private bus, and one that is not there.

use std::time::Duration;

/// How long the portal is waited for: a lookup that runs a PAC script may fetch it first.
pub const PORTAL_LIMIT: Duration = Duration::from_secs(5);

/// The portal's proxy resolver, on `org.freedesktop.portal.Desktop`.
#[zbus::proxy(
    interface = "org.freedesktop.portal.ProxyResolver",
    default_service = "org.freedesktop.portal.Desktop",
    default_path = "/org/freedesktop/portal/desktop",
    gen_blocking = false
)]
pub trait ProxyResolverPortal {
    /// The proxies for `uri`, best first: `direct://`, `http://host:port`, `socks5://…`.
    fn lookup(&self, uri: &str) -> zbus::Result<Vec<String>>;
}

/// Why the portal gave no list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PortalTrouble {
    /// No session bus, no portal on it, or a portal without a proxy resolver.
    Missing,
    /// The portal answered with an error, or did not answer within [`PORTAL_LIMIT`].
    Failed(String),
}

/// The portal's list for `uri`, on `bus`, the session bus.
pub async fn ask_portal(bus: Option<&zbus::Connection>, uri: &str) -> Result<Vec<String>, PortalTrouble> {
    let Some(bus) = bus else { return Err(PortalTrouble::Missing) };
    let lookup = async { ProxyResolverPortalProxy::new(bus).await?.lookup(uri).await };
    match tokio::time::timeout(PORTAL_LIMIT, lookup).await {
        Ok(Ok(list)) => Ok(list),
        Ok(Err(error)) => Err(trouble(&error)),
        Err(_) => Err(PortalTrouble::Failed(format!("no answer in {} s", PORTAL_LIMIT.as_secs()))),
    }
}

/// The names under which the bus says that nobody serves the call.
const MISSING: [&str; 5] = [
    "org.freedesktop.DBus.Error.ServiceUnknown",
    "org.freedesktop.DBus.Error.NameHasNoOwner",
    "org.freedesktop.DBus.Error.UnknownMethod",
    "org.freedesktop.DBus.Error.UnknownInterface",
    "org.freedesktop.DBus.Error.UnknownObject",
];

fn trouble(error: &zbus::Error) -> PortalTrouble {
    use zbus::fdo::Error as Fdo;
    match error {
        zbus::Error::MethodError(name, _, _) if MISSING.contains(&name.as_str()) => PortalTrouble::Missing,
        zbus::Error::FDO(fdo)
            if matches!(**fdo, Fdo::ServiceUnknown(_) | Fdo::NameHasNoOwner(_) | Fdo::UnknownMethod(_) | Fdo::UnknownInterface(_) | Fdo::UnknownObject(_)) =>
        {
            PortalTrouble::Missing
        }
        other => PortalTrouble::Failed(other.to_string()),
    }
}
