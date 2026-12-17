//! One K1Drive at a time: the first start owns `io.github.kartas39.K1Drive` and serves
//! `org.freedesktop.Application`; a second start asks it to show its window, then exits
//! ([`claim`]).

use std::collections::HashMap;

use zbus::fdo::{RequestNameFlags, RequestNameReply};
use zbus::zvariant::OwnedValue;

pub const NAME: &str = "io.github.kartas39.K1Drive";
pub const PATH: &str = "/io/github/kartas39/K1Drive";

/// The token a start or an `Activate` carries, for the window it shows.
fn token(platform_data: &HashMap<String, OwnedValue>) -> Option<String> {
    ["activation-token", "desktop-startup-id"]
        .iter()
        .find_map(|key| platform_data.get(*key).and_then(|value| String::try_from(value.try_clone().ok()?).ok()))
        .filter(|token| !token.is_empty())
}

/// The running program's `org.freedesktop.Application`: each activation goes to `activate`.
struct Application {
    activate: fn(Option<String>),
}

#[zbus::interface(name = "org.freedesktop.Application")]
impl Application {
    fn activate(&self, platform_data: HashMap<String, OwnedValue>) {
        (self.activate)(token(&platform_data));
    }

    fn open(&self, _uris: Vec<String>, platform_data: HashMap<String, OwnedValue>) {
        (self.activate)(token(&platform_data));
    }

    fn activate_action(&self, _action_name: String, _parameter: Vec<OwnedValue>, _platform_data: HashMap<String, OwnedValue>) {}
}

/// What a start found.
pub enum Claim {
    /// This is the one: the connection that holds the name.
    Owner(zbus::Connection),
    /// Another runs.
    Taken,
}

/// Takes the name on the bus `bus` connects to; activations go to `activate`.
pub async fn claim(bus: zbus::connection::Builder<'static>, activate: fn(Option<String>)) -> zbus::Result<Claim> {
    let connection = bus.serve_at(PATH, Application { activate })?.build().await?;
    match connection.request_name_with_flags(NAME, RequestNameFlags::DoNotQueue.into()).await {
        Ok(RequestNameReply::PrimaryOwner | RequestNameReply::AlreadyOwner) => Ok(Claim::Owner(connection)),
        Ok(_) | Err(zbus::Error::NameTaken) => Ok(Claim::Taken),
        Err(error) => Err(error),
    }
}

/// Asks the program that runs on `connection`'s bus to show its window, with this start's token.
pub async fn activate_running(connection: &zbus::Connection) -> zbus::Result<()> {
    let mut platform_data: HashMap<&str, zbus::zvariant::Value<'_>> = HashMap::new();
    for variable in ["XDG_ACTIVATION_TOKEN", "DESKTOP_STARTUP_ID"] {
        if let Some(token) = std::env::var(variable).ok().filter(|token| !token.is_empty()) {
            platform_data.insert("activation-token", token.clone().into());
            platform_data.insert("desktop-startup-id", token.into());
            break;
        }
    }
    connection.call_method(Some(NAME), PATH, Some("org.freedesktop.Application"), "Activate", &(platform_data,)).await?;
    Ok(())
}

#[cfg(test)]
mod tests;
