//! What the daemon last said of one account, and the window's calls to it under way:
//! [`AccountRecord`]. It is changed by the account's events ([`AccountRecord::apply`]) and by
//! the user's actions, each of which gives the calls to make ([`Effects`]).

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use k1drive_dbus::overall::{Reason, State};
use k1drive_dbus::rows::{Conflict, Event, Freed, KeptBackFiles, KeptBackReason, RemovalsToConfirm, SharedFolder, Transfer};
use k1drive_reason::{Group, Reason as UploadReason};
use k1drive_text::CloudService;
use zbus::zvariant::OwnedObjectPath;

use crate::account_connection::{AccountCall, AccountEvent, CallError, RemovalsAnswer, UnsentPurpose, ACTIVITY_ROWS, SYNC_INTERFACES};
use crate::app_registration::{self, AppRegistration};
use crate::data_size;
use crate::properties::{get, has, take, Properties};
use crate::sign_in_wait::BrowserSignIn;
use crate::skip_reason;
use crate::quota_parts::QuotaReading;
use crate::space_page::{SpaceAction, SpacePage};
use crate::speed_history::SpeedHistory;

/// How many conflicts Issues lists; the rest are counted.
pub const CONFLICTS_SHOWN: usize = 200;

/// The free space a folder's downloads leave, in GiB, at most as the window shows it.
pub const FREE_SPACE_RESERVE_LIMIT: u64 = 100_000;

/// What reads of what is not uploaded are at most a second apart.
pub const NOT_UPLOADED_EVERY: Duration = Duration::from_secs(1);

pub const READ_WRITE: &str = "read-write";
pub const READ_ONLY: &str = "read-only";
pub const SIGNED_IN: &str = "signed-in";
pub const SIGNING_IN: &str = "signing-in";
pub const WAITING_FOR_SECRET_SERVICE: &str = "waiting-for-secret-service";
/// `AllFilesConsent` of an account that has it, and of one that has not.
pub const ALL_FILES_GIVEN: &str = "given";
pub const ALL_FILES_NOT_GIVEN: &str = "not-given";

/// The calls an action or an event asks for, and a page to open in the browser.
#[derive(Debug, Default, PartialEq)]
pub struct Effects {
    pub calls: Vec<AccountCall>,
    pub open: Option<String>,
}

impl Effects {
    fn call(call: AccountCall) -> Self {
        Self { calls: vec![call], open: None }
    }

    fn none() -> Self {
        Self::default()
    }
}

/// `io.github.kartas39.K1Drive.Account`'s properties.
#[derive(Debug, Clone, PartialEq)]
pub struct AccountProperties {
    /// `Service`: OneDrive from a daemon that does not say, or says a service this build does
    /// not know.
    pub service: CloudService,
    pub label: String,
    /// The app registration it signs in with.
    pub registration: AppRegistration,
    /// `AppRegistrationChanges`: how many changes of the app registration went through since the
    /// daemon started.
    pub registration_changes: u64,
    pub mode: String,
    pub state: String,
    pub last_error: String,
    pub read_only_wanted: bool,
    pub unsent_before_read_only: u64,
    /// `AllFilesConsent`: `not-needed`, `not-given`, `given`, or empty while not known.
    pub all_files_consent: String,
    pub display_name: String,
    pub email: String,
    pub quota_used: u64,
    pub quota_total: u64,
    /// `QuotaState`: `unlimited` for a drive with no storage limit, which has no total.
    pub quota_state: String,
    /// `QuotaInRecycleBin` and `QuotaInOtherServices`: what of `quota_used` the recycle bin and
    /// the account's other services take.
    pub quota_in_recycle_bin: u64,
    pub quota_in_other_services: u64,
}

impl AccountProperties {
    /// The quota as last told.
    pub fn quota_reading(&self) -> QuotaReading {
        QuotaReading { used: self.quota_used, total: self.quota_total, in_recycle_bin: self.quota_in_recycle_bin, in_other_services: self.quota_in_other_services }
    }
}

impl Default for AccountProperties {
    fn default() -> Self {
        Self {
            service: CloudService::default(),
            label: String::new(),
            registration: AppRegistration::default(),
            registration_changes: 0,
            mode: READ_ONLY.to_owned(),
            state: "signed-out".to_owned(),
            last_error: String::new(),
            read_only_wanted: false,
            unsent_before_read_only: 0,
            all_files_consent: String::new(),
            display_name: String::new(),
            email: String::new(),
            quota_used: 0,
            quota_total: 0,
            quota_state: String::new(),
            quota_in_recycle_bin: 0,
            quota_in_other_services: 0,
        }
    }
}

/// `io.github.kartas39.K1Drive.Folder`'s properties the window reads.
#[derive(Debug, Clone, PartialEq)]
pub struct FolderProperties {
    pub path: String,
    pub state: String,
    pub source: String,
    /// `Overall`, as the daemon decided it: `None` for a spelling this build does not know.
    pub overall_state: Option<State>,
    pub overall_reason: Option<Reason>,
    /// `SyncReason`: what the sync is doing when nothing needs the person; `None` while the
    /// folder does not run.
    pub sync_reason: Option<Reason>,
    pub trouble: String,
    pub items_listed: u64,
    pub skipped_count: u64,
    pub local_bytes: u64,
    pub last_checked: i64,
    pub pinned_count: u32,
    pub pinned_bytes: u64,
    pub paused: bool,
    pub paused_until: i64,
    pub ignore_patterns: Vec<String>,
    pub held_back: String,
    pub writable: bool,
    pub live_changes: String,
    pub thumbnails: bool,
    pub free_space_reserve: u64,
    /// `SharedFolders`: the folders shared with the account, at their shortcuts' places.
    pub shared_folders: Vec<SharedFolder>,
}

impl Default for FolderProperties {
    fn default() -> Self {
        Self {
            path: String::new(),
            state: "none".to_owned(),
            source: String::new(),
            overall_state: None,
            overall_reason: None,
            sync_reason: None,
            trouble: String::new(),
            items_listed: 0,
            skipped_count: 0,
            local_bytes: 0,
            last_checked: 0,
            pinned_count: 0,
            pinned_bytes: 0,
            paused: false,
            paused_until: 0,
            ignore_patterns: Vec::new(),
            held_back: String::new(),
            writable: true,
            live_changes: "off".to_owned(),
            thumbnails: true,
            free_space_reserve: 10,
            shared_folders: Vec::new(),
        }
    }
}

/// `io.github.kartas39.K1Drive.Transfers`' properties.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TransfersProperties {
    pub downloads: Vec<Transfer>,
    pub uploads: Vec<Transfer>,
    pub download_speed: u64,
    pub upload_speed: u64,
    pub active_downloads: u32,
    pub active_uploads: u32,
    pub thumbnail_downloads: u32,
    pub pool_in_use: u32,
    pub pool_size: u32,
    pub pool_ceiling: u32,
    pub large_files: u32,
    pub large_streams: u32,
    pub large_stream_limit: u32,
    pub retry_after: u32,
    pub retry_after_refusal: String,
    pub download_left_count: u32,
    pub download_left_bytes: u64,
    pub download_done_bytes: u64,
    pub download_time_left: u32,
    pub upload_left_count: u32,
    pub upload_left_bytes: u64,
    pub upload_done_bytes: u64,
    pub upload_time_left: u32,
}

