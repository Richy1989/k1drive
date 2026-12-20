use super::{decide_file_system, decide_listed_item, decide_listed_removal, decide_listed_root, fit_to_kind_of_row, is_listed_removal_outdated, is_listed_version_outdated, keep_known_size, ListedChangeOutcome, ListedChangeRefusal, ListedItem};
use crate::item_store::cloud_versions::listing_under_way::LeftToReadAgain;
use crate::item_store::tests::{place, reference};
use crate::model::{ContentPresence, ContentVersion, Item, ItemKind, ItemTag, ItemVersion, LocalItemId, Placement, SkipReason};
use crate::{CloudFileSystem, CloudFileSystemId, CloudFileSystems};

const ROOT: LocalItemId = LocalItemId::ROOT;

/// The row of the file `A`, item 2, stamped at the count `confirmed_at_count`: the cloud
/// has it under `cloud_item_tag`, or does not have it.
fn stamped(confirmed_at_count: u64, cloud_item_tag: Option<&str>) -> Item {
    let content = ContentVersion::Hashed { size: 1, mtime: 1000, mtime_nsec: 0, hash: Some("h-1".into()), content_tag: Some("c-1".into()) };
    Item {
        local_item_id: LocalItemId::new(2),
        cloud_item: Some(reference("A")),
        kind: ItemKind::File,
        local: None,
        cloud: cloud_item_tag.map(|_| ItemVersion { place: Some(place(ROOT, "a")), content: Some(content) }),
        cloud_item_tag: cloud_item_tag.map(Into::into),
        cloud_mime: None,
        synced_place: None,
        synced_content: None,
        content_presence: ContentPresence::NotOnDisk,
        content_before_write: None,
        placement: Placement::Placed,
        is_name_ignored: false,
        confirmed_at_count,
        unsent_since: None,
        is_executable: false,
        duplicate_number: None,
        cloud_web_link_extension: None,
        cloud_file_system: crate::CloudFileSystemId::OWN,
    }
}

/// The row of the directory `D`, item 3.
fn directory_row() -> Item {
    Item { local_item_id: LocalItemId::new(3), cloud_item: Some(reference("D")), kind: ItemKind::Directory, cloud: Some(ItemVersion { place: Some(place(ROOT, "D")), content: None }), ..stamped(0, Some("e-D")) }
}

/// The row of the directory `D` with no cloud version, stamped at `confirmed_at_count`:
/// its removal was confirmed then, or, never stamped, it was only named as a parent.
fn removed_directory_row(confirmed_at_count: u64) -> Item {
    Item { cloud: None, cloud_item_tag: None, confirmed_at_count, ..directory_row() }
}

/// The row of the root, bound to `R`.
fn root_row() -> Item {
    Item { local_item_id: ROOT, cloud_item: Some(reference("R")), kind: ItemKind::Directory, local: Some(ItemVersion { place: None, content: None }), cloud: Some(ItemVersion { place: None, content: None }), ..stamped(0, Some("e-R")) }
}

/// `row`, shown by the folder as the cloud has it.
fn shown(row: Item) -> Item {
    let cloud = row.cloud.clone().unwrap();
    Item { local: Some(cloud.clone()), synced_place: cloud.place, synced_content: cloud.content, ..row }
}

/// What a listing says of the file `A`: in `parent_id`, under the item tag `item_tag`.
fn listed_file(item_id: &str, parent_id: Option<&str>, item_tag: &str) -> ListedItem {
    ListedItem {
        item_id: item_id.to_owned(),
        parent_id: parent_id.unwrap_or_default().to_owned(),
        kind: ItemKind::File,
        name: "a".into(),
        content: Some(ContentVersion::Hashed { size: 1, mtime: 1000, mtime_nsec: 0, hash: None, content_tag: None }),
        item_tag: Some(item_tag.into()),
        mime: None,
        placement: Placement::Placed,
        web_link_extension: None,
        shortcut_target: None,
    }
}

