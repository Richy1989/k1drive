# Several accounts

`k1drived` holds several accounts at once, OneDrive or Google Drive
([google-drive.md](google-drive.md)), each with its own sign-in and its own folder.
This document says what an account is, where its files are, what keeps two accounts apart, and how
an account is added and removed. One folder's sync is in [sync.md](sync.md), the mount in
[mount.md](mount.md), what the access mode does to the folder in [writes.md](writes.md) §2, and the
D-Bus API, the window and the tray in [desktop.md](desktop.md).

## 1. What the user sees

- Several Microsoft accounts, personal or work or school, and Google accounts, each with its own
  folder, Places entry, history and conflicts. The window shows one at a time; the tray has an icon for each, or one for
  all ([desktop.md](desktop.md) §4, §5).
- Each account is read-only or read-write, as the user chose when adding it (§10).
- A Microsoft or Google account is connected once. Signing an account in as another account is
  refused: that one is added as a new account.
- Two accounts cannot share a folder or nest their folders. A file moved between two accounts'
  folders is copied and removed, as between two disks (F124).
- Removing an account signs it out and forgets it here. Its folder keeps what is on this computer,
  and nothing in OneDrive is touched.

## 2. An account

| Field | What it is |
|---|---|
| Id | 12 random lowercase hexadecimal characters |
| Label | the name people see and type |
| Service | the cloud service it is at: OneDrive or Google Drive; it never changes |
| Drive | the Graph drive id, or the id of the root of My Drive: the account's identity (§6) |
| Mode | `read-only` or `read-write` (§10) |
| Kind | personal or an organization's (work or school), as the service last said it; kept in `account.json`, never in `config.toml`. It decides whether the consent to reach all files is needed (§10) |
| Folder | at most one registered folder (§7) |

The id names the account's D-Bus object, its state directory and its Places entry; nobody types
it. The label starts as the account's email (§8.2) and can be renamed. It is 1 to 40 characters,
with no `/` or control character, unique whatever the case, and never 12 hexadecimal digits, so it
is never taken for an id. The rule of the label itself is `k1drive_dbus::account_label`; whether
another account has it is the configuration's to say (`config::check_label`). The daemon, the
window and `k1drivectl` each put what is wrong into their own words. Nothing on disk is named
after it. The drive is recorded at the first
sign-in or the first read of the drive's id, and never changes.

Accounts keep the order in which they were added, in every list.

## 3. One daemon, several accounts

### 3.1 The parts

```text
k1drived
 ├─ ConfigStore ────── config.toml: one owner, one lock, every change through it
 ├─ Registry ───────── the accounts' folders as they see each other; the hold's settings
 │                     and the machine's conditions, told to every account
 ├─ ProxyResolver ──── the proxy every connection of every account goes through (§12)
 ├─ AccountManager ─── /io/github/kartas39/K1Drive/Accounts: Accounts, Files, ObjectManager
 │    └─ Account <id> ── /io/github/kartas39/K1Drive/Accounts/<id>: Account and the folder's interfaces
 │         ├─ AccountService  sign-in, tokens, its secret, its drive, its mode
 │         └─ SyncService     its folder, made of its parts (§7.3):
 │              ├─ FolderLifecycle  what the folder is: registration, mount, sync, Baloo, Forget
 │              ├─ SyncSettings     the pause, the hold, the ignore list, the folder's settings
 │              ├─ FileCalls        the calls on one file: download, free-up, pins, versions
 │              ├─ UnsyncedItems    what is not in step with the cloud, and why
 │              ├─ FolderActivity   the activity log and the conflicts
 │              └─ AccountSection   the account's section of config.toml, and its folder.toml
 └─ watchers ───────── the network, and power and metering
```

`AccountManager` (`daemon/manager.rs`) alone adds and removes accounts. Its lock `changing` runs
the making of an account, `Remove`, the hold's settings and the proxy one at a time. Each account has its own
mount, store, transfer pool, listing and plan's task, so a fault in one account takes down only
its own folder ([sync.md](sync.md) §9).

The account's connection (`DriveConnection`) holds its transfer pool and its reachability; the
folder takes both from it, and every drive the account opens shares them
([account-drives.md](account-drives.md) §2.2).

### 3.2 The start

Every object a client may call is on the bus before the bus name is claimed
(`daemon/startup.rs`):

1. The daemon stops if `io.github.kartas39.K1Drive.Daemon` has an owner, or if another daemon holds
   `config.toml.lock`. It keeps the lock while it runs: two daemons would run the same accounts.
2. `config.toml` is loaded (§4.1).
3. Each account is loaded in file order: its session is restored, and its folder taken up but not
   brought up yet. `Folder.State` reads `waiting`.
4. Every object is exported. Only then is `io.github.kartas39.K1Drive.Daemon` claimed.
5. Every folder is brought up, one after another: mounted, and its sync started. A panic in one
   leaves that folder down, saying so, and the next is brought up all the same.
   Beside it, this configuration's secrets are deleted from the store not in use (§9), then what
   accounts no longer in `config.toml` left is undone (§4.4).
6. The watchers of the network, power and metering start. When a task the daemon needs ends, it
   exits with a failure, and systemd starts it again ([packaging.md](packaging.md) §3).

### 3.3 Which account a path belongs to

The calls of `io.github.kartas39.K1Drive.Files` take a path, because Dolphin and `k1drivectl` know a path, not
an account (`AccountManager::route`). The account is the one whose folder is a component prefix of
the path. The path's directory part is resolved first, through `..` and symbolic links such as
`/home` to `/var/home`; when it cannot be, the path as given counts if it has no `.` or `..`. The
last component is not resolved unless it is `..`, and routing never opens the file. A path in no
account's folder is refused `OutsideRoot`.

`Pin`, `Unpin` and `FreeUp` take many paths, which may span accounts. Every path is routed, and
every account checks its share, before any account acts. The accounts then act one after another:
a failure in a later account leaves what the earlier ones did.

## 4. The configuration and each account's files

### 4.1 `config.toml`

