//! The full listing of My Drive, a walk of its folders (`docs/design/google-drive.md` §3.1), and
//! the cursor that says where a listing stands ([`FeedCursor`]).
//!
//! The walk's first page is the root and every folder of My Drive: every folder the account sees,
//! kept where its chain of parents reaches the root. Each next page is a page of the files of a
//! batch of those folders, the root among them, in the order of their ids. After the last batch
//! the cursor is the change feed's, from the token read before the walk began: the listing reads
//! what changed during the walk before it takes what it did not see.
//!
//! **A batch answered with nothing is read again folder by folder.** Google answers a query of
//! several parents joined by `or` with no files at times, though the folders hold some
//! (<https://issuetracker.google.com/issues/149522397>; rclone works around it the same way, its
//! `fast_list_bug_fix`). Taken as it is, the end of the full listing would take those files for
//! gone. So the first page of a batch of more than one folder that holds no file and no next page
//! is not believed: the cursor says to read that batch's folders one by one, up to its last.
//!
//! **State owned:** the folders of the walk under way, and the page token of the batch being read.
//! Neither is in the cursor: after a restart the folders are listed again and the batch begins
//! again from its first page; what it gives again is the same version, written again.
//!
//! **Tested without the rest:**
// test: a_cursor_is_read_back_as_it_was_written_and_another_is_none
// test: the_folders_of_my_drive_are_those_whose_parents_reach_the_root
// test: the_batches_go_in_the_order_of_the_ids_after_the_last_finished
// test: a_batch_read_one_by_one_is_its_folders_alone_then_the_batches_go_on

use std::collections::HashMap;

/// How many folders one query of their files names.
pub(crate) const FOLDERS_PER_QUERY: usize = 50;

/// Where a listing stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FeedCursor {
    /// The walk, begun at the feed's token `start`: the batch after the folder `after` (from the
    /// first, for none), at its `page`. While `one_by_one_until` names a folder after `after`,
    /// a batch is one folder alone, up to that one: a batch Google answered with nothing, read
    /// again.
    Walk { start: String, after: Option<String>, page: u32, one_by_one_until: Option<String> },
    /// The change feed, from `token`.
    Changes { token: String },
}

impl FeedCursor {
    /// The cursor `text` writes; `None` for one this service did not write.
    pub(crate) fn read(text: &str) -> Option<Self> {
        if let Some(token) = text.strip_prefix("changes:") {
            return (!token.is_empty()).then(|| FeedCursor::Changes { token: token.to_owned() });
        }
        let mut parts = text.strip_prefix("walk:")?.splitn(4, ':');
        let page = parts.next()?.parse().ok()?;
        let start = parts.next().filter(|start| !start.is_empty())?.to_owned();
        let after = parts.next()?;
        let one_by_one_until = parts.next().filter(|until| !until.is_empty()).map(str::to_owned);
        Some(FeedCursor::Walk { start, after: (!after.is_empty()).then(|| after.to_owned()), page, one_by_one_until })
    }

    pub(crate) fn write(&self) -> String {
        match self {
            FeedCursor::Walk { start, after, page, one_by_one_until: None } => format!("walk:{page}:{start}:{}", after.as_deref().unwrap_or_default()),
            FeedCursor::Walk { start, after, page, one_by_one_until: Some(until) } => {
                format!("walk:{page}:{start}:{}:{until}", after.as_deref().unwrap_or_default())
            }
            FeedCursor::Changes { token } => format!("changes:{token}"),
        }
    }
}

/// The walk under way, as far as memory keeps it.
#[derive(Debug, Default)]
pub(crate) struct WalkMemory {
    /// The feed's token the walk began at: the folders below are of that walk.
    pub(crate) start: String,
    /// The ids of the root and of My Drive's folders, in order.
    pub(crate) folders: Vec<String>,
    /// The page token of the batch after `.0`, for its page `.1`.
    pub(crate) next_page: Option<(Option<String>, u32, String)>,
}

impl WalkMemory {
    /// The batch after the folder `after`: the next [`FOLDERS_PER_QUERY`] ids, or the next one
    /// alone while `one_by_one_until` is that one or a folder after it.
    pub(crate) fn batch_after(&self, after: Option<&str>, one_by_one_until: Option<&str>) -> &[String] {
        let first = match after {
            Some(after) => self.folders.partition_point(|id| id.as_str() <= after),
            None => 0,
        };
        let one_by_one = one_by_one_until.is_some_and(|until| self.folders.partition_point(|id| id.as_str() <= until) > first);
        let end = if one_by_one { first + 1 } else { (first + FOLDERS_PER_QUERY).min(self.folders.len()) };
        &self.folders[first..end]
    }
}

/// The ids of the folders of `parents` (a folder's id and its parent's) whose chain of parents
/// reaches `root`, in order, with `root` first among them in that order.
pub(crate) fn my_drive_folders(root: &str, parents: &[(String, Option<String>)]) -> Vec<String> {
    let parent_of: HashMap<&str, Option<&str>> = parents.iter().map(|(id, parent)| (id.as_str(), parent.as_deref())).collect();
    let mut reaches: HashMap<&str, bool> = HashMap::from([(root, true)]);
    for (id, _) in parents {
        // The chain up to a folder already decided, or to one with no parent or one unseen.
        let mut chain = Vec::new();
        let mut at = Some(id.as_str());
        let answer = loop {
            let Some(folder) = at else { break false };
            if let Some(known) = reaches.get(folder) {
                break *known;
            }
            if chain.len() > parents.len() {
                break false;
            }
            chain.push(folder);
            at = parent_of.get(folder).copied().flatten();
        };
        for folder in chain {
            reaches.insert(folder, answer);
        }
    }
    let mut folders: Vec<String> = reaches.into_iter().filter(|(_, reaches)| *reaches).map(|(id, _)| id.to_owned()).collect();
    folders.sort();
    folders
}

/// The query of the files of `folders` that are no folder and not in the trash.
pub(crate) fn files_of_query(folders: &[String]) -> String {
    let parents: Vec<String> = folders.iter().map(|id| format!("'{}' in parents", quoted(id))).collect();
    format!("({}) and trashed = false and mimeType != '{}'", parents.join(" or "), crate::drive_api::file_resource::FOLDER_MIME_TYPE)
}

/// The query of every folder the account sees, not in the trash.
pub(crate) fn folders_query() -> String {
    format!("mimeType = '{}' and trashed = false", crate::drive_api::file_resource::FOLDER_MIME_TYPE)
}

/// `text` as a quoted string of a query holds it.
fn quoted(text: &str) -> String {
    text.replace('\\', "\\\\").replace('\'', "\\'")
}

#[cfg(test)]
mod tests;
