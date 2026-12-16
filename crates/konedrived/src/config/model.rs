//! What `config.toml` holds (version 2), and the rules of what it may hold.

use std::path::PathBuf;

use konedrive_dbus::account_label::{self, LabelProblem, LABEL_MAX_CHARACTERS};
use konedrive_proxy::proxy_setting::{ProxyAddress, ProxyLogin, ProxyServer, ProxySetting};
use serde::{Deserialize, Serialize};

use crate::config::ids::{drive_or_none, drives};
use crate::config::{AccountHold, AccountId, AppRegistration, DriveId};

/// The version of `config.toml` this build reads and writes.
pub const CONFIG_VERSION: u32 = 2;

/// The label of an account added by a sign-in that found no email, or one that cannot be a
/// label ([`signed_in_label`]).
pub const FALLBACK_LABEL: &str = "Personal";

/// `config.toml`, version 2.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    /// [`CONFIG_VERSION`]; a file without it is read as this version, its keys this version does
    /// not know ignored (`ConfigStore`).
    #[serde(default)]
    pub config_version: u32,
    /// The top-level `client_id` of before, the Entra application every account signed in
    /// with: read only to be moved to the accounts
    /// ([`crate::config::migrate::move_client_id`]), and gone from the file once moved.
    /// `Some("")` for the empty key every file of before holds, which goes too.
    #[serde(default, rename = "client_id", skip_serializing_if = "Option::is_none")]
    pub old_client_id: Option<String>,
    /// The drives the development build may hand a read-write token out for
    /// (`TokenExport.ReadWrite`; `docs/design/desktop.md` §2.5, `docs/design/writes.md` §8.1): the test accounts'. It decides
    /// nothing else — an account's mode is the user's choice, whatever its drive. Empty, the
    /// default, hands none out: the developer install sets it to the test account's drive by
    /// hand, and nothing in the daemon writes it.
    #[serde(default, deserialize_with = "drives", skip_serializing_if = "Vec::is_empty")]
    pub write_test_drive_ids: Vec<DriveId>,
    /// Whether every account holds its background work back on a metered connection
    /// (`docs/design/writes.md` §6.3); `None` for yes. One setting for the
    /// machine, not per account.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pause_on_metered: Option<bool>,
    /// What every account does on battery: `sync`, `power-saver` or
    /// `pause`; `None` for `power-saver`. Kept as written, so that a value this version does
    /// not know cannot make the whole file unreadable ([`Config::on_battery`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_battery: Option<String>,
    /// Which proxy every connection goes through (`docs/design/accounts.md` §12): `system`,
    /// `none` or `manual`; `None` for `system`. Kept as written, as `on_battery` is
    /// ([`Config::proxy`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy: Option<String>,
    /// The manual proxy's address, kept while `proxy` says `system` or `none`; `None` until
    /// one is given. Kept as written ([`Config::kept_manual_proxy`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy_address: Option<String>,
    /// The user name the manual proxy is logged in with, kept with its address while `proxy`
    /// says `system`, and dropped by `none`; `None` for a proxy that asks for no login. Its
    /// password is the secret store's, never this file's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy_user_name: Option<String>,
    /// Where the secrets are kept (`docs/design/accounts.md` §9); absent for the Secret
    /// Service. Changed only by `Accounts.SetSecretStore`.
    #[serde(default, skip_serializing_if = "SecretStoreSetting::is_secret_service")]
    pub secret_store: SecretStoreSetting,
    /// Every account, in the order it was added.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub accounts: Vec<AccountConfig>,
    /// `[transfers]`: the transfer pools' emergency ceiling and large-stream limit. Not in the
    /// window.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transfers: Option<TransfersConfig>,
}

