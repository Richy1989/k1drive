//! Which tokens no account owns, and what the clean-up does with each and with the folder.

use std::collections::BTreeSet;
use std::path::PathBuf;

use super::*;

const GONE: &str = "ba9876543210";

fn id(text: &str) -> AccountId {
    AccountId::new(text)
}

fn accounts(ids: &[&str]) -> BTreeSet<AccountId> {
    ids.iter().map(|text| id(text)).collect()
}

/// A token whose account `config.toml` has, or the daemon runs, is never touched.
#[test]
fn an_accounts_own_token_is_owned() {
    let directories = [id("0123456789ab"), id("ba9876543210")];
    assert!(unowned_tokens(&directories, &accounts(&["0123456789ab", "ba9876543210"])).is_empty());
}

/// The directory of an account that is in no list: its token is nobody's.
#[test]
fn a_directory_whose_account_is_gone_names_an_unowned_token() {
    let directories = [id("0123456789ab"), id("ba9876543210")];
    assert_eq!(unowned_tokens(&directories, &accounts(&["0123456789ab"])), [id(GONE)]);
}

/// A token the store has is deleted.
#[test]
fn a_token_the_store_has_is_deleted() {
    assert_eq!(decide(ItemPresence::Present), Cleanup::DeleteToken);
}

/// An account whose token is gone already: only its directory is left, and it goes.
#[test]
fn an_account_with_no_token_left_loses_its_directory() {
    assert_eq!(decide(ItemPresence::Absent), Cleanup::RemoveDirectory);
}

/// A store that does not say: the token and the directory stay for the next start.
#[test]
fn a_store_that_does_not_say_keeps_everything() {
    assert_eq!(decide(ItemPresence::Unknown), Cleanup::Wait);
}

fn record(path: &str, baloo_excluded: bool) -> RootConfig {
    RootConfig { path: PathBuf::from(path), id: "ROOT".into(), source: "onedrive".into(), baloo_excluded }
}

/// With no record of the folder, nothing is known to give back; a record that cannot be read
/// keeps everything for the next start.
#[test]
fn a_folder_with_no_record_is_left_as_it_is_and_one_unread_waits() {
    assert_eq!(decide_folder(Recorded::Nothing, &[]), FolderCleanup::Unknown);
    assert_eq!(decide_folder(Recorded::Unreadable, &[]), FolderCleanup::Unreachable);
}

/// A folder an account in `config.toml` has now, or one around or inside it, is that account's.
#[test]
fn a_folder_another_account_has_is_not_touched() {
    let recorded = record("/home/u/OneDrive", true);
    for folder in ["/home/u/OneDrive", "/home/u", "/home/u/OneDrive/Work"] {
        assert_eq!(decide_folder(Recorded::Folder(&recorded), &[PathBuf::from(folder)]), FolderCleanup::InUse, "{folder}");
    }
    assert_eq!(decide_folder(Recorded::Folder(&recorded), &[PathBuf::from("/home/u/OneDrive 2")]), FolderCleanup::LookAtPath { baloo: true });
}

/// The gone account's own folder: what stands at its path says the rest, and Baloo's
/// exclusion goes with it only where this daemon added it.
#[test]
fn the_gone_accounts_own_folder_is_looked_at() {
    assert_eq!(decide_folder(Recorded::Folder(&record("/home/u/OneDrive", false)), &[]), FolderCleanup::LookAtPath { baloo: false });
}

/// A folder no longer at its path — nothing there, or another directory in its place — has no
/// mode to give back; Baloo's exclusion of the path is still this daemon's to take off.
#[test]
fn a_folder_no_longer_at_its_path_has_no_mode_to_give_back() {
    assert_eq!(decide_at_path(AtPath::NotIt, true), FolderCleanup::Elsewhere { baloo: true });
    assert_eq!(decide_at_path(AtPath::NotIt, false), FolderCleanup::Elsewhere { baloo: false });
}

/// What is at the folder's path cannot be read now: everything waits for the next start.
#[test]
fn a_folder_that_cannot_be_reached_waits() {
    assert_eq!(decide_at_path(AtPath::Unreadable, true), FolderCleanup::Unreachable);
}

/// The folder at its path is given back, and taken back into Baloo only where this daemon
/// excluded it.
#[test]
fn the_folder_at_its_path_is_given_back_as_a_forget_leaves_it() {
    assert_eq!(decide_at_path(AtPath::TheFolder, true), FolderCleanup::GiveBack { baloo: true });
    assert_eq!(decide_at_path(AtPath::TheFolder, false), FolderCleanup::GiveBack { baloo: false });
}
