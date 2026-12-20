# Desktop integration

What sits on top of `k1drived`: its D-Bus API, the command line, the window and tray,
notifications, thumbnails, Baloo and the Dolphin plugins. The daemon's own work is in
[sync.md](sync.md), [mount.md](mount.md) and [writes.md](writes.md). What the user sees is in
[the user guide](../user-guide.md), and the commands are in [the command line](../command-line.md).

## 1. Principles

- **Every client talks to the daemon.** The window, `k1drivectl` and the Dolphin menu call D-Bus
  methods and show what the daemon publishes. Only the Dolphin emblems read the folder (§11.1).
- **No client opens a file in the folder.** Opening a file that is not on disk downloads it.
- **The daemon decides, the clients say it.** A client turns `Folder.Overall` (§2.2) into words and
  an icon, and matches a refusal by its error name, never its message (§2.4).
- **Codes cross the bus.** Their sentences are written once (§2.6).
- **Every action has a command-line path.** `k1drivectl` manages; a view of the window has no
  command of its own.

## 2. The D-Bus API

The full reference is `dbus/*.xml`, one file per interface, with each member's meaning and types.
`crates/k1drived/tests/dbus_api.rs` holds each file against the live interface.

### 2.1 Names and objects

- **Service:** `io.github.kartas39.K1Drive.Daemon` on the session bus. It is D-Bus activated
  (`SystemdService=k1drived.service`): the first call starts the daemon, with or without settings.
  At login it starts where the user has settings ([packaging.md](packaging.md) §3).
- **Objects:** `/io/github/kartas39/K1Drive/Accounts` has `Accounts`, `Files` and the `ObjectManager`. Each
  account's `/io/github/kartas39/K1Drive/Accounts/<id>` has `Account`, `Folder`, `Transfers`, `UploadQueue`,
  `Conflicts`, `LocalScan` and `ActivityLog` ([accounts.md](accounts.md) §5).
- **No versions.** No name carries a version, because the daemon and its clients are installed at
  one version ([packaging.md](packaging.md) §1).

Properties change through `PropertiesChanged`. Tables decide how: the folder's in
`dbus/properties.rs`, the account's in `dbus/account.rs`, `Accounts`' in `dbus/accounts.rs`.
Every property is sent by whoever follows the state it is read from. A call that changed one has
it sent before it answers, through the same record of what was sent: a client holds the new value
when the answer comes, and nothing goes out twice. A message that cannot go out is a warning, never
the call's failure, and is not taken for sent: what it held goes with the next change.

| Kind | Properties | Sent |
|---|---|---|
| coalesced | counters, `Conflicts.Count`, busy `Transfers` ones, `Folder.SharedFolders` | at most every 250 ms |
| at once | state, `Path`, `Source`, errors, pause, hold, `Writable`, `LiveChanges`, `Overall`, `SyncReason`, `Trouble`, `Thumbnails`, `FreeSpaceReserve`, `IgnorePatterns`; every `Account` property; every `Accounts` property that changes | on change; a new `Overall` or `SyncReason` after pending counters |

So a drive of many items cannot flood the bus, and a reason never arrives before its count.
What one change sends at once goes out as one `PropertiesChanged` of each interface, carrying every
property it changed: a client never reads `signed-out` with the name of the account that signed
out, nor `Paused` with the `Overall` from before the pause, nor a new `Proxy` with the
`ProxyAddress` from before. A new account is in `List` before `SignInFinished` says it was added.

A transfer listed in `Transfers.Downloads` or `Uploads` has an id there, and its end is sent at
once: `DownloadEnded` or `UploadEnded`, with the id, the path, the outcome and why, as a code. The
daemon decides the outcome (`mount::item_downloader::decide_download_outcome`,
`sync_plan_task::step_settlement::decide_upload_outcome`):

| Outcome | When |
|---|---|
| `done` | landed, or written |
| `failed` | nothing goes on until the user acts: a download a program waits for, a full disk, an upload refused for good, too big, or OneDrive full |
| `retry` | the daemon tries again by itself: the network, a lock, a change while sent, OneDrive's wait |
| `stopped` | neither: a pause, a stop or a sign-out, a pin taken off, the item changed or gone |

The lists are coalesced and the end is not, so they come in either order: a client goes by the id.
No id is given twice while the daemon runs, so an end holds its transfer out of every list that
comes after it, one read before the end and answered late too. Every end is sent, however many come
at once; an upload the list dropped before its end — its file removed — and one a stop aborted are
told as well.

### 2.2 The account's state

`Folder.Overall` is the account's state and its reason, which every client shows. One function
decides it (`crates/k1drived/src/status/overall.rs`), and the first row that holds wins:

| State | Reason | When |
|---|---|---|
| `offline` | `signing-in` | The account is signing in |
| `offline` | `signed-out` | The account is not signed in |
| `offline` | `waiting-for-secret-service` | The account waits for the Secret Service (`accounts.md` §9.1) |
| `offline` | `no-folder` | No folder is registered |
| `syncing` | `starting` | `State` is `waiting` |
| `warning` | `stopped` | `State` is `error` |
| `warning` | `conflicts` | Conflict copies are listed |
| `warning` | `quota-full` | OneDrive is full |
| `warning` | `too-big` | Files are too big for the space left |
| `warning` | `blocked` | Changes made here wait for the person: they cannot be uploaded, or were removed in a shared folder and wait for an answer |
| `paused` | `paused` | The user paused the account |
| `paused` | `held-back` | The account holds back by itself |
| `paused` | `throttled` | OneDrive asked to wait |
| `offline` | `unreachable` | OneDrive is out of reach, and nothing else is wrong |
| `warning` | `trouble` | Other trouble that does not stop the folder |
| `syncing` | `listing` | `State` is `listing` |
| `syncing` | `transferring` | Files move, or changes wait to upload |
| `ok` | `up-to-date` | None of the above |

