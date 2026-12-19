//! The listing cycle over the fixture's store and the tests' fake OneDrive: no mount, and
//! nothing of the folder but its rows.

use std::sync::Arc;
use std::time::Duration;

use k1drive_tree::{ChangeCursor, ConfirmedCloudVersion, FullListingCause, Item, ItemPlace, ItemVersion, Placement, SkipReason, Store, TreeStore};
use serde_json::{json, Value};
use wiremock::matchers::{method, path};
use wiremock::{Mock, ResponseTemplate};

use super::*;
use crate::mount::item_fixture::{ItemFixture, DRIVE_ID};
use crate::status::snapshot::SyncSnapshot;
use crate::fake_onedrive::FakeGraph;

/// A cycle over the fixture's store and a fake OneDrive whose drive is the store's.
pub(in crate::listing) struct ListedFolder {
    pub(in crate::listing) fixture: ItemFixture,
    pub(in crate::listing) graph: FakeGraph,
    pub(in crate::listing) state: SyncStateHandle,
    pub(in crate::listing) cycle: Arc<ListingCycle>,
    /// How many of the requests so far a test has put behind it ([`ListedFolder::forget_requests`]).
    forgotten_request_count: std::sync::atomic::AtomicUsize,
}

pub(in crate::listing) fn make_cycle(store: &Store, graph: &FakeGraph, sync_plan_wake: &Arc<SyncPlanWake>, state: &SyncStateHandle) -> Arc<ListingCycle> {
    ListingCycle::new(ListingCycleSetup {
        drives: CloudDrives::new(graph.drive()),
        shortcut_states: Arc::new(ShortcutStates::new(Arc::new(crate::clock::unix_now))),
        store: store.clone(),
        sync_plan_wake: Arc::clone(sync_plan_wake),
        state: state.clone(),
        drive_record: None,
        neighbours: None,
        report: Report::nowhere(),
        after_listing: None,
    })
}

impl ListedFolder {
    /// The fixture as it is made — its root listed, the change cursor the fake's — and a
    /// fake OneDrive that got, after that link, the files `a.txt` and `b.txt` and the
    /// directory `docs` with `docs/c.txt`: the rows do not have them yet.
    pub(in crate::listing) async fn start() -> Self {
        let fixture = ItemFixture::new();
        let graph = fixture.start_fake_onedrive().await;
        graph.with(|cloud| {
            cloud.add_file("a.txt", "R", "a.txt", b"a");
            cloud.add_file("b.txt", "R", "b.txt", b"b");
            cloud.add(crate::fake_onedrive::FakeItem { id: "docs".into(), parent: Some("R".into()), name: "docs".into(), folder: true, content: Vec::new(), hash: None, size: 0, item_tag: "e-docs".into(), content_tag: "c-docs".into(), mtime: 0 });
            cloud.add_file("docs!c.txt", "docs", "c.txt", b"c");
        });
        Self::over(fixture, graph)
    }

    /// The same four items, listed into the rows before the fake OneDrive began: the rows
    /// and the cloud agree, and the store's change cursor says nothing changed.
    async fn start_listed() -> Self {
        let fixture = ItemFixture::new();
        fixture.list_cloud_file("a.txt", b"a");
        fixture.list_cloud_file("b.txt", b"b");
        fixture.list_cloud_directory("docs");
        fixture.list_cloud_file("docs/c.txt", b"c");
        let graph = fixture.start_fake_onedrive().await;
        Self::over(fixture, graph)
    }

    fn over(fixture: ItemFixture, graph: FakeGraph) -> Self {
        let state = SyncStateHandle::new(SyncSnapshot::default());
        let cycle = make_cycle(&fixture.store, &graph, &fixture.sync_plan_wake, &state);
        ListedFolder { fixture, graph, state, cycle, forgotten_request_count: std::sync::atomic::AtomicUsize::new(0) }
    }

    async fn run(&self) -> Result<ListingCycleReport, CycleError> {
        self.cycle.run(&CancellationToken::new()).await
    }

    /// The next requests for a page answer `pages` in turn: each the items of the drive
    /// named, the root first; each but the last with a next link `…/delta/page-N` (N from
    /// 2), the last with the fake's change cursor.
    fn script_pages(&self, pages: &[&[&str]]) {
        for (index, page) in pages.iter().enumerate() {
            self.script_page(page, (index + 1 < pages.len()).then(|| index + 2));
        }
    }

    /// The next request for a page that no earlier script answers is answered with
    /// [`page_answer`](Self::page_answer).
    fn script_page(&self, items: &[&str], next: Option<usize>) {
        let answer = self.page_answer(items, next);
        self.graph.with(|cloud| cloud.script("GET", "root/delta", answer, 1));
    }

    /// A page of the items named as the drive has them; `next`: the number of the page
    /// its next link names, or `None` for the change cursor.
    fn page_answer(&self, items: &[&str], next: Option<usize>) -> ResponseTemplate {
        let whole = self.graph.with(|cloud| cloud.delta_body());
        let value = self.page_items(items);
        ResponseTemplate::new(200).set_body_json(match next {
            Some(page) => json!({ "value": value, "@odata.nextLink": self.page_link(page) }),
            None => json!({ "value": value, "@odata.deltaLink": whole["@odata.deltaLink"] }),
        })
    }

    /// The items named, as the drive has them now and a page would say them.
    fn page_items(&self, items: &[&str]) -> Vec<Value> {
        let whole = self.graph.with(|cloud| cloud.delta_body());
        items.iter().map(|id| whole["value"].as_array().expect("items").iter().find(|item| item["id"] == *id).unwrap_or_else(|| panic!("the drive has no {id}")).clone()).collect()
    }

    /// The items named as the drive has them now, as the cycle places them in the folder:
    /// read through the drive, and the requests that read them put behind.
    async fn page_changes(&self, items: &[&str]) -> Vec<CloudChange> {
        let drive = self.graph.drive();
        let mut changes = Vec::new();
        for id in items {
            changes.push(place_in_folder(CloudChange::Present(drive.read_item(&CloudItemId::new(*id)).await.expect("the item"))));
        }
        self.forget_requests().await;
        changes
    }

    /// The rows say the cloud has `ghost.txt`, which it does not have.
    fn list_ghost(&self) {
        self.fixture.list_cloud_file("ghost.txt", b"ghost");
        assert_eq!(self.listed_name("ghost.txt").as_deref(), Some("ghost.txt"));
    }

    fn page_link(&self, page: usize) -> String {
        format!("{}/me/drive/root/delta/page-{page}", self.graph.server.uri())
    }

    /// Every request for a page or an item since the last
    /// [`forget_requests`](Self::forget_requests), in order: the path below `me/drive/`,
    /// with the query's token where there is one.
    async fn requests(&self) -> Vec<String> {
        let forgotten = self.forgotten_request_count.load(std::sync::atomic::Ordering::SeqCst);
        self.every_request().await.split_off(forgotten)
    }

    async fn every_request(&self) -> Vec<String> {
        let received = self.graph.server.received_requests().await.expect("the requests");
        received
            .iter()
            .filter_map(|request| {
                let below = request.url.path().strip_prefix("/me/drive/")?.to_owned();
                Some(match request.url.query_pairs().find(|(key, _)| key == "token") {
                    Some((_, token)) => format!("{below}?{token}"),
                    None => below,
                })
            })
            .collect()
    }

