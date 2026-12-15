# Several accounts

`konedrived` holds several OneDrive accounts at once, each with its own sign-in and its own folder.
This document says what an account is, where its files are, what keeps two accounts apart, and how
an account is added and removed. One folder's sync is in [sync.md](sync.md), the mount in
[mount.md](mount.md), what the access mode does to the folder in [writes.md](writes.md) §2, and the
D-Bus API, the window and the tray in [desktop.md](desktop.md).

## 1. What the user sees

- Several Microsoft accounts, personal or work or school, each with its own folder, Places entry,
  history and conflicts. The window shows one at a time; the tray has an icon for each, or one for
  all ([desktop.md](desktop.md) §4, §5).
- Each account is read-only or read-write, as the user chose when adding it (§10).
- A Microsoft account is connected once. Signing an account in as another Microsoft account is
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
| Drive | the Graph drive id: the account's identity (§6) |
| Mode | `read-only` or `read-write` (§10) |
| Origin | `added`, or `migrated` from version 1 (§9) |
| Folder | at most one registered folder (§7) |

The id names the account's D-Bus object, its state directory and its Places entry; nobody types
it. The label starts as the account's email (§8.2) and can be renamed. It is 1 to 40 characters,
with no `/` or control character, unique whatever the case, and never 12 hexadecimal digits, so it
is never taken for an id. The rule of the label itself is `konedrive_dbus::account_label`; whether
another account has it is the configuration's to say (`config::check_label`). The daemon, the
window and `konedrivectl` each put what is wrong into their own words. Nothing on disk is named
after it. The drive is recorded at the first
sign-in or the first read of the drive's id, and never changes.

Accounts keep the order in which they were added, in every list.

## 3. One daemon, several accounts

### 3.1 The parts

```text
konedrived
 ├─ ConfigStore ────── config.toml: one owner, one lock, every change through it
 ├─ Registry ───────── the accounts' folders as they see each other; the hold's settings
 │                     and the machine's conditions, told to every account
 ├─ ProxyResolver ──── the proxy every connection of every account goes through (§12)
 ├─ AccountManager ─── /org/konedrive/Accounts: Accounts, Files, ObjectManager
 │    └─ Account <id> ── /org/konedrive/Accounts/<id>: Account and the folder's interfaces
 │         ├─ AccountService  sign-in, tokens, its Secret Service item, its drive, its mode
 │         └─ SyncService     its folder: registration, mount, sync, pins, thumbnails, Baloo
 └─ watchers ───────── the network, and power and metering
```

`AccountManager` (`daemon/manager.rs`) alone adds and removes accounts. Its lock `changing` runs
the making of an account, `Remove`, the hold's settings and the proxy one at a time. Each account has its own
mount, store, transfer pool, listing and plan's task, so a fault in one account takes down only
its own folder ([sync.md](sync.md) §9).

### 3.2 The start

Every object a client may call is on the bus before the bus name is claimed
(`daemon/startup.rs`):

1. The daemon stops if `org.konedrive.Daemon` has an owner, or if another daemon holds
   `config.toml.lock`. It keeps the lock while it runs: two daemons could each migrate one file.
2. `config.toml` is loaded, and migrated if it is version 1 (§9).
3. A migration's files that are still to move are moved, and so are keys of an older layout
   (§4.1).
4. Each account is loaded in file order: its session is restored, and its folder taken up but not
   brought up yet. `Folder.State` reads `waiting`.
5. Every object is exported. Only then is `org.konedrive.Daemon` claimed.
6. Every folder is brought up, one after another: mounted, and its sync started. A panic in one
   leaves that folder down, saying so, and the next is brought up all the same.
   Beside it, what accounts no longer in `config.toml` left is undone (§4.4).
7. The watchers of the network, power and metering start. When a task the daemon needs ends, it
   exits with a failure, and systemd starts it again ([packaging.md](packaging.md) §3).

### 3.3 Which account a path belongs to

The calls of `org.konedrive.Files` take a path, because Dolphin and `konedrivectl` know a path, not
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
config_version = 2

[[accounts]]
id = "3f9a1c0e5b7d"
label = "ann@contoso.com"
service = "onedrive"
mode = "read-only"
origin = "added"
drive_id = "D1A2B3C4"
login_hint = "ann@contoso.com"
client_id = "0f8fad5b-d9cb-469f-a165-70867728950e"   # its own app registration (§8.1)
tenant = "contoso.onmicrosoft.com"                    # absent: common

