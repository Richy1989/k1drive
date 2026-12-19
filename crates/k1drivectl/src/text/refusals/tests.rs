use k1drive_dbus::RefusalValues;

use super::{account_refusal_text, dev_refusal_text, refusal_text, refusal_text_in, refusal_text_with, AccountAction, Context, SyncAction};

/// `account mode`, `account consent` and `export-access-token --read-write` explain each refusal
/// by its name (`docs/design/desktop.md` §2.4): a signed-out or read-only account, and, for the
/// token alone, a drive `write_test_drive_ids` does not list.
#[test]
fn a_refused_mode_is_explained_by_its_name() {
    let prefix = "k1drivectl --account Test";
    let signed_out = account_refusal_text(AccountAction::SetMode("Test", "read-write", prefix), Some("io.github.kartas39.K1Drive.Error.NotSignedIn"), "x");
    assert!(signed_out.contains("`k1drivectl --account Test login`"), "{signed_out}");
    let other = account_refusal_text(AccountAction::SetMode("Test", "read-write", prefix), Some("io.github.kartas39.K1Drive.Error.Failed"), "config.toml cannot be written");
    assert_eq!(other, "Test was not switched to read-write: config.toml cannot be written");
    let consent = |name: &str| account_refusal_text(AccountAction::AllFilesConsent("Work", prefix), Some(name), "config.toml cannot be read");
    let signed_out = consent("io.github.kartas39.K1Drive.Error.NotSignedIn");
    assert!(signed_out.contains("not signed in") && signed_out.contains("`k1drivectl --account Test login`"), "{signed_out}");
    assert_eq!(consent("io.github.kartas39.K1Drive.Error.Failed"), "cannot allow access to all files for Work: config.toml cannot be read");
    let read_only = dev_refusal_text(Some("io.github.kartas39.K1Drive.Error.ModeNotGranted"), "read-only", prefix);
    assert!(read_only.contains("`k1drivectl --account Test account mode read-write`"), "{read_only}");
    let unlisted = dev_refusal_text(Some("io.github.kartas39.K1Drive.Error.WritesNotAllowed"), "x", prefix);
    assert!(unlisted.contains("write_test_drive_ids") && unlisted.contains("Without --read-write"), "{unlisted}");
    assert!(!unlisted.contains("can be read-write"), "the list is about the token only: {unlisted}");
}

/// `Files` refuses a path in no account's folder `OutsideRoot`: with no
/// folder at all, that is said as `NoRoot` is; with folders, they are named.
#[test]
fn a_path_in_no_folder_is_told_which_folders_there_are() {
    let outside = |folders: &[String]| {
        let context = Context { folders, ..Context::default() };
        refusal_text_in(SyncAction::Hydrate("/tmp/x"), Some("io.github.kartas39.K1Drive.Error.OutsideRoot"), "", context)
    };
    assert!(outside(&[]).contains("no sync folder is registered"), "{}", outside(&[]));
    let two = ["/home/u/OneDrive".to_owned(), "/home/u/Family".to_owned()];
    let text = outside(&two);
    assert!(text.contains("/home/u/OneDrive, /home/u/Family"), "{text}");
}

/// An upload-queue command refused for want of a folder is told to register one; refused because
/// the folder is not up, it is told why the refusal says, and where to look; refused because
/// its sync is not running, the daemon's message, whole.
#[test]
fn an_upload_queue_command_is_told_to_register_only_when_there_is_no_folder() {
    let context = Context { root: "/home/u/OneDrive", prefix: "k1drivectl --account Test", ..Context::default() };
    let told = |action, name: &str, message, why: Option<&str>| {
        let values = RefusalValues { path: None, why: why.map(str::to_owned) };
        refusal_text_with(action, Some(name), message, &values, context)
    };
    for action in [SyncAction::UploadQueue, SyncAction::Pause, SyncAction::Refresh] {
        let none = told(action, "io.github.kartas39.K1Drive.Error.NoRoot", "no sync root is registered", None);
        assert!(none.contains("no sync folder is registered") && none.contains("sync register"), "{none}");
        let waiting =
            told(action, "io.github.kartas39.K1Drive.Error.NotUp", "the folder is not up: its mount could not be served", Some("its mount could not be served"));
        assert_eq!(
            waiting,
            "the sync folder (/home/u/OneDrive) is not up, so the command could not go ahead: its mount could not be \
             served. `k1drivectl --account Test sync status` shows its state; `k1drivectl --account Test sync forget` \
             takes the folder away, and leaves its files as they are"
        );
    }
    // A `Refresh` that tried to bring the folder up says so.
    let why = "bringing it up was tried just now and failed: errno 5";
    let said = format!("the folder is not up: {why}");
    let tried = told(SyncAction::Refresh, "io.github.kartas39.K1Drive.Error.NotUp", &said, Some(why));
    assert!(tried.contains(&format!("could not go ahead: {why}.")), "{tried}");
    // A sync that is not running: the message is the whole of it, and nothing is cut from it.
    let stopped = told(SyncAction::Pause, "io.github.kartas39.K1Drive.Error.NotUp", "the folder's sync is not running: the cause", None);
    assert!(stopped.contains("could not go ahead: the folder's sync is not running: the cause."), "{stopped}");
    // With nothing said at all.
    let bare = told(SyncAction::Pause, "io.github.kartas39.K1Drive.Error.NotUp", "", None);
    assert!(bare.starts_with("the sync folder (/home/u/OneDrive) is not up, so nothing was done."), "{bare}");
}

