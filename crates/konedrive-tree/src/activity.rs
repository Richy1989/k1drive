//! The activity log, as the store keeps it.

use rusqlite::params;
use rusqlite::types::{ToSql, ToSqlOutput};

use super::{TreeError, TreeStore};

/// How many activity events the store keeps: the oldest go.
pub const ACTIVITY_KEPT: usize = 200;

/// The kinds, each with its name, written once: the enum, the list of them all
/// and the names are made from this one list, so a kind cannot be in one and
/// missing from another.
macro_rules! activity_kinds {
    ($($(#[$doc:meta])* $kind:ident => $name:literal,)*) => {
        /// What an event of the activity log records. Stored, and sent over D-Bus, as
        /// its [name](Self::as_str): the spellings are the contract with the database
        /// and with the clients (the window's table is keyed by them).
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum ActivityKind {
            $($(#[$doc])* $kind,)*
        }

        impl ActivityKind {
            /// Every kind there is, for whatever has to agree with them all (the
            /// window's guard in `konedrivectl`'s tests).
            pub const ALL: &'static [ActivityKind] = &[$(Self::$kind,)*];

            pub fn as_str(self) -> &'static str {
                match self {
                    $(Self::$kind => $name,)*
                }
            }
        }
    };
}

activity_kinds! {
    /// A file was downloaded: opened, or `Hydrate`. Detail: its size.
    Downloaded => "downloaded",
    /// A file's space was freed up: `Dehydrate`, or `FreeUpSpace` for the
    /// whole folder at once. Detail: how much.
    Freed => "freed",
    /// Added in the cloud, and shown here.
    Added => "added",
    /// Changed in the cloud: the file here takes the new content, and a downloaded copy
    /// goes.
    Updated => "updated",
    /// Removed from the cloud, and so from here.
    Removed => "removed",
    /// Moved or renamed in the cloud. Detail: where it was.
    Moved => "moved",
    /// The folder began to be filled for the first time: its first listing. One event
    /// for the whole folder, in place of one per item shown. The path is the folder.
    FirstSyncBegan => "first-sync-began",
    /// Every item the first listing named is shown. The path is the folder.
    FirstSyncEnded => "first-sync-ended",
    /// A local version moved out of the way. The path is where
    /// it was; the detail, where it is now.
    Conflict => "conflict",
    /// A directory could not be removed here because it holds in the cloud items that
    /// cannot be shown here: it is to be removed in the cloud. The path is the directory.
    NotRemovedHere => "not-removed-here",
    /// A name could not be given here, by a make or a rename, because the cloud has an item
    /// under it, as the cloud compares names, that the folder cannot show (a OneNote
    /// notebook…): that item is to be renamed in the cloud. The path is the name asked for;
    /// the detail, the item's reason (`SkipReason::as_str`).
    NameTakenInCloud => "name-taken-in-onedrive",
    /// The folder's store was of an older version and was made anew, and something the
    /// user misses went with it: pins, changes that were not sent and are not on disk,
    /// uploads under way. Once, at the start that made it anew. The path is the folder;
    /// the detail says what was lost.
    StoreRebuilt => "store-rebuilt",
    /// A download that failed: one a program's read or open asked for, or `Hydrate`. Detail: why,
    /// as a code (`konedrive_dbus::DownloadFailure`): `no-disk-space` when the disk is full.
    Failed => "failed",
    /// Content made or changed here went up to the cloud (a folder made
    /// here too). Detail: its size, or "folder".
    Uploaded => "uploaded",
    /// Moved or renamed here, and so in the cloud. Detail: where it was.
    CloudMoved => "cloud-moved",
    /// Deleted here, and so in the cloud, to its recycle bin.
    CloudDeleted => "cloud-deleted",
    /// A change made here that cannot go up until the user acts (a name
    /// the cloud refuses, the cloud full, a sign-in without write access):
    /// once per change and reason. Detail: the reason.
    UploadFailed => "upload-failed",
    /// The cloud's version was kept, or put back, where both sides changed
    /// one item (`docs/design/sync.md` §6.4). Detail: why.
    Restored => "restored",
    /// Made here, then removed here before its upload finished: it never
    /// goes up. Detail: why.
    NotUploaded => "not-uploaded",
}

impl ActivityKind {
    /// The kind stored as `name`; `None` for a name no kind has.
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|kind| kind.as_str() == name)
    }
}

impl ToSql for ActivityKind {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(ToSqlOutput::from(self.as_str()))
    }
}

/// One event of the activity log, as stored: unix seconds, what it records,
/// a full path and a detail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActivityRow {
    pub at: i64,
    pub kind: ActivityKind,
    pub path: String,
    pub detail: String,
}

impl TreeStore {
    /// Appends `events` to the activity log and drops all but
    /// the newest [`ACTIVITY_KEPT`], in one transaction.
    pub fn add_activity(&mut self, events: &[ActivityRow]) -> Result<(), TreeError> {
        let tx = self.begin_write()?;
        for event in events {
            tx.execute(
                "INSERT INTO activity (at, kind, path, detail) VALUES (?1, ?2, ?3, ?4)",
                params![event.at, event.kind, event.path, event.detail],
            )?;
        }
        tx.execute(
            "DELETE FROM activity WHERE id NOT IN (SELECT id FROM activity ORDER BY id DESC LIMIT ?1)",
            [ACTIVITY_KEPT as i64],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// The newest `limit` events, newest first. An event whose kind no
    /// [`ActivityKind`] names — another version's, a damaged one — is left
    /// out, and goes when newer events push it off the log.
    pub fn recent_activity(&self, limit: usize) -> Result<Vec<ActivityRow>, TreeError> {
        let mut statement =
            self.conn.prepare("SELECT at, kind, path, detail FROM activity ORDER BY id DESC LIMIT ?1")?;
        let rows = statement
            .query_map([limit.min(ACTIVITY_KEPT) as i64], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?, row.get::<_, String>(3)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows
            .into_iter()
            .filter_map(|(at, kind, path, detail)| Some(ActivityRow { at, kind: ActivityKind::parse(&kind)?, path, detail }))
            .collect())
    }
}
