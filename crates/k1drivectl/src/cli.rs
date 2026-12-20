use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(
    name = "k1drivectl",
    disable_version_flag = true,
    arg_required_else_help = true,
    about = "Control the K1Drive daemon",
    after_help = "Choosing the account: a command that acts on one account uses the one --account names, \
                  else the one K1DRIVE_ACCOUNT names, else the only account there is. With several \
                  accounts and none named, or a name that fits more than one, it stops and lists them. \
                  `status` and `sync status` show every account when none is named. The commands that take \
                  a path (`sync hydrate`, `dehydrate`, `state`, `pin`, `unpin`, `free`, `open`, `versions`, \
                  `restore-version`) act on the account whose folder holds the path; they, `account list`, \
                  `account add`, `account rename`, `account remove`, `settings` and `sync anyway --all` refuse \
                  --account and ignore K1DRIVE_ACCOUNT."
)]
pub(crate) struct Cli {
    /// The account to act on: its id, its label or its email, as `account list` shows them
    /// (label and email in any case). Without it, K1DRIVE_ACCOUNT; without that, the only
    /// account there is
    #[arg(long, global = true, value_name = "ACCOUNT", allow_hyphen_values = true)]
    pub(crate) account: Option<String>,
    /// Print this program's version and commit, then the running daemon's; says so when the
    /// daemon runs another build and should be restarted
    #[arg(short = 'V', long)]
    pub(crate) version: bool,
    #[command(subcommand)]
    pub(crate) command: Option<Cmd>,
}

#[derive(Subcommand)]
pub(crate) enum Cmd {
    /// List, add, rename and remove accounts
    Account {
        #[command(subcommand)]
        command: AccountCmd,
    },
    /// Show or change the settings every account shares: what they do on a metered
    /// connection and on battery, and the proxy they connect through
    Settings {
        #[command(subcommand)]
        command: SettingsCmd,
    },
    /// Sign an account that is signed out in again with its Microsoft, Google or Nextcloud account
    ///
    /// It adds no account: `account add` does. The sign-in page's address is
    /// printed; it is also opened in the browser with xdg-open, but only when stdout is a
    /// terminal and K1DRIVE_NO_BROWSER is not set. With --device-code the sign-in is on
    /// any device, with a code, for a OneDrive account alone.
    Login {
        #[arg(long, help = DEVICE_CODE_HELP)]
        device_code: bool,
    },
    /// Sign the account out and delete its stored token
    Logout,
    /// Show the account's sign-in state; every account's when there are several and none is
    /// chosen
    Status,
    /// Work with an account's sync folder
    Sync {
        #[command(subcommand)]
        command: SyncCmd,
    },
    /// Development tools: only in a development build (the `dev-tools` feature)
    #[cfg(feature = "dev-tools")]
    Dev {
        #[command(subcommand)]
        command: DevCmd,
    },
}

