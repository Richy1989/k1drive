# Uploads: changes made on this computer

How a read-write folder sends its changes to OneDrive: the access mode, what is sent, the requests
and their guards, upload sessions, conflicts, what holds sending back, and what the bus shows. It
builds on [sync.md](sync.md): the item (§2), who writes what (§3), the plan (§6) and steps (§7).
How the mount takes a program's change is in [mount.md](mount.md) §4.

## 1. What the user sees

- A folder is read-only unless its account syncs both ways (§2). A read-only folder refuses every
  change with `EROFS`.
- In a read-write folder every change counts: a save, a new folder, a rename, a move, a removal. A
  file goes up once no program writes it and it has been quiet briefly (§3).
- A file changed on both sides is kept twice, as on Windows (§5).
- A name OneDrive refuses stays here and is listed under Issues, "Can't Upload" (§3).
- A removal is sent at once into OneDrive's recycle bin ([F302](../limitations/F302.md)), and one
  in a folder shared with the account once the person says so (§3). A move
  out of the folder is a copy and a removal ([F124](../limitations/F124.md)).
- Pause stops uploads, while opening a file still downloads it (§6.3). Going back to read-only
  never drops a change (§2.3).

The commands are in [../command-line.md](../command-line.md); the window in
[desktop.md](desktop.md).

## 2. The access mode

### 2.1 Two facts, two owners

The mode is per account: `mode` in its section of `config.toml`, chosen when the account is added
([accounts.md](accounts.md) §8.2). `Account.Mode` is the mode the account runs in. It is read-write
only while `config.toml` says so, the token carries `Files.ReadWrite`, and the token reaches the
recorded drive. A read-only account asks for `Files.Read` at every token refresh, so Microsoft
refuses its writes even if more was once granted ([F66](../limitations/F66.md)). An account whose
grant has the consent to reach all files asks the same with `.All`: `Files.Read.All` read-only,
`Files.ReadWrite.All` read-write, never more than was granted
([account-drives.md](account-drives.md) §4.3).

For the folder, the mode is two facts with one owner each:

| Fact | Owner | When read-only |
|---|---|---|
| programs may change the folder | `AccessModeSwitch` ([mount.md](mount.md) §2.4) | changes get `EROFS` |
| unsent changes are sent | `SendingHolds`, hold `FolderReadOnly` (§6.1) | nothing is sent |

`sync_tasks/access_mode_change.rs` switches both together, without stopping any task.
The hold `WritesNotAllowed` stands while a read-write account cannot write after all:
`account_folder/folder_lifecycle/mode.rs` (`decide_account_holds`) applies the account's own rule
(`decide_writes_refusal`, [accounts.md](accounts.md) §10) to `config.toml` as the folder reads it,
at its start and at every change of the account's state, and to the grant and drive the account's
state holds. The folder has no rule of its own, so the reason it gives is the one `LastError`
gives.

Why: a read-only client cannot damage the copy in OneDrive, and the token enforces it, not only the
code.

### 2.2 To read-write

`Account.SetMode("read-write")` needs a signed-in account (`account/mode.rs`); a drive not yet
recorded is asked for first. The sign-in asks for `Files.ReadWrite` and is pinned to the account:
the sign-in page asks for its password again with its email filled in, so a browser signed in to
another account cannot consent for it. Only a token that grants `Files.ReadWrite` for this account's
drive writes `mode = "read-write"`; anything else only sets `LastError`. The folder then follows:
the mount switches, and the hold is cleared.

### 2.3 To read-only

`decide_read_only_switch` has two cases:

- **Nothing unsent, or forced**: switch at once.
- **Something unsent**: keep the wish (`read_only_wanted` in `config.toml`, shown as
  `Account.ReadOnlyWanted`), stay read-write and keep sending, then switch by itself when nothing
  is unsent. `SetMode("read-write")` withdraws the wish.

The switch runs in this order, so no request that changes OneDrive leaves under a token that
cannot write:

1. write `mode = "read-only"` and work out the account's mode again;
2. set the hold `FolderReadOnly`; an upload stops after its current part, keeping its session;
3. switch the mount, on the write-operation thread;
4. wait, for a bounded time, for the running steps towards OneDrive and the restores of a revision
   whose request is in flight (`sync_parts/restore_requests.rs`);
