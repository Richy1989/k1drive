use zbus::interface;

use crate::dbus::properties::*;
use crate::dbus::LocalScan;

/// The check of the backing directory at a folder's start. Every property is a row of `properties`, which says what it is; the one
/// writer of what they read (`local.scan`) is the folder's start
/// (`sync_tasks::start_order::start_folder_sync`, around the mount's build).
#[interface(name = "io.github.kartas39.K1Drive.LocalScan")]
impl LocalScan {
    #[zbus(property)]
    async fn state(&self) -> String {
        SCAN_STATE.of(&self.service)
    }

    #[zbus(property)]
    async fn reason(&self) -> String {
        SCAN_REASON.of(&self.service)
    }

    #[zbus(property)]
    async fn started(&self) -> i64 {
        SCAN_STARTED.of(&self.service)
    }

    #[zbus(property)]
    async fn finished(&self) -> i64 {
        SCAN_FINISHED.of(&self.service)
    }

    #[zbus(property)]
    async fn took(&self) -> u32 {
        SCAN_TOOK.of(&self.service)
    }
}
