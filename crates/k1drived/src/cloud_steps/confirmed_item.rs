//! The cloud's answer to a step as the step's commit takes it, and what a write is guarded
//! with.
//!
//! **State owned:** none: pure functions.
//!
//! **Answers for:** the item state a write answered, as a step's commit takes it, a
//! `ConfirmedItem` — the id, the parent's reference, the name the cloud stored (not the one
//! sent), the item's tag, and for a file its content as `ContentVersion::Hashed`. And the
//! precondition of a write comes from the versions the step was planned from
//! (`docs/design/writes.md` §4.2); which tag of it the service checks is the service's
//! (`CloudDrive::meets_precondition`).
//!
//! **Tested without the rest:**
// test: an_answer_is_confirmed_with_the_name_the_cloud_stored
// test: a_files_answer_carries_its_content_as_hashed_and_a_directorys_none
// test: an_answer_with_no_id_no_parent_no_name_or_no_item_tag_is_unreadable
// test: an_answer_with_no_valid_size_is_confirmed_with_the_size_the_step_knows
// test: a_drive_id_spelt_in_another_case_is_the_folders_drive
// test: an_opaque_drive_id_is_not_matched_by_ignoring_case
// test: a_precondition_says_every_tag_the_versions_were_planned_from
// test: a_write_of_the_item_has_no_precondition_without_its_tag_or_the_synced_contents
// test: a_write_of_a_content_has_one_with_any_tag
// test: the_precondition_of_an_answer_is_its_tags
// test: a_file_holds_a_content_by_its_hash_and_an_empty_one_with_no_hash_the_empty_content
// test: a_file_is_empty_by_its_size_or_with_none_by_its_hash
// test: a_name_that_is_not_utf8_is_refused_for_good_and_any_other_is_given_as_it_is

use std::ffi::OsStr;

use k1drive_cloud::{CloudContent, CloudDrive, CloudError, CloudItemKind, CloudItemState, ContentHash, ContentTag, WriteKind, WritePrecondition};
use k1drive_tree::{ConfirmedItem, ContentVersion, DriveId, ItemVersions};

use crate::sync_parts::step_outcome::{StepFailure, StepRefusal};

/// `name` as the cloud is sent it. A name that is not UTF-8 is never planned to be sent
/// (the upload rules refuse it: `SyncPlanInput::name_refusals`); met here it is
/// `StepRefusal::RefusedForGood`, and nothing is sent. Pure.
pub(crate) fn to_sent_name(name: &OsStr) -> Result<&str, StepRefusal> {
    name.to_str().ok_or_else(|| StepRefusal::RefusedForGood { message: format!("the name {name:?} is not UTF-8") })
}

/// What a write of `kind` about `item` must still find, from the versions it was planned
/// from: the item's tag, the content tag of its cloud version, and the content tag of the
/// content the two sides agreed on (an edit made on a download whose item tag is not
/// known). `None` for a write with nothing to be guarded by — of the item, neither its tag
/// nor the synced content's; of a content, no tag at all: its step is answered
/// `StepFailure::AnswerUnreadable`, which counts a try and asks for nothing: the step waits,
/// and is planned with a precondition once a listing that names the item wrote its tag.
/// Pure.
pub(crate) fn decide_precondition(item: &ItemVersions, kind: WriteKind) -> Option<WritePrecondition> {
    let cloud_content = item.cloud.as_ref().and_then(|cloud| cloud.content.as_ref());
    let precondition = WritePrecondition {
        item_tag: item.cloud_item_tag.clone(),
        cloud_content_tag: find_content_tag(cloud_content),
        synced_content_tag: find_content_tag(item.synced_content.as_ref()),
    };
    let is_guarded = match kind {
        WriteKind::Item => precondition.item_tag.is_some() || precondition.synced_content_tag.is_some(),
        WriteKind::Content => precondition.item_tag.is_some() || precondition.synced_content_tag.is_some() || precondition.cloud_content_tag.is_some(),
    };
    is_guarded.then_some(precondition)
}

/// The tag of `content`, when it is one the cloud answered with. Pure.
fn find_content_tag(content: Option<&ContentVersion>) -> Option<ContentTag> {
    match content {
        Some(ContentVersion::Hashed { content_tag, .. }) => content_tag.clone(),
        Some(ContentVersion::ChangedHere { .. }) | None => None,
    }
}

/// What a write that follows a read of `found` must still find: the tags just read, the
/// content tag as the cloud's and as the synced one too, which a write of the item falls
/// back to where the read gave no item tag. Pure.
pub(crate) fn to_precondition_of_answer(found: &CloudItemState) -> WritePrecondition {
    let content_tag = found.content.as_ref().and_then(|content| content.content_tag.clone());
    WritePrecondition { item_tag: found.item_tag.clone(), cloud_content_tag: content_tag.clone(), synced_content_tag: content_tag }
}

/// Whether `found` is a file that holds the content of `hash`: by its hash, or, for an empty
/// file the cloud gives no hash of, when `hash` is the empty content's (`empty_hash`, of the
/// cloud's kind). Pure.
pub(crate) fn holds_content(found: &CloudItemState, hash: &ContentHash, empty_hash: &ContentHash) -> bool {
    let Some(content) = found.content.as_ref().filter(|_| found.kind == CloudItemKind::File) else { return false };
    match &content.hash {
        Some(found_hash) => found_hash == hash,
        None => content.size == Some(0) && hash == empty_hash,
    }
}