/// Whether what a page says an item is, is older than what was confirmed of it, a case
/// each: a row never stamped, or stamped when the fetch began or before, takes the page;
/// one stamped later takes it only when the page says what was confirmed, by its item tag.
#[test]
fn a_listed_version_is_outdated_for_a_row_stamped_later_unless_it_is_what_was_confirmed() {
    for (what, row, listed_item_tag, outdated) in [
        ("never stamped", stamped(0, Some("e-1")), Some("e-0"), false),
        ("stamped before the fetch began", stamped(4, Some("e-1")), Some("e-0"), false),
        ("stamped when the fetch began", stamped(5, Some("e-1")), Some("e-0"), false),
        ("stamped later, and the page says what was confirmed", stamped(6, Some("e-1")), Some("e-1"), false),
        ("stamped later, and the page says another version", stamped(6, Some("e-1")), Some("e-0"), true),
        ("stamped later, and the page gives no item tag", stamped(6, Some("e-1")), None, true),
        ("stamped later as removed", stamped(6, None), Some("e-0"), true),
        ("stamped later as removed, and the page gives no item tag", stamped(6, None), None, true),
    ] {
        let listed_item_tag = listed_item_tag.map(ItemTag::new);
        assert_eq!(is_listed_version_outdated(&row, 5, listed_item_tag.as_ref()), outdated, "{what}");
    }
}

/// Whether a removal a page says is older than what was confirmed of the item, a case
/// each: only for a row stamped after the fetch began that the cloud was confirmed to have.
#[test]
fn a_listed_removal_is_outdated_for_a_row_stamped_later_that_cloud_has() {
    for (what, row, outdated) in [
        ("never stamped", stamped(0, Some("e-1")), false),
        ("stamped when the fetch began", stamped(5, Some("e-1")), false),
        ("stamped later as removed", stamped(6, None), false),
        ("stamped later with a version", stamped(6, Some("e-1")), true),
    ] {
        assert_eq!(is_listed_removal_outdated(&row, 5), outdated, "{what}");
    }
}

/// What becomes of a listing's statement that the cloud has an item, a case each, from what
/// it says and the two rows it is about; a refusal comes before the guard.
#[test]
fn a_listed_item_is_written_outdated_or_refused_by_what_it_says_and_the_rows_it_is_about() {
    use ListedChangeOutcome::{Outdated, Refused, Written};
    use ListedChangeRefusal::{KindChanged, NoItemId, NoParent, PlacedInItself, RootGivenPlace};
    let (never_shown, directory, root) = (stamped(0, Some("e-1")), directory_row(), root_row());
    let file = shown(never_shown.clone());
    let a_directory = ListedItem { kind: ItemKind::Directory, content: None, ..listed_file("A", Some("D"), "e-2") };
    for (what, listed, row, parent_row, outcome) in [
        ("an item the store does not know, in a directory it does not know", listed_file("A", Some("D"), "e-2"), None, None, Written),
        ("an item the store does not know, in a directory it knows", listed_file("A", Some("D"), "e-2"), None, Some(&directory), Written),
        ("an item the store knows, in the root", listed_file("A", Some("R"), "e-2"), Some(&file), Some(&root), Written),
        ("a parent that was first mentioned and is listed now", ListedItem { item_id: "D".to_owned(), parent_id: "R".to_owned(), ..a_directory.clone() }, Some(&Item { cloud: None, cloud_item_tag: None, ..directory_row() }), Some(&root), Written),
        ("no id", listed_file("", Some("D"), "e-2"), None, Some(&directory), Refused(NoItemId)),
        ("no parent", listed_file("A", None, "e-2"), Some(&file), None, Refused(NoParent)),
        ("in itself", ListedItem { item_id: "D".to_owned(), ..a_directory.clone() }, Some(&directory), Some(&directory), Refused(PlacedInItself)),
        ("the root given a place", ListedItem { item_id: "R".to_owned(), ..a_directory.clone() }, Some(&root), Some(&directory), Refused(RootGivenPlace)),
        ("in a file: the file's inside", listed_file("B", Some("A"), "e-2"), None, Some(&file), Written),
        ("a file listed as a directory", a_directory.clone(), Some(&file), Some(&directory), Refused(KindChanged)),
        ("a directory listed as a file", listed_file("D", Some("R"), "e-2"), Some(&shown(directory.clone())), Some(&root), Refused(KindChanged)),
        ("a file the folder never showed, listed as a directory", a_directory.clone(), Some(&never_shown), Some(&directory), Written),
        ("a directory the folder never showed, listed as a file", listed_file("D", Some("R"), "e-2"), Some(&directory), Some(&root), Written),
        ("stamped after the fetch began, and another version listed", listed_file("A", Some("D"), "e-0"), Some(&stamped(6, Some("e-1"))), Some(&directory), Outdated),
        ("stamped after the fetch began, and what was confirmed listed", listed_file("A", Some("D"), "e-1"), Some(&stamped(6, Some("e-1"))), Some(&directory), Written),
        ("stamped when the fetch began", listed_file("A", Some("D"), "e-0"), Some(&stamped(5, Some("e-1"))), Some(&directory), Written),
        ("stamped later as removed, and listed", listed_file("A", Some("D"), "e-0"), Some(&stamped(6, None)), Some(&directory), Outdated),
        ("of another kind and stamped later: the refusal comes first", a_directory, Some(&shown(stamped(6, Some("e-1")))), Some(&directory), Refused(KindChanged)),
        ("in a directory whose removal was confirmed after the fetch began", listed_file("A", Some("D"), "e-2"), None, Some(&removed_directory_row(6)), Outdated),
        ("moved into such a directory", listed_file("A", Some("D"), "e-2"), Some(&file), Some(&removed_directory_row(6)), Outdated),
        ("in a directory whose removal was confirmed when the fetch began", listed_file("A", Some("D"), "e-2"), None, Some(&removed_directory_row(5)), Written),
        ("in a directory that was first mentioned, and never stamped", listed_file("A", Some("D"), "e-2"), None, Some(&removed_directory_row(0)), Written),
        ("in a directory stamped later that OneDrive has", listed_file("A", Some("D"), "e-2"), None, Some(&Item { confirmed_at_count: 6, ..directory_row() }), Written),
    ] {
        assert_eq!(decide_listed_item(&listed, row, parent_row, false, 5), outcome, "{what}");
    }
    let in_it = decide_listed_item(&listed_file("D", Some("R"), "e-2"), Some(&directory), Some(&root), true, 5);
    assert_eq!(in_it, Refused(KindChanged), "a directory the folder never showed in which something is here or was agreed on");
}

