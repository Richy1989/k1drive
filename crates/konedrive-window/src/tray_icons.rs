//! The tray: one StatusNotifierItem for every account, or one per account when the setting is
//! on and there are several ([`layout`]), served by ksni on the tokio worker ([`TrayIcons`]). A
//! click or a menu item comes back to the program as a [`TrayEvent`].

use konedrive_dbus::overall::State;
use konedrive_text::CloudService;
use zbus::zvariant::OwnedObjectPath;

use crate::account_list::AccountList;
use crate::account_status::AccountStatus;
use crate::app_status::AppStatus;
use crate::icons;

/// What one tray item shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayItemData {
    /// The id the tray keeps the item's shown or hidden choice under.
    pub id: String,
    /// The item's own account; `None` for the item of them all.
    pub account: Option<OwnedObjectPath>,
    /// What the tray's own settings list the item under.
    pub title: String,
    pub state: State,
    pub tooltip_title: String,
    pub tooltip: String,
    /// The item is for several accounts: Open Folder is a submenu.
    pub several: bool,
    /// The folders it opens: each account's title ([`AccountRecord::title`]) and folder.
    ///
    /// [`AccountRecord::title`]: crate::account_record::AccountRecord::title
    pub folders: Vec<(String, String)>,
    /// What the item of one account's folder says: "Open Google Drive Folder".
    pub open_folder: String,
    pub refreshable: bool,
    pub pausable: bool,
    pub paused: bool,
    pub held: bool,
}

/// What a click or a menu item of an item asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayDeed {
    Activate,
    OpenWindow,
    OpenFolder(String),
    SyncNow,
    Pause(u32),
    Resume,
    SyncAnyway,
    Quit,
}

/// A click or a menu item: the item's account, what it asks, and the token that lets the
/// window it shows take the focus.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayEvent {
    pub account: Option<OwnedObjectPath>,
    pub deed: TrayDeed,
    pub token: Option<String>,
}

/// The tray's icon for a state.
pub fn icon(state: State) -> &'static str {
    match state {
        State::Ok => "cloud_checkmark",
        State::Syncing => "cloud_sync",
        State::Warning => "cloud_error",
        State::Paused => "cloud",
        State::Offline => "cloud_off",
    }
}

/// The icon's colour: OneDrive's blue for a folder that syncs, red for trouble, grey for one
/// that does not sync; each reads on a light panel and on a dark one.
pub fn color(state: State) -> [u8; 3] {
    match state {
        State::Ok | State::Syncing => [0x2b, 0x88, 0xd8],
        State::Warning => [0xd1, 0x34, 0x38],
        State::Paused | State::Offline => [0x8a, 0x88, 0x86],
    }
}

/// The items the tray shows for `list` at `now`: one per account when `per_account` and
/// there are several; otherwise one for them all, so that there is always one to come back
/// from.
pub fn layout(list: &AccountList, per_account: bool, now: i64) -> Vec<TrayItemData> {
    let records = list.records();
    let statuses: Vec<AccountStatus> = records.iter().map(|record| AccountStatus::of(record, now)).collect();
    let menu = |indexes: &[usize]| {
        let mut folders = Vec::new();
        let (mut refreshable, mut pausable, mut paused, mut held) = (false, false, false, false);
        for &index in indexes {
            let folder = &records[index].folder;
            paused |= folder.paused;
            held |= !folder.held_back.is_empty() && !folder.paused;
            if folder.path.is_empty() {
                continue;
            }
            folders.push((records[index].title(), folder.path.clone()));
            let cloud = CloudService::from_word(&folder.source).is_some();
            refreshable |= cloud;
            pausable |= cloud && !folder.paused;
        }
        (folders, refreshable, pausable, paused, held)
    };
    if per_account && records.len() > 1 {
        return records
            .iter()
            .enumerate()
            .map(|(index, record)| {
                let status = &statuses[index];
                let (folders, refreshable, pausable, paused, held) = menu(&[index]);
                let mut tooltip = status.text.clone();
                if !status.attention.is_empty() {
                    tooltip.push('\n');
                    tooltip.push_str(&status.attention);
                }
                TrayItemData {
                    id: format!("konedrive-{}", record.id),
                    account: Some(record.path.clone()),
                    title: format!("KOneDrive — {}", record.label()),
                    state: status.state,
                    tooltip_title: record.title(),
                    tooltip,
                    several: false,
                    folders,
                    open_folder: open_folder_text(record.account.service),
                    refreshable,
                    pausable,
                    paused,
                    held,
                }
            })
            .collect();
    }
    let labelled: Vec<(String, AccountStatus)> =
        records.iter().zip(&statuses).map(|(record, status)| (record.label().to_owned(), status.clone())).collect();
    let all = AppStatus::of(&labelled, list.service_available);
    let indexes: Vec<usize> = (0..records.len()).collect();
    let (folders, refreshable, pausable, paused, held) = menu(&indexes);
    vec![TrayItemData {
        id: "konedrive".to_owned(),
        account: None,
        title: "KOneDrive".to_owned(),
        state: all.state,
        tooltip_title: "KOneDrive".to_owned(),
        tooltip: all.tooltip,
        several: records.len() > 1,
        folders,
        open_folder: open_folder_text(records.first().map(|record| record.account.service).unwrap_or_default()),
        refreshable,
        pausable,
        paused,
        held,
    }]
}

