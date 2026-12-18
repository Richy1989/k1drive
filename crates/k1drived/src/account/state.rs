//! The observable account state; the D-Bus layer turns changes into PropertiesChanged.

use crate::cloud_service::ForService;
use std::sync::Arc;

use tokio::sync::watch;

use crate::account::account_trouble::AccountTrouble;
use crate::account::quota::QuotaFigures;
use crate::config::{AppRegistration, Mode};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignInState {
    SignedOut,
    SigningIn,
    SignedIn,
    /// The sign-in is kept in the Secret Service, which is not on the session bus yet: nothing
    /// of the store is asked until it is, and then the sign-in is restored as at a start
    /// (`AccountService::startup`). Neither signed in nor out meanwhile: a sign-in, a sign-out,
    /// a switch of the mode, a change of the app registration and a token export are refused.
    WaitingForSecretService,
}

impl SignInState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SignedOut => "signed-out",
            Self::SigningIn => "signing-in",
            Self::SignedIn => "signed-in",
            Self::WaitingForSecretService => "waiting-for-secret-service",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountSnapshot {
    pub state: SignInState,
    /// What last went wrong: a sign-in, a refresh, a switch. Written through
    /// [`set_error`](Self::set_error) and [`clear_error`](Self::clear_error); `LastError` is
    /// [`published_error`](Self::published_error).
    pub trouble: Option<AccountTrouble>,
    /// Why the account runs read-only against `config.toml`, or holds more than it asked
    /// for: `recompute_mode`'s alone to set and to take back. It stands in `LastError`
    /// where an error would, so one takes the other's place.
    pub mode_note: Option<ModeNote>,
    /// The user asked for read-only while changes were unsent: the account is still
    /// read-write and sends them, and switches by itself when none is left
    /// (`AccountService::keep_read_only_wish`). `None` with no such wish, and once the
    /// account is read-only. `recompute_mode`'s to set and to take back; its count is
    /// `FolderAccount::tell_unsent_count`'s. `Account.ReadOnlyWanted` and
    /// `Account.UnsentBeforeReadOnly`: a state of its own, never in `LastError`.
    pub read_only_wish: Option<ReadOnlyWish>,
    /// The app registration the account signs in with: its one copy in memory, set from
    /// `config.toml` as the account is made, and changed only by a change of registration
    /// that went through (`AccountService::set_app_registration`). `Account.ClientId` and
    /// `Account.Tenant`.
    pub registration: AppRegistration,
    /// `Account.AppRegistrationChanges`: how many changes of the app registration went through
    /// since the daemon started, a sign-in again with the same client ID and another client
    /// secret among them, which changes nothing else a client sees.
    pub registration_changes: u64,
    /// `Account.Label`: what the account is called here, as `config.toml` keeps it.
    pub label: String,
    /// The account's service, which never changes: whose words `LastError` says.
    pub service: crate::cloud_service::CloudService,
    pub display_name: String,
    pub email: String,
    /// The account's one quota (`crate::account::quota`); 0 and empty until read.
    pub quota: QuotaFigures,
    /// `Account.Mode`: the mode the account runs in (`docs/design/accounts.md` §10) — read-write only
    /// while `config.toml` says so, `granted_scopes` carries `Files.ReadWrite`, and
    /// `live_drive` is the drive recorded for it. The account's folder follows it
    /// (`crate::account_folder::folder_lifecycle::mode::watch_account`).
    pub mode: Mode,
    /// What the account's last token may be used for: the token response's `scope` (or what
    /// was asked for, when it said nothing), never more than was asked for — see
    /// `wider_grant`. Empty until one came, and after a sign-out.
    pub granted_scopes: String,
    /// What the last token was valid for when that was more than a read-only request asked
    /// for: consent Microsoft still holds (limitations log F66). Such a token is used to read
    /// only, `TokenExport` hands it out to nobody, and `LastError` says so. Empty otherwise.
    pub wider_grant: String,
    /// The drive the account's token was last seen to reach (`GET /me/drive` at a sign-in,
    /// at `RefreshInfo`, or for `TokenExport.ReadWrite`). The account is
    /// read-write only while it is the drive `config.toml` records.
    pub live_drive: String,
    /// The kind of account, as its service last said it at a start or a sign-in; `None` until
    /// it did. Kept when the account signs out: the account is the same one.
    pub account_kind: Option<k1drive_cloud::AccountKind>,
    /// `Account.AllFilesConsent`: where the consent to reach all files stands, worked out with
    /// the mode (`AccountService::update_with_mode`).
    pub all_files_consent: crate::account::all_files_consent::AllFilesConsent,
}

