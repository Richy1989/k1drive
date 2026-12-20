use zbus::{OwnedObjectPath, Variant};


use k1drive_text::CloudService;

use super::*;
use crate::account_connection::AccountCall;
use crate::account_record::{READ_ONLY, READ_WRITE};
use crate::properties::testing::of;

const FIRST: &str = "/io/github/kartas39/K1Drive/Accounts/aaaaaaaaaaaa";
const SECOND: &str = "/io/github/kartas39/K1Drive/Accounts/bbbbbbbbbbbb";

fn path(text: &str) -> OwnedObjectPath {
    OwnedObjectPath::try_from(text).unwrap()
}

fn listed(paths: &[&str]) -> DaemonEvent {
    let list: Vec<OwnedObjectPath> = paths.iter().map(|text| path(text)).collect();
    DaemonEvent::Changed { properties: of([("List", Variant::from(list))]), invalidated: false }
}

fn running(paths: &[&str]) -> AccountList {
    let mut list = AccountList::new(String::new(), "0.2.99", "abc1234def");
    let accounts: Vec<OwnedObjectPath> = paths.iter().map(|text| path(text)).collect();
    list.apply_daemon(DaemonEvent::Fetched(Ok(of([
        ("List", Variant::from(accounts)),
        ("Version", Variant::from("0.2.99")),
        ("Commit", Variant::from("abc1234def")),
    ]))));
    list
}

#[test]
fn a_new_account_gets_a_record_that_reads_itself() {
    let mut list = running(&[]);
    let effects = list.apply_daemon(listed(&[FIRST]));
    assert_eq!(list.records().len(), 1);
    assert_eq!(
        effects.calls,
        vec![
            Call::Account(path(FIRST), AccountCall::FetchAccount { then_mode_call: None }),
            Call::Account(path(FIRST), AccountCall::FetchSync { round: 1 }),
        ]
    );
}

#[test]
fn records_follow_the_list_in_its_order() {
    let mut list = running(&[FIRST, SECOND]);
    list.apply_daemon(listed(&[SECOND]));
    let paths: Vec<&str> = list.records().iter().map(|record| record.path.as_str()).collect();
    assert_eq!(paths, [SECOND]);
}

#[test]
fn the_remembered_account_is_shown_whenever_it_is_there() {
    let mut list = AccountList::new("bbbbbbbbbbbb".into(), "1", "c");
    list.apply_daemon(listed(&[FIRST]));
    assert_eq!(list.current().unwrap().path.as_str(), FIRST);
    list.apply_daemon(listed(&[FIRST, SECOND]));
    assert_eq!(list.current().unwrap().path.as_str(), SECOND);
}

#[test]
fn the_account_shown_stays_else_the_first_is() {
    let mut list = running(&[FIRST, SECOND]);
    assert_eq!(list.current().unwrap().path.as_str(), FIRST);
    let effects = list.select(SECOND);
    assert_eq!(effects.remember.as_deref(), Some("bbbbbbbbbbbb"));
    assert_eq!(list.select(SECOND).remember, None);
    list.apply_daemon(listed(&[SECOND, FIRST]));
    assert_eq!(list.current().unwrap().path.as_str(), SECOND);
    list.apply_daemon(listed(&[FIRST]));
    assert_eq!(list.current().unwrap().path.as_str(), FIRST);
    list.apply_daemon(listed(&[]));
    assert!(list.current().is_none());
}

#[test]
fn adding_signs_in_opens_the_page_and_shows_the_account_once_listed() {
    let mut list = running(&[FIRST]);
    assert_eq!(
        list.add_account(CloudService::OneDrive, &AppRegistration::default(), READ_ONLY).calls,
        vec![Call::Daemon(DaemonCall::SignIn { service: CloudService::OneDrive, attempt: 1, registration: AppRegistration::default(), mode: READ_ONLY.into() })]
    );
    assert_eq!(list.add_account(CloudService::OneDrive, &AppRegistration::default(), READ_ONLY), ListEffects::default());
    let effects = list.apply_daemon(DaemonEvent::SignInStarted { attempt: 1, answer: Ok((4, "https://login".into())) });
    assert_eq!(effects.open.as_deref(), Some("https://login"));
    list.apply_daemon(DaemonEvent::SignInFinished {
        number: 4,
        outcome: "signed-in".into(),
        message: "Work".into(),
        account: SECOND.into(),
    });
    assert!(list.adding.is_some());
    let effects = list.apply_daemon(listed(&[FIRST, SECOND]));
    assert!(list.adding.is_none());
    assert_eq!(effects.added, Some(path(SECOND)));
    assert_eq!(effects.remember.as_deref(), Some("bbbbbbbbbbbb"));
    assert_eq!(list.current().unwrap().path.as_str(), SECOND);
}

