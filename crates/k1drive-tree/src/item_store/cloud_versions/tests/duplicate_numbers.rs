use k1drive_cloud::NameRule;

use super::{cloud_place, directory, file, listed, listed_store, next_link, store_of_drive, up_to_date, write, write_fetched_at, count, gone, root, ROOT};
use crate::item_store::item_row::write_item;
use crate::item_store::tests::listed_drive::{in_other_drive, listed_file, listed_notebook, write_listing_of_changes};
use crate::item_store::tests::place;
use crate::item_store::tests::shared_folder::SharedFolder;
use crate::model::{ChangePageEnd, CloudChange, ItemPlace};
use crate::TreeStore;

/// A store of Google Drive's rule whose root, `R`, was listed by a full listing that ended.
fn google_store() -> TreeStore {
    let mut store = store_of_drive();
    store.set_name_rule(NameRule::NotUnique).unwrap();
    write_fetched_at(&mut store, &[root()], 0, &up_to_date("link-0"));
    store
}

/// The web link `id`, a Sheet, as a listing gives it: in `parent` under `name`.
fn sheet(id: &str, parent: &str, name: &str) -> CloudChange {
    let CloudChange::Present(mut state) = file(id, parent, name, "page") else { unreachable!() };
    state.web_link_extension = Some(".gsheet.html".to_owned());
    CloudChange::Present(state)
}

/// A page of the listing under way that ends it.
fn end_listing(store: &mut TreeStore, changes: &[CloudChange]) {
    let fetch_began_at_count = count(store);
    write_fetched_at(store, changes, fetch_began_at_count, &up_to_date("link-end"));
}

fn number(store: &mut TreeStore, cloud_id: &str) -> Option<u32> {
    listed(store, cloud_id).duplicate_number
}

#[test]
fn a_second_item_of_one_name_is_shown_under_a_number_once_the_listing_ends() {
    let mut store = google_store();
    write(&mut store, &[file("A", "R", "Report.docx", "1"), file("B", "R", "Report.docx", "2"), sheet("S", "R", "Budget"), sheet("T", "R", "Budget")]);
    assert_eq!(cloud_place(&mut store, "B"), Some(place(ROOT, "Report.docx")), "no number while the listing goes on");
    assert_eq!(cloud_place(&mut store, "S"), Some(place(ROOT, "Budget.gsheet.html")), "a web link is shown with its extension");

    end_listing(&mut store, &[]);
    assert_eq!((cloud_place(&mut store, "A"), number(&mut store, "A")), (Some(place(ROOT, "Report.docx")), None), "the first keeps its name");
    assert_eq!((cloud_place(&mut store, "B"), number(&mut store, "B")), (Some(place(ROOT, "Report (2).docx")), Some(2)));
    assert_eq!(cloud_place(&mut store, "T"), Some(place(ROOT, "Budget (2).gsheet.html")), "before a web link's extension");
    assert_eq!(listed(&mut store, "T").cloud_web_link_extension.as_deref(), Some(".gsheet.html"));
}

/// Two names of a shared folder are swapped, and its listing stops between the page that names the
/// one and the page that names the other: the end of the account's listing gives no number there. The
/// end of the folder's own does.
#[test]
fn the_end_of_another_file_systems_listing_gives_no_number() {
    let mut shared = SharedFolder::listed();
    let file_in_it = |id: &str, name: &str| in_other_drive(listed_file(id, "T", name, (1, "h"), "e"));
    shared.list(&[in_other_drive(listed_notebook("N", "T", "Notes")), file_in_it("H", "Plans.onenote.html")]);
    let shown_as = |shared: &mut SharedFolder| {
        let row = shared.find("N").expect("the notebook's row");
        (row.cloud.and_then(|cloud| cloud.place).expect("a place in the cloud").name, row.duplicate_number)
    };
    let listing = shared.store.item_store().begin_delta_listing(shared.id).unwrap();
    let page = |shared: &mut SharedFolder, change: CloudChange, end: &ChangePageEnd| shared.store.item_store().write_listed_changes(listing.id, &[change], listing.began_at_count, end).unwrap();
    page(&mut shared, in_other_drive(listed_notebook("N", "T", "Plans")), &next_link("page-2"));
    write_listing_of_changes(&mut shared.store, &[]);
    assert_eq!(shown_as(&mut shared), ("Plans.onenote.html".into(), None));
    page(&mut shared, file_in_it("H", "Notes.onenote.html"), &up_to_date("folder-link-2"));
    assert_eq!(shown_as(&mut shared), ("Plans.onenote.html".into(), None), "each has its name alone");

    shared.list(&[file_in_it("K", "Plans.onenote.html")]);
    assert_eq!(shown_as(&mut shared), ("Plans (2).onenote.html".into(), Some(2)));
}

