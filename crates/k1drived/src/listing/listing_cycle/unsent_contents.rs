//! The files a page lists with no hash, where this computer has a content that is not known to be
//! sent: the service is asked for the hash of what it has, before the row is written.
//!
//! **Why.** A service may keep the hash a client told it, whatever bytes arrived, so its listing
//! tells none (Nextcloud). Without one the plan takes the two contents for different ones and keeps
//! both: an upload whose answer was lost as the daemon was killed would leave a copy of itself.
//!
//! **State owned:** none. **Never an error of its own:** a file whose hash is not told is written
//! without, and both contents are kept.
//!
//! **Tested** through the cycle, over the fake Nextcloud (`tests/nextcloud_restarts.rs`):
// test: a_listing_after_a_lost_upload_cannot_prove_the_wrong_bytes_synced
// test: a_listing_after_a_lost_upload_knows_the_content_that_arrived
// test: a_content_whose_hash_is_not_told_is_listed_without_one
// test: a_listing_of_a_read_only_folder_reads_the_content_that_arrived_and_changes_nothing
// test: a_listing_paused_while_it_looks_for_a_file_changes_no_hash

use k1drive_cloud::{CloudDrive, CloudError, CloudItemState};
use k1drive_tree::{CloudChange, ItemKind, ItemReader, Store, TreeError};

use crate::sync_parts::sending_holds::SendingHolds;

/// How often the service is asked for one hash.
const TRIES: usize = 2;

/// `changes`, the files among them that may be an unsent content of this computer with the hash the
/// service takes of them now. An error is one that the rest of the page would meet too.
pub(super) async fn confirm_unsent_contents(store: &Store, drive: &dyn CloudDrive, sending_holds: &SendingHolds, mut changes: Vec<CloudChange>) -> Result<Vec<CloudChange>, ConfirmError> {
    let without_hash = |change: &CloudChange| matches!(change, CloudChange::Present(CloudItemState { content: Some(content), .. }) if content.hash.is_none());
    if !changes.iter().any(without_hash) {
        return Ok(changes);
    }
    let (asked, changes_read) = store
        .call(move |store| {
            let asked = store.read_items(|items| changes.iter().map(|change| if without_hash(change) { may_be_unsent_here(items, change) } else { Ok(false) }).collect::<Result<Vec<bool>, TreeError>>())?;
            Ok((asked, changes))
        })
        .await
        .map_err(ConfirmError::Store)?;
    changes = changes_read;
    // A service may keep the hash it is asked for: that is a change there too. Asked again right
    // before the request, since a pause or a switch to read-only may come while it waits.
    let may_change = || sending_holds.may_change_cloud(crate::clock::unix_now());
    for (change, _) in changes.iter_mut().zip(asked).filter(|(_, is_asked)| *is_asked) {
        let CloudChange::Present(state) = change else { continue };
        for _ in 0..TRIES {
            let answer = drive.confirm_content_while(state.clone(), &may_change).await;
            match answer {
                Ok(confirmed) => {
                    *state = confirmed;
                    break;
                }
                Err(error @ (CloudError::SignedOut | CloudError::ServerRestored | CloudError::Throttled { .. })) => return Err(ConfirmError::Cloud(error)),
                Err(error) => tracing::info!("whether the item {} is the content sent from here is not told: {error}", state.item.item_id.as_str()),
            }
        }
    }
    Ok(changes)
}

/// Why a page cannot be written yet.
pub(super) enum ConfirmError {
    Store(TreeError),
    Cloud(CloudError),
}

/// Whether the row of the file `change` tells of, or the one the folder shows at its place, has a
/// content of its size that the two sides did not agree on.
fn may_be_unsent_here(items: &ItemReader<'_>, change: &CloudChange) -> Result<bool, TreeError> {
    let CloudChange::Present(state) = change else { return Ok(false) };
    let Some(size) = state.content.as_ref().and_then(|content| content.size) else { return Ok(false) };
    let bound = items.find_bound_item(&state.item)?;
    let parent = state.parent.as_ref().map(|parent| items.find_bound_item(parent)).transpose()?.flatten();
    let at_its_place = parent.map(|parent| items.find_item_at(parent.local_item_id, &k1drive_tree::name_in_store_of(state))).transpose()?.flatten();
    Ok([bound, at_its_place].into_iter().flatten().any(|row| {
        let here = row.local.as_ref().and_then(|local| local.content.as_ref());
        row.kind == ItemKind::File && here.is_some_and(|here| here.size() == size) && here != row.synced_content.as_ref()
    }))
}
