use std::fs::File;

use k1drive_fs::placeholder::XATTR_ROOT;
use xattr::FileExt;

use super::*;

/// The folder of a record is the directory that carries its root id; nothing there, a file, a
/// symbolic link, a directory with another id or none is not it, and one that cannot be reached
/// is the error.
#[test]
fn the_recorded_folder_is_the_directory_that_carries_its_root_id() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("folder");
    std::fs::create_dir(&folder).unwrap();
    let id = uuid_v4();
    assert!(!is_recorded_folder(&folder, &id).unwrap(), "it carries none");
    File::open(&folder).unwrap().set_xattr(XATTR_ROOT, id.as_bytes()).unwrap();
    assert!(is_recorded_folder(&folder, &id).unwrap());
    assert!(!is_recorded_folder(&folder, "").unwrap(), "a record with no id");
    assert!(!is_recorded_folder(&folder, &uuid_v4()).unwrap(), "another id");
    std::os::unix::fs::symlink(&folder, dir.path().join("link")).unwrap();
    std::fs::write(dir.path().join("file"), "").unwrap();
    for not_it in ["link", "file", "nothing"] {
        assert!(!is_recorded_folder(&dir.path().join(not_it), &id).unwrap(), "{not_it}");
    }
    // SAFETY: no arguments, no failure. Root reaches a directory whatever its mode.
    if unsafe { libc::geteuid() } != 0 {
        let closed = dir.path().join("closed");
        std::fs::create_dir_all(closed.join("folder")).unwrap();
        std::fs::set_permissions(&closed, std::os::unix::fs::PermissionsExt::from_mode(0o000)).unwrap();
        assert!(is_recorded_folder(&closed.join("folder"), &id).is_err());
        std::fs::set_permissions(&closed, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    }
}

// --- The local guard -------------------------------------------------

/// A value on `user.k1drive.root` that is not text is no id of ours, like any other the
/// daemon could not have minted: an empty folder that carries one is registered, and a
/// fresh id is written over it.
#[tokio::test]
async fn an_empty_folder_with_a_root_attribute_that_is_not_text_gets_a_fresh_id() {
    let dir = tempfile::tempdir().unwrap();
    File::open(dir.path()).unwrap().set_xattr(XATTR_ROOT, &[0xff, 0xfe, 0x00]).unwrap();

    let root = register_root(dir.path(), RootCheck::New).await.unwrap();

    assert!(looks_like_a_root_id(&root.root_id), "{}", root.root_id);
    assert_eq!(xattr::get(dir.path(), XATTR_ROOT).unwrap().as_deref(), Some(root.root_id.as_bytes()));
    assert!(root.open_registered().unwrap().is_some());
}

#[tokio::test]
async fn refuses_a_non_empty_directory() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("stray.txt"), b"x").unwrap();
    let error = check_root_candidate(dir.path(), RootCheck::New).unwrap_err();
    assert!(matches!(error, RegisterError::NotEmpty), "{error:?}");
}

#[tokio::test]
async fn accepts_an_empty_directory_on_a_supported_filesystem() {
    let dir = tempfile::tempdir().unwrap();
    check_root_candidate(dir.path(), RootCheck::New).unwrap();
}

/// A file, a missing path and a symlink are all "not a folder you can
/// register", and each has to say so as itself rather than as whatever
/// the next syscall along happens to complain about: a missing path is "no such folder",
/// not "not a directory".
#[tokio::test]
async fn refuses_anything_that_is_not_a_real_directory() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a-file");
    std::fs::write(&file, b"x").unwrap();
    assert!(
        matches!(check_root_candidate(&file, RootCheck::New).unwrap_err(), RegisterError::NotADirectory),
        "a plain file must be refused as not a directory"
    );
    let missing = check_root_candidate(&dir.path().join("nope"), RootCheck::New).unwrap_err();
    assert!(matches!(missing, RegisterError::Missing), "{missing:?}");
    assert_eq!(missing.to_string(), "no such folder");

    let target = dir.path().join("target");
    std::fs::create_dir(&target).unwrap();
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    let error = check_root_candidate(&link, RootCheck::New).unwrap_err();
    assert!(
        matches!(&error, RegisterError::Unsupported { path, why } if *path == link && why.contains("symbolic link")),
        "{error:?}"
    );
}

