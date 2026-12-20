use k1drive_tree::{Item, ListingId, RowsOfStore, Store, TreeStore};
use wiremock::ResponseTemplate;

use super::*;
use crate::fake_nextcloud::FakeNextcloud;

const DRIVE: &str = "d/me";

/// The feed's reader, over the rows of a store as the folder has them.
struct Reader {
    feed: ChangeFeed,
    client: WebDavClient,
    store: Store,
    known: Arc<dyn KnownFolders>,
    cursor: Option<ChangeCursor>,
}

impl Reader {
    /// One that read nothing yet.
    async fn new(fake: &FakeNextcloud) -> Self {
        let store = Store::new(TreeStore::in_memory().unwrap());
        store.call(|store| store.set_drive_id(DRIVE)).await.unwrap();
        let known: Arc<dyn KnownFolders> = Arc::new(RowsOfStore::new(store.clone()));
        let mut reader = Self { feed: ChangeFeed::default(), client: fake.client(), store, known, cursor: None };
        reader.start_again();
        reader
    }

    async fn of(fake: &FakeNextcloud) -> Self {
        let mut reader = Self::new(fake).await;
        reader.read().await.unwrap();
        reader
    }

    /// As after a restart: nothing is kept but the store.
    fn start_again(&mut self) {
        self.feed = ChangeFeed::default();
        self.feed.compare_with(Arc::downgrade(&self.known));
    }

    async fn page(&self, from: &ChangeFeedFrom) -> Result<ChangePage, CloudError> {
        self.feed.read(&self.client, &DriveId::new(DRIVE).unwrap(), from).await
    }

    async fn begin(&self) -> (ListingId, ChangeFeedFrom) {
        let (is_full, from) = (self.cursor.is_none(), self.cursor.clone().map_or(ChangeFeedFrom::Beginning, ChangeFeedFrom::Cursor));
        let listing = self.store.call(move |store| if is_full { store.item_store().begin_full_listing(k1drive_tree::CloudFileSystemId::OWN) } else { store.item_store().begin_delta_listing(k1drive_tree::CloudFileSystemId::OWN) }).await.unwrap();
        (listing.id, from)
    }

    /// The next page from `from`, written as the listing cycle writes it.
    async fn read_page(&self, listing: ListingId, from: &ChangeFeedFrom) -> Result<ChangePage, CloudError> {
        let count = self.store.call(|store| store.item_store().confirmation_count()).await.unwrap();
        let page = self.page(from).await?;
        let written = page.clone();
        let outcome = self.store.call(move |store| store.item_store().write_listed_changes(listing, &written.changes, count, &written.end)).await.unwrap();
        assert_eq!(outcome.outdated_items, []);
        Ok(page)
    }

    /// One whole read, from the beginning or from the last cursor; the pages it took.
    async fn read(&mut self) -> Result<Vec<ChangePage>, CloudError> {
        let (listing, mut from) = self.begin().await;
        let mut pages = Vec::new();
        loop {
            let page = self.read_page(listing, &from).await?;
            pages.push(page.clone());
            match page.end {
                ChangePageEnd::NextPage(next) => from = ChangeFeedFrom::Cursor(next),
                ChangePageEnd::UpToDate(next) => {
                    self.cursor = Some(next);
                    return Ok(pages);
                }
            }
        }
    }

    /// What the rows say the cloud has, by the ids.
    async fn items(&self) -> BTreeMap<String, Item> {
        let items = self.store.call(|store| store.item_store().list_items()).await.unwrap();
        items.into_iter().filter(|item| item.cloud.as_ref().is_some_and(|cloud| cloud.place.is_some())).map(|item| (item.cloud_item.as_ref().unwrap().item_id.as_str().to_owned(), item)).collect()
    }

    /// The path of every item the rows say the cloud has, but the root.
    async fn paths(&self) -> Vec<String> {
        let mut paths = Vec::new();
        for id in self.items().await.keys() {
            paths.push(self.known.find_path(&CloudItemId::new(id.as_str())).await.unwrap().unwrap().join("/"));
        }
        paths.sort();
        paths
    }
}

/// What `pages` tell of items, without which folders are kept as listed.
fn told(pages: &[ChangePage]) -> Vec<&CloudChange> {
    pages.iter().flat_map(|page| &page.changes).filter(|change| !matches!(change, CloudChange::Listed { .. })).collect()
}

fn gone(pages: &[ChangePage]) -> Vec<&str> {
    told(pages).into_iter().filter(|change| matches!(change, CloudChange::Removed(_))).map(|change| change.item_id().as_str()).collect()
}

async fn filled() -> FakeNextcloud {
    let fake = FakeNextcloud::start().await;
    fake.change(|files| {
        files.folder("a");
        files.folder("a/deep");
        files.file("a/deep/one", "1");
        files.folder("b");
        files.file("b/two", "22");
        files.file("three", "333");
    });
    fake
}

