use std::time::{Duration, Instant};

use k1drive_dbus::overall::{Reason, State};
use k1drive_dbus::rows::Conflict;
use zbus::zvariant::{OwnedObjectPath, Value};

use k1drive_text::CloudService;

use super::*;
use crate::account_connection::{AccountCall, AccountEvent};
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
    Message::Bus(Event::Daemon(DaemonEvent::Fetched(Ok(of([("List", Value::from(list))])))))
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

/// An empty folder, there while the first lives, and its path.
fn empty_folder() -> (tempfile::TempDir, String) {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().to_str().unwrap().to_owned();
    (folder, path)
}

/// The kind of the window's own dialog open, and what is wrong with a folder refused in it.
fn dialog(app: &App) -> Option<(&str, &str)> {
    app.dialog.as_ref().map(|dialog| (dialog.kind.as_str(), dialog.refusal.as_ref().map_or("", |refusal| refusal.reason.as_str())))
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
    AppRegistration { client_id: OWN.into(), tenant: tenant.into(), secret: String::new() }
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
    app.action(Action::CancelAdd, Instant::now());
    assert!(app.action(Action::RetrySignIn, Instant::now()).is_empty());
}

#[test]
fn a_sign_in_given_up_goes_back_to_status() {
    let mut app = app(&[FIRST]);
    app.action(Action::AddAccount, Instant::now());
    app.message(Message::Bus(Event::Daemon(DaemonEvent::SignInStarted { attempt: 1, answer: Ok((3, "https://login".into())) })), Instant::now());
    app.action(Action::CancelAdd, Instant::now());
    app.message(Message::Bus(Event::Daemon(DaemonEvent::SignInCancelled { number: 3, answer: Err("gone".into()) })), Instant::now());
    assert_eq!(app.page, STATUS);
    // The next question asked on Status stays open: the page was already Status.
    app.action(Action::AddWithOwnApplication, Instant::now());
    assert_eq!(app.dialog.as_ref().map(|dialog| dialog.kind.as_str()), Some(OWN_APPLICATION));
}

