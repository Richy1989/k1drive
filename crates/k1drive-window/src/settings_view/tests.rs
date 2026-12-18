use zbus::zvariant::{OwnedObjectPath, Value};

use k1drive_text::CloudService;

use super::*;
use crate::app_registration::AppRegistration;
use crate::daemon_connection::DaemonEvent;
use crate::properties::testing::of;

const PATH: &str = "/io/github/kartas39/K1Drive/Accounts/0123456789ab";

fn list() -> AccountList {
    let mut list = AccountList::new(String::new(), "1", "c");
    let path = OwnedObjectPath::try_from(PATH).unwrap();
    list.apply_daemon(DaemonEvent::Fetched(Ok(of([("List", Value::from(vec![path]))]))));
    let record = list.record_mut(PATH).unwrap();
    record.account_available = true;
    record.sync_available = true;
    record.account.state = SIGNED_IN.into();
    record.account.mode = READ_WRITE.into();
    record.folder.path = "/home/u/OneDrive".into();
    list
}

#[test]
fn a_signed_in_two_way_account() {
    let list = list();
    let data = account_settings(&list, list.record(PATH), "/home/u");
    assert!(data.available && data.signed_in && data.has_folder);
    assert!(data.two_way && data.two_way_enabled);
    assert!(data.two_way_description.starts_with("What you add, change"));
    assert_eq!(data.mode_line, "");
    assert_eq!(data.person, "Microsoft account");
    assert_eq!(data.folder_text, "~/OneDrive");
    assert!(data.another_folder && data.remove_enabled && !data.removing);
}

#[test]
fn a_switch_under_way_shows_the_mode_asked_for_and_what_it_waits_for() {
    let mut list = list();
    let record = list.record_mut(PATH).unwrap();
    record.account.mode = READ_ONLY.into();
    let data = account_settings(&list, list.record(PATH), "/home/u");
    assert!(!data.two_way);
    assert!(data.two_way_description.ends_with("Turning it on opens your browser once more to allow K1Drive to change your files."));

    let record = list.record_mut(PATH).unwrap();
    record.switching_to = READ_WRITE.into();
    let data = account_settings(&list, list.record(PATH), "/home/u");
    assert!(data.two_way && !data.two_way_enabled);
    assert_eq!(data.mode_line, "Starting the sign-in…");
    list.record_mut(PATH).unwrap().sign_in_url = "https://login".into();
    let data = account_settings(&list, list.record(PATH), "/home/u");
    assert!(data.mode_sign_in_pending && data.copy_link_enabled);
    assert_eq!(data.mode_line, "Waiting for you to allow K1Drive to change your files in your browser…");

    let record = list.record_mut(PATH).unwrap();
    record.switching_to.clear();
    record.sign_in_url.clear();
    record.account.mode = READ_WRITE.into();
    record.account.read_only_wanted = true;
    record.account.unsent_before_read_only = 2;
    let data = account_settings(&list, list.record(PATH), "/home/u");
    assert!(!data.two_way && data.read_only_pending && data.read_only_buttons_enabled);
    assert!(data.mode_line.starts_with("Switching to read-only: 2 changes still to send."));
}

#[test]
fn a_two_way_folder_that_cannot_be_watched_says_so() {
    let mut list = list();
    list.record_mut(PATH).unwrap().folder.writable = false;
    let data = account_settings(&list, list.record(PATH), "/home/u");
    assert!(data.two_way_description.starts_with("Two-way sync is on, but the folder can't be watched"));
}

/// What the service refuses while the account waits for the Secret Service is not offered:
/// neither a change of app registration nor a disconnect.
#[test]
fn an_account_waiting_for_the_secret_service_offers_no_change_of_registration_and_no_disconnect() {
    let mut list = list();
    list.record_mut(PATH).unwrap().account.state = WAITING_FOR_SECRET_SERVICE.into();
    let data = account_settings(&list, list.record(PATH), "/home/u");
    assert!(!data.signed_in && !data.two_way_enabled);
    assert!(!data.change_registration_enabled && !data.remove_enabled);
    assert!(data.has_folder, "its folder is shown");
}