#[tokio::test]
async fn a_full_listing_tells_every_item_after_its_folder() {
    let fake = filled().await;
    let mut reader = Reader::new(&fake).await;
    let pages = reader.read().await.unwrap();
    assert_eq!(reader.paths().await, ["a", "a/deep", "a/deep/one", "b", "b/two", "three"]);
    let mut named = BTreeSet::new();
    for change in told(&pages) {
        match change {
            CloudChange::Present(state) => assert!(named.contains(state.parent.as_ref().unwrap().item_id.as_str()), "{}", state.name),
            CloudChange::Root(state) => assert!(state.parent.is_none()),
            other => panic!("{other:?}"),
        }
        named.insert(change.item_id().as_str().to_owned());
    }
}

#[tokio::test]
async fn a_drive_where_nothing_changed_costs_one_request() {
    let fake = filled().await;
    let mut reader = Reader::of(&fake).await;
    fake.requests().await;
    let pages = reader.read().await.unwrap();
    assert!(pages.iter().all(|page| page.changes.is_empty()));
    assert_eq!(fake.requests().await, ["PROPFIND "]);
}

#[tokio::test]
async fn only_the_folders_that_changed_are_listed_again() {
    let fake = filled().await;
    let mut reader = Reader::of(&fake).await;
    fake.change(|files| files.file("a/deep/one", "changed"));
    fake.requests().await;
    let pages = reader.read().await.unwrap();
    let told: Vec<&str> = told(&pages).into_iter().map(|change| change.item_id().as_str()).collect();
    assert_eq!(told, [fake.id("a/deep/one")]);
    assert_eq!(reader.items().await[&fake.id("a/deep/one")].cloud.as_ref().unwrap().content.as_ref().unwrap().size(), 7);
    // The root alone, the three folders, and the root again.
    assert_eq!(fake.requests().await, ["PROPFIND ", "PROPFIND ", "PROPFIND a", "PROPFIND a/deep", "PROPFIND "]);
}

#[tokio::test]
async fn an_item_moved_is_told_at_its_new_place_and_is_not_gone() {
    let fake = filled().await;
    let mut reader = Reader::of(&fake).await;
    // Once to a folder listed after the one it left, once to one listed before it.
    for (from, to) in [("a/deep", "b/deep"), ("b/deep", "a/moved")] {
        let id = fake.id(from);
        fake.change(|files| files.rename(from, to));
        let pages = reader.read().await.unwrap();
        assert!(gone(&pages).is_empty());
        assert_eq!(fake.id(to), id);
        assert!(reader.paths().await.contains(&format!("{to}/one")), "{:?}", reader.paths().await);
        assert!(!reader.paths().await.contains(&from.to_owned()));
    }
}

#[tokio::test]
async fn an_item_moved_while_the_drive_is_listed_is_not_missed() {
    let fake = filled().await;
    // As `b` is asked for, what is in it has gone to `a/deep` and `a`, the one listed already.
    let mut listed_a = false;
    fake.on_request(move |files, method, path| {
        if method == "PROPFIND" && path == "a/deep" && !listed_a {
            listed_a = true;
            files.rename("b/two", "a/two");
            files.rename("a/deep", "b/deep");
        }
    });
    let reader = Reader::of(&fake).await;
    assert_eq!(reader.paths().await, ["a", "a/two", "b", "b/deep", "b/deep/one", "three"]);
}

/// While many files are uploaded the root's tag moves at every request. What is gone is told once
/// the drive rests, an item that only moved never; a full listing has no end meanwhile.
#[tokio::test]
async fn a_drive_that_never_rests_tells_what_is_new_and_nothing_gone() {
    let fake = filled().await;
    let mut reader = Reader::of(&fake).await;
    let moved = fake.id("b/two");
    fake.change(|files| {
        files.remove("three");
        files.rename("b/two", "a/two");
        files.file("a/new", "n");
    });
    let mut number = 0;
    fake.on_request(move |files, _, _| {
        number += 1;
        files.file("busy", &"x".repeat(number));
    });
    for _ in 0..3 {
        let pages = reader.read().await.unwrap();
        assert!(gone(&pages).is_empty());
    }
    assert_eq!(reader.paths().await, ["a", "a/deep", "a/deep/one", "a/new", "a/two", "b", "busy", "three"]);
    let mut other = Reader::new(&fake).await;
    assert!(matches!(other.read().await, Err(CloudError::Transient(_))));
    fake.on_request(|_, _, _| {});
    reader.read().await.unwrap();
    assert_eq!(reader.paths().await, ["a", "a/deep", "a/deep/one", "a/new", "a/two", "b", "busy"]);
    assert!(reader.items().await.contains_key(&moved));
}