5. drop the writing token; the next refresh asks for `Files.Read`, with no sign-in. If a request
   that changes OneDrive still runs after the wait, the token stays until that request ends
   (`account/mode.rs`), so the request is not refused halfway.

What was unsent stays, shown as `waiting`, and is sent when the folder is read-write again. A
sign-out or a narrower grant goes the same way. Removing the folder or the account is never refused
for unsent changes; the window and `k1drivectl` read `UploadQueue.UnsentCount` first and warn.

Why: a switch must not lose a change, nor leave it unsent without the user knowing.

## 3. What of a change is sent

The plan sends the difference between the local and synced versions, not the history of changes
([sync.md](sync.md) §2.5). `find_sending_obstacle` (`sync_plan/sending_obstacle.rs`) decides what
holds an unsent item back. The first rule that holds wins:

| Rule | Owner | Result |
|---|---|---|
| no binding, and the name is ignored | `UploadRules`, `local/ignore.rs` | never sent, not listed |
| a removal of an owner's item in a shared folder | the step memory's answer ([shared-folders.md](shared-folders.md) §3.11) | blocked until the person answers |
| a name the cloud cannot hold | `CloudDrive::refuse_name` | blocked until renamed |
| a kept refusal | the step memory ([sync.md](sync.md) §7.5) | waits for a change or for space |
| OneDrive is full | `CloudSpace` (§4.7) | no content; moves and removals go on |
| content changed under 2 seconds ago | `plan_input::QUIET_TIME` | waits for the quiet time |
| a retry not yet due | the step memory | waits for its time |

An item a program holds open for writing also waits for its last close (`Reason::OpenForWriting`).
An upload whose file changed between plan and read does not run (`StepObstacle::ContentChanged`):
`ItemContentFiles` refuses a file whose size or time differ from the planned content. Why the
quiet time: a program that saves in several writes is not sent half-way.

**The ignore list** is the account's (`ignore` in `config.toml`, `Folder.SetIgnorePatterns`). Shell
globs match the name, not the path, case-sensitively. The defaults cover editors' swap, lock and
backup files, partial downloads and other temporary files (`local/ignore.rs`). The list applies only
to items with no binding: what came from OneDrive syncs whatever its name. Each row keeps whether
its name is ignored, updated for all rows when the list changes (`item_store/ignored_names.rs`).