#[test]
fn an_answer_for_an_adding_that_ended_is_dropped() {
    let mut list = running(&[]);
    list.add_account(CloudService::OneDrive, &AppRegistration::default(), READ_ONLY);
    list.apply_daemon(DaemonEvent::OwnerChanged(false));
    assert!(list.adding.is_none());
    assert!(list.failed_sign_in.as_ref().is_some_and(|failed| failed.why.starts_with("The K1Drive service stopped")));
    list.add_account(CloudService::OneDrive, &AppRegistration::default(), READ_ONLY);
    let effects = list.apply_daemon(DaemonEvent::SignInStarted { attempt: 1, answer: Ok((4, "https://old".into())) });
    assert_eq!(effects, ListEffects::default());
    assert!(list.adding.is_some());
}

#[test]
fn cancel_asks_the_daemon_and_a_failed_cancel_ends_the_adding() {
    let mut list = running(&[]);
    list.add_account(CloudService::OneDrive, &AppRegistration::default(), READ_ONLY);
    list.apply_daemon(DaemonEvent::SignInStarted { attempt: 1, answer: Ok((4, "https://login".into())) });
    assert_eq!(list.cancel_add().calls, vec![Call::Daemon(DaemonCall::CancelSignIn { number: 4 })]);
    list.apply_daemon(DaemonEvent::SignInCancelled { number: 4, answer: Err("no answer".into()) });
    assert!(list.adding.is_none());
    assert!(list.failed_sign_in.is_none());
}

/// A failed adding keeps why and what it asked, to ask it again, until another starts.
#[test]
fn a_failed_sign_in_keeps_its_request_until_cleared() {
    let mut list = running(&[]);
    let registration = AppRegistration { client_id: "1234".into(), tenant: "organizations".into(), secret: String::new(), ..AppRegistration::default() };
    list.add_account(CloudService::OneDrive, &registration, READ_ONLY);
    list.apply_daemon(DaemonEvent::SignInStarted { attempt: 1, answer: Err("no listener".into()) });
    let request = SignInRequest { service: CloudService::OneDrive, registration, mode: READ_ONLY.into() };
    assert_eq!(list.failed_sign_in, Some(FailedSignIn { why: "no listener".into(), request }));
    list.add_account(CloudService::OneDrive, &AppRegistration::default(), READ_ONLY);
    assert!(list.failed_sign_in.is_none());
}

/// A service of another build refuses the sign-in: the window says to restart it.
#[test]
fn a_sign_in_refused_by_a_service_of_another_build_says_to_restart_it() {
    let mut list = AccountList::new(String::new(), "0.3.0", "def");
    list.apply_daemon(DaemonEvent::Fetched(Ok(of([
        ("List", Variant::from(Vec::<OwnedObjectPath>::new())),
        ("Version", Variant::from("0.2.99")),
        ("Commit", Variant::from("abc")),
    ]))));
    list.add_account(CloudService::OneDrive, &AppRegistration::default(), READ_WRITE);
    list.apply_daemon(DaemonEvent::SignInStarted { attempt: 1, answer: Err("Signature mismatch: got `(sss)`, expected `(ss)`".into()) });
    let why = &list.failed_sign_in.as_ref().unwrap().why;
    assert!(why.starts_with("The K1Drive service is another build than this window."), "{why}");
}

#[test]
fn the_owner_leaving_and_coming_back_reads_everything_again() {
    let mut list = running(&[FIRST]);
    list.apply_daemon(DaemonEvent::OwnerChanged(false));
    assert!(!list.service_available);
    let effects = list.apply_daemon(DaemonEvent::OwnerChanged(true));
    assert_eq!(effects.calls[0], Call::Daemon(DaemonCall::Fetch));
    assert!(effects.calls.contains(&Call::Account(path(FIRST), AccountCall::FetchAccount { then_mode_call: None })));
}

