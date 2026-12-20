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
// test: a_drive_id_spelt_in_another_case_is_the_folders_drive
// test: an_opaque_drive_id_is_not_matched_by_ignoring_case
// test: a_precondition_says_every_tag_the_versions_were_planned_from
// test: a_write_of_the_item_has_no_precondition_without_its_tag_or_the_synced_contents
// test: a_write_of_a_content_has_one_with_any_tag
// test: the_precondition_of_an_answer_is_its_tags
// test: a_file_holds_a_content_by_its_hash_and_an_empty_one_with_no_hash_the_empty_content
// test: a_name_that_is_not_utf8_is_refused_for_good_and_any_other_is_given_as_it_is

use std::ffi::OsStr;

use k1drive_cloud::{CloudDrive, CloudError, CloudItemKind, CloudItemState, ContentHash, ContentTag, WriteKind, WritePrecondition};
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
        None => content.size == 0 && hash == empty_hash,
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
/// content is `ContentVersion::Hashed` of the answer's size, time, hash and content tag.
/// Unreadable (`StepFailure::AnswerUnreadable`): an answer with no id, no name or no item
/// tag, and one of the root — the cloud's failure, tried again as any other.
pub fn to_confirmed_item(answer: &CloudItemState, drive_id: &DriveId) -> Result<ConfirmedItem, StepFailure> {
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
    let content = answer.content.as_ref().map(|content| ContentVersion::Hashed {
        size: content.size,
        mtime: content.mtime,
        mtime_nsec: 0,
        hash: content.hash.clone(),
        content_tag: content.content_tag.clone(),
    });
    let web_link_extension = answer.web_link_extension.clone();
    Ok(ConfirmedItem { item: in_folders_drive(answer.item.clone()), parent: in_folders_drive(parent), name: k1drive_tree::name_in_store_of(answer), content, item_tag, web_link_extension })
}

#[cfg(test)]
pub(in crate::cloud_steps) mod tests;