/// `io.github.kartas39.K1Drive.UploadQueue`'s properties.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct UploadQueueProperties {
    pub pending_count: u32,
    pub pending_bytes: u64,
    pub blocked_count: u32,
    /// Of those, by shared folder, the removals that wait for the person's answer.
    pub removals_to_confirm: Vec<RemovalsToConfirm>,
    pub quota_full: bool,
    pub space_waiting_count: u32,
    pub space_waiting_bytes: u64,
    pub too_big_count: u32,
}

impl UploadQueueProperties {
    /// The removals that wait for the person's answer, in every shared folder.
    pub fn removal_count(&self) -> u32 {
        self.removals_to_confirm.iter().fold(0, |sum, removals| sum.saturating_add(removals.count))
    }

    /// The changes that can't upload until the user does something else than answer.
    pub fn cant_upload_count(&self) -> u32 {
        self.blocked_count.saturating_sub(self.removal_count())
    }
}

/// `io.github.kartas39.K1Drive.LocalScan`'s properties.
#[derive(Debug, Clone, PartialEq)]
pub struct LocalScanProperties {
    pub state: String,
    pub reason: String,
    pub started: i64,
}

impl Default for LocalScanProperties {
    fn default() -> Self {
        Self { state: "none".to_owned(), reason: String::new(), started: 0 }
    }
}

/// An item OneDrive has that the folder cannot show, and why, as Issues lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedRow {
    pub path: String,
    pub why: String,
}

/// What is kept back from OneDrive: the summary by reason, and the files of the reasons opened.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NotUploaded {
    pub summary: Vec<KeptBackReason>,
    /// The summary has been read since the service came.
    pub known: bool,
    /// The bytes of what can't upload: the reasons one action fixes, and those each file needs
    /// something for.
    pub blocked_bytes: u64,
    /// The files of each reason opened, and of the removals that wait for an answer, at most [`PER_FILE_CAP`](crate::account_connection::PER_FILE_CAP).
    pub files: HashMap<String, KeptBackFiles>,
    /// The reasons whose files are shown.
    pub shown: HashSet<String>,
    /// When the summary was last asked for.
    last: Option<Instant>,
    /// A read asked for within a second of the last: made once the second is over.
    soon: bool,
}

/// What the daemon last said of one account, and the calls to it under way.
#[derive(Debug, Clone, PartialEq)]
pub struct AccountRecord {
    pub path: OwnedObjectPath,
    /// The last element of the path.
    pub id: String,

    /// `Account`'s properties, and whether its `GetAll` answered.
    pub account: AccountProperties,
    pub account_available: bool,
    /// The page of a sign-in under way (Sign In Again, two-way sync's, or a change of app
    /// registration's).
    pub sign_in_url: String,
    /// Sign In Again was asked and has not answered yet: asked again, it would be refused.
    beginning_sign_in: bool,
    /// The mode a switch was asked for, while it is under way.
    pub switching_to: String,
    /// The number of the last mode switch: an answer to an older one is dropped.
    mode_call: u64,
    /// A change of app registration is under way: asked for, or waiting for its sign-in.
    changing_registration: bool,
    /// `AppRegistrationChanges` when the change under way was asked for.
    registration_changes_before: u64,
    /// What the last change asked for, until a change goes through: what the dialog that changes
    /// it opens with.
    tried_registration: Option<AppRegistration>,
    /// The number of the last change of app registration: an answer to an older one is dropped.
    registration_call: u64,
    /// The consent to reach all files is under way: asked for, or waiting for its sign-in.
    asking_all_files: bool,
    /// The number of the last consent asked for: an answer to an older one is dropped.
    consent_call: u64,
    /// What the last call to `Account` could not do.
    pub account_error: String,

    pub folder: FolderProperties,
    pub transfers: TransfersProperties,
    pub queue: UploadQueueProperties,
    pub conflict_count: u32,
    pub scan: LocalScanProperties,
    /// Every interface of the folder answered the last round of `GetAll`.
    pub sync_available: bool,
    /// How many times the service left: a new count is a new service, which gives the ids of
    /// transfers anew.
    pub service_departures: u64,
    round: u64,
    /// What the last call to the folder could not do.
    pub sync_error: String,

    /// History: the events, newest first, at most [`ACTIVITY_ROWS`].
    pub activity: Vec<Event>,
    activity_loads: u32,
    live_during_load: Vec<Event>,
    /// Kept Both Versions: newest first, each copy once, at most [`CONFLICTS_SHOWN`]; and how
    /// many there are.
    pub conflicts: Vec<Conflict>,
    pub conflicts_total: usize,
    /// Can't Be Shown in the Folder, as last read.
    pub skipped: Vec<SkippedRow>,
    pub not_uploaded: NotUploaded,
    pub freeing_up: bool,
    /// The folder the last Free Up Space of all was asked for.
    freed_folder: String,
    pub free_up_result: String,
    /// How many items wait to be sent, read for the question and for the card of a
    /// folder that stopped.
    pub unsent: HashMap<UnsentPurpose, u64>,
    /// The reads of `UnsentCount` under way, one at a time for each purpose, and whether
    /// another is due once it answers: so that the last answer is the newest, and a queue
    /// that moves fast asks no more than one read at a time.
    unsent_reads: HashMap<UnsentPurpose, bool>,
    pub history: SpeedHistory,
    /// The Space page: the directory shown and what was read of it.
    pub space: SpacePage,
}

impl AccountRecord {
    /// The record of the account at `path`, with nothing read yet.
    pub fn new(path: OwnedObjectPath) -> Self {
        let id = path.as_str().rsplit('/').next().unwrap_or_default().to_owned();
        Self {
            path,
            id,
            account: AccountProperties::default(),
            account_available: false,
            sign_in_url: String::new(),
            beginning_sign_in: false,
            switching_to: String::new(),
            mode_call: 0,
            changing_registration: false,
            registration_changes_before: 0,
            tried_registration: None,
            registration_call: 0,
            asking_all_files: false,
            consent_call: 0,
            account_error: String::new(),
            folder: FolderProperties::default(),
            transfers: TransfersProperties::default(),
            queue: UploadQueueProperties::default(),
            conflict_count: 0,
            scan: LocalScanProperties::default(),
            sync_available: false,
            service_departures: 0,
            round: 0,
            sync_error: String::new(),
            activity: Vec::new(),
            activity_loads: 0,
            live_during_load: Vec::new(),
            conflicts: Vec::new(),
            conflicts_total: 0,
            skipped: Vec::new(),
            not_uploaded: NotUploaded::default(),
            freeing_up: false,
            freed_folder: String::new(),
            free_up_result: String::new(),
            unsent: HashMap::new(),
            unsent_reads: HashMap::new(),
            history: SpeedHistory::default(),
            space: SpacePage::default(),
        }
    }