#[test]
fn one_removal_at_a_time_and_its_refusal_is_kept() {
    let mut list = running(&[FIRST, SECOND]);
    assert_eq!(list.remove(&path(FIRST)).calls, vec![Call::Daemon(DaemonCall::Remove(path(FIRST)))]);
    assert_eq!(list.remove(&path(SECOND)), ListEffects::default());
    list.apply_daemon(DaemonEvent::Removed { path: path(FIRST), answer: Err("busy".into()) });
    assert!(list.removing.is_none());
    assert_eq!(list.remove_failed, Some(path(FIRST)));
    assert_eq!(list.remove_error, "busy");
}

#[test]
fn the_daemon_of_another_build_is_named() {
    let mut list = running(&[]);
    assert_eq!(list.daemon_build_mismatch(), "");
    list.apply_daemon(DaemonEvent::Fetched(Ok(of([("Version", Variant::from("0.2.4"))]))));
    assert_eq!(list.daemon_build_mismatch(), "Service: 0.2.4 — restart it to use this version");
    // Two builds of main between releases: one version, another commit.
    list.apply_daemon(DaemonEvent::Fetched(Ok(of([
        ("Version", Variant::from("0.2.99")),
        ("Commit", Variant::from("5254595123456789")),
    ]))));
    assert_eq!(list.daemon_build_mismatch(), "Service: commit 5254595 — restart it to use this version");
    list.apply_daemon(DaemonEvent::Fetched(Ok(of([]))));
    assert_eq!(list.daemon_build_mismatch(), "Service: an older version — restart it to use this version");
    list.apply_daemon(DaemonEvent::OwnerChanged(false));
    assert_eq!(list.daemon_build_mismatch(), "");
    assert_eq!(list.version_line(), "Version 0.2.99 · commit abc1234");
}

#[test]
fn a_label_breaking_a_rule_says_which() {
    let mut list = running(&[FIRST, SECOND]);
    list.apply_account(
        &path(FIRST),
        AccountEvent::Changed {
            interface: k1drive_dbus::ACCOUNT_INTERFACE_NAME.into(),
            properties: of([("Label", Variant::from("Work"))]),
            invalidated: false,
        },
    );
    assert_eq!(list.label_problem("  ", SECOND), "Enter a name for the account.");
    assert_eq!(list.label_problem(&"я".repeat(41), SECOND), "A name can be at most 40 characters long.");
    assert_eq!(list.label_problem(&"я".repeat(40), SECOND), "");
    assert_eq!(list.label_problem("a/b", SECOND), "A name cannot contain “/”.");
    assert_eq!(list.label_problem("a\u{7}b", SECOND), "A name cannot contain control characters.");
    assert!(list.label_problem("0123456789AB", SECOND).starts_with("A name cannot be 12 hexadecimal digits"));
    assert_eq!(list.label_problem("WORK", SECOND), "Another account is already called Work.");
    assert_eq!(list.label_problem("WORK", FIRST), "");
}

fn proxy_said(proxy: &str, address: &str) -> DaemonEvent {
    DaemonEvent::Changed { properties: of([("Proxy", Variant::from(proxy)), ("ProxyAddress", Variant::from(address))]), invalidated: false }
}

/// System and No proxy go to the service at once; so does Manual with an address kept.
#[test]
fn a_proxy_chosen_goes_to_the_service() {
    let mut list = running(&[]);
    assert_eq!(list.shown_proxy(), "system", "until the service says");
    assert_eq!(list.choose_proxy("none").calls, vec![Call::Daemon(DaemonCall::SetProxy("none".into()))]);
    list.apply_daemon(proxy_said("none", "http://proxy.example:3128"));
    assert_eq!(list.shown_proxy(), "none");
    assert_eq!(list.choose_proxy("manual").calls, vec![Call::Daemon(DaemonCall::SetProxy("manual".into()))]);
    assert_eq!(list.shown_proxy(), "none", "until the service says");
    list.apply_daemon(proxy_said("manual", "http://proxy.example:3128"));
    assert_eq!((list.shown_proxy(), list.proxy_address.as_str()), ("manual", "http://proxy.example:3128"));
}

