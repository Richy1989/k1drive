use std::sync::Arc;

use k1drive_cloud::{ChangeCursor, ChangePageEnd, CloudChange, CloudItemKind};
use k1drive_tree::{RowsOfStore, Store, TreeStore};
use tokio::io::AsyncReadExt;
use wiremock::ResponseTemplate;

use super::*;
use crate::fake_nextcloud::FakeNextcloud;

async fn filled() -> (FakeNextcloud, NextcloudDrive) {
    let fake = FakeNextcloud::start().await;
    fake.change(|files| {
        files.folder("a");
        files.file("a/one", "0123456789");
        files.folder("b");
    });
    let drive = NextcloudDrive::new(fake.client());
    (fake, drive)
}

/// The rows of a folder that shows a drive, and where its next listing goes on. What the drive is
/// compared with goes with them.
pub(super) struct Rows {
    store: Store,
    _known: Arc<dyn KnownFolders>,
    cursor: Option<ChangeCursor>,
}

impl Rows {
    /// The rows of a folder of `drive`, which was listed.
    pub(super) async fn of(drive: &NextcloudDrive) -> Self {
        let store = Store::new(TreeStore::in_memory().unwrap());
        let id = drive.read_drive_id().await.unwrap();
        store.call(move |store| store.set_drive_id(id.as_str())).await.unwrap();
        let known: Arc<dyn KnownFolders> = Arc::new(RowsOfStore::new(store.clone()));
        drive.compare_with(Arc::downgrade(&known));
        let mut rows = Self { store, _known: known, cursor: None };
        rows.list(drive).await;
        rows
    }

    /// One listing, as the folder does every minute; what it told of items.
    pub(super) async fn list(&mut self, drive: &NextcloudDrive) -> Vec<CloudChange> {
        let (is_full, mut from) = (self.cursor.is_none(), self.cursor.clone().map_or(ChangeFeedFrom::Beginning, ChangeFeedFrom::Cursor));
        let listing = self.store.call(move |store| if is_full { store.item_store().begin_full_listing(k1drive_tree::CloudFileSystemId::OWN) } else { store.item_store().begin_delta_listing(k1drive_tree::CloudFileSystemId::OWN) }).await.unwrap();
        let mut told = Vec::new();
        loop {
            let page = drive.read_changes(&from).await.unwrap();
            told.extend(page.changes.iter().filter(|change| !matches!(change, CloudChange::Listed { .. })).cloned());
            let end = page.end.clone();
            self.store.call(move |store| store.item_store().write_listed_changes(listing.id, &page.changes, listing.began_at_count, &page.end)).await.unwrap();
            match end {
                ChangePageEnd::NextPage(next) => from = ChangeFeedFrom::Cursor(next),
                ChangePageEnd::UpToDate(next) => {
                    self.cursor = Some(next);
                    return told;
                }
            }
        }
    }
}

fn id(fake: &FakeNextcloud, path: &str) -> CloudItemId {
    CloudItemId::new(fake.id(path))
}

async fn text(read: ContentRead) -> String {
    let (mut text, mut stream) = (String::new(), read.stream);
    stream.read_to_string(&mut text).await.unwrap();
    text
}

#[tokio::test]
async fn who_is_signed_in_and_how_full_the_drive_is() {
    let (fake, drive) = filled().await;
    let identity = drive.read_identity().await.unwrap();
    assert_eq!(identity.display_name, "The User");
    assert!(identity.address.starts_with("the user@127.0.0.1:"));
    assert!(drive.read_drive_id().await.unwrap().as_str().ends_with("/nc/the user"));
    let quota = drive.read_quota().await.unwrap();
    assert_eq!((quota.total, quota.used, quota.remaining), (100, 30, Some(70)));
    let page = drive.read_web_page(&id(&fake, "a")).await.unwrap().unwrap();
    assert!(page.path().ends_with(&format!("/nc/index.php/f/{}", fake.id("a"))));
}

#[tokio::test]
async fn an_item_is_found_by_its_id_wherever_it_moved() {
    let (fake, drive) = filled().await;
    let one = id(&fake, "a/one");
    // Before anything was listed, then where it was listed, then where it moved since.
    assert_eq!(drive.read_item(&one).await.unwrap().name, "one");
    let _rows = Rows::of(&drive).await;
    assert_eq!(drive.read_item(&one).await.unwrap().parent.unwrap().item_id, id(&fake, "a"));
    fake.change(|files| files.rename("a/one", "b/new name"));
    let moved = drive.read_item(&one).await.unwrap();
    assert_eq!((moved.name.as_str(), moved.parent.unwrap().item_id), ("new name", id(&fake, "b")));
    fake.change(|files| files.remove("b"));
    assert!(matches!(drive.read_item(&one).await, Err(CloudError::NotFound)));
    let root = drive.read_item(&id(&fake, "")).await.unwrap();
    assert_eq!((root.parent, root.kind), (None, CloudItemKind::Directory));
}

#[tokio::test]
async fn another_item_at_the_path_is_not_taken_for_the_one_asked_for() {
    let (fake, drive) = filled().await;
    let _rows = Rows::of(&drive).await;
    let one = id(&fake, "a/one");
    assert_eq!(text(drive.read_content_range(&one, ByteRange::WHOLE).await.unwrap()).await, "0123456789");
    fake.change(|files| {
        files.rename("a/one", "b/one");
        files.file("a/one", "another's bytes");
    });
    assert_eq!(text(drive.read_content_range(&one, ByteRange::WHOLE).await.unwrap()).await, "0123456789");
    assert_eq!(text(drive.read_content(&one, ByteRange::WHOLE).await.unwrap()).await, "0123456789");
    fake.change(|files| files.remove("b/one"));
    assert!(matches!(drive.read_content_range(&one, ByteRange::WHOLE).await, Err(CloudError::NotFound)));
    assert!(matches!(drive.read_content(&one, ByteRange::WHOLE).await, Err(CloudError::NotFound)));
}