    /// The account's name: its label, or its id until it has one.
    pub fn label(&self) -> &str {
        if self.account.label.is_empty() {
            &self.id
        } else {
            &self.account.label
        }
    }

    /// The account's name with its service's: "Google Drive — label", as the sidebar, the
    /// pages, the tray and the places name it.
    pub fn title(&self) -> String {
        format!("{} — {}", self.account.service.name(), self.label())
    }

    /// The drive a shared folder's items are in, at its `path` here: "Ann's OneDrive", or "the
    /// owner's OneDrive" until the owner's name is read.
    pub fn owners_drive(&self, path: &str) -> String {
        let owner = self.folder.shared_folders.iter().find(|shared| shared.path == path).map_or("", |shared| shared.owner.as_str());
        format!("{}'s {}", if owner.is_empty() { "the owner" } else { owner }, self.account.service.name())
    }

    /// Both the account and its folder answered.
    pub fn available(&self) -> bool {
        self.account_available && self.sync_available
    }

    /// A switch to two-way sync waits for the user in the browser.
    pub fn mode_sign_in_pending(&self) -> bool {
        self.switching_to == READ_WRITE && !self.sign_in_url.is_empty()
    }

    /// A change of app registration waits for the user in the browser: until the account has
    /// another registration, LastError says why not, the account is signed out, or it is given
    /// up. The account's state does not change while it waits.
    pub fn registration_sign_in_pending(&self) -> bool {
        self.changing_registration && !self.sign_in_url.is_empty()
    }

    /// The sign-in of the account the window asked for, while it waits for the user in the
    /// browser: only the window's own has its page. One that `k1drivectl` asked for waits there
    /// too, and the window shows it only as the account's state.
    pub fn browser_sign_in(&self) -> Option<BrowserSignIn> {
        if self.sign_in_url.is_empty() {
            None
        } else if self.mode_sign_in_pending() {
            Some(BrowserSignIn::TwoWay)
        } else if self.registration_sign_in_pending() {
            Some(BrowserSignIn::Registration)
        } else if self.all_files_sign_in_pending() {
            Some(BrowserSignIn::AllFiles)
        } else {
            Some(BrowserSignIn::Again)
        }
    }

    /// A change of app registration was asked for and has not ended: its answer is on its way,
    /// or its sign-in waits. Account Settings starts no other sign-in of the account meanwhile.
    pub fn changing_registration(&self) -> bool {
        self.changing_registration
    }

    /// The change under way is to an app registration of the user's own.
    pub fn changing_to_own_registration(&self) -> bool {
        self.changing_registration && self.tried_registration.as_ref().is_some_and(|tried| !tried.client_id.is_empty())
    }

    /// The consent to reach all files waits for the user in the browser: until `AllFilesConsent`
    /// says it is given, LastError says why not, the account is signed out, or it is given up.
    pub fn all_files_sign_in_pending(&self) -> bool {
        self.asking_all_files && !self.sign_in_url.is_empty()
    }

    /// The consent to reach all files was asked for and has not ended: its answer is on its way,
    /// or its sign-in waits. Account Settings starts no other sign-in of the account meanwhile.
    pub fn asking_all_files(&self) -> bool {
        self.asking_all_files
    }

    /// What the dialog that changes the app registration opens with: what the last change asked
    /// for, until a change goes through; the registration the account has otherwise.
    pub fn registration_to_edit(&self) -> &AppRegistration {
        self.tried_registration.as_ref().unwrap_or(&self.account.registration)
    }

    /// Reads everything again: at the start, when the service came, and for Try Again.
    pub fn fetch(&mut self) -> Effects {
        self.round += 1;
        Effects {
            calls: vec![AccountCall::FetchAccount { then_mode_call: None }, AccountCall::FetchSync { round: self.round }],
            open: None,
        }
    }

    /// The daemon left the bus: nothing it said moves any more, and a sign-in, a mode switch, a
    /// change of app registration or the consent to reach all files under way is gone with it. One the window asked for, asked
    /// or waiting in the browser, is said on the account's error line, to be asked again once
    /// the service runs.
    pub fn service_gone(&mut self) {
        let stopped = if self.beginning_sign_in || self.browser_sign_in() == Some(BrowserSignIn::Again) {
            Some("The sign-in stopped: the K1Drive service stopped. Sign in again.")
        } else if self.switching_to == READ_WRITE {
            Some("The switch to two-way sync stopped: the K1Drive service stopped. Turn it on again.")
        } else if self.changing_registration {
            Some("The app registration was not changed: the K1Drive service stopped. Change it again.")
        } else if self.asking_all_files {
            Some("Access to files shared with you was not allowed: the K1Drive service stopped. Allow it again.")
        } else {
            None
        };
        if let Some(stopped) = stopped {
            self.account_error = stopped.to_owned();
        }
        self.beginning_sign_in = false;
        self.account_available = false;
        self.mode_call += 1;
        self.end_mode_switch();
        self.registration_call += 1;
        self.end_registration_change();
        self.consent_call += 1;
        self.end_all_files_consent();
        self.sign_in_url.clear();
        self.sync_available = false;
        self.service_departures += 1;
        self.transfers.downloads.clear();
        self.transfers.uploads.clear();
        let pool_size = self.transfers.pool_size;
        let pool_ceiling = self.transfers.pool_ceiling;
        let large_stream_limit = self.transfers.large_stream_limit;
        self.transfers = TransfersProperties { pool_size, pool_ceiling, large_stream_limit, ..TransfersProperties::default() };
        self.not_uploaded.known = false;
    }

    fn end_mode_switch(&mut self) {
        if self.switching_to.is_empty() {
            return;
        }
        if self.mode_sign_in_pending() {
            self.sign_in_url.clear();
        }
        self.switching_to.clear();
    }

    fn end_registration_change(&mut self) {
        if !self.changing_registration {
            return;
        }
        if self.registration_sign_in_pending() {
            self.sign_in_url.clear();
        }
        self.changing_registration = false;
    }

    fn end_all_files_consent(&mut self) {
        if !self.asking_all_files {
            return;
        }
        if self.all_files_sign_in_pending() {
            self.sign_in_url.clear();
        }
        self.asking_all_files = false;
    }

    /// The daemon gave up a sign-in still waiting for its browser for another one of the account.
    fn end_sign_ins(&mut self) {
        if self.mode_sign_in_pending() {
            self.mode_call += 1;
            self.end_mode_switch();
        }
        self.registration_call += 1;
        self.end_registration_change();
        self.consent_call += 1;
        self.end_all_files_consent();
    }

