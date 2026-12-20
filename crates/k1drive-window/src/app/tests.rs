use std::time::{Duration, Instant};

use k1drive_dbus::overall::{Reason, State};
use k1drive_dbus::rows::Conflict;
use zbus::{OwnedObjectPath, Variant};

use k1drive_text::CloudService;

use super::*;
use crate::account_connection::{AccountCall, AccountEvent, CallError};
use crate::app_registration::AppRegistration;
use crate::daemon_connection::{DaemonCall, DaemonEvent};
use crate::properties::testing::of;

const FIRST: &str = "/io/github/kartas39/K1Drive/Accounts/aaaaaaaaaaaa";
const SECOND: &str = "/io/github/kartas39/K1Drive/Accounts/bbbbbbbbbbbb";

fn path(text: &str) -> OwnedObjectPath {
    OwnedObjectPath::try_from(text).unwrap()
}

fn listed(paths: &[&str]) -> Message {
    let list: Vec<OwnedObjectPath> = paths.iter().map(|text| path(text)).collect();
    Message::Bus(Event::Daemon(DaemonEvent::Fetched(Ok(of([("List", Variant::from(list))])))))
}

/// An app whose accounts answer, each with a folder that syncs.
fn app(paths: &[&str]) -> App {
    let mut app = App::new(AccountList::new(String::new(), "1", "c"), DesktopSettings::default(), "/home/u".into());
    app.message(listed(paths), Instant::now());
    for path in paths {
        let record = app.list.record_mut(path).unwrap();
        record.account_available = true;
        record.sync_available = true;
        record.folder.path = format!("/home/u/{}", &path[path.len() - 4..]);
        record.folder.overall_reason = Some(Reason::UpToDate);
        record.folder.sync_reason = Some(Reason::UpToDate);
        record.folder.overall_state = Some(State::Ok);
    }
    // What the page loads with, loaded: a test sees only what its own step asks for.
    app.action(Action::Search(String::new()), Instant::now());
    app
}

/// The kind of the window's own dialog open, and what is wrong with a folder refused in it.
fn dialog(app: &App) -> Option<(&str, &str)> {
    app.dialog.as_ref().map(|dialog| (dialog.kind.as_str(), dialog.refusal.as_ref().map_or("", |refusal| refusal.reason.as_str())))
}

/// The service's answer to `Register` of `folder` for `account`: taken, or refused by `name`.
fn registered(account: &str, folder: &str, answer: Result<(), &str>) -> Message {
    let answer = answer.map_err(|name| CallError {
        name: format!("{}.{name}", k1drive_dbus::ERROR_PREFIX),
        message: format!("{name}, in the service's words"),
        values: Default::default(),
    });
    Message::Bus(Event::Account(path(account), AccountEvent::FolderRegistered { folder: folder.to_owned(), answer }))
}

/// The service's answer to `Unregister` of the folder of `account`, before `register`.
fn unregistered(account: &str, register: &str, answer: Result<(), &str>) -> Message {
    let answer = answer.map_err(str::to_owned);
    Message::Bus(Event::Account(path(account), AccountEvent::Unregistered { register: register.to_owned(), answer }))
}

