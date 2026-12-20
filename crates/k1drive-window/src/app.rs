//! The window's state as a whole and what moves it: [`App`]. What the service says
//! ([`Message`]) and what the user does ([`Action`]) change it and give [`Command`]s, which the
//! program carries out outside it; [`View::of`](crate::view::View::of) is what the window shows.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use k1drive_dbus::overall::Reason;
use k1drive_text::CloudService;
use zbus::OwnedObjectPath;

use crate::account_connection::{AccountEvent, CallError, RemovalsAnswer, UnsentPurpose};
use crate::account_list::{AccountList, ListEffects};
use crate::account_record::{AccountRecord, Effects, READ_ONLY, READ_WRITE};
use crate::app_registration::{self, AppRegistration};
use crate::daemon_connection::{Call, Event, ManualProxy};
use crate::folder_choice::{FolderAnswer, FolderRefusal};
use crate::settings_view::{DesktopSettings, ON_BATTERY, PROXY};
use crate::sign_in_wait::BrowserSignIn;
use crate::notifier::{Notice, Notifier};
use crate::removals_notice::{NoticeChange, RemovalsNotices};
use crate::transfer_jobs::{Direction, JobCommand, JobIds, TransferEnd, TransferJobs};
use crate::tray_icons::TrayDeed;
use crate::window_view::{
    self, Presence, APP_REGISTRATION, GOOGLE_DRIVE, GOOGLE_REGISTRATION, ISSUES, MODE_CHOICE, NEXTCLOUD, OWN_APPLICATION, REFUSED_ANOTHER_FOLDER,
    REFUSED_FOLDER, SIGN_IN, SPACE, STATUS, TYPED_ANOTHER_FOLDER, TYPED_FOLDER,
};
use crate::item_menu::ItemMenuEntry;
use crate::space_page::{SpaceAction, AT_NOTHING};
use crate::{folder_choice, issues_view, settings_view, status_view};

/// How long after the skipped count moved the list is read again, however often it moves.
const SKIPPED_RELOAD: Duration = Duration::from_secs(1);

/// What comes to the window from outside it.
#[derive(Debug)]
pub enum Message {
    Bus(Event),
    /// The dialog that picks a folder opened: over the window, as its parent, or on its own.
    FolderDialogOpened { over_window: bool },
    /// The dialog that picks a folder closed: with the folder picked, or none.
    FolderPicked(Option<String>),
    /// The desktop has no dialog that picks a folder: no FileChooser portal, one that failed,
    /// or one that did not answer.
    NoFolderChooser,
    /// Start Service ended: with why it failed.
    ServiceStarted(Result<(), String>),
    /// The service's log, read.
    Journal(String),
    /// Start at login was set, or why not.
    Autostart(Result<bool, String>),
}

/// What the user does in the window.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    ShowPage(String),
    SelectAccount(usize),
    /// Add OneDrive…, in the sidebar's menu and on the page that adds an account: the dialog
    /// that asks how the account syncs.
    AddAccount,
    /// Add OneDrive with Own Application…: the dialog that asks for the app registration.
    AddWithOwnApplication,
    /// Add Google Drive…: the dialog that asks for the app registration, Google's always the
    /// user's own.
    AddGoogleDrive,
    /// Add Nextcloud…: the dialog that asks for the server's address.
    AddNextcloud,
    /// Sign In… of the dialog that asks how an account being added syncs, with the mode chosen.
    AddInMode(String),
    /// Try Again on the page of an adding that failed: the same sign-in, asked again.
    RetrySignIn,
    OpenUrl(String),
    OpenDialog(String),
    CloseDialog,
    AcceptDialog,
    Rename(String),
    /// The dialog of an app registration accepted, Microsoft's or Google's: Next of an adding,
    /// which asks how the account syncs, or Sign In… of a change.
    RegistrationAccepted(AppRegistration),

    SyncNow,
    Pause(u32),
    Resume,
    OpenFolder,
    SyncAnyway,
    ChooseFolder,
    /// Type the Path Instead, under the desktop's dialog that picks a folder.
    TypeFolderInstead,
    /// The folder typed in the window's own dialog, with no dialog of the desktop to pick it.
    FolderTyped(String),
    SignInAgain,
    /// Cancel of the sign-in waiting in the browser, on its card; on Status, of the account's
    /// sign-in asked for elsewhere.
    CancelSignIn,
    /// Copy Sign-In Link and Open Browser Again, on the card of the sign-in waiting in the
    /// browser.
    CopySignInLink,
    OpenSignInPage,
    StartService,
    ShowServiceLog,
    ToggleHistory,
    Search(String),
    ShowInFolder(String),
    CloseFreeUpResult,

    ToggleReason(String),
    OpenOnWeb,
    /// On the Space page.
    Space(SpaceAction),
    ShowBoth(String, String),
    DismissConflict(String),
    /// The answer for what was removed in the shared folder at this path.
    AnswerRemovals(String, RemovalsAnswer),

    RefreshAccountInfo,
    SetTwoWay(bool),
    AllowAllFiles,
    SwitchToReadOnlyNow,
    KeepTwoWay,
    SetThumbnails(bool),
    SaveFreeSpaceReserve(String),
    AddIgnorePattern(String),
    RemoveIgnorePattern(String),
    SignOut,

    SetStartAtLogin(bool),
    SetShowProgress(bool),
    SetShowInPlaces(bool),
    SetTrayPerAccount(bool),
    SetPauseOnMetered(bool),
    SetOnBattery(usize),
    ChooseProxy(usize),
    EditManualProxy,
    SaveManualProxy(ManualProxy),
    CancelManualProxy,
    Quit,
}

/// What the program does outside the window's state.
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    Call(Call),
    OpenUrl(String),
    /// Shows these items in the file manager, selected.
    ShowItems(Vec<String>),
    OpenFolder(String),
    Copy(String),
    /// Opens the dialog that picks a folder.
    ChooseFolder,
    /// Shows the window, and asks for the user's attention when it is not the active one: a message
    /// in it waits for the user.
    ShowWindow,
    /// Stops waiting for the dialog that picks a folder: an answer it gives later is not taken.
    StopChoosingFolder,
    /// Keeps the id of the account shown in k1driverc.
    Remember(String),
    StartService,
    ReadJournal,
    SetAutostart(bool),
    /// One of the window's own settings changed: k1driverc keeps it.
    Save(DesktopSettings),
    /// A notification.
    Notify(Notice),
    /// The notification of what was removed in a shared folder.
    ChangeNotice(NoticeChange),
    /// Plasma's progress of a long download or upload.
    Job(JobCommand),
    Quit,
}

/// The dialog open over the page, and the account it was opened for; for the dialog that asks
/// how an account being added syncs, the app registration it is added with; for a folder
/// refused, picked or typed, what the window says of it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Dialog {
    pub kind: String,
    pub account: Option<OwnedObjectPath>,
    /// The service of the account an adding adds, and the app registration it signs in with.
    pub service: CloudService,
    pub registration: Option<AppRegistration>,
    pub refusal: Option<FolderRefusal>,
}