"Out of reach" is a kind the trouble carries (`TroubleKind`), never a wording. During a full
listing, trouble that does not stop the folder is not counted. When the service is not running, a
client shows `offline` by itself.

`Folder.SyncReason` is the reason that holds when nothing needs the person: what the folder's sync
is doing, under whatever reason `Overall` says. It is the first of `paused`, `held-back`,
`throttled`, `listing`, `transferring` and `up-to-date` that holds, in the order above, and empty
while the folder does not run (the six rows before `conflicts`). The same rules decide it
(`overall::sync_reason`), and it is sent the moment it changes, as `Overall` is.

`Folder.SharedFolders` lists the folders shared with the account that the folder shows: each one's
path, owner, access (`write`, `read`, `unknown`) and state (`syncing`, `unreachable`,
`not-granted`, `changes-not-listed`). A shared folder's trouble is its own, not the account's:
`Overall` does not count it ([shared-folders.md](shared-folders.md) §4).

`UploadQueue.RemovalsToConfirm` lists what was removed here in shared folders and waits for the
person's answer, by shared folder: its path and how many items. `DeleteRemoved(path)` and
`RestoreRemoved(path)` answer for all that waits in one then
([shared-folders.md](shared-folders.md) §3.11).

### 2.3 `Files`

`io.github.kartas39.K1Drive.Files` takes paths. Each call is routed by path to the account whose folder holds it
([accounts.md](accounts.md) §3.3). A path in no folder is refused with `OutsideRoot`, with two
exceptions: `ItemState` answers `not-managed`, and `Menu` leaves the path out.

`Files.Menu` decides in one place what the calls behind it would do (`account_folder/file_calls/menu.rs`). It
changes nothing, opens no file, and never waits for the store's writer.

`Files.Revisions` asks OneDrive for the revisions it keeps of one file, newest first, and the
file's eTag now; nothing of the file here is read. `Files.RestoreRevision` names that eTag: the
daemon reads the eTag again, then sends one `restoreVersion` guarded by it
(`account_folder/file_calls/file_revisions.rs`). Before anything is sent, `decide_restore` refuses what holds
every write to OneDrive ([writes.md](writes.md) §6.1), a read-only folder, a file open for writing
and a file changed here and not uploaded. The file here follows at the next sync. A change in
OneDrive between that read and the restore is [F305](../limitations/F305.md).

`Files.SpaceBreakdown` says what the space below a directory of a folder is made of, for the
window's Space page (§4): the directory's usage, and its entries, each with the entry it is in. The
first level comes whole, since a table lists it; below it, down to the levels asked, only what is
at least the share asked of the directory, in the cloud or on this device; the rest of a directory
is one entry of smaller items, with their count. It is read from the store (`k1drive-tree`,
`item_store/space_breakdown`), never by a walk of the folder. A file counts its size and one file
in the cloud while the cloud has it; while its whole content is on disk, one file on this device
and its local size rounded up to the block of the backing directory's filesystem (`f_frsize`),
which is what `du` counts of a file with no holes. A file made here and not uploaded counts on this
device alone, and a directory not in the cloud yet is answered as any other. What is in a folder
shared with the account, at its shortcut or below it, counts on this device alone too: in the cloud
it is in its owner's storage ([shared-folders.md](shared-folders.md) §3.8). So the bytes in the
cloud of the folder itself are what its files take of the account's quota. A name that is not
UTF-8 is answered with U+FFFD for what is not, and a call with that text finds no such item, or
another one that has that name: the window shows an item with U+FFFD in its path and opens, keeps
and frees nothing by it. A name the folder does not show is refused with `NotManaged`, a path in no
account's folder with `OutsideRoot`.

The first call counts what is below every directory of the folder, in one pass over the rows, and
keeps the sums in memory (`item_store/directory_usages`): a few MB for 50,000 directories. While
the store does not change, a call takes the directories' sizes from there and reads only the rows
of the directories in its answer; after any commit (`PRAGMA data_version`) the next call counts
anew. A pass goes over the whole store, so the space has a read-only connection of its own: the
plan's reads and the other calls do not wait for it.

### 2.4 Errors

A refusal is an error name under `io.github.kartas39.K1Drive.Error` (`k1drive_dbus::Refusal`). The mapping is
`crates/k1drived/src/dbus/fault.rs`.