/// Whether `found` is an empty file: by its size, or, where the cloud gives it no valid one, by the
/// hash of no bytes (`empty_hash`, of the cloud's kind). Pure.
pub(crate) fn is_empty_file(found: &CloudItemState, empty_hash: &ContentHash) -> bool {
    found.content.as_ref().filter(|_| found.kind == CloudItemKind::File).is_some_and(|content| match content.size {
        Some(size) => size == 0,
        None => content.hash.as_ref() == Some(empty_hash),
    })
}

/// What a step knows of the content an answer to it is of. Asked only where the cloud gives the file
/// no valid size (`CloudContent::size`, #412): the request went through, and an answer refused for its
/// size alone would be refused at each try, for as long as the cloud answers so.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KnownContent<'a> {
    /// Nothing: the step is of a directory.
    Nothing,
    /// The content of `hash` this step sent, of `size` bytes.
    Sent { size: u64, hash: &'a ContentHash },
    /// What the row says the cloud has: a rename or a move leaves the content as it is.
    OfRow(Option<&'a ContentVersion>),
}

impl<'a> KnownContent<'a> {
    /// What a rename or a move of `item` knows.
    pub(crate) fn of_moved(item: &'a ItemVersions) -> Self {
        KnownContent::OfRow(item.cloud.as_ref().and_then(|cloud| cloud.content.as_ref()))
    }

    /// The size of `answered`, only where it is the very content the step knows: by the hash of the
    /// one sent, for the cloud may hold another, and an answer with no hash does not say; by the
    /// content tag of the row's (`ContentVersion::find_size_of`), for another client may have changed
    /// the file before the move. A size that is not the content's would cut it at the next download.
    fn find_size(self, answered: &CloudContent) -> Option<u64> {
        match self {
            KnownContent::Nothing => None,
            KnownContent::Sent { size, hash } => (answered.hash.as_ref() == Some(hash)).then_some(size),
            KnownContent::OfRow(content) => content.and_then(|content| content.find_size_of(answered.content_tag.as_ref())),
        }
    }
}

/// `found`, as just read, where a content of `hash` was sent and its answer lost: one that seems to
/// hold it is asked for the hash the cloud takes of the bytes it has
/// (`CloudDrive::confirm_content`), since the copy here may be freed once the content counts as sent.
pub(crate) async fn confirm_sent_content(drive: &dyn CloudDrive, found: CloudItemState, hash: &ContentHash) -> Result<CloudItemState, CloudError> {
    match found.content.as_ref().is_some_and(|content| content.hash.as_ref().is_none_or(|reported| reported == hash)) {
        true => drive.confirm_content(found).await,
        false => Ok(found),
    }
}

/// `answer` as a commit takes it, in the account's own drive `drive_id` where the answer names
/// it in any spelling, and in its own drive where it names another. Pure. The commit resolves
/// both references to rows itself. A file's
/// content is `ContentVersion::Hashed` of the answer's size, time, hash and content tag; a size the
/// answer does not give is the one `known` says.
/// Unreadable (`StepFailure::AnswerUnreadable`): an answer with no id, no name or no item
/// tag, a file's with no valid size that `known` does not say either, and one of the root — the
/// cloud's failure, tried again as any other.
pub(crate) fn to_confirmed_item(answer: &CloudItemState, drive_id: &DriveId, known: KnownContent<'_>) -> Result<ConfirmedItem, StepFailure> {
    let unreadable = |what: &str| StepFailure::AnswerUnreadable { detail: format!("the cloud answered an item {what}") };
    if answer.item.item_id.as_str().is_empty() {
        return Err(unreadable("with no id"));
    }
    let Some(parent) = answer.parent.clone().filter(|parent| !parent.item_id.as_str().is_empty()) else { return Err(unreadable("with no parent")) };
    if answer.name.is_empty() {
        return Err(unreadable("with no name"));
    }
    let Some(item_tag) = answer.item_tag.clone().filter(|tag| !tag.as_str().is_empty()) else { return Err(unreadable("with no item tag")) };
    // Personal hexadecimal ids may vary in case; opaque Business ids must match exactly.
    let in_folders_drive = |reference: k1drive_tree::CloudItemReference| match reference.drive_id == *drive_id {
        true => k1drive_tree::CloudItemReference { drive_id: drive_id.clone(), ..reference },
        false => reference,
    };
    let content = match &answer.content {
        Some(content) => Some(ContentVersion::Hashed {
            size: content.size.or_else(|| known.find_size(content)).ok_or_else(|| unreadable("with no valid size"))?,
            mtime: content.mtime,
            mtime_nsec: 0,
            hash: content.hash.clone(),
            content_tag: content.content_tag.clone(),
        }),
        None => None,
    };
    let web_link_extension = answer.web_link_extension.clone();
    Ok(ConfirmedItem { item: in_folders_drive(answer.item.clone()), parent: in_folders_drive(parent), name: k1drive_tree::name_in_store_of(answer), content, item_tag, web_link_extension })
}

#[cfg(test)]
pub(in crate::cloud_steps) mod tests;
