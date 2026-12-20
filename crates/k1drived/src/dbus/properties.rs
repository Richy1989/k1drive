//! The properties the daemon emits `PropertiesChanged` for by itself, in tables: under which
//! interface and name each is, and how it is read from what its object publishes. The
//! folder's tables are here, read from [`Seen`]; the account's is `dbus::account`'s, read
//! from its state, and `Accounts`' is `dbus::accounts`', read from the manager, each written
//! with the same [`properties!`]. The getter of a property answers through its row
//! ([`Property::of`], [`Property::read_from`]), and the emitting compares by the same rows
//! ([`find_changed`]), so a property cannot be read one way and emitted another.
//!
//! **One rule for every object:** a property is emitted from the state it is read from, by
//! whoever follows that state, and never by the call that changed it alone. A call that
//! changed one has it sent before it answers, through the same record of what was sent
//! ([`PropertiesChangedSender`], `signals::LastSentFolderProperties`), so that a client
//! holds the new value when the answer comes, and nothing goes out twice; what failed to go
//! out is a warning, never the call's failure (the change was made), and goes with the next
//! change.
//!
//! `Overall`, `SyncReason` and `Trouble` are rows too ([`DECIDED`]): what they say is decided
//! by `status::overall`, from the published state, the downloads and the account's sign-in.
//!
//! Not here: the properties nothing changes while the daemon runs (`MachineName`, the
//! account's `Id`, `Accounts.Version` and `Commit`), and `Accounts.LastError`, which is set
//! before the daemon is on the bus.

use std::collections::{BTreeMap, HashMap};

use k1drive_dbus::rows;
use k1drive_dbus::{CONFLICTS_INTERFACE_NAME, FOLDER_INTERFACE_NAME, LOCAL_SCAN_INTERFACE_NAME, TRANSFERS_INTERFACE_NAME, UPLOAD_QUEUE_INTERFACE_NAME};
use tokio::sync::Mutex;
use zbus::object_server::SignalEmitter;
use zbus::Variant;

use crate::account::state::SignInState;
use crate::status::overall;
use crate::status::snapshot::{published_error, published_state, SyncSnapshot};
use crate::status::transfers::{large_files, Transfer};
use crate::account_folder::SyncService;

/// What the properties are read from: the published state, the downloads under way, and
/// where the account's sign-in stands.
#[derive(Debug, Clone)]
pub(crate) struct Seen {
    pub(crate) snapshot: SyncSnapshot,
    pub(crate) downloads: BTreeMap<u64, Transfer>,
    pub(crate) sign_in: SignInState,
}

impl Default for Seen {
    /// As an account starts: nothing published, nothing moving, signed out.
    fn default() -> Self {
        Self { snapshot: SyncSnapshot::default(), downloads: BTreeMap::new(), sign_in: SignInState::SignedOut }
    }
}

impl Seen {
    /// As `service` publishes it now.
    pub(crate) fn of(service: &SyncService) -> Self {
        Self {
            snapshot: service.state().get(),
            downloads: service.report().transfers.subscribe().borrow().clone(),
            sign_in: service.account().snapshot().state,
        }
    }
}

/// One property: where it is on the bus, and how its value is read from `S`, what its
/// object's properties are read from: [`Seen`] for a folder's, the account's state for an
/// account's.
pub(crate) struct Property<S, T> {
    pub(crate) interface: &'static str,
    pub(crate) name: &'static str,
    pub(crate) read: fn(&S) -> T,
}

impl<S, T> Property<S, T> {
    /// Its value in `source`: what the property's getter answers from it.
    pub(crate) fn read_from(&self, source: &S) -> T {
        (self.read)(source)
    }
}

impl<T> Property<Seen, T> {
    /// Its value as `service` publishes it now: what the property's getter answers.
    pub(crate) fn of(&self, service: &SyncService) -> T {
        (self.read)(&Seen::of(service))
    }
}

/// A [`Property`] read from `S`, of any type, for the code that emits.
pub(crate) trait EmittedProperty<S>: Sync {
    fn interface(&self) -> &'static str;
    fn name(&self) -> &'static str;
    /// The value in `new`, when it is not the one in `old`.
    fn changed(&self, old: &S, new: &S) -> Option<Variant<'static>>;
}