#[test]
fn the_item_the_folder_shows_keeps_its_name_and_the_one_that_comes_is_numbered() {
    let mut store = google_store();
    end_listing(&mut store, &[directory("D", "R", "D"), file("B", "D", "a", "1"), file("A", "R", "a", "1"), file("C", "R", "a (2)", "1")]);
    // The folder shows A at its name.
    let mut a = listed(&mut store, "A");
    a.local = a.cloud.clone();
    a.synced_place = Some(place(ROOT, "a"));
    a.synced_content = a.cloud.as_ref().and_then(|cloud| cloud.content.clone());
    write_item(&store.conn, &a).unwrap();
    assert!(listed(&mut store, "B").local_item_id < a.local_item_id, "the item that comes has the lower id");

    end_listing(&mut store, &[file("B", "R", "a", "1")]);
    assert_eq!(cloud_place(&mut store, "A"), Some(place(ROOT, "a")));
    assert_eq!((cloud_place(&mut store, "B"), number(&mut store, "B")), (Some(place(ROOT, "a (3)")), Some(3)), "the first number whose name is free");
}

#[test]
fn a_number_stays_when_the_other_item_goes_and_goes_when_the_name_changes() {
    let mut store = google_store();
    write(&mut store, &[directory("D", "R", "D"), file("A", "R", "Report.docx", "1"), file("B", "R", "Report.docx", "2"), file("C", "R", "Report.docx", "4")]);
    end_listing(&mut store, &[]);
    end_listing(&mut store, &[gone("A")]);
    assert_eq!(cloud_place(&mut store, "B"), Some(place(ROOT, "Report (2).docx")), "a path does not change when the other goes");

    end_listing(&mut store, &[file("B", "R", "Report.docx", "3")]);
    assert_eq!((cloud_place(&mut store, "B"), number(&mut store, "B")), (Some(place(ROOT, "Report (2).docx")), Some(2)), "a new content keeps it");

    end_listing(&mut store, &[file("B", "R", "Final.docx", "3")]);
    assert_eq!((cloud_place(&mut store, "B"), number(&mut store, "B")), (Some(ItemPlace { parent_local_item_id: ROOT, name: "Final.docx".into() }), None), "a rename in Drive is shown as it is");

    // C, numbered, is moved in Drive into another directory under the same name.
    assert_eq!(number(&mut store, "C"), Some(3));
    let in_d = listed(&mut store, "D").local_item_id;
    end_listing(&mut store, &[file("C", "D", "Report.docx", "4")]);
    assert_eq!((cloud_place(&mut store, "C"), number(&mut store, "C")), (Some(place(in_d, "Report.docx")), None), "a number is the directory's");
}

/// As after a store is rebuilt over a folder that showed the second item under its number:
/// the item the folder shows under the name keeps it, and the other's own name is free for
/// it.
#[test]
fn an_item_shown_here_under_a_number_is_given_that_number() {
    let mut store = google_store();
    end_listing(&mut store, &[file("A", "R", "Report.docx", "1"), file("B", "R", "Report.docx", "2")]);
    for (cloud_id, shown) in [("A", "Report.docx"), ("B", "Report (2).docx")] {
        let mut row = listed(&mut store, cloud_id);
        row.local = Some(crate::model::ItemVersion { place: Some(place(ROOT, shown)), ..row.cloud.clone().unwrap() });
        (row.cloud, row.cloud_item_tag, row.cloud_mime, row.duplicate_number) = (None, None, None, None);
        write_item(&store.conn, &row).unwrap();
    }
    assert!(listed(&mut store, "B").local_item_id > listed(&mut store, "A").local_item_id);

    end_listing(&mut store, &[file("A", "R", "Report.docx", "1"), file("B", "R", "Report.docx", "2")]);
    assert_eq!((cloud_place(&mut store, "A"), number(&mut store, "A")), (Some(place(ROOT, "Report.docx")), None));
    assert_eq!((cloud_place(&mut store, "B"), number(&mut store, "B")), (Some(place(ROOT, "Report (2).docx")), Some(2)), "its own name, not the next");
}