/// `[transfers]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransfersConfig {
    /// The most requests one account's transfer pool has in flight
    /// (`konedrive_cloud::transfer_pool`), each account's separately;
    /// [`konedrive_cloud::transfer_pool::DEFAULT_CEILING`] when missing. Clamped into 1–256.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) max: Option<i64>,
    /// The streams of large sync transfers (files of [`konedrive_cloud::transfer_pool::LARGE_FROM`]
    /// and up; a download in parts runs several) one account runs at once; a file being opened is
    /// outside the limit and its count. [`konedrive_cloud::transfer_pool::DEFAULT_LARGE`] when
    /// missing. Clamped into 1…`max`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) large: Option<i64>,
    /// A folder served through FUSE: how many bytes of a file that is not downloaded may be read
    /// before the whole file is downloaded. Up to there each read fetches its own bytes from
    /// the cloud, so a program that only looks at the start of a file (a file manager finding
    /// its type) downloads nothing more. 0 downloads the file at its first read.
    /// [`DOWNLOAD_AFTER`] when missing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) download_after: Option<i64>,
}

/// `[transfers] download_after` when `config.toml` does not say: 1 MiB.
pub const DOWNLOAD_AFTER: u64 = 1 << 20;

/// How many gigabytes of the free space of the disk an account's folder is on the
/// downloads of its pinned files leave, when its section names none.
pub const DEFAULT_FREE_SPACE_RESERVE_GB: u64 = 10;

impl Config {
    /// Each account's transfer pool ceiling: `[transfers] max`, clamped into
    /// [`konedrive_cloud::transfer_pool::CEILING_MIN`]–[`konedrive_cloud::transfer_pool::CEILING_MAX`]
    /// with a warning when it is outside, or [`konedrive_cloud::transfer_pool::DEFAULT_CEILING`].
    pub(crate) fn transfer_ceiling(&self) -> usize {
        use konedrive_cloud::transfer_pool::{CEILING_MAX, CEILING_MIN, DEFAULT_CEILING};
        let Some(max) = self.transfers.as_ref().and_then(|t| t.max) else { return DEFAULT_CEILING };
        let clamped = max.clamp(CEILING_MIN as i64, CEILING_MAX as i64) as usize;
        if clamped as i64 != max {
            tracing::warn!("[transfers] max = {max} in config.toml is outside {CEILING_MIN}-{CEILING_MAX}; using {clamped}");
        }
        clamped
    }

    /// `[transfers] download_after`, in bytes; a negative number counts as 0.
    pub(crate) fn download_after(&self) -> u64 {
        self.transfers.as_ref().and_then(|t| t.download_after).map_or(DOWNLOAD_AFTER, |bytes| bytes.max(0) as u64)
    }

    /// Each account's large-stream limit (the streams of large sync transfers, never an
    /// open): `[transfers] large`, clamped into 1…the ceiling
    /// ([`transfer_ceiling`](Self::transfer_ceiling)) with a warning when it is outside, or
    /// [`konedrive_cloud::transfer_pool::DEFAULT_LARGE`] (never above the ceiling).
    pub(crate) fn transfer_large(&self) -> usize {
        let ceiling = self.transfer_ceiling();
        let Some(large) = self.transfers.as_ref().and_then(|t| t.large) else {
            return konedrive_cloud::transfer_pool::DEFAULT_LARGE.min(ceiling);
        };
        let clamped = large.clamp(1, ceiling as i64) as usize;
        if clamped as i64 != large {
            tracing::warn!("[transfers] large = {large} in config.toml is outside 1-{ceiling}; using {clamped}");
        }
        clamped
    }
}

impl Config {
    /// `pause_on_metered`, absent meaning on.
    pub(crate) fn pauses_on_metered(&self) -> bool {
        self.pause_on_metered.unwrap_or(true)
    }

    /// `on_battery`, absent meaning `power-saver`; any other value is `power-saver` too,
    /// with a warning in the log.
    pub fn on_battery(&self) -> OnBattery {
        OnBattery::read(self.on_battery.as_deref())
    }

