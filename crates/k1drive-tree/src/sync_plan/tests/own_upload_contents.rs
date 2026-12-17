//! The plan for a file whose content in the cloud is what an upload of this folder left
//! there in place of what it sent ([`SyncPlanInput::own_upload_contents`]): no change of
//! the cloud's. The local content stands and is sent again; the file does not take
//! the cloud's, no conflict copy is made against it, and a file removed here does not come
//! back for it.

use super::*;
use crate::OwnUploadContent;

/// The content the upload left in the cloud.
fn left() -> ContentVersion {
    hashed("left")
}

/// The fact for the item `number`, whose content `cloud_content` in the cloud the upload
/// left.
fn own_upload(number: i64, cloud_content: ContentVersion) -> (LocalItemId, OwnUploadContent) {
    (id(number), OwnUploadContent { cloud_content, local_content: written_here() })
}

/// The third column of the content table (`CloudContentOrigin`), a row per thing done
/// here: the content written, the content written and hashed, and the content put back to
/// the one agreed on. Not told, each is planned as a change of the cloud's.
#[test]
fn a_content_the_folders_own_upload_left_in_cloud_is_sent_again() {
    let file = |number: i64, name: &str| with_content_in_cloud(synced_file(number, ROOT, name), left());
    let mut given = input(vec![with_content_here(file(2, "written.txt"), written_here()), with_content_here(file(3, "hashed.txt"), hashed_here("mine")), on_disk(file(4, "put-back.txt"))]);
    assert_eq!(answer(&given, 2), row_step(RowStep::HashLocalContent { item: versions(&given, 2) }), "not told: changed on both sides");
    assert_eq!(answer(&given, 3), row_step(RowStep::GiveUpBinding { item: versions(&given, 3) }), "not told: both are kept");
    assert_eq!(answer(&given, 4), folder_step(FolderStep::TakeCloudContent { item: versions(&given, 4) }), "not told: OneDrive's is taken");

    given.own_upload_contents = [own_upload(2, left()), own_upload(3, left()), own_upload(4, left())].into();
    for number in [2, 3] {
        assert_eq!(answer(&given, number), cloud_step(CloudStep::SendContent { item: versions(&given, number) }), "item {number}");
    }
    assert_eq!(answer(&given, 4), row_step(RowStep::HashLocalContent { item: versions(&given, 4) }), "the row is not unsent: made so first");
    // What keeps a content from being sent keeps this one too.
    given.is_cloud_full = true;
    assert_eq!(answer(&given, 2), Answer::Wait(WaitReason::User(Reason::WaitingForSpace)));
}

/// The content put back to the one agreed on, a row per way it stands here
/// (`AgreedContentHere`). The clean copy is hashed, which makes the row unsent: the store
/// keeps an upload session and failed tries only for an unsent row. Hashed, the content is
/// a content of this folder's own and is sent as any unsent change.
#[test]
fn a_content_put_back_to_the_one_agreed_on_is_hashed_and_then_sent_as_an_unsent_change() {
    let file = |number: i64, name: &str| with_content_in_cloud(synced_file(number, ROOT, name), left());
    let mut hashed_and_unsent = with_content_here(file(5, "hashed.txt"), ContentVersion::Hashed { size: 3, mtime: 100, mtime_nsec: 0, hash: Some("h5".into()), content_tag: None });
    hashed_and_unsent.synced_content = Some(hashed("h5"));
    let mut given = input(vec![on_disk(file(4, "put-back.txt")), hashed_and_unsent, file(6, "freed-up.txt")]);
    given.own_upload_contents = [own_upload(4, left()), own_upload(5, left()), own_upload(6, left())].into();
    assert_eq!(versions(&given, 4).unsent_since, None);
    assert_eq!(answer(&given, 4), row_step(RowStep::HashLocalContent { item: versions(&given, 4) }));
    assert!(versions(&given, 5).unsent_since.is_some());
    assert_eq!(answer(&given, 5), cloud_step(CloudStep::SendContent { item: versions(&given, 5) }), "what the hash left: unsent, the same bytes");
    // With nothing of it on disk there is nothing to hash: sent from the row as it is, and never taken as a change of the cloud's.
    assert_eq!(versions(&given, 6).content_presence, ContentPresence::NotOnDisk);
    assert_eq!(answer(&given, 6), cloud_step(CloudStep::SendContent { item: versions(&given, 6) }));
    // The sending waits for its next try as any step towards the cloud.
    given.next_tries = [((id(5), TriedStep::TowardsCloud), NextTry { not_before: given.now + 30, reason: Reason::Hash })].into();
    assert_eq!(answer(&given, 5), Answer::Wait(WaitReason::Time { until: given.now + 30, reason: Reason::Hash }));
}