#[derive(Subcommand)]
pub(crate) enum AccountCmd {
    /// List every account: id, label, email, sign-in state, mode, and folder with its state
    List,
    /// Add an account by signing in to OneDrive, Google Drive or Nextcloud; it is named by its email
    ///
    /// --mode says how the account syncs: read-only, or read-write, which uploads what is
    /// changed in its folder. The sign-in asks Microsoft or Google for that permission alone;
    /// `account mode` changes it later.
    ///
    /// The sign-in page's address is printed; it is also opened in the browser with xdg-open,
    /// but only when stdout is a terminal and K1DRIVE_NO_BROWSER is not set. With
    /// --device-code the sign-in is on any device, with a code: over SSH, or with no browser
    /// here. Nothing is added unless the sign-in succeeds, and an account that is added
    /// already is not added again. `account rename` gives the account another label.
    ///
    /// With --client-id the account signs in with your own app registration until `account
    /// app-registration` changes it; making one: docs/user-guide.md, "Your own app
    /// registration".
    ///
    /// --service google-drive adds a Google Drive account, which signs in with your own app
    /// registration alone, an OAuth client of type Desktop app made in Google Cloud's console
    /// (docs/google-app-registration.md): --client-id is its client ID, and its client secret
    /// is asked for in the terminal without being shown, or read as the first line of
    /// standard input when that is no terminal. --tenant and --device-code are Microsoft's.
    ///
    /// --service nextcloud adds the account of a Nextcloud server, --server its address. You sign
    /// in and approve K1Drive on the server's own page, which gives K1Drive a password of its own;
    /// it is revoked in the server's settings, under Security.
    Add {
        /// How the account syncs: read-only, or read-write
        #[arg(long, value_parser = ["read-only", "read-write"])]
        mode: String,
        /// The account's cloud drive service
        #[arg(long, value_parser = ["onedrive", "google-drive", "nextcloud"], default_value = "onedrive")]
        service: String,
        /// The address of the Nextcloud server: cloud.example.org
        #[arg(long, value_name = "ADDRESS", conflicts_with_all = ["client_id", "device_code"])]
        server: Option<String>,
        /// Add the account with your own app registration: for OneDrive, its Application
        /// (client) ID in Microsoft Entra, and the account keeps it until `account
        /// app-registration` changes it, K1Drive's own without it; for Google Drive, the client
        /// ID of its OAuth client
        #[arg(long, value_name = "ID")]
        client_id: Option<String>,
        #[arg(long, value_name = "TENANT", requires = "client_id", help = TENANT_HELP)]
        tenant: Option<String>,
        #[arg(long, help = DEVICE_CODE_HELP)]
        device_code: bool,
    },
    /// Give an account a new label
    Rename {
        /// The account: its id, label or email
        // Not `account`: that id is the global `--account`'s.
        #[arg(value_name = "ACCOUNT", allow_hyphen_values = true)]
        named: String,
        /// The new label
        #[arg(allow_hyphen_values = true)]
        label: String,
    },
    /// Remove an account: forget its folder, sign it out, delete its token and cached data
    ///
    /// Asks first, and says how many items are waiting to be sent to the cloud when any: they
    /// are not sent (`--yes` skips the question). Deleted: the refresh token, a Google Drive account's client
    /// secret, the cached name and quota, the list of the cloud's items, the activity and the
    /// conflicts list. Kept: what the folder holds on
    /// this computer — the files that were downloaded and your own (a file that was never
    /// downloaded is not there).
    Remove {
        /// The account: its id, label or email
        #[arg(value_name = "ACCOUNT", allow_hyphen_values = true)]
        named: String,
        /// Do not ask: go on also with items waiting to be sent to the cloud
        #[arg(long)]
        yes: bool,
    },
    /// Show the account's mode, or switch it to read-only or read-write
    ///
    /// read-write signs in again, in the browser as `login` does or with --device-code on any
    /// device, asking Microsoft or Google for permission to change the account's files, and waits;
    /// nothing changes until that permission is granted. read-only needs no sign-in; while
    /// changes made here are not sent, the account sends them first and switches by itself,
    /// unless --force. read-write cancels a switch to read-only that waits.
    Mode {
        /// read-only or read-write; without it, the mode is shown
        #[arg(value_parser = ["read-only", "read-write"])]
        mode: Option<String>,
        /// Switch to read-only now, also while changes are not sent: they stay on this
        /// computer, and are sent when the account is read-write again
        #[arg(long, requires = "mode")]
        force: bool,
        #[arg(long, requires = "mode", help = DEVICE_CODE_HELP)]
        device_code: bool,
    },
    /// Allow K1Drive to reach the files shared with a work or school account, and its
    /// organization's libraries
    ///
    /// Signs in again, in the browser as `login` does or with --device-code on any device, asking
    /// Microsoft for permission to reach every file the account can open, and waits; nothing
    /// changes until that permission is granted. An organization may let only its administrator
    /// grant it: Microsoft then says "Need admin approval". Personal Microsoft accounts and Google
    /// Drive accounts need none of it.
    Consent {
        #[arg(long, help = DEVICE_CODE_HELP)]
        device_code: bool,
    },
    /// Show the app registration the account signs in with, or change it
    ///
    /// A change signs in again, in the browser as `login` does or with --device-code on any
    /// device, with the new registration, and waits. Nothing changes unless that sign-in
    /// reaches this account's own drive; its folder, its files and the changes not yet sent
    /// stay as they are. A Google Drive account changes to another OAuth client of its own
    /// alone: --client-id, and its client secret, asked for as `account add` asks.
    #[command(group = clap::ArgGroup::new("change").args(["client_id", "k1drive"]))]
    AppRegistration {
        /// Change to your own app registration: its Application (client) ID in Microsoft Entra,
        /// or the client ID of a Google Drive account's OAuth client
        #[arg(long, value_name = "ID", conflicts_with = "k1drive")]
        client_id: Option<String>,
        #[arg(long, value_name = "TENANT", requires = "client_id", help = TENANT_HELP)]
        tenant: Option<String>,
        /// Change back to K1Drive's own app registration
        #[arg(long)]
        k1drive: bool,
        #[arg(long, requires = "change", help = DEVICE_CODE_HELP)]
        device_code: bool,
    },
}

/// `--device-code`'s help, the same for every command that signs in.
const DEVICE_CODE_HELP: &str = "Sign in on any device, such as a phone, with a code this command prints, instead of in a \
                                browser on this computer: over SSH, or with no browser here. An app registration of your \
                                own needs \"Allow public client flows\" for it";