| Name | Meaning |
|---|---|
| `NotSignedIn` | No sign-in, or no token |
| `AlreadyRegistered`, `NotEmpty`, `ForeignFolder`, `Overlaps` | The folder cannot be registered |
| `Unsupported` | The folder or its filesystem cannot do it |
| `NoRoot`, `NotUp` | No folder, or it is not up |
| `OutsideRoot`, `NoAccount` | The path is in no account's folder |
| `NotManaged` | The user's own file |
| `NotHydrated`, `InUse`, `NotAllowed` | The file cannot be freed up now |
| `NotUploaded` | An unsent change, or not in OneDrive yet |
| `Unreachable` | OneDrive did not answer |
| `NoConflict` | The path names no conflict |
| `WritesNotAllowed`, `ModeNotGranted` | The token export's refusals (§2.5) |
| `ItemChanged` | The file changed in OneDrive since its revisions were read, or is gone there |
| `Paused`, `Throttled` | The sync is paused, or OneDrive asked the account to wait |
| `Failed` | Anything else |

`RestoreRevision` is also refused `ModeNotGranted` in a read-only account, `InUse` for a file open
for writing and `ModifiedLocally` for a file changed here and not uploaded. A download (`Hydrate`)
OneDrive asks to wait is refused `Throttled`.

A bad argument is refused with the bus's `InvalidArgs`. A call `Accounts` or `Account` cannot make
now gets the bus's `Failed`. `SetMode` and `TokenExport` refuse under the names above instead:
`NotSignedIn`, `ModeNotGranted`, `WritesNotAllowed` and `io.github.kartas39.K1Drive.Error.Failed`.

**What a refusal carries.** Its body starts with its message: a sentence in the daemon's words, for
a log, and for a client that has no sentence of its own. A refusal with values carries them after
the message as `a{sv}` (`k1drive_dbus::RefusalValues`). One without values has the message alone.

| Value | Carried by |
|---|---|
| `path` (s) | The path the refusal is about: `OutsideRoot` from `Files`, `NotAllowed`, `NotUploaded` |
| `why` (s) | Why, in the daemon's words, with no path in front: `Unsupported`, and `NotUp` of a folder that is not up |

A client decides by the name and words its sentence from the values. It shows the message only
whole: where its sentence has a place for the daemon's words (the cause of `Unreachable`, say), or
where it has no sentence (`Failed`, a name it does not know). It never cuts the message, and never
reads the disk to learn what the refusal did not say. A value is added when a client needs one.

zbus (the description of `MethodError`), Qt (`QDBusError::message()`) and `busctl` read the message
from either body. `gdbus` reads it only from a body that is one string: of a refusal with values it
shows `Error return with body of type “(sa{sv})”` instead of the message.

### 2.5 A development build

A daemon built with the `dev-tools` feature (`scripts/dev-install.sh`,
`scripts/build-rpm.sh --dev-tools`) serves two more interfaces. A release has neither, and its
build stops if `k1drived` holds the token export ([packaging.md](packaging.md) §2).

| Member | Meaning |
|---|---|
| `TokenExport.ReadOnly()` | A `Files.Read` access token for about an hour, whatever the mode |
| `TokenExport.ReadWrite()` | A token that writes, for the test account's harness only |
| `DevTools.AddAccount(label)` | A signed-out, read-only account with no folder |

`TokenExport` never hands out the refresh token, and refuses `NotSignedIn` without a token.
`ReadWrite` is refused `WritesNotAllowed` unless the drive is in `write_test_drive_ids`, and
`ModeNotGranted` unless the account is read-write.

### 2.6 The words for the codes

What a code means to a person is written once, in English, in the crate `k1drive-text`.

| Module | The codes |
|---|---|
| `reasons` | `Reason`: why a change is not uploaded |
| `waits` | `WaitsFor`: what keeps an item here |
| `skipped` | `Folder.Skipped()`: why an item is not shown |
| `shared_folders` | `Folder.SharedFolders`' access and state, and what `sync state` says of an item in one |
| `files` | `Refusal`, for each file operation |
| `menu` | `Files.Menu`'s `free-up-why` |
| `service` | No code: the service not running, and a start of it |
| `download_failures` | `DownloadFailure`: why a download failed (`failed` events, `DownloadEnded`) |

The window and `k1drivectl` read the catalogue directly, and decide by a reason or its group
(`NotUploadedSummary()`) as `k1drive-reason`'s types, never by their spelling. The Dolphin plugin
uses C++ generated from it (`dolphin/src/generated/`), each sentence inside `i18nc` for KDE's
translators. The generated files are in git, so the C++ build needs no cargo. A new code without
words fails the tests. The steps are in `docs/developing.md`, "A new reason or refusal".

## 3. The command line

`k1drivectl` calls the same interfaces as the window. Its commands are in
[the command line](../command-line.md), and `k1drivectl <command> --help` has each in full.

**Choosing the account** (`choice.rs`). A command for one account takes `--account`, else
`K1DRIVE_ACCOUNT`, else the only account. The name matches an id exactly, or a label or email in
any case.

- A name that fits no account or several, or several accounts with none named, stop the command
  with status 2. It never guesses.
- With no account at all, it stops with status 1. `login` then names `account add`.
- Path commands refuse `--account`: the path decides the account.
- `account list` shows every account in the order added.

**Refusals** become sentences by their error name (`text/refusals.rs`, §2.6). A path's last part
is never resolved, so a symbolic link reaches the daemon as a link.

## 4. The window

The window is `k1drive` (`crates/k1drive-window`): Slint in its Fluent style, with no Qt or KDE
library, under Wayland or X11. Its pages are in [the user guide](../user-guide.md).