/// The desktop's dialog that picks a folder, while it is open: the account it picks for, the
/// one it was asked for last; whether the folder picked takes the place of the one the account
/// has, which is forgotten only then; and whether it stands over the window, as its parent.
#[derive(Debug, Clone, PartialEq, Eq)]
struct FolderDialog {
    account: OwnedObjectPath,
    replace: bool,
    over_window: bool,
}

/// A folder sent to the service to be an account's, while its answer is awaited: the window
/// is modal until it comes, through both steps of a change of folder (`Unregister`, then
/// `Register`). The account, the folder, whether it takes the place of the one the account
/// had, and where a refusal is said. Only [`App`] changes it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct FolderWait {
    account: OwnedObjectPath,
    folder: String,
    replace: bool,
    place: RefusalPlace,
}

/// Where a folder the service refused is said: in the window's own message, for one the
/// desktop's dialog picked, or under the field it was typed in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RefusalPlace {
    Message,
    Field,
}

/// A sign-in the window asked for, while it waits for the user in the browser: the window is
/// modal until it ends, under a card that says so. What it is for, the account that signs in,
/// none for one being added, its service, whether it signs in with an app registration of the
/// user's own, which the company may refuse, and its page, empty until the service gave it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrowserWait {
    pub kind: BrowserSignIn,
    pub account: Option<OwnedObjectPath>,
    pub service: CloudService,
    pub own_registration: bool,
    pub url: String,
}

/// Starting the K1Drive service from the window.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ServiceStart {
    pub starting: bool,
    pub error: String,
    pub journal: String,
}

/// What the page loads with: a change of it reads again.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Loads {
    page: &'static str,
    account: Option<OwnedObjectPath>,
    working: bool,
    stopped: bool,
    counts: [u64; 5],
    sync_available: bool,
    skipped_count: u64,
    adding: bool,
    folder: String,
    quota_told: bool,
    local_bytes: u64,
    last_checked: i64,
    shared_folders: Vec<String>,
    window_shown: bool,
}

/// The window's state.
pub struct App {
    pub list: AccountList,
    pub page: &'static str,
    /// The window is on the screen, not closed to the tray.
    window_shown: bool,
    pub dialog: Option<Dialog>,
    pub history_shown: bool,
    pub search: String,
    /// A part of the page to bring to the top once it has rows, and how many times one was.
    pub wanted_section: Option<String>,
    /// The part brought to the top in this showing of the page: a page made anew for it brings
    /// it there too. Empty once another page is shown.
    pub section: String,
    pub section_request: i32,
    /// The dialog that picks a folder: one at a time.
    folder_dialog: Option<FolderDialog>,
    /// The folder the service is asked to take, until it answers: one at a time.
    folder_wait: Option<FolderWait>,
    /// The folder of an account the user agreed to leave, at Use Another Folder's question: the
    /// only one a folder picked in its place forgets. One registered since, by `k1drivectl`,
    /// was not asked about, and stays.
    leaving: Option<(OwnedObjectPath, String)>,
    pub desktop: DesktopSettings,
    pub service: ServiceStart,
    pub home: String,
    loads: Option<Loads>,
    shown_skipped: Option<u64>,
    skipped_reload: Option<Instant>,
    notifier: Notifier,
    removals_notices: RemovalsNotices,
    jobs: HashMap<(OwnedObjectPath, Direction), TransferJobs>,
    job_ids: JobIds,
}

impl App {
    pub fn new(list: AccountList, desktop: DesktopSettings, home: String) -> Self {
        let mut app = Self {
            list,
            page: STATUS,
            window_shown: true,
            dialog: None,
            history_shown: false,
            search: String::new(),
            wanted_section: None,
            section: String::new(),
            section_request: 0,
            folder_dialog: None,
            folder_wait: None,
            leaving: None,
            desktop,
            service: ServiceStart::default(),
            home,
            loads: None,
            shown_skipped: None,
            skipped_reload: None,
            notifier: Notifier::default(),
            removals_notices: RemovalsNotices::default(),
            jobs: HashMap::new(),
            job_ids: JobIds::default(),
        };
        let presence = Presence::of(&app.list);
        app.page = if window_view::shows(STATUS, presence) { STATUS } else { SIGN_IN };
        app
    }

    pub fn current(&self) -> Option<&AccountRecord> {
        self.list.current()
    }

    fn current_path(&self) -> Option<OwnedObjectPath> {
        self.list.current().map(|record| record.path.clone())
    }

    /// Shows the page `name`, or the one that has something to show instead.
    pub fn show_page(&mut self, name: &str) {
        if let Some(page) = window_view::resolve(name, Presence::of(&self.list)) {
            self.page = page;
        }
    }

    /// Shows where a notification leads: Status, Status with History opened, or a section of
    /// Issues brought to the top.
    pub fn show_section(&mut self, name: &str) {
        match name {
            "history" => {
                self.show_page(STATUS);
                if self.page == STATUS {
                    self.history_shown = true;
                    self.wanted_section = Some(name.to_owned());
                }
            }
            "removedFromShared" | "cantUpload" | "keptBothVersions" | "notInFolder" => {
                self.show_page(ISSUES);
                if self.page == ISSUES {
                    self.wanted_section = Some(name.to_owned());
                }
            }
            page => self.show_page(page),
        }
    }

    /// Shows `account`, or keeps the one shown, at `section`: what a click on the tray or a
    /// notification does. Under a dialog, nothing: it keeps the account and the page it asks
    /// about.
    pub fn show_account(&mut self, account: Option<&OwnedObjectPath>, section: &str, now: Instant) -> Vec<Command> {
        let mut commands = Vec::new();
        if self.dialog_over_window() {
            return commands;
        }
        if let Some(path) = account.filter(|path| self.list.record(path.as_str()).is_some()) {
            let effects = self.list.select(path.as_str());
            self.list_effects(effects, &mut commands);
        }
        self.show_section(section);
        self.settle(now, &mut commands);
        commands
    }

    /// The button of a notification answers for what was removed in a shared folder of `account`,
    /// whichever account is shown.
    pub fn answer_removals(&mut self, account: &OwnedObjectPath, shared_folder: &str, answer: RemovalsAnswer) -> Vec<Command> {
        let mut commands = Vec::new();
        self.on_account(account, &mut commands, |record| record.answer_removals(shared_folder, answer));
        commands
    }