#[tokio::test]
async fn a_child_is_read_by_its_name() {
    let (fake, drive) = filled().await;
    let (root, a) = (id(&fake, ""), id(&fake, "a"));
    assert_eq!(drive.read_child(&root, "a").await.unwrap().unwrap().item.item_id, a);
    assert_eq!(drive.read_child(&a, "one").await.unwrap().unwrap().parent.unwrap().item_id, a);
    for name in ["none", "", ".", "..", "../b"] {
        assert_eq!(drive.read_child(&a, name).await.unwrap(), None, "{name}");
    }
    assert!(matches!(drive.read_child(&CloudItemId::new("999"), "one").await, Err(CloudError::NotFound)));
}

#[tokio::test]
async fn a_content_is_read_with_what_tells_it() {
    let (fake, drive) = filled().await;
    let one = id(&fake, "a/one");
    let state = drive.read_item(&one).await.unwrap().content.unwrap();
    let read = drive.read_content(&one, ByteRange { from: 4, end: None }).await.unwrap();
    assert_eq!((read.served_from, read.size, read.mtime), (4, Some(10), 784_111_777));
    assert_eq!(read.content_tag, state.content_tag);
    assert_eq!(text(read).await, "456789");
    assert!(matches!(drive.read_content(&id(&fake, "a"), ByteRange::WHOLE).await, Err(CloudError::NotFound)));
    // The file changes between the question about it and its bytes.
    fake.on_request(|files, method, path| {
        if method == "GET" && path == "a/one" {
            files.file("a/one", "newer");
        }
    });
    assert!(matches!(drive.read_content(&one, ByteRange::WHOLE).await, Err(CloudError::Transient(_))));
}

#[tokio::test]
async fn pieces_of_a_file_are_read_from_where_it_is_now() {
    let (fake, drive) = filled().await;
    let _rows = Rows::of(&drive).await;
    let one = id(&fake, "a/one");
    let piece = |from, end| ByteRange { from, end: Some(end) };
    assert_eq!(text(drive.read_content_range(&one, piece(0, 2)).await.unwrap()).await, "01");
    fake.requests().await;
    assert_eq!(text(drive.read_content_range(&one, piece(2, 4)).await.unwrap()).await, "23");
    assert_eq!(fake.requests().await, ["GET a/one"]);
    fake.change(|files| files.rename("a", "b/a"));
    assert_eq!(text(drive.read_content_range(&one, piece(4, 6)).await.unwrap()).await, "45");
    // Another content: its bytes come with its own tag.
    let tag = drive.read_content_range(&one, piece(0, 2)).await.unwrap().content_tag;
    fake.change(|files| files.file("b/a/one", "abcdef"));
    let changed = drive.read_content_range(&one, piece(0, 2)).await.unwrap();
    assert_ne!(changed.content_tag, tag);
    assert_eq!(text(changed).await, "ab");
}

#[tokio::test]
async fn a_small_picture_is_read_where_the_server_makes_one() {
    let (fake, drive) = filled().await;
    assert_eq!(drive.read_thumbnail(&id(&fake, "a/one"), ThumbnailSize { pixels: 64 }).await.unwrap(), Thumbnail::Image(b"picture".to_vec()));
    assert_eq!(drive.read_thumbnail(&id(&fake, "a"), ThumbnailSize { pixels: 64 }).await.unwrap(), Thumbnail::None);
}

/// One that moves as it is read is not there for a moment: only a search by its id says that it is
/// gone.
#[tokio::test]
async fn an_item_that_moves_as_it_is_read_is_not_gone() {
    let (fake, drive) = filled().await;
    let one = id(&fake, "a/one");
    for missing in ["a", "a/one"] {
        fake.on_request(move |files, method, path| files.fail_with((method == "PROPFIND" && path == missing).then(|| ResponseTemplate::new(404))));
        assert!(matches!(drive.read_item(&one).await, Err(CloudError::Transient(_))), "{missing}");
    }
}

#[tokio::test]
async fn an_item_is_not_read_from_a_server_put_back_from_a_backup() {
    let (fake, drive) = filled().await;
    let _rows = Rows::of(&drive).await;
    let one = id(&fake, "a/one");
    drive.read_item(&one).await.unwrap();
    fake.change(|files| files.say_restored("after the backup"));
    assert!(matches!(drive.read_item(&one).await, Err(CloudError::ServerRestored)));
}

#[tokio::test]
async fn a_failed_search_is_no_evidence_of_deletion() {
    let (fake, drive) = filled().await;
    let one = id(&fake, "a/one");
    for status in [404, 409] {
        fake.on_request(move |files, method, _| files.fail_with((method == "SEARCH").then(|| ResponseTemplate::new(status))));
        assert!(matches!(drive.read_item(&one).await, Err(CloudError::Transient(_))));
    }
}

#[tokio::test]
async fn an_outdated_item_missing_by_id_waits_for_a_folder_listing() {
    let (fake, drive) = filled().await;
    let mut rows = Rows::of(&drive).await;
    let one = id(&fake, "a/one");
    fake.change(|files| files.remove("a/one"));
    assert!(matches!(drive.reread_listed_item(&one).await, Err(CloudError::Transient(_))));
    assert!(rows.list(&drive).await.iter().any(|change| matches!(change, CloudChange::Removed(id) if *id == one)));
}