[accounts.root]                 # absent while the account has no folder
path = "/home/ann/OneDrive"
id = "1c2e4f5a-0b3c-4d5e-8f60-71829a3b4c5d"   # the folder's user.konedrive.root
source = "onedrive"
baloo_excluded = true
```

`service` is the cloud service the account is at: `onedrive`, the only one built
([cloud-services.md](cloud-services.md) §8.1). An account written without it reads as `onedrive`,
and has it from the next write on. The other keys are absent until set (`config/model.rs`), and each
is described where it is used:

- at the top: the automatic hold, `pause_on_metered` and `on_battery` ([writes.md](writes.md)
  §6.3); the proxy, `proxy`, `proxy_address` and `proxy_user_name` (§12); `[transfers]` ([mount.md](mount.md) §5);
  `write_test_drive_ids` (§10);
- in an account: `ignore` and `machine_name` ([writes.md](writes.md) §3, §5), `thumbnails`,
  `free_space_reserve_gb` ([pinning.md](pinning.md) §3), `paused_until`, `read_only_wanted`
  ([writes.md](writes.md) §2.3), and `legacy_token` and `migrate_files` during a migration (§9);
- in `[accounts.root]`: a missing `source` reads as `local`, and such a folder is never brought up.

At the start, keys of an older layout move: an account's own hold settings to the top, the
strictest winning, and a top-level `client_id` to the accounts (§8.1). The file is written whole,
mode `0600`, so comments and unknown keys are lost at the next write.

### 4.2 One owner

**Every change through one call.** `ConfigStore::update` re-reads the file, applies the change and
writes the result atomically, under one lock. A refused change, or one that changes nothing, writes
nothing. A check and the write it allows are one step, which the identity guard relies on (§6.2).

**What cannot be read is never overwritten.** A file that cannot be parsed, has a bad
`config_version`, or was written by a newer version *poisons* the store for the life of the
process, and so does a migration whose writes failed. No account is loaded, every write is
refused, and `Accounts.LastError` names the file and the reason.

**Validation at load.** Accounts are checked in file order, and nothing is rewritten:

- an account with a malformed or repeated id is not loaded: it could name neither an object nor a
  directory;
- an account whose label, drive, root id or folder collides with an earlier account's is *held
  back*: loaded, but its folder is not brought up, and `LastError` names the collision. Folders
  collide when one is, is inside, or contains the other;
- an unknown `mode` loads as `read-only`, and is written back so at the next change.

### 4.3 Where each account's files are

| What | Where |
|---|---|
| The configuration | `~/.config/konedrive/config.toml` |
| The store | `$XDG_STATE_HOME/konedrive/accounts/<id>/fuse.sqlite` |
| Cached profile, quota, last token's scopes and drive | `…/accounts/<id>/account.json` |
| The folder, as `config.toml` records it | `…/accounts/<id>/folder.toml` (§4.4) |
| Refresh token | the Secret Service (§4.4) |
| The manual proxy's password | the Secret Service (§12) |
| The folder's root id and drive | `user.konedrive.root`, `user.konedrive.drive` (§6.3) |
| Thumbnails | the freedesktop cache, keyed by file URI |

`accounts/<id>/` has mode `0700`, and goes whole when the account is removed. Losing the store
loses no file; what goes with it is in D36.

### 4.4 Refresh tokens

Each account's refresh token is a Secret Service item of its own (`account/secret.rs`), with the
attributes `application=konedrive`, `kind=account-refresh-token` and `account=<id>`. The version-1
item has `kind=refresh-token`. The `kind`s differ because a Secret Service search matches every item
whose attributes *include* the ones asked for: with an `account` attribute alone, a search for the
version-1 item would find every account's too. The access token stays in the daemon's memory.

**An account gone from `config.toml`.** A token can outlive its account: an adding that fails
after storing it, with a wallet that then refuses the delete (§8.2), or an account taken out of
`config.toml` by hand. At every start, once the bus name is claimed, the daemon undoes what such an
account left, in the order `Remove` does (`daemon/manager/unowned_tokens.rs`):

1. its token is deleted from the wallet;
2. its folder is given back as Forget leaves it (§7.2), by `accounts/<id>/folder.toml`: the
   account's own copy of its `[accounts.root]`, which every start keeps equal to `config.toml`'s.
   Only a folder whose directory still carries the recorded root id is given back, and only one
   no other account has;
3. its directory `accounts/<id>/` is removed.

Such an account is one with `accounts/<id>/` and neither an entry in `config.toml` nor a place among
the accounts the daemon runs. Version 1's item goes too, once the file was migrated (§9) and no
account still has `legacy_token`. The wallet is not searched: another configuration's daemon may
keep its tokens in it. Its entry in Places goes the next time the window writes Places
([desktop.md](desktop.md) §4).

What cannot be done now waits for the next start, with a line in the journal, and the directory
stays as the record of it: a locked wallet (it is never unlocked, and a prompt is dismissed unseen),
a mount that still lies over the folder, Baloo not answering. A wallet or folder that does not
answer in 10 s waits the same way. Nothing is touched while `config.toml` cannot be read.

The price: an account taken out by hand loses its store, with its pins, conflicts and unsent
changes. The files in its folder stay.

## 5. On the bus

The interfaces are under `org.konedrive.`, and their members are in [desktop.md](desktop.md) §2.

- `/org/konedrive/Accounts`: `Accounts` and `Files`, and `DevTools` in a development build. It is
  also an `org.freedesktop.DBus.ObjectManager`, which announces the account objects for tools such
  as `busctl`. konedrive's own clients follow `Accounts.List`.
- `/org/konedrive/Accounts/<id>`, one per account: `Account`, `Folder`, `Transfers`,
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
- **A folder remembers its drive.** The folder's directory carries `user.konedrive.drive`, written
  once the drive is known, where it carries none. A folder with our root id may be registered again
  without being empty (§7.1). So that no account takes over another's forgotten folder, one that
  carries another drive than the account's (any drive, for an account with none recorded) is
  refused `ForeignFolder`. An empty one has its stale drive taken off, so Remove, then Add, on an
  emptied folder works.
- **A hand-edited configuration** whose folders collide is held back at load (§4.2).

## 7. An account's folder

### 7.1 Register

`Folder.Register(path)` binds a folder to the account (`account_folder/bring_up.rs`). It is
refused, before anything is touched, in this order:

1. the account is held back, or being removed: `Failed`;
2. the account is not signed in: `NotSignedIn`;
3. the account has a folder already, up or not: `AlreadyRegistered`;
4. the folder overlaps another account's: `Overlaps` (§6.3);
5. the folder carries another account's drive and is not empty: `ForeignFolder` (§6.3);
6. the folder is no directory, a symbolic link, or on a filesystem that fails the probe:
   `Unsupported`; it is not empty and has no root id of ours: `NotEmpty`.

**The probe** (`konedrive_fs::probe`) checks that the filesystem keeps a sparse size and a `user.*`
extended attribute, on one nameless file. A folder that has our root id is not probed again.

**The root id** is a random UUID in `user.konedrive.root`. A folder keeps the one it has, so that a
registration made again after a failure, a Forget or a restart names the same folder.

The folder then comes up: kept out of Baloo ([desktop.md](desktop.md) §9), marked with the drive,
recorded in `config.toml`, and its sync started, which mounts it ([sync.md](sync.md) §9). A
registration that fails leaves nothing recorded.

### 7.2 Bring-up, Refresh and Forget

- **At the start**, a recorded folder is brought up without the sign-in check: the mount shows its
  names, and its sync says what it lacks. A bring-up that fails says why in `LastError`; the next
  start and `Folder.Refresh` try again.
- **`Folder.Unregister`** (Forget) stops the sync, takes the mount off, gives the backing directory
  its write bits back, removes the store, and takes off the Baloo exclusion this daemon added. The
  folder is a plain directory again, with the downloaded files and the user's own. Unsent changes
  stay only on this computer: a client warns first with `UploadQueue.UnsentCount`.
  It removes `folder.toml` first (§4.4); if that fails, Forget is refused with `Failed` and
  nothing changes.

## 8. Adding and removing

### 8.1 The app registration

Each account signs in with an app registration in Microsoft Entra, at
`https://login.microsoftonline.com/<tenant>/oauth2/v2.0/`. The flow is `konedrive-oauth`'s (PKCE,
the loopback listener, the token endpoint, device codes, the token manager); Microsoft's values, the
authority, the scopes and what a granted scope says, are `konedrive-onedrive`'s `sign_in`
([cloud-services.md](cloud-services.md) §3.3). konedrive ships its own (`DEFAULT_CLIENT_ID`) at
`common`, so signing in needs nothing from the user. An account added with a registration of its own
keeps it as `client_id` and `tenant` (absent: `common`), and every sign-in and refresh uses it. A
refresh token is bound to the client ID it was made for.