impl<S, T: PartialEq + Into<Variant<'static>>> EmittedProperty<S> for Property<S, T> {
    fn interface(&self) -> &'static str {
        self.interface
    }

    fn name(&self) -> &'static str {
        self.name
    }

    fn changed(&self, old: &S, new: &S) -> Option<Variant<'static>> {
        let now = (self.read)(new);
        ((self.read)(old) != now).then(|| now.into())
    }
}

/// The properties that changed, by interface, then by name, with their values now.
pub(crate) type Changed = BTreeMap<&'static str, HashMap<&'static str, Variant<'static>>>;

/// Finds the properties of `list` whose value in `new` is not the one in `old`. An interface
/// with nothing changed is not there.
pub fn find_changed<S>(list: &[&dyn EmittedProperty<S>], old: &S, new: &S) -> Changed {
    let mut changed = Changed::new();
    for property in list {
        if let Some(value) = property.changed(old, new) {
            changed.entry(property.interface()).or_default().insert(property.name(), value);
        }
    }
    changed
}

/// Emits one `PropertiesChanged` for each interface of `changed`, carrying every property
/// of it that changed with its value, through `fdo::Properties::properties_changed` and not
/// the `*_changed` each `#[zbus(property)]` generates: those would put a message on the bus
/// for every property, and a client would read a change half made until the next came.
pub(crate) async fn emit(emitter: &SignalEmitter<'_>, changed: Changed) -> zbus::Result<()> {
    for (interface, changed) in changed {
        zbus::fdo::Properties::properties_changed(
            emitter,
            zbus::names::InterfaceName::from_static_str(interface).expect("a valid interface name"),
            changed,
            std::borrow::Cow::Borrowed(&[]),
        )
        .await?;
    }
    Ok(())
}

/// One object's properties of a table as last sent on the bus, and the emitter they go out
/// with: the object's watcher and its calls send through it alike.
pub(crate) struct PropertiesChangedSender<S: 'static> {
    list: &'static [&'static dyn EmittedProperty<S>],
    /// What they were last sent from; held from the read of the state on until the message
    /// is out, so that no sender sends a value older than one another has sent.
    sent: Mutex<S>,
    emitter: SignalEmitter<'static>,
}

impl<S> PropertiesChangedSender<S> {
    /// The properties of `list`, sent as `first` says them.
    pub(crate) fn new(list: &'static [&'static dyn EmittedProperty<S>], first: S, emitter: SignalEmitter<'static>) -> Self {
        Self { list, sent: Mutex::new(first), emitter }
    }

    /// Sends the properties whose value in what `read` gives now is not the one last sent,
    /// in one `PropertiesChanged`; nothing when none is. A message that cannot go out is a
    /// warning: the state stays as it is, and what it holds goes out with the next change.
    pub(crate) async fn send_changed(&self, read: impl FnOnce() -> S) {
        let mut sent = self.sent.lock().await;
        let now = read();
        let changed = find_changed(self.list, &sent, &now);
        if !changed.is_empty() {
            if let Err(e) = emit(&self.emitter, changed).await {
                tracing::warn!("cannot emit PropertiesChanged at {}: {e}", self.emitter.path());
                return;
            }
        }
        *sent = now;
    }
}