**Names OneDrive cannot hold**: one of `" * : < > ? \ |`, a leading or trailing space, a reserved
name such as `CON` or `desktop.ini`, and a name that is not UTF-8 (`k1drive-onedrive`'s
`names.rs`, which the plan's input asks through `CloudDrive::refuse_name`). Only what
Microsoft documents is blocked here. Any other name OneDrive refuses gets a `400`, kept as a refusal
for good with OneDrive's message.

**Names no program may make** get `EPERM`: `k1drived`'s own `.k1drive-` names
([mount.md](mount.md) §3.1), and a `.Trash*` directory in the root, which would be uploaded.

## 4. The requests to the cloud

`CloudSteps` (`cloud_steps/mod.rs`) runs the steps towards the cloud. Each records what must
survive a crash before its request, sends with no lock held, and commits under the tree lock
([sync.md](sync.md) §7). A step asks the account's `CloudDrive`
([cloud-services.md](cloud-services.md) §3): it hands each write the `WritePrecondition` it was
planned from, and reads each refusal as a `CloudError` (§4.6). The requests below are those
OneDrive's implementation sends.

A step into a folder shared with the account asks the owner's drive: every request that names an
item takes the drive of its binding (`CloudDrives::of`), and a new item in the shortcut's directory
is sent into the shortcut's target. The guards, sessions and request records are the same. The
removal of the shortcut's own row is one unguarded `DELETE` of the shortcut, the account's item,
whatever the cloud has below it: what was removed below it waits for it and goes with it
([shared-folders.md](shared-folders.md) §3.5, [F315](../limitations/F315.md)).

Google Drive's are in [google-drive.md](google-drive.md) §3. Google has no conditional write, so
`GoogleDrive` reads the item just before each guarded write and sends nothing when it changed
([F306](../limitations/F306.md)); a new directory and an empty file are made with an id asked for
first, kept in their request record; an upload's session makes or changes the file only at its last
part, and the item is read again just before that part. Google holds no name for an open session
(`UnfinishedUpload::HoldsNothing`), so the cases of §4.4 do not arise for it.

### 4.1 What is sent

| Step | Request | Guard |
|---|---|---|
| `MakeDirectory` | `POST …/children` | `conflictBehavior: fail` |
| `SendNewFile`, empty | `PUT …:/{name}:/content`, then `PATCH` time | `conflictBehavior=fail` in the URL |
| `SendNewFile` | `createUploadSession`, then fragments | `conflictBehavior: fail` |
| `SendContent`, empty | `PUT /items/{id}/content`, then `PATCH` | `If-Match` |
| `SendContent` | `createUploadSession`, then fragments | `If-Match` |
| `SendMove` | `PATCH /items/{id}`, changed fields only | `If-Match` |
| `SendFileRemoval` | `DELETE /items/{id}` | `If-Match` |
| `SendDirectoryRemoval` | `DELETE /items/{id}` | none |

A restore of a revision is not a step: the user asks for it (`Files.RestoreRevision`,
[desktop.md](desktop.md) §2.3). It is `POST /items/{id}/versions/{revision}/restoreVersion` with no
body, guarded by the eTag read just before it. It also carries that eTag in `If-Match`, which
OneDrive personal ignores on a restore (measured 2026-12-13, [F305](../limitations/F305.md)). It is
not sent while §6.1 holds sending, but for no answer from Microsoft and a first read of OneDrive not
ended yet. Its request is counted from its last check until OneDrive answers, so a switch to
read-only waits for it as for a step. A `429` holds the sending of the sync that runs when the
answer comes. The file here follows at the next sync.

A new empty file's `PUT` carries `conflictBehavior=fail` in its URL, because a `PUT` replaces by
default. Times are sent in whole seconds. An upload URL is a credential for its file: requests to
it never carry the account's token, and it is never logged (`k1drive-onedrive/src/drive/write.rs`,
`upload.rs`).

### 4.2 The guards

A guard comes from the versions the step was planned from, never from the row at send time: the
step sends a `WritePrecondition` of them (`cloud_steps/confirmed_item.rs`), and Graph's client
makes the `If-Match` of it (`if_match`, `k1drive-onedrive`'s `drive/write_guard.rs`): an upload's
from the `UploadTarget` it is given as it is. OneDrive accepts an eTag or a cTag in `If-Match`.

- **A move or a removal** (`WriteKind::Item`): the planned eTag, else the synced cTag; with
  neither, wait for a listing.
- **New content** (`WriteKind::Content`): the cTag of OneDrive's content as the row knows it,
  else the synced cTag, else the move's guard (the planned eTag). Only a content change breaks a
  cTag, so a rename in OneDrive does not hold a cTag-guarded upload back; with the eTag fallback,
  a rename gets `412`.
- **A new item**: `conflictBehavior: fail`, so a taken name gets `409`.
- **A directory's removal** is unguarded, so it is sent only under the condition in
  [sync.md](sync.md) §6.4.

A `412` means the item changed in OneDrive. The step checks once whether its own earlier request
went through (§4.5), then ends `ItemChanged`, which asks for a listing.

Why: guards are the only way two writers cannot overwrite each other, and with the request records
they make every step safe to retry.

### 4.3 Upload sessions

Every file with content goes through an upload session (`cloud_steps/content_upload.rs`), in parts
of the service's size, 10 MiB for both; a file up to that is one part. The session request carries
the guard and the file's time, but no `fileSize`, which a personal drive refuses, so a full
OneDrive shows only when a part is refused ([F39](../limitations/F39.md)).

**A part goes as a stream from the file** (`k1drive_cloud::UploadPart`): one `PUT` that says its
`Content-Length`, its bytes read from the file 256 KiB at a time while they go
(`cloud_steps/upload_content_file.rs`), each read between the checks of the file's size and time.
No part is held whole: an upload in flight holds a few reads.

**The order with the step memory**, so a crash at any point loses nothing:

1. for a new file, record the opening (place and time) before the request (§4.4);
2. record the session's address, content and offset before the first byte (`UploadSessionRecord`,
   the step memory's record of a session under way; the cloud's own is `UploadSession`);