    /// The tray's menu acts on the folder of `account`, or on every account's: each that can.
    pub fn folders(&mut self, account: Option<&OwnedObjectPath>, deed: &TrayDeed, now: Instant) -> Vec<Command> {
        let mut commands = Vec::new();
        let paths: Vec<OwnedObjectPath> = self
            .list
            .records()
            .iter()
            .filter(|record| account.is_none_or(|path| record.path == *path))
            .map(|record| record.path.clone())
            .collect();
        for path in paths {
            let Some(record) = self.list.record_mut(path.as_str()) else { continue };
            let folder = &record.folder;
            let syncs = !folder.path.is_empty() && CloudService::from_word(&folder.source).is_some();
            let effects = match *deed {
                TrayDeed::SyncNow if syncs => record.refresh(),
                TrayDeed::Pause(seconds) if syncs && !folder.paused => record.pause(seconds),
                TrayDeed::Resume if folder.paused => record.resume(),
                TrayDeed::SyncAnyway if !folder.held_back.is_empty() && !folder.paused => record.sync_anyway(),
                _ => continue,
            };
            self.effects(&path, effects, &mut commands);
        }
        self.settle(now, &mut commands);
        commands
    }

    /// Takes what came from outside.
    pub fn message(&mut self, message: Message, now: Instant) -> Vec<Command> {
        let mut commands = Vec::new();
        match message {
            Message::Bus(Event::Daemon(event)) => {
                let effects = self.list.apply_daemon(event);
                self.list_effects(effects, &mut commands);
            }
            Message::Bus(Event::Account(path, AccountEvent::FolderRegistered { folder, answer })) => {
                self.folder_registered(&path, &folder, &answer, &mut commands);
            }
            Message::Bus(Event::Account(path, event)) => {
                let (added, ended) = match &event {
                    AccountEvent::ActivityAdded(added) => (Some(added.clone()), None),
                    AccountEvent::TransferEnded(ended) => (None, Some(ended.clone())),
                    // The old folder stays: the change ends, and the record says why.
                    AccountEvent::Unregistered { answer: Err(_), .. } => {
                        self.end_folder_wait(&path);
                        (None, None)
                    }
                    // What is left unsent may change while the question before leaving the
                    // folder is open: it says what is true now.
                    AccountEvent::Changed { interface, .. } if interface == k1drive_dbus::UPLOAD_QUEUE_INTERFACE_NAME => {
                        self.read_unsent_again(&path, &mut commands);
                        (None, None)
                    }
                    _ => (None, None),
                };
                let effects = self.list.apply_account(&path, event);
                self.list_effects(effects, &mut commands);
                if let Some(added) = added {
                    let notices = self.notifier.activity(&self.list, &path, &added, now);
                    commands.extend(notices.into_iter().map(Command::Notify));
                }
                if let Some(ended) = ended {
                    self.track_jobs(Some((&path, &ended)), now, &mut commands);
                }
            }
            Message::FolderDialogOpened { over_window } => {
                if let Some(dialog) = self.folder_dialog.as_mut() {
                    dialog.over_window = over_window;
                }
            }
            Message::FolderPicked(folder) => {
                let dialog = self.folder_dialog.take();
                if let (Some(dialog), Some(folder)) = (dialog, folder) {
                    self.folder_picked(dialog.account, dialog.replace, folder, RefusalPlace::Message, &mut commands);
                }
            }
            Message::NoFolderChooser => {
                self.type_folder_instead();
            }
            Message::ServiceStarted(answer) => {
                self.service.starting = false;
                self.service.error = answer.err().unwrap_or_default();
            }
            Message::Journal(journal) => self.service.journal = journal,
            Message::Autostart(answer) => match answer {
                Ok(on) => {
                    self.desktop.start_at_login = on;
                    self.desktop.autostart_error.clear();
                }
                Err(error) => self.desktop.autostart_error = error,
            },
        }
        commands.extend(self.notifier.observe(&self.list, now).into_iter().map(Command::Notify));
        self.tell_newer_release(&mut commands);
        self.track_jobs(None, now, &mut commands);
        self.settle(now, &mut commands);
        commands
    }

    /// Every job shown goes, saying nothing: the program is leaving.
    pub fn end_jobs(&mut self) -> Vec<JobCommand> {
        self.jobs.drain().flat_map(|(_, mut jobs)| jobs.kill_all()).collect()
    }

    /// Plasma's jobs of every account's transfers, as the transfers, the end of one (`ended`)
    /// and the setting say.
    fn track_jobs(&mut self, ended: Option<(&OwnedObjectPath, &TransferEnd)>, now: Instant, commands: &mut Vec<Command>) {
        let records = self.list.records();
        let mut out = Vec::new();
        // An account that went takes its jobs with it.
        self.jobs.retain(|(path, _), jobs| {
            let kept = records.iter().any(|record| record.path == *path);
            if !kept {
                out.extend(jobs.kill_all());
            }
            kept
        });
        let several = records.len() > 1;
        for record in records {
            let account = if several { record.label() } else { "" };
            for direction in [Direction::Download, Direction::Upload] {
                let jobs = self.jobs.entry((record.path.clone(), direction)).or_insert_with(|| TransferJobs::new(direction));
                let end = ended.filter(|(path, end)| **path == record.path && end.direction == direction).map(|(_, end)| end);
                jobs.follow_service(record.service_departures);
                jobs.follow_account(record.account.service);
                if !record.sync_available || !self.desktop.show_progress {
                    // The service not read, or gone: every job shown fails, rather than freeze. The setting off: they go without a word.
                    out.extend(if record.sync_available { jobs.kill_all() } else { jobs.fail_all("the K1Drive service stopped") });
                    // No job shows, and the end is kept all the same: a list read before it may come once jobs show again.
                    if let Some(end) = end {
                        out.extend(jobs.end(end.id, end.outcome, "", account, &mut self.job_ids, now));
                    }
                    continue;
                }
                let rows = match direction {
                    Direction::Download => &record.transfers.downloads,
                    Direction::Upload => &record.transfers.uploads,
                };
                out.extend(jobs.reconcile(rows, account, &mut self.job_ids, now));
                if let Some(end) = end {
                    // The reason is a code: the job says it in words.
                    let why = match direction {
                        Direction::Upload => status_view::upload_reason_text(&end.reason, record.account.service),
                        Direction::Download => k1drive_text::download_failures::text(&end.reason, record.account.service),
                    };
                    out.extend(jobs.end(end.id, end.outcome, &why, account, &mut self.job_ids, now));
                }
                out.extend(jobs.tick(account, &mut self.job_ids, now));
            }
        }
        commands.extend(out.into_iter().map(Command::Job));
    }

    /// The window is shown, or closed to the tray: the page shown is read again when it is back.
    pub fn set_window_shown(&mut self, shown: bool, now: Instant) -> Vec<Command> {
        let mut commands = Vec::new();
        if shown != self.window_shown {
            self.window_shown = shown;
            self.settle(now, &mut commands);
        }
        commands
    }

    /// One second passed: the charts move, and what waited for the second is read.
    pub fn tick(&mut self, now: Instant) -> Vec<Command> {
        let mut commands = Vec::new();
        for record in self.list.records_mut() {
            record.sample_history();
            let path = record.path.clone();
            let effects = record.tick(now);
            commands.extend(AccountList::effects_of(&path, effects).calls.into_iter().map(Command::Call));
        }
        commands.extend(self.notifier.due(&self.list, now).into_iter().map(Command::Notify));
        commands.extend(self.removals_notices.follow(&self.list, now).into_iter().map(Command::ChangeNotice));
        self.track_jobs(None, now, &mut commands);
        if self.skipped_reload.is_some_and(|at| now >= at) {
            self.skipped_reload = None;
            let count = self.current().map(|record| record.folder.skipped_count);
            if self.page == ISSUES && count.is_some() && count != self.shown_skipped {
                self.load_skipped(&mut commands);
            }
        }
        commands
    }