/// Writes each row as a constant, read from `$source`, and the list of them all.
macro_rules! properties {
    ($(#[$about:meta])* $list:ident<$source:ty>: $($(#[$doc:meta])* $id:ident: $ty:ty = $interface:expr, $name:literal, $read:expr;)*) => {
        $($(#[$doc])* pub(crate) const $id: $crate::dbus::properties::Property<$source, $ty> =
            $crate::dbus::properties::Property { interface: $interface, name: $name, read: $read };)*
        $(#[$about])*
        pub(crate) static $list: &[&dyn $crate::dbus::properties::EmittedProperty<$source>] = &[$(&$id),*];
    };
}
pub(crate) use properties;

const FOLDER: &str = FOLDER_INTERFACE_NAME;
const QUEUE: &str = UPLOAD_QUEUE_INTERFACE_NAME;
const MOVING: &str = TRANSFERS_INTERFACE_NAME;
const SCAN: &str = LOCAL_SCAN_INTERFACE_NAME;

fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

properties! {
    /// Emitted the moment they change, each change by itself: a client that reads between
    /// two changes a coalescing window apart would keep the first for good (a pause and its
    /// resume), and the tray says once that the cloud is full. What one change changed of them
    /// goes out in one message with what it changed of [`DECIDED`].
    AT_ONCE<Seen>:
    /// From the published state, as `State` and `LastError` are: a folder that could not be
    /// brought up reads `error` and still says which folder it is.
    PATH: String = FOLDER, "Path", |s| s.snapshot.folder.root_path.clone();
    /// `onedrive` while the folder is acted on, empty with no folder and while it is held
    /// back. Published with `Path`, in the same update: a folder with a path is never read
    /// with the source of no folder, nor the other way round. A folder held back keeps its
    /// path and has no source.
    SOURCE: String = FOLDER, "Source", |s| s.snapshot.folder.source.clone();
    /// Worked out from the registration and the sync together (`published_state`).
    STATE: String = FOLDER, "State", |s| published_state(&s.snapshot).to_owned();
    LAST_ERROR: String = FOLDER, "LastError", |s| published_error(&s.snapshot);
    PAUSED: bool = FOLDER, "Paused", |s| s.snapshot.pause.paused_until.is_some();
    /// Unix seconds; 0 while paused until resumed, and while not paused.
    PAUSED_UNTIL: i64 = FOLDER, "PausedUntil", |s| s.snapshot.pause.paused_until.unwrap_or(0);
    /// Why the account holds back by itself now: `metered`, `on-battery`, `power-saver`, or
    /// empty.
    HELD_BACK: String = FOLDER, "HeldBack", |s| s.snapshot.pause.held_back.clone();
    /// Whether what is changed in the folder is uploaded now: false for a folder that runs
    /// read-only although its account is read-write.
    WRITABLE: bool = FOLDER, "Writable", |s| s.snapshot.folder.writable;
    /// How changes made in the cloud reach this computer: `connected` (at once, through the
    /// push channel), `connecting` (trying; the poll runs meanwhile), or `off`
    /// (stopped, or not a cloud folder).
    LIVE_CHANGES: String = FOLDER, "LiveChanges", |s| s.snapshot.cycle.live_changes.as_str().to_owned();
    /// The cloud is full: no content goes up.
    QUOTA_FULL: bool = QUEUE, "QuotaFull", |s| s.snapshot.upload_queue.quota_full;
    /// Whether the cloud's thumbnails of images, videos and documents are fetched.
    THUMBNAILS: bool = FOLDER, "Thumbnails", |s| s.snapshot.settings.thumbnails;
    /// How many gigabytes of the free space of this computer's disk the downloads of pinned
    /// files leave.
    FREE_SPACE_RESERVE: u64 = FOLDER, "FreeSpaceReserve", |s| s.snapshot.settings.free_space_reserve_gb;
    /// The account's ignore list.
    IGNORE_PATTERNS: Vec<String> = FOLDER, "IgnorePatterns", |s| s.snapshot.settings.ignore_patterns.clone();
}

properties! {
    /// What the daemon decides of the account as a whole (`status::overall`): each emitted
    /// the moment it changes, and only then — whatever else changed under them — with
    /// [`AT_ONCE`].
    DECIDED<Seen>:
    /// The state and the reason for it.
    OVERALL: k1drive_dbus::overall::Overall = FOLDER, "Overall", |s| overall::reason(s.sign_in, &s.snapshot, s.downloads.len()).into();
    /// What the folder's sync is doing when nothing needs the person: one of `Overall`'s
    /// reasons, spelled; empty while the folder does not run.
    SYNC_REASON: String = FOLDER, "SyncReason",
        |s| overall::sync_reason(s.sign_in, &s.snapshot, s.downloads.len()).map_or_else(String::new, |reason| reason.as_str().to_owned());
    /// The sentence of the trouble there is now, whatever the reason is; or empty.
    TROUBLE: String = FOLDER, "Trouble", |s| overall::trouble(&s.snapshot);
}

properties! {
    /// Emitted at most four times a second, everything that changed of an interface in
    /// one message: a listing changes the counters with every page, and a download its
    /// entry with every read.
    /// And once more ahead of an `Overall` or a `SyncReason` that changed, so that a reason
    /// never arrives before the count a client says with it (`signals::emit_at_once`).
    COALESCED<Seen>:
    ITEMS_LISTED: u64 = FOLDER, "ItemsListed", |s| s.snapshot.cycle.items_listed;
    ITEMS_PLACED: u64 = FOLDER, "ItemsPlaced", |s| s.snapshot.cycle.items_placed;
    SKIPPED_COUNT: u64 = FOLDER, "SkippedCount", |s| s.snapshot.cycle.skipped_count;
    /// The folders shared with the account, at their shortcuts' places.
    SHARED_FOLDERS: Vec<rows::SharedFolder> = FOLDER, "SharedFolders", |s| s.snapshot.cycle.shared_folders.clone();
    /// Unix seconds of the last cycle that succeeded; 0 for never.
    LAST_CHECKED: i64 = FOLDER, "LastChecked", |s| s.snapshot.cycle.last_checked;
    LOCAL_BYTES: u64 = FOLDER, "LocalBytes", |s| s.snapshot.local.local_bytes;
    /// Files and folders with a pin of their own.
    PINNED_COUNT: u32 = FOLDER, "PinnedCount", |s| s.snapshot.local.pinned_count;
    /// The sizes of the files those pins hold.
    PINNED_BYTES: u64 = FOLDER, "PinnedBytes", |s| s.snapshot.local.pinned_bytes;
    /// Conflicts whose kept file is still there.
    CONFLICT_COUNT: u32 = CONFLICTS_INTERFACE_NAME, "Count", |s| s.snapshot.local.conflict_count;

    /// Changes waiting to be uploaded (not blocked).
    PENDING_COUNT: u32 = QUEUE, "PendingCount", |s| s.snapshot.upload_queue.pending_count;
    /// The size of the files those changes send.
    PENDING_BYTES: u64 = QUEUE, "PendingBytes", |s| s.snapshot.upload_queue.pending_bytes;
    /// Changes that need the user to go up.
    BLOCKED_COUNT: u32 = QUEUE, "BlockedCount", |s| s.snapshot.upload_queue.blocked_count;
    /// The shared folders with removals made here that wait for the person's answer.
    REMOVALS_TO_CONFIRM: Vec<rows::RemovalsToConfirm> = QUEUE, "RemovalsToConfirm", |s| s.snapshot.upload_queue.removals_to_confirm.clone();
    QUOTA_WAITING_COUNT: u32 = QUEUE, "QuotaWaitingCount", |s| s.snapshot.upload_queue.space_waiting_count;
    QUOTA_WAITING_BYTES: u64 = QUEUE, "QuotaWaitingBytes", |s| s.snapshot.upload_queue.space_waiting_bytes;
    TOO_BIG_COUNT: u32 = QUEUE, "TooBigCount", |s| s.snapshot.upload_queue.too_big_count;

    /// Every download under way.
    DOWNLOADS: Vec<rows::Transfer> = MOVING, "Downloads",
        |s| s.downloads.iter().map(|(id, t)| rows::Transfer { id: *id, path: t.path.clone(), done: t.done, total: t.total }).collect();
    /// Uploads under way, shaped as `Downloads`.
    UPLOADS: Vec<rows::Transfer> = MOVING, "Uploads", |s| s.snapshot.upload_queue.uploads.clone();
    /// Bytes a second downloaded, the average of the last 3 s.
    DOWNLOAD_SPEED: u64 = MOVING, "DownloadSpeed", |s| s.snapshot.transfers.throughput.down_speed;
    /// Bytes a second uploaded, the average of the last 3 s.
    UPLOAD_SPEED: u64 = MOVING, "UploadSpeed", |s| s.snapshot.transfers.throughput.up_speed;
    /// Files downloading now: the entries of `Downloads`, each file once however many
    /// streams it runs.
    ACTIVE_DOWNLOADS: u32 = MOVING, "ActiveDownloads", |s| count(s.downloads.len());
    /// Thumbnails being downloaded now: none of them is an entry of `Downloads`.
    THUMBNAIL_DOWNLOADS: u32 = MOVING, "ThumbnailDownloads", |s| s.snapshot.transfers.thumbnail_downloads;
    /// Files uploading now: the entries of `Uploads`.
    ACTIVE_UPLOADS: u32 = MOVING, "ActiveUploads", |s| count(s.snapshot.upload_queue.uploads.len());
    /// The large files (100 MiB and up) the sync moves now, each once however many streams
    /// it runs; files being opened left out.
    LARGE_FILES: u32 = MOVING, "LargeFiles", |s| large_files(&s.downloads, &s.snapshot.upload_queue.uploads);
    /// Every slot of the pool held now, all four classes, the opens' reserve included: may
    /// be above `PoolSize`.
    POOL_IN_USE: u32 = MOVING, "PoolInUse", |s| s.snapshot.transfers.throughput.in_use;
    /// The size of the account's transfer pool now.
    POOL_SIZE: u32 = MOVING, "PoolSize", |s| s.snapshot.transfers.throughput.size;
    /// Its ceiling (`[transfers] max` in `config.toml`).
    POOL_CEILING: u32 = MOVING, "PoolCeiling", |s| s.snapshot.transfers.throughput.ceiling;
    /// The streams of large sync transfers (100 MiB and up) under way now; a file being
    /// opened is never one.
    LARGE_STREAMS: u32 = MOVING, "LargeStreams", |s| s.snapshot.transfers.throughput.large;
    /// How many streams of large sync transfers may run at once (`[transfers] large` in
    /// `config.toml`).
    LARGE_STREAM_LIMIT: u32 = MOVING, "LargeStreamLimit", |s| s.snapshot.transfers.throughput.large_limit;
    /// Seconds left of the cloud's `Retry-After` wait, during which no transfer starts; 0
    /// when there is none.
    RETRY_AFTER: u32 = MOVING, "RetryAfter", |s| s.snapshot.transfers.throughput.retry_after;
    /// The full path of the file a program was first refused the content of during the
    /// `Retry-After` that runs; empty when none was, and when no wait runs.
    RETRY_AFTER_REFUSAL: String = MOVING, "RetryAfterRefusal", |s| s.snapshot.transfers.retry_after_refusal.clone();
    /// Files left to download: the pinned files whose content is not on this computer yet,
    /// and each file being opened while its download runs (`status::totals`).
    DOWNLOAD_LEFT_COUNT: u32 = MOVING, "DownloadLeftCount", |s| s.snapshot.transfers.queue.down.left_count;
    /// Their size, less what the downloads under way have received.
    DOWNLOAD_LEFT_BYTES: u64 = MOVING, "DownloadLeftBytes", |s| s.snapshot.transfers.queue.down.left_bytes;
    /// Bytes downloaded since nothing was last left to download, or since the daemon started.
    DOWNLOAD_DONE_BYTES: u64 = MOVING, "DownloadDoneBytes", |s| s.snapshot.transfers.queue.down.done_bytes;
    /// Seconds the downloads left take at the last 30 s's speed; 0 when unknown.
    DOWNLOAD_TIME_LEFT: u32 = MOVING, "DownloadTimeLeft", |s| s.snapshot.transfers.queue.down.time_left;
    /// Changes left to upload: `PendingCount` less those waiting for space or too big for it.
    UPLOAD_LEFT_COUNT: u32 = MOVING, "UploadLeftCount", |s| s.snapshot.transfers.queue.up.left_count;
    /// `PendingBytes`, less what the uploads under way have sent.
    UPLOAD_LEFT_BYTES: u64 = MOVING, "UploadLeftBytes", |s| s.snapshot.transfers.queue.up.left_bytes;
    /// Bytes uploaded since nothing was last left to upload, or since the daemon started.
    UPLOAD_DONE_BYTES: u64 = MOVING, "UploadDoneBytes", |s| s.snapshot.transfers.queue.up.done_bytes;
    /// Seconds the uploads left take at the last 30 s's speed; 0 when unknown, and while paused.
    UPLOAD_TIME_LEFT: u32 = MOVING, "UploadTimeLeft", |s| s.snapshot.transfers.queue.up.time_left;

    /// The check of the folder on disk at its start: `running`, `idle`, or `none` before the first.
    SCAN_STATE: String = SCAN, "State", |s| s.snapshot.local.scan.state.as_str().to_owned();
    /// Why the running (or the last) check runs: `start`.
    SCAN_REASON: String = SCAN, "Reason", |s| s.snapshot.local.scan.reason.clone();
    /// Unix seconds when it started; 0 before the first.
    SCAN_STARTED: i64 = SCAN, "Started", |s| s.snapshot.local.scan.started;
    /// Unix seconds when the last scan finished; 0 for none since the daemon started.
    SCAN_FINISHED: i64 = SCAN, "Finished", |s| s.snapshot.local.scan.finished;
    /// How long the last finished scan took, in seconds.
    SCAN_TOOK: u32 = SCAN, "Took", |s| s.snapshot.local.scan.took;
}

#[cfg(test)]
mod tests;