/// The answer for what was removed in a shared folder, at a path that is none.
#[test]
fn an_answer_at_a_path_that_is_no_shared_folder_says_where_to_look() {
    let context = Context { root: "/home/u/OneDrive", prefix: "k1drivectl", ..Context::default() };
    for name in ["org.freedesktop.DBus.Error.InvalidArgs", "io.github.kartas39.K1Drive.Error.OutsideRoot", "io.github.kartas39.K1Drive.Error.NotManaged"] {
        assert_eq!(
            refusal_text_with(SyncAction::AnswerRemovals("/home/u/OneDrive/own"), Some(name), "the daemon's words", &RefusalValues::default(), context),
            "/home/u/OneDrive/own is not a folder shared with you (/home/u/OneDrive). `k1drivectl sync status` names those in which something removed waits for your answer",
            "{name}"
        );
    }
}

/// Being signed out gets its own sentence, distinct from a locked secret store
/// or a network error, which keep the daemon's own message: the fix for
/// each is different, so folding them into one generic sentence would
/// hide which one applies.
#[test]
fn dev_refusal_text_distinguishes_signed_out_from_other_failures() {
    let signed_out = dev_refusal_text(Some("io.github.kartas39.K1Drive.Error.NotSignedIn"), "nobody is signed in", "k1drivectl");
    assert!(signed_out.to_lowercase().contains("signed in"), "{signed_out}");

    let locked = dev_refusal_text(Some("io.github.kartas39.K1Drive.Error.Failed"), "secret storage is locked", "k1drivectl");
    assert!(locked.contains("secret storage is locked"), "{locked}");
    assert!(
        !locked.to_lowercase().contains("are you signed in"),
        "a locked secret store is not the same thing as being signed out: {locked}"
    );

    let network = dev_refusal_text(
        Some("io.github.kartas39.K1Drive.Error.Failed"),
        "Microsoft rejected the token refresh: invalid_client: bad request",
        "k1drivectl",
    );
    assert!(network.contains("Microsoft rejected the token refresh"), "{network}");

    // A name from outside `io.github.kartas39.K1Drive.Error` is not mistaken for
    // `NotSignedIn` just because the detail happens to mention signing in.
    let bus_error = dev_refusal_text(Some("org.freedesktop.DBus.Error.NoReply"), "no reply", "k1drivectl");
    assert!(!bus_error.to_lowercase().contains("are you signed in"), "{bus_error}");
}

/// The name decides, never the message. A refusal named
/// `ModifiedLocally` whose message happens to read like `NotHydrated`'s
/// must still be explained as edits that would be lost — matching on
/// the prose is exactly what a named error exists to replace.
#[test]
fn a_refusal_is_explained_by_its_name_not_its_message() {
    let text = refusal_text(
        SyncAction::Dehydrate("/r/doc.bin"),
        Some("io.github.kartas39.K1Drive.Error.ModifiedLocally"),
        "the file is being downloaded",
        "/r",
    );
    assert!(text.contains("lose your edits"), "{text}");
    assert!(!text.contains("cannot be freed yet"), "{text}");

    let text = refusal_text(
        SyncAction::Dehydrate("/r/doc.bin"),
        Some("io.github.kartas39.K1Drive.Error.NotHydrated"),
        "the file was modified locally",
        "/r",
    );
    assert!(text.contains("cannot be freed yet"), "{text}");
    assert!(!text.contains("lose your edits"), "{text}");
}