    /// `proxy` with the manual proxy kept ([`kept_manual_proxy`](Self::kept_manual_proxy)),
    /// absent meaning the system's settings; a value that is not `system`, `none` or `manual`,
    /// or `manual` with no address that can be used, is the system's settings too, with a
    /// warning in the log.
    pub fn proxy(&self) -> ProxySetting {
        let choice = self.proxy.as_deref().unwrap_or("system");
        ProxySetting::read(choice, self.kept_manual_proxy()).unwrap_or_else(|| {
            match choice {
                "manual" => tracing::warn!("proxy = \"manual\" in config.toml has no usable proxy_address; using the system's settings"),
                other => tracing::warn!("proxy = {other:?} in config.toml is not system, none or manual; using the system's settings"),
            }
            ProxySetting::System
        })
    }

    /// `proxy_address`, when it is an address that can be used, with `proxy_user_name`'s
    /// login: its password is left empty here, for the secret store to give.
    pub fn kept_manual_proxy(&self) -> Option<ProxyServer> {
        let address = self.proxy_address.as_deref().and_then(|text| ProxyAddress::parse(text).ok())?;
        let login = self.proxy_user_name.as_deref().filter(|user| !user.is_empty()).map(|user| ProxyLogin::new(user, ""));
        Some(ProxyServer { address, login })
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            config_version: CONFIG_VERSION,
            old_client_id: None,
            write_test_drive_ids: Vec::new(),
            pause_on_metered: None,
            on_battery: None,
            proxy: None,
            proxy_address: None,
            proxy_user_name: None,
            secret_store: SecretStoreSetting::default(),
            accounts: Vec::new(),
            transfers: None,
        }
    }
}

/// One account, `[[accounts]]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountConfig {
    pub id: AccountId,
    /// What people see and type; see [`check_label`]. Nothing on disk is named after it.
    pub(crate) label: String,
    #[serde(default)]
    pub mode: Mode,
    /// The cloud service the account is of; absent reads as the cloud, and it is written
    /// from the next write on.
    #[serde(default)]
    pub(crate) service: crate::cloud_service::CloudService,
    /// The cloud's drive id: the account's identity, recorded at its first sign-in or its
    /// first read of which drive the token reaches, and never changed. `None` until then.
    #[serde(default, deserialize_with = "drive_or_none", skip_serializing_if = "Option::is_none")]
    pub drive_id: Option<DriveId>,
    /// The Microsoft account's email as its last sign-in found it: the `login_hint` of a
    /// sign-in that asks for `Files.ReadWrite`. Kept across a sign-out, which
    /// forgets the cached name and email, so a read-write account signing in again is still
    /// pinned to its own account.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub login_hint: String,
    /// The Application (client) ID of the account's own app registration in Microsoft Entra;
    /// absent for konedrive's own ([`AppRegistration`]).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) client_id: String,
    /// The tenant its own app registration signs in at; absent for `common`. Counts only
    /// beside `client_id`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) tenant: String,
    /// The account's registered folder; `None` when it has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) root: Option<RootConfig>,
    /// Names of local files that are never uploaded (`docs/design/writes.md` §3), shell globs;
    /// `None` for the defaults (`local::ignore::DEFAULT_PATTERNS`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) ignore: Option<Vec<String>>,
    /// The name a conflict copy carries (`docs/design/writes.md` §5); empty for the host's
    /// (`local::machine_name::default_machine_name`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) machine_name: String,
    /// Whether the cloud's thumbnails of the account's images, videos and documents are fetched;
    /// `None` for yes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) thumbnails: Option<bool>,
    /// The user's pause of the account (`Folder.Pause`, `docs/design/writes.md` §6.3):
    /// paused until then, unix seconds, 0 for until resumed; absent while not paused. A
    /// time that has passed is no pause, and stays here until the section is written again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) paused_until: Option<i64>,
    /// How many gigabytes of the free space of the disk the account's folder is on the
    /// downloads of pinned files leave; `None` for
    /// [`DEFAULT_FREE_SPACE_RESERVE_GB`]. 0 keeps nothing free.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) free_space_reserve_gb: Option<u64>,
    /// The user asked for read-only while changes were unsent: the account stays read-write
    /// until nothing is unsent and then switches by itself (`account::mode`,
    /// `keep_read_only_wish`). Absent while no such wish stands, and in every file written
    /// before the wish was kept: both read as none.
    #[serde(default, skip_serializing_if = "is_false")]
    pub read_only_wanted: bool,
    /// `pause_on_metered` as an account had it before it became one setting for the whole
    /// app: read only to be moved to [`Config::pause_on_metered`]
    /// ([`crate::config::migrate::move_hold_settings`]), and gone from the file once moved.
    #[serde(default, rename = "pause_on_metered", skip_serializing_if = "Option::is_none")]
    pub(crate) old_pause_on_metered: Option<bool>,
    /// `on_battery` as an account had it before issue #95; see
    /// [`old_pause_on_metered`](Self::old_pause_on_metered).
    #[serde(default, rename = "on_battery", skip_serializing_if = "Option::is_none")]
    pub(crate) old_on_battery: Option<String>,
}