3. record progress after each part;
4. the commit forgets the session.

**Between parts** the upload stops if sending is held (§6) or the cloud is full, keeping its
session. The next try resumes from where the cloud says the session stands, but only for the exact
content the session was opened for (`decide_upload_start`). A file changed meanwhile ends the
session.

**The hash sent is that of the bytes read here.** Before a part goes, the bytes up to its end not
hashed yet are hashed from the file (`LocalContentFile::hash_range`): whatever the cloud kept of a
part, the hash has it. A session gone on with hashes the bytes the cloud has already too; a part
sent again from where the session stands is not hashed again.

**A part is sent once.** One refused for now (`429`, `503`) ends the try with the session kept, and
holds sending (§6.2); one with no answer ends it as a lost answer, the session kept; the next try
asks the session where it stands. **A read of the file that fails** while a part goes gives the
request up before its end, so the cloud takes no part whole, and tells the account's reachability
nothing (`ContentNotRead`): a changed file ends the session, a read that failed keeps it. **A
session that ended** (`404`, `410`, `401`, `403` from its URL) is forgotten. If the cloud has the
content by its hash, the upload is committed; otherwise the next try opens a new session. **A
session whose last part went in**, its answer lost, is gone in OneDrive and followed so; Google
Drive's answers the file it made when asked where it stands, and that answer is taken as the last
part's (`go_on_with_session`), checked as below.

OneDrive refuses the last part into an item whose content changed since the session opened, and
accepts it after a rename. So the upload does not read the remote item before its last part: that
part's answer says whether the item changed. Google Drive's does read it, by the target each part
is sent with (`CloudDrive::send_upload_part`, [google-drive.md](google-drive.md) §3.2).

**The answer is checked.** The last part's answer must carry the hash of the bytes read.
Another hash is never committed (`ContentMismatch`). A new file's item is then removed in the cloud
(`mismatched_item_removals`); for an existing item, the content is recorded as this folder's own
upload (`own_upload_contents`), so a listing that brings it is not taken for the cloud's change.
Either way the content is sent again.

**A session given up** (content changed, refused for good, row gone) is queued for cancelling.
`SessionCancellations` (`cloud_steps/session_cancellations.rs`) sends the cancels, removes
mismatched items and settles request records (§4.5). One cleaning (`SessionCancellations::clean`)
does one of each at a time for as long as something goes through; the plan's task runs it as a
task of its own, one at a time, and its timer takes the next try it answers.

An upload holds a slot of the transfer pool for its whole length ([mount.md](mount.md) §5.6).

### 4.4 The empty file a session leaves

Until a new file's session completes or is cancelled, OneDrive holds the name with an empty file,
and a second request for that name gets `409`. OneDrive does not say which device opened a
session, so `NameHolders` (`cloud_steps/name_holders.rs`) decides from what this folder
recorded. The first case that holds:

| The holder | What is done |
|---|---|
| nothing any more | send again |
| this item's own session's empty file | resume in it |
| another item's live session | wait (`NameHeldByUploadSession`) |
| another item's ended session | forget that session, send again |
| a session nothing resumes | cancel it, send again |
| an unlisted empty file made while this folder was opening there | remove it (eTag-guarded), send again |
| an unbound file with the content sent | adopt it as this step's own upload |
| an unlisted empty file of nobody known | wait; never remove it |
| anything else | `NameTaken` (§4.6) |

A step sends again at most once. Someone else's empty file made inside a recorded window could be
taken for this folder's own; that is the cost of never deleting a holder this folder did not
record ([F172](../limitations/F172.md)).

### 4.5 Lost answers

Every request with one answer is recorded before it is sent ([sync.md](sync.md) §7.4). An answer
that says nothing certain (network error, timeout, `408`, a `5xx` other than `503`, an unreadable
success) is followed by one read of OneDrive (`cloud_steps/lost_answers.rs`):

| What OneDrive has | Outcome |
|---|---|
| what the request asked for | `WentThrough`: committed |
| the item as planned, or nothing at a new item's place | `DidNotGoThrough`: retried |
| the item, neither as planned nor as asked | `ItemChanged`: a listing brings it |
| another item at a new item's place | `NameHeld` |