    /// Takes one event of the account.
    pub fn apply(&mut self, event: AccountEvent) -> Effects {
        match event {
            AccountEvent::AccountFetched { then_mode_call, properties } => match properties {
                Err(_) => {
                    self.account_available = false;
                    Effects::none()
                }
                Ok(properties) => {
                    self.apply_account(&properties);
                    self.account_available = true;
                    if then_mode_call.is_some_and(|call| call == self.mode_call) && !self.mode_sign_in_pending() {
                        self.end_mode_switch();
                    }
                    Effects::none()
                }
            },
            AccountEvent::SyncFetched { round, interfaces } => {
                let mut effects = Effects::none();
                let mut failed = false;
                for (interface, properties) in &interfaces {
                    match properties {
                        Some(properties) => effects.calls.extend(self.apply_sync(interface, properties).calls),
                        None => failed = true,
                    }
                }
                if round != self.round {
                    return effects;
                }
                if failed {
                    // What the interfaces read did ask for still goes: an activity reload counted
                    // and never sent would hold back every later event.
                    self.sync_available = false;
                    return effects;
                }
                self.sync_available = true;
                // Once: a new folder read here has loaded them already, and each load counted is
                // one sent.
                if effects.calls.contains(&AccountCall::Recent) {
                    return effects;
                }
                Effects { calls: self.load_lists(), open: None }
            }
            AccountEvent::Changed { interface, properties, invalidated } => {
                if interface == k1drive_dbus::ACCOUNT_INTERFACE_NAME {
                    self.apply_account(&properties);
                    if invalidated {
                        return Effects::call(AccountCall::FetchAccount { then_mode_call: None });
                    }
                    Effects::none()
                } else if SYNC_INTERFACES.contains(&interface.as_str()) {
                    let mut effects = self.apply_sync(&interface, &properties);
                    if invalidated {
                        self.round += 1;
                        effects.calls.push(AccountCall::FetchSync { round: self.round });
                    }
                    effects
                } else {
                    Effects::none()
                }
            }
            // Plasma's jobs alone hear of it (`App::track_jobs`).
            AccountEvent::TransferEnded(_) => Effects::none(),
            AccountEvent::ActivityAdded(event) => {
                // The daemon stores an event before it signals it: a Recent() answer on its way
                // may hold this one already.
                if !self.activity.contains(&event) {
                    self.activity.insert(0, event.clone());
                    self.activity.truncate(ACTIVITY_ROWS as usize);
                }
                if self.activity_loads > 0 {
                    self.live_during_load.push(event);
                }
                Effects::none()
            }
            AccountEvent::AccountCallDone(answer) => {
                if let Err(error) = answer {
                    self.account_error = error;
                }
                Effects::none()
            }
            // The answer of a service that has left since: its sign-in went with it, and is said.
            AccountEvent::SignInUrl(_) if !self.account_available => {
                self.beginning_sign_in = false;
                Effects::none()
            }
            AccountEvent::SignInUrl(answer) => match answer {
                Ok(url) => {
                    self.beginning_sign_in = false;
                    self.end_sign_ins();
                    self.sign_in_url = url.clone();
                    Effects { calls: Vec::new(), open: Some(url) }
                }
                Err(error) => {
                    self.beginning_sign_in = false;
                    self.account_error = error;
                    Effects::none()
                }
            },
            AccountEvent::ModeSet { call, mode, answer } => {
                if call != self.mode_call {
                    // Given up, or another switch asked for since.
                    return Effects::none();
                }
                match answer {
                    Err(error) => {
                        self.end_mode_switch();
                        self.account_error = mode_refusal_text(&mode, &error, self.account.service);
                        Effects::none()
                    }
                    Ok(url) => {
                        let open = (!url.is_empty()).then(|| {
                            self.sign_in_url = url.clone();
                            url
                        });
                        // What SetMode left is read again now, rather than waiting for its
                        // PropertiesChanged.
                        Effects { calls: vec![AccountCall::FetchAccount { then_mode_call: Some(call) }], open }
                    }
                }
            }
            AccountEvent::AppRegistrationSet { call, answer } => {
                if call != self.registration_call {
                    // Given up, or another change asked for since.
                    return Effects::none();
                }
                match answer {
                    Err(error) => {
                        self.end_registration_change();
                        self.account_error = format!("The app registration was not changed: {error}");
                        Effects::none()
                    }
                    Ok(url) if url.is_empty() => {
                        // The registration the account has already.
                        self.tried_registration = None;
                        self.end_registration_change();
                        Effects::none()
                    }
                    // LastError, which SetAppRegistration cleared, read again now.
                    Ok(url) => {
                        self.sign_in_url = url.clone();
                        Effects { calls: vec![AccountCall::FetchAccount { then_mode_call: None }], open: Some(url) }
                    }
                }
            }
            AccountEvent::AllFilesConsentBegun { call, answer } => {
                if call != self.consent_call {
                    // Given up, or another sign-in asked for since.
                    return Effects::none();
                }
                match answer {
                    Err(error) => {
                        self.end_all_files_consent();
                        self.account_error = format!("Access to all files was not asked for: {error}");
                        Effects::none()
                    }
                    // Given already, or not needed: read again, to show which.
                    Ok(url) if url.is_empty() => {
                        self.end_all_files_consent();
                        Effects::call(AccountCall::FetchAccount { then_mode_call: None })
                    }
                    // LastError, which BeginAllFilesConsent cleared, read again now.
                    Ok(url) => {
                        self.sign_in_url = url.clone();
                        Effects { calls: vec![AccountCall::FetchAccount { then_mode_call: None }], open: Some(url) }
                    }
                }
            }
            AccountEvent::SyncCallDone(answer) => {
                if let Err(error) = answer {
                    self.sync_error = error;
                }
                Effects::none()
            }
            // What the window says of the answer is the App's (`App::folder_registered`), where the
            // folder was picked or typed: it never comes here.
            AccountEvent::FolderRegistered { .. } => Effects::none(),
            AccountEvent::Unregistered { register, answer } => match answer {
                Err(error) => {
                    self.sync_error = error;
                    Effects::none()
                }
                Ok(()) => self.register(register),
            },
            AccountEvent::Skipped(answer) => {
                match answer {
                    Ok(items) => {
                        self.skipped =
                            items.iter().map(|item| SkippedRow { path: item.path.clone(), why: skip_reason::why(item) }).collect();
                    }
                    Err(error) => self.sync_error = error,
                }
                Effects::none()
            }
            // A count that could not be read leaves what was said: never "nothing waits"
            // for what is not known.
            AccountEvent::UnsentCount(purpose, count) => {
                if let Some(count) = count {
                    self.unsent.insert(purpose, count);
                }
                match self.unsent_reads.remove(&purpose) {
                    Some(true) => self.read_unsent_again(purpose),
                    _ => Effects::none(),
                }
            }
            AccountEvent::Recent(answer) => {
                self.activity_loads = self.activity_loads.saturating_sub(1);
                // A daemon without Recent leaves the list as it is.
                if let Ok(mut events) = answer {
                    for live in &self.live_during_load {
                        if !events.contains(live) {
                            events.push(live.clone());
                        }
                    }
                    events.sort_by(|a, b| b.at.cmp(&a.at));
                    events.truncate(ACTIVITY_ROWS as usize);
                    self.activity = events;
                }
                if self.activity_loads == 0 {
                    self.live_during_load.clear();
                }
                Effects::none()
            }
            AccountEvent::Conflicts(answer) => {
                if let Ok(conflicts) = answer {
                    self.set_conflicts(conflicts);
                }
                Effects::none()
            }
            // Read again either way: the next conflict takes the place of one dismissed, and
            // one that could not be dismissed comes back.
            AccountEvent::Dismissed(answer) => {
                if let Err(error) = answer {
                    self.sync_error = error;
                }
                Effects::call(AccountCall::Conflicts)
            }
            AccountEvent::FreedUp(answer) => {
                self.freeing_up = false;
                self.free_up_result = match &answer {
                    Err(error) => format!("Could not free up space: {error}"),
                    Ok(freed) if freed.files == 0 => "Nothing was freed up.".to_owned(),
                    Ok(freed) if freed.files == 1 => format!("Freed 1 file ({}).", data_size::text(freed.bytes)),
                    Ok(freed) => format!("Freed {} files ({}).", freed.files, data_size::text(freed.bytes)),
                };
                // The Space page, once it read something, says it too and reads it again: not for
                // a folder the account had before.
                if self.space.layout.is_none() || self.freed_folder != self.folder.path {
                    return Effects::none();
                }
                let answer = answer.map(|freed| Freed { files: freed.files, bytes: freed.bytes, pinned: 0 });
                self.space.freed_up(&self.freed_folder, answer, &self.folder.path).map_or_else(Effects::none, Effects::call)
            }
            AccountEvent::NotUploadedSummary(answer) => {
                // Refused for a folder not connected to OneDrive: nothing is shown as kept back.
                if let Ok(summary) = answer {
                    let reasons: HashSet<&str> = summary.iter().map(|row| row.reason.as_str()).collect();
                    self.not_uploaded.files.retain(|reason, _| reasons.contains(reason.as_str()));
                    self.not_uploaded.blocked_bytes = summary
                        .iter()
                        .filter(|row| matches!(Group::parse(&row.group), Some(Group::OneAction | Group::PerFile)))
                        .map(|row| row.bytes)
                        .sum();
                    self.not_uploaded.summary = summary;
                    self.not_uploaded.known = true;
                }
                Effects::none()
            }
            AccountEvent::NotUploadedFiles(reason, answer) => {
                if let Ok(files) = answer {
                    self.not_uploaded.files.insert(reason, files);
                }
                Effects::none()
            }
            AccountEvent::SpaceRead { read, answer } => {
                let next = self.space.answered(read, answer, &self.folder.path, &self.folder.shared_folders, self.account.quota_reading(), self.account.service);
                next.map_or_else(Effects::none, Effects::call)
            }
            AccountEvent::ItemMenuRead { number, answer } => {
                self.space.menu_answered(number, answer);
                Effects::none()
            }
            AccountEvent::AlwaysKeepSet { path, keep, answer } => {
                self.space.always_keep_set(&path, keep, answer, &self.folder.path);
                Effects::none()
            }
            AccountEvent::ItemFreedUp { path, answer } => {
                self.space.freed_up(&path, answer, &self.folder.path).map_or_else(Effects::none, Effects::call)
            }
            AccountEvent::WebUrl(answer) => match answer {
                Ok(url) => Effects { calls: Vec::new(), open: Some(url) },
                Err(error) => {
                    self.sync_error = error;
                    Effects::none()
                }
            },
        }
    }