impl AccountConfig {
    /// An account with nothing but its id and its label: read-only, no drive, no folder, every
    /// setting at its default.
    pub fn new(id: AccountId, label: impl Into<String>) -> Self {
        Self {
            id,
            label: label.into(),
            mode: Mode::ReadOnly,
            service: crate::cloud_service::CloudService::OneDrive,
            drive_id: None,
            login_hint: String::new(),
            client_id: String::new(),
            tenant: String::new(),
            root: None,
            ignore: None,
            machine_name: String::new(),
            thumbnails: None,
            paused_until: None,
            free_space_reserve_gb: None,
            read_only_wanted: false,
            old_pause_on_metered: None,
            old_on_battery: None,
        }
    }

    /// The app registration the account signs in with, as its keys say
    /// ([`AppRegistration::read`]).
    pub fn app_registration(&self) -> AppRegistration {
        AppRegistration::read(&self.client_id, &self.tenant)
    }

    /// Whether its app registration is one its service signs in with: a OneDrive account's
    /// is any ([`AppRegistration::read`] takes every pair); a Google Drive account's is a
    /// client ID of Google's, with no tenant (`docs/design/google-drive.md` §7.2).
    pub(crate) fn registration_fits_service(&self) -> bool {
        match self.service {
            crate::cloud_service::CloudService::OneDrive => true,
            crate::cloud_service::CloudService::GoogleDrive => {
                self.tenant.trim().is_empty() && konedrive_dbus::app_registration::check_google_registration(&self.client_id, "-").is_ok()
            }
        }
    }

    /// The account signs in with `registration` from now on: both keys written, or both gone
    /// for konedrive's own.
    pub fn set_app_registration(&mut self, registration: &AppRegistration) {
        self.client_id = registration.own_client_id().to_owned();
        self.tenant = match registration {
            AppRegistration::KOneDrive => String::new(),
            AppRegistration::Own { tenant, .. } => tenant.as_stored().to_owned(),
        };
    }

    /// `thumbnails`, absent meaning on.
    pub(crate) fn thumbnails_on(&self) -> bool {
        self.thumbnails.unwrap_or(true)
    }

    /// `free_space_reserve_gb`, absent meaning [`DEFAULT_FREE_SPACE_RESERVE_GB`].
    pub(crate) fn free_space_reserve_gb(&self) -> u64 {
        self.free_space_reserve_gb.unwrap_or(DEFAULT_FREE_SPACE_RESERVE_GB)
    }
}

/// The two settings of the automatic hold, one for every account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HoldSettings {
    pub pause_on_metered: bool,
    pub on_battery: OnBattery,
}

/// What every account does on battery (`docs/design/writes.md` §6.3).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum OnBattery {
    /// The battery changes nothing.
    Sync,
    /// Holds back while on battery and the power profile is `power-saver`.
    #[default]
    PowerSaver,
    /// Holds back whenever on battery.
    Pause,
}