#[test]
fn a_refused_disconnect_is_said_on_its_account() {
    let mut list = list();
    let path = OwnedObjectPath::try_from(PATH).unwrap();
    list.remove(&path);
    assert!(account_settings(&list, list.record(PATH), "/").removing);
    assert!(!account_settings(&list, list.record(PATH), "/").remove_enabled);
    list.apply_daemon(DaemonEvent::Removed { path, answer: Err("busy".into()) });
    assert_eq!(account_settings(&list, list.record(PATH), "/").remove_error, "This account was not disconnected: busy");
}

#[test]
fn the_free_space_typed_is_a_whole_number_in_its_range() {
    assert_eq!(free_space_reserve("12", 10), Some(12));
    assert_eq!(free_space_reserve(" 12.6 ", 10), Some(13));
    assert_eq!(free_space_reserve("10", 10), None);
    assert_eq!(free_space_reserve("-5", 10), Some(0));
    assert_eq!(free_space_reserve("1e9", 10), Some(FREE_SPACE_RESERVE_LIMIT));
    assert_eq!(free_space_reserve("ten", 10), None);
}

#[test]
fn settings_show_the_daemons_choices() {
    let mut list = list();
    list.on_battery = "pause".into();
    let data = app_settings(&list, &DesktopSettings::default());
    assert_eq!(data.on_battery, 2);
    assert!(data.pause_on_metered && data.available);
    list.on_battery = "odd".into();
    assert_eq!(app_settings(&list, &DesktopSettings::default()).on_battery, 0);

    let shown = |list: &AccountList| {
        let data = app_settings(list, &DesktopSettings::default());
        (data.proxy, data.proxy_address.to_string())
    };
    assert_eq!(shown(&list), (0, String::new()));
    (list.proxy, list.proxy_address) = ("none".into(), "socks5://proxy.example:1080".into());
    assert_eq!(shown(&list), (1, "socks5://proxy.example:1080".into()));
    list.proxy = "manual".into();
    assert_eq!(shown(&list).0, 2);
    (list.proxy, list.proxy_address) = ("system".into(), String::new());
    list.manual_proxy_edit = Some(crate::account_list::ManualProxyEdit { is_saving: true, refusal: String::new() });
    assert_eq!(shown(&list), (2, String::new()), "Manual, while it is edited");
    let data = app_settings(&list, &DesktopSettings::default());
    assert!(data.proxy_editing && data.proxy_saving && data.proxy_refusal.is_empty());
    assert!(!data.secrets_in_files, "the system's wallet");
    list.secret_store = "files".into();
    assert!(app_settings(&list, &DesktopSettings::default()).secrets_in_files);
}

#[test]
fn adding_a_onedrive_shows_its_intro_only_with_none() {
    let mut list = AccountList::new(String::new(), "1", "c");
    assert!(sign_in(&list).intro);
    list.add_account(CloudService::OneDrive, &AppRegistration::default(), READ_ONLY);
    let data = sign_in(&list);
    assert!(!data.intro && data.adding && !data.copy_link_enabled);
}