/// A folder refused is said in the window's own message, with the window brought forward; the
/// dialog that picks a folder opens again only when Choose Another Folder… asks, and Cancel
/// leaves the account as it was.
#[test]
fn a_folder_refused_is_said_in_the_window_and_asked_again_only_on_request() {
    let mut app = app(&[FIRST, SECOND]);
    let taken = app.list.record(SECOND).unwrap().folder.path.clone();
    app.action(Action::ChooseFolder, Instant::now());
    let commands = app.message(Message::FolderPicked(Some(taken.clone())), Instant::now());
    assert_eq!(commands, vec![Command::ShowWindow]);
    let refusal = format!("{} is already the folder of another account.", taken.replace("/home/u", "~"));
    assert_eq!(dialog(&app), Some((REFUSED_FOLDER, refusal.as_str())));
    assert!(app.action(Action::CloseDialog, Instant::now()).is_empty());
    assert_eq!(dialog(&app), None);

    app.action(Action::ChooseFolder, Instant::now());
    app.message(Message::FolderPicked(Some(taken)), Instant::now());
    assert_eq!(app.action(Action::AcceptDialog, Instant::now()), vec![Command::ChooseFolder]);
    assert_eq!(dialog(&app), None);
    let (_new, new) = empty_folder();
    let commands = app.message(Message::FolderPicked(Some(new.clone())), Instant::now());
    assert_eq!(calls(&commands), vec![AccountCall::Register(new)]);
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
        Action::CancelModeSwitch,
        Action::CancelRegistrationChange,
        Action::AllowAllFiles,
        Action::CancelAllFilesConsent,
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
        Action::CancelAdd,
        Action::CopyAddLink,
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

/// A folder that stopped is forgotten before the new one, and cannot be the new one itself: its
/// mount point, empty while it is down, would be forgotten and registered again.
#[test]
fn a_folder_that_stopped_is_forgotten_before_the_new_one() {
    let mut app = app(&[FIRST]);
    let stopped = tempfile::tempdir().unwrap();
    let stopped_path = stopped.path().to_str().unwrap().to_owned();
    let record = app.list.record_mut(FIRST).unwrap();
    record.folder.overall_reason = Some(Reason::Stopped);
    record.folder.path = stopped_path.clone();
    app.action(Action::ChooseFolder, Instant::now());
    let commands = app.message(Message::FolderPicked(Some(stopped_path.clone())), Instant::now());
    assert_eq!(commands, vec![Command::ShowWindow]);
    let refusal = format!("{stopped_path} is already this account's folder.");
    assert_eq!(dialog(&app), Some((REFUSED_FOLDER, refusal.as_str())));
    assert_eq!(app.action(Action::AcceptDialog, Instant::now()), vec![Command::ChooseFolder]);
    let (_new, new) = empty_folder();
    let commands = app.message(Message::FolderPicked(Some(new.clone())), Instant::now());
    assert!(calls(&commands).contains(&AccountCall::Unregister { register: new }));
    assert!(!calls(&commands).iter().any(|call| matches!(call, AccountCall::Register(_))));
}

/// Use Another Folder: the folder stays until the next one is picked; the dialog closed
/// changes nothing, and neither the folder left nor one inside it can be the next.
#[test]
fn another_folder_takes_the_place_of_the_one_left_only_once_picked() {
    let mut app = app(&[FIRST]);
    let own = app.list.record(FIRST).unwrap().folder.path.clone();
    app.action(Action::OpenDialog("anotherFolder".into()), Instant::now());
    let commands = app.action(Action::AcceptDialog, Instant::now());
    assert_eq!(commands, vec![Command::ChooseFolder]);
    assert!(app.message(Message::FolderPicked(None), Instant::now()).is_empty());

    app.action(Action::OpenDialog("anotherFolder".into()), Instant::now());
    app.action(Action::AcceptDialog, Instant::now());
    let inside = format!("{own}/a");
    let commands = app.message(Message::FolderPicked(Some(inside.clone())), Instant::now());
    assert_eq!(commands, vec![Command::ShowWindow]);
    let refusal = format!("{} is inside this account's folder.", inside.replace("/home/u", "~"));
    assert_eq!(dialog(&app), Some((REFUSED_ANOTHER_FOLDER, refusal.as_str())));
    // Cancel: the folder stays, and nothing opens.
    assert!(app.action(Action::CloseDialog, Instant::now()).is_empty());
    assert_eq!(app.list.record(FIRST).unwrap().folder.path, own);

    app.action(Action::OpenDialog("anotherFolder".into()), Instant::now());
    app.action(Action::AcceptDialog, Instant::now());
    // A folder gone since it was picked: the daemon makes none, so the one left is kept.
    app.message(Message::FolderPicked(Some("/nonexistent/new".into())), Instant::now());
    let refusal = "There is no folder /nonexistent/new.";
    assert_eq!(dialog(&app), Some((REFUSED_ANOTHER_FOLDER, refusal)));
    // Choose Another Folder…: the folder picked next takes the place of the one left.
    assert_eq!(app.action(Action::AcceptDialog, Instant::now()), vec![Command::ChooseFolder]);
    let (_new, new) = empty_folder();
    let commands = app.message(Message::FolderPicked(Some(new.clone())), Instant::now());
    assert_eq!(calls(&commands), vec![AccountCall::Unregister { register: new }]);
}

/// No dialog of the desktop picks a folder: the window's own takes it typed, a full path to a
/// folder that is there, with the same refusals as one picked, and stays open while one is
/// refused; `~` is the home folder.
#[test]
fn with_no_folder_chooser_the_folder_is_typed() {
    let mut app = app(&[FIRST, SECOND]);
    let home = tempfile::tempdir().unwrap();
    app.home = home.path().to_str().unwrap().to_owned();
    for name in ["second", "new", "other"] {
        std::fs::create_dir(home.path().join(name)).unwrap();
    }
    app.list.record_mut(SECOND).unwrap().folder.path = format!("{}/second", app.home);
    app.action(Action::ChooseFolder, Instant::now());
    assert!(app.message(Message::NoFolderChooser, Instant::now()).is_empty());
    assert_eq!(dialog(&app), Some((TYPED_FOLDER, "")));

    assert!(app.action(Action::FolderTyped("OneDrive".into()), Instant::now()).is_empty());
    assert_eq!(dialog(&app), Some((TYPED_FOLDER, "Type the folder's full path, from / or ~.")));
    assert!(app.action(Action::FolderTyped("~/missing".into()), Instant::now()).is_empty());
    assert_eq!(dialog(&app), Some((TYPED_FOLDER, "There is no folder ~/missing.")));
    assert!(app.action(Action::FolderTyped("~/second".into()), Instant::now()).is_empty());
    assert_eq!(dialog(&app), Some((TYPED_FOLDER, "~/second is already the folder of another account.")));
    // As written, `missing/..` is not there: the path checked, and registered, is the clean one.
    let commands = app.action(Action::FolderTyped(" ~/missing/../new/ ".into()), Instant::now());
    assert_eq!(calls(&commands), vec![AccountCall::Register(format!("{}/new", app.home))]);
    assert_eq!(dialog(&app), None);

    // Use Another Folder: a folder that is not there is refused before the one it has is
    // forgotten.
    app.action(Action::OpenDialog("anotherFolder".into()), Instant::now());
    app.action(Action::AcceptDialog, Instant::now());
    app.message(Message::NoFolderChooser, Instant::now());
    assert_eq!(dialog(&app), Some((TYPED_ANOTHER_FOLDER, "")));
    assert!(app.action(Action::FolderTyped("/nonexistent/other".into()), Instant::now()).is_empty());
    let other = format!("{}/other", app.home);
    let commands = app.action(Action::FolderTyped(other.clone()), Instant::now());
    assert_eq!(calls(&commands), vec![AccountCall::Unregister { register: other }]);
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

/// An account whose sign-in started before the dialog opened is added while it is open: the one
/// dialog picks the folder of the account asked for last, the one added, now shown.
#[test]
fn one_dialog_picks_a_folder_for_the_account_asked_last() {
    let mut app = app(&[FIRST]);
    app.action(Action::AddAccount, Instant::now());
    app.action(Action::AddInMode(READ_WRITE.into()), Instant::now());
    app.message(Message::Bus(Event::Daemon(DaemonEvent::SignInStarted { attempt: 1, answer: Ok((3, "https://login".into())) })), Instant::now());
    assert_eq!(app.action(Action::ChooseFolder, Instant::now()), vec![Command::ChooseFolder]);
    app.message(
        Message::Bus(Event::Daemon(DaemonEvent::SignInFinished { number: 3, outcome: "signed-in".into(), message: String::new(), account: SECOND.into() })),
        Instant::now(),
    );
    assert!(!app.message(listed(&[FIRST, SECOND]), Instant::now()).contains(&Command::ChooseFolder));
    assert_eq!(app.current_path(), Some(path(SECOND)));
    let (_new, new) = empty_folder();
    let commands = app.message(Message::FolderPicked(Some(new.clone())), Instant::now());
    assert!(commands.contains(&Command::Call(Call::Account(path(SECOND), AccountCall::Register(new)))));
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
                properties: of([("QuotaUsed", Value::from(used)), ("QuotaTotal", Value::from(10_000_u64))]),
                invalidated: false,
            },
        ))
    };
    assert_eq!(calls(&app.message(told(300), start)), vec![AccountCall::SpaceBreakdown { read: 2, path: "/home/u/aaaa".into() }]);
    assert!(calls(&app.message(told(301), start)).is_empty(), "a file uploaded moves the quota and reads nothing");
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
                properties: of([("Label", Value::from("Home"))]),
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
    let newer = Value::from(zbus::zvariant::Structure::from((version, page)));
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
    let moved = of([("Path", Value::from("/home/u/other"))]);
    let commands = app.message(account(AccountEvent::Changed { interface: k1drive_dbus::FOLDER_INTERFACE_NAME.into(), properties: moved, invalidated: false }), start);
    let read = calls(&commands).into_iter().find_map(|call| match call {
        AccountCall::SpaceBreakdown { read, .. } => Some(read),
        _ => None,
    });
    app.message(account(AccountEvent::SpaceRead { read: read.expect("the other folder is read"), answer: Ok(SpaceBreakdown { usage, entries: Vec::new() }) }), start);
    assert!(calls(&app.message(account(AccountEvent::FreedUp(Ok(FreedSpace { files: 1, bytes: 10 }))), start)).is_empty());
    assert_eq!(app.current().unwrap().space.note, "");
}