    fn apply_account(&mut self, properties: &Properties) {
        let previous_state = self.account.state.clone();
        let account = &mut self.account;
        if let Some(word) = get::<String>(properties, "Service") {
            account.service = CloudService::from_word(&word).unwrap_or_default();
        }
        take(properties, "Label", &mut account.label);
        take(properties, "ClientId", &mut account.registration.client_id);
        take(properties, "Tenant", &mut account.registration.tenant);
        take(properties, "AppRegistrationChanges", &mut account.registration_changes);
        take(properties, "Mode", &mut account.mode);
        take(properties, "State", &mut account.state);
        take(properties, "LastError", &mut account.last_error);
        take(properties, "DisplayName", &mut account.display_name);
        take(properties, "Email", &mut account.email);
        take(properties, "QuotaUsed", &mut account.quota_used);
        take(properties, "QuotaTotal", &mut account.quota_total);
        take(properties, "QuotaState", &mut account.quota_state);
        take(properties, "QuotaInRecycleBin", &mut account.quota_in_recycle_bin);
        take(properties, "QuotaInOtherServices", &mut account.quota_in_other_services);
        take(properties, "ReadOnlyWanted", &mut account.read_only_wanted);
        take(properties, "UnsentBeforeReadOnly", &mut account.unsent_before_read_only);
        take(properties, "AllFilesConsent", &mut account.all_files_consent);
        if previous_state == SIGNING_IN && self.account.state != SIGNING_IN && !self.sign_in_url.is_empty() {
            self.sign_in_url.clear();
        }
        // A switch to two-way ends as the command line's does: granted, or LastError saying
        // why not, or no longer signed in.
        if self.mode_sign_in_pending() {
            let refused = has(properties, "LastError") && !self.account.last_error.is_empty();
            if self.account.mode == READ_WRITE || refused || self.account.state != SIGNED_IN {
                self.mode_call += 1;
                self.end_mode_switch();
            }
        }
        // A change of app registration ends as the command line's does: AppRegistrationChanges
        // risen — not the registration, which a Google Drive account's sign-in again with another
        // secret keeps —, or LastError saying why not (SetAppRegistration cleared it before it
        // answered). A sign-out gives it up too; a signed-out account's change keeps waiting.
        if self.registration_sign_in_pending() {
            let refused = has(properties, "LastError") && !self.account.last_error.is_empty();
            let changed = self.account.registration_changes > self.registration_changes_before;
            let signed_out = previous_state == SIGNED_IN && self.account.state != SIGNED_IN;
            if changed || refused || signed_out {
                if changed {
                    self.tried_registration = None;
                }
                self.registration_call += 1;
                self.end_registration_change();
            }
        }
        // The consent to reach all files ends as the command line's does: given, or LastError
        // saying why not (BeginAllFilesConsent cleared it before it answered), or no longer
        // signed in.
        if self.all_files_sign_in_pending() {
            let refused = has(properties, "LastError") && !self.account.last_error.is_empty();
            if self.account.all_files_consent == ALL_FILES_GIVEN || refused || self.account.state != SIGNED_IN {
                self.consent_call += 1;
                self.end_all_files_consent();
            }
        }
    }