    fn list_effects(&mut self, effects: ListEffects, commands: &mut Vec<Command>) {
        commands.extend(effects.calls.into_iter().map(Command::Call));
        if let Some(url) = effects.open {
            commands.push(Command::OpenUrl(url));
        }
        if let Some(id) = effects.remember {
            commands.push(Command::Remember(id));
        }
        // Sign In named and chose this account: its Status, and the dialog that picks its folder.
        if let Some(account) = effects.added {
            self.show_page(STATUS);
            self.choose_folder(account, false, commands);
        }
    }

    /// The service of the account the dialog that picks a folder picks for.
    pub fn folder_dialog_service(&self) -> CloudService {
        let account = self.folder_dialog.as_ref().and_then(|dialog| self.list.record(dialog.account.as_str()));
        account.map(|record| record.account.service).unwrap_or_default()
    }

    /// The dialog that picks the folder of `account`, in place of the one it has when `replace`.
    /// One at a time: while it is open, or while an adding waits in the browser, the window
    /// takes no other action.
    fn choose_folder(&mut self, account: OwnedObjectPath, replace: bool, commands: &mut Vec<Command>) {
        if self.folder_dialog.is_none() {
            self.folder_dialog = Some(FolderDialog { account, replace, over_window: false });
            commands.push(Command::ChooseFolder);
        }
    }

    /// The window's own message that the folder picked for `account`, the account shown, cannot be
    /// its folder: what to choose instead, what is wrong with this one, and Choose Another
    /// Folder…, which asks again; nothing opens by itself. The window is shown, and asks for the
    /// user's attention when it is not the active one: the dialog that picked the folder may have
    /// stood on its own, with the window hidden or behind others.
    fn refuse_folder(&mut self, account: OwnedObjectPath, replace: bool, refusal: FolderRefusal, commands: &mut Vec<Command>) {
        let kind = if replace { REFUSED_ANOTHER_FOLDER } else { REFUSED_FOLDER };
        self.dialog = Some(Dialog { kind: kind.to_owned(), account: Some(account), refusal: Some(refusal), ..Dialog::default() });
        commands.push(Command::ShowWindow);
    }

    /// The folder the desktop's dialog was asked for, typed in the window's own instead: the
    /// desktop has no such dialog, or the one asked for never showed. Whether one was asked for.
    fn type_folder_instead(&mut self) -> bool {
        let Some(dialog) = self.folder_dialog.take() else { return false };
        self.type_folder(dialog.account, dialog.replace, None);
        true
    }

    /// The window's own dialog where the folder of `account` is typed, with what was wrong with
    /// the one typed before.
    fn type_folder(&mut self, account: OwnedObjectPath, replace: bool, refusal: Option<FolderRefusal>) {
        let kind = if replace { TYPED_ANOTHER_FOLDER } else { TYPED_FOLDER };
        self.dialog = Some(Dialog { kind: kind.to_owned(), account: Some(account), refusal, ..Dialog::default() });
    }

    /// A folder typed: as one picked; `~` is the home folder. The dialog stays open while the
    /// service answers, and while the folder is refused, with what is wrong under its field.
    fn folder_typed(&mut self, typed: &str, commands: &mut Vec<Command>) {
        let Some(Dialog { kind, account: Some(account), .. }) = self.dialog.take() else { return };
        let replace = kind == TYPED_ANOTHER_FOLDER;
        let typed = typed.trim();
        let folder = match typed.strip_prefix('~') {
            Some(rest) if rest.is_empty() || rest.starts_with('/') => format!("{}{rest}", self.home),
            _ => typed.to_owned(),
        };
        self.type_folder(account.clone(), replace, None);
        self.folder_picked(account, replace, folder, RefusalPlace::Field, commands);
    }

    /// The desktop's dialog that picks a folder stands over the window, as its parent.
    pub fn folder_dialog_over_window(&self) -> bool {
        self.folder_dialog.as_ref().is_some_and(|dialog| dialog.over_window)
    }

    /// The desktop's dialog that picks a folder is open, over the window or on its own: the
    /// window is modal until it closes, and takes no action but Type the Path Instead.
    pub fn folder_dialog_open(&self) -> bool {
        self.folder_dialog.is_some()
    }

    /// A dialog stands over the window, its own or the desktop's, or the card of a sign-in in
    /// the browser: nothing under it can be pressed, and a click in the tray or on a
    /// notification only brings the window forward.
    pub fn dialog_over_window(&self) -> bool {
        self.dialog.is_some() || self.folder_dialog_open() || self.folder_wait.is_some() || self.browser_wait().is_some()
    }

    /// The sign-in the window asked for that waits for the user in the browser: an adding, or
    /// one of an account's. One at a time: the window takes no other action while it waits.
    pub fn browser_wait(&self) -> Option<BrowserWait> {
        if let Some(wait) = &self.list.adding {
            return Some(BrowserWait {
                kind: BrowserSignIn::Adding,
                account: None,
                service: wait.request.service,
                own_registration: wait.own_application(),
                url: wait.url.clone(),
            });
        }
        self.list.records().iter().find_map(|record| {
            let kind = record.browser_sign_in()?;
            Some(BrowserWait {
                kind,
                account: Some(record.path.clone()),
                service: record.account.service,
                own_registration: kind == BrowserSignIn::Registration && record.changing_to_own_registration(),
                url: record.sign_in_url.clone(),
            })
        })
    }

    /// Cancel of the sign-in waiting in the browser; with none, of the shown account's, asked
    /// for elsewhere.
    fn cancel_sign_in(&mut self, commands: &mut Vec<Command>) {
        match self.browser_wait() {
            Some(BrowserWait { account: None, .. }) => {
                let effects = self.list.cancel_add();
                self.list_effects(effects, commands);
            }
            Some(BrowserWait { account: Some(path), .. }) => self.on_account(&path, commands, AccountRecord::cancel_sign_in),
            None => self.on_current(commands, AccountRecord::cancel_sign_in),
        }
    }

    /// The folder the service is asked to take, written from `~`, while its answer is
    /// awaited; and whether that is said on the smoke the desktop's dialog left, rather
    /// than under the field it was typed in.
    pub fn folder_set_up(&self) -> Option<(String, bool)> {
        let wait = self.folder_wait.as_ref()?;
        Some((crate::folder_text::text(&wait.folder, &self.home), wait.place == RefusalPlace::Message))
    }

    fn effects(&mut self, path: &OwnedObjectPath, effects: Effects, commands: &mut Vec<Command>) {
        let effects = AccountList::effects_of(path, effects);
        self.list_effects(effects, commands);
    }