#[tokio::test]
async fn a_folder_not_found_once_is_looked_for_again() {
    let fake = filled().await;
    // No tag moves with it: nothing else says that the pass missed the folder.
    let mut refusals = 0;
    fake.on_request(move |files, method, path| {
        let refuses = method == "PROPFIND" && path == "a/deep" && refusals == 0;
        refusals += u32::from(refuses);
        files.fail_with(refuses.then(|| ResponseTemplate::new(404)));
    });
    let reader = Reader::of(&fake).await;
    assert_eq!(reader.paths().await, ["a", "a/deep", "a/deep/one", "b", "b/two", "three"]);
}

#[tokio::test]
async fn an_item_deleted_is_gone_with_all_that_was_in_it() {
    let fake = filled().await;
    let mut reader = Reader::of(&fake).await;
    let a = fake.id("a");
    fake.change(|files| files.remove("a"));
    let pages = reader.read().await.unwrap();
    assert_eq!(gone(&pages), [a], "the store takes what is below it");
    assert_eq!(reader.paths().await, ["b", "b/two", "three"]);
}

#[tokio::test]
async fn a_server_that_fails_makes_nothing_gone() {
    let fake = filled().await;
    let mut reader = Reader::of(&fake).await;
    let before = reader.paths().await;
    fake.change(|files| files.file("b/new", "n"));
    let empty = r#"<?xml version="1.0"?><d:multistatus xmlns:d="DAV:"/>"#;
    for failing in [ResponseTemplate::new(503), ResponseTemplate::new(404), ResponseTemplate::new(403), ResponseTemplate::new(200), ResponseTemplate::new(207).set_body_string(empty)] {
        fake.change(|files| files.fail_with(Some(failing)));
        assert!(reader.read().await.is_err());
        assert_eq!(reader.paths().await, before);
    }
    fake.change(|files| files.fail_with(None));
    reader.read().await.unwrap();
    assert_eq!(reader.paths().await, ["a", "a/deep", "a/deep/one", "b", "b/new", "b/two", "three"]);
}

/// The folder keeps what it had, changes elsewhere arrive, and the folder is asked for again though
/// its tag did not move.
#[tokio::test]
async fn a_folder_the_server_refuses_to_list_stops_nothing_else() {
    let fake = filled().await;
    let mut reader = Reader::of(&fake).await;
    fake.change(|files| {
        files.refuse_to_list(Some("a"));
        files.file("a/new", "n");
        files.remove("a/deep/one");
        files.file("b/new", "n");
        files.remove("three");
    });
    reader.read().await.unwrap();
    assert_eq!(reader.paths().await, ["a", "a/deep", "a/deep/one", "b", "b/new", "b/two"]);
    fake.change(|files| files.rename("b", "c"));
    reader.read().await.unwrap();
    assert_eq!(reader.paths().await, ["a", "a/deep", "a/deep/one", "c", "c/new", "c/two"]);
    fake.change(|files| files.refuse_to_list(None));
    reader.read().await.unwrap();
    assert_eq!(reader.paths().await, ["a", "a/deep", "a/new", "c", "c/new", "c/two"]);
    // Refused, and then deleted.
    fake.change(|files| {
        files.refuse_to_list(Some("a"));
        files.file("a/other", "n");
    });
    reader.read().await.unwrap();
    fake.change(|files| files.remove("a"));
    reader.read().await.unwrap();
    assert_eq!(reader.paths().await, ["c", "c/new", "c/two"]);
}

/// A drive whose root is refused is not one with nothing in it.
#[tokio::test]
async fn a_refused_root_fails_the_read() {
    let fake = filled().await;
    let mut reader = Reader::of(&fake).await;
    let before = reader.paths().await;
    fake.change(|files| {
        files.refuse_to_list(Some(""));
        files.file("new", "n");
    });
    assert!(matches!(reader.read().await, Err(CloudError::Forbidden)));
    reader.start_again();
    reader.cursor = None;
    assert!(matches!(reader.read().await, Err(CloudError::Forbidden)));
    assert_eq!(reader.paths().await, before);
}

/// What is in the folder is unread, not gone, and what went from it meanwhile is found when it can
/// be listed, over restarts too.
#[tokio::test]
async fn a_folder_refused_in_a_full_listing_is_unread_until_it_can_be_listed() {
    let fake = filled().await;
    let mut reader = Reader::of(&fake).await;
    fake.change(|files| {
        files.refuse_to_list(Some("a"));
        files.remove("a/deep/one");
        files.remove("three");
    });
    reader.cursor = None;
    let pages = reader.read().await.unwrap();
    assert!(told(&pages).contains(&&CloudChange::Unread(CloudItemId::new(fake.id("a")))));
    assert_eq!(reader.paths().await, ["a", "a/deep", "a/deep/one", "b", "b/two"]);
    reader.start_again();
    fake.change(|files| files.file("b/new", "n"));
    reader.read().await.unwrap();
    assert_eq!(reader.paths().await, ["a", "a/deep", "a/deep/one", "b", "b/new", "b/two"]);
    fake.change(|files| files.refuse_to_list(None));
    reader.read().await.unwrap();
    assert_eq!(reader.paths().await, ["a", "a/deep", "b", "b/new", "b/two"]);
}