A new item made with a requested id (Google Drive) is read by that id instead: found, the request
went through; not found, it did not.

If that read is not certain either, the step ends `Transient` and the record stays; while it
stays, the item and its directory are busy to the plan. Records left by a crash are settled the
same way by `SessionCancellations` after the first listing of the run. An upload's opening and
session are its record.

If a step's commit finds the item's row gone after it made a directory or a file, it removes what
it made (`cloud_steps/made_items.rs`). After a restart this is not done, so such a file comes
back.

### 4.6 What the answers mean

`cloud_refusal::decide_refusal` reads a refusal, a `CloudError` case: the implementation reads
the service's answer (OneDrive's: `cloud_drive/answer_error.rs`), and the daemon never reads a
status. `sync_plan_task/step_settlement.rs` decides what follows and is the one place that counts
tries ([sync.md](sync.md) §7.3).

| `CloudError` | OneDrive's answer | Action |
|---|---|---|
| none | `200`, `201` | commit |
| `NameTaken` | `409` | a file: §4.4; a directory: adopt an unbound empty one; else `NameTaken` |
| `ItemChanged` | `412` | §4.2 |
| `NotFound` | `404` | ask for a listing; for a removal, done |
| `UploadSessionEnded` | `404`, `410`, `401`, `403` from a session's URL | §4.3 |
| `NoSpace` | `507`, `quotaLimitReached` | §4.7 |
| `TooLarge` | `413` | too large: refusal for good |
| `Refused` | `400` | refusal for good, with OneDrive's message |
| `Forbidden` | `403` | refusal for good; retried after sign-in or refresh |
| `Locked` | `423` | locked by co-authoring: retried |
| `Throttled` | `429`, `503` | all steps towards the cloud wait (§6.2) |
| `SignedOut` | the token cannot be refreshed | all sending held until sign-in |
| `Failed` | another `4xx` | retried later |
| `Transient` | network, timeout, other `5xx` | §4.5, then retried with a growing wait |

On `NameTaken` the holder is kept, a listing is asked for, and the plan decides (§5). A refusal for
good is kept with the local version sent; the item is not sent again until it changes, and the
activity log records `upload-failed` once. Nothing is dropped for failing. OneDrive refuses files
over 250 GiB with `413`; nothing is checked before the request.

`Transfers.UploadEnded` says how an upload ended (`decide_upload_outcome`, by the step's outcome
and what its settlement keeps): `failed` for what only the user ends — a refusal for good, a file
too big, OneDrive full; `retry` for what passes — the network, a lock, a change while sent, a file
open for writing, OneDrive's wait; `stopped` for a pause, a sign-out, the item changed here, or its
name taken in OneDrive ([desktop.md](desktop.md) §2.1). The plan's task keeps each upload the list
had until its end is told (`upload_queue::listed_uploads`): one whose file was removed meanwhile,
which the list drops, ends under the path it was listed with last, and one a stop aborts ends
`stopped` at the abort, for no outcome of its step is settled. What the plan waits on decides:
a refusal the store keeps ends `failed`, and one the row does not say any more (the item changed
meanwhile) `stopped`; a try, the store's or the task's, ends `retry` — so does a refusal of a step
from a row that is not unsent, which the task keeps as a try of its own, and a refusal the store
could not keep, kept so as `index-error`.

### 4.7 A full OneDrive

`CloudSpace` (`sync_parts/cloud_space.rs`) owns "OneDrive is full": the quota's state is
`exceeded`, or almost nothing is left. A refusal for lack of space reads the quota at once:

- **space left**: only this file waits, as too big, until a quota read shows it fits;
- **no space**, or an unreadable quota: OneDrive is full. No content is sent, and an upload stops
  at its next part, keeping its session. Moves, renames, removals and new folders go on; a
  `507` to one of those is a failed try, retried.

The quota is read again while OneDrive is full or a file is too big, on a refresh, and at the
folder's start, since "full" is not kept across a restart.