    async fn forget_requests(&self) {
        self.forgotten_request_count.store(self.every_request().await.len(), std::sync::atomic::Ordering::SeqCst);
    }

    pub(in crate::listing) fn item(&self, cloud_id: &str) -> Option<Item> {
        let cloud_id = cloud_id.to_owned();
        self.fixture.list_items().into_iter().find(|item| item.cloud_item.as_ref().is_some_and(|reference| reference.item_id.as_str() == cloud_id))
    }

    /// The name the cloud has the item under, as the rows say; `None` when the rows say
    /// the cloud does not have it.
    fn listed_name(&self, cloud_id: &str) -> Option<String> {
        self.item(cloud_id)?.cloud?.place.map(|place| place.name.to_string_lossy().into_owned())
    }

    fn listing_under_way(&self) -> Option<ListingUnderWay> {
        self.fixture.read_rows(|reader| reader.find_listing_under_way(ListingRoot::Drive))
    }

    fn change_cursor(&self) -> Option<String> {
        self.fixture.write_rows(|store| store.change_cursor(ListingRoot::Drive)).map(ChangeCursor::into_string)
    }

    fn fake_delta_link(&self) -> String {
        self.graph.with(|cloud| cloud.delta_body())["@odata.deltaLink"].as_str().expect("a change cursor").to_owned()
    }

    /// A step's rename of the item to `name` is confirmed, under an item tag no listing gives.
    fn confirm_rename(&self, cloud_id: &str, name: &str) -> u64 {
        let item = self.item(cloud_id).expect("the item");
        let place = item.cloud.as_ref().and_then(|cloud| cloud.place.clone()).expect("its place in OneDrive");
        let confirmed = ConfirmedCloudVersion::Present { web_link_extension: None, version: ItemVersion { place: Some(ItemPlace { parent_local_item_id: place.parent_local_item_id, name: name.into() }), content: item.cloud.and_then(|cloud| cloud.content) }, item_tag: format!("e-ours-{name}").into() };
        self.fixture.write_rows(move |store| store.item_store().confirm_cloud_version(item.local_item_id, &confirmed))
    }

    fn count(&self) -> u64 {
        self.fixture.write_rows(|store| store.item_store().confirmation_count())
    }

    /// A full listing stopped after its first page (the root and `a.txt`): the cycle was
    /// cancelled while its request for the second page was under way.
    async fn start_stopped_after_first_page() -> Self {
        let folder = Self::start().await;
        folder.fixture.write_rows(|store| store.item_store().request_full_listing(FullListingCause::BoundByMarkAtStart));
        folder.script_page(&["R", "a.txt"], Some(2));
        folder.graph.with(|cloud| cloud.delay("GET", "delta/page-2", Duration::from_secs(30), 1));
        let cancel = CancellationToken::new();
        let (cycle, token) = (Arc::clone(&folder.cycle), cancel.clone());
        let running = tokio::spawn(async move { cycle.run(&token).await });
        folder.wait_for_request("root/delta/page-2").await;
        cancel.cancel();
        assert!(matches!(running.await.expect("the cycle's task"), Err(CycleError::Cancelled)));
        folder.forget_requests().await;
        folder
    }