    /// Acts on the account shown, when there is one.
    fn on_current(&mut self, commands: &mut Vec<Command>, act: impl FnOnce(&mut AccountRecord) -> Effects) {
        let Some(record) = self.list.current_mut() else { return };
        let path = record.path.clone();
        let effects = act(record);
        self.effects(&path, effects, commands);
    }

    fn on_account(&mut self, path: &OwnedObjectPath, commands: &mut Vec<Command>, act: impl FnOnce(&mut AccountRecord) -> Effects) {
        let Some(record) = self.list.record_mut(path.as_str()) else { return };
        let effects = act(record);
        self.effects(path, effects, commands);
    }

    /// The folder picked or typed for `account`, in place of the one it has when `replace`,
    /// sent to the service as it is: whether it can be the account's is the service's to say
    /// (`folder_choice`). The window waits for the answer, which is said at `place`.
    fn folder_picked(&mut self, account: OwnedObjectPath, replace: bool, folder: String, place: RefusalPlace, commands: &mut Vec<Command>) {
        let Some(record) = self.list.record(account.as_str()) else { return };
        let has_folder = !record.folder.path.is_empty();
        // Forgotten once another is picked: a folder that stopped, and the one Use Another Folder
        // leaves, once for each agreement. The same one picked is forgotten too, and taken again
        // only empty.
        let agreed = self.leaving.take().is_some_and(|(leaving, path)| leaving == account && path == record.folder.path);
        let forget = has_folder && if replace { agreed } else { record.folder.overall_reason == Some(Reason::Stopped) };
        // Any other folder, registered while the dialog was open, stays: the service refuses
        // another, and the error line says so.
        let sent = folder.clone();
        self.on_account(&account, commands, |record| if forget { record.move_to(sent) } else { record.register(sent) });
        self.folder_wait = Some(FolderWait { account, folder, replace, place });
    }

    /// The service answered `Register` of `folder` for `account`: the waiting ends, and the
    /// answer is said where the folder was picked or typed (`folder_choice::answer`). An
    /// answer the window did not wait for, which only a closed account leaves, says a failure
    /// on the error line.
    fn folder_registered(&mut self, account: &OwnedObjectPath, folder: &str, answer: &Result<(), CallError>, commands: &mut Vec<Command>) {
        let wait = self.folder_wait.take_if(|wait| wait.account == *account);
        let typed = wait.as_ref().is_some_and(|wait| wait.place == RefusalPlace::Field);
        if typed {
            self.dialog = None;
        }
        match (folder_choice::answer(answer, folder, &self.home), wait) {
            (FolderAnswer::Taken, _) => {}
            (FolderAnswer::Refused(refusal), Some(wait)) => match wait.place {
                RefusalPlace::Field => self.type_folder(wait.account, wait.replace, Some(refusal)),
                RefusalPlace::Message => self.refuse_folder(wait.account, wait.replace, refusal, commands),
            },
            (FolderAnswer::Refused(FolderRefusal { reason, .. }), None) | (FolderAnswer::Failed(reason), _) => {
                if let Some(record) = self.list.record_mut(account.as_str()) {
                    record.sync_error = reason;
                }
            }
        }
    }

    /// The change of folder of `account` ended before its `Register`: the waiting ends with it,
    /// and the dialog it was typed in closes.
    fn end_folder_wait(&mut self, account: &OwnedObjectPath) {
        if let Some(wait) = self.folder_wait.take_if(|wait| wait.account == *account) {
            if wait.place == RefusalPlace::Field {
                self.dialog = None;
            }
        }
    }

    /// How many changes are not uploaded, read again for the question before Use Another
    /// Folder or Disconnect, while it is open for `account`: the count it shows stays what it
    /// was until the answer, rather than 0.
    fn read_unsent_again(&mut self, account: &OwnedObjectPath, commands: &mut Vec<Command>) {
        let asks = self.dialog.as_ref().is_some_and(|dialog| {
            dialog.account.as_ref() == Some(account) && matches!(dialog.kind.as_str(), "anotherFolder" | "disconnect")
        });
        if asks {
            self.on_account(account, commands, |record| record.read_unsent_again(UnsentPurpose::Prompt));
        }
    }