A client ID is a GUID. A tenant is letters, digits, `.` and `-`: a tenant ID, a domain,
`organizations` or `consumers`; empty, or `common` in any case, is `common`. A tenant needs a client
ID. Two empty strings, or `DEFAULT_CLIENT_ID` at `common`, mean konedrive's own. The rule is
`konedrive_dbus::app_registration`: the daemon refuses what breaks it, and the window says so as it
is typed, each in its own words.

**A change** (`Account.SetAppRegistration`) answers the URL of a sign-in with the new registration;
`SetAppRegistrationWithDeviceCode` answers a device code instead (§8.4). Nothing changes until that
sign-in reaches the account's own drive: another drive is another OneDrive, and is refused. Then, under the token manager's refresh lock:

1. `client_id`, `tenant` and `login_hint` are written to `config.toml`;
2. the new refresh token is stored; if the Secret Service refuses it, `config.toml` is written
   back;
3. the account takes the new registration and token.

A daemon that stops between 1 and 2, or a write back that fails too, leaves the old registration's
token under the new one: the next start's refresh fails, and signing in again mends it. On success
the account keeps its folder, pins and unsent changes. A daemon of 0.2.4 or before drops the two
keys; **Change…** gives them back.

### 8.2 Add

An account is added only by signing in. `Accounts.SignIn(client_id, tenant, mode)` starts a sign-in
for a new account, with that registration (§8.1) and the mode the user chose (§10). It answers a
number and the URL to open; `Accounts.SignInWithDeviceCode`, with the same arguments, answers a
number and a device code (§8.4). The window asks the mode first; `konedrivectl account add` needs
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
never a token no account owns. A token the wallet stored but then refuses to delete stays, and so
does `accounts/<id>/`: the next start that finds the wallet open deletes both (§4.4).

