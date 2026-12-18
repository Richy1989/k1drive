use crate::cloud_service::ForService;
use super::*;
use crate::cloud_service::CloudService;
use crate::account_folder::folder_lifecycle::folder::{Down, Up};
use crate::account_folder::folder_lifecycle::staged_folder::make_record;
use crate::config::{AccountHold, Mode};
use crate::status::folder_trouble::{FolderTrouble, TakeDownCause};

fn folder_that(is: Is) -> Folder {
    Folder { is, wanted: Mode::ReadWrite, ..Folder::new() }
}

/// What the folders of these tests ran into.
fn store_failed() -> FolderTrouble {
    FolderTrouble::StoreFailed { path: "/home/u/OneDrive".into(), detail: "it cannot".into() }
}

fn taken_down() -> FolderTrouble {
    FolderTrouble::TakenDown { path: "/home/u/OneDrive".into(), cause: TakeDownCause::UndoFailed { path: "/home/u/OneDrive/a".into() } }
}

fn up_with(sync: Sync) -> Is {
    Is::Up(Up { record: make_record(std::path::Path::new("/home/u/OneDrive"), None), sync, take_down_try: None })
}

/// What a recorded folder's sync comes to: the folder is ready, and a sync that could not
/// start, waits for the account's drive or was taken down says its sentence as trouble
/// that blocks; one that only has not started, or was interrupted by a change, says none.
#[test]
fn a_stopped_sync_says_its_trouble_where_it_has_one() {
    let cases = [
        (Why::NotStarted, None),
        (Why::Interrupted, None),
        (Why::CannotStart(store_failed()), Some(store_failed())),
        (Why::DriveNotKnown(FolderTrouble::DriveNotKnown { path: "/home/u/OneDrive".into() }), Some(FolderTrouble::DriveNotKnown { path: "/home/u/OneDrive".into() })),
        (Why::TakenDown { cause: taken_down(), attempt: 3, next_try_at: Some(7) }, Some(taken_down())),
        (Why::TakenDown { cause: taken_down(), attempt: 0, next_try_at: None }, Some(taken_down())),
    ];
    for (why, trouble) in cases {
        let said = format!("{why:?}");
        let published = publish(&folder_that(up_with(Sync::Stopped(why))), CloudService::OneDrive);
        assert_eq!(published.state, RootState::Ready, "{said}");
        assert_eq!(published.path, "/home/u/OneDrive");
        assert_eq!(published.error, None, "{said}: the registration ran into nothing");
        assert_eq!(published.cannot_start, trouble, "{said}");
        assert!(matches!(&published.published_folder.sync, SyncView::Stopped(shown) if *shown == trouble), "{said}");
        assert!(!published.writable, "{said}: no mount takes changes");
        assert!(published.published_folder.record.is_some() && published.published_folder.down.is_none(), "{said}");
        assert_eq!(published.published_folder.wanted, Mode::ReadWrite);
        assert!(published.published_folder.parts.is_none() && published.published_folder.poll.is_none() && published.published_folder.sending_holds.is_none() && published.published_folder.cloud_space.is_none(), "{said}: nothing of a running sync");
    }
}

#[test]
fn a_folder_that_is_absent_or_down_says_so() {
    let record = || make_record(std::path::Path::new("/home/u/OneDrive"), None);
    let absent = publish(&folder_that(Is::Absent), CloudService::OneDrive);
    assert_eq!((absent.state, absent.path.as_str(), absent.error), (RootState::None, "", None));
    assert!(absent.published_folder.record.is_none() && matches!(absent.published_folder.sync, SyncView::None));

    let waiting = publish(&folder_that(Is::Down(record(), Down::NotYetUp)), CloudService::OneDrive);
    assert_eq!((waiting.state, waiting.error), (RootState::Waiting, None), "nothing is known to be wrong");
    assert_eq!(waiting.published_folder.down.as_deref(), Some("it is being brought up"));

    let moved = FolderTrouble::Moved { path: "/home/u/OneDrive".into() };
    let failed = publish(&folder_that(Is::Down(record(), Down::Failed { why: moved.clone() })), CloudService::OneDrive);
    assert_eq!((failed.state, failed.error.as_ref()), (RootState::Error, Some(&moved)));
    assert_eq!(failed.published_folder.down, Some(moved.said(CloudService::OneDrive).to_string()));
    assert!(failed.published_folder.record.is_some(), "a folder that is down is still acted on");

    let unread = publish(&folder_that(Is::Down(record(), Down::UnreadSource { written: "nextcloud".into() })), CloudService::OneDrive);
    assert_eq!(unread.state, RootState::Error);
    assert_eq!(unread.error, Some(FolderTrouble::UnreadSource { path: "/home/u/OneDrive".into(), written: "nextcloud".into() }));
}

/// An account held back says so over whatever its folder is, and nothing acts on the
/// folder: the published folder has no record, though the path is shown.
#[test]
fn an_account_held_back_says_why_over_whatever_its_folder_is() {
    let hold = || AccountHold::SameDrive { other: "Home".into(), service: crate::cloud_service::CloudService::OneDrive };
    for is in [Is::Absent, up_with(Sync::Stopped(Why::CannotStart(store_failed())))] {
        let has_folder = !matches!(is, Is::Absent);
        let folder = Folder { standing: Standing::HeldBack(hold()), ..folder_that(is) };
        let published = publish(&folder, CloudService::OneDrive);
        assert_eq!((published.state, published.error), (RootState::Error, Some(FolderTrouble::HeldBack { hold: hold() })));
        assert_eq!(published.path.is_empty(), !has_folder);
        assert!(published.published_folder.record.is_none() && published.cannot_start.is_none());
        assert_eq!(published.published_folder.wanted, Mode::ReadWrite);
    }
}

/// `Source` is worked out with `Path`, in the same publication: the account's service word exactly
/// while the published folder has a record, so a client never reads a folder's path with the source
/// of none. An account held back shows its path, and no source: nothing acts on its folder.
#[test]
fn the_source_is_published_with_the_path_while_the_folder_is_acted_on() {
    let record = || make_record(std::path::Path::new("/home/u/OneDrive"), None);
    let held_back = Folder { standing: Standing::HeldBack(AccountHold::SameDrive { other: "Home".into(), service: crate::cloud_service::CloudService::OneDrive }), ..folder_that(up_with(Sync::Stopped(Why::NotStarted))) };
    let cases = [
        (folder_that(Is::Absent), "", ""),
        (folder_that(Is::Down(record(), Down::NotYetUp)), "/home/u/OneDrive", "onedrive"),
        (folder_that(up_with(Sync::Stopped(Why::NotStarted))), "/home/u/OneDrive", "onedrive"),
        (held_back, "/home/u/OneDrive", ""),
    ];
    for (folder, path, source) in cases {
        let published = publish(&folder, CloudService::OneDrive);
        assert_eq!((published.path.as_str(), published.source.as_str()), (path, source));
        assert_eq!(published.published_folder.record.is_some(), !published.source.is_empty(), "the source and the published folder's record agree");
    }
}