    /// Takes what the user did.
    pub fn action(&mut self, action: Action, now: Instant) -> Vec<Command> {
        let mut commands = Vec::new();
        // The desktop's dialog that picks a folder is answered first: under the window's smoke,
        // Type the Path Instead is all there is to press, and no other account, page or adding
        // takes the place of the one it picks for.
        if self.folder_dialog_open() && action != Action::TypeFolderInstead {
            return commands;
        }
        // Then the service, setting the folder up: nothing is pressed until it answers, under the
        // smoke or in the dialog it was typed in.
        if self.folder_wait.is_some() {
            return commands;
        }
        // And a sign-in in the browser: its card's buttons alone, until it ends.
        let wait = self.browser_wait();
        if wait.is_some() && !matches!(action, Action::OpenSignInPage | Action::CopySignInLink | Action::CancelSignIn) {
            return commands;
        }
        match action {
            Action::ShowPage(name) => self.show_page(&name),
            Action::SelectAccount(index) => {
                if let Some(path) = self.list.records().get(index).map(|record| record.path.clone()) {
                    let effects = self.list.select(path.as_str());
                    self.list_effects(effects, &mut commands);
                }
            }
            Action::AddAccount => self.choose_mode(CloudService::OneDrive, AppRegistration::default()),
            Action::AddWithOwnApplication => self.ask_registration(OWN_APPLICATION),
            Action::AddGoogleDrive => self.ask_registration(GOOGLE_DRIVE),
            Action::AddNextcloud => self.ask_registration(NEXTCLOUD),
            Action::AddInMode(mode) => {
                if mode == READ_ONLY || mode == READ_WRITE {
                    match self.dialog.take() {
                        Some(Dialog { kind, service, registration: Some(registration), .. }) if kind == MODE_CHOICE => {
                            self.add_account(service, &registration, &mode, &mut commands);
                        }
                        other => self.dialog = other,
                    }
                }
            }
            Action::RetrySignIn => {
                if let Some(failed) = self.list.failed_sign_in.clone() {
                    let request = failed.request;
                    self.add_account(request.service, &request.registration, &request.mode, &mut commands);
                }
            }
            Action::OpenUrl(url) => commands.push(Command::OpenUrl(url)),
            Action::OpenDialog(kind) => self.open_dialog(kind, &mut commands),
            Action::CloseDialog => self.dialog = None,
            Action::AcceptDialog => self.accept_dialog(&mut commands),
            Action::TypeFolderInstead => {
                if self.type_folder_instead() {
                    commands.push(Command::StopChoosingFolder);
                }
            }
            Action::FolderTyped(typed) => self.folder_typed(&typed, &mut commands),
            Action::RegistrationAccepted(typed) => {
                if self.registration_check(&typed).ready {
                    match self.dialog.take() {
                        Some(dialog) if dialog.kind == OWN_APPLICATION => self.choose_mode(CloudService::OneDrive, typed),
                        Some(dialog) if dialog.kind == GOOGLE_DRIVE => self.choose_mode(CloudService::GoogleDrive, typed),
                        Some(dialog) if dialog.kind == NEXTCLOUD => self.choose_mode(CloudService::Nextcloud, typed),
                        Some(Dialog { kind, account: Some(path), .. }) if kind == APP_REGISTRATION || kind == GOOGLE_REGISTRATION => {
                            self.on_account(&path, &mut commands, |record| record.set_app_registration(&typed));
                        }
                        other => self.dialog = other,
                    }
                }
            }
            Action::Rename(label) => {
                if let Some(path) = self.dialog.as_ref().filter(|dialog| dialog.kind == "rename").and_then(|dialog| dialog.account.clone()) {
                    if self.rename_ready(&label) {
                        self.on_account(&path, &mut commands, |record| record.set_label(&label));
                        self.dialog = None;
                    }
                }
            }

            Action::SyncNow => self.on_current(&mut commands, AccountRecord::refresh),
            // A folder paused meanwhile, by the tray, keeps its pause: as the tray's Pause.
            Action::Pause(seconds) => {
                if self.current().is_some_and(|record| !record.folder.paused) {
                    self.on_current(&mut commands, |record| record.pause(seconds));
                }
            }
            Action::Resume => self.on_current(&mut commands, AccountRecord::resume),
            Action::OpenFolder => {
                if let Some(record) = self.current().filter(|record| !record.folder.path.is_empty()) {
                    commands.push(Command::OpenFolder(record.folder.path.clone()));
                }
            }
            Action::SyncAnyway => self.on_current(&mut commands, AccountRecord::sync_anyway),
            Action::ChooseFolder => {
                if let Some(account) = self.current_path() {
                    self.choose_folder(account, false, &mut commands);
                }
            }
            Action::SignInAgain => self.on_current(&mut commands, AccountRecord::sign_in),
            Action::CancelSignIn => self.cancel_sign_in(&mut commands),
            // The page, once the service gave it.
            Action::CopySignInLink => {
                if let Some(wait) = wait.filter(|wait| !wait.url.is_empty()) {
                    commands.push(Command::Copy(wait.url));
                }
            }
            Action::OpenSignInPage => {
                if let Some(wait) = wait.filter(|wait| !wait.url.is_empty()) {
                    commands.push(Command::OpenUrl(wait.url));
                }
            }
            Action::StartService => {
                if !self.service.starting {
                    self.service.starting = true;
                    self.service.error.clear();
                    commands.push(Command::StartService);
                }
            }
            Action::ShowServiceLog => {
                self.service.journal.clear();
                self.dialog = Some(Dialog { kind: "serviceLog".to_owned(), ..Dialog::default() });
                commands.push(Command::ReadJournal);
            }
            Action::ToggleHistory => self.history_shown = !self.history_shown,
            Action::Search(text) => self.search = text,
            Action::ShowInFolder(path) => commands.push(Command::ShowItems(vec![path])),
            Action::CloseFreeUpResult => {
                if let Some(record) = self.list.current_mut() {
                    record.clear_free_up_result();
                }
            }

            Action::ToggleReason(reason) => {
                let open = self.current().is_some_and(|record| record.not_uploaded.shown.contains(&reason));
                self.on_current(&mut commands, |record| record.set_files_shown(&reason, !open));
            }
            Action::OpenOnWeb => self.on_current(&mut commands, AccountRecord::open_on_web),
            Action::Space(SpaceAction::ShowInFileManager) => {
                let acted_on = self.current().and_then(|record| record.space.acted_on_path(&record.folder.path));
                if let Some((path, is_directory)) = acted_on {
                    commands.push(show_in_file_manager(path, is_directory));
                }
            }
            Action::Space(SpaceAction::Choose(ItemMenuEntry::ShowInFileManager)) => {
                if let Some(menu) = self.current().and_then(|record| record.space.menu.as_ref()) {
                    commands.push(show_in_file_manager(menu.path.clone(), menu.is_directory));
                }
            }
            // The whole folder: the question Status asks first, and the pins stay.
            Action::Space(SpaceAction::FreeUp) if self.current().is_some_and(|record| record.space.acts_on_whole_folder()) => {
                self.open_dialog("freeUp".to_owned(), &mut commands);
            }
            Action::Space(SpaceAction::Choose(ItemMenuEntry::FreeUp))
                if self.current().is_some_and(|record| record.space.menu.as_ref().is_some_and(|menu| menu.is_whole_folder)) =>
            {
                self.open_dialog("freeUp".to_owned(), &mut commands);
            }
            Action::Space(action) => self.on_current(&mut commands, |record| record.act_on_space(action)),
            Action::ShowBoth(original, copy) => commands.push(Command::ShowItems(vec![original, copy])),
            Action::DismissConflict(copy) => self.on_current(&mut commands, |record| record.dismiss_conflict(&copy)),
            Action::AnswerRemovals(shared_folder, answer) => self.on_current(&mut commands, |record| record.answer_removals(&shared_folder, answer)),

            Action::RefreshAccountInfo => self.on_current(&mut commands, AccountRecord::refresh_account_info),
            Action::SetTwoWay(on) => self.on_current(&mut commands, |record| record.set_mode(if on { READ_WRITE } else { READ_ONLY }, false)),
            Action::AllowAllFiles => self.on_current(&mut commands, AccountRecord::ask_all_files_consent),
            Action::SwitchToReadOnlyNow => self.on_current(&mut commands, |record| record.set_mode(READ_ONLY, true)),
            Action::KeepTwoWay => self.on_current(&mut commands, |record| record.set_mode(READ_WRITE, false)),
            Action::SetThumbnails(on) => self.on_current(&mut commands, |record| record.set_thumbnails(on)),
            Action::SaveFreeSpaceReserve(typed) => {
                let kept = self.current().map_or(0, |record| record.folder.free_space_reserve);
                if let Some(wanted) = settings_view::free_space_reserve(&typed, kept) {
                    self.on_current(&mut commands, |record| record.set_free_space_reserve(wanted));
                }
            }
            Action::AddIgnorePattern(pattern) => {
                if !pattern.trim().is_empty() {
                    self.on_current(&mut commands, |record| record.add_ignore_pattern(&pattern));
                }
            }
            Action::RemoveIgnorePattern(pattern) => self.on_current(&mut commands, |record| record.remove_ignore_pattern(&pattern)),
            Action::SignOut => {
                if let Some(path) = self.current_path() {
                    self.notifier.sign_out_asked(&self.list, &path);
                }
                self.on_current(&mut commands, AccountRecord::sign_out);
            }

            Action::SetStartAtLogin(on) => commands.push(Command::SetAutostart(on)),
            Action::SetShowProgress(on) => self.save(&mut commands, |desktop| desktop.show_progress = on),
            Action::SetShowInPlaces(on) => self.save(&mut commands, |desktop| desktop.show_in_places = on),
            Action::SetTrayPerAccount(on) => self.save(&mut commands, |desktop| desktop.tray_per_account = on),
            Action::SetPauseOnMetered(on) => {
                let effects = self.list.set_pause_on_metered(on);
                self.list_effects(effects, &mut commands);
            }
            Action::SetOnBattery(index) => {
                if let Some(choice) = ON_BATTERY.get(index) {
                    let effects = self.list.set_on_battery(choice);
                    self.list_effects(effects, &mut commands);
                }
            }
            Action::ChooseProxy(index) => {
                if let Some(choice) = PROXY.get(index) {
                    let effects = self.list.choose_proxy(choice);
                    self.list_effects(effects, &mut commands);
                }
            }
            Action::EditManualProxy => {
                let effects = self.list.edit_manual_proxy();
                self.list_effects(effects, &mut commands);
            }
            Action::SaveManualProxy(typed) => {
                let effects = self.list.save_manual_proxy(typed);
                self.list_effects(effects, &mut commands);
            }
            Action::CancelManualProxy => {
                let effects = self.list.cancel_manual_proxy();
                self.list_effects(effects, &mut commands);
            }
            Action::Quit => commands.push(Command::Quit),
        }
        self.settle(now, &mut commands);
        commands
    }

