use k1drive_text::CloudService;
use super::{activity_text, decide_go_on_answer, decide_go_on_question, forget_question_text, is_forget_asked, needs_attention_text, paused_now_text, remove_question_text, unsent_warning_text, GoOnAnswer, GoOnQuestion, NO_TERMINAL_TO_ASK, QUESTION_NOT_ANSWERED};
use crate::text::files::{folders_unread_text, pin_text, PLAIN_PREFIX};
use crate::text::formats::{local_time, warning_text};

/// A command that did what it was asked in a folder whose state is `error` names the folder,
/// when the account has one, and says why it needs attention.
#[test]
fn a_folder_in_error_is_named_with_what_is_wrong() {
    assert_eq!(
        needs_attention_text("/home/u/OneDrive", "recovery left 1 file"),
        "the sync folder /home/u/OneDrive needs attention: recovery left 1 file"
    );
    assert_eq!(needs_attention_text("", "recovery left 1 file"), "the sync folder needs attention: recovery left 1 file");
}

/// A path command whose folders cannot be read afterwards still says what it did, with the
/// plain command where it suggests one, and the failed read is a warning.
#[test]
fn what_a_path_command_did_is_said_though_the_folders_cannot_be_read() {
    assert_eq!(
        pin_text(2, PLAIN_PREFIX),
        "Kept on this device. 2 files are downloading (`k1drivectl sync transfers`)."
    );
    assert_eq!(
        warning_text(&folders_unread_text("the connection is closed")),
        "warning: done, but the sync folders could not be read afterwards, so whether one needs attention was not \
         checked: the connection is closed"
    );
}

#[test]
fn a_pause_says_when_it_ends() {
    assert_eq!(paused_now_text(None, "k1drivectl"), "Paused until `k1drivectl sync resume`.");
    assert_eq!(paused_now_text(Some(0), "k1drivectl"), format!("Paused until {}.", local_time(0)));
}

/// Before a Forget and a removal of an account: nothing is said of no unsent change, the
/// count is said in the singular and the plural, and a count that cannot be read is said
/// with why.
#[test]
fn the_unsent_changes_are_said_with_their_count_and_none_is_not_said() {
    let kinds = "new or changed files and folders, renames, deletions";
    assert_eq!(unsent_warning_text(Ok(0), CloudService::OneDrive), None);
    assert_eq!(unsent_warning_text(Ok(1), CloudService::OneDrive), Some(format!("1 item is waiting to be sent to OneDrive: {kinds}. If you go on, it is not sent.")));
    assert_eq!(unsent_warning_text(Ok(12), CloudService::OneDrive), Some(format!("12 items are waiting to be sent to OneDrive: {kinds}. If you go on, they are not sent.")));
    assert_eq!(
        unsent_warning_text(Err("the daemon does not answer"), CloudService::OneDrive).as_deref(),
        Some("Could not read how many items are waiting to be sent to OneDrive (the daemon does not answer); if you go on, any that are waiting are not sent.")
    );
    assert_eq!(unsent_warning_text(Ok(1), CloudService::GoogleDrive), Some(format!("1 item is waiting to be sent to Google Drive: {kinds}. If you go on, it is not sent.")));
}

/// Before its question a Forget says what the folder is left as, and that it is registered
/// again only empty; a removal says the account is signed out, with its folder or without one.
#[test]
fn the_question_says_what_the_forget_or_the_removal_leaves() {
    let forget = forget_question_text("/home/u/OneDrive", CloudService::OneDrive);
    assert!(forget.starts_with("K1Drive stops syncing /home/u/OneDrive. The files downloaded so far, and your own, stay there as local files"), "{forget}");
    assert!(forget.contains("the rest are only in OneDrive") && forget.ends_with("To sync again, register an empty folder."), "{forget}");
    let remove = remove_question_text("Home", "/home/u/OneDrive", CloudService::GoogleDrive);
    assert!(remove.starts_with("K1Drive stops syncing /home/u/OneDrive and signs out of Home."), "{remove}");
    assert!(remove.ends_with("Nothing in Google Drive is deleted."), "{remove}");
    assert_eq!(remove_question_text("Home", "", CloudService::OneDrive), "K1Drive signs out of Home and forgets it on this computer. Nothing in OneDrive is deleted.");
}

/// `sync forget` asks only where something of the folder may be on this computer: not with no
/// folder recorded, nor once the folder is gone from its path; a path that could not be read
/// is asked about.
#[test]
fn a_forget_asks_only_where_the_folder_may_be_here() {
    assert!(!is_forget_asked(Some(""), false));
    assert!(is_forget_asked(Some("/home/u/OneDrive"), false));
    assert!(!is_forget_asked(Some("/home/u/OneDrive"), true), "a folder deleted is forgotten unasked");
    assert!(is_forget_asked(None, false), "a path the daemon did not give is asked about");
}

/// `--yes` skips the question whatever the input is; without it the question is asked of a
/// terminal alone, and with no terminal the command fails with a text that names `--yes`.
#[test]
fn the_question_is_skipped_by_yes_and_asked_of_a_terminal_alone() {
    assert_eq!(decide_go_on_question(true, true), GoOnQuestion::Skipped);
    assert_eq!(decide_go_on_question(true, false), GoOnQuestion::Skipped, "a script that passed --yes");
    assert_eq!(decide_go_on_question(false, true), GoOnQuestion::Asked);
    assert_eq!(decide_go_on_question(false, false), GoOnQuestion::NoTerminal, "nothing is read from an input that is no terminal");
    assert!(NO_TERMINAL_TO_ASK.contains("--yes") && QUESTION_NOT_ANSWERED.contains("--yes"));
}

