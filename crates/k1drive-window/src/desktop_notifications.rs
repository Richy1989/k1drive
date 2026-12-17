//! Notifications through `org.freedesktop.Notifications`, the desktop's own server
//! ([`DesktopNotifications`]): each notice with "Show in Folder" or "Open Release Page" when it
//! has one, filed under the app. A click comes back as a [`NoticeClick`], with the token the
//! server gave for it.

use std::collections::HashMap;
use std::sync::Arc;

use futures_util::StreamExt;
use tokio::sync::{Mutex, OnceCell};
use zbus::zvariant::Value;

use crate::notifier::Notice;

const SERVER: &str = "org.freedesktop.Notifications";
const SERVER_PATH: &str = "/org/freedesktop/Notifications";

/// The action of the notice's own click.
pub const DEFAULT: &str = "default";
/// "Show in Folder".
pub const SHOW: &str = "show";

/// A click on a notice, or on one of its buttons.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoticeClick {
    pub notice: Notice,
    pub action: String,
    pub token: Option<String>,
}

/// The actions of `notice`, as key and label pairs.
pub fn actions(notice: &Notice) -> Vec<&'static str> {
    let mut actions = Vec::new();
    if !notice.show_path.is_empty() {
        actions.extend([SHOW, "Show in Folder"]);
    }
    if notice.link.is_empty() {
        actions.extend([DEFAULT, "Open K1Drive"]);
    } else {
        actions.extend([DEFAULT, "Open Release Page", "release", "Open Release Page"]);
    }
    actions
}

/// `text` as the body of a server that reads markup.
pub fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

#[derive(Default)]
struct Sent {
    notices: HashMap<u32, Notice>,
    tokens: HashMap<u32, String>,
}

/// The notices sent, and the clicks on them.
#[derive(Clone)]
pub struct DesktopNotifications {
    connection: zbus::Connection,
    runtime: tokio::runtime::Handle,
    sent: Arc<Mutex<Sent>>,
    markup: Arc<OnceCell<bool>>,
}

impl DesktopNotifications {
    /// Listens for clicks on `connection`; each goes to `clicked`.
    pub fn start(connection: zbus::Connection, runtime: &tokio::runtime::Handle, clicked: fn(NoticeClick)) -> Self {
        let this = Self { connection, runtime: runtime.clone(), sent: Arc::default(), markup: Arc::default() };
        let listener = this.clone();
        runtime.spawn(async move {
            if let Err(error) = listener.listen(clicked).await {
                tracing::warn!("could not listen to notifications: {error}");
            }
        });
        this
    }

    async fn listen(self, clicked: fn(NoticeClick)) -> zbus::Result<()> {
        // The server's own: the name it owns is the interface's.
        let rule = zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .sender(SERVER)?
            .interface(SERVER)?
            .path(SERVER_PATH)?
            .build();
        let mut signals = zbus::MessageStream::for_match_rule(rule, &self.connection, None).await?;
        while let Some(Ok(message)) = signals.next().await {
            let header = message.header();
            let Some(member) = header.member() else { continue };
            match member.as_str() {
                // Sent before ActionInvoked: the token of the click.
                "ActivationToken" => {
                    if let Ok((id, token)) = message.body().deserialize::<(u32, String)>() {
                        self.sent.lock().await.tokens.insert(id, token);
                    }
                }
                "ActionInvoked" => {
                    let Ok((id, action)) = message.body().deserialize::<(u32, String)>() else { continue };
                    let mut sent = self.sent.lock().await;
                    let token = sent.tokens.remove(&id);
                    if let Some(notice) = sent.notices.get(&id).cloned() {
                        drop(sent);
                        clicked(NoticeClick { notice, action, token });
                    }
                }
                "NotificationClosed" => {
                    if let Ok((id, _reason)) = message.body().deserialize::<(u32, u32)>() {
                        let mut sent = self.sent.lock().await;
                        sent.notices.remove(&id);
                        sent.tokens.remove(&id);
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Whether the server reads markup in the body: asked once it answers.
    async fn markup(&self) -> bool {
        let asked = self.markup.get_or_try_init(|| async {
            let reply = self.connection.call_method(Some(SERVER), SERVER_PATH, Some(SERVER), "GetCapabilities", &()).await?;
            let capabilities: Vec<String> = reply.body().deserialize().unwrap_or_default();
            Ok::<_, zbus::Error>(capabilities.iter().any(|capability| capability == "body-markup"))
        });
        asked.await.copied().unwrap_or(false)
    }

    /// Shows `notice`.
    pub fn send(&self, notice: Notice) {
        let this = self.clone();
        self.runtime.spawn(async move {
            let body = if this.markup().await { escape(&notice.text) } else { notice.text.clone() };
            let mut hints: HashMap<&str, Value<'_>> = HashMap::new();
            hints.insert("desktop-entry", Value::from("io.github.kartas39.K1Drive"));
            let arguments = ("K1Drive", 0u32, "io.github.kartas39.K1Drive", notice.title.as_str(), body.as_str(), actions(&notice), hints, -1i32);
            let answer = this.connection.call_method(Some(SERVER), SERVER_PATH, Some(SERVER), "Notify", &arguments).await;
            match answer.and_then(|reply| reply.body().deserialize::<u32>()) {
                Ok(id) => {
                    this.sent.lock().await.notices.insert(id, notice);
                }
                Err(error) => tracing::warn!("could not notify: {error}"),
            }
        });
    }
}

#[cfg(test)]
mod tests;