/// The probe is not decoration: a directory can be empty, be a
/// directory, and still be unable to hold a single downloaded copy. Here it
/// is one we cannot write into at all — the cheapest unprivileged stand-in
/// for a filesystem that refuses the features, and the one thing that
/// fails if `probe_dir` is dropped from the checks.
#[tokio::test]
async fn refuses_a_directory_the_probe_cannot_use() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let readonly = dir.path().join("readonly");
    std::fs::create_dir(&readonly).unwrap();
    std::fs::set_permissions(&readonly, std::fs::Permissions::from_mode(0o500)).unwrap();

    let error = check_root_candidate(&readonly, RootCheck::New).unwrap_err();

    std::fs::set_permissions(&readonly, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(
        matches!(&error, RegisterError::Unsupported { path, .. } if *path == readonly) && error.to_string().starts_with(&format!("{}: ", readonly.display())),
        "{error:?}"
    );
}

/// The empty requirement is waived for a bring-up only. The recorded folder that carries a
/// valid `user.k1drive.root` is a root being brought up, expected to be
/// full of exactly the downloaded copies and files this
/// daemon itself put there — refusing it as though it were some other,
/// foreign non-empty folder would make every restart unregister every
/// root.
/// H78 waives the empty check for a recorded folder that "already
/// carries a root id", and nothing ever removes that xattr again — so if
/// any string counts, one `setfattr -n user.k1drive.root -v x` makes a
/// folder full of somebody's existing documents registerable, for good.
/// Only the id form this daemon actually mints may waive it.
#[tokio::test]
async fn a_value_that_is_not_one_of_our_root_ids_does_not_waive_the_empty_check() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("their-thesis.odt"), b"x").unwrap();
    let handle = File::open(dir.path()).unwrap();

    for bogus in [
        "",                                     // present but empty
        "x",                                    // the one-character setfattr
        "not-a-uuid",                           // a word
        "1c2e4f5a-0b3c-4d5e-8f60-71829a3b4c5",  // 35 characters
        "1c2e4f5a-0b3c-4d5e-8f60-71829a3b4c5d6", // 37
        "1c2e4f5a-0b3c-3d5e-8f60-71829a3b4c5d", // version 3, not 4
        "1c2e4f5a-0b3c-4d5e-8f60-71829a3b4czd", // not hex
        "1c2e4f5a0b3c4d5e8f6071829a3b4c5d6e7f", // 36 characters, no dashes
    ] {
        handle.set_xattr(XATTR_ROOT, bogus.as_bytes()).unwrap();
        let error = check_root_candidate(dir.path(), RootCheck::Recorded).unwrap_err();
        assert!(
            matches!(error, RegisterError::NotEmpty),
            "{bogus:?} waived the empty check: {error:?}"
        );
    }

    handle.set_xattr(XATTR_ROOT, uuid_v4().as_bytes()).unwrap();
    check_root_candidate(dir.path(), RootCheck::Recorded).expect("a real root id must still waive it for a bring-up");
}

/// A registration takes only an empty folder, whatever root id it carries: a folder
/// forgotten with files in it is the user's plain files (`docs/design/accounts.md` §7.1).
/// Emptied, it is taken, and keeps its id.
#[tokio::test]
async fn a_registration_takes_a_forgotten_folder_only_once_it_is_empty() {
    let dir = tempfile::tempdir().unwrap();
    let first = register_root(dir.path(), RootCheck::New).await.unwrap();
    std::fs::write(dir.path().join("downloaded.txt"), b"x").unwrap();

    let error = register_root(dir.path(), RootCheck::New).await.unwrap_err();
    assert!(matches!(error, RegisterError::NotEmpty), "{error:?}");
    let brought_up = register_root(dir.path(), RootCheck::Recorded).await.expect("a bring-up takes it as it is");
    assert_eq!(brought_up.root_id, first.root_id);

    std::fs::remove_file(dir.path().join("downloaded.txt")).unwrap();
    let again = register_root(dir.path(), RootCheck::New).await.expect("emptied, it is taken");
    assert_eq!(again.root_id, first.root_id);
}

