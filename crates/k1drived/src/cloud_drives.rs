//! The drives one folder sends requests to (`docs/design/account-drives.md` §3): the account's
//! own, and any other its token reaches that the folder opened. Every request that names a cloud
//! item takes the drive of that item's binding ([`of`](crate::cloud_drives::CloudDrives::of)); what is the own
//! drive's (the listing, the drive's check, the push channel, the drive's own web page) takes
//! [`own`](crate::cloud_drives::CloudDrives::own).
//!
//! **State owned:** the drives opened besides the own one, by their id: added by
//! `CloudDrives::open` alone, never removed while the folder lives. Every one is opened from the
//! account's connection, so all report into the account's one pool and reachability. The drive of
//! a shortcut's target, a folder shared with the account (`docs/design/shared-folders.md` §3.3),
//! is opened at the folder's start for every shortcut the rows have, and by the shortcut's
//! listing before it writes a row of that drive.
//!
//! **Tested without the rest**, over wiremock:
// test: an_item_of_a_drive_not_opened_goes_to_the_own_drive_until_its_drive_is_opened
// test: a_drive_is_opened_once_and_a_service_that_opens_none_answers_none

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use k1drive_cloud::{CloudDrive, DriveId};

use crate::cloud_service::DriveConnection;

/// The folder's drives. Cheap to clone; a clone shares the drives opened.
#[derive(Clone)]
pub(crate) struct CloudDrives {
    own: Arc<dyn CloudDrive>,
    /// What other drives are opened from; `None` opens none.
    connection: Option<DriveConnection>,
    opened: Arc<Mutex<HashMap<DriveId, Arc<dyn CloudDrive>>>>,
}

impl CloudDrives {
    /// The drives of a folder whose own drive is `own` and that opens no other: in tests of a
    /// drive alone.
    #[cfg(test)]
    pub(crate) fn new(own: Arc<dyn CloudDrive>) -> Self {
        Self { own, connection: None, opened: Arc::default() }
    }

    /// The drives of a folder of the account whose connection is `connection`: its own drive
    /// (`DriveConnection::open`), and any other opened from it later.
    pub(crate) fn of_connection(connection: &DriveConnection) -> Self {
        Self { own: connection.open(), connection: Some(connection.clone()), opened: Arc::default() }
    }

    /// The account's own drive.
    pub(crate) fn own(&self) -> &Arc<dyn CloudDrive> {
        &self.own
    }

    /// The drive an item of the drive `id` is asked of: the one opened for `id`, else the own
    /// drive, which every item of the folder is of until another drive is opened.
    pub(crate) fn of(&self, id: &DriveId) -> Arc<dyn CloudDrive> {
        match crate::panic::lock(&self.opened).get(id) {
            Some(drive) => Arc::clone(drive),
            None => Arc::clone(&self.own),
        }
    }

    /// Opens the drive `id` from the account's connection, once: the drive already opened for
    /// it, else a new one; `None` where the service opens no drive but the account's own, or the
    /// folder has no connection.
    pub(crate) fn open(&self, id: &DriveId) -> Option<Arc<dyn CloudDrive>> {
        self.open_from(self.connection.as_ref()?, id)
    }

    /// [`open`](Self::open) from `connection`, for the tests of a folder made with a drive alone.
    #[cfg(test)]
    pub(crate) fn open_with(&self, connection: &DriveConnection, id: &DriveId) -> Option<Arc<dyn CloudDrive>> {
        self.open_from(connection, id)
    }

    /// The drive opened for `id`, else one opened now from `connection`.
    fn open_from(&self, connection: &DriveConnection, id: &DriveId) -> Option<Arc<dyn CloudDrive>> {
        let mut opened = crate::panic::lock(&self.opened);
        if let Some(drive) = opened.get(id) {
            return Some(Arc::clone(drive));
        }
        let id = id.clone();
        let drive = connection.open_drive(id.clone())?;
        opened.insert(id, Arc::clone(&drive));
        Some(drive)
    }

    /// Whether the drive `id` was opened besides the own one.
    pub(crate) fn is_opened(&self, id: &DriveId) -> bool {
        crate::panic::lock(&self.opened).contains_key(id)
    }
}

#[cfg(test)]
mod tests;