    fn apply_sync(&mut self, interface: &str, properties: &Properties) -> Effects {
        let previous_root = self.folder.path.clone();
        let previous_conflicts = self.conflict_count;
        match interface {
            k1drive_dbus::FOLDER_INTERFACE_NAME => {
                let folder = &mut self.folder;
                take(properties, "Path", &mut folder.path);
                take(properties, "State", &mut folder.state);
                take(properties, "Source", &mut folder.source);
                let mut overall: Option<k1drive_dbus::overall::Overall> = None;
                if let Some(value) = properties.get("Overall").and_then(|value| value.try_clone().ok()) {
                    overall = k1drive_dbus::overall::Overall::try_from(value).ok();
                }
                if let Some(overall) = overall {
                    folder.overall_state = State::parse(&overall.state);
                    folder.overall_reason = Reason::parse(&overall.reason);
                }
                if let Some(sync_reason) = get::<String>(properties, "SyncReason") {
                    folder.sync_reason = Reason::parse(&sync_reason);
                }
                take(properties, "Trouble", &mut folder.trouble);
                take(properties, "ItemsListed", &mut folder.items_listed);
                take(properties, "SkippedCount", &mut folder.skipped_count);
                take(properties, "LocalBytes", &mut folder.local_bytes);
                take(properties, "LastChecked", &mut folder.last_checked);
                take(properties, "PinnedCount", &mut folder.pinned_count);
                take(properties, "PinnedBytes", &mut folder.pinned_bytes);
                take(properties, "Paused", &mut folder.paused);
                take(properties, "PausedUntil", &mut folder.paused_until);
                take(properties, "IgnorePatterns", &mut folder.ignore_patterns);
                take(properties, "HeldBack", &mut folder.held_back);
                take(properties, "Writable", &mut folder.writable);
                take(properties, "LiveChanges", &mut folder.live_changes);
                take(properties, "Thumbnails", &mut folder.thumbnails);
                take(properties, "SharedFolders", &mut folder.shared_folders);
                let mut reserve = folder.free_space_reserve;
                take(properties, "FreeSpaceReserve", &mut reserve);
                folder.free_space_reserve = reserve.min(FREE_SPACE_RESERVE_LIMIT);
            }
            k1drive_dbus::TRANSFERS_INTERFACE_NAME => {
                let transfers = &mut self.transfers;
                if let Some(downloads) = get(properties, "Downloads") {
                    in_seen_order(&mut transfers.downloads, downloads);
                }
                if let Some(uploads) = get(properties, "Uploads") {
                    in_seen_order(&mut transfers.uploads, uploads);
                }
                take(properties, "DownloadSpeed", &mut transfers.download_speed);
                take(properties, "UploadSpeed", &mut transfers.upload_speed);
                take(properties, "ActiveDownloads", &mut transfers.active_downloads);
                take(properties, "ActiveUploads", &mut transfers.active_uploads);
                take(properties, "ThumbnailDownloads", &mut transfers.thumbnail_downloads);
                take(properties, "PoolInUse", &mut transfers.pool_in_use);
                take(properties, "PoolSize", &mut transfers.pool_size);
                take(properties, "PoolCeiling", &mut transfers.pool_ceiling);
                take(properties, "LargeFiles", &mut transfers.large_files);
                take(properties, "LargeStreams", &mut transfers.large_streams);
                take(properties, "LargeStreamLimit", &mut transfers.large_stream_limit);
                take(properties, "RetryAfter", &mut transfers.retry_after);
                take(properties, "RetryAfterRefusal", &mut transfers.retry_after_refusal);
                take(properties, "DownloadLeftCount", &mut transfers.download_left_count);
                take(properties, "DownloadLeftBytes", &mut transfers.download_left_bytes);
                take(properties, "DownloadDoneBytes", &mut transfers.download_done_bytes);
                take(properties, "DownloadTimeLeft", &mut transfers.download_time_left);
                take(properties, "UploadLeftCount", &mut transfers.upload_left_count);
                take(properties, "UploadLeftBytes", &mut transfers.upload_left_bytes);
                take(properties, "UploadDoneBytes", &mut transfers.upload_done_bytes);
                take(properties, "UploadTimeLeft", &mut transfers.upload_time_left);
            }
            k1drive_dbus::UPLOAD_QUEUE_INTERFACE_NAME => {
                let queue = &mut self.queue;
                take(properties, "PendingCount", &mut queue.pending_count);
                take(properties, "PendingBytes", &mut queue.pending_bytes);
                take(properties, "BlockedCount", &mut queue.blocked_count);
                take(properties, "RemovalsToConfirm", &mut queue.removals_to_confirm);
                take(properties, "QuotaFull", &mut queue.quota_full);
                take(properties, "QuotaWaitingCount", &mut queue.space_waiting_count);
                take(properties, "QuotaWaitingBytes", &mut queue.space_waiting_bytes);
                take(properties, "TooBigCount", &mut queue.too_big_count);
            }
            k1drive_dbus::CONFLICTS_INTERFACE_NAME => take(properties, "Count", &mut self.conflict_count),
            k1drive_dbus::LOCAL_SCAN_INTERFACE_NAME => {
                take(properties, "State", &mut self.scan.state);
                take(properties, "Reason", &mut self.scan.reason);
                take(properties, "Started", &mut self.scan.started);
            }
            _ => {}
        }
        // Registered or forgotten: what a call could not do was about the folder before, and so
        // is what the Space page read.
        if self.folder.path != previous_root {
            self.sync_error.clear();
            self.space.forget_folder();
        }
        // GetAll's own answer loads the lists; a change on the way loads them again.
        if !self.sync_available {
            return Effects::none();
        }
        if self.folder.path != previous_root {
            Effects { calls: self.load_lists(), open: None }
        } else if self.conflict_count != previous_conflicts {
            Effects::call(AccountCall::Conflicts)
        } else {
            Effects::none()
        }
    }

    fn load_lists(&mut self) -> Vec<AccountCall> {
        self.activity_loads += 1;
        vec![AccountCall::Recent, AccountCall::Conflicts]
    }

    fn set_conflicts(&mut self, mut conflicts: Vec<Conflict>) {
        // Newest first, and each kept copy once.
        conflicts.sort_by(|a, b| b.at.cmp(&a.at));
        let mut seen = HashSet::new();
        conflicts.retain(|conflict| seen.insert(conflict.kept.clone()));
        self.conflicts_total = conflicts.len();
        conflicts.truncate(CONFLICTS_SHOWN);
        self.conflicts = conflicts;
    }

    /// Takes this second's speeds and counts into the charts; whether they moved.
    pub fn sample_history(&mut self) -> bool {
        let transfers = &self.transfers;
        self.history.sample([
            transfers.download_speed as f64,
            transfers.upload_speed as f64,
            f64::from(transfers.active_downloads),
            f64::from(transfers.active_uploads),
        ])
    }

    // The user's actions on the account.

    fn account_call(&mut self, call: AccountCall) -> Effects {
        self.account_error.clear();
        Effects::call(call)
    }

    pub fn set_label(&mut self, label: &str) -> Effects {
        self.account_call(AccountCall::SetLabel(label.trim().to_owned()))
    }

    /// Sign In Again: the page it answers with is opened. Once, until it answers.
    pub fn sign_in(&mut self) -> Effects {
        if self.beginning_sign_in {
            return Effects::none();
        }
        self.beginning_sign_in = true;
        self.account_call(AccountCall::BeginSignIn)
    }