/// A removal of a folder is held to this: it would take what nobody here has seen.
#[tokio::test]
async fn a_folder_is_not_known_whole_while_one_below_it_is_refused() {
    async fn tag(reader: &Reader, id: &str) -> Option<ItemTag> {
        reader.feed.listed_tag_of(&CloudItemId::new(id)).await.unwrap()
    }
    let fake = filled().await;
    let mut reader = Reader::of(&fake).await;
    let (a, deep, b) = (fake.id("a"), fake.id("a/deep"), fake.id("b"));
    assert!(tag(&reader, &a).await.is_some());
    fake.change(|files| {
        files.refuse_to_list(Some("a/deep"));
        files.file("a/deep/new", "n");
    });
    reader.read().await.unwrap();
    assert_eq!((tag(&reader, &a).await, tag(&reader, &deep).await), (None, None));
    assert!(tag(&reader, &b).await.is_some());
}

/// However many pages were read and written, or read and lost, before a restart: the next read ends
/// with what the drive has.
#[tokio::test]
async fn a_read_of_changes_cut_short_is_told_again_from_where_it_began() {
    for pages_written in 0..6 {
        for is_next_lost in [false, true] {
            let fake = filled().await;
            let mut reader = Reader::of(&fake).await;
            fake.change(|files| {
                files.file("a/deep/one", "changed");
                files.remove("b/two");
                files.rename("three", "a/three");
                files.file("b/new", "n");
            });
            let (listing, mut from) = reader.begin().await;
            for _ in 0..pages_written {
                match reader.read_page(listing, &from).await.unwrap().end {
                    ChangePageEnd::NextPage(next) => from = ChangeFeedFrom::Cursor(next),
                    ChangePageEnd::UpToDate(next) => {
                        reader.cursor = Some(next.clone());
                        from = ChangeFeedFrom::Cursor(next);
                        break;
                    }
                }
            }
            if is_next_lost {
                reader.page(&from).await.unwrap();
            }
            reader.start_again();
            fake.change(|files| files.file("a/deep/one", "changed again"));
            reader.read().await.unwrap();
            assert_eq!(reader.paths().await, ["a", "a/deep", "a/deep/one", "a/three", "b", "b/new"], "{pages_written}, {is_next_lost}");
            assert_eq!(reader.items().await[&fake.id("a/deep/one")].cloud.as_ref().unwrap().content.as_ref().unwrap().size(), 13);
        }
    }
}

/// Those of the build before held the tags in memory: the drive is listed whole once.
#[tokio::test]
async fn a_cursor_of_another_build_is_expired() {
    let fake = filled().await;
    let reader = Reader::of(&fake).await;
    for text in ["", "x", ":1", "0123456789abcdef:12"] {
        assert!(matches!(reader.page(&ChangeFeedFrom::Cursor(ChangeCursor::new(text))).await, Err(CloudError::ChangeFeedExpired)));
    }
    assert!(reader.page(&ChangeFeedFrom::Cursor(reader.cursor.clone().unwrap())).await.is_ok());
}

#[tokio::test]
async fn a_read_after_a_restart_lists_only_what_changed() {
    let fake = filled().await;
    let mut reader = Reader::of(&fake).await;
    reader.start_again();
    fake.requests().await;
    reader.read().await.unwrap();
    assert_eq!(fake.requests().await, ["PROPFIND "]);
    fake.change(|files| files.file("b/new", "n"));
    reader.start_again();
    reader.read().await.unwrap();
    assert_eq!(fake.requests().await, ["PROPFIND ", "PROPFIND ", "PROPFIND b", "PROPFIND "]);
    assert!(reader.paths().await.contains(&"b/new".to_owned()));
}

/// The page that missed it was written, and the tags it was found by are the server's again.
#[tokio::test]
async fn an_item_missing_from_a_folder_is_missed_again_after_a_restart() {
    let fake = filled().await;
    let mut reader = Reader::of(&fake).await;
    let two = fake.id("b/two");
    fake.change(|files| files.remove("b/two"));
    let (listing, mut from) = reader.begin().await;
    loop {
        let page = reader.read_page(listing, &from).await.unwrap();
        let has_missed = page.changes.iter().any(|change| matches!(change, CloudChange::Listed { folder, tag: None } if folder.as_str() == fake.id("b")));
        let ChangePageEnd::NextPage(next) = page.end else { panic!("it ended without missing it") };
        from = ChangeFeedFrom::Cursor(next);
        // The root's page says so too, for the folder's tag moved: the folder's own comes after it.
        if has_missed && page.changes.len() == 1 {
            break;
        }
    }
    assert!(reader.paths().await.contains(&"b/two".to_owned()), "missing is not gone");
    reader.start_again();
    assert_eq!(gone(&reader.read().await.unwrap()), [two]);
    reader.read().await.unwrap();
    fake.requests().await;
    reader.read().await.unwrap();
    assert_eq!(fake.requests().await, ["PROPFIND "], "and then nothing is left to list");
}