```toml
[[accounts]]
id = "3f9a1c0e5b7d"
label = "ann@contoso.com"
service = "onedrive"
mode = "read-only"
drive_id = "D1A2B3C4"
login_hint = "ann@contoso.com"
client_id = "0f8fad5b-d9cb-469f-a165-70867728950e"   # its own app registration (§8.1)
tenant = "contoso.onmicrosoft.com"                    # absent: common

[accounts.root]                 # absent while the account has no folder
path = "/home/ann/OneDrive"
id = "1c2e4f5a-0b3c-4d5e-8f60-71829a3b4c5d"   # the folder's user.k1drive.root
source = "onedrive"
baloo_excluded = true
```

`service` is the cloud service the account is at: `onedrive` or `google-drive`
([cloud-services.md](cloud-services.md) §8.1). A folder's `source` is its account's `service`.
`id`, `label`, `mode` and `service` are in every account, and every key of `[accounts.root]` in
its folder: a file without one is not read. A Google Drive
account keeps `client_id` and never a `tenant` ([google-drive.md](google-drive.md) §4). The other keys are absent until set (`config/model.rs`), and each
is described where it is used:

- at the top: the automatic hold, `pause_on_metered` and `on_battery` ([writes.md](writes.md)
  §6.3); the proxy, `proxy`, `proxy_address` and `proxy_user_name` (§12); `secret_store` (§9);
  `[transfers]` ([mount.md](mount.md) §5); `write_test_drive_ids` (§10);
- in an account: `ignore` and `machine_name` ([writes.md](writes.md) §3, §5), `thumbnails`,
  `free_space_reserve_gb` ([pinning.md](pinning.md) §3), `paused_until`, `read_only_wanted`
  ([writes.md](writes.md) §2.3);
- in `[accounts.root]`: a `source` that is not the account's `service` is kept as written, and
  such a folder is never brought up.

A key this version does not know is ignored. A file an earlier release wrote is made today's
once, at the start, before it is read (`config/old_config.rs`): the one place that knows an
earlier format. 0.2.x and 0.3.x wrote no `service`, and their accounts get `onedrive`. The file is
written whole, mode `0600`, so comments and unknown keys are lost at the next write.

### 4.2 One owner

**Every change through one call.** `ConfigStore::update` re-reads the file, applies the change and
writes the result atomically, under one lock. A refused change, or one that changes nothing, writes
nothing. A check and the write it allows are one step, which the identity guard relies on (§6.2).

**What cannot be read is never overwritten.** A file that cannot be read or parsed *poisons* the
store for the life of the process. No account is loaded, every write is
refused, and `Accounts.LastError` names the file and the reason.

**Validation at load.** Accounts are checked in file order, and nothing is rewritten:

- an account with a malformed or repeated id is not loaded: it could name neither an object nor a
  directory;
- an account whose label, drive, root id or folder collides with an earlier account's is *held
  back*: loaded, but its folder is not brought up, and `LastError` names the collision. Folders
  collide when one is, is inside, or contains the other;
- an unknown `mode` loads as `read-only`, and is written back so at the next change;
- an unknown `secret_store` loads as it is, and is written back so: no secret is read and none is
  deleted, in either store, until a switch names a store (§9).

### 4.3 Where each account's files are

| What | Where |
|---|---|
| The configuration | `~/.config/k1drive/config.toml` |
| The store | `$XDG_STATE_HOME/k1drive/accounts/<id>/fuse.sqlite` |
| Cached profile, quota, last token's scopes and drive | `…/accounts/<id>/account.json` |
| The folder, as `config.toml` records it | `…/accounts/<id>/folder.toml` (§4.4) |
| Refresh token | the secret store: the Secret Service, or `…/accounts/<id>/refresh-token` (§4.4, §9) |
| The manual proxy's password | the secret store: the Secret Service, or `$XDG_STATE_HOME/k1drive/proxy-passwords/<key>` (§9, §12) |
| The folder's root id and drive | `user.k1drive.root`, `user.k1drive.drive` (§6.3) |
| Thumbnails | the freedesktop cache, keyed by file URI |

`accounts/<id>/` has mode `0700`, and goes whole when the account is removed. Losing the store
loses no file; what goes with it is in D36.

### 4.4 Refresh tokens

Each account's refresh token is kept in the secret store `config.toml` names (§9), under the
account's id (`account/secret.rs`). In the Secret Service it is an item of its own, with the
attributes `application=k1drive`, `kind=account-refresh-token` and `account=<id>`, labelled
"K1Drive: <email>", or "K1Drive refresh token" while the email is not known. In files it is
`accounts/<id>/refresh-token`, and goes with that directory. The access token stays in the
daemon's memory.

A Google Drive account's app registration has a secret, kept beside the token the same way: in
the Secret Service with `kind=account-client-secret`, labelled as the token with "(app
registration's secret)" after it; in files `accounts/<id>/client-secret`. Every word below about
an account's token holds for it: it is deleted with the token, by `Remove`, by the clean-up of an
account gone from `config.toml`, and by a switch of the store.

**An account gone from `config.toml`.** A token can outlive its account: an adding that fails
after storing it, with a secret store that then refuses the delete (§8.2), or an account taken out of
`config.toml` by hand. At every start, once the bus name is claimed, the daemon undoes what such an
account left, in the order `Remove` does (`daemon/manager/unowned_tokens.rs`):

1. its token is deleted from both secret stores: from the one not in use first, where a switch may
   have left it (§9), then from the one `config.toml` names. The directory stays until it is gone
   from both; a store that is not there has none;
2. its folder is given back as Forget leaves it (§7.2), by `accounts/<id>/folder.toml`: the
   account's own copy of its `[accounts.root]`, which every start keeps equal to `config.toml`'s.
   Only a folder whose directory still carries the recorded root id is given back, and only one
   no other account has;
3. its directory `accounts/<id>/` is removed.

Such an account is one with `accounts/<id>/` and neither an entry in `config.toml` nor a place among
the accounts the daemon runs. The secret store is not searched: another configuration's daemon may
keep its tokens in the same Secret Service. Its entry in Places goes the next time the window writes Places
([desktop.md](desktop.md) §4).