A refusal for lack of space from another drive, the owner's of a shared folder, is no case of
`CloudSpace`: the step is refused `OwnerFull`, a failed try of that file with the reason
`owner-full`, tried again with the growing wait. The owner's quota is not read. `CloudSpace` decides when the plan's
task reads it itself, and waits a minute after such a read that failed
(`CloudSpace::is_own_read_due`).

## 5. Conflicts

What both sides' changes mean is decided by the plan's tables ([sync.md](sync.md) §6.3). For a
file, the user sees:

| Here | In OneDrive | Outcome |
|---|---|---|
| changed | changed, to other content | a conflict copy |
| changed | changed, to the same | agreed |
| changed | moved | follows OneDrive's place; content sent |
| moved | moved | OneDrive's place wins where possible |
| changed | removed | sent again as new |
| moved, not changed | removed | sent again if on disk, else removed |
| removed | changed | comes back |
| removed | moved | the removal is sent |
| new | new, same name | one item if both are directories or share content; else a conflict copy, as beside a shortcut to a shared folder |

In a conflict the local item gives up its binding. OneDrive's content keeps the name, and the local
content is renamed to a conflict copy's name and sent as new. A directory OneDrive removed that
holds files only this computer has is sent again ([F255](../limitations/F255.md)).

**The conflict copy's name** (`sync_plan/conflict_copy_name.rs`) adds this computer's name before
the last dot: `Report.docx` becomes `Report-pc.docx`, `.bashrc` becomes `.bashrc-pc`. Later tries
add a number (`Report-pc-2.docx`). The first name free on both sides, as OneDrive compares names,
wins. The computer's name is `machine_name` in the account's section of `config.toml`, else the
host name, cleaned of what a cloud name may not hold (`local/machine_name.rs`).

The rename is a step towards the folder (`RenameToConflictCopy`). Its commit writes the conflict
record in the same transaction, so no copy exists that nothing knows of. `Conflicts.List()` and
Issues, "Kept Both Versions", list the copies.

Why: this is what Windows does, so the result is what users expect, and neither side's work is
lost.

## 6. What holds sending back

### 6.1 The holds

`SendingHolds` (`sync_parts/sending_holds.rs`) owns what holds all of a folder's sending. Each cause
has its own owner, and every change wakes the plan.

| Hold | Set by | Holds downloads |
|---|---|---|
| `Stopping` | the folder's sync stopping | yes |
| `SignedOut` | a "signed out" answer, until sign-in | yes |
| `WritesNotAllowed` | the account cannot write (§2.1) | no |
| `FolderReadOnly` | the switch to read-only (§2.3) | no |
| `Paused` | the user's pause or the automatic hold (§6.3) | yes |
| `Throttled` | OneDrive asked to wait (§6.2) | no |
| `Unreachable` | Microsoft does not answer (§6.4) | yes |
| `FirstListingNotEnded` | the folder's start, until a listing ends | no |

Every hold stops every step towards OneDrive. Steps towards the folder and of the rows are never
held.

A folder shared with the account has holds of its own, on the items below its shortcut alone
(`SharedFolderHold`, from `SharedFolderStates`): `ReadOnly` while it is shared to view only (the entry is
`waiting`, with the reason `shared-read-only`, and goes once the owner gives Edit back),
`Unreachable`, `NotGranted` (the reason `not-granted`), `ChangesNotListed`, and
`FirstListingNotEnded` while its first listing has not ended
([shared-folders.md](shared-folders.md) §3.6). The queue's `Hold` property names the first hold in
this order. Only two holds change an entry's own state: `FolderReadOnly` makes it `waiting`, and
`Paused` makes it `paused`. Under any other hold, `Unreachable` for one, an entry keeps its own
state (`ready`, for example), and the folder's state says the hold (`upload_queue/mod.rs`).

### 6.2 Throttling

A `429` or `503` holds every step towards OneDrive of the folder until `Retry-After` (with a sanity
cap). Without one, the wait grows with each throttle and resets once a step goes through. Of two
named times, the later end stands. The Graph client returns a write's throttle to the step instead
of sleeping (`drive/send.rs`).

### 6.3 Pause and the automatic hold

What background work an account runs is decided in one place, `conditions/running.rs`.