/// An answer that leaves something out, with a tag that says the folder is whole.
#[tokio::test]
async fn an_item_the_server_still_has_is_not_gone_because_its_folder_lacks_it() {
    let fake = filled().await;
    let mut reader = Reader::of(&fake).await;
    fake.change(|files| {
        files.hide(Some("b/two"));
        files.file("b/new", "n");
    });
    for _ in 0..2 {
        assert!(gone(&reader.read().await.unwrap()).is_empty());
        assert_eq!(reader.paths().await, ["a", "a/deep", "a/deep/one", "b", "b/new", "b/two", "three"]);
    }
    fake.change(|files| {
        files.hide(None);
        files.remove("b/two");
    });
    reader.read().await.unwrap();
    assert_eq!(reader.paths().await, ["a", "a/deep", "a/deep/one", "b", "b/new", "three"]);
}

/// One file under one id in two folders: a person is given a folder, and a file of it once more.
#[tokio::test]
async fn an_item_shared_twice_stays_while_one_place_has_it() {
    for (leaves, stays) in [("a/deep/one", "b/same"), ("b/same", "a/deep/one")] {
        let fake = filled().await;
        fake.change(|files| files.link("a/deep/one", "b/same"));
        let mut reader = Reader::of(&fake).await;
        for _ in 0..3 {
            assert!(gone(&reader.read().await.unwrap()).is_empty());
        }
        let has_it = |paths: &[String]| paths.iter().any(|path| path == "a/deep/one" || path == "b/same");
        assert!(has_it(&reader.paths().await));
        fake.change(|files| files.remove(leaves));
        for _ in 0..3 {
            assert!(gone(&reader.read().await.unwrap()).is_empty());
            assert!(reader.paths().await.contains(&stays.to_owned()), "{:?}", reader.paths().await);
        }
        fake.change(|files| files.remove(stays));
        reader.read().await.unwrap();
        assert!(!has_it(&reader.paths().await));
    }
}

/// The folder keeps its tag as it moves, and something in it changed before.
#[tokio::test]
async fn a_folder_moved_with_its_old_tag_is_listed_where_it_is() {
    let fake = filled().await;
    let mut reader = Reader::of(&fake).await;
    fake.change(|files| {
        files.file("a/deep/new", "n");
        files.rename("a/deep", "b/deep");
    });
    reader.read().await.unwrap();
    assert_eq!(reader.paths().await, ["a", "b", "b/deep", "b/deep/new", "b/deep/one", "b/two", "three"]);
}

/// The folder is asked for at its old path on the page that finds it missing from its old parent,
/// and found where it is only on a later page: it is listed there in the same read.
#[tokio::test]
async fn a_folder_moved_before_it_was_listed_is_listed_where_it_is_found_later() {
    let fake = FakeNextcloud::start().await;
    fake.change(|files| {
        files.folder("a");
        files.folder("a/sub");
        files.file("a/sub/g", "g");
        files.folder("b");
        files.folder("b/deep");
        files.refuse_to_list(Some("b"));
    });
    let mut reader = Reader::new(&fake).await;
    // A first read that ends, as with a restart, once `a` and the refused `b` were asked for:
    // `a/sub` is known and not listed, `b/deep` is not known.
    let (listing, mut from) = reader.begin().await;
    while !reader.paths().await.contains(&"a/sub".to_owned()) {
        let ChangePageEnd::NextPage(next) = reader.read_page(listing, &from).await.unwrap().end else { panic!("it ended before `a` was listed") };
        from = ChangeFeedFrom::Cursor(next);
    }
    assert_eq!(reader.paths().await, ["a", "a/sub", "b"]);
    fake.change(|files| {
        files.refuse_to_list(None);
        files.rename("a/sub", "b/deep/sub");
    });
    reader.start_again();
    reader.read().await.unwrap();
    assert_eq!(reader.paths().await, ["a", "b", "b/deep", "b/deep/sub", "b/deep/sub/g"]);
}

/// A file is moved out of a folder that is then deleted, into one the server does not list now: the
/// folder is gone, and the file is told where it is, not taken away with the folder.
#[tokio::test]
async fn an_item_moved_out_of_a_folder_that_is_gone_into_one_not_read_stays() {
    for is_full in [false, true] {
        let fake = filled().await;
        let mut reader = Reader::of(&fake).await;
        let (one, deep) = (fake.id("a/deep/one"), fake.id("a/deep"));
        fake.change(|files| {
            files.rename("a/deep/one", "b/one");
            files.remove("a/deep");
            files.refuse_to_list(Some("b"));
        });
        if is_full {
            reader.cursor = None;
        }
        let pages = reader.read().await.unwrap();
        if !is_full {
            assert_eq!(gone(&pages), [deep.as_str()]);
        }
        assert!(reader.items().await.contains_key(&one), "{is_full}: {:?}", reader.paths().await);
        assert_eq!(reader.paths().await, ["a", "b", "b/one", "b/two", "three"], "{is_full}");
    }
}