**What it asks the daemon.** Every call runs on a tokio worker, and its answer returns to Slint's
event loop as an event. Calls time out after 25 s. Calls the daemon answers only when the work is
done (`Register`, `Unregister`, `FreeUpSpace`, `SetIgnorePatterns`, `Remove`) use a second
connection with no limit.

**How it stays current.**

- Each interface is read once with `GetAll`, then followed by `PropertiesChanged`.
- It hears the signals the daemon sends under `/io/github/kartas39/K1Drive/Accounts`, matched by its name: what
  another program sends there is not taken for the daemon's. The notification server's signals are
  matched by its name too. And `NameOwnerChanged` of the service.
- A list is read again when the count beside it changes.
- A one-second clock ages the times it shows.

**The state is the daemon's.** The words and icon of an account come from `Folder.Overall` and,
under a reason that needs the person, `Folder.SyncReason` (§2.2): conflicts during a pause say
"Needs your attention" over "Paused until you resume". The counts, times and sentences the daemon
publishes fill the words in (`account_status`). The window says only one thing by itself: that the
service is not running.

**What the window holds and what its pages choose.** The Store (`ui/store.slint`) holds what there
is: every account as it is now (`AccountSummary`), the details of the one shown, and the app's own
state. The `.slint` pages choose where each thing goes and the words around it, so a change of
layout changes no Rust. Rust prepares only what Slint cannot: sizes, times, plurals and sentences.
The sidebar shows every account as "<service> — <label>" (`AccountRecord::title`, `Account.Service`,
[google-drive.md](google-drive.md) §7.5), as the head of its page, its tray icon's menu and its
Places entry do; and its state, its count of issues and how full its drive is:
`account_summary::quota_level` calls it nearly full from 90 % of `Account.QuotaTotal`, and full at
the total or while `UploadQueue.QuotaFull`.

**Adding an account** starts from the Add Account menu, or the first page's buttons: Add
OneDrive…, Add OneDrive with Own Application… (a client ID and tenant), and Add Google Drive…
(a client ID and secret, `app_registration::check` saying as it is typed what is wrong). It asks
for the mode, then calls `Accounts.SignIn`, or `Accounts.SignInToService` for Google Drive, and
waits for its `SignInFinished`. Every text that names the service or its company takes the
account's (`CloudService::name`, `company`): the company in what a sign-in says, the service in
the rest. One that adds nothing says why, and Try Again calls `SignIn` again with the same
registration and mode (`FailedSignIn`); a `SignIn` refused by a service of another build is said
to need a restart of the service, not in the call's D-Bus words. The folder comes from the desktop's FileChooser portal. Without one, or with no
answer in 5 s, the window takes a typed path: trimmed, `~` the home folder, and nothing else done
to it. The window looks at no folder: whether one can be the account's is the daemon's to say
([accounts.md](accounts.md) §7.1), and the window sends it to `Folder.Register`, or, in place of a
folder the account has (Use Another Folder, or one that stopped), to `Folder.Unregister` and then
`Folder.Register`. Until the answer comes, through both steps, the window is modal: the portal's
smoke stays, saying the folder is being set up, or the typed dialog stays open, its field and
buttons taking nothing, with "Setting up ~/X…" under the field (`app::FolderWait`). The account
leaving the list ends the waiting, and so does the daemon leaving the bus, which answers the call
with an error. `folder_choice::answer` says the answer in the window's words, by the refusal's
name, as `k1drivectl` does: one about the folder (`NotEmpty`, `ForeignFolder`, `Overlaps`,
`Unsupported`, and `InvalidArgs` for a typed path that is not a full one) in a message of the
window's own, which says first what to choose instead, then what is wrong with this folder, or
under the typed field; any other on the account's error line. The message's Choose Another
Folder… asks the portal again, and nothing opens by itself. The message shows the window, which
asks for the user's attention when it is not the active one: with no click, it has no token to
take the focus with. An `Unregister` refused ends the change with the old folder kept; a
`Register` refused after it leaves the account with no folder, and the next pick is a `Register`.
Only the folder the user agreed to leave at the question is forgotten: one `k1drivectl` registered
since is not, and the pick is a `Register`, which the service refuses. While the portal's dialog is
open, over the window or on its own, the window is modal too, under a smoke that says so: it takes
no action but Type the Path Instead, and the tray or a notification shows no other account.

**A sign-in in the browser.** An adding, Sign In Again, a switch to two-way sync, a change of app
registration and the consent to reach all files wait for the user in the browser. While one the
window asked for waits, the window is modal under a card (`app::BrowserWait`, `SignInWaitDialog`):
what the sign-in is for, the company in what it asks, what Cancel leaves, and, for an app
registration of the user's own, what to do when the company refuses it. Open Browser Again opens
the sign-in's page once more and Copy Sign-In Link copies it, once the service gave it; Cancel, or
Escape, ends the wait: an adding's once the service says the sign-in ended, any other's at once,
whatever the service answers. Nothing else is pressed, and the tray or a notification only brings
the window forward. The wait ends with the sign-in: signed in, refused, cancelled, or the service
leaving the bus. The service gone, a sign-in the window asked for, asked or waiting, is said to
have stopped, to be asked again once the service runs: on the adding page, or on the account's
error line. Nothing survives a restart of the service, which alone listens for the browser's
return; a page that comes after the service left is dropped, and opens nothing. A sign-in asked
for elsewhere, by `k1drivectl`, holds nothing up: the window shows it as the account's state,
Signing in…, with Cancel on Status.

