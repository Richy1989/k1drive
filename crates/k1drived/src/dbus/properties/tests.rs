use std::collections::BTreeSet;

use zbus::object_server::Interface;

use super::*;
use k1drive_dbus::ACCOUNT_INTERFACE_NAME;

use crate::dbus::account::{self, Account};
use crate::dbus::{Conflicts, Folder, LocalScan, Transfers, UploadQueue};

/// The names of the properties `I` has on the bus, read from what it says of itself.
fn on_the_bus<I: Interface>(interface: &I) -> BTreeSet<String> {
    let mut xml = String::new();
    interface.introspect_to_writer(&mut xml, 0);
    xml.lines()
        .filter_map(|line| line.trim().strip_prefix("<property name=\""))
        .filter_map(|rest| rest.split('"').next())
        .map(str::to_owned)
        .collect()
}

/// Every property a folder's interface has on the bus is a row of the table under that
/// interface's name, so it is emitted when it changes; the few that are not are named
/// here, with who emits them. And no row names a property that is not there.
#[tokio::test]
async fn every_property_on_the_bus_is_a_row_of_the_table() {
    let service = crate::account_folder::testing::wiring().build();
    let rows = |interface: &str| -> BTreeSet<String> {
        AT_ONCE.iter().chain(COALESCED).chain(DECIDED).filter(|row| row.interface() == interface).map(|row| row.name().to_owned()).collect()
    };
    let with = |rows: BTreeSet<String>, others: &[&str]| -> BTreeSet<String> { rows.into_iter().chain(others.iter().map(|name| (*name).to_owned())).collect() };

    assert_eq!(on_the_bus(&Folder::new(service.clone(), Default::default())), rows(FOLDER));
    assert_eq!(on_the_bus(&UploadQueue::new(service.clone())), rows(QUEUE));
    assert_eq!(on_the_bus(&Transfers::new(service.clone())), rows(MOVING));
    assert_eq!(on_the_bus(&LocalScan::new(service.clone())), rows(SCAN));
    // `MachineName` is `config.toml`'s, read when the daemon starts.
    assert_eq!(on_the_bus(&Conflicts::new(service.clone())), with(rows(CONFLICTS_INTERFACE_NAME), &["MachineName"]));
    let listed: usize = [FOLDER, QUEUE, MOVING, SCAN, CONFLICTS_INTERFACE_NAME].iter().map(|interface| rows(interface).len()).sum();
    assert_eq!(listed, AT_ONCE.len() + COALESCED.len() + DECIDED.len(), "no row is under an interface the folder does not have, and no name is there twice");

    // The account's: `Id` and `Service` never change.
    let dir = tempfile::tempdir().unwrap();
    let secret_store = std::sync::Arc::new(k1drive_oauth::secret::RefreshTokenMemoryStore::default());
    let account = crate::account::testing::single_account(dir.path(), crate::cloud_service::ServiceEndpoints::real(), secret_store, std::time::Duration::from_secs(1)).await.unwrap();
    assert!(account::PROPERTIES.iter().all(|row| row.interface() == ACCOUNT_INTERFACE_NAME));
    let account_rows: BTreeSet<String> = account::PROPERTIES.iter().map(|row| row.name().to_owned()).collect();
    assert_eq!(account_rows.len(), account::PROPERTIES.len(), "no name is there twice");
    assert_eq!(on_the_bus(&Account::new(account)), with(account_rows, &["Id", "Service"]));
}

/// A change of the account's state is found with every property it changed, each with its
/// value now, under `Account`: a sign-out's state, mode, name, email and quota, together.
/// A change of nothing finds nothing.
#[test]
fn a_change_of_the_account_is_found_with_every_property_it_changed() {
    use crate::account::state::{AccountSnapshot, SignInState};
    use crate::config::Mode;

    let mut old = AccountSnapshot::default();
    (old.state, old.mode) = (SignInState::SignedIn, Mode::ReadWrite);
    (old.display_name, old.email) = ("Somebody".into(), "somebody@example.com".into());
    (old.quota.used, old.quota.total) = (40, 100);
    let mut new = old.clone();
    new.state = SignInState::SignedOut;
    new.clear_account();

    let changed = find_changed(account::PROPERTIES, &old, &new);
    assert_eq!(changed.keys().copied().collect::<Vec<_>>(), [ACCOUNT_INTERFACE_NAME]);
    let mut carried: Vec<_> = changed[ACCOUNT_INTERFACE_NAME].iter().map(|(name, value)| (*name, value.try_clone().unwrap())).collect();
    carried.sort_by_key(|(name, _)| *name);
    let expected = [
        ("DisplayName", Variant::from("")),
        ("Email", Variant::from("")),
        ("Mode", Variant::from("read-only")),
        ("QuotaTotal", Variant::from(0u64)),
        ("QuotaUsed", Variant::from(0u64)),
        ("State", Variant::from("signed-out")),
    ];
    assert_eq!(carried, expected);
    assert!(find_changed(account::PROPERTIES, &new, &new).is_empty());
}

/// What is emitted is what changed, with its value now, under the interface that holds
/// it; a change of nothing emits nothing.
#[test]
fn what_changed_is_emitted_with_its_value_under_its_interface() {
    let old = Seen::default();
    let mut new = old.clone();
    new.snapshot.cycle.items_listed = 7;
    new.snapshot.upload_queue.pending_count = 2;
    new.snapshot.pause.paused_until = Some(0);

    let coalesced = find_changed(COALESCED, &old, &new);
    assert_eq!(coalesced.keys().copied().collect::<Vec<_>>(), [FOLDER, QUEUE]);
    assert_eq!(coalesced[FOLDER].get("ItemsListed"), Some(&Variant::from(7u64)));
    assert_eq!(coalesced[FOLDER].len(), 1);
    assert_eq!(coalesced[QUEUE].get("PendingCount"), Some(&Variant::from(2u32)));

    // A pause until resumed: `Paused` turns, `PausedUntil` stays 0 and is not sent.
    let at_once = find_changed(AT_ONCE, &old, &new);
    assert_eq!(at_once[FOLDER].get("Paused"), Some(&Variant::from(true)));
    assert_eq!(at_once[FOLDER].len(), 1);
    assert!(find_changed(AT_ONCE, &new, &new).is_empty() && find_changed(COALESCED, &new, &new).is_empty());
}