/// While Space is shown it follows the folder: its size on this device and each check with the
/// cloud read it again. On another page nothing is read for them.
#[test]
fn space_follows_the_changes_of_the_folder_while_it_is_shown() {
    let mut app = app(&[FIRST]);
    let start = Instant::now();
    let account = |event| Message::Bus(Event::Account(path(FIRST), event));
    let changed = |name: &'static str, value: Value<'static>| {
        account(AccountEvent::Changed { interface: k1drive_dbus::FOLDER_INTERFACE_NAME.into(), properties: of([(name, value)]), invalidated: false })
    };
    let reads = |commands: &[Command]| calls(commands).iter().filter(|call| matches!(call, AccountCall::SpaceBreakdown { .. })).count();
    assert_eq!(reads(&app.message(changed("LocalBytes", Value::from(1_u64)), start)), 0, "Status is shown");
    app.action(Action::ShowPage("space".into()), start);
    let answered = |read| account(AccountEvent::SpaceRead { read, answer: Ok(Default::default()) });
    app.message(answered(1), start);
    assert_eq!(reads(&app.message(changed("LocalBytes", Value::from(2_u64)), start)), 1);
    assert_eq!(reads(&app.message(changed("LastChecked", Value::from(7_i64)), start)), 0, "one reading at a time");
    assert_eq!(reads(&app.message(answered(2), start)), 1, "and one more for what came meanwhile");
    app.message(answered(3), start);
    assert_eq!(reads(&app.message(changed("LastChecked", Value::from(8_i64)), start)), 1);
    app.message(answered(4), start);

    // Closed to the tray, the window reads nothing, and all of it once when it is back.
    assert_eq!(reads(&app.set_window_shown(false, start)), 0);
    assert_eq!(reads(&app.message(changed("LocalBytes", Value::from(3_u64)), start)), 0);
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
