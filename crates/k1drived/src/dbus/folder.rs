use std::path::Path;

use zbus::object_server::SignalEmitter;
use zbus::interface;

use crate::dbus::Folder;
use crate::dbus::fault::Result;
use crate::dbus::properties::*;
use crate::dbus::signals::send_at_once;

impl Folder {
    /// Sends what of its properties a call changed, before the call answers: through the
    /// record its task sends through, so nothing goes out twice.
    async fn send_changed(&self, emitter: &SignalEmitter<'_>) {
        let mut emit = |changed| async move { emit(emitter, changed).await.inspect_err(|e| tracing::warn!("cannot emit PropertiesChanged for the folder: {e}")).is_ok() };
        send_at_once(&self.sent, || Seen::of(&self.service), &mut emit).await;
    }
}

#[interface(name = "io.github.kartas39.K1Drive.Folder")]
impl Folder {
    async fn register(&self, path: &str) -> Result<()> {
        Ok(self.service.folder_lifecycle().register_root(Path::new(path)).await?)
    }

    async fn unregister(&self) -> Result<()> {
        Ok(self.service.folder_lifecycle().unregister_root().await?)
    }

    async fn refresh(&self) -> Result<()> {
        Ok(self.service.folder_lifecycle().refresh().await?)
    }

    async fn skipped(&self) -> Result<Vec<(String, String, String, String)>> {
        Ok(self.service.unsynced_items().skipped().await?)
    }

    #[zbus(out_args("files", "bytes"))]
    async fn free_up_space(&self) -> Result<(u32, u64)> {
        let freed = self.service.file_calls().free_up_space().await?;
        Ok((freed.files, freed.bytes))
    }

    /// Nothing is uploaded, and the cloud is not asked for changes, for
    /// `seconds` — or until `Resume()` when 0.
    async fn pause(&self, seconds: u32, #[zbus(signal_emitter)] emitter: SignalEmitter<'_>) -> Result<()> {
        self.service.sync_settings().pause_syncing(seconds).await?;
        self.send_changed(&emitter).await;
        Ok(())
    }

    async fn resume(&self, #[zbus(signal_emitter)] emitter: SignalEmitter<'_>) -> Result<()> {
        self.service.sync_settings().resume_syncing().await?;
        self.send_changed(&emitter).await;
        Ok(())
    }

    /// The account's ignore list from now on; the rows' flags of ignored names are gone over.
    async fn set_ignore_patterns(&self, patterns: Vec<String>, #[zbus(signal_emitter)] emitter: SignalEmitter<'_>) -> Result<()> {
        self.service.sync_settings().set_ignore_patterns(patterns).await?;
        self.send_changed(&emitter).await;
        Ok(())
    }

    /// Whether the cloud's thumbnails of images, videos and documents are fetched; written to
    /// `config.toml`.
    async fn set_thumbnails(&self, on: bool, #[zbus(signal_emitter)] emitter: SignalEmitter<'_>) -> Result<()> {
        self.service.sync_settings().change_run_settings(move |s| s.thumbnails = on).await?;
        self.send_changed(&emitter).await;
        Ok(())
    }

    /// How many gigabytes of the free space of this computer's disk the downloads of
    /// pinned files leave; written to `config.toml`.
    async fn set_free_space_reserve(&self, gigabytes: u64, #[zbus(signal_emitter)] emitter: SignalEmitter<'_>) -> Result<()> {
        self.service.sync_settings().set_free_space_reserve(gigabytes).await?;
        self.send_changed(&emitter).await;
        Ok(())
    }

    /// Lifts the automatic hold now, until a source or the global `Accounts.PauseOnMetered` /
    /// `OnBattery` changes.
    async fn sync_anyway(&self, #[zbus(signal_emitter)] emitter: SignalEmitter<'_>) -> Result<()> {
        self.service.sync_settings().sync_anyway()?;
        self.send_changed(&emitter).await;
        Ok(())
    }

    // The properties the daemon emits by itself: each a row of `properties`, which
    // says what it is.

    #[zbus(property)]
    async fn path(&self) -> String {
        PATH.of(&self.service)
    }

    #[zbus(property)]
    async fn source(&self) -> String {
        SOURCE.of(&self.service)
    }

    #[zbus(property)]
    async fn state(&self) -> String {
        STATE.of(&self.service)
    }

    #[zbus(property)]
    async fn last_error(&self) -> String {
        LAST_ERROR.of(&self.service)
    }

    #[zbus(property)]
    async fn overall(&self) -> k1drive_dbus::overall::Overall {
        OVERALL.of(&self.service)
    }

    #[zbus(property)]
    async fn sync_reason(&self) -> String {
        SYNC_REASON.of(&self.service)
    }

    #[zbus(property)]
    async fn trouble(&self) -> String {
        TROUBLE.of(&self.service)
    }

    #[zbus(property)]
    async fn paused(&self) -> bool {
        PAUSED.of(&self.service)
    }

    #[zbus(property)]
    async fn paused_until(&self) -> i64 {
        PAUSED_UNTIL.of(&self.service)
    }

    #[zbus(property)]
    async fn held_back(&self) -> String {
        HELD_BACK.of(&self.service)
    }

    #[zbus(property)]
    async fn writable(&self) -> bool {
        WRITABLE.of(&self.service)
    }

    #[zbus(property)]
    async fn live_changes(&self) -> String {
        LIVE_CHANGES.of(&self.service)
    }

    #[zbus(property)]
    async fn items_listed(&self) -> u64 {
        ITEMS_LISTED.of(&self.service)
    }

    #[zbus(property)]
    async fn items_placed(&self) -> u64 {
        ITEMS_PLACED.of(&self.service)
    }

    #[zbus(property)]
    async fn skipped_count(&self) -> u64 {
        SKIPPED_COUNT.of(&self.service)
    }

    #[zbus(property)]
    async fn last_checked(&self) -> i64 {
        LAST_CHECKED.of(&self.service)
    }

    #[zbus(property)]
    async fn local_bytes(&self) -> u64 {
        LOCAL_BYTES.of(&self.service)
    }

    #[zbus(property)]
    async fn pinned_count(&self) -> u32 {
        PINNED_COUNT.of(&self.service)
    }

    #[zbus(property)]
    async fn pinned_bytes(&self) -> u64 {
        PINNED_BYTES.of(&self.service)
    }

    #[zbus(property)]
    async fn thumbnails(&self) -> bool {
        THUMBNAILS.of(&self.service)
    }

    #[zbus(property)]
    async fn free_space_reserve(&self) -> u64 {
        FREE_SPACE_RESERVE.of(&self.service)
    }

    #[zbus(property)]
    async fn ignore_patterns(&self) -> Vec<String> {
        IGNORE_PATTERNS.of(&self.service)
    }

    #[zbus(property)]
    async fn shared_folders(&self) -> Vec<k1drive_dbus::rows::SharedFolder> {
        SHARED_FOLDERS.of(&self.service)
    }
}