/// A name from outside `io.github.kartas39.K1Drive.Error` — the bus's own, say — is
/// not mistaken for one of ours even when its last component matches.
#[test]
fn only_names_under_the_k1drive_prefix_are_ours() {
    let text = refusal_text(
        SyncAction::Hydrate("/r/doc.bin"),
        Some("org.freedesktop.DBus.Error.InUse"),
        "something else entirely",
        "/r",
    );
    assert_eq!(text, "downloading /r/doc.bin failed: something else entirely");
}

/// The same folder asked for again is not "use this one instead".
#[test]
fn registering_the_folder_that_is_already_registered_says_so() {
    let text = refusal_text(
        SyncAction::Register("/home/u/OneDrive"),
        Some("io.github.kartas39.K1Drive.Error.AlreadyRegistered"),
        "a sync root is already registered; forget it first",
        "/home/u/OneDrive",
    );
    assert!(text.contains("already the sync folder"), "{text}");
    assert!(!text.contains("instead"), "{text}");

    let text = refusal_text(
        SyncAction::Register("/home/u/Other"),
        Some("io.github.kartas39.K1Drive.Error.AlreadyRegistered"),
        "a sync root is already registered; forget it first",
        "/home/u/OneDrive",
    );
    assert!(text.contains("To use /home/u/Other instead"), "{text}");
}

/// A folder that is not empty and one that holds another account's files are told apart by
/// the name alone: the folder itself is never read.
#[test]
fn a_registration_refused_for_another_accounts_files_says_whose_they_are() {
    let told = |name: &str| refusal_text(SyncAction::Register("/home/u/Old"), Some(name), "whatever the daemon says", "");
    let not_empty = told("io.github.kartas39.K1Drive.Error.NotEmpty");
    assert!(not_empty.starts_with("/home/u/Old is not empty."), "{not_empty}");
    assert!(!not_empty.contains("another OneDrive account"), "{not_empty}");
    let foreign = told("io.github.kartas39.K1Drive.Error.ForeignFolder");
    assert!(foreign.starts_with("/home/u/Old holds the files of another account's folder"), "{foreign}");
    assert!(foreign.contains("sign the account in first (`k1drivectl login`)"), "{foreign}");
}

/// A folder that is, is inside, or contains another account's is "used by another account", as
/// the window says it, followed by the daemon's words, which name that account.
#[test]
fn a_registration_refused_for_another_accounts_folder_says_it_is_used_by_another_account() {
    let told = refusal_text(
        SyncAction::Register("/home/u/Work"),
        Some("io.github.kartas39.K1Drive.Error.Overlaps"),
        "this folder is, is inside, or contains the folder of the account 'Work'",
        "",
    );
    assert!(told.starts_with("/home/u/Work is used by another account: this folder is, is inside, or contains the folder of the account 'Work'."), "{told}");
    assert!(told.contains("`k1drivectl account list` shows them"), "{told}");
}

/// `sync open` refused `Unreachable`: the sentence, then the daemon's own
/// message when there is one — the cause is not always the network.
#[test]
fn unreachable_is_followed_by_the_daemons_cause() {
    let name = format!("{}.Unreachable", k1drive_dbus::ERROR_PREFIX);
    let told = |detail: &str| refusal_text(SyncAction::Open("/f/a.txt"), Some(&name), detail, "/f");
    assert_eq!(told("the secret storage is locked"), "OneDrive could not be reached: the secret storage is locked");
    assert_eq!(told(""), "OneDrive could not be reached.", "an error with no message");
}

fn named(refusal: &str) -> String {
    format!("{}.{refusal}", k1drive_dbus::ERROR_PREFIX)
}