    /// The dialog that asks how an account added with `registration` syncs, before its sign-in.
    fn choose_mode(&mut self, service: CloudService, registration: AppRegistration) {
        self.dialog = Some(Dialog { kind: MODE_CHOICE.to_owned(), service, registration: Some(registration), ..Dialog::default() });
    }

    /// The dialog `kind` that asks for the app registration an account being added signs in
    /// with.
    fn ask_registration(&mut self, kind: &str) {
        self.dialog = Some(Dialog { kind: kind.to_owned(), ..Dialog::default() });
    }

    /// Adding an account of `service` with `registration` in `mode`: the service's sign-in in
    /// the browser at once, and the page that says how it ended, once the card that waits for it
    /// is gone.
    fn add_account(&mut self, service: CloudService, registration: &AppRegistration, mode: &str, commands: &mut Vec<Command>) {
        let effects = self.list.add_account(service, registration, mode);
        self.list_effects(effects, commands);
        self.show_page(SIGN_IN);
    }

    /// A newer release the service found is told once as a notification, whose click opens its
    /// page; the sidebar says it while the service does.
    fn tell_newer_release(&mut self, commands: &mut Vec<Command>) {
        let (version, page) = &self.list.newer_release;
        if version.is_empty() || *version == self.desktop.notified_release {
            return;
        }
        let notice = Notice {
            event: "newerRelease",
            title: format!("K1Drive {version} is out"),
            text: "Its packages are on its release page.".to_owned(),
            count: 1,
            link: page.clone(),
            ..Notice::default()
        };
        let version = version.clone();
        self.save(commands, |desktop| desktop.notified_release = version);
        commands.push(Command::Notify(notice));
    }

    fn save(&mut self, commands: &mut Vec<Command>, change: impl FnOnce(&mut DesktopSettings)) {
        change(&mut self.desktop);
        commands.push(Command::Save(self.desktop.clone()));
    }

    fn open_dialog(&mut self, mut kind: String, commands: &mut Vec<Command>) {
        let account = self.current_path();
        // Change… of an account whose app registration has a secret asks for it too.
        if kind == APP_REGISTRATION && self.current().is_some_and(|record| app_registration::has_secret(record.account.service)) {
            kind = GOOGLE_REGISTRATION.to_owned();
        }
        // A question about what leaves the folder behind first reads what is not uploaded.
        if kind == "anotherFolder" || kind == "disconnect" {
            self.on_current(commands, |record| record.read_unsent(UnsentPurpose::Prompt));
        }
        self.dialog = Some(Dialog { kind, account, ..Dialog::default() });
    }

    fn accept_dialog(&mut self, commands: &mut Vec<Command>) {
        let Some(dialog) = self.dialog.take() else { return };
        let Some(path) = dialog.account else { return };
        match dialog.kind.as_str() {
            "freeUp" => self.on_account(&path, commands, AccountRecord::free_up_space),
            "unpinAll" => self.on_account(&path, commands, AccountRecord::unpin_all),
            // The folder stays until the next one is picked: a dialog closed changes nothing.
            "anotherFolder" => {
                self.leaving = self.list.record(path.as_str()).map(|record| (path.clone(), record.folder.path.clone()));
                self.choose_folder(path, true, commands);
            }
            // Choose Another Folder… of a folder refused: the same choice asked again.
            REFUSED_FOLDER => self.choose_folder(path, false, commands),
            REFUSED_ANOTHER_FOLDER => self.choose_folder(path, true, commands),
            "disconnect" => {
                let effects = self.list.remove(&path);
                self.list_effects(effects, commands);
            }
            _ => {}
        }
    }

    /// The account Rename is open for.
    fn renamed(&self) -> Option<&AccountRecord> {
        let dialog = self.dialog.as_ref().filter(|dialog| dialog.kind == "rename")?;
        self.list.record(dialog.account.as_ref()?.as_str())
    }

    /// What Rename says under its field: why `label` cannot be the account's name; nothing while
    /// the field is empty.
    pub fn rename_problem(&self, label: &str) -> String {
        match self.renamed() {
            Some(record) if !label.trim().is_empty() => self.list.label_problem(label, record.path.as_str()),
            _ => String::new(),
        }
    }

    /// What lies under the point (`x`, `y`) of the Space page's chart, in its 1000 × 1000 box.
    pub fn space_sector_at(&self, x: i32, y: i32) -> i32 {
        self.current().map_or(AT_NOTHING, |record| record.space.sector_at(x, y))
    }

    /// `label` can be the new name: it breaks no rule, and it is another name.
    pub fn rename_ready(&self, label: &str) -> bool {
        self.renamed().is_some_and(|record| {
            self.list.label_problem(label, record.path.as_str()).is_empty() && label.trim() != record.account.label
        })
    }

    /// What the dialog of an app registration says of what is typed in it: for an adding, or for
    /// a change of the registration of the account it was opened for. Nothing is ready with no
    /// such dialog open.
    pub fn registration_check(&self, typed: &AppRegistration) -> app_registration::Check {
        let Some(dialog) = &self.dialog else { return app_registration::Check::default() };
        match dialog.kind.as_str() {
            OWN_APPLICATION => app_registration::check(typed, None, CloudService::OneDrive),
            GOOGLE_DRIVE => app_registration::check(typed, None, CloudService::GoogleDrive),
            NEXTCLOUD => app_registration::check(typed, None, CloudService::Nextcloud),
            APP_REGISTRATION | GOOGLE_REGISTRATION => match dialog.account.as_ref().and_then(|path| self.list.record(path.as_str())) {
                Some(record) => app_registration::check(typed, Some(&record.account.registration), record.account.service),
                None => app_registration::Check::default(),
            },
            _ => app_registration::Check::default(),
        }
    }