/// `--tenant`'s help, the same for `account add` and `account app-registration`.
const TENANT_HELP: &str = "The registration's Directory (tenant) ID or one of its domains, for an app made for one \
                           organization; organizations for one made for work or school accounts only; consumers for \
                           one made for personal accounts only. Without it, any organization and personal accounts";

#[derive(Subcommand)]
pub(crate) enum SettingsCmd {
    /// Show or change what every account does on a metered connection: pause, or sync as
    /// usual
    OnMetered {
        #[arg(value_parser = ["pause", "sync"])]
        choice: Option<String>,
    },
    /// Show or change what every account does on battery: sync as usual, pause in
    /// power-saver mode, or pause
    OnBattery {
        #[arg(value_parser = ["sync", "power-saver", "pause"])]
        choice: Option<String>,
    },
    /// Show or change the proxy every account connects through: the system's settings
    /// (system), none, or a manual proxy: an address given, which is kept from then on, or
    /// the one kept (manual)
    Proxy {
        /// system, none, manual, or an address: http://, https:// or socks5://, with a host
        /// and a port, such as http://proxy.example:3128
        proxy: Option<String>,
        /// The user name the manual proxy asks for, with an address or manual: its password
        /// is asked for then, and kept in the secret store. Without it, an address given asks
        /// for no login
        #[arg(long, value_name = "NAME")]
        user: Option<String>,
    },
    /// Show or change where the secrets are kept: the Secret Service of the desktop
    /// (secret-service), or files only you can read (files), for a machine without one
    ///
    /// A change moves nothing: the secrets are deleted from the store left, every account is
    /// signed out and signs in again, and the manual proxy's password is given again.
    SecretStore {
        #[arg(value_parser = ["secret-service", "files"])]
        store: Option<String>,
    },
}

#[cfg(feature = "dev-tools")]
#[derive(Subcommand)]
pub(crate) enum DevCmd {
    /// Add an account under a label, signed out and with no folder yet, which never has to
    /// sign in
    // The rule is the daemon's sentence, so the help says what the daemon takes.
    #[command(long_about = format!(
        "Add an account under a label, signed out and with no folder yet, which never has to sign in\n\n{}.",
        k1drive_dbus::account_label::LABEL_RULE
    ))]
    AddAccount {
        #[arg(allow_hyphen_values = true)]
        label: String,
    },
    /// Write an access token of the account — about an hour of read access, never the
    /// refresh token — to a file only you can read, for a test run in the VM
    ExportAccessToken {
        #[arg(long)]
        out: std::path::PathBuf,
        /// A token that can change the account's files, for the test-account harness: only
        /// for a read-write account listed in write_test_drive_ids in config.toml
        #[arg(long)]
        read_write: bool,
    },
}

/// `sync`: `status`, the commands on the chosen account's folder, and the commands that take
/// a path, which decides the account.
#[derive(Subcommand)]
pub(crate) enum SyncCmd {
    /// Show the account's folder and its state; every account's when there are several and
    /// none is chosen
    Status,
    #[command(flatten)]
    Folder(FolderCmd),
    #[command(flatten)]
    Path(PathCmd),
}