/// `sync pin`, `unpin`, `free` and `open` say the catalogue's sentences (`k1drive-text`),
/// as they are written there: the one Dolphin shows where there is one for both, with the
/// path where Dolphin has the file's name, and the command line's own where it names a
/// command or the folder.
#[test]
fn a_file_operation_is_told_in_the_catalogues_words() {
    let told = |action, refusal: &str, detail: &str| {
        let context = Context { root: "/r", prefix: "k1drivectl --account Test", ..Context::default() };
        refusal_text_in(action, Some(&named(refusal)), detail, context)
    };
    // One sentence for Dolphin and the command line.
    assert_eq!(
        told(SyncAction::Pin("/r/own.txt"), "NotManaged", "x"),
        "“/r/own.txt” is not a OneDrive file: it is a file of your own in the sync folder, so there is nothing for K1Drive to keep downloaded."
    );
    assert_eq!(
        told(SyncAction::Unpin("/r/own.txt"), "NotManaged", "x"),
        "“/r/own.txt” is not a OneDrive file: it is a file of your own in the sync folder, so it was never pinned."
    );
    assert_eq!(
        told(SyncAction::Free("/r/a.bin"), "InUse", "x"),
        "“/r/a.bin” is open in another program, so its space cannot be freed right now. Close it there and try again."
    );
    assert_eq!(told(SyncAction::Free("/r/a.bin"), "NotHydrated", "x"), "“/r/a.bin” is being downloaded, so its space cannot be freed yet: try again once it is downloaded.");
    assert_eq!(
        told(SyncAction::Open("/r/own.txt"), "NotManaged", "x"),
        "“/r/own.txt” is not a OneDrive file: it is a file of your own in the sync folder, so it has no page in OneDrive."
    );
    // A refusal with no sentence of its own: the daemon's message, kept whole.
    assert_eq!(told(SyncAction::Pin("/r/a.bin"), "Failed", "disk full"), "Keeping “/r/a.bin” on this device failed: disk full");
    assert_eq!(told(SyncAction::Unpin("/r/a.bin"), "Failed", "disk full"), "Unpinning “/r/a.bin” failed: disk full");
    assert_eq!(told(SyncAction::Free("/r/a.bin"), "SomethingNew", "disk full"), "Freeing up “/r/a.bin” failed: disk full");
    assert_eq!(told(SyncAction::Open("/r/a.bin"), "Failed", "gone"), "Opening “/r/a.bin” in OneDrive failed: gone");
    // The command line's own: the command for this account, and the folder.
    assert_eq!(
        told(SyncAction::Open("/r/new.txt"), "NotUploaded", "x"),
        "/r/new.txt is not uploaded yet, so it has no page in OneDrive. It can be opened there once it is uploaded (`k1drivectl --account Test sync upload-queue`)."
    );
    assert_eq!(
        told(SyncAction::Open("/r/a.bin"), "NotSignedIn", "x"),
        "The account is not signed in, so OneDrive cannot be asked for the page of /r/a.bin. Sign in with `k1drivectl --account Test login` and try again."
    );
    assert_eq!(
        told(SyncAction::Free("/r/new.txt"), "NotUploaded", "/r/new.txt is not uploaded yet, so freeing it up would lose the changes made here"),
        "/r/new.txt is not uploaded yet, so freeing up its space would lose the changes made here. It was left as it is; its space can be freed once it is \
         uploaded (`k1drivectl --account Test sync upload-queue`)."
    );
    assert_eq!(
        told(SyncAction::Pin("/r/link"), "OutsideRoot", "x"),
        "/r/link: only files and folders inside the sync folder (/r) can be kept on this device or freed up — not symbolic links, or anything outside it."
    );
    assert_eq!(
        told(SyncAction::Open("/r/link"), "OutsideRoot", "x"),
        "/r/link: only files and folders inside the sync folder (/r), and the folder itself, have a page in OneDrive — not symbolic links, or anything outside it."
    );
    assert_eq!(
        told(SyncAction::Pin("/r/a.bin"), "ModifiedLocally", "x"),
        "“/r/a.bin” was changed here and has not been uploaded, so freeing its space would lose your edits. It was left exactly as it is."
    );
}

