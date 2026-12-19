use std::collections::BTreeMap;

use k1drive_cloud::CloudItemState;
use wiremock::ResponseTemplate;

use super::*;
use crate::fake_nextcloud::FakeNextcloud;

/// The feed's reader, with the items it was told of: what the store would hold.
struct Reader {
    feed: ChangeFeed,
    client: WebDavClient,
    items: BTreeMap<String, CloudItemState>,
    cursor: Option<ChangeCursor>,
}

impl Reader {
    async fn of(fake: &FakeNextcloud) -> Self {
        let mut reader = Self { feed: ChangeFeed::default(), client: fake.client(), items: BTreeMap::new(), cursor: None };
        reader.read().await.unwrap();
        reader
    }

    async fn page(&self, from: &ChangeFeedFrom) -> Result<ChangePage, CloudError> {
        self.feed.read(&self.client, &DriveId::new("d/me").unwrap(), from).await
    }

    /// One whole read, from the beginning or from the last cursor; the pages it took. As the
    /// store does, a full read takes what it was not told of for gone, and the cursor is kept only
    /// at the end.
    async fn read(&mut self) -> Result<Vec<ChangePage>, CloudError> {
        let is_full = self.cursor.is_none();
        let mut from = self.cursor.clone().map_or(ChangeFeedFrom::Beginning, ChangeFeedFrom::Cursor);
        let (mut pages, mut seen) = (Vec::new(), BTreeSet::new());
        loop {
            let page = self.page(&from).await?;
            for change in &page.changes {
                let id = change.item_id().as_str().to_owned();
                match change {
                    CloudChange::Root(state) | CloudChange::Present(state) => {
                        seen.insert(id.clone());
                        self.items.insert(id, state.clone());
                    }
                    CloudChange::Removed(_) => {
                        self.items.remove(&id);
                    }
                }
            }
            pages.push(page.clone());
            match page.end {
                ChangePageEnd::NextPage(next) => from = ChangeFeedFrom::Cursor(next),
                ChangePageEnd::UpToDate(next) => {
                    self.cursor = Some(next);
                    if is_full {
                        self.items.retain(|id, _| seen.contains(id));
                    }
                    return Ok(pages);
                }
            }
        }
    }