**Before loss.** Use Another Folder and Disconnect always ask first. The question says how many
items are waiting to be sent (`UploadQueue.UnsentCount`: new or changed files and folders,
renames, deletions), live: the text is built again at every change, and while the question is
open `UnsentCount` is read again when the upload queue changes, one read at a time; a count that
cannot be read leaves the one said. The card of a folder that stopped says the same.

**The Space page** shows what the account's quota is used by (`space_page`, `space_view`,
`ui/space.slint`).

- **What it holds.** Each account's `SpacePage` holds the directory wanted, by its names below
  the folder; the size it is drawn by, in the cloud or on this device (`SizeBasis`); the chart or
  the table (`SpaceDisplay`) and the table's order (`space_table::SortOrder`); the tree last read
  (`SpaceTree`); and the item picked, found again by its names when its directory is read again.
  The tree is laid out once for each answer, size and order (`SpaceLayout`, numbered), and the
  window makes the lists of the chart and the table only for a new one, never on its clock.
  When the account's folder becomes another one, what was read is forgotten, so that nothing
  picked in the folder before is freed in the new one.
- **What it reads.** The page shown, a directory opened, the centre or the path above the chart
  clicked, a Free Up Space done, the quota told for the first time and the window back from the tray
  each read the directory with
  `Files.SpaceBreakdown` (§2.3), four levels and the share below which no ring draws
  (`ring_chart::smallest_share`). Each reading has a number, and only the last one's answer is
  taken. A reading that fails says why over the page, and the directory shown stays the one wanted.
  While the page is shown it follows the folder by its properties: `LocalBytes`, measured
  after each round of the sync, each download and each free-up, at most every 5 s, and
  `LastChecked`, set at the end of each check with the cloud, for the files that take nothing here;
  and by where the folders shared with the account are (`SharedFolders`).
  Changes start one reading at a time: one that comes during a reading is read by one more after it.
  What the person asks for, another folder or the page shown again, is read at once, and of the
  answers only the newest is shown. A tree equal to the one shown draws nothing anew. With another
  page shown, or the window closed to the tray, changes start no reading; whether the window is
  closed is looked at once a second. What began before is finished: a reading that a change came
  during is followed by one more, and so is a Free Up Space.
  The path above the chart is the folder and the last three directories, with “…” for those
  between, when it has more than five names.
- **The quota beside the files.** At the folder itself the tree has, beside its files, what else of
  `Account.QuotaUsed` is used: `QuotaInRecycleBin` (OneDrive's `quota.deleted`, Google Drive's
  `usageInDriveTrash`; 0 when a read does not say it), `QuotaInOtherServices` (Google Drive's only:
  its `usage` less `usageInDrive`, Gmail and Google Photos), and the rest, versions and other,
  which no service says. `quota_parts::decide_rest` takes the rest as what the quota used leaves
  beyond the files and those two, and none when the files take more than that: a quota read before
  the last uploads is behind, and a service may count a file in the account's own folders for the
  person who added it. Each part is shown only when it is more than nothing. The bar over the
  page has the same parts and what is free, all of one moment (`FolderReading`); a quota told only
  after the folder was read joins that reading.
- **The ring chart** (`ring_chart`) puts the directory's items on the first ring and theirs
  outward: at most four rings, never more than the tree is deep, each sector's angle its share of
  the directory. A sector whose arc at its ring's inner edge is shorter than 14 of the chart's
  1000 units joins its directory's smaller items, with what the daemon folded. A sector of the
  first ring has the hue of the angle it starts at, and every sector outward keeps its colour; the
  quota's parts are grey. Sectors touch, with a thin light line between them. A folder clicked
  opens, the centre goes up, a file or a part of the quota is picked, smaller items open the
  directory they are in. The program says what is under the pointer
  (`Store.space-sector-at`), and the page keeps it, so moving the pointer updates nothing else; a
  click is found again from its point.
- **Folders shared with the account** are in their owners' storage, so the rings drawn by the size
  in the cloud, which are what the quota is used by, have nothing of them, and a line under the
  rings says so while the account has one. The rings drawn by the size on this device have them,
  with what is downloaded, and their menu, Free Up Space and Always Keep on This Device are those of
  any folder. The table always has them. Their figures in the cloud are a dash there and in the
  panel, sorted under an empty item's, with no share in the bar. When the rings turn to the size in
  the cloud with such a folder open, or a directory in it, the directory its shortcut is in opens
  (`SpacePage::leave_shared_folder`). Which items are in one, `SpaceTree::mark_shared_folders` tells
  by the paths of `Folder.SharedFolders`.
- **The table** lists the directory's first level whole, with the size and the files in the
  cloud and on this device, sorted by a click on a column's head. Tab reaches its rows: the arrows
  pick one, Return opens a folder, Backspace goes up.
- **The panel** shows the item picked, or the directory: where it is, what it is, the four figures,
  Open in File Manager (`FileManager1`) and Free Up Space (`Files.FreeUp`, as Dolphin's menu has
  it), with what it did, after the item's name. For the account's folder itself Free Up Space is
  Status's: it asks first, and `Folder.FreeUpSpace` leaves what is pinned, where `Files.FreeUp`
  would take every pin off. Where the window has no room for it beside the table, as at its usual
  size, it is a strip under the table, and the table has no bars of share; narrower yet, the table
  scrolls sideways, the chart too has the strip, and the choices of size and of chart or table are
  under the path. The legend of the quota takes as many lines as it needs.