    async fn wait_for_request(&self, request: &str) {
        tokio::time::timeout(Duration::from_secs(10), async {
            while !self.requests().await.iter().any(|asked| asked == request) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("no request for {request}"));
    }
}

fn gone(status: u16, code: &str) -> ResponseTemplate {
    ResponseTemplate::new(status).set_body_json(json!({ "error": { "code": code, "message": code } }))
}

#[tokio::test]
async fn a_store_with_no_change_cursor_begins_a_full_listing() {
    // A store that knows its drive and was never listed into: no fixture has one.
    let tree_store = TreeStore::in_memory().expect("a store");
    tree_store.set_drive_id(DRIVE_ID).expect("the drive");
    let store = Store::new(tree_store);
    let folder = ListedFolder::start().await;
    let (wake, state) = (Arc::new(SyncPlanWake::new()), SyncStateHandle::new(SyncSnapshot::default()));
    let cycle = make_cycle(&store, &folder.graph, &wake, &state);
    folder.script_pages(&[&["R", "a.txt"], &["b.txt", "docs"], &["docs!c.txt"]]);

    let report = cycle.run(&CancellationToken::new()).await.expect("the cycle");

    assert_eq!(report, ListingCycleReport { kind: ListingKind::Full, pages: 3, changes: 5, read_again: 0 });
    assert_eq!(folder.requests().await, ["root/delta", "root/delta/page-2", "root/delta/page-3"]);
    let (under_way, change_cursor, counts, last_checked) = store.call(|store| Ok((store.item_store().find_listing_under_way(ListingRoot::Drive)?, store.change_cursor(ListingRoot::Drive)?.map(ChangeCursor::into_string), store.read_items(|reader| reader.count_items())?, store.last_checked()?))).await.expect("the store");
    assert_eq!((under_way, change_cursor), (None, Some(folder.fake_delta_link())));
    assert_eq!(counts.in_cloud, 4);
    let published = state.get().cycle;
    assert_eq!((published.listing, published.sync_trouble), (false, None));
    assert!(last_checked.is_some_and(|at| at > 0) && published.last_checked > 0);
}

#[tokio::test]
async fn a_store_with_a_change_cursor_lists_the_changes_since_it() {
    let folder = ListedFolder::start_listed().await;
    let link = folder.change_cursor().expect("a change cursor");
    folder.graph.with(|cloud| cloud.rename("a.txt", "R", "a2.txt"));

    let report = folder.run().await.expect("the cycle");

    assert_eq!((report.kind, report.pages, report.read_again), (ListingKind::Delta, 1, 0));
    assert!(report.changes >= 1);
    assert_eq!(folder.requests().await, [format!("root/delta?{}", link.rsplit_once('=').expect("a token").1)]);
    assert_eq!(folder.listed_name("a.txt").as_deref(), Some("a2.txt"));
    assert_eq!((folder.listing_under_way(), folder.change_cursor()), (None, Some(folder.fake_delta_link())));
}

#[tokio::test]
async fn a_cycle_cancelled_between_two_pages_leaves_the_cursor_of_the_last_page_written() {
    let folder = ListedFolder::start_stopped_after_first_page().await;

    let under_way = folder.listing_under_way().expect("the listing is under way");
    assert_eq!((under_way.kind, under_way.next_page), (ListingKind::Full, Some(folder.page_link(2).into())));
    assert_eq!((folder.listed_name("a.txt").as_deref(), folder.item("b.txt")), (Some("a.txt"), None));
    assert_eq!(folder.change_cursor(), None);
    // The trouble of a cycle that was stopped is nobody's trouble.
    assert_eq!(folder.state.get().cycle.sync_trouble, None);
    let causes = tokio::time::timeout(Duration::from_secs(5), folder.fixture.sync_plan_wake.wait()).await.expect("the plan is woken");
    assert_eq!(causes.into_iter().collect::<Vec<_>>(), [WakeCause::ListingPageWritten]);
}

#[tokio::test]
async fn a_full_listing_that_was_stopped_goes_on_from_the_cursor_the_store_kept() {
    let folder = ListedFolder::start_stopped_after_first_page().await;
    let stopped = folder.listing_under_way().expect("the listing is under way");
    folder.script_pages(&[&["b.txt", "docs", "docs!c.txt"]]);

    let report = folder.run().await.expect("the cycle");

    assert_eq!(report, ListingCycleReport { kind: ListingKind::Full, pages: 1, changes: 3, read_again: 0 });
    assert_eq!(folder.requests().await, ["root/delta/page-2"]);
    assert_eq!(folder.listing_under_way(), None);
    assert_eq!((folder.listed_name("a.txt").as_deref(), folder.listed_name("docs!c.txt").as_deref()), (Some("a.txt"), Some("c.txt")));
    // The page was given with the id of the listing that was stopped: no other was begun.
    assert_eq!(folder.fixture.write_rows(|store| store.item_store().begin_delta_listing(ListingRoot::Drive)).id.to_string().parse::<u64>().expect("a number"), stopped.id.to_string().parse::<u64>().expect("a number") + 1);
}

#[tokio::test]
async fn a_listing_of_changes_that_was_stopped_is_asked_again_from_the_change_cursor() {
    let folder = ListedFolder::start_listed().await;
    let link = folder.change_cursor().expect("a change cursor");
    // A listing of changes was begun and never ended.
    let stopped = folder.fixture.write_rows(|store| store.item_store().begin_delta_listing(ListingRoot::Drive));
    folder.graph.with(|cloud| cloud.rename("b.txt", "R", "b2.txt"));

    let report = folder.run().await.expect("the cycle");

    assert_eq!(report.kind, ListingKind::Delta);
    assert_eq!(folder.requests().await, [format!("root/delta?{}", link.rsplit_once('=').expect("a token").1)]);
    assert_eq!((folder.listed_name("b.txt").as_deref(), folder.listing_under_way()), (Some("b2.txt"), None));
    // The stopped one was given up: the next listing has an id two after it.
    let next = folder.fixture.write_rows(|store| store.item_store().begin_delta_listing(ListingRoot::Drive));
    assert_eq!(next.id.to_string().parse::<u64>().expect("a number"), stopped.id.to_string().parse::<u64>().expect("a number") + 2);
}

#[tokio::test]
async fn a_full_listing_asked_for_is_begun_though_the_store_has_a_change_cursor() {
    let folder = ListedFolder::start_listed().await;
    // The rows say the cloud has an item it does not have: only a full listing says so.
    folder.list_ghost();
    assert_eq!(folder.run().await.expect("a listing of changes").kind, ListingKind::Delta);
    assert_eq!(folder.listed_name("ghost.txt").as_deref(), Some("ghost.txt"));
    folder.fixture.write_rows(|store| store.item_store().request_full_listing(FullListingCause::BoundByMarkAtStart));
    folder.forget_requests().await;

    let report = folder.run().await.expect("the cycle");

    assert_eq!(report.kind, ListingKind::Full);
    assert_eq!(folder.requests().await, ["root/delta"]);
    assert_eq!(folder.listed_name("ghost.txt"), None);
    assert!(!folder.fixture.read_rows(|reader| reader.is_full_listing_requested(ListingRoot::Drive)));
    assert_eq!(folder.run().await.expect("the next cycle").kind, ListingKind::Delta);
}

/// Answers a request for a page with what the drive had before, after a step's rename of
/// `a.txt` was confirmed in the store: the confirmation comes while the fetch is under way.
struct ConfirmedWhileFetched {
    store: Store,
    item: k1drive_tree::LocalItemId,
    confirmed: ConfirmedCloudVersion,
    stale_page: ResponseTemplate,
}

impl wiremock::Respond for ConfirmedWhileFetched {
    fn respond(&self, _request: &wiremock::Request) -> ResponseTemplate {
        let (store, item, confirmed) = (self.store.clone(), self.item, self.confirmed.clone());
        std::thread::scope(|scope| scope.spawn(move || store.call_blocking(move |store| store.item_store().confirm_cloud_version(item, &confirmed))).join()).expect("the thread").expect("the confirmation");
        self.stale_page.clone()
    }
}

#[tokio::test]
async fn each_page_is_written_with_the_count_read_before_its_fetch() {
    let folder = ListedFolder::start_listed().await;
    let item = folder.item("a.txt").expect("a.txt");
    // Another client renamed the file; the page says so. Then this folder's own rename
    // went through, which the page does not say and the cloud has.
    folder.graph.with(|cloud| cloud.rename("a.txt", "R", "theirs.txt"));
    let stale_page = folder.page_answer(&["a.txt"], None);
    folder.graph.with(|cloud| cloud.rename("a.txt", "R", "ours.txt"));
    let place = item.cloud.as_ref().and_then(|cloud| cloud.place.clone()).expect("its place");
    let confirmed = ConfirmedCloudVersion::Present { web_link_extension: None, version: ItemVersion { place: Some(ItemPlace { parent_local_item_id: place.parent_local_item_id, name: "ours.txt".into() }), content: item.cloud.and_then(|cloud| cloud.content) }, item_tag: "e-ours".into() };
    Mock::given(method("GET")).and(path("/me/drive/root/delta")).respond_with(ConfirmedWhileFetched { store: folder.fixture.store.clone(), item: item.local_item_id, confirmed, stale_page }).up_to_n_times(1).mount(&folder.graph.server).await;

    let report = folder.run().await.expect("the cycle");

    // The page was given with the count from before the confirmation: the store left the
    // row, and the item was read again.
    assert_eq!(report, ListingCycleReport { kind: ListingKind::Delta, pages: 1, changes: 1, read_again: 1 });
    assert_eq!(folder.listed_name("a.txt").as_deref(), Some("ours.txt"));
    let requests = folder.requests().await;
    assert_eq!(requests.len(), 2, "{requests:?}");
    assert_eq!(requests[1], "items/a.txt");
    assert_eq!(folder.listing_under_way(), None);
}

#[tokio::test]
async fn an_item_the_store_answers_is_outdated_is_read_again_and_given_with_the_same_cursor() {
    let folder = ListedFolder::start_listed().await;
    let listing = folder.fixture.write_rows(|store| store.item_store().begin_delta_listing(ListingRoot::Drive));
    let changes = folder.page_changes(&["a.txt"]).await;
    assert_eq!(folder.confirm_rename("a.txt", "ours.txt"), listing.began_at_count + 1);
    folder.graph.with(|cloud| cloud.rename("a.txt", "R", "ours.txt"));
    let page = FetchedPage { changes, end: ChangePageEnd::UpToDate("the-same-link".into()), fetch_began_at_count: listing.began_at_count };

    let written = folder.cycle.write_page(&drive_source(&folder.cycle), listing.id, page, &CancellationToken::new()).await.expect("the page");

    assert_eq!(written, PageWrite::CursorWritten { read_again: 1 });
    assert_eq!(folder.requests().await, ["items/a.txt"]);
    assert_eq!(folder.listed_name("a.txt").as_deref(), Some("ours.txt"));
    assert_eq!((folder.listing_under_way(), folder.change_cursor().as_deref()), (None, Some("the-same-link")));
}

#[tokio::test]
async fn an_outdated_item_that_is_gone_in_cloud_is_given_back_as_gone() {
    let folder = ListedFolder::start_listed().await;
    let listing = folder.fixture.write_rows(|store| store.item_store().begin_delta_listing(ListingRoot::Drive));
    let changes = folder.page_changes(&["a.txt"]).await;
    folder.confirm_rename("a.txt", "ours.txt");
    folder.graph.with(|cloud| cloud.trash("a.txt"));
    let page = FetchedPage { changes, end: ChangePageEnd::UpToDate("the-same-link".into()), fetch_began_at_count: listing.began_at_count };

    let written = folder.cycle.write_page(&drive_source(&folder.cycle), listing.id, page, &CancellationToken::new()).await.expect("the page");

    assert_eq!(written, PageWrite::CursorWritten { read_again: 1 });
    assert_eq!(folder.listed_name("a.txt"), None);
    assert_eq!(folder.change_cursor().as_deref(), Some("the-same-link"));
}

#[tokio::test]
async fn no_next_page_is_asked_before_the_cursor_was_written() {
    let folder = ListedFolder::start_listed().await;
    let item = folder.item("a.txt").expect("a.txt");
    folder.fixture.write_rows(|store| store.item_store().request_full_listing(FullListingCause::BoundByMarkAtStart));
    let first_page = folder.page_answer(&["R", "a.txt"], Some(2));
    folder.graph.with(|cloud| cloud.rename("a.txt", "R", "ours.txt"));
    let place = item.cloud.as_ref().and_then(|cloud| cloud.place.clone()).expect("its place");
    let confirmed = ConfirmedCloudVersion::Present { web_link_extension: None, version: ItemVersion { place: Some(ItemPlace { parent_local_item_id: place.parent_local_item_id, name: "ours.txt".into() }), content: item.cloud.and_then(|cloud| cloud.content) }, item_tag: "e-ours".into() };
    Mock::given(method("GET")).and(path("/me/drive/root/delta")).respond_with(ConfirmedWhileFetched { store: folder.fixture.store.clone(), item: item.local_item_id, confirmed, stale_page: first_page }).up_to_n_times(1).mount(&folder.graph.server).await;
    folder.script_pages(&[&["b.txt", "docs", "docs!c.txt"]]);

    let report = folder.run().await.expect("the cycle");

    assert_eq!(report, ListingCycleReport { kind: ListingKind::Full, pages: 2, changes: 5, read_again: 1 });
    assert_eq!(folder.requests().await, ["root/delta", "items/a.txt", "root/delta/page-2"]);
    assert_eq!(folder.listed_name("a.txt").as_deref(), Some("ours.txt"));
}

#[tokio::test]
async fn an_expired_feed_begins_a_full_listing_in_the_same_cycle() {
    let folder = ListedFolder::start_listed().await;
    let link = folder.change_cursor().expect("a change cursor");
    folder.list_ghost();
    folder.graph.with(|cloud| cloud.script("GET", "root/delta", gone(410, "resyncRequired"), 1));

    let report = folder.run().await.expect("the cycle");

    assert_eq!(report.kind, ListingKind::Full);
    assert_eq!(folder.requests().await, [format!("root/delta?{}", link.rsplit_once('=').expect("a token").1), "root/delta".to_owned()]);
    assert_eq!((folder.listed_name("ghost.txt"), folder.listing_under_way()), (None, None));
    assert_eq!(folder.listed_name("a.txt").as_deref(), Some("a.txt"));
}

#[tokio::test]
async fn a_resume_cursor_the_cloud_refuses_begins_a_full_listing() {
    let folder = ListedFolder::start_stopped_after_first_page().await;
    let stopped = folder.listing_under_way().expect("the listing is under way");
    folder.graph.with(|cloud| cloud.script("GET", "delta/page-2", gone(404, "itemNotFound"), 1));

    let report = folder.run().await.expect("the cycle");

    assert_eq!(report.kind, ListingKind::Full);
    assert_eq!(folder.requests().await, ["root/delta/page-2", "root/delta"]);
    assert_eq!((folder.listing_under_way(), folder.change_cursor()), (None, Some(folder.fake_delta_link())));
    assert_eq!(folder.listed_name("docs!c.txt").as_deref(), Some("c.txt"));
    // Another listing than the one that was stopped.
    assert!(folder.fixture.write_rows(|store| store.item_store().begin_delta_listing(ListingRoot::Drive)).id > stopped.id);
}

#[tokio::test]
async fn a_change_cursor_the_cloud_refuses_fails_the_cycle_and_is_kept() {
    let folder = ListedFolder::start_listed().await;
    let link = folder.change_cursor().expect("a change cursor");
    folder.graph.with(|cloud| cloud.rename("a.txt", "R", "a2.txt"));
    folder.graph.with(|cloud| cloud.script("GET", "root/delta", gone(404, "itemNotFound"), 1));

    let failed = folder.run().await;

    assert!(matches!(failed, Err(CycleError::Offline(_))), "{failed:?}");
    assert_eq!(folder.change_cursor(), Some(link.clone()));
    assert_eq!(folder.listing_under_way().map(|under_way| under_way.kind), Some(ListingKind::Delta));
    assert_eq!(folder.requests().await, [format!("root/delta?{}", link.rsplit_once('=').expect("a token").1)]);

    assert_eq!(folder.run().await.expect("the next cycle").kind, ListingKind::Delta);
    assert_eq!(folder.listed_name("a.txt").as_deref(), Some("a2.txt"));
}

#[tokio::test]
async fn a_next_page_of_this_cycle_that_the_cloud_refuses_fails_the_cycle_and_is_resumed_from() {
    let folder = ListedFolder::start().await;
    folder.fixture.write_rows(|store| store.item_store().request_full_listing(FullListingCause::BoundByMarkAtStart));
    folder.script_page(&["R", "a.txt"], Some(2));
    folder.graph.with(|cloud| cloud.script("GET", "delta/page-2", gone(404, "itemNotFound"), 1));

    let failed = folder.run().await;

    assert!(matches!(failed, Err(CycleError::Offline(_))), "{failed:?}");
    let trouble = folder.state.get().cycle.sync_trouble.expect("the trouble is said");
    assert!(!trouble.blocking());
    assert_eq!(folder.listing_under_way().expect("the listing is under way").next_page, Some(folder.page_link(2).into()));

    folder.forget_requests().await;
    folder.script_pages(&[&["b.txt", "docs", "docs!c.txt"]]);
    folder.run().await.expect("the next cycle");
    assert_eq!(folder.requests().await, ["root/delta/page-2"]);
    assert_eq!((folder.listing_under_way(), folder.state.get().cycle.sync_trouble), (None, None));
}

#[tokio::test]
async fn the_plan_is_woken_after_every_page_and_when_the_listing_ends() {
    let folder = ListedFolder::start().await;
    let after_listing = Arc::new(tokio::sync::Notify::new());
    let cycle = ListingCycle::new(ListingCycleSetup { drives: CloudDrives::new(folder.graph.drive()), shortcut_states: Arc::clone(&folder.fixture.shortcut_states), store: folder.fixture.store.clone(), sync_plan_wake: Arc::clone(&folder.fixture.sync_plan_wake), state: folder.state.clone(), drive_record: None, neighbours: None, report: Report::nowhere(), after_listing: Some(Arc::clone(&after_listing)) });

    cycle.run(&CancellationToken::new()).await.expect("the cycle");

    let causes = tokio::time::timeout(Duration::from_secs(5), folder.fixture.sync_plan_wake.wait()).await.expect("the plan is woken");
    assert_eq!(causes.into_iter().collect::<Vec<_>>(), [WakeCause::ListingPageWritten, WakeCause::ListingEnded]);
    tokio::time::timeout(Duration::from_secs(5), after_listing.notified()).await.expect("the thumbnail filler is nudged");
}

#[tokio::test]
async fn the_cycle_takes_no_tree_lock() {
    let folder = ListedFolder::start().await;
    let _held = folder.fixture.tree_lock.lock().await;

    let report = tokio::time::timeout(Duration::from_secs(20), folder.run()).await.expect("the cycle does not wait for the lock").expect("the cycle");

    assert_eq!(report.kind, ListingKind::Delta);
    assert_eq!(folder.listed_name("docs!c.txt").as_deref(), Some("c.txt"));
}

#[tokio::test]
async fn a_page_of_a_listing_the_store_gave_up_is_dropped_without_a_fault() {
    let folder = ListedFolder::start_listed().await;
    let given_up = folder.fixture.write_rows(|store| store.item_store().begin_delta_listing(ListingRoot::Drive));
    let later = folder.fixture.write_rows(|store| store.item_store().begin_delta_listing(ListingRoot::Drive));
    let before = folder.fixture.list_items();
    let page = FetchedPage { changes: vec![CloudChange::Removed(CloudItemId::new("a.txt"))], end: ChangePageEnd::UpToDate("a-link-of-the-listing-given-up".into()), fetch_began_at_count: given_up.began_at_count };

    let written = folder.cycle.write_page(&drive_source(&folder.cycle), given_up.id, page, &CancellationToken::new()).await.expect("no fault");

    assert_eq!(written, PageWrite::ListingGivenUp);
    assert_eq!(folder.fixture.list_items(), before);
    assert_eq!(folder.listing_under_way().map(|under_way| under_way.id), Some(later.id));
    assert_ne!(folder.change_cursor().as_deref(), Some("a-link-of-the-listing-given-up"));
}

#[tokio::test]
async fn a_page_the_store_refuses_of_the_listing_under_way_fails_the_cycle() {
    let folder = ListedFolder::start_listed().await;
    let listing = folder.fixture.write_rows(|store| store.item_store().begin_delta_listing(ListingRoot::Drive));
    // A count the store has not reached.
    let page = FetchedPage { changes: Vec::new(), end: ChangePageEnd::UpToDate("link".into()), fetch_began_at_count: folder.count() + 7 };

    let refused = folder.cycle.write_page(&drive_source(&folder.cycle), listing.id, page, &CancellationToken::new()).await;

    assert!(matches!(refused, Err(CycleError::Store(_))), "{refused:?}");
}

#[test]
fn a_listing_is_given_up_when_another_or_none_is_under_way() {
    let folder = ItemFixture::new();
    let first = folder.write_rows(|store| store.item_store().begin_delta_listing(ListingRoot::Drive));
    let second = folder.write_rows(|store| store.item_store().begin_delta_listing(ListingRoot::Drive));
    assert!(!is_listing_given_up(first.id, Some(first.id)));
    assert!(is_listing_given_up(first.id, Some(second.id)));
    assert!(is_listing_given_up(first.id, None));
}

/// Holds the request it answers until the test lets it go, and says that it came: a way
/// to stand inside a cycle's request with no wait of a guessed length. The fake's server
/// answers nothing else meanwhile, nor what requests it received.
pub(in crate::listing) struct HeldRequest {
    has_come: Arc<std::sync::atomic::AtomicBool>,
    is_let_go: Arc<std::sync::atomic::AtomicBool>,
    answer: ResponseTemplate,
}

/// The test's end of a [`HeldRequest`].
pub(in crate::listing) struct RequestHold {
    has_come: Arc<std::sync::atomic::AtomicBool>,
    is_let_go: Arc<std::sync::atomic::AtomicBool>,
}

impl wiremock::Respond for HeldRequest {
    fn respond(&self, _request: &wiremock::Request) -> ResponseTemplate {
        self.has_come.store(true, std::sync::atomic::Ordering::SeqCst);
        while !self.is_let_go.load(std::sync::atomic::Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(1));
        }
        self.answer.clone()
    }
}