#[tokio::test]
async fn many_items_gone_at_once_are_each_looked_for() {
    const MANY: usize = 2 * IDS_PER_SEARCH + 10;
    let fake = filled().await;
    fake.change(|files| files.fill((0..MANY).map(|at| (format!("b/many {at}"), Some(b"x".to_vec())))));
    fake.change(|files| files.file("b/many 0", "touches b"));
    let mut reader = Reader::of(&fake).await;
    fake.change(|files| {
        for at in 0..MANY {
            files.remove(&format!("b/many {at}"));
        }
        files.hide(Some("b/two"));
    });
    fake.requests().await;
    assert_eq!(gone(&reader.read().await.unwrap()).len(), MANY);
    assert_eq!(fake.requests().await.iter().filter(|request| request.starts_with("SEARCH")).count(), 3);
    assert_eq!(reader.paths().await, ["a", "a/deep", "a/deep/one", "b", "b/two", "three"]);
}

/// As with another person's files at the address, or a server made anew.
#[tokio::test]
async fn a_root_of_another_id_fails_the_read() {
    let fake = filled().await;
    let mut reader = Reader::of(&fake).await;
    let before = reader.paths().await;
    fake.change(|files| {
        files.remove("");
        for path in before.iter().filter(|path| files.has(path)).cloned().collect::<Vec<_>>() {
            files.remove(&path);
        }
        files.folder("");
    });
    assert!(reader.read().await.is_err());
    assert_eq!(reader.paths().await, before);
}

/// What the process holds in memory now, in MiB.
fn memory() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    status.lines().find_map(|line| line.strip_prefix("VmRSS:")).unwrap().trim().trim_end_matches(" kB").parse::<u64>().unwrap() / 1024
}

/// A reading of a large drive, measured; not a test of what is right:
/// `cargo test --release -p k1drive-nextcloud -- --ignored --nocapture a_large_drive`.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "measures"]
async fn a_large_drive_is_measured() {
    let fake = FakeNextcloud::start().await;
    // 10,000 folders three deep with 18 files each, and one with 20,000 files.
    fake.change(|files| {
        files.fill((0..10).flat_map(|a| {
            let top = [(format!("area {a}"), None)].into_iter();
            top.chain((0..10).flat_map(move |b| {
                let middle = [(format!("area {a}/project {b}"), None)].into_iter();
                middle.chain((0..99).flat_map(move |c| {
                    let folder = format!("area {a}/project {b}/folder {c}");
                    let inside = folder.clone();
                    [(folder, None)].into_iter().chain((0..18).map(move |d| (format!("{inside}/document {d}.txt"), Some(b"text".to_vec()))))
                }))
            }))
        }));
        files.fill([("many".to_owned(), None)].into_iter().chain((0..20_000).map(|at| (format!("many/picture {at}.jpg"), Some(b"text".to_vec())))));
    });
    let mut reader = Reader::new(&fake).await;
    let before = memory();
    for what in ["the full reading", "nothing changed", "one file changed", "after a restart"] {
        if what == "one file changed" {
            fake.change(|files| files.file("area 3/project 4/folder 5/document 6.txt", "changed"));
        }
        if what == "after a restart" {
            reader.start_again();
        }
        let began = std::time::Instant::now();
        let read = reader.read().await.unwrap();
        let (pages, changes, largest) = (read.len(), told(&read).len(), read.iter().map(|page| page.changes.len()).max().unwrap());
        let took = began.elapsed();
        println!("{what}: {took:?}, {} requests, {pages} pages, {changes} changes, {largest} in the largest page; memory {} MiB, {before} before", fake.requests().await.len(), memory());
    }
}

#[tokio::test]
async fn a_server_put_back_from_a_backup_fails_every_read() {
    let fake = FakeNextcloud::start().await;
    fake.change(|files| files.file("a.txt", "a"));
    let mut reader = Reader::of(&fake).await;
    fake.change(|files| {
        files.remove("a.txt");
        files.say_restored("after the backup");
    });
    for _ in 0..2 {
        assert_eq!(reader.read().await.unwrap_err(), CloudError::ServerRestored);
        reader.start_again();
    }
    reader.cursor = None;
    assert_eq!(reader.read().await.unwrap_err(), CloudError::ServerRestored, "a full listing too");
}

#[tokio::test]
async fn a_server_put_back_while_it_is_read_makes_nothing_gone() {
    let fake = FakeNextcloud::start().await;
    fake.change(|files| {
        files.folder("d");
        files.file("d/a.txt", "a");
    });
    let mut reader = Reader::of(&fake).await;
    fake.change(|files| files.file("d/b.txt", "b"));
    let mut is_restored = false;
    fake.on_request(move |files, method, path| {
        if method == "PROPFIND" && path == "d" && !std::mem::replace(&mut is_restored, true) {
            files.remove("d/a.txt");
            files.say_restored("after the backup");
        }
    });
    assert_eq!(reader.read().await.unwrap_err(), CloudError::ServerRestored);
    let rows = reader.store.call(|store| store.item_store().list_items()).await.unwrap();
    assert!(rows.iter().any(|row| row.cloud.as_ref().and_then(|cloud| cloud.place.as_ref()).is_some_and(|place| place.name == "a.txt")), "it is not gone");
}