/// `sync versions` and `sync restore-version` say the catalogue's sentences too; what
/// holds a restore says what to do, and a suggested `sync versions` names no account: the
/// path decides it.
#[test]
fn a_restore_is_told_what_holds_it() {
    let told = |action, refusal: &str, detail: &str| {
        let context = Context { root: "/r", prefix: "k1drivectl --account Test", ..Context::default() };
        refusal_text_in(action, Some(&named(refusal)), detail, context)
    };
    let restore = SyncAction::RestoreRevision("/r/a.odt");
    assert_eq!(
        told(restore, "ItemChanged", "x"),
        "/r/a.odt changed in OneDrive after its versions were read, so nothing was restored. List its versions again with `k1drivectl sync versions` and that path, and choose again."
    );
    assert_eq!(told(restore, "Paused", "x"), "Syncing is paused, so nothing was restored. Resume it with `k1drivectl --account Test sync resume`, or with \
         `k1drivectl --account Test sync anyway` when it paused by itself (a metered connection, the battery), and try again.");
    assert_eq!(
        told(restore, "Throttled", "OneDrive asked the account to wait 30 s more"),
        "/r/a.odt was not restored: OneDrive asked the account to wait 30 s more. Try again after that."
    );
    assert!(told(restore, "ModeNotGranted", "x").contains("`k1drivectl --account Test account mode read-write`"));
    assert!(told(restore, "ModifiedLocally", "x").starts_with("/r/a.odt was changed here and is not uploaded yet, so nothing was restored."));
    assert_eq!(
        told(restore, "NotAllowed", "the file is in a folder shared with you that takes no change here"),
        "/r/a.odt is in a folder shared with you that takes no change here, so nothing was restored. `k1drivectl sync state` and that path say why."
    );
    assert!(told(restore, "NotUp", "").starts_with("the sync folder (/r) is not up, so nothing was done."));
    assert_eq!(
        told(restore, "Unreachable", "no network; the version may have been restored all the same"),
        "OneDrive could not be reached: no network; the version may have been restored all the same"
    );
    assert_eq!(told(SyncAction::Revisions("/r/d"), "Unsupported", "x"), "/r/d is a folder: OneDrive keeps versions of files alone.");
    assert_eq!(told(SyncAction::Revisions("/r/a.odt"), "ItemChanged", "x"), "“/r/a.odt” is not in OneDrive any more.");
    assert_eq!(told(SyncAction::Revisions("/r/a.odt"), "Failed", "bad answer"), "Reading the versions of “/r/a.odt” failed: bad answer");
}

/// Where the catalogue has no sentence for the command line, a file operation is told as
/// this table tells its other commands: no folder. And a file a pin keeps is not freed up
/// by `sync dehydrate`, which names the command that lets it go: the file the refusal names,
/// whatever its message says.
#[test]
fn a_file_operation_the_catalogue_leaves_to_the_command_line_keeps_its_own_words() {
    let told = |action, refusal: &str, detail: &str| refusal_text(action, Some(&named(refusal)), detail, "/r");
    let pinned = RefusalValues { path: Some("/r/Docs/a b.bin".to_owned()), why: None };
    let refused = refusal_text_with(SyncAction::Dehydrate("/r/Docs/a b.bin"), Some(&named("NotAllowed")), "reworded", &pinned, Context { root: "/r", ..Context::default() });
    assert_eq!(
        refused,
        "/r/Docs/a b.bin is kept on this device, so its space is not freed up. `k1drivectl sync free /r/Docs/a b.bin` stops keeping it and frees it up"
    );
    // A refusal that names no file is not said of the command's own.
    let unnamed = told(SyncAction::Dehydrate("/r/Docs/a.bin"), "NotAllowed", "x");
    assert!(unnamed.ends_with(" was refused: x") && !unnamed.contains("kept on this device"), "{unnamed}");
    assert!(told(SyncAction::Pin("/r/a.bin"), "NoRoot", "x").starts_with("no sync folder is registered. Register one first"));
}

/// A refusal of a command with no path of its own that names a file is said of that file,
/// from its values: the daemon's message is not read for it.
#[test]
fn the_path_a_refusal_names_is_the_one_it_is_said_of() {
    let context = Context { root: "/r", prefix: "k1drivectl --account Test", ..Context::default() };
    let changed = RefusalValues { path: Some("/r/b.txt".to_owned()), why: None };
    let told = refusal_text_with(SyncAction::FreeUpSpace, Some(&named("NotUploaded")), "reworded", &changed, context);
    assert!(told.starts_with("/r/b.txt is not uploaded yet, so freeing up its space would lose the changes made here."), "{told}");
    // `Unsupported` of a registration: why, from its values; the message is whole where there is none.
    let unusable = RefusalValues { path: None, why: Some("the filesystem does not support sparse files".to_owned()) };
    let told = refusal_text_with(SyncAction::Register("/mnt/x"), Some(&named("Unsupported")), "/mnt/x: reworded", &unusable, Context::default());
    assert_eq!(told, "/mnt/x cannot be used as the sync folder: the filesystem does not support sparse files");
    let told = refusal_text_in(SyncAction::Register("/mnt/x"), Some(&named("Unsupported")), "not a directory", Context::default());
    assert_eq!(told, "/mnt/x cannot be used as the sync folder: not a directory");
}