fn calls(commands: &[Command]) -> Vec<AccountCall> {
    commands
        .iter()
        .filter_map(|command| match command {
            Command::Call(Call::Account(_, call)) => Some(call.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn with_no_service_status_shows_and_with_no_account_adding_one() {
    let mut app = App::new(AccountList::new(String::new(), "1", "c"), DesktopSettings::default(), String::new());
    assert_eq!(app.page, STATUS);
    app.message(listed(&[]), Instant::now());
    assert_eq!(app.page, SIGN_IN);
    app.action(Action::ShowPage("issues".into()), Instant::now());
    assert_eq!(app.page, SIGN_IN);
    app.action(Action::ShowPage("settings".into()), Instant::now());
    assert_eq!(app.page, "settings");
}

#[test]
fn an_account_added_is_shown_with_the_dialog_that_picks_its_folder() {
    let mut app = app(&[FIRST]);
    assert!(app.action(Action::AddAccount, Instant::now()).is_empty());
    let commands = app.action(Action::AddInMode(READ_WRITE.into()), Instant::now());
    assert!(commands.contains(&Command::Call(Call::Daemon(DaemonCall::SignIn {
        service: CloudService::OneDrive,
        attempt: 1,
        registration: AppRegistration::default(),
        mode: READ_WRITE.into()
    }))));
    assert_eq!(app.page, SIGN_IN);
    app.message(Message::Bus(Event::Daemon(DaemonEvent::SignInStarted { attempt: 1, answer: Ok((3, "https://login".into())) })), Instant::now());
    app.message(
        Message::Bus(Event::Daemon(DaemonEvent::SignInFinished { number: 3, outcome: "signed-in".into(), message: String::new(), account: SECOND.into() })),
        Instant::now(),
    );
    let commands = app.message(listed(&[FIRST, SECOND]), Instant::now());
    assert_eq!(app.page, STATUS);
    assert!(commands.contains(&Command::ChooseFolder));
    assert!(commands.contains(&Command::Remember("bbbbbbbbbbbb".into())));
}

const OWN: &str = "0f8fad5b-d9cb-469f-a165-70867728950e";

fn own(tenant: &str) -> AppRegistration {
    AppRegistration { client_id: OWN.into(), tenant: tenant.into(), secret: String::new(), ..AppRegistration::default() }
}

/// Adding an account asks how it syncs before its sign-in: Sign In… starts the sign-in in the mode
/// chosen, and with none chosen, or something that is no mode, nothing starts; Cancel closes the
/// dialog with nothing started. While an adding waits for its browser, its page instead.
#[test]
fn a_onedrive_is_added_in_the_mode_chosen() {
    let fresh = || app(&[FIRST]);
    let sign_in = |mode: &str| vec![Command::Call(Call::Daemon(DaemonCall::SignIn { service: CloudService::OneDrive, attempt: 1, registration: AppRegistration::default(), mode: mode.into() }))];
    let asked = Dialog { kind: MODE_CHOICE.into(), registration: Some(AppRegistration::default()), ..Dialog::default() };
    // Sign In… of no open question starts nothing.
    let mut app = fresh();
    assert!(app.action(Action::AddInMode(READ_ONLY.into()), Instant::now()).is_empty());
    assert!(app.list.adding.is_none());

    // Cancel.
    assert!(app.action(Action::AddAccount, Instant::now()).is_empty());
    assert_eq!(app.dialog, Some(asked.clone()));
    assert_eq!(app.page, STATUS);
    assert!(app.action(Action::CloseDialog, Instant::now()).is_empty());
    assert_eq!((app.dialog.as_ref(), app.list.adding.is_some()), (None, false));

    // Nothing chosen, or what is no mode: the dialog stays and nothing starts.
    app.action(Action::AddAccount, Instant::now());
    for nothing in ["", "two-way"] {
        assert!(app.action(Action::AddInMode(nothing.into()), Instant::now()).is_empty());
        assert_eq!(app.dialog, Some(asked.clone()));
    }

    // Read-only: its sign-in, and the page that waits for it.
    assert_eq!(app.action(Action::AddInMode(READ_ONLY.into()), Instant::now()), sign_in(READ_ONLY));
    assert_eq!((app.dialog.as_ref(), app.page), (None, SIGN_IN));

    // While it waits: its page, and no question.
    app.action(Action::ShowPage(STATUS.into()), Instant::now());
    assert!(app.action(Action::AddAccount, Instant::now()).is_empty());
    assert_eq!((app.dialog.as_ref(), app.page), (None, SIGN_IN));

    // Two-way sync.
    let mut app = fresh();
    app.action(Action::AddAccount, Instant::now());
    assert_eq!(app.action(Action::AddInMode(READ_WRITE.into()), Instant::now()), sign_in(READ_WRITE));
    assert_eq!((app.dialog.as_ref(), app.page), (None, SIGN_IN));
}

/// Add Account with Own Application asks for the registration, and its Next asks how the
/// account syncs, whose Sign In… adds it with that registration in that mode; while an adding
/// waits for its browser, it shows that adding's page.
#[test]
fn a_onedrive_is_added_with_an_app_registration_of_the_users_own() {
    let mut app = app(&[FIRST]);
    app.action(Action::AddWithOwnApplication, Instant::now());
    assert_eq!(app.dialog, Some(Dialog { kind: OWN_APPLICATION.into(), ..Dialog::default() }));
    assert_eq!(app.page, STATUS);
    // Nothing typed, or a client ID that is none: no sign-in.
    assert!(!app.registration_check(&AppRegistration::default()).ready);
    assert!(app.action(Action::RegistrationAccepted(own("contoso/x")), Instant::now()).is_empty());
    assert!(app.dialog.is_some());

    assert!(app.action(Action::RegistrationAccepted(own(" contoso.onmicrosoft.com")), Instant::now()).is_empty());
    let asked = Dialog { kind: MODE_CHOICE.into(), registration: Some(own(" contoso.onmicrosoft.com")), ..Dialog::default() };
    assert_eq!(app.dialog, Some(asked));
    let commands = app.action(Action::AddInMode(READ_WRITE.into()), Instant::now());
    assert_eq!(
        commands,
        vec![Command::Call(Call::Daemon(DaemonCall::SignIn {
            service: CloudService::OneDrive,
            attempt: 1,
            registration: own("contoso.onmicrosoft.com"),
            mode: READ_WRITE.into()
        }))]
    );
    assert_eq!(app.dialog, None);
    assert_eq!(app.page, SIGN_IN);
    assert!(app.list.adding.as_ref().is_some_and(|wait| wait.own_application()));

    app.action(Action::ShowPage(STATUS.into()), Instant::now());
    app.action(Action::AddWithOwnApplication, Instant::now());
    assert_eq!(app.dialog, None);
    assert_eq!(app.page, SIGN_IN);
}

/// Change App Registration changes the registration of the account it was opened for, to
/// another than the one it has.
#[test]
fn the_app_registration_of_the_account_shown_is_changed_to_another() {
    let mut app = app(&[FIRST]);
    app.list.record_mut(FIRST).unwrap().account.registration = own("");
    app.action(Action::OpenDialog(APP_REGISTRATION.into()), Instant::now());
    assert!(!app.registration_check(&own("common")).ready);
    assert!(app.registration_check(&AppRegistration::default()).ready);
    let commands = app.action(Action::RegistrationAccepted(own("organizations")), Instant::now());
    assert_eq!(calls(&commands), vec![AccountCall::SetAppRegistration { client_id: OWN.into(), tenant: "organizations".into(), call: 1 }]);
    assert_eq!(app.dialog, None);
    // No dialog open: nothing is ready, and nothing is asked.
    assert!(!app.registration_check(&AppRegistration::default()).ready);
    assert!(app.action(Action::RegistrationAccepted(AppRegistration::default()), Instant::now()).is_empty());
}

/// Try Again of an adding that failed asks the same sign-in again: the same registration and mode,
/// with no dialog.
#[test]
fn try_again_asks_the_failed_sign_in_again() {
    let mut app = app(&[FIRST]);
    app.action(Action::AddWithOwnApplication, Instant::now());
    app.action(Action::RegistrationAccepted(own("contoso.onmicrosoft.com")), Instant::now());
    app.action(Action::AddInMode(READ_ONLY.into()), Instant::now());
    app.message(Message::Bus(Event::Daemon(DaemonEvent::SignInStarted { attempt: 1, answer: Err("no listener".into()) })), Instant::now());
    assert_eq!(app.page, SIGN_IN);
    let commands = app.action(Action::RetrySignIn, Instant::now());
    assert_eq!(
        commands,
        vec![Command::Call(Call::Daemon(DaemonCall::SignIn { service: CloudService::OneDrive, attempt: 2, registration: own("contoso.onmicrosoft.com"), mode: READ_ONLY.into() }))]
    );
    assert_eq!(app.dialog, None);
    assert!(app.list.failed_sign_in.is_none());
    // Nothing failed: nothing to ask again.
    app.action(Action::CancelSignIn, Instant::now());
    assert!(app.action(Action::RetrySignIn, Instant::now()).is_empty());
}

#[test]
fn a_sign_in_given_up_goes_back_to_status() {
    let mut app = app(&[FIRST]);
    app.action(Action::AddAccount, Instant::now());
    app.message(Message::Bus(Event::Daemon(DaemonEvent::SignInStarted { attempt: 1, answer: Ok((3, "https://login".into())) })), Instant::now());
    app.action(Action::CancelSignIn, Instant::now());
    app.message(Message::Bus(Event::Daemon(DaemonEvent::SignInCancelled { number: 3, answer: Err("gone".into()) })), Instant::now());
    assert_eq!(app.page, STATUS);
    // The next question asked on Status stays open: the page was already Status.
    app.action(Action::AddWithOwnApplication, Instant::now());
    assert_eq!(app.dialog.as_ref().map(|dialog| dialog.kind.as_str()), Some(OWN_APPLICATION));
}

/// A sign-in the window asked for, waiting in the browser, makes the window modal under its
/// card: an adding, Sign In Again, a switch to two-way sync and a change of app registration.
/// The card's buttons alone act, on the sign-in's page once the service gave it, and the tray
/// or a notification shows no other account. Cancel ends the wait at once; the service leaving
/// ends it too.
#[test]
fn the_window_waits_for_a_sign_in_in_the_browser() {
    let url = "https://login";
    let now = Instant::now();
    let blocked = |app: &mut App| {
        let others = [
            Action::ShowPage(ISSUES.into()),
            Action::SelectAccount(1),
            Action::AddAccount,
            Action::SignInAgain,
            Action::SetTwoWay(false),
            Action::OpenDialog("rename".into()),
            Action::SignOut,
            Action::Quit,
        ];
        for action in others {
            assert!(app.action(action.clone(), now).is_empty(), "{action:?}");
        }
        assert!(app.show_account(Some(&path(SECOND)), "history", now).is_empty());
        assert_eq!((app.current_path(), app.dialog.is_none()), (Some(path(FIRST)), true));
        assert!(app.dialog_over_window());
    };
    let told = |app: &mut App, event: AccountEvent| app.message(Message::Bus(Event::Account(path(FIRST), event)), now);
    let kind = |app: &App| app.browser_wait().map(|wait| wait.kind);

    // An adding: the card from Sign In…, and its page once SignIn answers.
    let mut app = app(&[FIRST, SECOND]);
    app.action(Action::AddAccount, now);
    app.action(Action::AddInMode(READ_ONLY.into()), now);
    assert_eq!(app.browser_wait().map(|wait| (wait.kind, wait.url)), Some((BrowserSignIn::Adding, String::new())));
    assert!(app.action(Action::OpenSignInPage, now).is_empty() && app.action(Action::CopySignInLink, now).is_empty());
    blocked(&mut app);
    app.message(Message::Bus(Event::Daemon(DaemonEvent::SignInStarted { attempt: 1, answer: Ok((3, url.into())) })), now);
    assert_eq!(app.action(Action::OpenSignInPage, now), vec![Command::OpenUrl(url.into())]);
    assert_eq!(app.action(Action::CopySignInLink, now), vec![Command::Copy(url.into())]);
    assert_eq!(app.action(Action::CancelSignIn, now), vec![Command::Call(Call::Daemon(DaemonCall::CancelSignIn { number: 3 }))]);
    let cancelled = DaemonEvent::SignInFinished {
        number: 3,
        outcome: k1drive_dbus::sign_in::CANCELLED.into(),
        message: String::new(),
        account: String::new(),
    };
    app.message(Message::Bus(Event::Daemon(cancelled)), now);
    assert_eq!(kind(&app), None);

    // Sign In Again.
    app.action(Action::SignInAgain, now);
    told(&mut app, AccountEvent::SignInUrl(Ok(url.into())));
    assert_eq!(kind(&app), Some(BrowserSignIn::Again));
    blocked(&mut app);
    assert_eq!(app.action(Action::CopySignInLink, now), vec![Command::Copy(url.into())]);
    assert_eq!(calls(&app.action(Action::CancelSignIn, now)), vec![AccountCall::CancelSignIn]);
    assert_eq!(kind(&app), None, "ended at once, whatever the service answers");

    // A switch to two-way sync.
    let commands = app.action(Action::SetTwoWay(true), now);
    let [AccountCall::SetMode { call, .. }] = &calls(&commands)[..] else { panic!("{commands:?}") };
    told(&mut app, AccountEvent::ModeSet { call: *call, mode: READ_WRITE.into(), answer: Ok(url.into()) });
    assert_eq!(kind(&app), Some(BrowserSignIn::TwoWay));
    blocked(&mut app);
    assert_eq!(calls(&app.action(Action::CancelSignIn, now)), vec![AccountCall::CancelSignIn]);
    assert_eq!(kind(&app), None);

    // A change of app registration, to the user's own: the company may refuse it.
    app.action(Action::OpenDialog(APP_REGISTRATION.into()), now);
    let commands = app.action(Action::RegistrationAccepted(own("organizations")), now);
    let [AccountCall::SetAppRegistration { call, .. }] = &calls(&commands)[..] else { panic!("{commands:?}") };
    told(&mut app, AccountEvent::AppRegistrationSet { call: *call, answer: Ok(url.into()) });
    assert_eq!(app.browser_wait().map(|wait| (wait.kind, wait.own_registration)), Some((BrowserSignIn::Registration, true)));
    blocked(&mut app);
    assert_eq!(calls(&app.action(Action::CancelSignIn, now)), vec![AccountCall::CancelSignIn]);
    assert_eq!(kind(&app), None);

    // The consent to reach all files.
    let commands = app.action(Action::AllowAllFiles, now);
    let [AccountCall::BeginAllFilesConsent { call }] = &calls(&commands)[..] else { panic!("{commands:?}") };
    told(&mut app, AccountEvent::AllFilesConsentBegun { call: *call, answer: Ok(url.into()) });
    assert_eq!(kind(&app), Some(BrowserSignIn::AllFiles));
    blocked(&mut app);
    assert_eq!(calls(&app.action(Action::CancelSignIn, now)), vec![AccountCall::CancelSignIn]);
    assert_eq!(kind(&app), None);

    // The service gone: its sign-in with it.
    app.action(Action::SignInAgain, now);
    told(&mut app, AccountEvent::SignInUrl(Ok(url.into())));
    assert_eq!(kind(&app), Some(BrowserSignIn::Again));
    app.message(Message::Bus(Event::Daemon(DaemonEvent::OwnerChanged(false))), now);
    assert_eq!(kind(&app), None);
}

/// A folder picked is the service's to take: the window sends it as it is and waits for the
/// answer. One refused is said in the window's own message, by the refusal's name, with the
/// window brought forward: an account's forgotten folder with files in it is not empty, as any
/// other, and one with another account's files says so. The dialog that picks a folder opens
/// again only when Choose Another Folder… asks, and Cancel leaves the account as it was.
#[test]
fn a_folder_refused_is_said_in_the_window_and_asked_again_only_on_request() {
    let mut app = app(&[FIRST]);
    let now = Instant::now();
    app.list.record_mut(FIRST).unwrap().folder.path.clear();
    let old = "/home/u/OneDrive".to_owned();
    app.action(Action::ChooseFolder, now);
    let commands = app.message(Message::FolderPicked(Some(old.clone())), now);
    assert_eq!(calls(&commands), vec![AccountCall::Register(old.clone())]);
    assert!(!commands.contains(&Command::ShowWindow));
    assert_eq!(app.folder_set_up(), Some(("~/OneDrive".to_owned(), true)));
    assert!(app.dialog_over_window());
    assert_eq!(app.message(registered(FIRST, &old, Err("NotEmpty")), now), vec![Command::ShowWindow]);
    assert_eq!(dialog(&app), Some((REFUSED_FOLDER, "~/OneDrive is not empty. Hidden files count too.")));
    assert_eq!(app.folder_set_up(), None);
    assert!(app.action(Action::CloseDialog, now).is_empty());
    assert_eq!(dialog(&app), None);

    app.action(Action::ChooseFolder, now);
    app.message(Message::FolderPicked(Some(old.clone())), now);
    app.message(registered(FIRST, &old, Err("ForeignFolder")), now);
    assert_eq!(dialog(&app), Some((REFUSED_FOLDER, "~/OneDrive holds the files of another account's folder.")));
    assert_eq!(app.action(Action::AcceptDialog, now), vec![Command::ChooseFolder]);
    assert_eq!(dialog(&app), None);
    let new = "/home/u/New".to_owned();
    let commands = app.message(Message::FolderPicked(Some(new.clone())), now);
    assert_eq!(calls(&commands), vec![AccountCall::Register(new.clone())]);
    assert!(app.message(registered(FIRST, &new, Ok(())), now).is_empty());
    assert_eq!((dialog(&app), app.folder_set_up()), (None, None));
    assert_eq!(app.list.record(FIRST).unwrap().sync_error, "");

    // What is not about the folder is the account's error line.
    app.action(Action::ChooseFolder, now);
    app.message(Message::FolderPicked(Some(new.clone())), now);
    assert!(app.message(registered(FIRST, &new, Err("AlreadyRegistered")), now).is_empty());
    assert_eq!(dialog(&app), None);
    assert_eq!(app.list.record(FIRST).unwrap().sync_error, "AlreadyRegistered, in the service's words");
}

/// While the service sets up a folder picked, the window is modal, as under the desktop's
/// dialog. The account leaving the list ends the waiting, as it closes the account's dialogs,
/// and an answer that comes after is no one's to say.
#[test]
fn the_window_waits_for_the_service_to_set_up_the_folder() {
    let mut app = app(&[FIRST, SECOND]);
    let now = Instant::now();
    app.action(Action::ChooseFolder, now);
    app.message(Message::FolderPicked(Some("/home/u/New".into())), now);
    assert!(app.action(Action::SelectAccount(1), now).is_empty());
    assert!(app.action(Action::ChooseFolder, now).is_empty());
    assert_eq!(app.current_path(), Some(path(FIRST)));
    app.message(listed(&[SECOND]), now);
    assert_eq!(app.folder_set_up(), None);
    assert!(!app.dialog_over_window());
    assert!(app.message(registered(FIRST, "/home/u/New", Err("NotEmpty")), now).is_empty());
    assert_eq!(dialog(&app), None);
}

/// While the desktop's dialog that picks a folder is open, on its own as over the window, the
/// window is modal: it takes no action, and the tray and a notification show no other account.
/// Once the dialog closes, each works again.
#[test]
fn the_window_waits_for_the_open_folder_dialog() {
    let mut app = app(&[FIRST, SECOND]);
    let now = Instant::now();
    app.action(Action::ChooseFolder, now);
    app.message(Message::FolderDialogOpened { over_window: false }, now);
    // Every action of the window but Type the Path Instead, the one button of its smoke.
    let text = || "x".to_owned();
    let every = [
        Action::ShowPage(ISSUES.into()),
        Action::SelectAccount(1),
        Action::AddAccount,
        Action::AddWithOwnApplication,
        Action::AddInMode(READ_WRITE.into()),
        Action::RetrySignIn,
        Action::OpenUrl(text()),
        Action::OpenDialog("rename".into()),
        Action::CloseDialog,
        Action::AcceptDialog,
        Action::Rename(text()),
        Action::RegistrationAccepted(AppRegistration::default()),
        Action::SyncNow,
        Action::Pause(60),
        Action::Resume,
        Action::OpenFolder,
        Action::SyncAnyway,
        Action::ChooseFolder,
        Action::FolderTyped(text()),
        Action::SignInAgain,
        Action::CancelSignIn,
        Action::CopySignInLink,
        Action::OpenSignInPage,
        Action::StartService,
        Action::ShowServiceLog,
        Action::ToggleHistory,
        Action::Search(text()),
        Action::ShowInFolder(text()),
        Action::CloseFreeUpResult,
        Action::ToggleReason(text()),
        Action::OpenOnWeb,
        Action::ShowBoth(text(), text()),
        Action::DismissConflict(text()),
        Action::RefreshAccountInfo,
        Action::SetTwoWay(false),
        Action::AllowAllFiles,
        Action::SwitchToReadOnlyNow,
        Action::KeepTwoWay,
        Action::SetThumbnails(false),
        Action::SaveFreeSpaceReserve("1".into()),
        Action::AddIgnorePattern(text()),
        Action::RemoveIgnorePattern(text()),
        Action::SignOut,
        Action::SetStartAtLogin(true),
        Action::SetShowProgress(false),
        Action::SetShowInPlaces(true),
        Action::SetTrayPerAccount(true),
        Action::SetPauseOnMetered(true),
        Action::SetOnBattery(1),
        Action::ChooseProxy(1),
        Action::EditManualProxy,
        Action::SaveManualProxy(Default::default()),
        Action::CancelManualProxy,
        Action::Quit,
    ];
    let desktop = app.desktop.clone();
    for action in every {
        assert!(app.action(action.clone(), now).is_empty(), "{action:?}");
    }
    assert!(app.show_account(Some(&path(SECOND)), "history", now).is_empty());
    assert_eq!((app.page, app.current_path(), dialog(&app)), (STATUS, Some(path(FIRST)), None));
    assert!(!app.history_shown && app.search.is_empty() && app.desktop == desktop);

    app.message(Message::FolderPicked(None), now);
    app.action(Action::ShowPage(ISSUES.into()), now);
    assert_eq!(app.page, ISSUES);
    app.action(Action::SelectAccount(1), now);
    assert_eq!(app.current_path(), Some(path(SECOND)));
    app.show_account(Some(&path(FIRST)), "history", now);
    assert_eq!((app.page, app.current_path()), (STATUS, Some(path(FIRST))));
    app.action(Action::AddWithOwnApplication, now);
    assert_eq!(dialog(&app), Some((OWN_APPLICATION, "")));
    app.action(Action::CloseDialog, now);
    app.action(Action::AddAccount, now);
    assert_eq!(dialog(&app), Some((MODE_CHOICE, "")));
    app.action(Action::CloseDialog, now);
    assert_eq!(app.action(Action::ChooseFolder, now), vec![Command::ChooseFolder]);
}

/// A folder that stopped is forgotten before the new one. Picked itself, it is forgotten and
/// registered again: its mount point, empty while it is down, is the service's to take.
#[test]
fn a_folder_that_stopped_is_forgotten_before_the_new_one() {
    let mut app = app(&[FIRST]);
    let now = Instant::now();
    let record = app.list.record_mut(FIRST).unwrap();
    record.folder.overall_reason = Some(Reason::Stopped);
    let stopped = record.folder.path.clone();
    for folder in [stopped, "/home/u/New".to_owned()] {
        app.action(Action::ChooseFolder, now);
        let commands = app.message(Message::FolderPicked(Some(folder.clone())), now);
        assert_eq!(calls(&commands), vec![AccountCall::Unregister { register: folder.clone() }]);
        app.message(unregistered(FIRST, &folder, Err("busy")), now);
    }
}

/// Use Another Folder: the folder stays until the next one is picked, and the dialog closed
/// changes nothing. The folder picked takes its place in two steps, `Unregister` then
/// `Register`, and the window waits through both. An `Unregister` refused ends the change with
/// the folder kept, and the error line says why. A `Register` refused after the `Unregister`
/// leaves the account with no folder: the folder left, picked again, is not empty, and the next
/// pick is a `Register`; and a folder `k1drivectl` registered meanwhile, stopped or the one left
/// itself, was not asked about again, and is not forgotten by it.
#[test]
fn another_folder_takes_the_place_of_the_one_left_only_once_picked() {
    let mut app = app(&[FIRST]);
    let now = Instant::now();
    let own = app.list.record(FIRST).unwrap().folder.path.clone();
    app.action(Action::OpenDialog("anotherFolder".into()), now);
    assert_eq!(app.action(Action::AcceptDialog, now), vec![Command::ChooseFolder]);
    assert!(app.message(Message::FolderPicked(None), now).is_empty());
    assert_eq!(app.list.record(FIRST).unwrap().folder.path, own);

    let new = "/home/u/New".to_owned();
    app.action(Action::OpenDialog("anotherFolder".into()), now);
    app.action(Action::AcceptDialog, now);
    let commands = app.message(Message::FolderPicked(Some(new.clone())), now);
    assert_eq!(calls(&commands), vec![AccountCall::Unregister { register: new.clone() }]);
    assert!(app.folder_set_up().is_some());
    assert!(calls(&app.message(unregistered(FIRST, &new, Err("busy")), now)).is_empty());
    assert_eq!((dialog(&app), app.folder_set_up()), (None, None));
    assert_eq!(app.list.record(FIRST).unwrap().sync_error, "busy");
    assert_eq!(app.list.record(FIRST).unwrap().folder.path, own);

    app.action(Action::OpenDialog("anotherFolder".into()), now);
    app.action(Action::AcceptDialog, now);
    app.message(Message::FolderPicked(Some(own.clone())), now);
    let commands = app.message(unregistered(FIRST, &own, Ok(())), now);
    assert_eq!(calls(&commands), vec![AccountCall::Register(own.clone())]);
    assert_eq!(app.folder_set_up(), Some(("~/aaaa".to_owned(), true)), "the window waits through both steps");
    // Forgotten: the account has no folder.
    app.list.record_mut(FIRST).unwrap().folder.path.clear();
    app.message(registered(FIRST, &own, Err("NotEmpty")), now);
    assert_eq!(dialog(&app), Some((REFUSED_ANOTHER_FOLDER, "~/aaaa is not empty. Hidden files count too.")));
    assert_eq!(app.action(Action::AcceptDialog, now), vec![Command::ChooseFolder]);
    app.list.record_mut(FIRST).unwrap().folder.path = own;
    let commands = app.message(Message::FolderPicked(Some(new.clone())), now);
    assert_eq!(calls(&commands), vec![AccountCall::Register(new.clone())]);
    app.message(registered(FIRST, &new, Err("busy")), now);

    app.action(Action::OpenDialog("anotherFolder".into()), now);
    app.action(Action::AcceptDialog, now);
    let record = app.list.record_mut(FIRST).unwrap();
    record.folder.path = "/home/u/Registered".into();
    record.folder.overall_reason = Some(Reason::Stopped);
    let commands = app.message(Message::FolderPicked(Some(new.clone())), now);
    assert_eq!(calls(&commands), vec![AccountCall::Register(new), AccountCall::UnsentCount(UnsentPurpose::StoppedFolder)]);
}

/// No dialog of the desktop picks a folder: the window's own takes it typed, `~` the home
/// folder, and sends it to the service as it is. The dialog stays open while the service
/// answers, taking nothing meanwhile, and while the folder is refused, with what is wrong under
/// its field: a path that is not a full one is the service's to refuse too.
#[test]
fn with_no_folder_chooser_the_folder_is_typed() {
    let mut app = app(&[FIRST]);
    let now = Instant::now();
    app.list.record_mut(FIRST).unwrap().folder.path.clear();
    app.action(Action::ChooseFolder, now);
    assert!(app.message(Message::NoFolderChooser, now).is_empty());
    assert_eq!(dialog(&app), Some((TYPED_FOLDER, "")));

    let commands = app.action(Action::FolderTyped(" OneDrive ".into()), now);
    assert_eq!(calls(&commands), vec![AccountCall::Register("OneDrive".into())]);
    assert_eq!(dialog(&app), Some((TYPED_FOLDER, "")));
    assert_eq!(app.folder_set_up(), Some(("OneDrive".to_owned(), false)));
    assert!(app.action(Action::FolderTyped("~/Other".into()), now).is_empty());
    assert!(app.action(Action::CloseDialog, now).is_empty());
    let invalid = CallError {
        name: "org.freedesktop.DBus.Error.InvalidArgs".into(),
        message: "OneDrive is not a full path: a folder is named from /".into(),
        values: Default::default(),
    };
    app.message(Message::Bus(Event::Account(path(FIRST), AccountEvent::FolderRegistered { folder: "OneDrive".into(), answer: Err(invalid) })), now);
    assert_eq!(dialog(&app), Some((TYPED_FOLDER, "Type the folder's full path, from / or ~.")));
    assert_eq!(app.folder_set_up(), None);

    let commands = app.action(Action::FolderTyped("~/OneDrive".into()), now);
    assert_eq!(calls(&commands), vec![AccountCall::Register("/home/u/OneDrive".into())]);
    assert_eq!(app.folder_set_up(), Some(("~/OneDrive".to_owned(), false)));
    app.message(registered(FIRST, "/home/u/OneDrive", Err("NotEmpty")), now);
    assert_eq!(dialog(&app), Some((TYPED_FOLDER, "~/OneDrive is not empty. Hidden files count too.")));
    app.action(Action::FolderTyped("~/New".into()), now);
    app.message(registered(FIRST, "/home/u/New", Ok(())), now);
    assert_eq!(dialog(&app), None);

    // Use Another Folder: the dialog stays open through both steps.
    app.list.record_mut(FIRST).unwrap().folder.path = "/home/u/New".into();
    app.action(Action::OpenDialog("anotherFolder".into()), now);
    app.action(Action::AcceptDialog, now);
    app.message(Message::NoFolderChooser, now);
    assert_eq!(dialog(&app), Some((TYPED_ANOTHER_FOLDER, "")));
    let other = "/home/u/Other".to_owned();
    let commands = app.action(Action::FolderTyped(other.clone()), now);
    assert_eq!(calls(&commands), vec![AccountCall::Unregister { register: other.clone() }]);
    let commands = app.message(unregistered(FIRST, &other, Ok(())), now);
    assert_eq!(calls(&commands), vec![AccountCall::Register(other.clone())]);
    assert_eq!(dialog(&app), Some((TYPED_ANOTHER_FOLDER, "")));
    app.message(registered(FIRST, &other, Ok(())), now);
    assert_eq!((dialog(&app), app.folder_set_up()), (None, None));
}

/// The desktop's dialog asked for never shows: Type the Path Instead, under it, opens the
/// window's own, the smoke goes, and an answer that dialog gives later is not waited for.
#[test]
fn the_folder_is_typed_instead_of_a_dialog_that_never_shows() {
    let mut app = app(&[FIRST]);
    app.action(Action::ChooseFolder, Instant::now());
    app.message(Message::FolderDialogOpened { over_window: true }, Instant::now());
    assert!(app.folder_dialog_over_window());
    assert_eq!(app.action(Action::TypeFolderInstead, Instant::now()), vec![Command::StopChoosingFolder]);
    assert!(!app.folder_dialog_over_window());
    assert_eq!(app.dialog.as_ref().map(|dialog| dialog.kind.as_str()), Some(TYPED_FOLDER));
}

/// While an adding waits in the browser no folder is chosen: the dialog that picks one opens
/// once the account is added, for it, now shown. An answer of a dialog no longer open is
/// nobody's.
#[test]
fn the_folder_of_an_account_added_is_chosen_once_its_sign_in_ends() {
    let mut app = app(&[FIRST]);
    app.action(Action::AddAccount, Instant::now());
    app.action(Action::AddInMode(READ_WRITE.into()), Instant::now());
    app.message(Message::Bus(Event::Daemon(DaemonEvent::SignInStarted { attempt: 1, answer: Ok((3, "https://login".into())) })), Instant::now());
    assert!(app.action(Action::ChooseFolder, Instant::now()).is_empty());
    app.message(
        Message::Bus(Event::Daemon(DaemonEvent::SignInFinished { number: 3, outcome: "signed-in".into(), message: String::new(), account: SECOND.into() })),
        Instant::now(),
    );
    assert!(app.message(listed(&[FIRST, SECOND]), Instant::now()).contains(&Command::ChooseFolder));
    assert_eq!(app.current_path(), Some(path(SECOND)));
    let new = "/home/u/New".to_owned();
    let commands = app.message(Message::FolderPicked(Some(new.clone())), Instant::now());
    assert!(commands.contains(&Command::Call(Call::Account(path(SECOND), AccountCall::Register(new.clone())))));
    app.message(registered(SECOND, &new, Ok(())), Instant::now());
    // Closed, cancelled: the next press opens it again, and a folder picked by none is nobody's.
    assert!(app.message(Message::FolderPicked(None), Instant::now()).is_empty());
    assert!(calls(&app.message(Message::FolderPicked(Some("/x".into())), Instant::now())).is_empty());
    assert_eq!(app.action(Action::ChooseFolder, Instant::now()), vec![Command::ChooseFolder]);
}

/// Pause chosen from the window's menu after the tray paused the folder: the tray's pause stays.
#[test]
fn a_folder_paused_meanwhile_keeps_its_pause() {
    let mut app = app(&[FIRST]);
    assert_eq!(calls(&app.action(Action::Pause(7200), Instant::now())), vec![AccountCall::Pause(7200)]);
    app.list.record_mut(FIRST).unwrap().folder.paused = true;
    assert!(calls(&app.action(Action::Pause(7200), Instant::now())).is_empty());
}

#[test]
fn status_reads_what_waits_and_a_stopped_folder_what_stays_in_it() {
    let mut app = app(&[FIRST]);
    let commands = app.action(Action::ShowPage("settings".into()), Instant::now());
    assert!(calls(&commands).is_empty());
    let commands = app.action(Action::ShowPage("status".into()), Instant::now() + Duration::from_secs(2));
    assert_eq!(calls(&commands), vec![AccountCall::NotUploadedSummary]);
    app.list.record_mut(FIRST).unwrap().folder.overall_reason = Some(Reason::Stopped);
    let commands = app.action(Action::Search(String::new()), Instant::now() + Duration::from_secs(4));
    assert_eq!(calls(&commands), vec![AccountCall::UnsentCount(UnsentPurpose::StoppedFolder)]);
}

#[test]
fn issues_reads_the_skipped_list_again_a_second_after_its_count_moves() {
    let mut app = app(&[FIRST]);
    let start = Instant::now();
    let commands = app.action(Action::ShowPage("issues".into()), start);
    assert!(calls(&commands).contains(&AccountCall::Skipped));
    app.list.record_mut(FIRST).unwrap().folder.skipped_count = 4;
    let commands = app.action(Action::Search(String::new()), start);
    assert!(!calls(&commands).contains(&AccountCall::Skipped));
    assert!(!calls(&app.tick(start + Duration::from_millis(500))).contains(&AccountCall::Skipped));
    assert!(calls(&app.tick(start + Duration::from_secs(1))).contains(&AccountCall::Skipped));
}

#[test]
fn space_reads_the_folder_when_shown_again_for_another_account_and_not_on_the_clock() {
    let mut app = app(&[FIRST, SECOND]);
    let start = Instant::now();
    let commands = app.action(Action::ShowPage("space".into()), start);
    assert_eq!(calls(&commands), vec![AccountCall::SpaceBreakdown { read: 1, path: "/home/u/aaaa".into() }]);
    assert!(calls(&app.tick(start + Duration::from_secs(5))).is_empty(), "the clock reads nothing");
    let commands = app.action(Action::SelectAccount(1), start);
    assert_eq!(calls(&commands), vec![AccountCall::SpaceBreakdown { read: 1, path: "/home/u/bbbb".into() }]);
    app.action(Action::ShowPage("status".into()), start);
    let commands = app.action(Action::ShowPage("space".into()), start);
    assert_eq!(calls(&commands), vec![AccountCall::SpaceBreakdown { read: 2, path: "/home/u/bbbb".into() }], "each showing reads anew");
}

/// The quota may be told after the folder was read: the parts of it beside the files come then.
#[test]
fn space_reads_the_folder_again_when_the_quota_is_told() {
    let mut app = app(&[FIRST]);
    let start = Instant::now();
    app.action(Action::ShowPage("space".into()), start);
    let told = |used: u64| {
        Message::Bus(Event::Account(
            path(FIRST),
            AccountEvent::Changed {
                interface: k1drive_dbus::ACCOUNT_INTERFACE_NAME.into(),
                properties: of([("QuotaUsed", Variant::from(used)), ("QuotaTotal", Variant::from(10_000_u64))]),
                invalidated: false,
            },
        ))
    };
    let answered = |read| Message::Bus(Event::Account(path(FIRST), AccountEvent::SpaceRead { read, answer: Ok(Default::default()) }));
    app.message(answered(1), start);
    assert_eq!(calls(&app.message(told(300), start)), vec![AccountCall::SpaceBreakdown { read: 2, path: "/home/u/aaaa".into() }]);
    app.message(answered(2), start);
    assert!(calls(&app.message(told(301), start)).is_empty(), "a file uploaded moves the quota and reads nothing");

    // Told while the folder is read: that reading takes it.
    app.list.record_mut(FIRST).unwrap().account.quota_total = 0;
    app.list.record_mut(FIRST).unwrap().account.quota_used = 0;
    app.action(Action::ShowPage("status".into()), start);
    app.action(Action::ShowPage("space".into()), start);
    assert!(calls(&app.message(told(302), start)).is_empty(), "one reading at a time");
    assert!(calls(&app.message(answered(3), start)).is_empty());
    assert_eq!(app.current().unwrap().space.folder_reading.map(|reading| reading.quota.used), Some(302));
}

#[test]
fn a_dialog_acts_on_its_account_and_closes_when_another_is_shown() {
    let mut app = app(&[FIRST, SECOND]);
    let commands = app.action(Action::OpenDialog("disconnect".into()), Instant::now());
    assert_eq!(calls(&commands), vec![AccountCall::UnsentCount(UnsentPurpose::Prompt)]);
    let commands = app.action(Action::AcceptDialog, Instant::now());
    assert!(commands.contains(&Command::Call(Call::Daemon(DaemonCall::Remove(path(FIRST))))));
    app.action(Action::OpenDialog("freeUp".into()), Instant::now());
    app.action(Action::SelectAccount(1), Instant::now());
    assert!(app.dialog.is_none());
}

/// While the question before Use Another Folder or Disconnect is open, a change of the upload
/// queue reads again how many items wait to be sent: the count it says is what is true now,
/// and the one read stays until the answer.
#[test]
fn the_question_before_leaving_the_folder_reads_what_is_not_uploaded_again() {
    let mut app = app(&[FIRST]);
    let now = Instant::now();
    let unsent = AccountCall::UnsentCount(UnsentPurpose::Prompt);
    let queue = || {
        let properties = of([("PendingCount", Variant::from(2u32))]);
        Message::Bus(Event::Account(path(FIRST), AccountEvent::Changed { interface: k1drive_dbus::UPLOAD_QUEUE_INTERFACE_NAME.into(), properties, invalidated: false }))
    };
    assert!(!calls(&app.message(queue(), now)).contains(&unsent));
    for question in ["anotherFolder", "disconnect"] {
        app.action(Action::OpenDialog(question.into()), now);
        let answered = Message::Bus(Event::Account(path(FIRST), AccountEvent::UnsentCount(UnsentPurpose::Prompt, Some(3))));
        assert!(!calls(&app.message(answered, now)).contains(&unsent), "{question}: the read on opening answered, none is due");
        assert!(calls(&app.message(queue(), now)).contains(&unsent), "{question}");
        assert_eq!(app.list.record(FIRST).unwrap().unsent[&UnsentPurpose::Prompt], 3, "{question}");
        let answered = Message::Bus(Event::Account(path(FIRST), AccountEvent::UnsentCount(UnsentPurpose::Prompt, Some(0))));
        app.message(answered, now);
        assert_eq!(app.list.record(FIRST).unwrap().unsent[&UnsentPurpose::Prompt], 0, "{question}");
        app.action(Action::CloseDialog, now);
    }
}

/// Under a dialog, a click in the tray or on a notification keeps the account and the page the
/// dialog asks about: it only brings the window forward.
#[test]
fn a_dialog_keeps_its_account_and_page_against_the_tray_and_notices() {
    let mut app = app(&[FIRST, SECOND]);
    app.action(Action::ShowPage("accountSettings".into()), Instant::now());
    app.action(Action::OpenDialog("disconnect".into()), Instant::now());
    assert!(app.show_account(Some(&path(SECOND)), "history", Instant::now()).is_empty());
    assert_eq!((app.page, app.current_path()), ("accountSettings", Some(path(FIRST))));
    assert!(app.dialog.is_some());
    app.action(Action::CloseDialog, Instant::now());

    // The desktop's dialog that picks a folder, over the window, as its parent: the same.
    app.action(Action::ChooseFolder, Instant::now());
    app.message(Message::FolderDialogOpened { over_window: true }, Instant::now());
    app.show_account(Some(&path(SECOND)), "history", Instant::now());
    assert_eq!((app.page, app.current_path()), ("accountSettings", Some(path(FIRST))));
}

/// A dialog closes by itself only when what it asks about is gone: the service stopped, and
/// the page with it. A part brought into sight belongs to its showing of the page.
#[test]
fn a_page_that_gives_way_closes_its_dialog_and_ends_the_part_brought_into_sight() {
    let mut app = app(&[FIRST]);
    app.show_account(None, "history", Instant::now());
    assert_eq!((app.section.as_str(), app.section_request), ("history", 1));
    app.action(Action::ShowPage("accountSettings".into()), Instant::now());
    assert_eq!(app.section, "");
    app.action(Action::OpenDialog("rename".into()), Instant::now());
    app.message(Message::Bus(Event::Daemon(DaemonEvent::OwnerChanged(false))), Instant::now());
    assert_eq!((app.page, app.dialog.as_ref()), (STATUS, None));
}

#[test]
fn rename_is_ready_for_another_name_that_breaks_no_rule() {
    let mut app = app(&[FIRST, SECOND]);
    app.message(
        Message::Bus(Event::Account(
            path(SECOND),
            AccountEvent::Changed {
                interface: k1drive_dbus::ACCOUNT_INTERFACE_NAME.into(),
                properties: of([("Label", Variant::from("Home"))]),
                invalidated: false,
            },
        )),
        Instant::now(),
    );
    app.action(Action::OpenDialog("rename".into()), Instant::now());
    assert!(!app.rename_ready("home"));
    assert!(!app.rename_ready("  "));
    assert!(app.rename_ready("Work"));
    let commands = app.action(Action::Rename(" Work ".into()), Instant::now());
    assert_eq!(calls(&commands), vec![AccountCall::SetLabel("Work".into())]);
    assert!(app.dialog.is_none());
}

#[test]
fn kept_versions_are_brought_to_the_top_once_listed() {
    let mut app = app(&[FIRST]);
    app.show_section("keptBothVersions");
    app.action(Action::Search(String::new()), Instant::now());
    assert_eq!(app.page, ISSUES);
    assert_eq!(app.section_request, 0);
    app.list.record_mut(FIRST).unwrap().conflicts = vec![Conflict { at: 0, original: "/a".into(), kept: "/b".into(), how: "copy".into() }];
    app.action(Action::Search(String::new()), Instant::now());
    assert_eq!((app.section.as_str(), app.section_request), ("keptBothVersions", 1));
}

#[test]
fn the_windows_own_settings_are_kept() {
    let mut app = app(&[FIRST]);
    let commands = app.action(Action::SetTrayPerAccount(true), Instant::now());
    assert_eq!(commands, vec![Command::Save(DesktopSettings { tray_per_account: true, ..DesktopSettings::default() })]);
    assert_eq!(app.action(Action::SetStartAtLogin(true), Instant::now()), vec![Command::SetAutostart(true)]);
    app.message(Message::Autostart(Err("read-only".into())), Instant::now());
    assert_eq!(app.desktop.autostart_error, "read-only");
}

fn release_said(version: &str, page: &str) -> Message {
    let newer = Variant::from(zbus::Structure::from((version, page)));
    let properties = of([("NewerRelease", newer)]);
    Message::Bus(Event::Daemon(DaemonEvent::Changed { properties, invalidated: false }))
}

/// A newer release the service found is told once, with its page, and kept as told.
#[test]
fn a_newer_release_is_told_once() {
    let mut app = app(&[FIRST]);
    let page = "https://github.com/kartas39/k1drive/releases/tag/v0.4.0";
    let commands = app.message(release_said("0.4.0", page), Instant::now());
    let told: Vec<&Notice> = commands.iter().filter_map(|command| if let Command::Notify(notice) = command { Some(notice) } else { None }).collect();
    assert_eq!(told.len(), 1, "{commands:?}");
    assert_eq!((told[0].title.as_str(), told[0].link.as_str()), ("K1Drive 0.4.0 is out", page));
    assert!(commands.contains(&Command::Save(DesktopSettings { notified_release: "0.4.0".into(), ..DesktopSettings::default() })));
    assert!(app.message(release_said("0.4.0", page), Instant::now()).is_empty(), "told once");
}

fn jobs(commands: &[Command]) -> Vec<JobCommand> {
    commands
        .iter()
        .filter_map(|command| match command {
            Command::Job(job) => Some(job.clone()),
            _ => None,
        })
        .collect()
}

/// A download of one of two accounts shows in Plasma under the account's name, while the
/// setting is on; turned on again, a transfer waits its own two seconds again.
#[test]
fn a_long_transfer_shows_in_plasma_while_the_setting_is_on() {
    use crate::transfer_jobs::PROMOTE_AFTER;
    let mut app = app(&[FIRST, SECOND]);
    app.desktop.show_progress = true;
    let start = Instant::now();
    app.list.record_mut(FIRST).unwrap().transfers.downloads =
        vec![k1drive_dbus::rows::Transfer { id: 0, path: "/home/u/aaaa/a.iso".into(), done: 1, total: 10 }];
    assert!(jobs(&app.tick(start)).is_empty());
    let shown = jobs(&app.tick(start + PROMOTE_AFTER));
    let title = format!("Downloading from OneDrive — {}", app.list.record(FIRST).unwrap().label());
    assert!(matches!(&shown[0], JobCommand::Start { id: 1, title: shown, .. } if *shown == title), "{shown:?}");

    app.action(Action::SetShowProgress(false), start);
    assert_eq!(jobs(&app.tick(start + PROMOTE_AFTER)), [JobCommand::Kill { id: 1 }]);
    assert!(jobs(&app.tick(start + PROMOTE_AFTER * 3)).is_empty());
    app.action(Action::SetShowProgress(true), start);
    let again = start + PROMOTE_AFTER * 3;
    assert!(jobs(&app.tick(again)).is_empty());
    assert!(matches!(jobs(&app.tick(again + PROMOTE_AFTER))[0], JobCommand::Start { id: 2, .. }));

    // The program leaving ends it, saying nothing.
    assert_eq!(app.end_jobs(), [JobCommand::Kill { id: 2 }]);
}

/// The service gone: a job shown ends with an error at once, not as done later.
#[test]
fn a_service_that_stops_fails_the_jobs_shown() {
    use crate::transfer_jobs::PROMOTE_AFTER;
    let mut app = app(&[FIRST]);
    app.desktop.show_progress = true;
    let start = Instant::now();
    app.list.record_mut(FIRST).unwrap().transfers.uploads =
        vec![k1drive_dbus::rows::Transfer { id: 0, path: "/home/u/aaaa/a.odt".into(), done: 1, total: 10 }];
    app.tick(start);
    assert!(matches!(&jobs(&app.tick(start + PROMOTE_AFTER))[0], JobCommand::Start { title, .. } if title == "Uploading to OneDrive"));
    app.list.record_mut(FIRST).unwrap().sync_available = false;
    assert_eq!(
        jobs(&app.tick(start + PROMOTE_AFTER)),
        [JobCommand::Finish { id: 1, error: Some("the K1Drive service stopped".into()) }]
    );
}

/// The daemon's end of a transfer ends its job, the code of why in words; the end of the
/// other way's transfer of the same id is not this one's.
#[test]
fn a_transfer_that_ends_ends_its_job_as_the_daemon_says() {
    use crate::transfer_jobs::{TransferEnd, PROMOTE_AFTER};
    use k1drive_dbus::TransferOutcome;
    let mut app = app(&[FIRST]);
    app.desktop.show_progress = true;
    let start = Instant::now();
    app.list.record_mut(FIRST).unwrap().transfers.downloads =
        vec![k1drive_dbus::rows::Transfer { id: 4, path: "/home/u/aaaa/a.iso".into(), done: 1, total: 10 }];
    app.tick(start);
    assert!(matches!(jobs(&app.tick(start + PROMOTE_AFTER))[0], JobCommand::Start { id: 1, .. }));
    let end = |direction| {
        let end = TransferEnd { direction, id: 4, outcome: TransferOutcome::Failed, reason: "no-disk-space".into() };
        Message::Bus(Event::Account(path(FIRST), AccountEvent::TransferEnded(end)))
    };
    assert!(jobs(&app.message(end(Direction::Upload), start + PROMOTE_AFTER)).is_empty());
    let ended = jobs(&app.message(end(Direction::Download), start + PROMOTE_AFTER));
    assert_eq!(ended, [JobCommand::Finish { id: 1, error: Some("This computer's disk is full.".into()) }]);
}

/// An end is kept while the setting is off and across its turning off: a list read before
/// the end, still listing the transfer once the setting is on again, shows no job for it.
/// The service leaving forgets the ends, the setting off or on; an end of the next one is kept
/// though its first reading is under way.
#[test]
fn an_end_is_kept_while_the_setting_is_off() {
    use crate::transfer_jobs::{TransferEnd, PROMOTE_AFTER};
    use k1drive_dbus::TransferOutcome;
    let mut app = app(&[FIRST]);
    let start = Instant::now();
    let row = |id| k1drive_dbus::rows::Transfer { id, path: format!("/home/u/aaaa/{id}.odt"), done: 1, total: 10 };
    app.list.record_mut(FIRST).unwrap().transfers.uploads = vec![row(4), row(5)];
    let end = |id| Message::Bus(Event::Account(path(FIRST), AccountEvent::TransferEnded(TransferEnd { direction: Direction::Upload, id, outcome: TransferOutcome::Done, reason: String::new() })));
    // 4 ends while the setting is off; 5 while it is on, and then it is turned off.
    assert!(jobs(&app.message(end(4), start)).is_empty());
    app.action(Action::SetShowProgress(true), start);
    app.tick(start);
    assert!(jobs(&app.message(end(5), start)).is_empty(), "never shown");
    app.action(Action::SetShowProgress(false), start);
    app.tick(start);
    app.action(Action::SetShowProgress(true), start);
    // The list still has both: neither becomes a job.
    app.tick(start);
    assert!(jobs(&app.tick(start + PROMOTE_AFTER * 2)).is_empty());

    // The service leaves and comes back while the setting is off: the next one gives ids anew.
    // Its upload 6 ends while its first reading is under way, which then lists it still: kept.
    app.action(Action::SetShowProgress(false), start);
    app.list.record_mut(FIRST).unwrap().service_gone();
    app.tick(start);
    assert!(jobs(&app.message(end(6), start)).is_empty());
    let record = app.list.record_mut(FIRST).unwrap();
    record.sync_available = true;
    record.transfers.uploads = vec![row(4), row(5), row(6)];
    app.tick(start);
    app.action(Action::SetShowProgress(true), start);
    let later = start + PROMOTE_AFTER * 3;
    app.tick(later);
    let shown = jobs(&app.tick(later + PROMOTE_AFTER));
    let started: Vec<&str> = shown.iter().filter_map(|command| match command { JobCommand::Start { value, .. } => Some(value.as_str()), _ => None }).collect();
    assert_eq!(started, ["4.odt", "5.odt"], "the next service's 4 and 5, and not its 6, which ended");
}

/// A notice of the other account opens the window on that account, at the notice's place.
#[test]
fn a_notice_opens_its_account_at_its_section() {
    let mut app = app(&[FIRST, SECOND]);
    let now = Instant::now();
    app.show_account(Some(&path(SECOND)), "cantUpload", now);
    assert_eq!((app.page, app.current_path()), (ISSUES, Some(path(SECOND))));
    assert_eq!(app.section, "cantUpload");

    app.show_account(Some(&path(FIRST)), "history", now);
    assert_eq!((app.page, app.current_path()), (STATUS, Some(path(FIRST))));
    assert!(app.history_shown);

    // An account gone in the meantime: the one shown stays, at the notice's place.
    app.show_account(Some(&path("/io/github/kartas39/K1Drive/Accounts/cccccccccccc")), "status", now);
    assert_eq!((app.page, app.current_path()), (STATUS, Some(path(FIRST))));
}

/// A shared folder's removals that stand are asked about in a notification; its button answers
/// for the folder in its own account, whichever is shown.
#[test]
fn a_notice_asks_about_removals_and_its_button_answers() {
    let mut app = app(&[FIRST, SECOND]);
    let start = Instant::now();
    let trips = "/home/u/OneDrive/Trips";
    app.list.record_mut(SECOND).unwrap().queue.removals_to_confirm = vec![k1drive_dbus::rows::RemovalsToConfirm { path: trips.into(), count: 2 }];
    let changes = |commands: &[Command]| commands.iter().filter(|command| matches!(command, Command::ChangeNotice(_))).count();
    assert_eq!(changes(&app.tick(start)), 0);
    assert_eq!(changes(&app.tick(start + Duration::from_secs(2))), 1);
    assert_eq!(app.current_path(), Some(path(FIRST)));
    let commands = app.answer_removals(&path(SECOND), trips, RemovalsAnswer::Restore);
    assert_eq!(calls(&commands), vec![AccountCall::AnswerRemovals { shared_folder: trips.into(), answer: RemovalsAnswer::Restore }]);

    // Its own click leads to the list on Issues.
    app.show_account(Some(&path(SECOND)), "removedFromShared", start);
    assert_eq!((app.page, app.section.as_str()), (ISSUES, "removedFromShared"));
}

/// Free Up Space of the whole folder on Space asks first, as on Status, and leaves the pins; what
/// it did is said on Space, which reads the folder again.
#[test]
fn space_frees_up_the_whole_folder_as_status_does() {
    use k1drive_dbus::rows::{FreedSpace, SpaceBreakdown, SpaceUsage};
    let mut app = app(&[FIRST]);
    let start = Instant::now();
    app.action(Action::ShowPage("space".into()), start);
    let account = |event| Message::Bus(Event::Account(path(FIRST), event));
    let usage = SpaceUsage { cloud_bytes: 10, device_bytes: 10, cloud_files: 1, device_files: 1 };
    app.message(account(AccountEvent::SpaceRead { read: 1, answer: Ok(SpaceBreakdown { usage, entries: Vec::new() }) }), start);
    assert!(calls(&app.action(Action::Space(SpaceAction::FreeUp), start)).is_empty(), "asked first");
    assert_eq!(app.dialog.as_ref().map(|dialog| dialog.kind.as_str()), Some("freeUp"));
    assert_eq!(calls(&app.action(Action::AcceptDialog, start)), vec![AccountCall::FreeUpSpace]);
    let commands = app.message(account(AccountEvent::FreedUp(Ok(FreedSpace { files: 1, bytes: 10 }))), start);
    assert_eq!(calls(&commands), vec![AccountCall::SpaceBreakdown { read: 2, path: "/home/u/aaaa".into() }]);
    assert_eq!(app.current().unwrap().space.note, "aaaa: freed 1 file (10 bytes).");

    // Another folder takes the place of the one being freed: nothing is said of it.
    app.action(Action::OpenDialog("freeUp".into()), start);
    app.action(Action::AcceptDialog, start);
    let moved = of([("Path", Variant::from("/home/u/other"))]);
    let commands = app.message(account(AccountEvent::Changed { interface: k1drive_dbus::FOLDER_INTERFACE_NAME.into(), properties: moved, invalidated: false }), start);
    let read = calls(&commands).into_iter().find_map(|call| match call {
        AccountCall::SpaceBreakdown { read, .. } => Some(read),
        _ => None,
    });
    app.message(account(AccountEvent::SpaceRead { read: read.expect("the other folder is read"), answer: Ok(SpaceBreakdown { usage, entries: Vec::new() }) }), start);
    assert!(calls(&app.message(account(AccountEvent::FreedUp(Ok(FreedSpace { files: 1, bytes: 10 }))), start)).is_empty());
    assert_eq!(app.current().unwrap().space.note, "");
}

/// While Space is shown it follows the folder: its size on this device, each check with the
/// cloud and where the shared folders are read it again. On another page nothing is read for them.
#[test]
fn space_follows_the_changes_of_the_folder_while_it_is_shown() {
    let mut app = app(&[FIRST]);
    let start = Instant::now();
    let account = |event| Message::Bus(Event::Account(path(FIRST), event));
    let changed = |name: &'static str, value: Variant<'static>| {
        account(AccountEvent::Changed { interface: k1drive_dbus::FOLDER_INTERFACE_NAME.into(), properties: of([(name, value)]), invalidated: false })
    };
    let reads = |commands: &[Command]| calls(commands).iter().filter(|call| matches!(call, AccountCall::SpaceBreakdown { .. })).count();
    assert_eq!(reads(&app.message(changed("LocalBytes", Variant::from(1_u64)), start)), 0, "Status is shown");
    app.action(Action::ShowPage("space".into()), start);
    let answered = |read| account(AccountEvent::SpaceRead { read, answer: Ok(Default::default()) });
    app.message(answered(1), start);
    assert_eq!(reads(&app.message(changed("LocalBytes", Variant::from(2_u64)), start)), 1);
    assert_eq!(reads(&app.message(changed("LastChecked", Variant::from(7_i64)), start)), 0, "one reading at a time");
    assert_eq!(reads(&app.message(answered(2), start)), 1, "and one more for what came meanwhile");
    app.message(answered(3), start);
    assert_eq!(reads(&app.message(changed("LastChecked", Variant::from(8_i64)), start)), 1);
    app.message(answered(4), start);
    let shared = |state: &str| {
        let folder = k1drive_dbus::rows::SharedFolder { path: "/home/me/OneDrive/Trips".into(), owner: "Ada".into(), access: "write".into(), state: state.into() };
        changed("SharedFolders", Variant::from(vec![folder]))
    };
    assert_eq!(reads(&app.message(shared("syncing"), start)), 1);
    app.message(answered(5), start);
    assert_eq!(reads(&app.message(shared("unreachable"), start)), 0, "it is where it was");

    // Closed to the tray, the window reads nothing, and all of it once when it is back.
    assert_eq!(reads(&app.set_window_shown(false, start)), 0);
    assert_eq!(reads(&app.message(changed("LocalBytes", Variant::from(3_u64)), start)), 0);
    assert_eq!(reads(&app.set_window_shown(true, start)), 1);
}

/// The menu of the whole folder frees it as the button does, and a menu goes with its page.
#[test]
fn the_menu_of_space_asks_before_it_frees_the_whole_folder_and_goes_with_the_page() {
    use crate::item_menu::ItemMenuEntry;
    use k1drive_dbus::rows::{SpaceBreakdown, SpaceEntry, SpaceUsage, SPACE_FILE};
    let mut app = app(&[FIRST, SECOND]);
    let start = Instant::now();
    app.action(Action::ShowPage("space".into()), start);
    let usage = SpaceUsage { cloud_bytes: 10, device_bytes: 10, cloud_files: 1, device_files: 1 };
    let entries = vec![SpaceEntry { parent: 0, name: "a.txt".into(), kind: SPACE_FILE.into(), items: 0, usage }];
    app.message(Message::Bus(Event::Account(path(FIRST), AccountEvent::SpaceRead { read: 1, answer: Ok(SpaceBreakdown { usage, entries }) })), start);

    app.action(Action::Space(SpaceAction::AskMenu(0)), start);
    let commands = app.action(Action::Space(SpaceAction::Choose(ItemMenuEntry::ShowInFileManager)), start);
    assert_eq!(commands, [Command::OpenFolder("/home/u/aaaa".into())]);
    app.action(Action::Space(SpaceAction::AskMenu(0)), start);
    assert!(calls(&app.action(Action::Space(SpaceAction::Choose(ItemMenuEntry::FreeUp)), start)).is_empty(), "asked first");
    assert_eq!(app.dialog.as_ref().map(|dialog| dialog.kind.as_str()), Some("freeUp"));
    app.action(Action::CloseDialog, start);

    let asked = calls(&app.action(Action::Space(SpaceAction::AskMenu(1)), start));
    assert_eq!(asked, [AccountCall::ItemMenu { number: 3, path: "/home/u/aaaa/a.txt".into() }]);
    app.action(Action::SelectAccount(1), start);
    assert_eq!(app.list.record(FIRST).unwrap().space.menu, None);
}