/// The app registration in words, and no other sign-in of the account offered while a change
/// of it is under way.
#[test]
fn the_app_registration_and_its_change() {
    let mut list = list();
    let data = account_settings(&list, list.record(PATH), "/home/u");
    assert_eq!(data.registration, "K1Drive's own");
    assert!(data.change_registration_enabled && !data.registration_sign_in_pending);

    let own = AppRegistration { client_id: "0f8fad5b-d9cb-469f-a165-70867728950e".into(), tenant: String::new(), secret: String::new() };
    list.record_mut(PATH).unwrap().set_app_registration(&own);
    let data = account_settings(&list, list.record(PATH), "/home/u");
    assert!(!data.change_registration_enabled && !data.two_way_enabled && !data.registration_sign_in_pending);
    list.record_mut(PATH).unwrap().sign_in_url = "https://login".into();
    let data = account_settings(&list, list.record(PATH), "/home/u");
    assert!(data.registration_sign_in_pending && data.copy_link_enabled);
    assert!(data.registration_hint.starts_with("If Microsoft shows an error"));

    // Not while a switch to two-way waits, nor while the account signs in.
    let record = list.record_mut(PATH).unwrap();
    record.cancel_registration_change();
    record.switching_to = READ_WRITE.into();
    assert!(!account_settings(&list, list.record(PATH), "/home/u").change_registration_enabled);
    let record = list.record_mut(PATH).unwrap();
    record.switching_to.clear();
    record.account.state = SIGNING_IN.into();
    assert!(!account_settings(&list, list.record(PATH), "/home/u").change_registration_enabled);
}

/// The consent to reach all files, of an organization's account alone: what it reaches, and Allow
/// Access while it is not given and no other sign-in of the account is under way.
#[test]
fn the_files_shared_with_an_organizations_account() {
    let mut list = list();
    for consent in ["", "not-needed"] {
        list.record_mut(PATH).unwrap().account.all_files_consent = consent.into();
        assert!(!account_settings(&list, list.record(PATH), "/home/u").all_files_shown, "{consent:?}");
    }
    list.record_mut(PATH).unwrap().account.all_files_consent = ALL_FILES_NOT_GIVEN.into();
    let data = account_settings(&list, list.record(PATH), "/home/u");
    assert!(data.all_files_shown && !data.all_files_given && data.allow_all_files_enabled && !data.all_files_sign_in_pending);
    assert_eq!(data.all_files_description, "Only this account's own files. Your organization's administrator may have to approve more.");

    list.record_mut(PATH).unwrap().ask_all_files_consent();
    let data = account_settings(&list, list.record(PATH), "/home/u");
    assert!(!data.allow_all_files_enabled && !data.change_registration_enabled && !data.two_way_enabled);
    list.record_mut(PATH).unwrap().sign_in_url = "https://login".into();
    let data = account_settings(&list, list.record(PATH), "/home/u");
    assert!(data.all_files_sign_in_pending && data.copy_link_enabled);

    let record = list.record_mut(PATH).unwrap();
    record.cancel_all_files_consent();
    record.switching_to = READ_WRITE.into();
    assert!(!account_settings(&list, list.record(PATH), "/home/u").allow_all_files_enabled, "not while a switch waits");
    let record = list.record_mut(PATH).unwrap();
    record.switching_to.clear();
    record.account.all_files_consent = ALL_FILES_GIVEN.into();
    let data = account_settings(&list, list.record(PATH), "/home/u");
    assert!(data.all_files_shown && data.all_files_given);
    assert_eq!(data.all_files_description, "K1Drive can reach files shared with you and your organization's libraries.");
    list.record_mut(PATH).unwrap().account.state = "signed-out".into();
    assert!(!account_settings(&list, list.record(PATH), "/home/u").all_files_shown, "signed out: not shown");
}

#[test]
fn adding_with_an_app_registration_of_the_users_own_says_what_to_do_when_it_does_not_fit() {
    let mut list = AccountList::new(String::new(), "1", "c");
    list.add_account(CloudService::OneDrive, &AppRegistration::default(), READ_ONLY);
    assert_eq!(sign_in(&list).wait_description, "If no browser opened, copy the link and open it in one.");
    list.adding = None;
    list.add_account(CloudService::OneDrive, &AppRegistration { client_id: "0f8fad5b-d9cb-469f-a165-70867728950e".into(), tenant: String::new(), secret: String::new() }, READ_ONLY);
    assert!(sign_in(&list).wait_description.ends_with("see “Your own app registration” in the user guide, then Cancel."));
}