- **The context menu** (`item_menu.rs`) opens by a right click on a sector or a row, and by the
  Menu key for the row picked. The item is picked and not opened, so several can be gone through
  without leaving the directory. It has “Always Keep on This Device”, checked when a pin holds,
  “Free Up Space” and “Open in File Manager”. The first two follow `Files.Menu`, as Dolphin's do
  (§11.2), so Free Up Space is there for every folder, also to take its pin off, while the panel's
  button needs something on this device. Slint changes nothing in a menu that is open, so the
  window asks first and shows the menu on the answer; with no answer it has “Open in File Manager”
  alone. Its entries act on the item it was asked for, by its path, whatever is read or picked
  while it is open. The centre has the menu of the directory shown; the account's folder itself has
  no pin, and its Free Up Space… asks first. Smaller items and the parts of the quota are no one
  file or folder, and have no menu.

The page is a view and has no command of its own (§3): its actions are `k1drivectl sync pin`,
`unpin` and `free`.

**The consent to reach all files.** Account Settings' Account card has a row "Files shared with
you" while `Account.AllFilesConsent` is `not-given` or `given`: an organization's account, never one
that needs none ([account-drives.md](account-drives.md) §4.5). Not given, its **Allow Access…**
calls `BeginAllFilesConsent` and opens the page it answers; the consent then waits under the
window's card, as a change of app registration does, until `AllFilesConsent` reads `given`,
`LastError` says why not, or the account is signed out. One sign-in of the account at a time: while
it waits, Change… and Two-way sync wait too, and either of them asked for gives it up. `k1drivectl
account consent` is its command (§3); nothing else of it is shown on the command line.

**Folders shared with the account.** Status has a group "Shared With You" while the account
syncs and the folder shows one: each by its name, "Shared by <owner> · Can edit" or "Can view",
and what keeps it from syncing. Issues lists those that cannot sync under "Shared Folders That
Can't Sync", with what to do; a folder that needs the consent to reach all files names Allow
Access… on Account Settings. Both read `Folder.SharedFolders`.