    /// The path of every item told of but the root, by the parents and names it was told with.
    fn paths(&self) -> Vec<String> {
        let path = |state: &CloudItemState| {
            let (mut path, mut at) = (state.name.clone(), state);
            loop {
                at = &self.items[at.parent.as_ref().unwrap().item_id.as_str()];
                if at.parent.is_none() {
                    return path;
                }
                path = format!("{}/{path}", at.name);
            }
        };
        let mut paths: Vec<String> = self.items.values().filter(|state| state.parent.is_some()).map(path).collect();
        paths.sort();
        paths
    }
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
    let mut reader = Reader { feed: ChangeFeed::default(), client: fake.client(), items: BTreeMap::new(), cursor: None };
    let pages = reader.read().await.unwrap();
    assert_eq!(reader.paths(), ["a", "a/deep", "a/deep/one", "b", "b/two", "three"]);
    let mut told = BTreeSet::new();
    for change in pages.iter().flat_map(|page| &page.changes) {
        match change {
            CloudChange::Present(state) => assert!(told.contains(state.parent.as_ref().unwrap().item_id.as_str()), "{}", state.name),
            CloudChange::Root(state) => assert!(state.parent.is_none()),
            CloudChange::Removed(id) => panic!("{id:?} is said to be gone"),
        }
        told.insert(change.item_id().as_str().to_owned());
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
    let told: Vec<&str> = pages.iter().flat_map(|page| &page.changes).map(|change| change.item_id().as_str()).collect();
    assert_eq!(told, [fake.id("a/deep/one")]);
    assert_eq!(reader.items[&fake.id("a/deep/one")].content.as_ref().unwrap().size, 7);
    assert!(!fake.requests().await.contains(&"PROPFIND b".to_owned()));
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
        assert!(pages.iter().flat_map(|page| &page.changes).all(|change| !matches!(change, CloudChange::Removed(_))));
        assert_eq!(fake.id(to), id);
        assert!(reader.paths().contains(&format!("{to}/one")), "{:?}", reader.paths());
        assert!(!reader.paths().contains(&from.to_owned()));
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
    assert_eq!(reader.paths(), ["a", "a/two", "b", "b/deep", "b/deep/one", "three"]);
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
    assert_eq!(reader.paths(), ["a", "a/deep", "a/deep/one", "b", "b/two", "three"]);
}

#[tokio::test]
async fn an_item_deleted_is_gone_with_all_that_was_in_it() {
    let fake = filled().await;
    let mut reader = Reader::of(&fake).await;
    let ids = [fake.id("a/deep/one"), fake.id("a/deep"), fake.id("a")];
    fake.change(|files| files.remove("a"));
    let pages = reader.read().await.unwrap();
    let gone: Vec<&str> = pages.iter().flat_map(|page| &page.changes).map(|change| change.item_id().as_str()).collect();
    assert_eq!(gone, ids);
    assert_eq!(reader.paths(), ["b", "b/two", "three"]);
}

#[tokio::test]
async fn a_server_that_fails_makes_nothing_gone() {
    let fake = filled().await;
    let mut reader = Reader::of(&fake).await;
    let before = reader.paths();
    fake.change(|files| files.file("b/new", "n"));
    let empty = r#"<?xml version="1.0"?><d:multistatus xmlns:d="DAV:"/>"#;
    for failing in [ResponseTemplate::new(503), ResponseTemplate::new(404), ResponseTemplate::new(403), ResponseTemplate::new(200), ResponseTemplate::new(207).set_body_string(empty)] {
        fake.change(|files| files.fail_with(Some(failing)));
        assert!(reader.read().await.is_err());
        assert_eq!(reader.paths(), before);
    }
    fake.change(|files| files.fail_with(None));
    reader.read().await.unwrap();
    assert_eq!(reader.paths(), ["a", "a/deep", "a/deep/one", "b", "b/new", "b/two", "three"]);
}

#[tokio::test]
async fn a_read_of_changes_cut_short_is_told_again_from_where_it_began() {
    let fake = filled().await;
    let reader = Reader::of(&fake).await;
    let began = ChangeFeedFrom::Cursor(reader.cursor.clone().unwrap());
    let (one, two) = (fake.id("a/deep/one"), fake.id("b/two"));
    fake.change(|files| {
        files.file("a/deep/one", "changed");
        files.remove("b/two");
        files.file("b/new", "n");
    });
    let new = fake.id("b/new");
    // However many pages were read and never written, the read from the same place tells it all.
    for pages_lost in 0..6 {
        let mut from = began.clone();
        for _ in 0..pages_lost {
            match reader.page(&from).await.unwrap().end {
                ChangePageEnd::NextPage(next) => from = ChangeFeedFrom::Cursor(next),
                ChangePageEnd::UpToDate(_) => break,
            }
        }
        // What was told before may be old by now: it is read again.
        let content = "x".repeat(pages_lost + 1);
        fake.change(|files| files.file("a/deep/one", &content));
        let (mut from, mut told) = (began.clone(), BTreeMap::new());
        loop {
            let page = reader.page(&from).await.unwrap();
            told.extend(page.changes.into_iter().map(|change| (change.item_id().as_str().to_owned(), change)));
            match page.end {
                ChangePageEnd::NextPage(next) => from = ChangeFeedFrom::Cursor(next),
                ChangePageEnd::UpToDate(_) => break,
            }
        }
        assert!(matches!(&told[&one], CloudChange::Present(state) if state.content.as_ref().unwrap().size == content.len() as u64), "{pages_lost}");
        assert!(matches!(told[&new], CloudChange::Present(_)), "{pages_lost}");
        assert!(matches!(told[&two], CloudChange::Removed(_)), "{pages_lost}");
    }
}

#[tokio::test]
async fn a_cursor_of_another_listing_is_expired() {
    let fake = filled().await;
    let (one, other) = (Reader::of(&fake).await, Reader::of(&fake).await);
    let fresh = Reader { feed: ChangeFeed::default(), client: fake.client(), items: BTreeMap::new(), cursor: None };
    let cursor = ChangeFeedFrom::Cursor(one.cursor.clone().unwrap());
    for reader in [&other, &fresh] {
        assert!(matches!(reader.page(&cursor).await, Err(CloudError::ChangeFeedExpired)));
    }
    for text in ["", "x", ":1"] {
        assert!(matches!(one.page(&ChangeFeedFrom::Cursor(ChangeCursor::new(text))).await, Err(CloudError::ChangeFeedExpired)));
    }
    assert!(one.page(&cursor).await.is_ok());
}