**The label** is the email, or the first free one of `<email> 2`, `<email> 3`, …. With no usable
email it is `Personal`, `Personal 2`, …. Only the drive decides whether an account is added already.

### 8.3 Remove

`Accounts.Remove(account)` runs under the manager's `changing` lock:

1. the folder is forgotten as Forget does it (§7.2), and no folder is registered or brought up for
   the account from then on;
2. the account is signed out: a running sign-in is given up, and the refresh token, the version-1
   item while `legacy_token` is set, and the cached profile are deleted;
3. the account is taken out of `config.toml`;
4. `accounts/<id>/` is deleted;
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
(`konedrive_oauth::device_code`): slower when asked to slow down, and up to a minute apart while
Microsoft cannot be reached. The tokens it ends with go where the browser's go: the drive checks
(§6.2), then the account made (§8.2), the mode (§10) or the registration (§8.1). A code that
expires, a sign-in the person declined, or any other refusal ends the sign-in with `LastError`, or
`SignInFinished`'s `failed`, saying why; `CancelSignIn` ends it as it ends the browser's. When
Microsoft gives no code, the method is refused with `Failed` and why: an app registration of one's
own needs "Allow public client flows" (AADSTS70002).

A device code cannot be pinned to the account: Microsoft takes no email to fill in. The drive
checks after the sign-in refuse another Microsoft account, as they do for the browser's.

## 9. From a version-1 configuration

A `config.toml` with no `config_version`, or with `config_version = 1`, is a single-account file
(`config/migrate.rs`). It is migrated as it is loaded, before anything is exported:

1. A version-1 file that cannot be read is not migrated, and the store is poisoned (§4.2).
2. Is there an account to carry over? Yes, if the file names a folder, or `account.json` or a store
   is at the version-1 place, `$XDG_STATE_HOME/konedrive/`. Only otherwise is the Secret Service
   asked, with no unlock, whether the version-1 token is there. No answer counts as yes.
3. Yes: one account, `Personal`, read-only, `migrated`, with the file's drive, folder and
   `client_id`, and both migration flags set. No: version 2 with no account.
4. The version-1 file is copied to `config.toml.v1` (mode `0600`), then version 2 is written: the
   commit point. If either write fails, the store is poisoned for this run.

**The files** move at every start while `migrate_files` is set: `account.json` and a store at the
version-1 place go into `accounts/<id>/` before the account's services open them. Only a
`fuse.sqlite` moves; a version-1 `tree.sqlite` is never read, so the account lists its drive into
a new store (D36). A failed move keeps the flag, and `Accounts.LastError` says so. Every step is
idempotent, so the next start finishes what a crash interrupted.

