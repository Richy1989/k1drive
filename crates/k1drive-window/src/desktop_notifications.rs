//! Notifications through `org.freedesktop.Notifications`, the desktop's own server
//! ([`DesktopNotifications`]): each notice with "Show in Folder" or "Open Release Page" when it
//! has one, filed under the app. A click comes back as a [`NoticeClick`], with the token the
//! server gave for it. A notice that asks about a shared folder's removals stands until it is
//! answered or closed, one at a time for each folder ([`NoticeChange`]): its changes are made one
//! after another, and those still shown are closed when the program ends, whose buttons they are.

use std::collections::HashMap;
use std::sync::Arc;

use futures_util::StreamExt;
use tokio::sync::{mpsc, Mutex, OnceCell};
use tokio::task::JoinHandle;
use zbus::zvariant::{OwnedObjectPath, Value};

use crate::notifier::Notice;
use crate::removals_notice::NoticeChange;

const SERVER: &str = "org.freedesktop.Notifications";
const SERVER_PATH: &str = "/org/freedesktop/Notifications";

/// The action of the notice's own click.
pub const DEFAULT: &str = "default";
/// "Show in Folder".
pub const SHOW: &str = "show";
/// "Delete for Everyone", of what was removed in a shared folder.
pub const DELETE_REMOVED: &str = "delete-removed";
/// "Restore", of the same.
pub const RESTORE_REMOVED: &str = "restore-removed";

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
    if !notice.shared_folder.is_empty() {
        actions.extend([DELETE_REMOVED, "Delete for Everyone", RESTORE_REMOVED, "Restore"]);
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

impl Sent {
    /// The id of the notice shown now of the removals in `shared_folder` of `account`.
    fn id_of(&self, account: Option<&OwnedObjectPath>, shared_folder: &str) -> Option<u32> {
        self.notices.iter().find(|(_, notice)| notice.account.as_ref() == account && notice.shared_folder == shared_folder).map(|(&id, _)| id)
    }
}

/// The notices sent, and the clicks on them.
pub struct DesktopNotifications {
    server: NotificationServer,
    runtime: tokio::runtime::Handle,
    changes: mpsc::UnboundedSender<NoticeChange>,
    changing: JoinHandle<()>,
}

impl DesktopNotifications {
    /// Listens for clicks on `connection`; each goes to `clicked`.
    pub fn start(connection: zbus::Connection, runtime: &tokio::runtime::Handle, clicked: fn(NoticeClick)) -> Self {
        let server = NotificationServer { connection, sent: Arc::default(), markup: Arc::default() };
        let listener = server.clone();
        runtime.spawn(async move {
            if let Err(error) = listener.listen(clicked).await {
                tracing::warn!("could not listen to notifications: {error}");
            }
        });
        let (changes, mut queue) = mpsc::unbounded_channel();
        let asking = server.clone();
        let changing = runtime.spawn(async move {
            while let Some(change) = queue.recv().await {
                asking.change(change).await;
            }
            asking.close_questions().await;
        });
        Self { server, runtime: runtime.clone(), changes, changing }
    }

    /// Shows `notice`.
    pub fn send(&self, notice: Notice) {
        let server = self.server.clone();
        self.runtime.spawn(async move { server.show(notice, 0).await });
    }

    /// Makes `change` of the notice of a shared folder's removals, after those asked for before.
    pub fn change(&self, change: NoticeChange) {
        let _ = self.changes.send(change);
    }

    /// Takes no more changes: the task ends once those asked for are made and the notices of
    /// removals still shown are closed.
    pub fn finish(self) -> JoinHandle<()> {
        drop(self.changes);
        self.changing
    }
}

/// The desktop's server, and what it was sent.
#[derive(Clone)]
struct NotificationServer {
    connection: zbus::Connection,
    sent: Arc<Mutex<Sent>>,
    markup: Arc<OnceCell<bool>>,
}

impl NotificationServer {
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

    /// Makes `change` of the notice of a shared folder's removals.
    async fn change(&self, change: NoticeChange) {
        let (account, shared_folder) = match &change {
            NoticeChange::Show(notice) | NoticeChange::Update(notice) => (notice.account.as_ref(), &notice.shared_folder),
            NoticeChange::Close { account, shared_folder } => (Some(account), shared_folder),
        };
        let shown = self.sent.lock().await.id_of(account, shared_folder);
        match (change, shown) {
            (NoticeChange::Show(notice), shown) => self.show(notice, shown.unwrap_or(0)).await,
            (NoticeChange::Update(notice), Some(shown)) => self.show(notice, shown).await,
            (NoticeChange::Close { .. }, Some(shown)) => self.close(shown).await,
            // Closed meanwhile, by the person or by its button.
            (NoticeChange::Update(_) | NoticeChange::Close { .. }, None) => {}
        }
    }

    /// Closes every notice of removals still shown.
    async fn close_questions(&self) {
        let shown: Vec<u32> = self.sent.lock().await.notices.iter().filter(|(_, notice)| !notice.shared_folder.is_empty()).map(|(&id, _)| id).collect();
        for id in shown {
            self.close(id).await;
        }
    }

    /// Shows `notice`, in the place of the one with the id `replaced` unless that is 0.
    async fn show(&self, notice: Notice, replaced: u32) {
        let body = if self.markup().await { escape(&notice.text) } else { notice.text.clone() };
        let mut hints: HashMap<&str, Value<'_>> = HashMap::new();
        hints.insert("desktop-entry", Value::from("io.github.kartas39.K1Drive"));
        // A question stands until it is answered: Plasma takes the buttons off a notice whose
        // time is over. Any other for as long as the server shows one.
        let shown_for = if notice.shared_folder.is_empty() { -1i32 } else { 0 };
        let arguments = ("K1Drive", replaced, "io.github.kartas39.K1Drive", notice.title.as_str(), body.as_str(), actions(&notice), hints, shown_for);
        let answer = self.connection.call_method(Some(SERVER), SERVER_PATH, Some(SERVER), "Notify", &arguments).await;
        match answer.and_then(|reply| reply.body().deserialize::<u32>()) {
            Ok(id) => {
                self.sent.lock().await.notices.insert(id, notice);
            }
            Err(error) => tracing::warn!("could not notify: {error}"),
        }
    }

    async fn close(&self, id: u32) {
        self.sent.lock().await.notices.remove(&id);
        if let Err(error) = self.connection.call_method(Some(SERVER), SERVER_PATH, Some(SERVER), "CloseNotification", &id).await {
            tracing::warn!("could not close a notification: {error}");
        }
    }
}

#[cfg(test)]
mod tests;