/// A busy server that refuses a request now and then: the answers beside it are kept, and the
/// folder is asked for again.
#[tokio::test]
async fn a_request_that_fails_loses_no_answer_beside_it() {
    const FOLDERS: usize = 100;
    let fake = FakeNextcloud::start().await;
    fake.change(|files| files.fill((0..FOLDERS).map(|number| (format!("d{number:03}"), None))));
    let mut number = 0;
    fake.on_request(move |files, _, path| {
        number += 1;
        files.fail_with((!path.is_empty() && number % 10 == 0).then(|| ResponseTemplate::new(503)));
    });
    let mut reader = Reader::of(&fake).await;
    let asked = fake.change(|files| files.count("LIST", ""));
    assert!((FOLDERS + 1..FOLDERS * 5 / 4).contains(&asked), "{asked} listings of {FOLDERS} folders");
    fake.on_request(|files, _, _| files.fail_with(None));
    reader.read().await.unwrap();
    assert_eq!(reader.paths().await.len(), FOLDERS);
    let unlisted = reader.known.list_unlisted(LeftOut::default(), 10).await.unwrap();
    assert_eq!(unlisted, []);
}

/// As one on another storage that is down. It keeps what it had, and is asked for again at the next
/// read.
#[tokio::test]
async fn a_folder_that_cannot_be_read_stops_nothing_else() {
    for is_full in [false, true] {
        let fake = filled().await;
        let mut reader = Reader::of(&fake).await;
        if is_full {
            reader.cursor = None;
        }
        fake.change(|files| {
            files.remove("a/deep/one");
            files.file("b/new", "n");
        });
        fake.on_request(|files, _, path| files.fail_with((path == "a/deep").then(|| ResponseTemplate::new(503))));
        for _ in 0..2 {
            let before = fake.change(|files| files.count("LIST", "a/deep"));
            reader.read().await.unwrap();
            assert_eq!(reader.paths().await, ["a", "a/deep", "a/deep/one", "b", "b/new", "b/two", "three"]);
            let asked = fake.change(|files| files.count("LIST", "a/deep")) - before;
            assert!((1..=2).contains(&asked), "{asked}");
            reader.start_again();
        }
        fake.on_request(|files, _, _| files.fail_with(None));
        reader.read().await.unwrap();
        assert_eq!(reader.paths().await, ["a", "a/deep", "b", "b/new", "b/two", "three"]);
    }
}

#[tokio::test]
async fn a_server_that_asks_to_wait_is_asked_nothing_until_then() {
    const FOLDERS: usize = 60;
    let fake = FakeNextcloud::start().await;
    fake.change(|files| files.fill((0..FOLDERS).map(|number| (format!("d{number:03}"), None))));
    let mut number = 0;
    fake.on_request(move |files, _, _| {
        number += 1;
        files.fail_with((number > 20).then(|| ResponseTemplate::new(429).insert_header("retry-after", "2")));
    });
    let reader = Reader::new(&fake).await;
    let (listing, mut from) = reader.begin().await;
    let error = loop {
        match reader.read_page(listing, &from).await {
            Ok(ChangePage { end: ChangePageEnd::NextPage(next), .. }) => from = ChangeFeedFrom::Cursor(next),
            Ok(_) => panic!("it ended"),
            Err(error) => break error,
        }
    };
    assert!(matches!(error, CloudError::Throttled { .. }), "{error:?}");
    let asked_for = fake.requests().await.len();
    assert!(matches!(reader.read_page(listing, &from).await, Err(CloudError::Throttled { retry_after: Some(_) })));
    assert_eq!(fake.requests().await, Vec::<String>::new(), "nothing after {asked_for} requests");
    tokio::time::sleep(std::time::Duration::from_millis(2100)).await;
    fake.on_request(|files, _, _| files.fail_with(None));
    let before = fake.change(|files| files.count("LIST", ""));
    while let ChangePageEnd::NextPage(next) = reader.read_page(listing, &from).await.unwrap().end {
        from = ChangeFeedFrom::Cursor(next);
    }
    let again = fake.change(|files| files.count("LIST", "")) - before;
    assert!(again < FOLDERS, "{again}: what was listed before the wait is not listed again");
    assert_eq!(reader.paths().await.len(), FOLDERS);
}