    /// Cancel of the account's sign-in. One the window asked for, waiting in the browser, ends
    /// here at once, whatever the daemon answers; one asked for elsewhere ends as the daemon
    /// says.
    pub fn cancel_sign_in(&mut self) -> Effects {
        match self.browser_sign_in() {
            Some(BrowserSignIn::TwoWay) => self.cancel_mode_switch(),
            Some(BrowserSignIn::Registration) => self.cancel_registration_change(),
            Some(BrowserSignIn::AllFiles) => self.cancel_all_files_consent(),
            // Sign In Again's.
            Some(_) => {
                self.sign_in_url.clear();
                self.account_call(AccountCall::CancelSignIn)
            }
            None => self.account_call(AccountCall::CancelSignIn),
        }
    }

    pub fn sign_out(&mut self) -> Effects {
        self.account_call(AccountCall::SignOut)
    }

    pub fn refresh_account_info(&mut self) -> Effects {
        self.account_call(AccountCall::RefreshInfo)
    }

    /// Asks for `mode`; `force` switches to read-only at once, with changes unsent.
    pub fn set_mode(&mut self, mode: &str, force: bool) -> Effects {
        self.mode_call += 1;
        self.end_mode_switch();
        // Account Settings offers no switch while a change of app registration or the consent to
        // reach all files is under way: one sign-in at a time. One asked for anyway ends them
        // here, as they share the link.
        self.registration_call += 1;
        self.end_registration_change();
        self.consent_call += 1;
        self.end_all_files_consent();
        self.switching_to = mode.to_owned();
        self.account_call(AccountCall::SetMode { mode: mode.to_owned(), force, call: self.mode_call })
    }

    /// Cancel of a switch to two-way that waits in the browser.
    fn cancel_mode_switch(&mut self) -> Effects {
        if !self.mode_sign_in_pending() {
            return Effects::none();
        }
        self.mode_call += 1;
        self.end_mode_switch();
        self.account_call(AccountCall::CancelSignIn)
    }

    /// Changes the app registration to `to`, K1Drive's own when its client ID is empty, with
    /// its secret where the account's service has one: the page of the sign-in it answers is
    /// opened, and the change waits for it.
    pub fn set_app_registration(&mut self, to: &AppRegistration) -> Effects {
        self.registration_call += 1;
        self.end_registration_change();
        // Its sign-in takes the place of a switch to two-way's, whether that waits for its
        // browser or for SetMode's answer; a switch to read-only that waits for what is unsent is
        // no sign-in, and stays.
        if self.switching_to == READ_WRITE {
            self.mode_call += 1;
            self.end_mode_switch();
        }
        self.consent_call += 1;
        self.end_all_files_consent();
        let to = to.trimmed();
        self.changing_registration = true;
        self.registration_changes_before = self.account.registration_changes;
        // Kept to open the dialog with once more: without the secret, which is typed again.
        self.tried_registration = Some(AppRegistration { secret: String::new(), ..to.clone() });
        let call = self.registration_call;
        if app_registration::has_secret(self.account.service) {
            self.account_call(AccountCall::SetAppRegistrationWithSecret { registration: to, call })
        } else {
            self.account_call(AccountCall::SetAppRegistration { client_id: to.client_id, tenant: to.tenant, call })
        }
    }

    /// Asks for the consent to reach all files: the page of the sign-in it answers is opened, and
    /// the consent waits for it. Its sign-in takes the place of any other of the account, as a
    /// change of app registration's does.
    pub fn ask_all_files_consent(&mut self) -> Effects {
        self.consent_call += 1;
        self.end_all_files_consent();
        if self.switching_to == READ_WRITE {
            self.mode_call += 1;
            self.end_mode_switch();
        }
        self.registration_call += 1;
        self.end_registration_change();
        self.asking_all_files = true;
        self.account_call(AccountCall::BeginAllFilesConsent { call: self.consent_call })
    }

    /// Cancel of the consent to reach all files that waits in the browser.
    fn cancel_all_files_consent(&mut self) -> Effects {
        if !self.all_files_sign_in_pending() {
            return Effects::none();
        }
        self.consent_call += 1;
        self.end_all_files_consent();
        self.account_call(AccountCall::CancelSignIn)
    }

    /// Cancel of a change of app registration that waits in the browser.
    fn cancel_registration_change(&mut self) -> Effects {
        if !self.registration_sign_in_pending() {
            return Effects::none();
        }
        self.registration_call += 1;
        self.end_registration_change();
        self.account_call(AccountCall::CancelSignIn)
    }

    // The user's actions on the folder.

    fn sync_call(&mut self, call: AccountCall) -> Effects {
        self.sync_error.clear();
        Effects::call(call)
    }

    /// Registers `folder`: whether it can be the account's is the service's to say.
    pub fn register(&mut self, folder: String) -> Effects {
        self.sync_call(AccountCall::Register(folder))
    }

    /// Forgets the folder, then registers `folder` in its place.
    pub fn move_to(&mut self, folder: String) -> Effects {
        self.sync_call(AccountCall::Unregister { register: folder })
    }

    /// Reads how many items wait to be sent, for `purpose`; 0 until it answers.
    pub fn read_unsent(&mut self, purpose: UnsentPurpose) -> Effects {
        self.unsent.insert(purpose, 0);
        self.read_unsent_again(purpose)
    }

    /// Reads again how many items wait to be sent, for `purpose`, while what was read is
    /// shown: it stays until the answer. With a read under way, the next is asked once that
    /// one answers.
    pub fn read_unsent_again(&mut self, purpose: UnsentPurpose) -> Effects {
        match self.unsent_reads.get_mut(&purpose) {
            Some(again) => {
                *again = true;
                Effects::none()
            }
            None => {
                self.unsent_reads.insert(purpose, false);
                Effects::call(AccountCall::UnsentCount(purpose))
            }
        }
    }

    pub fn refresh(&mut self) -> Effects {
        self.sync_call(AccountCall::Refresh)
    }

    /// Reads Can't Be Shown in the Folder again; an error not seen yet stays.
    pub fn load_skipped(&mut self) -> Effects {
        Effects::call(AccountCall::Skipped)
    }

    /// Reads the directory the Space page shows anew.
    pub fn read_space(&mut self) -> Effects {
        if self.folder.path.is_empty() {
            return Effects::none();
        }
        Effects::call(self.space.read(&self.folder.path))
    }

    /// Reads it again after a change of the folder's files.
    pub fn follow_space_changes(&mut self) -> Effects {
        if self.folder.path.is_empty() {
            return Effects::none();
        }
        self.space.follow_changes(&self.folder.path).map_or_else(Effects::none, Effects::call)
    }

    /// Reads it again for the quota, told for the first time.
    pub fn take_first_quota_on_space(&mut self) -> Effects {
        if self.folder.path.is_empty() {
            return Effects::none();
        }
        self.space.take_first_quota(&self.folder.path).map_or_else(Effects::none, Effects::call)
    }

