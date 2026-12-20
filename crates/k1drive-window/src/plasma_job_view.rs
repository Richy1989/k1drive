//! Plasma's progress of a job, spoken as KJobWidgets speaks it ([`PlasmaJobView`]): a view from
//! `org.kde.JobViewServerV2.requestView` on `org.kde.kuiserver`, which plasmashell serves, then
//! `org.kde.JobViewV3.update` and `terminate`. Where nothing serves it, nothing is shown.

use std::collections::HashMap;

use zbus::{OwnedObjectPath, Variant};

use crate::transfer_jobs::JobCommand;

const SERVER: &str = "org.kde.kuiserver";
const SERVER_PATH: &str = "/JobViewServer";
const SERVER_INTERFACE: &str = "org.kde.JobViewServerV2";
const VIEW_INTERFACE: &str = "org.kde.JobViewV3";
/// KJob's error codes.
const KILLED: u32 = 1;
const USER_DEFINED: u32 = 100;

/// The fields of an `update` for `command`.
pub fn fields(command: &JobCommand) -> HashMap<&'static str, Variant<'static>> {
    let mut fields: HashMap<&'static str, Variant<'static>> = HashMap::new();
    match command {
        JobCommand::Start { title, label, value, .. } => {
            fields.insert("title", Variant::from(title.clone()));
            fields.insert("descriptionLabel1", Variant::from(label.clone()));
            fields.insert("descriptionValue1", Variant::from(value.clone()));
        }
        JobCommand::Describe { label, value, .. } => {
            fields.insert("descriptionLabel1", Variant::from(label.clone()));
            fields.insert("descriptionValue1", Variant::from(value.clone()));
        }
        JobCommand::Progress { done, total, speed, .. } => {
            fields.insert("processedBytes", Variant::from(*done));
            if let Some(total) = total {
                fields.insert("totalBytes", Variant::from(*total));
                let percent = done.saturating_mul(100).checked_div(*total).unwrap_or(0).min(100);
                fields.insert("percent", Variant::from(percent as u32));
            }
            if let Some(speed) = speed {
                fields.insert("speed", Variant::from(*speed));
            }
        }
        JobCommand::Finish { .. } | JobCommand::Kill { .. } => {}
    }
    fields
}

/// The jobs' views, told in order on the tokio worker.
pub struct PlasmaJobView {
    commands: tokio::sync::mpsc::UnboundedSender<JobCommand>,
    task: tokio::task::JoinHandle<()>,
}

impl PlasmaJobView {
    pub fn start(connection: zbus::Connection, runtime: &tokio::runtime::Handle) -> Self {
        let (commands, mut queue) = tokio::sync::mpsc::unbounded_channel::<JobCommand>();
        let task = runtime.spawn(async move {
            // Each job's view; none where the server did not give one.
            let mut views: HashMap<u64, Option<OwnedObjectPath>> = HashMap::new();
            while let Some(command) = queue.recv().await {
                let id = match &command {
                    JobCommand::Start { id, .. }
                    | JobCommand::Describe { id, .. }
                    | JobCommand::Progress { id, .. }
                    | JobCommand::Finish { id, .. }
                    | JobCommand::Kill { id } => *id,
                };
                if matches!(command, JobCommand::Start { .. }) {
                    let hints: HashMap<&str, Variant<'_>> = HashMap::new();
                    let view = connection
                        .call_method(Some(SERVER), SERVER_PATH, Some(SERVER_INTERFACE), "requestView", &("io.github.kartas39.K1Drive", 0i32, hints))
                        .await
                        .and_then(|reply| reply.body().deserialize::<OwnedObjectPath>());
                    views.insert(id, view.ok());
                }
                // A job ends here even where it got no view (no Plasma): nothing of it is kept.
                let ends = matches!(command, JobCommand::Finish { .. } | JobCommand::Kill { .. });
                let view = if ends { views.remove(&id) } else { views.get(&id).cloned() };
                let Some(Some(view)) = view else { continue };
                let answer = match &command {
                    JobCommand::Finish { error, .. } => {
                        let (code, text) = match error {
                            Some(text) => (USER_DEFINED, text.as_str()),
                            None => (0, ""),
                        };
                        let hints: HashMap<&str, Variant<'_>> = HashMap::new();
                        connection.call_method(Some(SERVER), &view, Some(VIEW_INTERFACE), "terminate", &(code, text, hints)).await
                    }
                    JobCommand::Kill { .. } => {
                        let hints: HashMap<&str, Variant<'_>> = HashMap::new();
                        connection.call_method(Some(SERVER), &view, Some(VIEW_INTERFACE), "terminate", &(KILLED, "", hints)).await
                    }
                    command => connection.call_method(Some(SERVER), &view, Some(VIEW_INTERFACE), "update", &(fields(command),)).await,
                };
                if let Err(error) = answer {
                    tracing::debug!("a job's view refused: {error}");
                }
            }
        });
        Self { commands, task }
    }

    pub fn send(&self, command: JobCommand) {
        let _ = self.commands.send(command);
    }

    /// Takes no more commands: the task ends once those sent have gone to Plasma.
    pub fn finish(self) -> tokio::task::JoinHandle<()> {
        drop(self.commands);
        self.task
    }
}

#[cfg(test)]
mod tests;