#[tokio::test]
async fn nothing_older_is_told_of_a_server_put_back_while_it_is_read() {
    let fake = FakeNextcloud::start().await;
    fake.change(|files| {
        files.folder("d");
        files.file("d/a.txt", "the newest");
    });
    let mut reader = Reader::of(&fake).await;
    let before = reader.items().await;
    fake.change(|files| files.file("d/b.txt", "b"));
    let mut is_restored = false;
    fake.on_request(move |files, method, path| {
        if method == "PROPFIND" && path == "d" && !std::mem::replace(&mut is_restored, true) {
            files.file("d/a.txt", "of the backup");
            files.say_restored("after the backup");
        }
    });
    assert_eq!(reader.read().await.unwrap_err(), CloudError::ServerRestored);
    let id = fake.id("d/a.txt");
    assert_eq!(reader.items().await[&id].cloud, before[&id].cloud, "the copy here would go for the older one");
}

#[tokio::test]
async fn an_answer_that_does_not_say_where_an_item_is_makes_nothing_gone() {
    let fake = filled().await;
    let mut reader = Reader::of(&fake).await;
    fake.change(|files| {
        files.hide(Some("b/two"));
        files.file("b/new", "n");
    });
    for said in ["<d:error/>", "<response/>", r#"<d:response><d:href>/elsewhere</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype><d:getetag>"e"</d:getetag><oc:fileid>ID</oc:fileid></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>"#] {
        let said = said.replace("ID", &fake.id("b/two"));
        let answer = ResponseTemplate::new(207).set_body_string(format!(r#"<d:multistatus xmlns:d="DAV:" xmlns:oc="http://owncloud.org/ns">{said}</d:multistatus>"#));
        fake.on_request(move |files, method, _| files.fail_with((method == "SEARCH").then(|| answer.clone())));
        assert!(matches!(reader.read().await, Err(CloudError::Transient(_))), "{said}");
        assert!(reader.paths().await.contains(&"b/two".to_owned()), "{said}");
    }
}

/// The end of a full listing takes what it did not see for gone: an item the server has, and that
/// could not be read where it is said to be, is not among them.
#[tokio::test]
async fn an_item_found_by_its_id_and_not_read_stays_in_a_full_listing() {
    let fake = filled().await;
    let mut reader = Reader::of(&fake).await;
    let before = reader.paths().await;
    for hidden in ["b/two", "a/deep"] {
        fake.change(|files| files.hide(Some(hidden)));
        fake.on_request(move |files, method, path| files.fail_with((method == "PROPFIND" && path == hidden).then(|| ResponseTemplate::new(404))));
        reader.cursor = None;
        reader.read().await.unwrap();
        assert_eq!(reader.paths().await, before, "{hidden}");
    }
    // It is asked about again, and told once it is gone.
    fake.on_request(|files, _, _| files.fail_with(None));
    fake.change(|files| {
        files.hide(None);
        files.remove("b/two");
    });
    reader.read().await.unwrap();
    assert!(!reader.paths().await.contains(&"b/two".to_owned()));
}

#[tokio::test]
async fn finding_a_folder_by_id_preserves_its_unlisted_children() {
    let fake = filled().await;
    let mut reader = Reader::of(&fake).await;
    let before = reader.paths().await;
    fake.change(|files| files.hide(Some("a")));
    reader.cursor = None;
    reader.read().await.unwrap();
    assert_eq!(reader.paths().await, before);
    fake.change(|files| {
        files.hide(None);
        files.remove("a/deep/one");
    });
    reader.read().await.unwrap();
    assert!(!reader.paths().await.contains(&"a/deep/one".to_owned()));
}

#[tokio::test]
async fn an_old_folder_answer_cannot_lift_the_restore_hold() {
    let fake = filled().await;
    let mut reader = Reader::of(&fake).await;
    let delayed = reader.client.read_entry("a").await.unwrap();
    fake.change(|files| files.say_restored("another"));
    let restored = reader.client.read_entry("b").await.unwrap();
    assert_eq!(check_state_of(&reader.client, &*reader.known, &restored).await, Err(CloudError::ServerRestored));
    assert_eq!(check_state_of(&reader.client, &*reader.known, &delayed).await, Err(CloudError::ServerRestored));
    reader.start_again();
    assert_eq!(reader.read().await.unwrap_err(), CloudError::ServerRestored);
    fake.change(|files| files.say_restored(""));
    reader.read().await.unwrap();
    check_state_of(&reader.client, &*reader.known, &delayed).await.unwrap();
}

#[tokio::test]
async fn a_root_that_changed_during_search_requires_another_pass_before_removal() {
    let fake = filled().await;
    let mut reader = Reader::of(&fake).await;
    fake.change(|files| files.remove("three"));
    fake.on_request(|files, method, _| {
        if method == "SEARCH" {
            files.file("concurrent", "new");
        }
    });
    assert!(matches!(reader.read().await, Err(CloudError::Transient(_))));
    assert!(reader.paths().await.contains(&"three".to_owned()));
    fake.on_request(|_, _, _| {});
    reader.start_again();
    reader.read().await.unwrap();
    let paths = reader.paths().await;
    assert!(!paths.contains(&"three".to_owned()) && paths.contains(&"concurrent".to_owned()));
}
