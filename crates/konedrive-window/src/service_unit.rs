//! The KOneDrive service's unit, `konedrived.service`, in the user's systemd: starting it from
//! the window ([`start`]), and its log ([`read_journal`]).

use std::time::Duration;

use futures_util::StreamExt;
use konedrive_text::{fill, service};
use zbus::zvariant::OwnedObjectPath;

pub const UNIT: &str = "konedrived.service";
/// How long a start is waited for before the window goes by what the bus says.
const START_LIMIT: Duration = Duration::from_secs(60);
/// How many lines of the log are shown.
const JOURNAL_LINES: u32 = 40;

const SYSTEMD: &str = "org.freedesktop.systemd1";
const MANAGER_PATH: &str = "/org/freedesktop/systemd1";
const MANAGER: &str = "org.freedesktop.systemd1.Manager";

/// What a removed job's result means: "done" is a service on the bus (Type=dbus); anything
/// else is a start that failed.
pub fn job_result_error(result: &str) -> Option<String> {
    (result != "done").then(|| fill(service::STOPPED_AS_IT_STARTED, &[("detail", result)]))
}

/// Starts the service and waits for systemd to say how the start ended; with no word from
/// systemd in time, the start is taken as ended.
pub async fn start(connection: &zbus::Connection) -> Result<(), String> {
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender(SYSTEMD)
        .and_then(|rule| rule.interface(MANAGER))
        .and_then(|rule| rule.member("JobRemoved"))
        .map_err(|error| error.to_string())?
        .build();
    let mut removed = zbus::MessageStream::for_match_rule(rule, connection, None).await.map_err(|error| error.to_string())?;
    let call = |method: &'static str| async move {
        connection.call_method(Some(SYSTEMD), MANAGER_PATH, Some(MANAGER), method, &()).await
    };
    // systemd sends JobRemoved only once a client has subscribed; a unit that did not fail
    // refuses the reset, which changes nothing.
    let _ = call("Subscribe").await;
    let _ = connection.call_method(Some(SYSTEMD), MANAGER_PATH, Some(MANAGER), "ResetFailedUnit", &(UNIT,)).await;
    let job: OwnedObjectPath = connection
        .call_method(Some(SYSTEMD), MANAGER_PATH, Some(MANAGER), "StartUnit", &(UNIT, "replace"))
        .await
        .and_then(|reply| reply.body().deserialize())
        .map_err(|error| fill(service::NOT_STARTED, &[("detail", &crate::daemon_connection::error_text(&error))]))?;
    let ended = async {
        while let Some(Ok(message)) = removed.next().await {
            let Ok((_, path, unit, result)) = message.body().deserialize::<(u32, OwnedObjectPath, String, String)>() else { continue };
            if path == job && unit == UNIT {
                return job_result_error(&result);
            }
        }
        None
    };
    match tokio::time::timeout(START_LIMIT, ended).await {
        Ok(Some(error)) => Err(error),
        _ => Ok(()),
    }
}

/// The last lines the service wrote to the journal, or why they could not be read.
pub async fn read_journal() -> String {
    let lines = JOURNAL_LINES.to_string();
    let output = tokio::process::Command::new("journalctl")
        .args(["--user", "--unit", UNIT, "--lines", &lines, "--no-pager", "--output", "short"])
        .output()
        .await;
    match output {
        Err(_) => "The journal could not be read: journalctl is not there.".to_owned(),
        Ok(output) if !output.status.success() => {
            format!("The journal could not be read: {}", String::from_utf8_lossy(&output.stderr).trim())
        }
        Ok(output) => {
            let text = String::from_utf8_lossy(&output.stdout).trim().to_owned();
            if text.is_empty() { "The journal has nothing from the service.".to_owned() } else { text }
        }
    }
}

#[cfg(test)]
mod tests;