**The refresh token** moves at its first load. The account's own item is used if it exists;
otherwise the version-1 item is stored as the account's own and deleted. `legacy_token` is cleared
unless that delete failed. No unlock prompt is added.

The only way back is to copy `config.toml.v1` back by hand.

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
  `Files.ReadWrite User.Read offline_access`. A refresh asks by the mode the account runs in; the
  sign-in that adds an account, by the mode chosen. A read-only request answered with a token that
  can write is used to read only (F66).
- **To read-write**, `Account.SetMode` answers the URL of a sign-in pinned to the account: the
  password asked again, the email filled in. `SetModeWithDeviceCode` answers a device code
  instead, which cannot be pinned; the drive checks refuse another account (§8.4). Only a grant of `Files.ReadWrite` for the account's own
  drive stores the token and writes `mode = "read-write"`. Anything else changes only `LastError`.
- **To read-only** needs no sign-in: the next refresh asks for `Files.Read`. With changes unsent,
  the switch waits for them unless forced ([writes.md](writes.md) §2.3).
- **The mode is the user's choice**, for any account. `write_test_drive_ids` only limits what a
  development build's `TokenExport.ReadWrite` hands out.

## 11. The clients

The window, the tray and `konedrivectl`'s choice of account are in [desktop.md](desktop.md) §3 to
§5.

## 12. The proxy

One setting for the whole app, beside the hold's, set in the window's Settings and with
`konedrivectl settings proxy`:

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
`config.toml`, and the password from the wallet once the connections go direct. A password the
wallet cannot delete stays there, with a warning in the journal, and is removed by hand in KWallet
Manager or Seahorse: the item "KOneDrive: the proxy's password" whose `proxy` and `user` attributes
are the forgotten login's, since every proxy password has that label. The login it belonged to is
forgotten, and no later choice deletes it. The password is the Secret Service's alone, an item with
`application=konedrive`, `kind=proxy-password`, `proxy=<address>` and `user=<user name>`
(`daemon/manager/manual_proxy.rs`). It comes in as an argument of `SetManualProxy`, and is never in
`config.toml`, a property, a signal, the journal or a refusal. A value that cannot be read, or
`manual` with no usable address, reads as `system`, with a warning.

`Accounts.SetProxy` takes `system`, `none` or `manual`. `Accounts.SetManualProxy` takes the
address, the user name and the password, two empty strings for none, and goes through them; an
empty password is the one kept for the same address and user name. A new password goes into the
wallet first, then `config.toml` takes the address and the user name, then the proxy is gone
through, and only then is the item of the login before deleted, so that a wallet that asks to be
unlocked for it holds up no connection. A step that fails leaves what is set as it was: a new
password for the same address and user has the one it replaced put back. `Accounts.Proxy`,
`ProxyAddress` and `ProxyUserName` say what is set, in one change. An address with a login
in it is refused without being repeated. NTLM and Kerberos are not supported.

At the start the password is read from the wallet beside the rest, so that a wallet that asks to be
unlocked holds nothing up. Until it comes, the proxy is gone through without one; a wallet that has
none, or cannot be read, leaves it so, with a warning. The item is no account's: the cleanup of
tokens no account owns (§4.4) passes it by.

The crate `konedrive-proxy` holds the parts. The daemon has one of each, made at the start; every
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
forgotten at a change of setting. The first entry KOneDrive can use is taken: `direct://`,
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

The daemon asks GitHub for KOneDrive's latest release as it starts, then once a day, and an hour
later when it did not answer, through its `HttpClient` and so through the proxy set; nothing is
downloaded. The check cannot be turned off: it is one request a day, and each release is told
once. A release newer than the daemon's own version is `Accounts.NewerRelease` (its version and
its page). The window tells it once as a notification and in its sidebar
([desktop.md](desktop.md) §4); `konedrivectl status` says it on a line of its own. The daemon of a
test asks nothing (`Options::latest_release`); the check ends with the accounts manager.

## 14. Known limits

Recorded in [`../limitations/`](../limitations/README.md):

- a move between two accounts' folders is a download, a removal and an upload (F124);
- "Open in OneDrive" opens under whichever personal account the browser is signed in to (F295);
- while a Secret Service prompt is open at the end of a sign-in, other account changes wait (A31);
- consent to write stays with Microsoft after an account turns read-only (F66).
