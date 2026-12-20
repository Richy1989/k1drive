//! A full listing that was asked for and has not begun, of each cloud file system, kept across a
//! stop of the daemon.
//!
//! **State owned:** `cloud_file_systems.full_listing_requested`, the words of who asked. Set by
//! [`ItemStore::request_full_listing`], for the file systems its cause names, and by the store
//! itself where a write of its own leaves something for one to say; taken away by
//! `begin_full_listing` of that file system, in its transaction.
//!
//! **Answers for:** the plan's `PlanFault::FullListingNeeded`, the check at start, a OneDrive
//! store migrated to version 36 (`schema::old_store`) and a listing cycle that failed part-way
//! reaching the next cycle, also after a restart; that what a shared folder's owner moved out of
//! it is looked for in the other folders of the drive before it is taken for gone; and that the
//! outer of two folders says again what it left to the inner one
//! (`docs/design/shared-folders.md` §3.3, §3.4).
//!
//! **Tested without the rest:**
// test: a_full_listing_that_was_asked_for_is_still_asked_for_after_the_store_is_opened_again
// test: beginning_a_full_listing_takes_the_request_away
// test: beginning_a_listing_of_changes_leaves_the_request
// test: a_full_listing_given_up_is_asked_for_again_but_for_the_first
// test: a_cause_names_the_file_systems_it_is_asked_of
use rusqlite::{params, Connection, OptionalExtension};

use super::cloud_file_systems::read_cloud_file_systems;
use super::item_row::find_item;
use super::ItemStore;
use crate::cloud_file_system::CloudFileSystemId;
use crate::model::LocalItemId;
use crate::TreeError;

/// Why a full listing is asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FullListingCause {
    /// The plan found a row whose cloud side cannot be judged, with no listing under
    /// way that would say it (`PlanFault::FullListingNeeded`): which item.
    PlanFault(LocalItemId),
    /// The check at start bound an entry of this file system by a mark no row had: the cloud's
    /// version of it is not known (`docs/design/mount.md` §7.4).
    BoundByMarkAtStart(CloudFileSystemId),
    /// The rows lack facts of the cloud that the version of the store they come from did not keep:
    /// a shortcut is a file skipped as shared, with no target (`docs/design/shared-folders.md`
    /// §3.3), and a OneNote notebook a directory (`docs/design/cloud-services.md` §6.4). A listing
    /// of changes says neither while the item does not change.
    MissingCloudFacts,
    /// The cursor of this shared folder was refused: what it does not have any more may be in
    /// another folder of the same owner's, whose cursor then was refused too (§3.4).
    CursorRefusedInDrive(CloudFileSystemId),
    /// Rows came to this file system that the listing of a folder inside it wrote: it left what
    /// it said of them to that one, and may have said something newer (§3.3).
    RowsOfInnerFolder(CloudFileSystemId),
    /// The full listing of this file system was given up, as the cloud does not let it be read:
    /// what it was begun for is not said yet (§3.9).
    FullListingGivenUp(CloudFileSystemId),
}

/// The file systems a full listing was asked for of and has not begun.
pub(super) fn list_full_listings_requested(conn: &Connection) -> Result<Vec<CloudFileSystemId>, TreeError> {
    let mut statement = conn.prepare_cached("SELECT cloud_file_system_id FROM cloud_file_systems WHERE full_listing_requested IS NOT NULL ORDER BY cloud_file_system_id")?;
    let found = statement.query_map([], |row| row.get(0).map(CloudFileSystemId::new))?.collect::<Result<_, _>>()?;
    Ok(found)
}

/// Whether a full listing of `file_system` was asked for and has not begun.
pub(super) fn is_full_listing_requested(conn: &Connection, file_system: CloudFileSystemId) -> Result<bool, TreeError> {
    let requested: Option<bool> = conn.prepare_cached("SELECT full_listing_requested IS NOT NULL FROM cloud_file_systems WHERE cloud_file_system_id = ?1")?.query_row([file_system.as_i64()], |row| row.get(0)).optional()?;
    Ok(requested.unwrap_or(false))
}