/// What the item that opens the folder of one account of `service` says.
fn open_folder_text(service: CloudService) -> String {
    format!("Open {} Folder", service.name())
}

/// One item as ksni serves it.
struct Item {
    data: TrayItemData,
    pixmap: ksni::Icon,
    send: fn(TrayEvent),
}

impl Item {
    fn new(data: TrayItemData, send: fn(TrayEvent)) -> Self {
        let pixmap = icons::tray(icon(data.state), color(data.state));
        Self { data, pixmap, send }
    }

    fn set(&mut self, data: TrayItemData) {
        if data.state != self.data.state {
            self.pixmap = icons::tray(icon(data.state), color(data.state));
        }
        self.data = data;
    }

    fn event(&self, deed: TrayDeed) {
        (self.send)(TrayEvent { account: self.data.account.clone(), deed, token: token() });
    }
}

/// The token the tray host gave for the click being handled, which may come a moment after it.
fn token() -> Option<String> {
    for _ in 0..10 {
        if let Some(token) = ksni::current_xdg_activation_token() {
            return Some(token);
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    None
}

fn standard(label: &str, icon: &str, deed: TrayDeed) -> ksni::menu::StandardItem<Item> {
    ksni::menu::StandardItem {
        label: label.to_owned(),
        icon_name: icon.to_owned(),
        activate: Box::new(move |item: &mut Item| item.event(deed.clone())),
        ..Default::default()
    }
}

impl ksni::Tray for Item {
    fn id(&self) -> String {
        self.data.id.clone()
    }

    fn title(&self) -> String {
        self.data.title.clone()
    }

    fn category(&self) -> ksni::Category {
        ksni::Category::ApplicationStatus
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        vec![self.pixmap.clone()]
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: self.data.tooltip_title.clone(),
            description: self.data.tooltip.clone(),
            icon_name: String::new(),
            icon_pixmap: Vec::new(),
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        self.event(TrayDeed::Activate);
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        let data = &self.data;
        let first = data.folders.first().map(|(_, path)| path.clone()).unwrap_or_default();
        // A label may hold "_", which a menu would take for a mnemonic.
        let folders = data
            .folders
            .iter()
            .map(|(label, path)| standard(&label.replace('_', "__"), "folder-cloud", TrayDeed::OpenFolder(path.clone())).into())
            .collect();
        let pauses = [("For 2 Hours", 2 * 3600), ("For 8 Hours", 8 * 3600), ("For 24 Hours", 24 * 3600), ("Until Resumed", 0)]
            .into_iter()
            .map(|(label, seconds)| standard(label, "", TrayDeed::Pause(seconds)).into())
            .collect();
        vec![
            ksni::menu::StandardItem {
                visible: !data.several,
                enabled: !data.several && !data.folders.is_empty(),
                ..standard(&data.open_folder, "folder-cloud", TrayDeed::OpenFolder(first))
            }
            .into(),
            ksni::menu::SubMenu {
                label: "Open Folder".to_owned(),
                icon_name: "folder-cloud".to_owned(),
                visible: data.several,
                enabled: data.several && !data.folders.is_empty(),
                submenu: folders,
                ..Default::default()
            }
            .into(),
            standard("Open KOneDrive", "window", TrayDeed::OpenWindow).into(),
            ksni::menu::StandardItem { enabled: data.refreshable, ..standard("Sync Now", "view-refresh", TrayDeed::SyncNow) }.into(),
            ksni::menu::SubMenu {
                label: "Pause Syncing".to_owned(),
                icon_name: "media-playback-pause".to_owned(),
                visible: data.pausable || !data.paused,
                enabled: data.pausable,
                submenu: pauses,
                ..Default::default()
            }
            .into(),
            ksni::menu::StandardItem { visible: data.paused, ..standard("Resume Syncing", "media-playback-start", TrayDeed::Resume) }
                .into(),
            ksni::menu::StandardItem { visible: data.held, ..standard("Sync Anyway", "media-playback-start", TrayDeed::SyncAnyway) }
                .into(),
            ksni::MenuItem::Separator,
            standard("Quit", "application-exit", TrayDeed::Quit).into(),
        ]
    }
}

/// The tray's items, kept as [`layout`] says on the tokio worker.
pub struct TrayIcons {
    wanted: tokio::sync::watch::Sender<Vec<TrayItemData>>,
}

impl TrayIcons {
    /// Starts serving the items on `runtime`; each click goes to `send`.
    pub fn start(runtime: &tokio::runtime::Handle, send: fn(TrayEvent)) -> Self {
        let (wanted, mut changes) = tokio::sync::watch::channel(Vec::<TrayItemData>::new());
        runtime.spawn(async move {
            let mut served: Vec<(String, ksni::Handle<Item>)> = Vec::new();
            while changes.changed().await.is_ok() {
                let items = changes.borrow_and_update().clone();
                // Gone: the items whose id is not wanted.
                let mut kept = Vec::new();
                for (id, handle) in served.drain(..) {
                    if items.iter().any(|item| item.id == id) {
                        kept.push((id, handle));
                    } else {
                        handle.shutdown().await;
                    }
                }
                for data in items {
                    match kept.iter().find(|(id, _)| *id == data.id) {
                        Some((_, handle)) => {
                            handle.update(|item: &mut Item| item.set(data)).await;
                        }
                        None => {
                            let id = data.id.clone();
                            // A tray that comes after the window, as at login, still gets the
                            // item: it registers once the watcher is there.
                            match ksni::TrayMethods::assume_sni_available(Item::new(data, send), true).spawn().await {
                                Ok(handle) => kept.push((id, handle)),
                                Err(error) => tracing::warn!("could not show the tray icon {id}: {error}"),
                            }
                        }
                    }
                }
                served = kept;
            }
        });
        Self { wanted }
    }

    /// Shows `items`.
    pub fn show(&self, items: Vec<TrayItemData>) {
        self.wanted.send_if_modified(|wanted| {
            if *wanted == items {
                return false;
            }
            *wanted = items;
            true
        });
    }
}

const WATCHER: &str = "org.kde.StatusNotifierWatcher";
const WATCHER_PATH: &str = "/StatusNotifierWatcher";

/// Whether a tray shows the items: the watcher says a host has registered.
async fn host_registered(connection: &zbus::Connection) -> bool {
    let answer = connection
        .call_method(Some(WATCHER), WATCHER_PATH, Some("org.freedesktop.DBus.Properties"), "Get", &(WATCHER, "IsStatusNotifierHostRegistered"))
        .await;
    answer
        .ok()
        .and_then(|reply| reply.body().deserialize::<zbus::zvariant::OwnedValue>().ok())
        .and_then(|value| bool::try_from(value).ok())
        .unwrap_or(false)
}

/// Tells `send` whether there is a tray to come back from, now and whenever that changes.
pub async fn watch_host(connection: zbus::Connection, send: fn(bool)) -> zbus::Result<()> {
    use futures_util::StreamExt;
    let rule = zbus::MatchRule::builder().msg_type(zbus::message::Type::Signal).interface(WATCHER)?.build();
    let mut hosts = zbus::MessageStream::for_match_rule(rule, &connection, None).await?;
    let bus = zbus::fdo::DBusProxy::new(&connection).await?;
    let mut owners = bus.receive_name_owner_changed_with_args(&[(0, WATCHER)]).await?;
    send(host_registered(&connection).await);
    loop {
        tokio::select! {
            Some(_) = hosts.next() => send(host_registered(&connection).await),
            Some(change) = owners.next() => {
                let gone = change.args().map(|args| args.new_owner().is_none()).unwrap_or(true);
                send(!gone && host_registered(&connection).await);
            }
            else => return Ok(()),
        }
    }
}

#[cfg(test)]
mod tests;