impl OnBattery {
    pub(crate) fn parse(text: &str) -> Option<Self> {
        match text {
            "sync" => Some(Self::Sync),
            "power-saver" => Some(Self::PowerSaver),
            "pause" => Some(Self::Pause),
            _ => None,
        }
    }

    /// `on_battery` as `config.toml` has it: absent is `power-saver`, and so is any value
    /// this version does not know, with a warning in the log.
    pub(crate) fn read(text: Option<&str>) -> Self {
        match text {
            None => Self::default(),
            Some(text) => Self::parse(text).unwrap_or_else(|| {
                tracing::warn!("on_battery = {text:?} in config.toml is not sync, power-saver or pause; using power-saver");
                Self::default()
            }),
        }
    }

    /// How strict the choice is: `pause` over `power-saver` over `sync`.
    pub(crate) fn strictness(self) -> u8 {
        match self {
            Self::Sync => 0,
            Self::PowerSaver => 1,
            Self::Pause => 2,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Sync => "sync",
            Self::PowerSaver => "power-saver",
            Self::Pause => "pause",
        }
    }
}

fn is_false(value: &bool) -> bool {
    !value
}

/// `[accounts.root]`: the registered folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RootConfig {
    pub(crate) path: PathBuf,
    /// The root id the folder carried when it was registered (`user.konedrive.root`). Empty
    /// when carried over from a configuration older than it; the folder's own attribute
    /// stands in for it then.
    #[serde(default)]
    pub(crate) id: String,
    /// `"onedrive"`: listed from the account's drive. A missing key reads as `"local"`,
    /// what an older konedrive wrote for a folder filled by hand; any value but
    /// `"onedrive"` is kept as it is, and the folder is not brought up (`SyncService`).
    #[serde(default = "local_source")]
    pub(crate) source: String,
    /// Whether this daemon excluded the folder from Baloo, so a Forget takes off only an
    /// exclusion it added.
    #[serde(default)]
    pub(crate) baloo_excluded: bool,
}

fn local_source() -> String {
    "local".into()
}

/// Where the daemon keeps its secrets, the refresh tokens and the manual proxy's password
/// (`docs/design/accounts.md` §9).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecretStoreKind {
    /// The desktop's, over the session bus: KWallet, GNOME Keyring.
    SecretService,
    /// Files only the user reads, in the state directory: for a machine without a desktop.
    Files,
}

impl SecretStoreKind {
    /// As `config.toml`, `Accounts.SecretStore` and `Accounts.SetSecretStore` spell it.
    pub fn as_str(self) -> &'static str {
        match self {
            SecretStoreKind::SecretService => "secret-service",
            SecretStoreKind::Files => "files",
        }
    }

    /// The kind `text` spells, if it spells one.
    pub fn parse(text: &str) -> Option<SecretStoreKind> {
        [SecretStoreKind::SecretService, SecretStoreKind::Files].into_iter().find(|kind| kind.as_str() == text)
    }

    /// The store this one is not.
    pub fn other(self) -> SecretStoreKind {
        match self {
            SecretStoreKind::SecretService => SecretStoreKind::Files,
            SecretStoreKind::Files => SecretStoreKind::SecretService,
        }
    }
}

/// `config.toml`'s `secret_store` (`docs/design/accounts.md` §9): a store this version knows —
/// the Secret Service when the key is absent — or a value it does not know, kept as it is and
/// written back so. While it is one it does not know, no secret is read from either store and
/// nothing is deleted from either, and `Accounts.LastError` says what to do, until
/// `Accounts.SetSecretStore` names a store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SecretStoreSetting {
    Known(SecretStoreKind),
    Unknown(String),
}

impl Default for SecretStoreSetting {
    fn default() -> Self {
        SecretStoreSetting::Known(SecretStoreKind::SecretService)
    }
}

