use crate::config::AccountConfig;

use super::*;

fn config_with(drive: Option<&str>) -> (Config, AccountId) {
    let id = AccountId::new("3f9a1c0e5b7d");
    let mut account = AccountConfig::new(id.clone(), "ann@contoso.com");
    account.drive_id = drive.and_then(DriveId::new);
    (Config { accounts: vec![account], ..Config::default() }, id)
}

fn drive(text: &str) -> DriveId {
    DriveId::new(text).unwrap()
}

/// The account's own recorded drive is taken; another drive is another account, no drive
/// recorded has nothing to compare with, and a removed account takes nothing.
#[test]
fn a_grant_is_taken_only_for_the_accounts_own_recorded_drive() {
    let (config, id) = config_with(Some("D1"));
    assert_eq!(grant_refusal(&config, &id, &drive("D1"), "ann@contoso.com"), None);
    assert_eq!(grant_refusal(&config, &id, &drive("D2"), "ann@contoso.com"), Some(GrantFailure::OtherAccount { who: "ann@contoso.com".into() }));
    let (unrecorded, id) = config_with(None);
    assert_eq!(grant_refusal(&unrecorded, &id, &drive("D1"), "ann@contoso.com"), Some(GrantFailure::DriveNotKnown));
    assert_eq!(grant_refusal(&config, &AccountId::new("000000000000"), &drive("D1"), "ann@contoso.com"), Some(GrantFailure::Removed));
}