/// The `sync` commands that act on the chosen account's folder.
#[derive(Subcommand)]
pub(crate) enum FolderCmd {
    /// Bind an empty folder to the account
    Register { path: String },
    /// Forget the account's folder (local files are left as they are)
    ///
    /// Asks first when the folder is on this computer: it stays as local files, and is
    /// registered again only empty; with items waiting to be sent to the cloud, it says how
    /// many. A folder that is no longer there is forgotten unasked.
    Forget {
        /// Do not ask: go on also with items waiting to be sent
        #[arg(long)]
        yes: bool,
    },
    /// List what is in the cloud but not in the folder, and why
    Skipped,
    /// Ask the cloud for changes now
    Refresh,
    /// Show what happened lately, newest first: downloads, free-ups, changes
    /// from the cloud, conflicts, failures
    Activity {
        /// How many events to show (the daemon keeps the last 200)
        #[arg(long, default_value_t = 20)]
        limit: u32,
    },
    /// Show the downloads and uploads under way
    Transfers,
    /// Show the changes waiting to be uploaded, and why each waits
    UploadQueue {
        /// Show every change, not only the first 50
        #[arg(long)]
        all: bool,
    },
    /// Pause syncing: nothing is uploaded and the cloud is not asked for changes.
    /// Opening a file still downloads it
    Pause {
        /// How long: `30m`, `2h`, `1d`, `1h30m`; until `sync resume` without it
        #[arg(long = "for", value_name = "DURATION")]
        duration: Option<String>,
    },
    /// Resume syncing now
    Resume,
    /// Sync now though the account paused by itself (a metered connection, the battery),
    /// until the connection, the battery or the power profile changes
    Anyway {
        /// Every account that paused by itself and is not paused by you, as the tray's
        /// Sync Anyway does
        #[arg(long)]
        all: bool,
    },
    /// Show or change whether the cloud's thumbnails of images, videos, PDFs and office
    /// documents are downloaded. Off, Dolphin downloads a cloud-only file in full to show its
    /// preview while its previews are on
    Thumbnails {
        #[arg(value_parser = ["on", "off"])]
        state: Option<String>,
    },
    /// Show or change how many GiB of this computer's disk stay free: a file kept
    /// on this device is not downloaded while its download would leave less
    FreeSpace {
        gigabytes: Option<u64>,
    },
    /// Show or change the names of local files that are never uploaded (shell
    /// globs, matched against a name)
    Ignore {
        #[command(subcommand)]
        action: Option<IgnoreCmd>,
    },
    /// List what stays on this computer, and why: every reason with its
    /// count, then the files of the reasons that need something done to each
    NotUploaded {
        /// List every file of every reason, not only the first 20 of each
        /// reason that needs something done to each file
        #[arg(long)]
        all: bool,
    },
    /// Delete in the owner's cloud too what you removed here in a folder shared with you
    ///
    /// What you remove in such a folder stays in the owner's cloud until you say so; `sync
    /// status` names the folders where something waits for your answer. It is deleted for
    /// everyone the folder is shared with.
    DeleteRemoved {
        /// The shared folder's path on this computer
        path: String,
    },
    /// Show here again what you removed in a folder shared with you, its files as online-only
    RestoreRemoved {
        /// The shared folder's path on this computer
        path: String,
    },
    /// List your changed versions that were kept when the file changed or was
    /// removed in the cloud: moved out of the way, or kept as a copy beside it
    Conflicts,
    /// Take a conflict off the list; the file itself stays where it is
    Dismiss {
        /// Where your version is kept, as `sync conflicts` shows it
        path: String,
    },
    /// Free up the space of every downloaded file in the account's folder that is not in use
    FreeUpSpace,
}

/// The `sync` commands that take a path: `Files` finds the account by it.
#[derive(Subcommand)]
pub(crate) enum PathCmd {
    /// Download one file now. The path decides the account
    Hydrate { path: String },
    /// Free up space for one file. The path decides the account
    Dehydrate { path: String },
    /// Print one file's state. The path decides the account
    State { path: String },
    /// Always keep files or folders on this device: everything in them is
    /// downloaded now, and whatever comes into a folder later. The paths decide the
    /// accounts
    Pin {
        #[arg(required = true)]
        paths: Vec<String>,
    },
    /// Stop always keeping files or folders on this device; what is
    /// downloaded stays downloaded. A file or folder inside a folder that is always kept
    /// stops being kept on its own, and the folder stays kept. The paths decide the accounts
    Unpin {
        #[arg(required = true)]
        paths: Vec<String>,
    },
    /// Free up space for files or folders: a file or folder stops being kept on this
    /// device, also one inside a folder that is always kept, and everything in it is freed
    /// up. The paths decide the accounts
    Free {
        #[arg(required = true)]
        paths: Vec<String>,
    },
    /// Print what the file manager's menu would offer for these paths together: the
    /// daemon's answer, one line per key. The paths decide the accounts
    Menu {
        #[arg(required = true)]
        paths: Vec<String>,
    },
    /// Open the page of a file or folder in its cloud's web interface, where it can be
    /// shared and its versions seen; the account's folder itself opens the drive. The
    /// address is printed either way. The path decides the account
    Open {
        path: String,
        /// Only print the address; open nothing
        #[arg(long)]
        print: bool,
    },
    /// List the versions OneDrive keeps of a file, newest first: the first is its current
    /// content. The path decides the account; a Google Drive file's are not shown
    // A revision is what OneDrive, and every text here, calls a version: `version` names a
    // version of an item in the store.
    #[command(name = "versions")]
    Revisions { path: String },
    /// Make an earlier version of a file its current content in OneDrive, where the
    /// content it replaces stays among its versions; the file here follows at the next
    /// sync. Asks first. The path decides the account
    #[command(name = "restore-version")]
    RestoreRevision {
        path: String,
        /// The version, as `sync versions` shows it
        #[arg(value_name = "VERSION")]
        revision: String,
        /// Do not ask: restore it
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Subcommand)]
pub(crate) enum IgnoreCmd {
    /// Print the list
    List,
    /// Add a pattern, such as `*.bak`
    Add { pattern: String },
    /// Remove a pattern
    Remove { pattern: String },
}