impl SecretStoreSetting {
    /// The store it names, if this version knows it.
    pub fn kind(&self) -> Option<SecretStoreKind> {
        match self {
            SecretStoreSetting::Known(kind) => Some(*kind),
            SecretStoreSetting::Unknown(_) => None,
        }
    }

    /// As `config.toml` and `Accounts.SecretStore` spell it: a value this version does not know
    /// as it is.
    pub fn as_str(&self) -> &str {
        match self {
            SecretStoreSetting::Known(kind) => kind.as_str(),
            SecretStoreSetting::Unknown(value) => value,
        }
    }

    fn is_secret_service(&self) -> bool {
        *self == SecretStoreSetting::Known(SecretStoreKind::SecretService)
    }
}

impl Serialize for SecretStoreSetting {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for SecretStoreSetting {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Ok(SecretStoreKind::parse(&text).map_or(SecretStoreSetting::Unknown(text), SecretStoreSetting::Known))
    }
}

/// An account's mode (`docs/design/writes.md` §2.1): read-only, the default, or read-write. The mode in
/// `config.toml` is the one the user chose; the account runs read-write only while its token
/// carries `Files.ReadWrite` and reaches the drive recorded for it (`AccountService::mode`).
/// A value this version does not know loads as
/// read-only, is logged, and is written back as read-only.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    ReadOnly,
    ReadWrite,
}

impl Mode {
    /// As `config.toml`, `Account.Mode` and `Account.SetMode` spell it.
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::ReadOnly => "read-only",
            Mode::ReadWrite => "read-write",
        }
    }

    /// The mode `text` spells, if it spells one.
    pub fn parse(text: &str) -> Option<Mode> {
        [Mode::ReadOnly, Mode::ReadWrite].into_iter().find(|mode| mode.as_str() == text)
    }
}

impl Serialize for Mode {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for Mode {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Ok(Mode::parse(&text).unwrap_or_else(|| {
            tracing::warn!("config.toml: mode {text:?} is not one this version knows; the account is read-only");
            Mode::ReadOnly
        }))
    }
}

/// Checks a label for `Account.SetLabel` and for every label the daemon gives: the rule of a
/// label ([`account_label::check_label`]), and no other account's label, whatever the case;
/// `except` is the account being renamed. Returns it trimmed. `Err` says why, for
/// `InvalidArgs`.
pub fn check_label(label: &str, config: &Config, except: Option<&AccountId>) -> Result<String, String> {
    let label = account_label::check_label(label).map_err(describe_label_problem)?;
    let lower = label.to_lowercase();
    match config.accounts.iter().find(|a| Some(&a.id) != except && a.label.to_lowercase() == lower) {
        Some(other) => Err(format!("the label {:?} is already used", other.label)),
        None => Ok(label.to_owned()),
    }
}

/// Why a label breaks the rule, as `InvalidArgs` says it.
fn describe_label_problem(problem: LabelProblem) -> String {
    match problem {
        LabelProblem::Empty => "the label is empty".into(),
        LabelProblem::TooLong { characters } => format!("the label is {characters} characters long; at most {LABEL_MAX_CHARACTERS} are allowed"),
        LabelProblem::Slash => format!("a label may not contain {:?}", '/'),
        LabelProblem::ControlCharacter(c) => format!("a label may not contain {c:?}"),
        LabelProblem::LooksLikeAccountId => "a label may not be 12 hexadecimal digits, which is what an account id looks like".into(),
    }
}