/// A content of this folder's own that is the one agreed on, with no content tag, cannot be made
/// unsent by a hash: it is sent from the row as it is, and waits for its next try, which
/// the caller keeps.
#[test]
fn a_content_agreed_on_that_carries_no_content_tag_is_sent_from_a_row_that_is_not_unsent() {
    let mut merged = on_disk(with_content_in_cloud(synced_file(4, ROOT, "merged.txt"), left()));
    let own = ContentVersion::Hashed { size: 3, mtime: 100, mtime_nsec: 0, hash: Some("h4".into()), content_tag: None };
    (merged.local.as_mut().unwrap().content, merged.synced_content) = (Some(own.clone()), Some(own));
    let mut given = input(vec![merged]);
    given.own_upload_contents = [own_upload(4, left())].into();
    assert_eq!(versions(&given, 4).unsent_since, None);
    assert_eq!(answer(&given, 4), cloud_step(CloudStep::SendContent { item: versions(&given, 4) }));
    given.next_tries = [((id(4), TriedStep::TowardsCloud), NextTry { not_before: given.now + 30, reason: Reason::Hash })].into();
    assert_eq!(answer(&given, 4), Answer::Wait(WaitReason::Time { until: given.now + 30, reason: Reason::Hash }));
}

/// The fact counts only while the row's cloud content is the one it names: once a
/// listing wrote another, the cloud changed the file. And where the cloud has the content
/// agreed on, nothing is left of the upload.
#[test]
fn a_fact_of_another_content_than_cloud_has_says_nothing() {
    let mut given = input(vec![with_content_in_cloud(on_disk(synced_file(2, ROOT, "a.txt")), hashed("theirs")), on_disk(synced_file(3, ROOT, "b.txt"))]);
    given.own_upload_contents = [own_upload(2, left()), own_upload(3, left())].into();
    assert_eq!(answer(&given, 2), folder_step(FolderStep::TakeCloudContent { item: versions(&given, 2) }));
    assert_eq!(answer(&given, 3), Answer::Nothing);
}

/// A file removed here does not come back for the content its own upload left: its removal
/// is sent. Not told, it comes back as a file the cloud changed.
#[test]
fn a_file_removed_here_does_not_come_back_for_the_content_its_own_upload_left() {
    let mut given = input(vec![with_content_in_cloud(removed_here(synced_file(2, ROOT, "a.txt")), left())]);
    assert_eq!(answer(&given, 2), folder_step(FolderStep::ShowItem { item: versions(&given, 2) }), "not told");
    given.own_upload_contents = [own_upload(2, left())].into();
    assert_eq!(answer(&given, 2), cloud_step(CloudStep::SendFileRemoval { item: versions(&given, 2) }));
}

/// `rm -r` of a directory (2) with such a file in it (3). The file is
/// removed with the directory; not told, the removal is of the folder alone, and the
/// directory the user removed is shown again.
#[test]
fn a_directory_is_removed_with_a_file_whose_content_in_cloud_is_the_own_upload() {
    let mut given = input(vec![removed_here(synced_directory(2, ROOT, "d")), with_content_in_cloud(removed_here(synced_file(3, id(2), "f")), left())]);
    assert_eq!(answer(&given, 2), row_step(RowStep::ForgetSyncedVersion { item: versions(&given, 2) }), "not told");
    given.own_upload_contents = [own_upload(3, left())].into();
    assert_eq!(answer(&given, 2), cloud_step(CloudStep::SendDirectoryRemoval { item: versions(&given, 2), below: vec![versions(&given, 3)] }));
    assert_eq!(answer(&given, 3), Answer::Wait(WaitReason::AnotherItem(id(2))));
}