What cannot be done now waits for the next start, with a line in the journal, and the directory
stays as the record of it: a locked secret store (it is never unlocked, and a prompt is dismissed
unseen), a mount that still lies over the folder, Baloo not answering. A secret store or folder that
does not answer in 10 s waits the same way. Nothing is touched while `config.toml` cannot be read.

The price: an account taken out by hand loses its store, with its pins, conflicts and unsent
changes. The files in its folder stay.

## 5. On the bus

The interfaces are under `io.github.kartas39.K1Drive.`, and their members are in [desktop.md](desktop.md) §2.

- `/io/github/kartas39/K1Drive/Accounts`: `Accounts` and `Files`, and `DevTools` in a development build. It is
  also an `org.freedesktop.DBus.ObjectManager`, which announces the account objects for tools such
  as `busctl`. K1Drive's own clients follow `Accounts.List`.
- `/io/github/kartas39/K1Drive/Accounts/<id>`, one per account: `Account`, `Folder`, `Transfers`,
  `UploadQueue`, `Conflicts`, `LocalScan` and `ActivityLog`, and `TokenExport` in a development
  build.

## 6. Keeping accounts apart

Three checks, each where the wrong account could otherwise act.

### 6.1 Every listing cycle: the folder's drive is still the account's

Each listing cycle begins with the drive's id, `CloudDrive::read_drive_id` (OneDrive's
`GET /me/drive`), on the account's token (`listing/listing_cycle.rs`). It compares the drive with
the one the store records, or, when the store has none, with `drive_id` in `config.toml`. On a
mismatch nothing is listed, the folder stops, and the account records the drive its token reaches,
so a read-write account turns read-only.