/// A web link listed of a directory's row is a file where the row takes the listed kind, and
/// otherwise a directory the folder cannot show, under the name without the extension: a case
/// each. What is no web link, and what is listed of no row, is as it was listed.
#[test]
fn a_web_link_listed_of_a_directory_the_folder_has_is_a_directory_it_cannot_show() {
    let web_link = |item_id: &str| ListedItem { name: "Notes.onenote.html".into(), web_link_extension: Some(".onenote.html".to_owned()), ..listed_file(item_id, Some("R"), "e-2") };
    let synced_not_here = Item { local: None, ..shown(directory_row()) };
    for (what, row, is_parent_here_or_agreed) in [
        ("shown", shown(directory_row()), false),
        ("removed here, its removal unsent", synced_not_here, false),
        ("never shown, with something of the folder's in it", directory_row(), true),
    ] {
        let fitted = fit_to_kind_of_row(web_link("D"), Some(&row), is_parent_here_or_agreed);
        assert_eq!((fitted.kind, fitted.name.to_str(), fitted.placement), (ItemKind::Directory, Some("Notes"), Placement::Skipped(SkipReason::Unsupported)), "{what}");
        assert_eq!((fitted.content, fitted.mime, fitted.web_link_extension), (None, None, None), "{what}");
        assert_eq!(fitted.item_tag, Some("e-2".into()), "{what}: the version listed, so that it is not asked for again");
    }
    let as_listed = |listed: ListedItem, row: Option<Item>| {
        let (kind, name, placement) = (listed.kind, listed.name.clone(), listed.placement);
        let fitted = fit_to_kind_of_row(listed, row.as_ref(), false);
        (fitted.kind, fitted.name, fitted.placement) == (kind, name, placement)
    };
    assert!(as_listed(web_link("D"), Some(directory_row())), "the row takes the kind");
    assert!(as_listed(web_link("N"), None));
    assert!(as_listed(web_link("A"), Some(shown(stamped(0, Some("e-1"))))), "a file's row");
    assert!(as_listed(listed_file("D", Some("R"), "e-2"), Some(shown(directory_row()))), "no web link: refused as before");
}