**Versions.** The sidebar shows the window's version and commit, and says to restart the service
when the daemon's `Version` or `Commit` differ: it names the daemon's version, or its commit when
only that differs, as between two builds of `main` ([releasing.md](../releasing.md#the-version)).
The check for a new version is the daemon's, and cannot be turned off ([accounts.md](accounts.md)
§13): the sidebar says `Accounts.NewerRelease`, and the window tells it once as a notification,
keeping the version told in `NotifiedRelease`.
`CheckForNewVersions`, where the window kept the check turned off before, is taken out of
`k1driverc` as the window starts.

**The proxy.** Settings' Network group shows `Accounts.Proxy`, and a choice calls `SetProxy`. With
Manual, the manual proxy kept is shown read-only (`ProxyAddress`, and `ProxyUserName` as the
login), with Edit. Edit opens it, with a user name and a password field, the password empty: left
empty, the one kept for the same address and user name stays. Save, or Enter, calls
`SetManualProxy`, and Save and Cancel wait for its answer. A Save that goes through closes the
editing; one refused keeps it open with what was typed, and the reason above the fields. Cancel
shows what is kept again. Manual with nothing kept calls nothing: it opens the editing at once,
and Manual stays shown, whatever `Proxy` says meanwhile, until a Save goes through or Cancel
(`AccountList::manual_proxy_edit`). A setting's changes are called one after another, in the order
they were made, so the last one made is the one kept. The window makes no connection to the
network of its own ([accounts.md](accounts.md) §12).

**After an update** the packages restart the daemon, not the window. When the daemon comes back as
another build and the program file changed, the window runs the new program in the same process
(`SelfRestart`).

**Opening a folder.** Open Folder, in the window and in the tray, calls
`org.freedesktop.FileManager1.ShowFolders` with an activation token: KWin's or Mutter's for the
click, or the tray host's. The file manager takes the token itself, also to bring forward a window
of its own that shows the folder already. The portal would start the file manager through GLib,
which passes no token to a program without `StartupNotify=true`, as Dolphin is; it opens the folder
only when no file manager serves `FileManager1`. A token raises a window that is open already only
when it carries the click's serial: winit comes from a fork that sets it (#353).

**Places.** Each folder gets an entry `OneDrive — <label>` in KDE's `user-places.xbel` and in GTK's
bookmarks, on any desktop. The user's own entries are never changed.

**One instance.** The window owns `io.github.kartas39.K1Drive`. A second start activates the first and
exits. Its own settings are in `k1driverc` (`[General]`), and the daemon knows none of them.

## 5. The tray icon

Each account has one of five states, from `Folder.Overall`. With several accounts, each has its own
icon if "Show a tray icon for each account" is on. Otherwise one icon shows the worst state
(`app_status::rank`).

| State | Icon | `Overall` |
|---|---|---|
| needs attention | `cloud_error`, red | `warning` |
| signed out | `cloud_off`, grey | `offline`, or no service |
| paused | `cloud`, grey | `paused` |
| syncing | `cloud_sync`, blue | `syncing` |
| synced | `cloud_checkmark`, blue | `ok` |

The icons are StatusNotifierItems served through ksni (`tray_icons`). Each has a stable id,
`k1drive-<account id>` or `k1drive`, so the panel remembers whether to show it. The window
draws them, so they look the same on every desktop.

## 6. Notifications

The window's process sends them, not the daemon, to `org.freedesktop.Notifications`. They carry
the hint `desktop-entry=io.github.kartas39.K1Drive`, so the desktop's settings control them.
`notifier` decides what to tell.

| Event | When |
|---|---|
| `signedOut` | An account signed out by itself |
| `diskFull`, `downloadFailed` | A download failed |
| `uploadFailed` | A change cannot be uploaded, or OneDrive is full |
| `conflict` | A conflict copy was made |
| `notRemovedHere`, `nameTaken` | OneDrive holds what the folder cannot show (F299, F304) |
| `throttled` | A file was refused during OneDrive's wait |
| `removalsWait` | What was removed in a shared folder waits for an answer, which its buttons give |
| `newerRelease` | A newer release is out |

An event is chosen by its kind and its code, never its wording: `diskFull` is a `failed` event whose
code is `no-disk-space`. The first is sent at once, and the rest within 10 s become one summary.
With several accounts, the title names the account. A click opens the window where the event is
dealt with (`Notice.section`). `removalsWait` is a question, not an event (`removals_notice`): one
notice for each shared folder, which stands until it is answered, follows the count and closes by
itself ([shared-folders.md](shared-folders.md) §3.11). With the app quit, nothing notifies, and
nothing is told later; the questions still shown are closed with it, and asked again at its next
start.

## 7. Download and upload progress in Plasma

A transfer still running after 2 s becomes a Plasma job (`transfer_jobs`, `plasma_job_view`), the
way Dolphin shows its own copies. It uses `org.kde.JobViewServerV2` on `org.kde.kuiserver`, which
only Plasma serves. At most 5 jobs show per account and way, and the rest are one job. With several
accounts, the title names the account. A job ends as the transfer's end says (§2.1): `done` ends
it, `failed` ends it with why, and `retry` or `stopped` takes it away without a word; the next try
is a new job. The job for the rest ends as its transfers did: done when all were, failed with why
once one failed, without a word once one stopped or will be tried again. A job follows the
transfer's id, so a file renamed meanwhile keeps its job.

## 8. Thumbnails

Dolphin draws a preview by reading the file, and reading a file that is not on disk downloads it.
So K1Drive writes OneDrive's own thumbnails into the cache KIO reads (`desktop/thumbs.rs`).

**Why it works.** KIO finds a cached thumbnail by the MD5 of the file's FullyEncoded `file://` URI,
and draws it without opening the file. `tests/kio/kio_probe.cpp` measured this on KIO 6.30.0 on
2026-09-24.

**The filler** is a task of the folder's sync ([sync.md](sync.md) §9).

- **What.** Images, videos, PDF, PostScript, OpenDocument, Office documents and EPUB. Not plain
  text: a folder of code would ask for thousands.
- **How.** One Graph request per file, `c512x512`, scaled down into `x-large`, `large` and `normal`.
  `xx-large` (1024 px) is not filled: it would be a second request at four times the bytes.
- **Once.** Each settled answer is recorded in `thumbnail_marks`. A file is asked again only when
  its content or path changes.
- **When.** After every listing cycle and every ten minutes. The ten-minute drain also remakes
  thumbnails missing from the cache.
- **Out of the way.** A thumbnail is a Graph request, not a download, and takes no slot of the
  transfer pool. At most two run at once, and none while anything else waits for OneDrive
  (`desktop/thumbs/request_start.rs`).

The setting is per account and on by default: "Previews without downloading" in the window,
`k1drivectl sync thumbnails`. Off, Dolphin reads every file it previews. For a name with no
extension, KIO still reads the first bytes, as a range read (K1).

## 9. Baloo

KDE's file indexer reads every file, which would download the whole drive. So each folder is
excluded from Baloo (`desktop/baloo.rs`) with `balooctl6`, when it is registered or brought up.
Forget and an account's removal take the exclusion off, but only one the daemon added: that is
recorded in `config.toml` (`baloo_excluded`). The daemon reads `baloofilerc` itself, since
`balooctl6 config list` was seen to print an empty list. Each call is killed after 10 s.

The cost: no desktop search inside the folder (W14).

## 10. KDE's directory notifications

A file manager's watch on a directory ends when the mount under it goes. So when a folder is
mounted again or taken off, the daemon sends `org.kde.KDirNotify.FilesAdded`
(`desktop/dirnotify.rs`), and KDE's programs list it again. Changes inside a mounted folder reach
watchers through the mount ([mount.md](mount.md) §9).

## 11. Dolphin plugins

Two plugins in `dolphin/` run inside Dolphin, where a crash takes the file manager down. Both are
tested never to open a file in the folder (`dolphin/tests/noopentest.cpp`).

### 11.1 Emblems

The overlay plugin reads attributes by name with `lstat` and `lgetxattr`, and never opens anything
(`dolphin/src/filestate.cpp`). The mount answers them from the item's row ([mount.md](mount.md)
§4). The upload mark `user.k1drive.sync` decides alone when it is there.