impl RequestHold {
    /// Returns once the request is being held.
    pub(in crate::listing) async fn wait_for_request(&self) {
        tokio::time::timeout(Duration::from_secs(10), async {
            while !self.has_come.load(std::sync::atomic::Ordering::SeqCst) {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        })
        .await
        .expect("the request to hold came");
    }

    pub(in crate::listing) fn let_go(&self) {
        self.is_let_go.store(true, std::sync::atomic::Ordering::SeqCst);
    }
}

impl Drop for RequestHold {
    /// A test that ends with the request held lets it go: the fake's server would wait
    /// for it otherwise.
    fn drop(&mut self) {
        self.let_go();
    }
}

impl ListedFolder {
    /// The next request for a page is held until the test lets it go, and then answers
    /// that nothing changed, with the fake's change cursor.
    pub(in crate::listing) async fn hold_next_page_request(&self) -> RequestHold {
        let hold = RequestHold { has_come: Arc::default(), is_let_go: Arc::default() };
        let held = HeldRequest { has_come: Arc::clone(&hold.has_come), is_let_go: Arc::clone(&hold.is_let_go), answer: self.page_answer(&[], None) };
        Mock::given(method("GET")).and(path("/me/drive/root/delta")).respond_with(held).up_to_n_times(1).mount(&self.graph.server).await;
        hold
    }
}

#[tokio::test]
async fn two_cycles_never_run_at_once() {
    let folder = ListedFolder::start_listed().await;
    let asked_for_the_drive = |requests: Vec<wiremock::Request>| requests.iter().filter(|request| request.url.path() == "/me/drive").count();
    let asked_before = asked_for_the_drive(folder.graph.server.received_requests().await.expect("the requests"));
    let hold = folder.hold_next_page_request().await;
    let first = tokio::spawn({
        let cycle = Arc::clone(&folder.cycle);
        async move { cycle.run(&CancellationToken::new()).await }
    });
    hold.wait_for_request().await;

    // The first cycle stands in its request with the turn taken, and the turn is the
    // first thing a cycle waits for: a second one asks nothing before it has it.
    assert!(folder.cycle.turn.try_lock().is_err(), "a cycle under way has the turn");
    let second = tokio::spawn({
        let cycle = Arc::clone(&folder.cycle);
        async move { cycle.run(&CancellationToken::new()).await }
    });
    tokio::task::yield_now().await;
    assert!(!second.is_finished());

    hold.let_go();
    first.await.expect("the first task").expect("the first cycle");
    second.await.expect("the second task").expect("the second cycle");
    assert_eq!(asked_for_the_drive(folder.graph.server.received_requests().await.expect("the requests")), asked_before + 2);
    assert!(folder.cycle.turn.try_lock().is_ok());
}

#[tokio::test]
async fn a_drive_that_is_not_the_folders_stops_the_cycle_before_anything_is_listed() {
    let fixture = ItemFixture::new();
    let graph = fixture.start_fake_onedrive().await;
    // The token reaches another drive than the store's now.
    Mock::given(method("GET")).and(path("/me/drive")).respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": "another-drive" }))).with_priority(1).mount(&graph.server).await;
    let state = SyncStateHandle::new(SyncSnapshot::default());
    let cycle = make_cycle(&fixture.store, &graph, &fixture.sync_plan_wake, &state);

    let refused = cycle.run(&CancellationToken::new()).await;

    assert!(matches!(&refused, Err(CycleError::OtherAccount(drive)) if drive == DRIVE_ID), "{refused:?}");
    assert!(state.get().cycle.sync_trouble.is_some_and(|trouble| trouble.blocking()));
    assert_eq!(graph.with(|cloud| cloud.count("GET", "delta")), 0);
}

#[tokio::test]
async fn a_full_listing_stopped_before_its_first_cursor_was_written_is_begun_anew() {
    let folder = ListedFolder::start_listed().await;
    let item = folder.item("a.txt").expect("a.txt");
    folder.fixture.write_rows(|store| store.item_store().request_full_listing(FullListingCause::BoundByMarkAtStart));
    // The first page names the root, a.txt and b.txt. While it is fetched a step's rename
    // of a.txt is confirmed: b.txt is written and marked as seen, a.txt is left to be
    // read again, and no link is written.
    let first_page = folder.page_answer(&["R", "a.txt", "b.txt"], Some(2));
    folder.graph.with(|cloud| cloud.rename("a.txt", "R", "ours.txt"));
    let place = item.cloud.as_ref().and_then(|cloud| cloud.place.clone()).expect("its place");
    let confirmed = ConfirmedCloudVersion::Present { web_link_extension: None, version: ItemVersion { place: Some(ItemPlace { parent_local_item_id: place.parent_local_item_id, name: "ours.txt".into() }), content: item.cloud.and_then(|cloud| cloud.content) }, item_tag: "e-ours".into() };
    Mock::given(method("GET")).and(path("/me/drive/root/delta")).respond_with(ConfirmedWhileFetched { store: folder.fixture.store.clone(), item: item.local_item_id, confirmed, stale_page: first_page }).up_to_n_times(1).mount(&folder.graph.server).await;
    // The reading again fails: the cycle ends there.
    folder.graph.with(|cloud| cloud.script("GET", "items/a.txt", ResponseTemplate::new(400), 1));

    let failed = folder.run().await;

    assert!(matches!(failed, Err(CycleError::Offline(_))), "{failed:?}");
    assert_eq!(folder.requests().await, ["root/delta", "items/a.txt"]);
    let stopped = folder.listing_under_way().expect("the listing is under way");
    assert_eq!((stopped.kind, stopped.next_page.as_ref()), (ListingKind::Full, None));
    assert_eq!(folder.listed_name("b.txt").as_deref(), Some("b.txt"));

    // b.txt is removed in the cloud. What is asked from the start now is another
    // enumeration, which does not name it.
    folder.graph.with(|cloud| cloud.trash("b.txt"));
    folder.forget_requests().await;
    folder.script_page(&["R", "a.txt", "docs", "docs!c.txt"], None);

    let report = folder.run().await.expect("the next cycle");

    assert_eq!((report.kind, report.pages), (ListingKind::Full, 1));
    assert_eq!(folder.requests().await, ["root/delta"]);
    assert_eq!((folder.listing_under_way(), folder.change_cursor()), (None, Some(folder.fake_delta_link())));
    // The rows do not say the cloud has what the listing that ended did not name.
    assert_eq!(folder.listed_name("b.txt"), None);
    assert_eq!(folder.listed_name("a.txt").as_deref(), Some("ours.txt"));
    // The listing that ended is another than the one that was stopped.
    assert_eq!(folder.fixture.write_rows(|store| store.item_store().begin_delta_listing(ListingRoot::Drive)).id.to_string().parse::<u64>().expect("a number"), stopped.id.to_string().parse::<u64>().expect("a number") + 2);
}

#[tokio::test]
async fn a_second_expired_feed_in_one_cycle_fails_the_cycle_and_the_next_begins_a_full_listing_anew() {
    let folder = ListedFolder::start_listed().await;
    let link = folder.change_cursor().expect("a change cursor");
    folder.graph.with(|cloud| cloud.script("GET", "root/delta", gone(410, "resyncRequired"), 2));

    let failed = folder.run().await;

    assert!(matches!(failed, Err(CycleError::Offline(_))), "{failed:?}");
    assert_eq!(folder.requests().await, [format!("root/delta?{}", link.rsplit_once('=').expect("a token").1), "root/delta".to_owned()]);
    let begun = folder.listing_under_way().expect("the full listing begun for the first 410");
    assert_eq!((begun.kind, begun.next_page, folder.change_cursor()), (ListingKind::Full, None, None));

    folder.forget_requests().await;
    assert_eq!(folder.run().await.expect("the next cycle").kind, ListingKind::Full);
    assert_eq!(folder.requests().await, ["root/delta"]);
    assert_eq!(folder.listing_under_way(), None);
    assert!(folder.fixture.write_rows(|store| store.item_store().begin_delta_listing(ListingRoot::Drive)).id > begun.id);
}

/// Answers every reading of `a.txt` with what the cloud had before, after one more rename
/// of it by a step was confirmed in the store: each reading again is outdated in its turn.
struct ConfirmedAtEachRead {
    store: Store,
    item: Item,
    stale_item: Value,
    read_count: std::sync::atomic::AtomicUsize,
}

impl wiremock::Respond for ConfirmedAtEachRead {
    fn respond(&self, _request: &wiremock::Request) -> ResponseTemplate {
        let read = self.read_count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let cloud = self.item.cloud.clone().expect("what OneDrive has of it");
        let place = cloud.place.expect("its place");
        let confirmed = ConfirmedCloudVersion::Present { web_link_extension: None, version: ItemVersion { place: Some(ItemPlace { parent_local_item_id: place.parent_local_item_id, name: format!("ours-{read}.txt").into() }), content: cloud.content }, item_tag: format!("e-ours-{read}").into() };
        let (store, item) = (self.store.clone(), self.item.local_item_id);
        std::thread::scope(|scope| scope.spawn(move || store.call_blocking(move |store| store.item_store().confirm_cloud_version(item, &confirmed))).join()).expect("the thread").expect("the confirmation");
        ResponseTemplate::new(200).set_body_json(self.stale_item.clone())
    }
}

#[tokio::test]
async fn items_that_stay_outdated_are_read_again_so_many_rounds_and_then_the_cycle_fails() {
    let folder = ListedFolder::start_listed().await;
    let link = folder.change_cursor();
    let listing = folder.fixture.write_rows(|store| store.item_store().begin_delta_listing(ListingRoot::Drive));
    let changes = folder.page_changes(&["a.txt"]).await;
    let stale_item = folder.page_items(&["a.txt"]).remove(0);
    folder.confirm_rename("a.txt", "ours.txt");
    let responder = ConfirmedAtEachRead { store: folder.fixture.store.clone(), item: folder.item("a.txt").expect("a.txt"), stale_item, read_count: Default::default() };
    Mock::given(method("GET")).and(path("/me/drive/items/a.txt")).respond_with(responder).with_priority(1).mount(&folder.graph.server).await;
    let page = FetchedPage { changes, end: ChangePageEnd::UpToDate("the-link-of-the-page".into()), fetch_began_at_count: listing.began_at_count };

    let failed = folder.cycle.write_page(&drive_source(&folder.cycle), listing.id, page, &CancellationToken::new()).await;

    // Not a fault that stops the folder: the next cycle asks the page again.
    assert!(matches!(&failed, Err(error @ CycleError::Apply(_)) if !error.blocking()), "{failed:?}");
    assert_eq!(folder.requests().await, vec!["items/a.txt"; READ_AGAIN_ROUNDS]);
    assert_eq!((folder.listing_under_way().map(|under_way| under_way.id), folder.change_cursor()), (Some(listing.id), link));
}

#[tokio::test]
async fn an_item_read_again_is_given_back_under_the_id_that_was_asked() {
    let folder = ListedFolder::start_listed().await;
    let listing = folder.fixture.write_rows(|store| store.item_store().begin_delta_listing(ListingRoot::Drive));
    let changes = folder.page_changes(&["a.txt"]).await;
    folder.confirm_rename("a.txt", "ours.txt");
    folder.graph.with(|cloud| cloud.rename("a.txt", "R", "theirs.txt"));
    // The cloud answers the reading with the id spelled another way than it was asked.
    let mut read = folder.page_items(&["a.txt"]).remove(0);
    read["id"] = json!("A.TXT");
    Mock::given(method("GET")).and(path("/me/drive/items/a.txt")).respond_with(ResponseTemplate::new(200).set_body_json(read)).with_priority(1).mount(&folder.graph.server).await;
    let row_count = folder.fixture.list_items().len();
    let page = FetchedPage { changes, end: ChangePageEnd::UpToDate("the-same-link".into()), fetch_began_at_count: listing.began_at_count };

    let written = folder.cycle.write_page(&drive_source(&folder.cycle), listing.id, page, &CancellationToken::new()).await.expect("the page");

    assert_eq!(written, PageWrite::CursorWritten { read_again: 1 });
    // What was read is of the row that was asked for, and no row is made for the spelling.
    assert_eq!(folder.item("A.TXT"), None);
    assert_eq!(folder.listed_name("a.txt").as_deref(), Some("theirs.txt"));
    assert_eq!(folder.fixture.list_items().len(), row_count);
}

/// A configuration of its own in a temporary directory, with the accounts `Mine` and
/// `Other`: the record of `Mine`'s drive, and `Other`'s id.
async fn open_config(directory: &std::path::Path) -> (DriveRecord, crate::config::AccountId) {
    let config = Arc::new(crate::config::ConfigStore::open(&crate::config::Paths::in_dir(directory)));
    let mine = config.add_account("Mine").expect("an account").id;
    let other = config.add_account("Other").expect("another account").id;
    (DriveRecord { store: config, account: mine, recorded: None }, other)
}

/// The account's drive as the cycle lists it.
fn drive_source(cycle: &ListingCycle) -> ListingSource {
    ListingSource { root: ListingRoot::Drive, drive: Arc::clone(cycle.drive()), folder: None }
}

fn make_cycle_of_account(folder: &ListedFolder, drive_record: DriveRecord) -> Arc<ListingCycle> {
    ListingCycle::new(ListingCycleSetup { drives: CloudDrives::new(folder.graph.drive()), shortcut_states: Arc::clone(&folder.fixture.shortcut_states), store: folder.fixture.store.clone(), sync_plan_wake: Arc::clone(&folder.fixture.sync_plan_wake), state: folder.state.clone(), drive_record: Some(drive_record), neighbours: None, report: Report::nowhere(), after_listing: None })
}

#[tokio::test]
async fn a_drive_another_account_has_recorded_is_not_listed_into_this_folder() {
    let folder = ListedFolder::start_listed().await;
    let directory = tempfile::tempdir().expect("a temporary directory");
    let (record, other) = open_config(directory.path()).await;
    record.store.record_drive(&other, &crate::config::DriveId::new(DRIVE_ID).expect("a drive id")).expect("the drive is recorded");
    let cycle = make_cycle_of_account(&folder, record.clone());

    let refused = cycle.run(&CancellationToken::new()).await;

    assert!(matches!(&refused, Err(CycleError::DriveTaken(label)) if label == "Other"), "{refused:?}");
    assert!(folder.state.get().cycle.sync_trouble.is_some_and(|trouble| trouble.blocking()));
    assert_eq!(folder.graph.with(|cloud| cloud.count("GET", "delta")), 0);
    assert_eq!(record.store.account(&record.account).expect("the account").drive_id, None);
}

#[tokio::test]
async fn the_first_cycle_records_the_accounts_drive_in_config_toml() {
    let folder = ListedFolder::start_listed().await;
    let directory = tempfile::tempdir().expect("a temporary directory");
    let (record, _) = open_config(directory.path()).await;
    let cycle = make_cycle_of_account(&folder, record.clone());

    cycle.run(&CancellationToken::new()).await.expect("the cycle");

    assert_eq!(record.store.account(&record.account).expect("the account").drive_id, crate::config::DriveId::new(DRIVE_ID));
    let written = std::fs::read_to_string(directory.path().join("config.toml")).expect("config.toml");
    assert!(written.contains(&format!("drive_id = \"{DRIVE_ID}\"")), "{written}");
    // The next cycle finds it recorded, and is the same account's.
    cycle.run(&CancellationToken::new()).await.expect("the next cycle");
}

/// The drive of the folder shared with the account, in the tests of a shortcut's cycle.
pub(in crate::listing) const SHARED_DRIVE: &str = "d2";

impl ListedFolder {
    /// The rows and the cloud agree ([`start_listed`](Self::start_listed)); then the cloud got
    /// the shortcut `S`, `Trips`, to the folder `T` of the drive [`SHARED_DRIVE`], which holds
    /// `x.txt` and which its owner Ann shares with the account to view only. The cycle is made
    /// over the account's connection, which opens that drive.
    pub(in crate::listing) async fn start_with_shortcut() -> Self {
        let mut folder = Self::start_listed().await;
        folder.graph.with(|cloud| {
            let shared = cloud.other_drive(SHARED_DRIVE);
            shared.add(crate::fake_onedrive::FakeItem { id: "T".into(), parent: Some("R".into()), name: "Trips".into(), folder: true, content: Vec::new(), hash: None, size: 0, item_tag: "e-T".into(), content_tag: "c-T".into(), mtime: 0 });
            shared.add_file("T!x.txt", "T", "x.txt", b"x");
            shared.share("T", "read");
            cloud.add_shortcut("S", "R", "Trips", SHARED_DRIVE, "T");
        });
        folder.cycle = ListingCycle::new(ListingCycleSetup {
            drives: CloudDrives::of_connection(&folder.graph.connection()),
            shortcut_states: Arc::clone(&folder.fixture.shortcut_states),
            store: folder.fixture.store.clone(),
            sync_plan_wake: Arc::clone(&folder.fixture.sync_plan_wake),
            state: folder.state.clone(),
            drive_record: None,
            neighbours: None,
            report: Report::nowhere(),
            after_listing: None,
        });
        folder
    }