#[test]
fn under_onedrives_rule_no_number_is_given() {
    let mut store = listed_store();
    write(&mut store, &[file("A", "R", "a", "1"), file("B", "R", "a", "2")]);
    write_fetched_at(&mut store, &[], 0, &next_link("next"));
    end_listing(&mut store, &[]);
    assert_eq!((cloud_place(&mut store, "B"), number(&mut store, "B")), (Some(place(ROOT, "a")), None));
}

#[test]
fn under_onedrives_rule_a_web_link_is_numbered_and_the_file_of_its_name_keeps_it() {
    let mut store = listed_store();
    write(
        &mut store,
        &[listed_notebook("N", "R", "Notes"), file("H", "R", "Notes.onenote.html", "1"), listed_notebook("P", "R", "Plans"), file("Q", "R", "plans.ONENOTE.html", "1"), file("Z", "R", "diary.ONENOTE.html", "1"), listed_notebook("D", "R", "Diary")],
    );
    assert_eq!(cloud_place(&mut store, "N"), Some(place(ROOT, "Notes.onenote.html")), "no number while the listing goes on");

    end_listing(&mut store, &[]);
    assert_eq!((cloud_place(&mut store, "H"), number(&mut store, "H")), (Some(place(ROOT, "Notes.onenote.html")), None), "the file holds the name in OneDrive");
    assert_eq!((cloud_place(&mut store, "N"), number(&mut store, "N")), (Some(place(ROOT, "Notes (2).onenote.html")), Some(2)), "the notebook holds another, `Notes`");
    assert_eq!(cloud_place(&mut store, "P"), Some(place(ROOT, "Plans (2).onenote.html")), "a name as OneDrive compares names");
    assert_eq!(cloud_place(&mut store, "Q"), Some(place(ROOT, "plans.ONENOTE.html")));
    assert_eq!(cloud_place(&mut store, "D"), Some(place(ROOT, "Diary (2).onenote.html")), "of its own name, the file listed first");
    assert_eq!(cloud_place(&mut store, "Z"), Some(place(ROOT, "diary.ONENOTE.html")));
}

/// A web link shown under a number holds that name by its number alone: an item that comes
/// under it as its own name takes it, a file as a notebook, and the web link is given
/// the next number of its own name; that number stays while nothing changes.
#[test]
fn under_onedrives_rule_a_numbered_web_link_gives_its_name_up_to_an_item_whose_own_it_is() {
    let mut store = listed_store();
    end_listing(&mut store, &[listed_notebook("N", "R", "Notes"), file("H", "R", "Notes.onenote.html", "1"), listed_notebook("P", "R", "Plans"), file("Q", "R", "Plans.onenote.html", "1")]);
    assert_eq!(cloud_place(&mut store, "N"), Some(place(ROOT, "Notes (2).onenote.html")));

    end_listing(&mut store, &[listed_notebook("M", "R", "Notes (2)"), file("Z", "R", "Plans (2).onenote.html", "1")]);
    assert_eq!(cloud_place(&mut store, "M"), Some(place(ROOT, "Notes (2).onenote.html")), "a notebook's own name");
    assert_eq!((cloud_place(&mut store, "N"), number(&mut store, "N")), (Some(place(ROOT, "Notes (3).onenote.html")), Some(3)), "of its own name, not of the one it was shown under");
    assert_eq!(cloud_place(&mut store, "Z"), Some(place(ROOT, "Plans (2).onenote.html")));
    assert_eq!(cloud_place(&mut store, "P"), Some(place(ROOT, "Plans (3).onenote.html")), "a file's own name");

    end_listing(&mut store, &[listed_notebook("N", "R", "Notes")]);
    assert_eq!((cloud_place(&mut store, "N"), number(&mut store, "N")), (Some(place(ROOT, "Notes (3).onenote.html")), Some(3)), "a number stays while the notebook's name does");
}