    /// What follows any change: the page that has nothing left to show gives way, a dialog of
    /// another account or another page closes, and what the page shows is read again where it
    /// changed.
    fn settle(&mut self, now: Instant, commands: &mut Vec<Command>) {
        if !window_view::shows(self.page, Presence::of(&self.list)) {
            self.show_page(self.page);
        }
        let current = self.current_path();
        // An account gone: its folder awaits no answer.
        if self.folder_wait.as_ref().is_some_and(|wait| self.list.record(wait.account.as_str()).is_none()) {
            self.folder_wait = None;
        }
        // Another account shown, or this one gone: not the question asked.
        if self.dialog.as_ref().is_some_and(|dialog| dialog.account.is_some() && dialog.account != current) {
            self.dialog = None;
        }
        // A sign-in given up or ended with nothing added while there is an account: its Status
        // again. One that failed stays, saying why. Before the page is recorded below, so that
        // the next change compares with the page shown.
        if self.loads.as_ref().is_some_and(|before| before.adding)
            && self.list.adding.is_none()
            && self.list.failed_sign_in.is_none()
            && self.page == SIGN_IN
            && current.is_some()
        {
            self.show_page(STATUS);
        }
        let record = self.list.current();
        let loads = Loads {
            page: self.page,
            account: current.clone(),
            working: status_view::working(&self.list, record),
            stopped: status_view::stopped(&self.list, record),
            counts: record.map(issues_view::counts).unwrap_or_default(),
            sync_available: record.is_some_and(|record| record.sync_available),
            skipped_count: record.map_or(0, |record| record.folder.skipped_count),
            adding: self.list.adding.is_some(),
            folder: record.map(|record| record.folder.path.clone()).unwrap_or_default(),
            quota_told: record.is_some_and(|record| record.account.quota_reading().is_told()),
            local_bytes: record.map_or(0, |record| record.folder.local_bytes),
            last_checked: record.map_or(0, |record| record.folder.last_checked),
            shared_folders: record.map(|record| record.folder.shared_folders.iter().map(|shared| shared.path.clone()).collect()).unwrap_or_default(),
            window_shown: self.window_shown,
        };
        let before = self.loads.replace(loads.clone());
        let before = before.as_ref();
        let account_changed = before.is_none_or(|before| before.account != loads.account);
        if account_changed {
            // A search is in one account's events, and the reasons opened are one account's.
            self.search.clear();
            if let Some(old) = before.and_then(|before| before.account.as_ref()) {
                if let Some(record) = self.list.record_mut(old.as_str()) {
                    record.close_files();
                }
            }
        }
        let page_changed = before.is_none_or(|before| before.page != loads.page);
        if page_changed {
            // A dialog is a question about the page it was asked on, and a part brought into
            // sight belongs to the showing of the page it was asked for: another page ends both.
            self.dialog = None;
            self.section.clear();
        }
        // A menu asked for on the Space page is not shown on another page or account.
        if page_changed || account_changed {
            if let Some(record) = before.and_then(|before| before.account.as_ref()).and_then(|old| self.list.record_mut(old.as_str())) {
                record.space.close_menu();
            }
        }
        let shown = |page: &str| loads.page == page;
        let read_again = |before: Option<&Loads>| {
            before.is_none_or(|before| {
                before.page != loads.page
                    || before.account != loads.account
                    || before.working != loads.working
                    || before.counts != loads.counts
                    || before.sync_available != loads.sync_available
            })
        };
        // What waits, on Status and Issues: read when the page is shown, another account is,
        // or a count moves while it is.
        if (shown(STATUS) && loads.working || shown(ISSUES)) && read_again(before) {
            self.on_current(commands, |record| record.load_not_uploaded(now));
        }
        // What can't be shown in the folder: read when Issues is shown or another account is,
        // and a second after its count moves while it is.
        if shown(ISSUES) {
            if page_changed || account_changed {
                self.load_skipped(commands);
            } else if Some(loads.skipped_count) != self.shown_skipped && self.skipped_reload.is_none() {
                self.skipped_reload = Some(now + SKIPPED_RELOAD);
            }
        }
        // The space: read when Space is shown, another account is, its folder, the service or the
        // window again.
        let space_again = before.is_none_or(|before| {
            before.page != loads.page
                || before.account != loads.account
                || before.folder != loads.folder
                || before.sync_available != loads.sync_available
                || before.window_shown != loads.window_shown
        });
        // While it is shown it follows the folder: what its files take on this device, which the
        // service measures at most every 5 s, each check with the cloud, for the files that take
        // nothing here, and where the folders shared with the account are.
        let files_changed = before.is_some_and(|before| {
            before.local_bytes != loads.local_bytes || before.last_checked != loads.last_checked || before.shared_folders != loads.shared_folders
        });
        // And the quota when it is first told, not each change of it, which comes with every file
        // uploaded.
        let quota_told = before.is_some_and(|before| before.quota_told != loads.quota_told);
        if shown(SPACE) && loads.sync_available && loads.window_shown {
            if space_again {
                self.on_current(commands, AccountRecord::read_space);
            } else if files_changed {
                self.on_current(commands, AccountRecord::follow_space_changes);
            } else if quota_told {
                self.on_current(commands, AccountRecord::take_first_quota_on_space);
            }
        }
        // A folder that stopped says how many changes stay in it.
        if shown(STATUS) && loads.stopped && before.is_none_or(|before| !before.stopped || page_changed || account_changed) {
            self.on_current(commands, |record| record.read_unsent(UnsentPurpose::StoppedFolder));
        }
        if !shown(STATUS) && !shown(ISSUES) {
            self.wanted_section = None;
        }
        self.bring_wanted();
    }

    fn load_skipped(&mut self, commands: &mut Vec<Command>) {
        self.skipped_reload = None;
        self.shown_skipped = self.current().map(|record| record.folder.skipped_count);
        self.on_current(commands, AccountRecord::load_skipped);
    }

    /// A part of the page asked for is brought to the top once it has rows.
    fn bring_wanted(&mut self) {
        let Some(wanted) = self.wanted_section.clone() else { return };
        let record = self.current();
        let ready = match wanted.as_str() {
            "history" | "cantUpload" => true,
            "removedFromShared" => record.is_some_and(|record| !record.queue.removals_to_confirm.is_empty()),
            "keptBothVersions" => record.is_some_and(|record| !record.conflicts.is_empty()),
            "notInFolder" => record.is_some_and(|record| !record.skipped.is_empty()),
            _ => true,
        };
        if ready {
            self.wanted_section = None;
            self.section = wanted;
            self.section_request += 1;
        }
    }
}

/// Open in the File Manager: a directory opens, a file is shown in its own.
fn show_in_file_manager(path: String, is_directory: bool) -> Command {
    if is_directory {
        Command::OpenFolder(path)
    } else {
        Command::ShowItems(vec![path])
    }
}

#[cfg(test)]
mod tests;