**The user's pause** (`Folder.Pause(seconds)`, `Resume`) is stored as `paused_until` in
`config.toml`, so it survives a restart (`account_folder/sync_settings/pause.rs`). It holds sending, pinned
downloads, the listing and thumbnails. Opening a file and `Hydrate` go on, and programs can still
change the folder; their changes wait. An upload stops after its current part and resumes
later; a request in flight is never cut.

**The automatic hold** (`conditions/mod.rs`) holds an account back by itself:
- on a metered connection (NetworkManager), while `pause_on_metered` is on (the default);
- on battery (UPower), as `on_battery` says: `sync`, `power-saver` (the default, holds in the
  power-saver profile) or `pause`.

A missing source is no reason to hold back ([F175](../limitations/F175.md)). The settings apply to
every account. `Folder.HeldBack` says why an account holds back. The automatic hold is never stored,
and the bus does not show it as the user's pause. `Folder.SyncAnyway()` lifts it for one account
until a source or setting changes; the tray's Sync Anyway lifts it for every account that holds back
by itself.

### 6.4 No answer from Microsoft

Every request tells the account's `Reachability` (`k1drive_cloud::reachability`) whether any
answer came back (OneDrive's: `drive/send.rs`). While none comes, the hold `Unreachable` stands, so
a pinned file or an unsent change is not tried and failed file by file. Thumbnails wait too. A
program that opens a file is not held; its download fails at once.

Without any network an open of a file that is not on this computer is refused with "Network is
unreachable" (`ENETUNREACH`) within a few seconds: a connection can take long to fail. That is only
while NetworkManager says that nothing is connected and the kernel has no route to everywhere
(`conditions/network.rs`), and the cloud did not answer a question for one byte of the file within
three seconds: a server may be reached by a route NetworkManager does not manage. The answer is kept
for ten seconds, or until NetworkManager says something new. In every other state the cloud is
asked as before.

The listing keeps retrying on its own schedule, and the hold asks it for a cycle at once.
NetworkManager's "connected" asks for one too (`conditions/network.rs`). The first answer ends the
hold.

## 7. On the bus and the command line

What the bus says of what waits is a pure function of the plan's last answer (`PublishedPlan`),
the step memory and the holds (`upload_queue/mod.rs`). Nothing keeps a running sum.
`upload_queue::publish_queue_status` writes the counts, `QuotaFull` and `Transfers.Uploads`; the
plan's task calls it after each plan, after each round that settled a step, and every second
while an upload runs. The note is set by the plan's round from the hold that is shown and cleared
at the stop.

`UploadQueue.Changes` lists each unsent item, oldest first, with its kind (`mkdir`, `create`,
`update`, `move`, `delete`) and a state, the first that holds (`decide_queue_state`):

| State | When |
|---|---|
| `blocked` | a refusal for good, or a wait only the user can end |
| `waiting` | read-only, sync not running, "could not be read on disk" ([mount.md](mount.md) §7.3), or a plan fault |
| `paused` | the folder is paused |
| `running` | a step runs for it |
| `retry` | a failed try waits for its time |
| `waiting` | the quiet time, open for writing, another item, a listing |
| `ready` | a planned step, or a wait for space |

The mount answers the sync mark that Dolphin's emblem reads (`user.k1drive.sync`: `pending`,
`uploading`, `blocked`) by the same rule as `blocked` (`decide_sync_mark`). A directory's mark
covers what is below it ([desktop.md](desktop.md) §11.1). The members and pages are in
[desktop.md](desktop.md).

## 8. Testing against the test account

