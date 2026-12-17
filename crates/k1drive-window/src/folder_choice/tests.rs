use super::*;

#[test]
fn a_path_is_cleaned_as_qt_cleans_it() {
    assert_eq!(clean("/home/u/./OneDrive/"), "/home/u/OneDrive");
    assert_eq!(clean("/home/u//a/../OneDrive"), "/home/u/OneDrive");
    assert_eq!(clean("/.."), "/");
    assert_eq!(clean("a/../.."), "..");
    assert_eq!(clean(""), ".");
}

#[test]
fn another_accounts_folder_and_what_is_in_it_are_taken() {
    let taken = vec!["/home/u/OneDrive/".to_owned()];
    assert_eq!(check("/home/u/OneDrive", None, &taken), FolderCheck::AnotherAccountsFolder);
    assert_eq!(check("/home/u/OneDrive/a", None, &taken), FolderCheck::InsideAnotherAccountsFolder);
    // A sibling whose name starts the same is not inside it: what decides then is the disk.
    assert_eq!(check("/nonexistent/OneDrive2/a", None, &["/nonexistent/OneDrive".to_owned()]), FolderCheck::Missing);
}

/// Another folder for an account that has one: not the folder it leaves, nor one inside it.
#[test]
fn the_folder_left_and_what_is_in_it_are_not_the_next_one() {
    let own = Some("/nonexistent/OneDrive/");
    assert_eq!(check("/nonexistent/OneDrive", own, &[]), FolderCheck::ItsOwnFolder);
    assert_eq!(check("/nonexistent/OneDrive/a", own, &[]), FolderCheck::InsideItsOwnFolder);
    assert_eq!(check("/nonexistent/OneDrive2", own, &[]), FolderCheck::Missing);
}

#[test]
fn only_an_empty_directory_is_free() {
    let dir = tempfile::tempdir().unwrap();
    let empty = dir.path().join("empty");
    std::fs::create_dir(&empty).unwrap();
    assert_eq!(check(empty.to_str().unwrap(), None, &[]), FolderCheck::Free);
    assert_eq!(check(dir.path().join("new").to_str().unwrap(), None, &[]), FolderCheck::Missing);
    std::fs::write(empty.join(".hidden"), b"").unwrap();
    assert_eq!(check(empty.to_str().unwrap(), None, &[]), FolderCheck::NotEmpty);
    let file = dir.path().join("file");
    std::fs::write(&file, b"").unwrap();
    assert_eq!(check(file.to_str().unwrap(), None, &[]), FolderCheck::NotEmpty);
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(dir.path().join("elsewhere"), &link).unwrap();
    assert_eq!(check(link.to_str().unwrap(), None, &[]), FolderCheck::NotEmpty);
}

/// A folder that can be the account's is used, with nothing said; each refusal says first what to
/// choose instead, then what is wrong with this one, written from `~`.
#[test]
fn a_refusal_says_what_to_choose_and_what_is_wrong() {
    let said = |check| refusal(check, "/home/u/Docs", "/home/u").map(|refusal| (refusal.title, refusal.reason));
    let another = "Choose Another Folder";
    assert_eq!(said(FolderCheck::Free), None);
    assert_eq!(said(FolderCheck::Missing), Some((another, "There is no folder ~/Docs.".to_owned())));
    assert_eq!(said(FolderCheck::NotEmpty), Some(("Choose an Empty Folder", "~/Docs is not empty. Hidden files count too.".to_owned())));
    assert_eq!(
        said(FolderCheck::AnotherAccountsFolder),
        Some((another, "~/Docs is already the folder of another account.".to_owned()))
    );
    assert_eq!(
        said(FolderCheck::InsideAnotherAccountsFolder),
        Some((another, "~/Docs is inside the folder of another account.".to_owned()))
    );
    assert_eq!(said(FolderCheck::ItsOwnFolder), Some((another, "~/Docs is already this account's folder.".to_owned())));
    assert_eq!(said(FolderCheck::InsideItsOwnFolder), Some((another, "~/Docs is inside this account's folder.".to_owned())));
}