/// Only "y" and "yes" go on; anything else changes nothing; an input that ended is no
/// answer at all.
#[test]
fn only_y_and_yes_go_on_and_an_input_that_ended_is_no_answer() {
    for line in ["y\n", "Y\n", "yes\n", " YES \n", "y"] {
        assert_eq!(decide_go_on_answer(Some(line)), GoOnAnswer::GoOn, "{line:?}");
    }
    for line in ["n\n", "N\n", "no\n", "\n", "", "yes please\n", "да\n"] {
        assert_eq!(decide_go_on_answer(Some(line)), GoOnAnswer::Declined, "{line:?}");
    }
    assert_eq!(decide_go_on_answer(None), GoOnAnswer::NotAnswered, "Ctrl-D, or a pipe that ended");
}

/// `sync activity` says where a moved item was; of a conflict, the copy that was kept.
#[test]
fn the_activity_says_where_a_moved_item_was_and_which_copy_was_kept() {
    let event = |kind: &str, path: &str, detail: &str| k1drive_dbus::rows::Event { at: 0, kind: kind.to_owned(), path: path.to_owned(), detail: detail.to_owned() };
    let events = [event("moved", "/r/b.txt", "/r/a.txt"), event("cloud-moved", "/r/d.txt", "/r/c.txt"), event("moved", "/r/e.txt", ""), event("conflict", "/r/f.txt", "/r/f-pc.txt")];
    let out = activity_text(&events, CloudService::OneDrive);
    let ends = ["/r/b.txt  (was /r/a.txt)", "/r/d.txt  (was /r/c.txt)", "/r/e.txt", "/r/f.txt  (/r/f-pc.txt)"];
    for (line, end) in out.lines().zip(ends) {
        assert!(line.ends_with(end), "{out}");
    }
    assert_eq!(out.lines().count(), ends.len());
}

/// `sync activity` says of a directory that could not be removed here, and of a name
/// OneDrive holds with an item that cannot be shown here, why, and what to do; every other
/// kind keeps its detail, or none.
#[test]
fn the_activity_says_why_a_directory_was_not_removed_or_a_name_cannot_be_used_here() {
    let event = |kind: &str, path: &str, detail: &str| k1drive_dbus::rows::Event { at: 0, kind: kind.to_owned(), path: path.to_owned(), detail: detail.to_owned() };
    let out = activity_text(&[event("not-removed-here", "/r/Notebooks", ""), event("uploaded", "/r/a.txt", "3 KB"), event("removed", "/r/b.txt", "")], CloudService::OneDrive);
    let lines: Vec<&str> = out.lines().collect();
    assert!(
        lines[0].ends_with("not-removed-here  /r/Notebooks  (cannot be removed here. It holds items that can't be shown in the folder. Remove it in OneDrive.)"),
        "{out}"
    );
    // In a folder shared with the account, nobody is sent to delete the owner's items.
    let shared = activity_text(&[event("not-removed-here", "/r/Trips/plans", "shared"), event("not-removed-here", "/r/Trips/old", "shown-at-shortcut: /r/Inner")], CloudService::OneDrive);
    let shared: Vec<&str> = shared.lines().collect();
    assert!(
        shared[0].ends_with("/r/Trips/plans  (cannot be removed here. It holds the owner's items that can't be shown in the folder. Deleting it in OneDrive deletes them for everyone.)"),
        "{shared:?}"
    );
    assert!(
        shared[1].ends_with("/r/Trips/old  (cannot be removed here. It holds a folder that is shown at its own shortcut, /r/Inner. Deleting it in OneDrive deletes that folder for everyone.)"),
        "{shared:?}"
    );
    assert!(lines[1].ends_with("/r/a.txt  (3 KB)"), "{out}");
    // A name OneDrive holds with an item not shown under it: why, with the item's reason, and what to do.
    let taken = activity_text(&[event("name-taken-in-onedrive", "/r/Documents/IT", "onenote")], CloudService::OneDrive);
    assert!(
        taken.trim_end().ends_with(
            "name-taken-in-onedrive  /r/Documents/IT  (cannot be used here. OneDrive has an item of this name, not shown under it in the folder. A OneNote notebook, shown here as a file: its name and .onenote.html. Rename it in OneDrive to use the name.)"
        ),
        "{taken}"
    );
    // In a folder shared with the account, nobody is sent to rename the owner's item.
    let taken = activity_text(&[event("name-taken-in-onedrive", "/r/Trips/IT", "in-shared-folder: unsupported")], CloudService::OneDrive);
    assert!(
        taken.trim_end().ends_with(
            "/r/Trips/IT  (cannot be used here. The owner has an item of this name, not shown under it in the folder. It is neither a file nor a folder K1Drive can show. Renaming it in OneDrive renames it for everyone.)"
        ),
        "{taken}"
    );
    assert!(lines[2].ends_with("/r/b.txt"), "{out}");
    // A download that failed: why, the code's sentence; one stored before codes, as it was.
    let failed = activity_text(&[event("failed", "/r/big.iso", "no-disk-space"), event("failed", "/r/old.iso", "not enough disk space")], CloudService::OneDrive);
    let lines: Vec<&str> = failed.lines().collect();
    assert!(lines[0].ends_with("failed      /r/big.iso  (This computer's disk is full.)"), "{failed}");
    assert!(lines[1].ends_with("failed      /r/old.iso  (not enough disk space)"), "{failed}");
}
