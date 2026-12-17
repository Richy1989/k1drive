use zbus::zvariant::{OwnedObjectPath, Value};

use k1drive_dbus::overall::{Reason, State};

use super::*;
use crate::daemon_connection::DaemonEvent;
use crate::properties::testing::of;

const FIRST: &str = "/io/github/kartas39/K1Drive/Accounts/aaaaaaaaaaaa";
const SECOND: &str = "/io/github/kartas39/K1Drive/Accounts/bbbbbbbbbbbb";

fn list(paths: &[&str]) -> AccountList {
    let mut list = AccountList::new(String::new(), "1", "c");
    let listed: Vec<OwnedObjectPath> = paths.iter().map(|path| OwnedObjectPath::try_from(*path).unwrap()).collect();
    list.apply_daemon(DaemonEvent::Fetched(Ok(of([("List", Value::from(listed))]))));
    for path in paths {
        let record = list.record_mut(path).unwrap();
        record.account_available = true;
        record.sync_available = true;
        record.account.label = path[path.len() - 4..].to_owned();
        record.folder.path = format!("/home/u/{}", &path[path.len() - 4..]);
        record.folder.source = "onedrive".into();
        record.folder.overall_reason = Some(Reason::UpToDate);
        record.folder.sync_reason = Some(Reason::UpToDate);
        record.folder.overall_state = Some(State::Ok);
    }
    list
}

#[test]
fn one_account_has_one_item_whatever_the_setting() {
    let items = layout(&list(&[FIRST]), true, 0);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].id, "k1drive");
    assert!(!items[0].several);
    assert_eq!(items[0].folders, vec![("OneDrive — aaaa".to_owned(), "/home/u/aaaa".to_owned())]);
    assert_eq!(items[0].open_folder, "Open OneDrive Folder");
    assert!(items[0].refreshable && items[0].pausable && !items[0].paused);
}

#[test]
fn several_accounts_have_an_item_each_or_one_of_them_all() {
    let mut list = list(&[FIRST, SECOND]);
    list.record_mut(SECOND).unwrap().folder.paused = true;
    let items = layout(&list, true, 0);
    assert_eq!(items.iter().map(|item| item.id.as_str()).collect::<Vec<_>>(), ["k1drive-aaaaaaaaaaaa", "k1drive-bbbbbbbbbbbb"]);
    assert_eq!(items[1].title, "K1Drive — bbbb");
    assert!(items[1].paused && !items[1].pausable);
    let items = layout(&list, false, 0);
    assert_eq!(items.len(), 1);
    assert!(items[0].several && items[0].paused && items[0].pausable);
    assert_eq!(items[0].folders.len(), 2);
}

#[test]
fn no_account_says_whether_the_service_runs() {
    let items = layout(&AccountList::new(String::new(), "1", "c"), true, 0);
    assert_eq!(items[0].tooltip, "The K1Drive service is not running");
    assert_eq!(items[0].state, State::Offline);
    assert!(items[0].folders.is_empty() && !items[0].refreshable);
}