    /// Does `action` on the Space page.
    pub fn act_on_space(&mut self, action: SpaceAction) -> Effects {
        if self.folder.path.is_empty() {
            return Effects::none();
        }
        self.space.act(action, &self.folder.path).map_or_else(Effects::none, Effects::call)
    }

    pub fn open_on_web(&mut self) -> Effects {
        if self.folder.path.is_empty() {
            return Effects::none();
        }
        self.sync_call(AccountCall::WebUrl(self.folder.path.clone()))
    }

    pub fn unpin_all(&mut self) -> Effects {
        if self.folder.path.is_empty() {
            return Effects::none();
        }
        self.sync_call(AccountCall::UnpinAll(self.folder.path.clone()))
    }

    /// The conflict whose copy is `copy` leaves the list at once, so that it is dismissed once.
    pub fn dismiss_conflict(&mut self, copy: &str) -> Effects {
        let Some(index) = self.conflicts.iter().position(|conflict| conflict.kept == copy) else {
            return Effects::none();
        };
        self.conflicts.remove(index);
        self.conflicts_total -= 1;
        self.sync_call(AccountCall::Dismiss(copy.to_owned()))
    }

    /// Answers for what was removed here in the shared folder at `shared_folder`.
    pub fn answer_removals(&mut self, shared_folder: &str, answer: RemovalsAnswer) -> Effects {
        self.sync_call(AccountCall::AnswerRemovals { shared_folder: shared_folder.to_owned(), answer })
    }

    pub fn free_up_space(&mut self) -> Effects {
        if self.freeing_up {
            return Effects::none();
        }
        self.freeing_up = true;
        self.freed_folder = self.folder.path.clone();
        self.free_up_result.clear();
        Effects::call(AccountCall::FreeUpSpace)
    }

    pub fn clear_free_up_result(&mut self) {
        self.free_up_result.clear();
    }

    pub fn pause(&mut self, seconds: u32) -> Effects {
        self.sync_call(AccountCall::Pause(seconds))
    }

    pub fn resume(&mut self) -> Effects {
        self.sync_call(AccountCall::Resume)
    }

    pub fn sync_anyway(&mut self) -> Effects {
        self.sync_call(AccountCall::SyncAnyway)
    }

    pub fn set_thumbnails(&mut self, on: bool) -> Effects {
        self.sync_call(AccountCall::SetThumbnails(on))
    }

    pub fn set_free_space_reserve(&mut self, gigabytes: u64) -> Effects {
        self.sync_call(AccountCall::SetFreeSpaceReserve(gigabytes))
    }

    pub fn add_ignore_pattern(&mut self, pattern: &str) -> Effects {
        let pattern = pattern.trim();
        if pattern.is_empty() || self.folder.ignore_patterns.iter().any(|known| known == pattern) {
            return Effects::none();
        }
        let mut patterns = self.folder.ignore_patterns.clone();
        patterns.push(pattern.to_owned());
        self.sync_call(AccountCall::SetIgnorePatterns(patterns))
    }

    pub fn remove_ignore_pattern(&mut self, pattern: &str) -> Effects {
        let patterns: Vec<String> = self.folder.ignore_patterns.iter().filter(|known| *known != pattern).cloned().collect();
        if patterns.len() == self.folder.ignore_patterns.len() {
            return Effects::none();
        }
        self.sync_call(AccountCall::SetIgnorePatterns(patterns))
    }

    /// Reads what is kept back, and the files of the reasons opened: at most once a second,
    /// however often the counts move; a read asked for sooner is made once the second is over
    /// ([`tick`](Self::tick)).
    pub fn load_not_uploaded(&mut self, now: Instant) -> Effects {
        if !self.sync_available || self.not_uploaded.soon {
            return Effects::none();
        }
        if self.not_uploaded.last.is_some_and(|last| now.duration_since(last) < NOT_UPLOADED_EVERY) {
            self.not_uploaded.soon = true;
            return Effects::none();
        }
        self.not_uploaded.last = Some(now);
        let mut calls = vec![AccountCall::NotUploadedSummary];
        // What was removed in a shared folder is always listed: the answer is about it.
        if !self.queue.removals_to_confirm.is_empty() {
            calls.push(AccountCall::NotUploadedFiles(UploadReason::RemovalNotConfirmed.key().to_owned()));
        }
        let mut shown: Vec<&String> = self.not_uploaded.shown.iter().collect();
        shown.sort();
        calls.extend(shown.into_iter().map(|reason| AccountCall::NotUploadedFiles(reason.clone())));
        Effects { calls, open: None }
    }

    /// Opens or closes the files of `reason` on Issues.
    pub fn set_files_shown(&mut self, reason: &str, shown: bool) -> Effects {
        if !shown {
            self.not_uploaded.shown.remove(reason);
            return Effects::none();
        }
        self.not_uploaded.shown.insert(reason.to_owned());
        if !self.sync_available {
            return Effects::none();
        }
        Effects::call(AccountCall::NotUploadedFiles(reason.to_owned()))
    }

    /// Closes every reason opened: another account shown.
    pub fn close_files(&mut self) {
        self.not_uploaded.shown.clear();
    }

    /// The second passed: a read of what is kept back that waited for it is made.
    pub fn tick(&mut self, now: Instant) -> Effects {
        if !self.not_uploaded.soon {
            return Effects::none();
        }
        if self.not_uploaded.last.is_some_and(|last| now.duration_since(last) < NOT_UPLOADED_EVERY) {
            return Effects::none();
        }
        self.not_uploaded.soon = false;
        self.load_not_uploaded(now)
    }
}

/// The files moving one way, as `rows` lists them now, in the order they were first seen: those
/// still moving keep their places — a file renamed meanwhile too, by its transfer's id — the
/// new ones come after them.
pub fn in_seen_order(shown: &mut Vec<Transfer>, rows: Vec<Transfer>) {
    shown.retain(|old| rows.iter().any(|row| row.id == old.id));
    for row in rows {
        match shown.iter_mut().find(|old| old.id == row.id) {
            Some(old) => *old = row,
            None => shown.push(row),
        }
    }
}

/// Why a switch of mode of an account of `service` was refused, in words.
pub fn mode_refusal_text(mode: &str, error: &CallError, service: CloudService) -> String {
    match error.name.strip_prefix("io.github.kartas39.K1Drive.Error.") {
        Some("NotSignedIn") => "This account is not signed in. Sign in first, then turn on two-way sync.".to_owned(),
        Some("ModeNotGranted") => format!(
            "This account's sign-in does not allow K1Drive to change your files. Sign in again: turn on two-way sync once more, \
             and allow it when {} asks.",
            service.company()
        ),
        _ => {
            let detail = if error.message.is_empty() { &error.name } else { &error.message };
            if mode == READ_WRITE {
                format!("Two-way sync was not turned on: {detail}")
            } else {
                format!("Read-only was not turned on: {detail}")
            }
        }
    }
}

#[cfg(test)]
mod tests;