/// What becomes of a listing's statement that an item is gone, a case each.
#[test]
fn a_listed_removal_is_written_outdated_or_refused_by_the_row_it_is_about() {
    use LeftToReadAgain::{Nothing, Something};
    use ListedChangeOutcome::{Outdated, Refused, Written};
    for (what, item_id, row, left_below, outcome) in [
        ("an item the store does not know", "A", None, Nothing, Written),
        ("an item the store knows", "A", Some(stamped(0, Some("e-1"))), Nothing, Written),
        ("stamped when the fetch began", "A", Some(stamped(5, Some("e-1"))), Nothing, Written),
        ("stamped later as removed: the removal is what was confirmed", "A", Some(stamped(6, None)), Nothing, Written),
        ("stamped later with a version", "A", Some(stamped(6, Some("e-1"))), Nothing, Outdated),
        ("a directory with a row below it left to be read again: whole or not at all", "D", Some(directory_row()), Something, Outdated),
        ("the same of a row whose removal was confirmed", "A", Some(stamped(6, None)), Something, Outdated),
        ("no id", "", None, Nothing, Refused(ListedChangeRefusal::NoItemId)),
        ("the root", "R", Some(root_row()), Nothing, Refused(ListedChangeRefusal::RootListedGone)),
        ("the root, with a row below it left", "R", Some(root_row()), Something, Refused(ListedChangeRefusal::RootListedGone)),
    ] {
        assert_eq!(decide_listed_removal(item_id, row.as_ref(), 5, left_below), outcome, "{what}");
    }
}

/// What becomes of a listing's statement of the drive's root, a case each.
#[test]
fn a_listed_root_is_written_or_refused_by_the_row_that_has_its_id() {
    use ListedChangeOutcome::{Refused, Written};
    let first_mention = Item { cloud: None, cloud_item_tag: None, ..directory_row() };
    let shown = Item { local: Some(ItemVersion { place: Some(place(ROOT, "D")), content: None }), ..directory_row() };
    for (what, root_item_id, holder, outcome) in [
        ("no row has the id", "R", None, Written),
        ("row 1 has the id", "R", Some(root_row()), Written),
        ("a directory the folder does not show has the id, as a parent named before the root", "D", Some(first_mention), Written),
        ("no id", "", None, Refused(ListedChangeRefusal::NoItemId)),
        ("a file has the id", "A", Some(stamped(0, Some("e-1"))), Refused(ListedChangeRefusal::RootIdOfAnotherItem)),
        ("a directory the folder shows has the id", "D", Some(shown), Refused(ListedChangeRefusal::RootIdOfAnotherItem)),
    ] {
        assert_eq!(decide_listed_root(root_item_id, holder.as_ref()), outcome, "{what}");
    }
}

/// A file listed with no valid size stays as the folder has it only where the row says the size of that
/// very content, and that the cloud gave it.
#[test]
fn a_file_listed_with_no_valid_size_has_the_one_its_row_knows_of_the_same_content() {
    let content = |size: u64, content_tag: Option<&str>| Some(ContentVersion::Hashed { size, mtime: 2000, mtime_nsec: 0, hash: Some("h".into()), content_tag: content_tag.map(Into::into) });
    let no_valid_size = Placement::Skipped(SkipReason::NoValidSize);
    let sizeless = |content_tag: Option<&str>| ListedItem { content: content(0, content_tag), placement: no_valid_size, ..listed_file("A", Some("D"), "e-2") };
    let row = |size: u64, content_tag: Option<&str>, placement: Placement| Item { cloud: Some(ItemVersion { place: Some(place(ROOT, "a")), content: content(size, content_tag) }), placement, ..stamped(0, Some("e-1")) };
    for (what, listed, row, size, placement) in [
        ("the same content", sizeless(Some("c-1")), Some(row(7, Some("c-1"), Placement::Placed)), 7, Placement::Placed),
        ("another content", sizeless(Some("c-2")), Some(row(7, Some("c-1"), Placement::Placed)), 0, no_valid_size),
        ("no content tag on either", sizeless(None), Some(row(7, None, Placement::Placed)), 0, no_valid_size),
        ("no row", sizeless(Some("c-1")), None, 0, no_valid_size),
        ("a row with nothing in the cloud", sizeless(Some("c-1")), Some(Item { cloud: None, ..row(7, Some("c-1"), Placement::Placed) }), 0, no_valid_size),
        ("a row whose size is none", sizeless(Some("c-1")), Some(row(0, Some("c-1"), no_valid_size)), 0, no_valid_size),
        ("a row not shown for another reason, whose size may be none", sizeless(Some("c-1")), Some(row(0, Some("c-1"), Placement::Skipped(SkipReason::NameTooLong))), 0, no_valid_size),
        ("a size the listing gives", ListedItem { content: content(9, Some("c-1")), ..listed_file("A", Some("D"), "e-2") }, Some(row(7, Some("c-1"), Placement::Placed)), 9, Placement::Placed),
    ] {
        let kept = keep_known_size(listed.clone(), row.as_ref());
        assert_eq!((kept.content.as_ref().map(ContentVersion::size), kept.placement), (Some(size), placement), "{what}");
        let but_for_the_size = ListedItem { content: listed.content.clone(), placement: listed.placement, ..kept.clone() };
        assert_eq!((but_for_the_size, kept.content.map(|content| content.mtime())), (listed.clone(), listed.content.map(|content| content.mtime())), "{what}: the rest is as listed");
    }
}