/// Asks, in the transaction behind `conn`, that the next listing of each file system `cause` names
/// ([`list_file_systems_of`]) be a full one: asking twice is asking once, and the first cause is
/// the one kept.
pub(crate) fn ask_full_listing(conn: &Connection, cause: FullListingCause) -> Result<(), TreeError> {
    for file_system in list_file_systems_of(conn, cause)? {
        if is_full_listing_requested(conn, file_system)? {
            continue;
        }
        tracing::info!("a full listing of the cloud file system {file_system} is asked for: {}", cause.describe());
        conn.prepare_cached("UPDATE cloud_file_systems SET full_listing_requested = ?2 WHERE cloud_file_system_id = ?1")?.execute(params![file_system.as_i64(), cause.describe()])?;
    }
    Ok(())
}

/// The file systems a full listing is asked of for `cause`: for a fault of the plan, that of its
/// item; for facts an earlier store did not keep, the account's own, the only one it had; for a
/// refused cursor, every other shared folder in the drive; for the others, the one they name.
fn list_file_systems_of(conn: &Connection, cause: FullListingCause) -> Result<Vec<CloudFileSystemId>, TreeError> {
    let shared_folders = || -> Result<Vec<_>, TreeError> { Ok(read_cloud_file_systems(conn)?.list_shared_folders().map(|shared| (shared.id, shared.folder.drive_id.clone())).collect()) };
    Ok(match cause {
        FullListingCause::PlanFault(item) => find_item(conn, item)?.map(|row| row.cloud_file_system).into_iter().collect(),
        FullListingCause::MissingCloudFacts => vec![CloudFileSystemId::OWN],
        FullListingCause::CursorRefusedInDrive(refused) => {
            let shared_folders = shared_folders()?;
            let drive = shared_folders.iter().find(|(id, _)| *id == refused).map(|(_, drive)| drive.clone());
            shared_folders.into_iter().filter(|(id, in_drive)| *id != refused && Some(in_drive) == drive.as_ref()).map(|(id, _)| id).collect()
        }
        FullListingCause::BoundByMarkAtStart(file_system) | FullListingCause::RowsOfInnerFolder(file_system) | FullListingCause::FullListingGivenUp(file_system) => vec![file_system],
    })
}

/// A full listing of `file_system` begins: what was asked for is under way. Called by the
/// beginning of a full listing, in its transaction.
pub(super) fn forget_full_listing_request(conn: &Connection, file_system: CloudFileSystemId) -> Result<(), TreeError> {
    conn.prepare_cached("UPDATE cloud_file_systems SET full_listing_requested = NULL WHERE cloud_file_system_id = ?1")?.execute([file_system.as_i64()])?;
    Ok(())
}

impl FullListingCause {
    /// The cause in words, for the journal: what the store keeps while the request stands.
    fn describe(self) -> String {
        match self {
            Self::PlanFault(item) => format!("the plan cannot judge item {item}"),
            Self::BoundByMarkAtStart(_) => "the check at start bound an entry by its mark".to_owned(),
            Self::MissingCloudFacts => "the rows say no shortcut's target, and not which directories are OneNote notebooks".to_owned(),
            Self::CursorRefusedInDrive(refused) => format!("the cursor of {refused}, a folder in the same drive, was refused"),
            Self::RowsOfInnerFolder(_) => "what the listing of a folder inside it wrote is its own now".to_owned(),
            Self::FullListingGivenUp(_) => "the one under way was given up, as the cloud does not let it be read".to_owned(),
        }
    }
}

impl ItemStore<'_> {
    /// Asks that the next listing of each file system `cause` names be a full one
    /// ([`list_file_systems_of`]). Called by the plan's task for a fault of the plan, and by the
    /// start of a folder whose check bound entries by their marks. One transaction; asking twice is
    /// asking once, and the first cause is the one kept. The cause is for the journal. Asked for
    /// while a full listing is under way, it is the next one that is asked for.
    pub fn request_full_listing(&mut self, cause: FullListingCause) -> Result<(), TreeError> {
        self.write(|tx| ask_full_listing(tx, cause))
    }
}

#[cfg(test)]
mod tests;