/// The label of the account a sign-in added (`Accounts.SignIn`), `id`'s: its `email`, or the
/// first free one of `<email> 2`, `<email> 3`, … when another account has it as its label,
/// whatever the case. With no email, or one [`check_label`] refuses for anything else (more
/// than 40 characters), the first free one of `Personal`, `Personal 2`, ….
pub fn signed_in_label(config: &Config, id: &AccountId, email: Option<&str>) -> String {
    let first_free = |base: &str| {
        (1u32..).find_map(|n| {
            let candidate = if n == 1 { base.to_owned() } else { format!("{base} {n}") };
            let lower = candidate.to_lowercase();
            let taken = config.accounts.iter().any(|a| a.id != *id && a.label.to_lowercase() == lower);
            match check_label(&candidate, config, Some(id)) {
                Ok(label) => Some(Some(label)),
                Err(_) if taken => None,
                Err(_) => Some(None),
            }
        })
    };
    let email = email.map(str::trim).filter(|email| !email.is_empty());
    email
        .and_then(|email| first_free(email).flatten())
        .or_else(|| first_free(FALLBACK_LABEL).flatten())
        // Not reached: `Personal <n>` is refused only while it is taken.
        .unwrap_or_else(|| FALLBACK_LABEL.to_owned())
}

impl Config {
    /// The accounts' `pause_on_metered` and `on_battery` of before, folded into
    /// the global keys and taken out of the accounts. The strictest value wins, over every
    /// account and a global key already there — an account without the key counting as its
    /// default: `on_battery` takes `pause` over `power-saver` over `sync` (a value it does not
    /// know reads `power-saver`); `pause_on_metered` is off only when every account says off.
    /// `None`, changing nothing, when no account has either key.
    pub fn take_old_hold_settings(&mut self) -> Option<HoldSettings> {
        if !self.accounts.iter().any(|a| a.old_pause_on_metered.is_some() || a.old_on_battery.is_some()) {
            return None;
        }
        let pause_on_metered =
            self.accounts.iter().map(|a| a.old_pause_on_metered.unwrap_or(true)).chain(self.pause_on_metered).any(|on| on);
        let on_battery = self
            .accounts
            .iter()
            .map(|a| a.old_on_battery.as_deref())
            .chain(self.on_battery.as_deref().map(Some))
            .map(OnBattery::read)
            .max_by_key(|choice| choice.strictness())
            .unwrap_or_default();
        for account in &mut self.accounts {
            account.old_pause_on_metered = None;
            account.old_on_battery = None;
        }
        self.pause_on_metered = Some(pause_on_metered);
        self.on_battery = Some(on_battery.as_str().to_owned());
        Some(HoldSettings { pause_on_metered, on_battery })
    }

    /// The top-level `client_id` of before given to every account without a client ID of
    /// its own, with no tenant — every sign-in so far went to `common` — and taken out of the
    /// file. The key, as it was; `None`, changing nothing, when there is none. A key that is
    /// konedrive's own registration, empty or
    /// [`DEFAULT_CLIENT_ID`](crate::config::DEFAULT_CLIENT_ID) written out, goes and gives
    /// nothing.
    pub fn take_old_client_id(&mut self) -> Option<String> {
        let key = self.old_client_id.take()?;
        let id = AppRegistration::read(&key, "").own_client_id().to_owned();
        if !id.is_empty() {
            // A Google Drive account never signed in with it: Microsoft's alone did.
            let onedrive = |a: &&mut AccountConfig| a.service == crate::cloud_service::CloudService::OneDrive;
            for account in self.accounts.iter_mut().filter(onedrive).filter(|a| a.client_id.trim().is_empty()) {
                account.client_id = id.clone();
                account.tenant.clear();
            }
        }
        Some(key)
    }

    /// An account's `client_id` that is konedrive's own registration,
    /// [`DEFAULT_CLIENT_ID`](crate::config::DEFAULT_CLIENT_ID) written out at `common`, is
    /// taken out with its tenant, so that the next write of the file leaves both out: as read,
    /// the account is on konedrive's registration either way.
    pub(crate) fn drop_konedrive_client_ids(&mut self) {
        for account in &mut self.accounts {
            if !account.client_id.is_empty() && account.app_registration() == AppRegistration::KOneDrive {
                account.client_id.clear();
                account.tenant.clear();
            }
        }
    }