/// The newer release the service found is kept as it says it, none until it does.
#[test]
fn the_newer_release_is_the_services() {
    let mut list = running(&[]);
    assert_eq!(list.newer_release, Default::default());
    let page = "https://github.com/kartas39/k1drive/releases/tag/v0.4.0";
    let newer = Variant::from(zbus::Structure::from(("0.4.0", page)));
    list.apply_daemon(DaemonEvent::Changed { properties: of([("NewerRelease", newer)]), invalidated: false });
    assert_eq!(list.newer_release, ("0.4.0".into(), page.into()));
}

/// Manual with no manual proxy kept asks nothing and opens its editing, shown while the
/// service still says `system`. Save sends what is typed, once until it is answered; a refusal
/// keeps the editing open with the reason, and a Save that goes through closes it. Cancel
/// sends nothing and takes the refusal with it; another choice ends an editing too.
#[test]
fn the_manual_proxy_is_edited_then_saved_or_cancelled() {
    let mut list = running(&[]);
    assert!(list.choose_proxy("manual").calls.is_empty());
    assert_eq!((list.shown_proxy(), list.manual_proxy_edit.clone()), ("manual", Some(ManualProxyEdit::default())));
    list.apply_daemon(proxy_said("system", ""));
    assert_eq!(list.shown_proxy(), "manual", "the service saying system does not take it back");
    let typed = |address: &str, user: &str, password: &str| ManualProxy { address: address.into(), user_name: user.into(), password: password.into() };
    let ftp = typed("ftp://x:1", "", "");
    assert_eq!(list.save_manual_proxy(ftp.clone()).calls, vec![Call::Daemon(DaemonCall::SetManualProxy(ftp.clone()))]);
    assert!(list.save_manual_proxy(ftp).calls.is_empty(), "not again until it is answered");
    list.apply_daemon(DaemonEvent::ManualProxySet(Err("ftp:// proxies are not supported".into())));
    assert_eq!(list.manual_proxy_edit, Some(ManualProxyEdit { is_saving: false, refusal: "ftp:// proxies are not supported".into() }));
    assert_eq!((list.shown_proxy(), list.action_error.as_str()), ("manual", ""), "the refusal is the editing's");

    let login = typed("http://proxy.example:3128", "ann", "pa55w0rd");
    assert!(!format!("{login:?}").contains("pa55w0rd"), "never in a log");
    assert_eq!(list.save_manual_proxy(login).calls.len(), 1);
    assert!(list.choose_proxy("system").calls.is_empty() && list.cancel_manual_proxy().calls.is_empty());
    assert!(list.manual_proxy_edit.as_ref().is_some_and(|edit| edit.is_saving), "neither ends an editing whose Save waits");
    let said = [("Proxy", Variant::from("manual")), ("ProxyAddress", Variant::from("http://proxy.example:3128")), ("ProxyUserName", Variant::from("ann"))];
    list.apply_daemon(DaemonEvent::Changed { properties: of(said), invalidated: false });
    list.apply_daemon(DaemonEvent::ManualProxySet(Ok(())));
    assert_eq!(list.manual_proxy_edit, None);
    assert_eq!((list.shown_proxy(), list.proxy_user_name.as_str()), ("manual", "ann"));
    assert_eq!(list.secret_store, "secret-service");
    list.apply_daemon(DaemonEvent::Changed { properties: of([("SecretStore", Variant::from("files"))]), invalidated: false });
    assert_eq!(list.secret_store, "files", "the place of the password, as it changes");

    list.edit_manual_proxy();
    list.save_manual_proxy(typed("http://proxy.example", "", ""));
    list.apply_daemon(DaemonEvent::ManualProxySet(Err("http://proxy.example has no port, such as :3128".into())));
    assert!(list.cancel_manual_proxy().calls.is_empty());
    assert_eq!(list.manual_proxy_edit, None);

    list.edit_manual_proxy();
    assert_eq!(list.choose_proxy("none").calls, vec![Call::Daemon(DaemonCall::SetProxy("none".into()))]);
    assert_eq!(list.manual_proxy_edit, None, "another choice ends an editing");
}

#[test]
fn a_refused_setting_is_the_action_error() {
    let mut list = running(&[]);
    assert_eq!(list.set_on_battery("pause").calls, vec![Call::Daemon(DaemonCall::SetOnBattery("pause".into()))]);
    list.apply_daemon(DaemonEvent::SettingSet(Err("invalid".into())));
    assert_eq!(list.action_error, "invalid");
    list.set_pause_on_metered(false);
    assert!(list.action_error.is_empty());
}