/// `sync pin`, `unpin` and `free` take several paths. A sentence about one file is said of
/// the one path given; of several, none of which the refusal names, the list form is said,
/// the paths in no quotes.
#[test]
fn several_paths_are_never_put_inside_one_files_quotes() {
    let told = |action, refusal: &str, several| {
        let context = Context { root: "/r", prefix: "k1drivectl --account Test", several, ..Context::default() };
        refusal_text_in(action, Some(&named(refusal)), "disk full", context)
    };
    let two = "/r/a, /r/own.txt";
    let not_managed = "one of these is not a OneDrive file but a file of your own in the sync folder";
    let listed = [
        (SyncAction::Pin(two), "NotManaged", format!("{two}: {not_managed}, so there is nothing for K1Drive to keep downloaded.")),
        (SyncAction::Unpin(two), "NotManaged", format!("{two}: {not_managed}, so it was never pinned.")),
        (SyncAction::Free(two), "NotManaged", format!("{two}: {not_managed}, and K1Drive never frees the space of a file it could not download again.")),
        (SyncAction::Free(two), "InUse", format!("{two}: one of these is open in another program, so its space cannot be freed right now. Close it there and try again.")),
        (SyncAction::Free(two), "NotHydrated", format!("{two}: one of these is being downloaded, so its space cannot be freed yet: try again once it is downloaded.")),
        (
            SyncAction::Pin(two),
            "ModifiedLocally",
            format!("{two}: one of these was changed here and has not been uploaded, so freeing its space would lose your edits. It was left exactly as it is."),
        ),
        (
            SyncAction::Free(two),
            "ModifiedLocally",
            format!("{two}: one of these was changed here and has not been uploaded, so freeing its space would lose your edits. It was left exactly as it is."),
        ),
        (SyncAction::Pin(two), "Failed", format!("Keeping {two} on this device failed: disk full")),
        (SyncAction::Unpin(two), "Failed", format!("Unpinning {two} failed: disk full")),
        (SyncAction::Free(two), "SomethingNew", format!("Freeing up {two} failed: disk full")),
    ];
    for (action, refusal, text) in listed {
        assert_eq!(told(action, refusal, true), text);
    }
    // No name at all: the daemon's words are all there is.
    let context = Context { several: true, ..Context::default() };
    assert_eq!(refusal_text_in(SyncAction::Free(two), None, "disk full", context), format!("Freeing up {two} failed: disk full"));
    // One path, or the one the refusal names: the sentence about one file.
    let one = "/r/own.txt";
    let about_one = [
        (SyncAction::Pin(one), "NotManaged", "“/r/own.txt” is not a OneDrive file: it is a file of your own in the sync folder, so there is nothing for K1Drive to keep downloaded."),
        (SyncAction::Free(one), "NotManaged", "“/r/own.txt” is not a OneDrive file: it is a file of your own in the sync folder, and K1Drive never frees the space of a file it could not download again."),
        (SyncAction::Free(one), "InUse", "“/r/own.txt” is open in another program, so its space cannot be freed right now. Close it there and try again."),
        (SyncAction::Free(one), "NotHydrated", "“/r/own.txt” is being downloaded, so its space cannot be freed yet: try again once it is downloaded."),
        (SyncAction::Unpin(one), "ModifiedLocally", "“/r/own.txt” was changed here and has not been uploaded, so freeing its space would lose your edits. It was left exactly as it is."),
        (SyncAction::Unpin(one), "Failed", "Unpinning “/r/own.txt” failed: disk full"),
    ];
    for (action, refusal, text) in about_one {
        assert_eq!(told(action, refusal, false), text);
    }
    // A sentence with no file in quotes is said of the list as it is.
    assert_eq!(
        told(SyncAction::Pin(two), "OutsideRoot", true),
        format!("{two}: only files and folders inside the sync folder (/r) can be kept on this device or freed up — not symbolic links, or anything outside it.")
    );
}

/// A call the daemon did not answer within the limit is said so, whatever the command
/// was doing; any other error that is no reply says what it says of itself.
#[test]
fn a_call_that_got_no_answer_is_said_so() {
    let unanswered = zbus::Error::InputOutput(std::sync::Arc::new(std::io::Error::new(std::io::ErrorKind::TimedOut, "timed out")));
    assert!(super::is_unanswered(&unanswered));
    assert_eq!(super::explain_sync_error(SyncAction::Pause, &unanswered, Context::default()), "pausing the sync failed: k1drived did not answer within 25 seconds");
    let closed = zbus::Error::InputOutput(std::sync::Arc::new(std::io::Error::new(std::io::ErrorKind::BrokenPipe, "closed")));
    assert!(!super::is_unanswered(&closed));
}
