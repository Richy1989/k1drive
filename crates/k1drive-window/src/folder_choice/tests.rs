use k1drive_dbus::RefusalValues;

use super::*;

/// The service's refusal named `name`, with `message`, and `why` among its values.
fn refused_with(name: &str, message: &str, why: Option<&str>) -> Result<(), CallError> {
    Err(CallError { name: name.to_owned(), message: message.to_owned(), values: RefusalValues { path: None, why: why.map(str::to_owned) } })
}

/// The service's refusal named `name`, under its own prefix.
fn refused(name: &str) -> Result<(), CallError> {
    refused_with(&format!("{}.{name}", k1drive_dbus::ERROR_PREFIX), "the service's own words", None)
}

/// What the window says of `answer` to registering `/home/u/Docs`: the title and the reason
/// of a refusal.
fn said(answer: Result<(), CallError>) -> FolderAnswer {
    super::answer(&answer, "/home/u/Docs", "/home/u")
}

fn refusal(title: &'static str, reason: &str) -> FolderAnswer {
    FolderAnswer::Refused(FolderRefusal { title, reason: reason.to_owned() })
}

#[test]
fn a_folder_the_service_takes_is_taken() {
    assert_eq!(said(Ok(())), FolderAnswer::Taken);
}

/// An account's forgotten folder with files in it is the user's plain files: the service
/// refuses it as any folder that is not empty, and the window says the same.
#[test]
fn a_folder_that_is_not_empty_is_said_to_be_so() {
    assert_eq!(said(refused("NotEmpty")), refusal("Choose an Empty Folder", "~/Docs is not empty. Hidden files count too."));
}

/// A folder with another account's files is said to hold them, not to be "not empty".
#[test]
fn a_folder_with_another_accounts_files_is_said_to_hold_them() {
    assert_eq!(said(refused("ForeignFolder")), refusal("Choose an Empty Folder", "~/Docs holds the files of another account's folder."));
}

/// A folder that is, is inside, or contains another account's folder is "used by another
/// account", the one name the service has for the three.
#[test]
fn a_folder_of_another_account_is_said_to_be_used_by_it() {
    assert_eq!(said(refused("Overlaps")), refusal("Choose Another Folder", "~/Docs is used by another account."));
}

/// What the folder or its filesystem cannot do is the service's `why`; a refusal without one
/// says the service's message.
#[test]
fn a_folder_that_cannot_be_one_says_why_in_the_services_words() {
    let name = format!("{}.Unsupported", k1drive_dbus::ERROR_PREFIX);
    assert_eq!(
        said(refused_with(&name, "/home/u/Docs: no such folder", Some("no such folder"))),
        refusal("Choose Another Folder", "~/Docs cannot be used as this account's folder: no such folder.")
    );
    assert_eq!(
        said(refused_with(&name, "not a directory", None)),
        refusal("Choose Another Folder", "~/Docs cannot be used as this account's folder: not a directory.")
    );
}

/// A typed path that does not start at `/` is refused `InvalidArgs`, the bus's own name: the
/// field is asked for a full path.
#[test]
fn a_path_that_is_not_a_full_one_asks_for_a_full_path() {
    assert_eq!(said(refused_with("org.freedesktop.DBus.Error.InvalidArgs", "Docs is not a full path", None)), refusal("Type a Full Path", "Type the folder's full path, from / or ~."));
}

/// What is not about the folder is the account's error line: sign-in first, in the window's
/// words; every other refusal, a name this window does not know, or an error with no name, in
/// the service's.
#[test]
fn what_is_not_about_the_folder_goes_to_the_error_line() {
    assert_eq!(said(refused("NotSignedIn")), FolderAnswer::Failed("Sign in first, then choose the folder.".to_owned()));
    for name in ["AlreadyRegistered", "NoRoot", "Failed", "SomethingNew"] {
        assert_eq!(said(refused(name)), FolderAnswer::Failed("the service's own words".to_owned()), "{name}");
    }
    assert_eq!(said(refused_with("", "the connection is closed", None)), FolderAnswer::Failed("the connection is closed".to_owned()));
}