    /// The shortcut the rows have.
    pub(in crate::listing) fn shortcut(&self) -> Shortcut {
        let shortcuts = self.fixture.read_rows(|reader| reader.list_shortcuts());
        assert_eq!(shortcuts.len(), 1, "{shortcuts:?}");
        shortcuts.into_iter().next().expect("the shortcut")
    }

    async fn run_shortcut(&self, shortcut: &Shortcut) -> Result<ListingCycleReport, CycleError> {
        self.cycle.run_shortcut(shortcut, &CancellationToken::new()).await
    }
}

/// The account's cycle writes the shortcut's row; the shortcut's cycle lists the shared folder
/// below it, in its owner's drive, and reads the access and the owner once; its next cycle
/// lists the changes since.
#[tokio::test]
async fn a_shortcuts_cycle_lists_its_target_below_its_row_and_reads_its_access() {
    let folder = ListedFolder::start_with_shortcut().await;
    folder.run().await.expect("the account's cycle");
    let shortcut = folder.shortcut();
    assert_eq!(shortcut.target, CloudItemReference { drive_id: k1drive_cloud::DriveId::new(SHARED_DRIVE).expect("a drive id"), item_id: CloudItemId::new("T") });

    let report = folder.run_shortcut(&shortcut).await.expect("the shortcut's cycle");

    assert_eq!(report.kind, ListingKind::Full);
    let file = folder.item("T!x.txt").expect("the shared folder's file");
    assert_eq!(file.cloud_item.as_ref().map(|reference| reference.drive_id.as_str()), Some(SHARED_DRIVE));
    assert_eq!(file.cloud.and_then(|cloud| cloud.place).map(|place| place.parent_local_item_id), Some(shortcut.shortcut));
    let state = folder.fixture.shortcut_states.find(shortcut.shortcut);
    assert_eq!(state.access.map(|reading| (reading.access, reading.owner)), Some((ItemAccess::Read, Some("Ann".to_owned()))));
    assert_eq!(state.trouble, None);
    let id = shortcut.shortcut;
    assert!(folder.fixture.write_rows(move |store| store.change_cursor(ListingRoot::Shortcut(id))).is_some());

    folder.graph.with(|cloud| cloud.other_drive(SHARED_DRIVE).add_file("T!y.txt", "T", "y.txt", b"y"));
    let report = folder.run_shortcut(&shortcut).await.expect("the next cycle");
    assert_eq!(report.kind, ListingKind::Delta);
    assert!(folder.item("T!y.txt").is_some());
    assert_eq!(folder.graph.with(|cloud| cloud.count("GET", "permissions")), 1, "the access is not due again");
}

/// A shared folder that refuses its listing is the shortcut's trouble, and the folder's cycle
/// has none; the next cycle that ends clears it.
#[tokio::test]
async fn a_shared_folder_that_refuses_its_listing_is_the_shortcuts_trouble_and_not_the_folders() {
    let folder = ListedFolder::start_with_shortcut().await;
    folder.run().await.expect("the account's cycle");
    let shortcut = folder.shortcut();
    folder.graph.with(|cloud| cloud.script("GET", "items/T/delta", gone(403, "accessDenied"), 1));

    let refused = folder.run_shortcut(&shortcut).await;

    assert!(refused.is_err(), "{refused:?}");
    assert_eq!(folder.fixture.shortcut_states.find(shortcut.shortcut).trouble, Some(crate::sync_parts::shortcut_states::ShortcutTrouble::TargetRefused));
    assert_eq!(folder.state.get().cycle.sync_trouble, None);
    folder.run_shortcut(&shortcut).await.expect("the next cycle");
    assert_eq!(folder.fixture.shortcut_states.find(shortcut.shortcut).trouble, None);
}

/// The account's cycle keeps the shortcuts its pages wrote, for the poller to list at once; a
/// cycle whose pages wrote none keeps none.
#[tokio::test]
async fn the_accounts_cycle_keeps_the_shortcuts_its_pages_wrote() {
    let folder = ListedFolder::start_with_shortcut().await;
    folder.run().await.expect("the account's cycle");
    let target = folder.shortcut().target;
    assert_eq!(folder.cycle.take_shortcuts_written(), HashSet::from([target]));
    assert!(folder.cycle.take_shortcuts_written().is_empty(), "taken");

    folder.graph.with(|cloud| cloud.rename("a.txt", "R", "a2.txt"));
    folder.run().await.expect("the next cycle");
    assert!(folder.cycle.take_shortcuts_written().is_empty());
}

/// Ann's shared folder holds a shortcut to the account's own `docs`: through the cycles of the
/// account's drive and of the shared folder, `docs` and what is in it stay where the account has
/// them, the shortcut is not shown, and nothing is listed through it.
#[tokio::test]
async fn a_folder_of_the_account_stays_where_it_is_while_a_shared_folder_holds_a_shortcut_to_it() {
    let folder = ListedFolder::start_with_shortcut().await;
    folder.graph.with(|cloud| cloud.other_drive(SHARED_DRIVE).add_shortcut("S3", "T", "Their docs", DRIVE_ID, "docs"));
    let own_places = || ["docs", "docs!c.txt"].map(|id| folder.item(id).and_then(|row| row.cloud).and_then(|cloud| cloud.place));
    let placed = own_places();
    assert!(placed.iter().all(Option::is_some), "{placed:?}");

    for (round, kind) in [ListingKind::Full, ListingKind::Delta].into_iter().enumerate() {
        folder.run().await.expect("the account's cycle");
        // The only shortcut the rows have, also once Ann's was listed.
        let report = folder.run_shortcut(&folder.shortcut()).await.expect("the shared folder's cycle");
        assert_eq!(report.kind, kind);
        assert_eq!(own_places(), placed, "round {round}");
        let back = folder.item("S3").expect("the row of Ann's shortcut");
        assert_eq!((back.shortcut_target, back.placement), (None, Placement::Skipped(SkipReason::Shared)), "round {round}");
        // Both drives have something new of them for the next round.
        folder.graph.with(|cloud| {
            cloud.add_file("docs!d.txt", "docs", "d.txt", b"d");
            cloud.other_drive(SHARED_DRIVE).rename("S3", "T", "Their docs 2");
        });
    }
    folder.run().await.expect("the account's cycle");
    assert_eq!(folder.item("docs!d.txt").and_then(|row| row.cloud).and_then(|cloud| cloud.place).map(|place| place.parent_local_item_id), folder.item("docs").map(|row| row.local_item_id));
    assert_eq!(folder.graph.with(|cloud| cloud.count("GET", "items/docs/delta")), 0, "nothing is listed through it");
}
