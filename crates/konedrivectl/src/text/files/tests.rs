use crate::text::accounts::removed_text;
use konedrive_dbus::rows::{Conflict, Freed};

/// `sync conflicts` names the file and the copy kept beside it; `account remove` says what
/// it deleted and that the folder stays.
#[test]
fn a_conflict_is_listed_with_the_copy_kept_beside_the_file() {
    let conflicts = [Conflict { at: 0, original: "/home/u/OneDrive/d.txt".to_owned(), kept: "/home/u/OneDrive/d-fedora.txt".to_owned(), how: "copy".to_owned() }];
    let listed = super::conflicts_text(&conflicts);
    assert!(listed.starts_with("/home/u/OneDrive/d.txt\n    changed here and in OneDrive: yours is kept beside it as /home/u/OneDrive/d-fedora.txt, "), "{listed}");
    assert_eq!(super::conflicts_text(&[]), "No conflicts.\n");
    assert!(removed_text("Home", "").contains("It had no folder."));
    assert!(removed_text("Home", "/home/u/OneDrive").contains("Kept: the folder /home/u/OneDrive"));
}

/// The path refused travels inside the daemon's sentences (issue #232):
/// what the daemon writes is read back here, so a sentence reworded on
/// one side fails this test.
#[test]
fn the_daemons_sentences_are_read_back() {
    use std::path::Path;

    use konedrived::account_folder::SyncError;

    let pinned = konedrived::account_folder::pins::refusal(Path::new("/f/Docs/a b.txt"));
    assert_eq!(pinned, "/f/Docs/a b.txt is pinned: unpin it first");
    assert_eq!(super::pinned_path(&pinned), Some("/f/Docs/a b.txt"));
    assert_eq!(super::refused_path_of("org.konedrive.Error.NotAllowed", &pinned), Some("/f/Docs/a b.txt"));

    let waiting = SyncError::NotUploaded("/f/B/y".into()).to_string();
    assert_eq!(super::refused_path_of("org.konedrive.Error.NotUploaded", &waiting), Some("/f/B/y"));
    let no_page = SyncError::NotInOneDrive("/f/B/y".into()).to_string();
    assert_eq!(super::refused_path_of("org.konedrive.Error.NotUploaded", &no_page), Some("/f/B/y"));
    assert_eq!(super::refused_path_of("org.konedrive.Error.Failed", &waiting), None, "only the two refusals name a path");
}

/// `sync skipped` says of an item that is still on this computer that it
/// is, and what keeps it; of one that is not here it says only why the
/// folder cannot hold it.
#[test]
fn an_item_that_is_still_here_says_what_keeps_it() {
    use konedrive_dbus::rows::NotInFolder;
    let line = |path: &str, waits: &str| NotInFolder {
        path: path.to_owned(),
        reason: "name-too-long".to_owned(),
        waits: waits.to_owned(),
        here: if waits.is_empty() { String::new() } else { "/home/u/OneDrive/docs-fedora".to_owned() },
    };
    let listed = crate::text::folder::skipped_text(&[line("/home/u/OneDrive/gone", ""), line("/home/u/OneDrive/long", "uploads:2")], false);
    assert_eq!(
        listed,
        "/home/u/OneDrive/gone\n    The name is longer than Linux allows (255 bytes; a Cyrillic letter takes two).\n\
         /home/u/OneDrive/long\n    The name is longer than Linux allows (255 bytes; a Cyrillic letter takes two).\n    \
         Still on this computer: 2 changes in it wait to be uploaded.\n    It is at /home/u/OneDrive/docs-fedora.\n"
    );
    let said = |waits: &str| super::still_here_text(waits).unwrap();
    assert_eq!(super::still_here_text(""), None);
    assert_eq!(said("uploads:1"), "Still on this computer: 1 change in it waits to be uploaded.");
    assert_eq!(said("open-for-writing:/home/u/OneDrive/docs/new.txt"), "Still on this computer: /home/u/OneDrive/docs/new.txt is open in a program.");
    assert_eq!(said("cycle"), said("a-word-of-a-newer-daemon:x"));
}

/// `sync free` says what it freed, and why the files it left stayed: never a pin, which the
/// free-up took off first.
#[test]
fn a_free_up_says_what_it_freed_and_why_files_stayed() {
    assert_eq!(super::free_text(&Freed { files: 0, bytes: 0, pinned: 0 }), "Nothing here was downloaded, so there was nothing to free up.");
    assert_eq!(super::free_text(&Freed { files: 2, bytes: 2048, pinned: 0 }), "Freed 2 files (2.0 KiB).");
    assert_eq!(
        super::free_text(&Freed { files: 0, bytes: 0, pinned: 1 }),
        "Nothing was freed up. 1 file was kept on this device: being downloaded, open for writing, or changed here and not uploaded yet."
    );
}

/// `sync versions` prints one aligned line a revision under the header, the first marked
/// current, "—" for what OneDrive did not say, and a name that holds a line break on its line.
#[test]
fn revisions_are_listed_newest_first_with_the_current_one_marked() {
    use konedrive_dbus::rows::FileRevision;
    let at = crate::text::formats::local_time(1_772_359_200);
    let revisions = [
        FileRevision { id: "12.0".to_owned(), modified_at: 1_772_359_200, modified_by: "Ann\nLee".to_owned(), size: 2048 },
        FileRevision { id: "3.0".to_owned(), modified_at: 0, modified_by: String::new(), size: -1 },
    ];
    let dash = "—";
    let header = format!("{:<7}  {:<w$}  {:<11}  Bytes", "Version", "Modified", "Modified by", w = at.chars().count());
    let first = format!("{:<7}  {at}  {:<11}   2048  current", "12.0", "Ann Lee");
    let second = format!("{:<7}  {dash:<w$}  {dash:<11}  {dash:>5}", "3.0", w = at.chars().count());
    assert_eq!(super::revisions_text(&revisions), format!("{header}\n{first}\n{second}\n"));
    assert_eq!(super::revisions_text(&[]), "OneDrive keeps no versions of this file.\n");
}

/// `sync restore-version` restores an earlier revision alone: the current one and an id the
/// file has no revision under are told, and nothing is asked.
#[test]
fn a_restore_names_an_earlier_revision() {
    use super::{decide_revision_choice, revision_choice_text, RevisionChoice};
    use konedrive_dbus::rows::FileRevision;
    let revision = |id: &str| FileRevision { id: id.to_owned(), modified_at: 0, modified_by: String::new(), size: -1 };
    let revisions = [revision("3.0"), revision("2.0"), revision("1.0")];
    assert_eq!(decide_revision_choice(&revisions, "2.0"), RevisionChoice::Earlier);
    assert_eq!(decide_revision_choice(&revisions, "1.0"), RevisionChoice::Earlier);
    assert_eq!(decide_revision_choice(&revisions, "3.0"), RevisionChoice::Current);
    assert_eq!(decide_revision_choice(&revisions, "9.0"), RevisionChoice::NotListed);
    assert_eq!(decide_revision_choice(&[], "1.0"), RevisionChoice::NotListed);
    assert_eq!(revision_choice_text(RevisionChoice::Earlier, "/r/a.odt", "2.0"), None);
    assert_eq!(
        revision_choice_text(RevisionChoice::Current, "/r/a.odt", "3.0").unwrap(),
        "version 3.0 is the current content of /r/a.odt already, so there is nothing to restore"
    );
    assert!(revision_choice_text(RevisionChoice::NotListed, "/r/a.odt", "9.0").unwrap().starts_with("/r/a.odt has no version 9.0 in OneDrive."));
}