A folder shared with the account carries `emblem-shared` beside its own emblem, from
`user.k1drive.shared` on its shortcut's directory, and `emblem-readonly` too when that says
`read`. The mount announces the directory when its access changes, so the emblems follow.

| `user.k1drive.sync` | Emblem |
|---|---|
| `pending`, `uploading` | White circular arrows in a solid blue circle |
| `blocked` | White × in a solid red circle |
| absent | By the state and the pin, below |

| File state | Pinned | Emblem |
|---|---|---|
| `online-only` | no | Blue cloud |
| `online-only` | yes | White circular arrows in a solid blue circle |
| `hydrating` | either | White circular arrows in a solid blue circle |
| `hydrated` | no | Green check in an outlined circle |
| `hydrated` | yes | White check in a solid green circle |
| outside a folder, or unknown | — | None |

**A folder's attributes** sum up everything below it, at any depth (`mount/item_lookup.rs`):

- `sync`: `blocked` if anything below is blocked. Else its own mark. Else `pending` if anything
  below is unsent.
- `state`: `hydrating` while a file below downloads. Else `online-only` while a file below is not
  on disk. Else `hydrated`. An empty folder is `online-only`, or `hydrated` when pinned.
- `pin`: `1` when a pin holds everything below. `partial` when something below is excepted
  ([pinning.md](pinning.md) §2.2).

A folder OneDrive does not have yet has no state. The emblem's shape says whether everything below
is on disk (a check) or not (a cloud). The green fill says whether a pin holds: whole, or half when
something below is excepted.

| Folder state | Pin | Emblem |
|---|---|---|
| `hydrating` | any | White circular arrows in a solid blue circle |
| `online-only` | none | Blue cloud |
| `online-only` | `partial` | Blue cloud, its left half filled green |
| `online-only` | `1` | White circular arrows in a solid blue circle |
| `hydrated` | none | Green check in an outlined circle |
| `hydrated` | `partial` | Check in a circle filled green on its left half |
| `hydrated` | `1` | White check in a solid green circle |
| none | none | None |
| none | `partial`, `1` | The check of `hydrated` |

No walk of the folder is needed. Triggers keep the counts below each directory on its row
(`item_store/counts_below.rs`). Exceptions to a pin are found from the few exceptions up
(`ItemReader::has_exception_below`). The mount counts downloads below, and the plan blocked items.
The mount announces a folder's change when what is below it turns, and `IN_ATTRIB` tells the
plugin ([mount.md](mount.md) §9). With the daemon stopped, downloaded copies keep their marks and
show as downloaded.

### 11.2 The context menu

The action plugin adds "Always Keep on This Device", "Free Up Space", "Open in OneDrive"
([pinning.md](pinning.md) §4) and "Version History…", under a heading of the service's name.
`Files.Menu` answers the service of the selection's account (`service`): the heading and "Open in
Google Drive" follow it, and "Version History…" is hidden for a Google Drive file
([google-drive.md](google-drive.md) §14, decision 6).

**The daemon decides.** For a selection inside a folder, the plugin makes one `Files.Menu` call
and sets each entry from the answer. Elsewhere it makes no call.

**Dolphin never waits for the daemon.** Dolphin asks for entries synchronously, so the plugin
shows them disabled at once and calls asynchronously. An entry the answer hides is taken out of the
open menu, which gets shorter: Qt's `QMenu` lays itself out again on every change of an action. An
error or no answer within 2 s hides the section. Building a menu never starts the daemon.

**The service not running** is asked of the bus first, which answers at once whatever the daemon
does: nobody owns `io.github.kartas39.K1Drive.Daemon`. The plugin then asks the daemon nothing, and the section
holds a disabled line "The K1Drive service is not running" and the entry "Start K1Drive
Service". The entry starts `k1drived.service` through systemd's `StartUnit(…, "replace")`, as the
window's Start Service does (`service_unit.rs`, `dolphin/src/serviceunit.cpp`). A start that fails
is said in Dolphin's message bar, in the window's words.

A disabled entry shows the catalogue's reason as its tooltip (§2.6). A value the plugin does not
know hides the entry.

**An entry's action** calls `Pin`, `Unpin` or `FreeUp` with the answer's paths, with no timeout,
since downloads can take minutes. A click starts the daemon if it stopped. "Open in OneDrive"
calls `WebUrl` and opens only an `https` address. Refusals use the catalogue's words.

**"Version History…"** is offered for one file. It opens a dialog of the file's revisions
(`Revisions`), the current one first. The code says revision; every text a person reads says
version, as OneDrive does, because `version` names a version of an item in the store. Restore
asks first, then calls `RestoreRevision` with the eTag the revisions were read with; it is never
offered for the current revision. Once OneDrive has restored it, the dialog reads the revisions
again. A refusal is said in the dialog. With no session bus nothing is sent, and the dialog says
so at once.

## 12. Known limits

- Dolphin still reads some files itself (K1).
- "Move to Trash" needs KDE Frameworks 6.21 to avoid a download (K34).
- No desktop search inside the folder (W14).
- "Open in OneDrive" uses whichever personal account the browser has (F295).
- With the daemon stopped, the folder shows only what is on disk (F296).
- Notifications need the app running (§6).
- Search results and Recent Files show no emblems, since they do not use `file://` URLs.
- How the tray, popups and job tracker render is not tested.