An account with no drive recorded records it from its first read of the drive's id: first in the
folder's store, then in `config.toml`. A drive another account has is never recorded twice: the
cycle stops the folder instead, naming that account. Which of the three it is (the same drive,
another account's drive, a drive another account has taken) is decided by
`decide_drive_check` (`listing/listing_cycle/drive_check.rs`); the cycle around it asks, reads
and writes. Which account has a drive is `Config::find_account_with_drive`, the one look the
cycle, `ConfigStore::record_drive` and the sign-in's guard (§6.2) take.

### 6.2 At sign-in: an account is one drive, and a drive is one account

After the code exchange, and before the refresh token is stored, the daemon asks a drive opened
alone on the new token (`DriveConnection::open_alone`) for its id and who signed in, `read_drive_id`
and `read_identity` (OneDrive's `GET /me/drive` and `GET /me`, for the email; `account/attempt.rs`).
Every other account that may be signed in but has no drive recorded is asked for its own first. Then
one `ConfigStore::update` checks and records (`account/sign_in.rs`):

- this account has another drive: refused, "You signed in as a different Microsoft account; to
  connect that one, add a new account.";
- another account has this drive: refused, "This Microsoft account is already connected as …";
- an account that may be signed in to this drive has none recorded: refused, "try again";
- otherwise the drive is recorded, the refresh token stored, and the account signed in. A token
  the Secret Service does not take fails the sign-in, and the drive recorded is taken back.

A refused sign-in stores nothing, and `LastError` and the browser's page say why. The check fails
closed: a failed read of the drive's id refuses the sign-in. A failed read of who signed in does
not.

### 6.3 At registration: a folder belongs to one account

- **No nesting.** `Folder.Register` refuses with `Overlaps` a folder that is, is inside, or contains
  another account's folder, whether that one is up, held back or only recorded. Resolved paths are
  compared by component, and directories by device and inode. Every registration holds the
  registry's lock from this check to its end, so two cannot both pass it.
- **A folder remembers its drive.** The folder's directory carries `user.k1drive.drive`, written
  once the drive is known, where it carries none. A folder that carries another drive than the
  account's (any drive, for an account with none recorded) and is not empty is refused
  `ForeignFolder`, which says more than `NotEmpty`: it holds another account's files. An empty one
  has its stale drive taken off, so Remove, then Add, on an emptied folder works.
- **A hand-edited configuration** whose folders collide is held back at load (§4.2).

## 7. An account's folder

### 7.1 Register

`Folder.Register(path)` binds an empty folder to the account (`account_folder/folder_lifecycle/bring_up.rs`).
The path starts at `/`, or the call is refused `InvalidArgs`: the daemon's own working directory is
nobody's folder. The path recorded is the one the kernel resolves: no `..`, no symbolic link. It is
refused, before anything is touched, in this order:

1. the account is held back, or being removed: `Failed`;
2. the account is not signed in: `NotSignedIn`;
3. the account has a folder already, up or not: `AlreadyRegistered`;
4. the folder overlaps another account's: `Overlaps` (§6.3);
5. the folder carries another account's drive and is not empty: `ForeignFolder` (§6.3);
6. nothing is at the path, it is no directory, a symbolic link, or on a filesystem that fails the
   probe: `Unsupported`, with why ("no such folder" for the first); it is not empty: `NotEmpty`,
   whatever it carries. An account's forgotten folder is the user's plain files: it is taken again
   only empty (§7.2).

**The probe** (`k1drive_fs::probe`) checks that the filesystem keeps a sparse size and a `user.*`
extended attribute, on one nameless file. Every registration probes; a bring-up of the recorded
folder that carries one of our root ids takes it as it is, full of its files, and does not probe it
again (§7.2).

**The root id** is a random UUID in `user.k1drive.root`. A folder keeps the one it has, so that a
registration made again after a failure, or a start, names the same folder.

The folder then comes up: kept out of Baloo ([desktop.md](desktop.md) §9), marked with the drive,
recorded in `config.toml`, and its sync started, which mounts it ([sync.md](sync.md) §9). A
registration that fails leaves nothing recorded.

### 7.2 Bring-up, Refresh and Forget

- **At the start**, a recorded folder is brought up without the sign-in check: the mount shows its
  names, and its sync says what it lacks. Only here is a folder that is not empty taken: the one
  `config.toml` records, carrying one of our root ids. A bring-up that fails says why in `LastError`; the next
  start and `Folder.Refresh` try again.
- **`Folder.Unregister`** (Forget) stops the sync, takes the mount off, gives the backing directory
  its write bits back, removes the store, and takes off the Baloo exclusion this daemon added. The
  folder is a plain directory again, with the downloaded files and the user's own, and is
  registered again only once it is empty (§7.1). Unsent changes stay only on this computer: a
  client asks first, and says how many with `UploadQueue.UnsentCount`.
  It removes `folder.toml` first (§4.4); if that fails, Forget is refused with `Failed` and
  nothing changes.

### 7.3 What a folder is made of

`SyncService` (`account_folder/`) holds the parts of one account's folder and the handles they
share (the state the bus reads, the `Report`, the transfer pool), gives each part out, and does
nothing itself. Every part but `AccountSection` holds the account's span, and every method of it
that is not private runs in that span ([README.md](README.md), "The log").

| Part | Its state | Changed by | On the bus | Fields of `SyncSnapshot` it writes |
|---|---|---|---|---|
| `FolderLifecycle` | what the folder is (`Folder`: absent, down, or up with its sync running or stopped), under the folder's lock; the published folder; the start or stop under way; the daemon's end | its own methods alone: `Folder` only behind its two doors, `change` and `hold_folder` | `Folder.Register`, `Unregister`, `Refresh` | `folder.*` and `cycle.sync_trouble`, at each publish; at a Forget, `cycle.*` and `local.*` back to 0 |
| `SyncSettings` | the ignore list in memory, the pause as shown and its timer, the account's run settings and the hold (`Running`) | its own methods; the registry tells it the hold's settings | `Folder.Pause`, `Resume`, `SyncAnyway`, `SetIgnorePatterns`, `SetThumbnails`, `SetFreeSpaceReserve` | `settings.*` and `pause.*` |
| `FileCalls` | the restores of a version whose request is in flight | `RestoreRevision` alone begins one | `Files` (`Hydrate`, `Dehydrate`, `ItemState`, `Pin`, `Unpin`, `FreeUp`, `WebUrl`, `Revisions`, `RestoreRevision`, the account's share of `Menu`), `Folder.FreeUpSpace` | `local.pinned_count` and `local.pinned_bytes` (and so does the lifecycle's start) |
| `UnsyncedItems` | none | — | `UploadQueue`, `Folder.Skipped` | none |
| `FolderActivity` | none | — | `ActivityLog`, `Conflicts` | none |
| `AccountSection` | none of its own: `config.toml` is the `ConfigStore`'s (§4.2), `folder.toml` is `config::folder_record`'s | — | none | none |

The rest of `SyncSnapshot` is written by the running sync's parts, the `Report`, the pool's
observer, and `TotalsTask` (`status::totals`), the task that counts the queue's totals for as long
as the account lives.

- **The parts read the folder, the lifecycle changes it.** The lifecycle publishes the folder
  after every change on a `watch` channel (`PublishedFolder`: the record, the mount, the store,
  the running sync's handles). `SyncSettings`, `FileCalls` and `UnsyncedItems` each read the
  folder as last published, once a call, and take no lock of it. The folder's lock is taken for
  writing only by `change` and `hold_folder`, and for reading by `refresh`, `follow_account`,
  the retry of a take-down, and the plan's lease while a step changes the folder.
- **The lifecycle takes what a start needs from the others**: the run settings and the ignore
  list from `SyncSettings`, then shows the pins and the pause after its publish. The restores in
  flight are one count for the account's life, which `FileCalls` begins and the lifecycle reads
  at the switch to read-only (§10).
- **`AccountSection` is the folder's one way into `config.toml`**: every read and write of the
  account's section by a part goes through it. Around it, the start's `DriveRecord` writes
  `drive_id` from the listing, and the account writes its own fields: its mode
  (`account/mode.rs`), its sign-in (`account/sign_in.rs`) and the app registration's change
  (`account/app_registration_change.rs`).

## 8. Adding and removing

### 8.1 The app registration

Each account signs in with an app registration in Microsoft Entra, at
`https://login.microsoftonline.com/<tenant>/oauth2/v2.0/`. The flow is `k1drive-oauth`'s (PKCE,
the loopback listener, the token endpoint, device codes, the token manager); Microsoft's values, the
authority, the scopes and what a granted scope says, are `k1drive-onedrive`'s `sign_in`
([cloud-services.md](cloud-services.md) §3.3). K1Drive ships its own (`DEFAULT_CLIENT_ID`) at
`common`, so signing in needs nothing from the user. An account added with a registration of its own
keeps it as `client_id` and `tenant` (absent: `common`), and every sign-in and refresh uses it. A
refresh token is bound to the client ID it was made for.

A client ID is a GUID. A tenant is letters, digits, `.` and `-`: a tenant ID, a domain,
`organizations` or `consumers`; empty, or `common` in any case, is `common`. A tenant needs a client
ID. Two empty strings, or `DEFAULT_CLIENT_ID` at `common`, mean K1Drive's own. The rule is
`k1drive_dbus::app_registration`: the daemon refuses what breaks it, and the window says so as it
is typed, each in its own words.

**A change** (`Account.SetAppRegistration`) answers the URL of a sign-in with the new registration;
`SetAppRegistrationWithDeviceCode` answers a device code instead (§8.4). Nothing changes until that
sign-in reaches the account's own drive: another drive is another OneDrive, and is refused. A
Google Drive account's registration is a client ID and its secret, with no tenant:
`Account.SetAppRegistrationWithSecret(client_id, client_secret)` changes it, and stores the new
secret with the new token, the old one put back if that fails ([google-drive.md](google-drive.md)
§4); `SetAppRegistration` is refused for it, as `SetAppRegistrationWithSecret` is for OneDrive. Then, under the token manager's refresh lock:

1. `client_id`, `tenant` and `login_hint` are written to `config.toml`;
2. the new refresh token is stored; if the Secret Service refuses it, `config.toml` is written
   back;
3. the account takes the new registration and token, and `Account.AppRegistrationChanges` rises.

The caller of a change waits for that rise, or for `LastError`: not for `ClientId`, which a Google
Drive account signed in again with the client ID it has and another secret keeps.

A daemon that stops between 1 and 2, or a write back that fails too, leaves the old registration's
token under the new one: the next start's refresh fails, and signing in again mends it. On success
the account keeps its folder, pins and unsent changes. A daemon of 0.2.4 or before drops the two
keys; **Change…** gives them back.

### 8.2 Add

An account is added only by signing in. `Accounts.SignIn(client_id, tenant, mode)` starts a sign-in
for a new account, with that registration (§8.1) and the mode the user chose (§10). It answers a
number and the URL to open; `Accounts.SignInWithDeviceCode`, with the same arguments, answers a
number and a device code (§8.4). `Accounts.SignInToService(service, client_id, client_secret,
mode)` does the same for the account of another service: for `google-drive`, with the person's
own client and its secret ([google-drive.md](google-drive.md) §7.4). The window asks the mode first; `k1drivectl account add` needs
`--mode`. `SignIn` is refused `InvalidArgs` for what is no app registration or mode, and `Failed`
when `config.toml` cannot be read or the listener cannot be bound.

The manager runs the sign-in (`daemon/manager/sign_in.rs`): the loopback listener, the URL with the
mode's scopes, the wait for the browser, the code exchange, and which drive this is. Until that
succeeds, and the drive is no other account's, nothing of the account exists: no id, no entry, no
directory, no token, no object on the bus. There is one such sign-in at a time; a new `SignIn` ends
the running one.

`Accounts.SignInFinished(sign_in, outcome, message, account)` ends every sign-in: `signed-in` with
the new account, `cancelled`, `already-added` with the account that has the drive (§6.2), or
`failed` with why, an expired device code's included. `Accounts.CancelSignIn` is never refused and waits for nothing.

**The account is made** under the manager's `changing` lock:

1. the identity guard (§6.2), and the entry it allows, in one write of `config.toml`;
2. the account is built, its token stored and its session signed in (A31);
3. the account is listed and put on the bus, and `SignInFinished` is sent.

A step that fails takes back what the steps before it made. The entry is written before the token,
so a daemon that stops in between leaves a signed-out account anybody can see, sign in or remove,
never a token no account owns. A token the secret store stored but then refuses to delete stays,
and so does `accounts/<id>/`: the next start that finds the secret store open deletes both (§4.4).

**The label** is the email, or the first free one of `<email> 2`, `<email> 3`, …. With no usable
email it is `Personal`, `Personal 2`, …. Only the drive decides whether an account is added already.

### 8.3 Remove

`Accounts.Remove(account)` runs under the manager's `changing` lock:

1. the folder is forgotten as Forget does it (§7.2), and no folder is registered or brought up for
   the account from then on;
2. the account is signed out: a running sign-in is given up, and the refresh token and the cached
   profile are deleted;
3. the account is taken out of `config.toml`;
4. its token is deleted from the secret store not in use too, where a switch may have left it
   (§9), then `accounts/<id>/` is deleted. While that store does not delete the token, the
   directory stays, as the record by which a start deletes it (§4.4); the account is removed all
   the same;
5. the account's objects leave the bus.

Remove is never refused for unsent changes: the caller warns first, with
`UploadQueue.UnsentCount`. The folder keeps what is on this computer, as after a Forget.

If step 2 or 3 fails, the account stays an account, removable again. What the earlier steps did
stays done: the folder stays forgotten, and after step 2 the account is signed out. The refusal
says what was done.

### 8.4 A sign-in with a device code

A sign-in with a device code (RFC 8628) is for a computer with no browser at hand, such as over
SSH. The person signs in on any device, at the address Microsoft gives, with the code it gives. The
methods ending in `WithDeviceCode` start one wherever a sign-in in the browser starts: adding an
account (`Accounts.SignInWithDeviceCode`), signing in again (`Account.BeginSignInWithDeviceCode`),
the switch to read-write (`Account.SetModeWithDeviceCode`) and a change of app registration
(`Account.SetAppRegistrationWithDeviceCode`). Each answers the code, the address and how many
seconds the code works; where no sign-in is needed, empty strings and 0.

The daemon asks `<authority>/devicecode` for the code with the scopes the sign-in in the browser
would ask, then polls `<authority>/token` at the interval Microsoft gives
(`k1drive_oauth::device_code`): slower when asked to slow down, and up to a minute apart while
Microsoft cannot be reached. The tokens it ends with go where the browser's go: the drive checks
(§6.2), then the account made (§8.2), the mode (§10) or the registration (§8.1). A code that
expires, a sign-in the person declined, or any other refusal ends the sign-in with `LastError`, or
`SignInFinished`'s `failed`, saying why; `CancelSignIn` ends it as it ends the browser's. When
Microsoft gives no code, the method is refused with `Failed` and why: an app registration of one's
own needs "Allow public client flows" (AADSTS70002).

A device code cannot be pinned to the account: Microsoft takes no email to fill in. The drive
checks after the sign-in refuse another Microsoft account, as they do for the browser's.

## 9. The secret store

The refresh tokens (§4.4) and the manual proxy's password (§12) are kept in one of two stores, as
`config.toml`'s `secret_store` says (`account/secret.rs`):

- `secret-service`, the default, and what a missing key means: the desktop's own, over the session
  bus: KWallet, GNOME Keyring. With none on the bus at a start, the accounts wait for it (§9.1),
  and a sign-in is refused meanwhile, saying to open the wallet or switch to files;
- `files`: a file for each secret, in the state directory (`account/secret_file_store.rs`): an
  account's token is `accounts/<id>/refresh-token`, and the manual proxy's password is
  `proxy-passwords/<key>`, one file for each login, `<key>` the SHA-256 of the proxy's address
  and user name. Each file has mode `0600`, in a directory of mode `0700`, and is written through
  a temporary file and a rename: a crash leaves the secret before or after, never part of one.

An account whose secret is a password, a Nextcloud account's app password, is kept in the Secret
Service only: a password opens the whole account and ends only when the person withdraws it. A switch
to `files` is refused while there is such an account, and adding one is refused with `files`. With a
`config.toml` edited by hand to say both, the account's secret is neither stored in the files nor read
from them. With the password the address of the server it was made at is kept: where `config.toml` names
another server, or a service that does not sign in with a password, the password is not used, and the
person signs in again. One kept by a version that did not keep the address gets that of the server it
is first read for, and is used only once the store kept the address with it.

**The Secret Service is spoken to over one connection** to the session bus, the store's own, made by
the first operation and kept (`SecretServiceStore`). Every operation starts by reading the service's
`Collections` and goes on only once that is answered (`account::secret::reach_secret_service`):
GNOME Keyring may take a program's first call before it has made the program its client, and that
call, unless it needs no client, crashes the keyring or is answered that there is no collection.
`tests/gnome-keyring/run.sh` makes that happen every time, and puts each operation through it;
`tests/kwallet/run.sh` puts each through KWallet. A plain session, in which secrets go over the bus,
is opened by each operation that reads, stores or deletes one, and closed with it. On KeePassXC, an
answer remembered in its access dialog holds while both the daemon and KeePassXC run: KeePassXC
keeps it for the connection.

The daemon never chooses by itself: a machine without a desktop, which as a rule has no Secret
Service, is switched to files once, before its first sign-in
([the user guide](../user-guide.md#without-a-desktop)). Each secret is looked for in the store
named at the moment it is needed.

**A value this version does not know**, such as `file` typed by hand, names neither store
(`SecretStoreSetting::Unknown`, `account::secret::NoStore`). The file is not poisoned: the accounts
load and are shown, signed out, but no secret is read from either store, none is stored, and
nothing is deleted from either: no clean-up of the store not in use, none of the tokens no account
owns, and `Accounts.Remove` is refused before its first step. `Accounts.SecretStore` is the value
as it is, and `Accounts.LastError` and `k1drivectl status` say what to do:
`secret_store = "file" in config.toml is not known: choose the store your sign-ins are in:
k1drivectl settings secret-store files on a machine without a desktop, or secret-service on a
desktop`. A switch from there asks the store it goes to whether it answers, as every
switch does (step 1 below), then writes it and nothing else: no store was in use, so none is
cleared and no account signed out. The accounts and the proxy's password are then
read from the store named, as at a start, and the next start clears the other.

`Accounts.SetSecretStore` takes `secret-service` or `files`, through
`k1drivectl settings secret-store`; `Accounts.SecretStore` says which is set. The same store
changes nothing. The running daemon's store changes only so: a `config.toml` that says another
meanwhile, edited by hand or written by a switch whose write failed after the rename, is written
back with the store in use at the next write of the file. Another, under `changing` (`daemon/manager/secret_store_switch.rs`):

1. this configuration's secrets are deleted from the store it goes to, where an earlier switch
   may have left them, so that it starts clean: no stale password is taken for one to give again.
   A store that does not answer refuses the switch, whatever there is to delete: a Secret Service
   that is not there may still keep them, to give them when it answers again. So does one that is
   locked, or does not delete them. Nothing changes then;
2. every account is signed out, and signs in again. The sign-out asks no store, so it cannot
   fail: the token stays where it is until step 5, and a token being refreshed meanwhile is
   stored first. Each account stays held until step 3 is done: no sign-in stores its token and
   no refresh starts, so none puts a token in the store being left, or reads one there and
   stores the next in the other;
3. `config.toml` takes it: every secret goes to the new store from now on;
4. the manual proxy is gone through without its password, as at a start before the password is
   read, until it is given again. A password the start was still reading from the store left is
   dropped when it comes;
5. this configuration's secrets are deleted from the store left.

Nothing moves from one store to the other. The reply says what to do now: sign in again, give the
proxy's password again, and what was not deleted, and why. The journal says the same. A Google
Drive account gives its app registration's secret again too: its sign-in finds none, and says to
change the app registration with the same client ID and secret.

*This configuration's secrets* are the token of every account it runs, `config.toml` has or keeps
a directory of, and the manual proxy's password. They are deleted by name, never searched for,
like the tokens no account owns (§4.4); from the files, which are this configuration's alone,
every proxy password goes as well, of whatever login. Nobody is asked for a password: a locked
store keeps them, and so does one that does not answer in 10 s. KWallet before 6.30 says of a wallet
that the login opened that it is locked, so KWallet's own `isOpen` is asked too, and such a wallet
counts as open (`account::secret::kwallet`). If the person has turned that question on, KWallet then
asks whether to allow the access; it names KDE, not K1Drive. The question stays on the screen after
the 10 s, and an answer that allows it lets the next delete through. KWallet 6.29 has no `isOpen`:
there the wallet counts as locked until a program has asked for it to be opened.

**The store not in use holds none of them.** What a switch could not delete from the store it
left, or a stop in the middle of one left there, every start deletes, beside the clean-up of the
tokens no account owns and before it (`AccountManager::clear_store_not_in_use`):

- from the files, everything: every account's token, and every proxy password, of whatever login.
  They are in this configuration's own state directory, so they are no one else's, and no secret
  in plain text outlives a start;
- from the Secret Service, the accounts' tokens alone: their ids are this configuration's. A
  proxy password there may be another configuration's with the same login, so only a switch,
  which knows it was this one's, deletes it from there. What may be left is in the wallet, never
  in a file.

A store that is not there, as the Secret Service on a machine without a desktop, is passed by
quietly; a locked one waits for a start that finds it open.

Every switch the daemon makes is counted: a proxy password the start was reading when one came is
dropped, though another switch came back to the store it was read from.

`Accounts.Remove` and the clean-up of the tokens no account owns delete an account's token from
both stores, and keep `accounts/<id>/`, the record of it, until it is gone from both (§4.4, §8.3).
A proxy password of a login no longer kept that a failed clean-up left in the Secret Service
stays there: the person's own password, in their own wallet, after two failures in a row.

### 9.1 Before the wallet

At login the daemon may start before the Secret Service is on the session bus: KWallet's comes
when the person opens it. So the start asks the store first what of it is missing
(`SecretStore::missing`), and asks nothing else of a store that is missing. Files never are. Of
the Secret Service, none of the questions starts it:

- **The store**, when `org.freedesktop.secrets` has no owner and the bus cannot start one for it
  (`ListActivatableNames`, as for GNOME Keyring). One the bus can start is asked nothing more: it
  makes its default collection when one is first needed.
- **Its default collection**, when the owner's alias `default` is no collection (`/`), as
  KWallet's before any wallet is made. Then only the restore of an account that was signed in
  (its `account.json` is there) waits for the collection that may keep its sign-in. The account is
  shown signed out meanwhile, as on any start that finds no sign-in kept, with nothing of its
  cache, and nothing of it is refused. Every other account is restored as at any start, and the
  rest of the start goes on. A sign-in, a new account's or one of those, goes on as with any store:
  `SecretStore::exists` finds no secret, and the store makes the collection when the token is
  stored, with its own prompt. When a collection is the default one, each account signed out
  with its `account.json` there is restored as at a start.

The move from KOneDrive, which runs before the daemon, waits for the wallet itself when it has a
sign-in to move ([packaging.md](packaging.md) §8.6).

When the store is missing (`daemon/manager/secret_service_wait.rs`):

- each account loads waiting: `Account.State` is `waiting-for-secret-service`, and
  `Folder.Overall` is `offline` for the reason of the same spelling. Its name, email and quota are
  `account.json`'s, which needs no store, and go if the wait ends signed out. Its folder comes up
  as at any start, the files already on the device there; nothing syncs, as for an account not
  signed in;
- a sign-in, a new account's too, a sign-out, a switch of the mode, a change of the app
  registration, a token export and `Accounts.Remove` are refused: `waiting for the system's
  wallet, where the sign-ins are kept: open the wallet, or keep the secrets in files (k1drivectl
  settings secret-store files)`. `Accounts.SetSecretStore` is not: a switch to files signs the
  accounts out, which ends their wait. The window offers none of them meanwhile: no Sign In, and
  the app registration's Change… and Disconnect This Account… are turned off;
- the manual proxy's password is not read, and the start's clean-ups (§4.4, "The store not in
  use") do not run.

The daemon waits for the name's owner (`NameOwnerChanged`) and for a collection the owner makes
or changes (`CollectionCreated`, `CollectionChanged`), which may be its default one now, with no
bound; it listens first, then asks again at each, so that a change between the two is not
missed. When the store comes, with no restart and under `changing`, each account still waiting is
restored as at a start, then the proxy's password is read and the clean-ups run; a store that
comes with no default collection defers the restore of the accounts signed in, as above. A
folder that was up starts syncing, as after a sign-in. An account a switch to files signed out
meanwhile is left as it is.

## 10. The mode

Every account has a mode, `read-only` or `read-write`, in `config.toml`. A new account has the one
chosen as it was added (§8.2). What the mode does to the folder is in [writes.md](writes.md) §2.
The account's side (`account/mode.rs`):

- **The mode it runs in.** `Account.Mode` is `read-write` only while `config.toml` says so and
  records a drive, the account's last token reached that drive, and that token was granted
  `Files.ReadWrite`. The scopes and the drive are kept in `account.json`. Otherwise the account runs
  read-only, and `LastError` says why.
- **Why it may not write** is decided in one place, `decide_writes_refusal`, the first that
  holds: `config.toml` cannot be read; it records no drive; the token reaches another drive
  (before the grant: signing in again cannot cure it); the token was not granted
  `Files.ReadWrite` (before the drive: a sign-in that grants writes sees the drive too); the
  drive has not been seen yet. `LastError` says it while the account is signed in, and the
  folder holds its sending by the same rule ([writes.md](writes.md) §2.1). A file that cannot be
  read refuses any account (fail closed); `LastError` says so only of one it last read as
  read-write.
  A read-only request answered with a token that can write is said in `LastError` too (F66), but
  it is no refusal: the account is read-only already.
- **The scope.** Read-only asks for `Files.Read User.Read offline_access`, read-write for
  `Files.ReadWrite User.Read offline_access`. A refresh asks by the mode the account runs in, with
  `.All` where the grant has the consent to reach all files (below); the sign-in that adds an
  account, by the mode chosen. A read-only request answered with a token that can write is used to
  read only (F66).
- **The consent to reach all files** (`account/all_files_consent.rs`,
  [account-drives.md](account-drives.md) §4): an organization's account reaches only its own files
  with the scopes above; Microsoft's consent to `Files.Read.All` (`Files.ReadWrite.All` read-write)
  reaches every file the person can open. `Account.AllFilesConsent` says where it stands, from the
  kind, the mode and the grant; `Account.BeginAllFilesConsent` asks for it with a sign-in pinned to
  the account, as the switch to read-write (`account/grant_request.rs`), and only its grant for the
  account's own drive is taken. Nothing of it is written to `config.toml`. Given, the folders
  shared with the account and added to its files sync ([shared-folders.md](shared-folders.md)
  §3.10); refused ("Need admin approval"), the account syncs as before, and its shared folders say
  `not-granted`. Personal accounts and Google Drive accounts need none.
- **To read-write**, `Account.SetMode` answers the URL of a sign-in pinned to the account: the
  password asked again, the email filled in. `SetModeWithDeviceCode` answers a device code
  instead, which cannot be pinned; the drive checks refuse another account (§8.4). Only a grant of `Files.ReadWrite` for the account's own
  drive stores the token and writes `mode = "read-write"`. Anything else changes only `LastError`.
- **To read-only** needs no sign-in: the next refresh asks for `Files.Read`. With changes unsent,
  the switch waits for them unless forced ([writes.md](writes.md) §2.3).
- **The mode is the user's choice**, for any account. `write_test_drive_ids` only limits what a
  development build's `TokenExport.ReadWrite` hands out.

## 11. The clients

The window, the tray and `k1drivectl`'s choice of account are in [desktop.md](desktop.md) §3 to
§5.

## 12. The proxy

One setting for the whole app, beside the hold's, set in the window's Settings and with
`k1drivectl settings proxy`:

- `system`, the default: what the system's settings say for each host;
- `none`: every connection goes direct;
- `manual`: every connection goes through one proxy of the user's: `http://`, `https://` (TLS to
  the proxy) or `socks5://` (the proxy resolves the names), with a host and a port and nothing
  else, and the login it asks for, if any: a user name and a password, sent as HTTP Basic, or as
  SOCKS5's user name and password.

`config.toml` keeps `proxy` (`system`, `none` or `manual`) and the manual proxy: `proxy_address`,
and `proxy_user_name` for one with a login. Both stay while `system` is chosen, so that Manual
takes them again; `none` keeps the address and forgets the login, its user name and its password,
so that no password is left behind for a proxy no longer used: the user name goes from
`config.toml`, and the password from the secret store once the connections go direct. A password
the secret store cannot delete stays there, with a warning in the journal. In the Secret Service it
is removed by hand in KWallet Manager or Seahorse: the item "K1Drive: the proxy's password" whose
`proxy` and `user` attributes are the forgotten login's, since every proxy password has that label.
The login it belonged to is forgotten, and no later choice deletes it. The password is the secret
store's alone (§9): in the Secret Service, an item with `application=k1drive`,
`kind=proxy-password`, `proxy=<address>` and `user=<user name>` (`daemon/manager/manual_proxy.rs`);
in files, `proxy-passwords/<key>`. It comes in as an argument of `SetManualProxy`, and is never in
`config.toml`, a property, a signal, the journal or a refusal. A value that cannot be read, or
`manual` with no usable address, reads as `system`, with a warning.

`Accounts.SetProxy` takes `system`, `none` or `manual`. `Accounts.SetManualProxy` takes the
address, the user name and the password, two empty strings for none, and goes through them; an
empty password is the one kept for the same address and user name. A new password goes into the
secret store first, then `config.toml` takes the address and the user name, then the proxy is gone
through, and only then is the password of the login before deleted, so that a secret store that
asks to be unlocked for it holds up no connection. A step that fails leaves what is set as it was: a new
password for the same address and user has the one it replaced put back. `Accounts.Proxy`,
`ProxyAddress` and `ProxyUserName` say what is set, in one change. An address with a login
in it is refused without being repeated. NTLM and Kerberos are not supported.

At the start the password is read from the secret store beside the rest, so that a secret store that
asks to be unlocked holds nothing up. Until it comes, the proxy is gone through without one; a
secret store that has none, or cannot be read, leaves it so, with a warning. The password is no
account's: the cleanup of tokens no account owns (§4.4) passes it by. A switch of the secret store
deletes it, and it is given again (§9).

The crate `k1drive-proxy` holds the parts. The daemon has one of each, made at the start; every
connection of the daemon is made through them, and the window makes none to the network.

- **`ProxyResolver`**: the setting, and what the system said for each host lately; it answers
  whether a URL goes direct or through which proxy. A change is written to `config.toml` first,
  under `changing`, then taken by the resolver.
- **`HttpClient`**: the one client of every account's drive and notification socket, every
  sign-in, and the check for a new version (§13). It holds one `reqwest::Client` for each answer,
  each with its own pool, so a connection made through one proxy never carries a request meant for
  another route. Each try of a request asks the resolver first: a change counts from the next
  request, and one under way ends on its own connection. They are built alike, with a bound on
  making a connection only: each request sets its own bound, on the whole request for a call and on
  each piece of the body for a download. No redirect is followed: a request's token never goes on
  to where one leads. Downloads and thumbnails follow theirs in their own code, through the new
  host's answer.

**The system's settings.** The desktop portal is asked, on the session bus, with
`org.freedesktop.portal.ProxyResolver.Lookup` for `scheme://host:port/` only: a path or a query
may hold a token. The question waits at most 5 s. The answer for a host is kept 60 s, and
forgotten at a change of setting. The first entry K1Drive can use is taken: `direct://`,
`http://`, `https://`, `socks://`, `socks5://` or `socks5h://`, with the scheme's own port when it
names none. `socks4://` and another scheme are skipped. An entry's login
(`scheme://user:password@host:port`, as GNOME's resolver puts the one of its settings) is given to
that proxy. Where the portal does not answer (no session bus, no portal, an error, or nothing in
5 s), `https_proxy`, `http_proxy`, `all_proxy` and `no_proxy` of the process stand for the system's
settings, read as curl reads them: the name in small letters first, then in capitals, one set to
nothing counting as not set, and a login in an address given to that proxy. Nothing usable from
either goes direct, with a warning once per host. No desktop's
own files are read, and no libproxy is linked: what the portal reads on each desktop is in
[the user guide](../user-guide.md#connect-through-a-proxy).

**The notification socket** ([sync.md](sync.md) §5.2) is opened with the drive's client: its
handshake is an HTTP request, upgraded to a websocket, so it takes the same proxy as every other
request to its host (#209). A change of setting renews it at once, the new socket first.

## 13. The check for a new version

The daemon asks the package site ([packaging.md](packaging.md) §6) for K1Drive's latest release as
it starts, then once a day, and an hour later when it did not answer, through its `HttpClient` and
so through the proxy set, with its user agent `k1drive/<version>`; nothing is downloaded. It asks
`latest.json` at the site's address, which `release_check` takes from `packaging/repository/address`
at build time, as the packages' configuration of the repository does. The release writes the file:
GitHub's form of a release, its `tag_name` and `html_url` alone. The check cannot be turned off: it
is one request a day, and each release is told once. A release newer than the daemon's own version
is `Accounts.NewerRelease` (its version and its page). The window tells it once as a notification
and in its sidebar ([desktop.md](desktop.md) §4); `k1drivectl status` says it on a line of its own.
The daemon of a test asks nothing (`Options::latest_release`); the check ends with the accounts
manager.

## 14. Known limits

Recorded in [`../limitations/`](../limitations/README.md):

- a move between two accounts' folders is a download, a removal and an upload (F124);
- "Open in OneDrive" opens under whichever personal account the browser is signed in to (F295);
- while a Secret Service prompt is open at the end of a sign-in, other account changes wait (A31);
- consent to write stays with Microsoft after an account turns read-only (F66).