impl Default for AccountSnapshot {
    fn default() -> Self {
        Self {
            state: SignInState::SignedOut,
            trouble: None,
            mode_note: None,
            read_only_wish: None,
            registration: AppRegistration::BuiltIn,
            registration_changes: 0,
            label: String::new(),
            service: crate::cloud_service::CloudService::OneDrive,
            display_name: String::new(),
            email: String::new(),
            quota: QuotaFigures::default(),
            mode: Mode::ReadOnly,
            granted_scopes: String::new(),
            wider_grant: String::new(),
            live_drive: String::new(),
            account_kind: None,
            all_files_consent: Default::default(),
        }
    }
}

impl AccountSnapshot {
    /// `LastError` as published: what went wrong, or with nothing wrong the mode's note.
    pub fn published_error(&self) -> String {
        match (&self.trouble, &self.mode_note) {
            (Some(trouble), _) => trouble.said(self.service).to_string(),
            (None, Some(note)) => note.said(self.service).to_string(),
            (None, None) => String::new(),
        }
    }

    /// Says what went wrong, in place of whatever `LastError` said, the mode's note included.
    pub(crate) fn set_error(&mut self, trouble: AccountTrouble) {
        self.trouble = Some(trouble);
        self.mode_note = None;
    }

    /// Empties `LastError`: the error and the mode's note.
    pub(crate) fn clear_error(&mut self) {
        self.trouble = None;
        self.mode_note = None;
    }

    /// Sets the mode's note in place of whatever `LastError` said, or takes it back; an
    /// error said since it was set stays.
    pub fn set_mode_note(&mut self, note: Option<ModeNote>) {
        if note.is_some() {
            self.trouble = None;
        }
        self.mode_note = note;
    }

    /// What goes when the account is no longer signed in: its name and quota, and with its
    /// token what the token allowed — so it runs read-only until it signs in again.
    pub(crate) fn clear_account(&mut self) {
        self.display_name.clear();
        self.email.clear();
        self.quota = QuotaFigures::default();
        self.granted_scopes.clear();
        self.wider_grant.clear();
        self.live_drive.clear();
        self.mode = Mode::ReadOnly;
        self.read_only_wish = None;
    }
}

/// A wish for read-only that waits for what is unsent
/// ([`AccountSnapshot::read_only_wish`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadOnlyWish {
    /// How many changes are still to send, as the folder last counted them; 0 until its
    /// first plan counted.
    pub unsent: u64,
}

/// Why an account runs read-only against `config.toml`, or holds more than it asked for
/// (`AccountService::recompute_mode`): what `LastError` says of its mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModeNote {
    /// A read-only request was answered with a token that can change files; what it was
    /// granted. No refusal: the account is read-only already, and says why it holds more.
    WiderGrant(String),
    /// The account may not write to the cloud: why.
    WritesRefused(WritesRefusal),
}

/// Why an account `config.toml` says is read-write may not write to the cloud now
/// (`crate::account::mode::decide_writes_refusal`), and `config.toml` that cannot be read,
/// which refuses for any account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WritesRefusal {
    /// `config.toml` cannot be read now.
    ConfigUnreadable,
    /// `config.toml` says read-write, and records no drive for the account.
    NoDriveRecorded,
    /// The sign-in reaches another drive than `config.toml` records: the one it reaches,
    /// and the one recorded.
    DriveMismatch { live: String, recorded: String },
    /// The token does not carry `Files.ReadWrite`.
    SignInToWrite,
    /// Which drive the sign-in reaches has not been seen yet.
    DriveNotSeen,
}

/// Shared, observable account state.
#[derive(Clone)]
pub struct StateHandle {
    tx: Arc<watch::Sender<AccountSnapshot>>,
}

impl StateHandle {
    pub fn new(initial: AccountSnapshot) -> Self {
        let (tx, _rx) = watch::channel(initial);
        Self { tx: Arc::new(tx) }
    }

    pub fn get(&self) -> AccountSnapshot {
        self.tx.borrow().clone()
    }

    pub fn update(&self, change: impl FnOnce(&mut AccountSnapshot)) {
        self.tx.send_modify(change);
    }

    /// Atomically moves from `from` to `to`; returns false (and changes nothing) otherwise.
    pub(crate) fn try_transition(&self, from: SignInState, to: SignInState) -> bool {
        self.tx.send_if_modified(|s| {
            if s.state == from {
                s.state = to;
                true
            } else {
                false
            }
        })
    }

    pub fn subscribe(&self) -> watch::Receiver<AccountSnapshot> {
        self.tx.subscribe()
    }
}

/// What a failed token refresh does to the account's state.
impl k1drive_oauth::token::RefreshReport for StateHandle {
    fn failed(&self, message: &str) {
        self.update(|s| s.set_error(AccountTrouble::Token { detail: message.to_owned() }));
    }

    fn signed_out(&self, message: &str) {
        self.update(|s| {
            s.state = SignInState::SignedOut;
            s.set_error(AccountTrouble::Token { detail: message.to_owned() });
            s.clear_account();
        });
    }
}

#[cfg(test)]
mod tests;
