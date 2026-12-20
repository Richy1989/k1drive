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
                    CloudChange::Listed { .. } => {}
                    CloudChange::Unread(_) => {
                        let mut below = vec![id];
                        while let Some(folder) = below.pop() {
                            let inside = self.items.iter().filter(|(_, state)| state.parent.as_ref().is_some_and(|parent| parent.item_id.as_str() == folder)).map(|(id, _)| id.clone());
                            below.extend(inside.filter(|id| seen.insert(id.clone())));
                        }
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
            CloudChange::Listed { .. } => continue,
            CloudChange::Removed(id) | CloudChange::Unread(id) => panic!("{id:?} is said to be gone or unread"),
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
        assert!(pages.iter().flat_map(|page| &page.changes).all(|change| !matches!(change, CloudChange::Removed(_))));
    }
    assert_eq!(reader.paths(), ["a", "a/deep", "a/deep/one", "a/new", "a/two", "b", "busy", "three"]);
    let mut other = Reader { feed: ChangeFeed::default(), client: fake.client(), items: BTreeMap::new(), cursor: None };
    assert!(matches!(other.read().await, Err(CloudError::Transient(_))));
    fake.on_request(|_, _, _| {});
    reader.read().await.unwrap();
    assert_eq!(reader.paths(), ["a", "a/deep", "a/deep/one", "a/new", "a/two", "b", "busy"]);
    assert!(reader.items.contains_key(&moved));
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
    assert_eq!(reader.paths(), ["a", "a/deep", "a/deep/one", "b", "b/new", "b/two"]);
    fake.change(|files| files.rename("b", "c"));
    reader.read().await.unwrap();
    assert_eq!(reader.paths(), ["a", "a/deep", "a/deep/one", "c", "c/new", "c/two"]);
    fake.change(|files| files.refuse_to_list(None));
    reader.read().await.unwrap();
    assert_eq!(reader.paths(), ["a", "a/deep", "a/new", "c", "c/new", "c/two"]);
    // Refused, and then deleted.
    fake.change(|files| {
        files.refuse_to_list(Some("a"));
        files.file("a/other", "n");
    });
    reader.read().await.unwrap();
    fake.change(|files| files.remove("a"));
    reader.read().await.unwrap();
    assert_eq!(reader.paths(), ["c", "c/new", "c/two"]);
}

/// A drive whose root is refused is not one with nothing in it.
#[tokio::test]
async fn a_refused_root_fails_the_read() {
    let fake = filled().await;
    let mut reader = Reader::of(&fake).await;
    let before = reader.paths();
    fake.change(|files| {
        files.refuse_to_list(Some(""));
        files.file("new", "n");
    });
    assert!(matches!(reader.read().await, Err(CloudError::Forbidden)));
    reader.feed = ChangeFeed::default();
    reader.cursor = None;
    assert!(matches!(reader.read().await, Err(CloudError::Forbidden)));
    assert_eq!(reader.paths(), before);
}

/// After a restart nothing is known of what was in the folder: it is unread, not gone, and what
/// went from it meanwhile is found when it can be listed.
#[tokio::test]
async fn a_folder_refused_in_a_full_listing_is_unread_until_it_can_be_listed() {
    let fake = filled().await;
    let mut reader = Reader::of(&fake).await;
    fake.change(|files| {
        files.refuse_to_list(Some("a"));
        files.remove("a/deep/one");
        files.remove("three");
    });
    reader.feed = ChangeFeed::default();
    assert!(matches!(reader.read().await, Err(CloudError::ChangeFeedExpired)));
    reader.cursor = None;
    reader.read().await.unwrap();
    assert_eq!(reader.paths(), ["a", "a/deep", "a/deep/one", "b", "b/two"]);
    fake.change(|files| files.file("b/new", "n"));
    reader.read().await.unwrap();
    assert_eq!(reader.paths(), ["a", "a/deep", "a/deep/one", "b", "b/new", "b/two"]);
    fake.change(|files| files.refuse_to_list(None));
    assert!(matches!(reader.read().await, Err(CloudError::ChangeFeedExpired)));
    reader.cursor = None;
    reader.read().await.unwrap();
    assert_eq!(reader.paths(), ["a", "a/deep", "b", "b/new", "b/two"]);
}

/// A removal of a folder is held to this: it would take what nobody here has seen.
#[tokio::test]
async fn a_folder_is_not_known_whole_while_one_below_it_is_refused() {
    let fake = filled().await;
    let mut reader = Reader::of(&fake).await;
    let (a, deep, b) = (fake.id("a"), fake.id("a/deep"), fake.id("b"));
    assert!(reader.feed.listed_tag_of(&a).is_some());
    fake.change(|files| {
        files.refuse_to_list(Some("a/deep"));
        files.file("a/deep/new", "n");
    });
    reader.read().await.unwrap();
    assert_eq!((reader.feed.listed_tag_of(&a), reader.feed.listed_tag_of(&deep)), (None, None));
    assert!(reader.feed.listed_tag_of(&b).is_some());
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
    let (feed, client, drive) = (ChangeFeed::default(), fake.client(), DriveId::new("d/me").unwrap());
    let before = memory();
    let mut from = ChangeFeedFrom::Beginning;
    for what in ["the full reading", "nothing changed", "one file changed"] {
        if what == "one file changed" {
            fake.change(|files| files.file("area 3/project 4/folder 5/document 6.txt", "changed"));
        }
        let (began, mut pages, mut changes, mut largest, mut slowest) = (std::time::Instant::now(), 0, 0, 0, std::time::Duration::ZERO);
        loop {
            let asked = std::time::Instant::now();
            let page = feed.read(&client, &drive, &from).await.unwrap();
            (pages, changes, largest, slowest) = (pages + 1, changes + page.changes.len(), largest.max(page.changes.len()), slowest.max(asked.elapsed()));
            match page.end {
                ChangePageEnd::NextPage(next) => from = ChangeFeedFrom::Cursor(next),
                ChangePageEnd::UpToDate(next) => {
                    from = ChangeFeedFrom::Cursor(next);
                    break;
                }
            }
        }
        let took = began.elapsed();
        println!("{what}: {took:?}, {} requests, {pages} pages, {changes} changes, {largest} in the largest page, the slowest page {slowest:?}; memory {} MiB, {before} before", fake.requests().await.len(), memory());
    }
}