/// The cloud file system an item is of from a page on, a case each: the folder `T` of the row 3
/// holds the folder `B` of the row 4, which is shared by itself, and `U` of the row 5 is beside it.
#[test]
fn a_listed_item_is_of_the_file_system_inside_its_directory_and_the_inner_folders_is_left_to_it() {
    let [outer, inner, beside] = [2, 3, 4].map(CloudFileSystemId::new);
    let shared = |id: CloudFileSystemId, folder: &str, shown_at: i64, inside: Option<CloudFileSystemId>| CloudFileSystem { id, folder: reference(folder), shown_at: LocalItemId::new(shown_at), inside };
    let file_systems = CloudFileSystems::new(vec![shared(CloudFileSystemId::OWN, "R", 1, None), shared(outer, "T", 3, None), shared(inner, "B", 4, Some(outer)), shared(beside, "U", 5, None)]);
    let item_of = |file_system: CloudFileSystemId| Item { cloud_file_system: file_system, ..stamped(0, Some("e-1")) };
    // The directory a folder is shown at, which is of the account's own, and one in that folder.
    let shown_at = |row: i64| Item { local_item_id: LocalItemId::new(row), ..directory_row() };
    let directory_in = |file_system: CloudFileSystemId| Item { local_item_id: LocalItemId::new(9), cloud_file_system: file_system, ..directory_row() };
    for (what, listed, row, parent_row, of) in [
        ("no row has the directory", outer, Some(item_of(inner)), None, Some(outer)),
        ("in the listed folder", outer, None, Some(shown_at(3)), Some(outer)),
        ("in a directory of it", outer, Some(item_of(outer)), Some(directory_in(outer)), Some(outer)),
        ("the inner folder's own listing", inner, Some(item_of(inner)), Some(shown_at(4)), Some(inner)),
        ("new in the inner folder, named by the outer", outer, None, Some(shown_at(4)), Some(inner)),
        ("new in a directory of the inner folder, named by the outer", outer, None, Some(directory_in(inner)), Some(inner)),
        ("of the inner folder already, named by the outer", outer, Some(item_of(inner)), Some(shown_at(4)), None),
        ("of the inner folder already, in a directory of it", outer, Some(item_of(inner)), Some(directory_in(inner)), None),
        ("moved from the outer folder into the inner, named by the outer", outer, Some(item_of(outer)), Some(shown_at(4)), Some(inner)),
        ("moved from the inner folder to the outer, named by the outer", outer, Some(item_of(inner)), Some(shown_at(3)), Some(outer)),
        ("in a directory that comes from the folder beside, not named yet", outer, Some(item_of(beside)), Some(directory_in(beside)), Some(beside)),
        ("moved from the folder beside", outer, Some(item_of(beside)), Some(directory_in(outer)), Some(outer)),
        ("in the account's own files", CloudFileSystemId::OWN, None, Some(root_row()), Some(CloudFileSystemId::OWN)),
    ] {
        assert_eq!(decide_file_system(&file_systems, listed, row.as_ref(), parent_row.as_ref()), of, "{what}");
    }
}