    /// The app registration account `id` signs in with: its own, else the top-level
    /// `client_id` not moved yet ([`take_old_client_id`](Self::take_old_client_id)), else
    /// konedrive's.
    pub fn app_registration(&self, id: &AccountId) -> AppRegistration {
        match self.account(id).map(AccountConfig::app_registration) {
            Some(own @ AppRegistration::Own { .. }) => own,
            _ => AppRegistration::read(self.old_client_id.as_deref().unwrap_or_default(), ""),
        }
    }

    pub fn account(&self, id: &AccountId) -> Option<&AccountConfig> {
        self.accounts.iter().find(|a| a.id == *id)
    }

    pub fn account_mut(&mut self, id: &AccountId) -> Option<&mut AccountConfig> {
        self.accounts.iter_mut().find(|a| a.id == *id)
    }

    /// The account other than `except` that has `drive` recorded, if one has: a drive is one
    /// account (`docs/design/accounts.md` §6). The one look for it, whoever is about to
    /// take the drive: a sign-in, `ConfigStore::record_drive`, a listing cycle.
    pub fn find_account_with_drive(&self, drive: &DriveId, except: Option<&AccountId>) -> Option<&AccountConfig> {
        self.accounts.iter().find(|a| Some(&a.id) != except && a.drive_id.as_ref() == Some(drive))
    }

    /// Whether `TokenExport.ReadWrite` may hand out a token for `drive` (`docs/design/desktop.md`
    /// §2.11): only for a drive listed in `write_test_drive_ids`, and for none while the list
    /// is empty, as it is by default. It is asked for nothing else: the list does not decide
    /// an account's mode.
    pub fn read_write_export_allowed(&self, drive: &DriveId) -> bool {
        self.write_test_drive_ids.contains(drive)
    }

    /// The validation at load (`docs/design/accounts.md` §4.2): one entry per account, in file order, `Some`
    /// with the reason when the account is *held*. An account is held when its id is not
    /// an account id (it would not fit an object path or a file path), when its app
    /// registration is not one of its service's (a Google Drive account's needs a client ID of
    /// Google's, and takes no tenant), or when it repeats
    /// an earlier account's id, label (whatever the case) or drive, or its folder has an
    /// earlier folder's root id, or is, is inside or contains an earlier folder. One held
    /// for its id is not loaded at all; any other is loaded, but its folder is not brought
    /// up (`AccountManager::load`). Nothing is rewritten.
    pub(crate) fn holds(&self) -> Vec<Option<AccountHold>> {
        self.accounts
            .iter()
            .enumerate()
            .map(|(i, account)| {
                if !account.id.is_valid() {
                    return Some(AccountHold::BadId { id: account.id.clone() });
                }
                if !account.registration_fits_service() {
                    return Some(AccountHold::NotGoogleRegistration);
                }
                self.accounts[..i].iter().find_map(|earlier| conflict(earlier, account))
            })
            .collect()
    }
}

/// Why `later` cannot be brought up beside `earlier`, if it cannot.
fn conflict(earlier: &AccountConfig, later: &AccountConfig) -> Option<AccountHold> {
    let other = earlier.label.clone();
    if earlier.id == later.id {
        return Some(AccountHold::SameId { other });
    }
    if earlier.label.to_lowercase() == later.label.to_lowercase() {
        return Some(AccountHold::SameLabel { other });
    }
    if later.drive_id.is_some() && earlier.service == later.service && earlier.drive_id == later.drive_id {
        return Some(AccountHold::SameDrive { other, service: later.service });
    }
    let (Some(a), Some(b)) = (&earlier.root, &later.root) else {
        return None;
    };
    if !b.id.is_empty() && a.id == b.id {
        return Some(AccountHold::SameRoot { other });
    }
    if a.path.starts_with(&b.path) || b.path.starts_with(&a.path) {
        return Some(AccountHold::NestedFolder { folder: b.path.clone(), other, other_folder: a.path.clone() });
    }
    None
}