/// The other half of H90: a value that is not an id of ours names no
/// registration, so "never overwrite an existing id" does not apply to it — a real one
/// is minted over the top rather than the junk being kept as this root's id.
#[tokio::test]
async fn a_bogus_root_id_is_replaced_by_a_real_one() {
    let dir = tempfile::tempdir().unwrap();
    File::open(dir.path()).unwrap().set_xattr(XATTR_ROOT, b"x").unwrap();

    let (_dir, root) = prepare_root(dir.path(), RootCheck::New).unwrap();

    // Spelled out rather than asked of `looks_like_a_root_id`, which is
    // the function under test: it would agree with itself.
    assert_ne!(root.root_id, "x", "the junk value was kept as this root's id");
    assert_eq!(root.root_id.len(), 36, "{}", root.root_id);
    let fields: Vec<&str> = root.root_id.split('-').collect();
    assert_eq!(fields.iter().map(|f| f.len()).collect::<Vec<_>>(), vec![8, 4, 4, 4, 12]);
    assert!(fields[2].starts_with('4'), "{}", root.root_id);
    assert_eq!(
        File::open(dir.path()).unwrap().get_xattr(XATTR_ROOT).unwrap().as_deref(),
        Some(root.root_id.as_bytes())
    );
}

/// The probe answers first. `read_root_id` is a `getxattr` in
/// the `user.*` namespace — the very thing the probe exists to establish
/// is available — so asking it first replaces the probe's purpose-built
/// message with an errno about an attribute name, on a folder it does not
/// name. Here the folder is both unusable and non-empty, and it is the
/// unusability that must be reported: a folder that cannot hold a
/// downloaded copy at all cannot be a sync root whether it is empty or not.
#[tokio::test]
async fn an_unusable_directory_is_reported_as_unusable_even_when_it_is_not_empty() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let readonly = dir.path().join("readonly");
    std::fs::create_dir(&readonly).unwrap();
    std::fs::write(readonly.join("stray.txt"), b"x").unwrap();
    std::fs::set_permissions(&readonly, std::fs::Permissions::from_mode(0o500)).unwrap();

    let error = check_root_candidate(&readonly, RootCheck::New).unwrap_err();

    std::fs::set_permissions(&readonly, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(
        matches!(&error, RegisterError::Unsupported { path, .. } if *path == readonly) && error.to_string().starts_with(&format!("{}: ", readonly.display())),
        "{error:?}"
    );
}

// --- Root registration -----------------------------------------------

#[test]
fn uuid_v4_mints_a_fresh_identifier_every_time() {
    let minted: std::collections::HashSet<String> = (0..64).map(|_| uuid_v4()).collect();
    assert_eq!(minted.len(), 64, "root ids must be unique: two folders must never collide");
    for id in &minted {
        assert_eq!(id.len(), 36, "{id}");
        let fields: Vec<&str> = id.split('-').collect();
        assert_eq!(fields.iter().map(|f| f.len()).collect::<Vec<_>>(), vec![8, 4, 4, 4, 12]);
        assert!(id.chars().all(|c| c == '-' || c.is_ascii_hexdigit()), "{id}");
        assert!(fields[2].starts_with('4'), "version 4 expected: {id}");
        assert!(matches!(&fields[3][0..1], "8" | "9" | "a" | "b"), "variant expected: {id}");
    }
}

/// A folder that carries a root id keeps it at its next registration: a registration made
/// again after a failure, a Forget or a restart names the same folder.
#[tokio::test]
async fn register_root_reuses_the_id_already_on_the_folder() {
    let dir = tempfile::tempdir().unwrap();
    let first = register_root(dir.path(), RootCheck::New).await.unwrap();
    let again = register_root(dir.path(), RootCheck::New).await.unwrap();
    assert_eq!(again.root_id, first.root_id);
    let carried = File::open(dir.path()).unwrap().get_xattr(XATTR_ROOT).unwrap().unwrap();
    assert_eq!(carried, first.root_id.as_bytes());
}