The requests are tested with no account: against wiremock, against the fake OneDrive
(`crates/k1drived/src/tests/fake_onedrive/`) over the mount's fixture ([sync.md](sync.md) §10),
and in the VM suite. What OneDrive itself does (§9) is checked by two tools run by hand against a
separate test account, never the user's own. How to run them:
[developing.md](../developing.md#the-guarded-upload-harness).

### 8.1 The guarded harness

`k1drive-write-test` (`tests/write-account/`) writes to a real drive, so it guarantees that it
touches only a test account's scratch folder. It refuses to start unless every guard holds:

1. `--graph-test-drive` is the drive both tokens reach, and is listed in `write_test_drive_ids` in
   the daemon's `config.toml`;
2. the drive looks like a test account: less than 1 GiB in use and fewer than 1000 items, unless
   `--large-test-drive` says it holds more;
3. every write stays in `/k1drive-write-test/<run id>/`, which the run recycles at the end. A
   proxy on `127.0.0.1` checks every request; a refused one never leaves the machine, and after a
   refusal only the cleanup is sent;
4. at most 64 MiB per file, 200 MiB of content and 500 requests per run;
5. the write token comes from `k1drivectl dev export-access-token --read-write`
   (`TokenExport.ReadWrite`), which only a development build has, and only for a listed drive.

`write_test_drive_ids` is empty by default; only the user adds a drive to it, by hand.

### 8.2 The stress run

`tests/stress/stress_uploads.py` changes real files in a read-write test account's folder, then
checks through Graph that OneDrive holds exactly what the disk has. It refuses an account whose
drive is not in `write_test_drive_ids` ([tests/stress/README.md](../../tests/stress/README.md)).

## 9. What is assumed of OneDrive

What the code relies on, and the check of §8.1 that tests it:

| Assumed | Checked by |
|---|---|
| `conflictBehavior=fail` in a `PUT` URL refuses a taken name | "an empty file: conflictBehavior=fail in the URL" |
| `If-Match` works on a 0-byte `PUT` | "an empty file: If-Match" |
| a small file is one session request with its guards, time and hash | "a small file" |
| a rename onto a taken name gets `409`, whatever the case | "a rename to a name that is taken", "names collide" |
| 10 MiB fragments, and resuming from the session's status | "a large file" |
| an edit in OneDrive during a session fails its last fragment | "an edit in OneDrive during a session" |
| a session opened with the file's time keeps the cTag | "a session opened with the file's time" |
| a rename in OneDrive during a session does not stop it | "a rename in OneDrive during a session" |
| a cTag guard passes a rename and fails after an edit | "a content guarded by its cTag" |
| a removal goes to the recycle bin | "a delete goes to the recycle bin" |
| a token refreshed after switching to read-only cannot write | "the token exported after the switch back" |
| the delta listing returns `k1drived`'s own changes with their eTags | "delta returns the run's own changes" |
| an open session holds its name; cancelling frees it | `--only placeholders` |
| a restore of a revision shows its content at once, adds one revision, changes the cTag and comes back in delta; `If-Match` on it is not relied on, as OneDrive personal ignores it (measured 2026-12-13: a stale eTag went through) | "a revision is restored under its eTag" (`--only revisions`) |

Also measured: a personal drive refuses `fileSize` in a session request
([F39](../limitations/F39.md)); OneDrive takes 250 GiB in one file; it moves an eTag without a
content change; `If-Match` accepts a cTag.

## 10. Known limits

From [`../limitations/`](../limitations/README.md):

- Consent to write stays with Microsoft ([F66](../limitations/F66.md)).
- A session request carries no size ([F39](../limitations/F39.md)).
- An open session holds its name ([F172](../limitations/F172.md)).
- No local trash, and no confirmation of a removal ([F302](../limitations/F302.md)) but in a folder
  shared with the account ([F315](../limitations/F315.md)).
- A restore of a revision is guarded by the eTag read just before it ([F305](../limitations/F305.md)).
- A directory holding what the folder cannot show cannot be removed here
  ([F299](../limitations/F299.md)), nor that item's name used ([F304](../limitations/F304.md)).
- A change made while `k1drived` is not running is never a move or a removal in OneDrive
  ([F298](../limitations/F298.md)).
- A file never uploaded keeps a directory OneDrive removed ([F255](../limitations/F255.md)).
- A move between accounts is a copy and a removal ([F124](../limitations/F124.md)), and so is one
  between the account's files and a folder shared with it ([F312](../limitations/F312.md)).
- Removing a shared folder itself removes its shortcut alone ([F315](../limitations/F315.md)).
- No links or special files ([F300](../limitations/F300.md)); the executable bit stays here
  ([F303](../limitations/F303.md)).
- Move to Trash downloads the file before KDE Frameworks 6.21 ([K34](../limitations/K34.md)).
- No automatic hold without NetworkManager, UPower or power-profiles-daemon
  ([F175](../limitations/F175.md)).
- A lost database loses its unsent removals, moves and open sessions ([D36](../limitations/D36.md)).
