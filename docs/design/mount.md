# The mount

How `k1drived` serves a folder: the mount, the backing directory, the kernel's requests, reading
and downloading, freeing up space, the start-up check, the end of a mount, and how file managers
learn of changes. The terms are those of the [Glossary](README.md#glossary).

## 1. Scope

This document covers `crates/k1drived/src/mount/` (its `mod.rs` lists the parts), the disk side
of `folder_steps/`, the content sources in `content_source/`, which read through the account's
`CloudDrive` ([cloud-services.md](cloud-services.md) §3), OneDrive's download client in
`crates/k1drive-onedrive/src/drive/`, and the transfer pool in
`crates/k1drive-cloud/src/transfer_pool.rs`.

Elsewhere: the item and who writes it in [sync.md](sync.md) §2–§4; the plan and its steps in
[sync.md](sync.md) §6–§7; a folder's start and stop in [sync.md](sync.md) §9; uploads and the access
mode in [writes.md](writes.md); pins in [pinning.md](pinning.md); the bus and Dolphin in
[desktop.md](desktop.md); choosing a folder in [accounts.md](accounts.md).

## 2. The mount and its parts

### 2.1 `ItemMount`

`ItemMount` (`mount/item_mount.rs`) holds the parts of one folder's mount and has no behaviour of
its own. Each part owns its state; its decisions are pure functions tested without a mount. The
parts are made in one order (`item_mount/build_order.rs`). The start-up check (§7) runs before
anything reads the rows, and entries still set aside are removed only after it.

`ItemMount::build` answers a mount that is not over the folder yet; `ItemMount::serve` puts it
there with `fuser`: `nosuid`, `nodev`, no `allow_other`, and four threads with a kernel connection
each. Before that, a second descriptor of the backing directory goes to the rest of `k1drived`,
which from then on reaches the folder on disk only by descriptor. Tests use a mount that is built
but not served; only the VM suite mounts.

| Part | State it owns |
|---|---|
| `BackingDirectory` | the descriptor of the folder on disk |
| `PlaceChanges` | the count of name changes in progress (§3.2) |
| `RecordedPlaceChanges` | none: the order of a name change on record (§3.4) |
| `AccessModeSwitch` | read-only, read-write, or read-only for good |
| `WriteOperationThread` | the queue of change jobs |
| `ReadConnections` | one read-only database connection per mount thread |
| `ItemHandles` | open handles, and which items have a writer |
| `ItemDownloadStates` | running downloads and their waiters |
| `ItemInotifyBridge` | the queue of announcements (§9) |
| `MountTakeDown` | whether a take-down was asked, and why |

### 2.2 The threads

- **The mount's four threads** answer reading requests and take programs' writes. Each answer reads
  the rows in one read transaction on the thread's own connection, so a row and its path are of one
  moment. None waits for the listing, a commit or the tree lock.
- **The runtime** does what waits for OneDrive. The mount's thread reads the rows first and hands
  values on, so no mount thread is held by a fetch.
- **The write-operation thread** makes every change (§2.3).
- **The bridge's thread** sends announcements (§9); **the database's thread** writes every row.

### 2.3 The write-operation thread and the tree lock

Every change of the backing directory and its row is one job of one thread
(`write_operation_thread.rs`), under the folder's tree lock. That covers a program's make, remove,
rename, open for writing, truncate, time, executable bit and last close, and also every step
towards the folder, a landing, a free-up and the switch to read-only. The commit of a step towards
OneDrive takes the tree lock too; the listing does not ([sync.md](sync.md) §3).

The kernel's reply moves into the job, so a program hears that its change was made only once the
row is written. A stopped thread finishes the job in flight and fails the queued ones. Locks are
taken in one order, written out in `place_changes.rs`.

Why: no step runs beside a program's change, and no two renames interleave. Cost: one slow job
holds every other change of that folder.

### 2.4 The access mode switch

A mount starts read-only, and the folder's start applies the account's mode before any plan
([sync.md](sync.md) §9.2). A read-only folder shows no write bit and answers every change `EROFS`.
A change checks the mode on the mount's thread before it queues a job, so a program is refused at
once, and again in the job, which is the answer that counts. The switch to read-only is itself a
job, so no operation is half done across it. A mount that asked for its take-down is read-only for
good (§8.1). Uploads are in [writes.md](writes.md) §2.

## 3. The backing directory

### 3.1 What it holds

The backing directory is the folder on disk (`mount/backing_directory.rs`). It holds the downloaded
copies, what was made here, and the OneDrive directories that contain something on disk. A download
is built in a file with no name (`O_TMPFILE`), so no listing shows a partial file and a crash
leaves nothing behind.

`k1drived`'s own names begin `.k1drive-` (`k1drive_fs::directory_entry_name`): an entry set
aside, a temporary name of a swap and a new folder's name (`folder/disk.rs`). The temporary name is
made by the sync plan, which owns its beginning (`k1drive_tree::TEMPORARY_NAME_PREFIX`). The
mount hides them and refuses them to programs.

### 3.2 A row finds its file by the path of its local version

No file handle is stored: a row's file is at its local path, since only `k1drived` reaches the
backing directory while the mount is up. For a name change (make, rename, remove) the disk changes
before the row (§3.3), so a reader could read a row, then open its path after a rename and find
nothing or another file.

`PlaceChanges` keeps a count that is odd while a name change is in progress. Every open by a row's
path outside the write-operation thread uses `PlaceChanges::open_at_row_path`: wait while the count
is odd, read the row and path, open, and check the count again; if it moved, retry, and for the last
try hold the lock no name change can begin under. A stat for a file's blocks (`stat_at_row_path`)
never waits; if it cannot get a clean answer it reports no blocks.

### 3.3 The order of disk and row

**A row never says a copy is clean while the disk may hold the user's bytes, and never says content
is on disk that the disk does not hold for good.** Content and names go opposite ways:

- **Writing content: the row first.** The first writer's open writes `OpenedForWriting`, marking the
  content changed and keeping the content from before. Bytes then go to the backing file with no
  row touched. The last close writes `ClosedChanged` with the file's size and times, or
  `ClosedUnchanged`, which restores the former content.
- **Make, rename, remove: the disk first.** The record (§3.4), the disk, then the row, which takes
  the record in its transaction. A backing file made for a writer (an empty file not on disk
  opened for writing, `O_TRUNC`) goes record, row, file instead; a reader in between waits.
- **A landing**: the file is synced with no lock held, then one job links it and makes the row say
  on disk (§5.4).
- **A free-up**: the row says not on disk first, then the copy goes (§6).

If the database refuses the row, the disk change is undone and the program gets the errno. If the
undo fails, the record stays and the mount asks for its take-down (§8.1).

**Nothing is replaced.** Every move uses `RENAME_NOREPLACE`. A place the rows say is free but the
disk holds is `EEXIST` to a program and an obstacle to a step. A removal, or a move over an entry,
first renames that entry to `.k1drive-aside-<id>` in the root and deletes it after the row is
written. A directory holding entries no row knows is not set aside; it stays, without its mark.

Steps towards the folder keep the same order (`folder_steps/mod.rs`, through the part of §3.4).
Taking OneDrive's new content sets the old copy aside before the commit, so a crash cannot leave
old bytes under a new row, where the check would take them for the user's edit. Why: a crash never
loses the user's bytes and never leaves a row pointing at nothing.

### 3.4 A name change is recorded before the disk changes

Before a name change touches the disk, it is written to `place_change_records`
(`crates/k1drive-tree/src/item_store/place_change_records.rs`) in its own transaction. A record
(`PlaceChangeRecord`) is an entry made, moved, moved over another, set aside, or a landed file
linked. It names items by local item id and places by directory and name. It goes in the
transaction that writes the row, or alone when the change was undone.

One part keeps this order for every caller (`recorded_place_changes.rs`): a program's make, rename
and remove, a step towards the folder, and a landing give it their record, their change of the disk
and their row, and turn its answer into an errno or an outcome. A change the disk refuses takes its
record; one whose row is not written is undone, then its record taken. An undo that fails, or an
entry set aside that cannot be put back, leaves the record and asks for the take-down (§8.1).

If `k1drived` dies between record and row, the start-up check finishes or undoes exactly that
change (§7.1). The entry can only be at a place the record names, so nothing is guessed. Cost: one
more transaction per name change.

### 3.5 The marks

The backing directory carries extended attributes, the marks:

| Mark | On | Says |
|---|---|---|
| `user.k1drive.root`, `.drive` | the folder | its id and its account's drive |
| `user.k1drive.cloud-file-system` | a shortcut's directory | the shared folder it shows, `<drive id>/<folder id>` ([shared-folders.md](shared-folders.md) §3.3) |
| `user.k1drive.item-id` | OneDrive entries on disk | which OneDrive item it is |
| `user.k1drive.state` = `hydrated` | a whole copy | it holds that item's content |
| `user.k1drive.ctag` | a whole copy | which content |
| `user.k1drive.progress` | an unfinished download | the content tag and bytes so far (§5.3) |

A landing, an upload's commit and the start-up check write them. A file the user overwrote carries
only the item id. No program can write a mark (§4.2) and no kernel request reads them: they serve
the start-up check and a lost database (§7). Without the content tag, an old clean copy could not be
told from an edit.

The attributes a program reads through the mount (`user.k1drive.item-id`, `.state`, `.pin`,
`.sync`, and `.shared` on a shortcut's directory) are not these marks. The mount answers them from
the row, the plan and the shortcut's state (`item_lookup.rs`).
A directory's `.state` and `.sync` describe what is below it ([desktop.md](desktop.md) §11.1).
Dolphin's emblems read them.

## 4. What a request of the kernel does

### 4.1 The requests

A node id is the local item id. Every answer comes from the local version, with the four
exceptions of [sync.md](sync.md) §3. `item_kernel_requests.rs` maps each request to its function.

| Request | Threads | Does | Row change |
|---|---|---|---|
| lookup, getattr | mount | one row by name or id | — |
| readdir(plus) | mount | the rows, read once per handle | — |
| getxattr | mount | the attributes of §3.5 | — |
| open to read | mount | on disk: the file; else a handle only | — |
| read | mount, runtime | §5 | — |
| open to write, truncate | mount, runtime, write | not on disk: download first | `OpenedForWriting`, `Truncated` |
| create, mkdir | mount, write | the entry made | `Made` |
| unlink, rmdir | mount, write | set aside, then removed | `Removed` |
| rename | mount, write | the entry moved | `Moved`, `SavedOver` |
| setattr time, mode | mount, write | the time; the executable bit only | the same |
| write, fsync | mount | into the writer's file | none |
| release | mount, write | a writer's last close | `ClosedChanged`, `ClosedUnchanged` |

An open with `O_TRUNC` and a truncation to zero download nothing. A read, an open to write and a
truncation that wait on the runtime are kept by the request's number
(`kernel_requests::InterruptibleRequests`): the kernel's interrupt, sent when the waiting program
takes a signal, gives the wait up and answers `EINTR`; a download goes on, only its waiter is
dropped. A program killed while it waits is let go at once. `fsyncdir` syncs the directory
and the database log. Attributes come from one function (`item_attributes::to_item_attributes`):
`0644` or `0755`, no write bit when read-only, for a web link or in a folder shared to view only,
and the backing file's blocks. The kernel caches
attributes and names for one second.

**One content per handle.** A handle on a file not on disk reads only the content it was opened as
(§5.5). A node whose row is gone or hidden is `ESTALE`, but a request carrying the handle of a file
removed or saved over while open is answered from the handle's own file.

### 4.2 The requests answered as a local folder answers them

| Request | Answer |
|---|---|
| statfs | the backing filesystem's space; names up to 255 bytes |
| access | `EROFS` for a write when read-only; allowed otherwise |
| ioctl | `ENOTTY` |
| poll, fallocate, copy_file_range, lseek, statx | `ENOSYS`: the kernel does it itself (statx from getattr, with no birth time) |
| tmpfile (`O_TMPFILE`) | `ENOSYS`: the kernel answers `EOPNOTSUPP` |
| symlink, link, special files | `EPERM` ([F300](../limitations/F300.md)) |
| setxattr, removexattr | `ENOTSUP` ([F300](../limitations/F300.md)) |
| rename with `RENAME_EXCHANGE` | `EINVAL` |
| a `.k1drive-` name | hidden: lookup `ENOENT`; make or rename `EPERM` |
| `.Trash…` in the root | mkdir `EPERM` |

The trash is refused so that removals go to OneDrive's recycle bin.

### 4.3 Errnos

| A program gets | When |
|---|---|
| `EROFS` | a change when read-only, in a folder shared to view only or whose changes are not listed ([F314](../limitations/F314.md)), or after a take-down request |
| `EXDEV` | a rename between the account's files and a folder shared with it, or between two such folders ([F312](../limitations/F312.md)) |
| `ESTALE` | the row is gone, or the handle's content is outdated (§5.5) |
| `EEXIST` | the place is taken in the rows, on disk, or in OneDrive ([F304](../limitations/F304.md)) |
| `ENOTEMPTY`, `ENOENT` | the database refuses a removal or a make ([F299](../limitations/F299.md)) |
| `EACCES` | an open to write or a truncation of a web link ([F307](../limitations/F307.md)) |
| `EPERM` | a rename onto a web link ([F307](../limitations/F307.md)); a shared folder's own directory, or a directory of the account's that holds one, moved into another shared folder ([F312](../limitations/F312.md)) |
| `EAGAIN` | OneDrive asks the account to wait (§5.6) |
| `EINTR` | a wait for OneDrive interrupted by a signal the program takes (§4.1) |
| `ENOSPC`, `EDQUOT` | out of space |
| `EIO` | the database or a download failed; a row breaks the rules |
| `EBADF` | a handle with no file, or that may not write |

## 5. Reading a file that is not on disk

### 5.1 Ranges of the content opened

A read through a handle opened not on disk is decided against the row as it is now
(`item_read_origin.rs`):

- the content has landed, or is kept from before a writer: read the backing file;
- a download of that very content is far enough ahead: read its file;
- otherwise fetch the range from the cloud (`ItemRangeFetcher::fetch_range`, through
  `CloudDrive::read_content_range`). The kernel's interrupt gives it up (§4.1).

An answer that starts elsewhere or ends early fails the read with `EIO`. A file read as ranges holds
a transfer pool slot like an open, so what a program reads goes before background downloads.

### 5.2 When the whole download is due

The whole download is due once the bytes read as ranges through one open reach
`[transfers] download_after` (1 MiB by default; 0 downloads at the first read), or the whole of a
smaller file: the file is downloaded whole in the background. Reads continue as ranges, then from
the download, then from the landed copy. A program that reads only a file's start downloads nothing
more. Why: a peek costs a range, and a full read gets one checked download.

The bytes are counted per open, in its handle (`item_handles::BytesReadAsRanges`), and the reads of
separate opens never add up, whether one comes after another or two programs read at once. Why: the
count lives exactly as long as the open, so nothing is left of it to clean up, and an open reads one
content, so bytes of an old content never count toward a new one. The count starts over once it
made the download due: a download that ends without landing is asked again after as many bytes
again.

The rule is asked at the open of a file that is not on disk and at every read of it
(`item_download_states::is_whole_download_due`). An open reads nothing, so it downloads an empty file
alone, whose reads never ask the mount for a byte. `download_after` 0
downloads at the first read, not at the open. The download of an empty file asks OneDrive nothing:
its 0 bytes are whole as they are, so it lands offline and signed out too, through the same landing
and announcements as any other.

### 5.3 The whole download

`ItemDownloader` downloads one item's given content for a `DownloadAsker`: a read or an open that
made its whole download due (§5.2), an open for writing, `Files.Hydrate`, or the plan's step for a
pinned file. A second ask for the same content joins the running download.

1. **Fetch** into a nameless file, through `CloudDrive::read_content`. Each fetch reads what the
   service says of the content afresh (OneDrive's: the item's metadata) and streams from where the
   bytes stop. A failed try's unfinished file of the same content tag is resumed.
2. **Hold against the asked content.** Every answer is compared with the asked content before a
   byte is written. Another content ends the download (§5.5). An answer with no size is refused,
   and a size of 0 for a content that has bytes counts as another content.
3. **Check** the hash as bytes are written, of the drive's kind (`CloudDrive::content_hasher`;
   OneDrive's is QuickXorHash). A content with a hash never lands unless it matches. A file
   without one lands with a warning ([F34](../limitations/F34.md)).
4. **Checkpoint** now and then: sync and write `user.k1drive.progress`.
5. **Sync** the data, time and marks, with no lock held.
6. **Land** (§5.4), end the download in its states, announce (§9), answer the waiters.

How a download ended is decided by its end alone (`decide_download_failure`,
`decide_download_outcome`), and told as its entry of `Transfers` goes, with its slot
([desktop.md](desktop.md) §2.1). Why is a code (`DownloadFailure`): `no-disk-space`, `network`,
`io-error` (an `EIO`, which says no cause: the stream, OneDrive's answer or the disk here),
`signed-out`, `throttled`, `changed-in-onedrive`, `place-held`, `stopped` or `local-error`. A
download a program waits for that does not land failed, and its `failed` event says the code. The
plan's own download failed only on a full disk; what passes by itself is retried; anything else
stopped it, and the next plan decides.

A pinned file of 100 MiB or more, which nothing waits to open, downloads in parallel parts
(`content_source/source/parts.rs`). Extra streams take only large slots nothing else waits for.
Each part is hashed at its offset into the whole file's hash (`CloudDrive::content_hasher_at`),
which a hash kind with no parts would not allow.

### 5.4 Landing

The landing (`item_download_landing.rs`) is one job of the write-operation thread. Through the
part of §3.4 it writes the record, links the file under the name the row has by then, makes and
marks missing directories above, syncs the directories, and commits. A program's download commits
if the local content is still the one downloaded (`commit_landed_content`). The plan's download
commits only if every version is still the one planned from (`commit_download_content`), and first
checks that a pin still holds ([pinning.md](pinning.md) §3).

| The landing finds | Result | The waiter hears |
|---|---|---|
| the row as downloaded | linked; on disk | landed |
| that content on disk already | nothing linked | landed |
| the row changed or gone | nothing linked, or the link undone | `ESTALE` |
| something at the name | nothing replaced | `EEXIST` |
| a link that cannot be undone | take-down (§8.1) | the errno |
| no pin for the plan's download | nothing linked, unless a program asked too | `EIO` |

### 5.5 Another content

A program never reads bytes of one content at the size of another. A read learns of new content in
one of three ways:

- **A listing's step** changes the row's content. Handles opened as the old content get `ESTALE`;
  the next open reads the new one.
- **A download's answer** names another content. The download stops before writing a byte, its
  waiters get `ESTALE`, and the fact is remembered until a later answer matches.
- **A range** cannot tell where the drive's range answer names no version, as OneDrive's does not
  ([F297](../limitations/F297.md)).

Why: a file mixed from two versions is corrupt with no error to say so.

### 5.6 The transfer pool, a throttle, a pause

Every transfer of an account takes a slot of its transfer pool
(`k1drive-cloud/src/transfer_pool.rs`). The pool grows while work waits, up to `[transfers] max`,
and halves on a `429` or `503`. A free slot goes first to a file being opened, then to metadata,
then to background transfers.
`[transfers] large` limits the transfers of 100 MiB or more that run at once; an open is never
counted as large. The numbers are in `transfer_pool.rs`, and all are chosen, not measured.

**A throttle.** While OneDrive asks the account to wait, a program's open of a file not on disk, a
range, a download before a write and `Files.Hydrate` fail at once with `EAGAIN`. A download already
receiving bytes finishes; the plan's pinned download waits.

**A pause** holds back everything but opens. A paused download that a program asks for moves to an
open's slot, so a program never waits for a pause ([writes.md](writes.md) §6.3).

## 6. Freeing up space

Freeing up removes a file's downloaded copy; the file stays in the folder, not on disk
(`item_free_up.rs`). Each file is one job, decided by the first case of `FreeUpDecision` that
holds:

| The file | Free-up |
|---|---|
| a pin holds it ([pinning.md](pinning.md)) | left |
| changed here, or never in OneDrive | left: the only copy |
| open for writing | left |
| being downloaded, or a step runs for it | left |
| the local content is the synced one | freed |
| not on disk, or a directory | nothing to free |

The row says not on disk first (`commit_freed_content`), then the copy is removed and announced
(§9). A crash between the two leaves a whole copy under a row that says not on disk; the start-up
check reads it as a copy that landed before its row (§7.2). A directory is freed one file per job,
so a program's change waits for at most one file. An open that finds a clean copy missing marks the
row not on disk and reads from OneDrive. A copy that was set aside and could not be removed is gone
from the folder and not counted as freed: its space is taken until the next start removes it.

Why: a copy changed here is the only one, and the row-first order makes a crash harmless.

## 7. The start-up check

### 7.1 One place at a time

The start-up check (`backing_directory_check.rs`) runs while the mount is built, before the mount
covers the folder and before anything reads the rows. It is the only code that reads the disk to
learn what the folder holds. **It does not guess what a person did while `k1drived` was not
running.** It compares the rows with the disk one place at a time, and never matches marks across
places ([F298](../limitations/F298.md)).

1. **Records first** (`place_change_settlement::decide_settlement`). A written row is kept, and a
   new item's entry gets its row. A move or a set-aside is undone on disk, so the plan or the
   person can do it again. A landed file is kept if the row still has its content. An undo that
   cannot be done drops the record.
2. **The rows**, read once.
3. **The backing directory**, read once, with its marks.
4. **The walk** over every place, a directory before its contents. Each place is decided by
   `disk_finding::decide_finding`, a pure function.

Why: a copy, a restored backup and a power loss look like a move or a removal by hand, and a wrong
guess would change OneDrive and every other device.

### 7.2 The cases

Content is compared by size, time in whole seconds, and the content tag mark (`compare_content`).

| The row says, at that place | The disk has there | Finding |
|---|---|---|
| a file or a directory | an entry of that kind | the same, or changed here |
| a file a writer held open at the stop | a file | changed here |
| a file not on disk | a whole copy of the row's content | `CopyLandedBeforeRow` |
| a file not on disk | any other file | changed here |
| a OneDrive file not on disk, or a directory | nothing | nothing changed |
| a OneDrive file on disk | nothing | not shown any more |
| a OneDrive item | an entry of the other kind | `NotShownAnyMore` |
| an item OneDrive never had | nothing, or the other kind | `Removed` |
| nothing | an entry marked with an item id no row has | `MarkedWithoutRow` |
| nothing | any other entry | `Made` |

A file a writer held open counts as changed, because bytes may have been written that size and time
do not show. `MarkedWithoutRow` applies only when no other entry carries that id. "Not shown any
more" drops the local and synced versions and keeps the binding; the plan then shows the item again.
**Nothing is removed in OneDrive**, even for a copy changed here. The check writes marks only for an
item id on a OneDrive entry, and to clear the marks of an entry that becomes the user's new item.

### 7.3 What cannot be read

A part of the backing directory that cannot be read (an unlistable or too deep directory, an entry
that is neither file nor directory, unreadable marks, a record that stands) is left alone. Its rows
are held (`DiskFindings::list_held_items`): nothing of them is sent while this mount is up, and the
upload queue shows them as "could not be read on disk" ([writes.md](writes.md) §7). No other row is
held for them.

### 7.4 A lost database

A lost database, or one of a layout that is not brought to today's in place, is made again
([D36](../limitations/D36.md)). The check then finds every entry without a row:
- an entry marked with an item id no other entry carries is bound to that id, in the drive the
  nearest directory above it says (`user.k1drive.cloud-file-system` of a shortcut's directory, which
  is the place of that shared folder again, else the folder's);
- a whole copy with a content tag mark gets that content, and counts as clean once the full listing
  the start asks for, of the cloud file system the entry is of, brings the cloud version and the plan
  compares the two;
- any other file is changed here, and an unmarked entry is a new item.

Unsent removals and moves that left nothing on disk are lost.

## 8. The mount's end

### 8.1 The take-down

A part that cannot keep the disk and the rows in agreement asks for the mount's take-down
(`MountTakeDown::ask`). Examples are a failed undo, or an entry set aside that cannot be put back.
The mount becomes read-only for good, and the folder's owner stops the sync, takes the folder down
and restarts it later ([sync.md](sync.md) §9.4). The new start-up check settles the change from its
record.

### 8.2 The stop

`ItemMount::stop` runs once: the write-operation thread stops, then the bridge; downloads are
aborted, and the requests waiting on the runtime are answered `EIO`; the FUSE connection is aborted,
so that a program holding a file cannot keep the session, and the store with it, past the stop; the
mount, which fuser leaves over the folder once its connection is gone, is taken off, found by the
connection's device (`FuseConnection::take_off_dead_mount`, `fusermount3 -u -z`); the session is
waited for; and the write bits are removed from the folder on disk. A program that held a file gets
an error ([F296](../limitations/F296.md)). No start follows a Forget, a take-down whose store stays
open, or a package's removal: the stop itself gives the folder back.

The daemon's stop (`daemon/stop.rs`) cuts every request in flight at once ([sync.md](sync.md) §8.5),
lets the store's writes under way finish, and then stops each folder's mount so. It waits for that
with no bound of its own: systemd's `TimeoutStopSec` kills a stop that hangs, which is a crash
(§8.3). A second signal ends the wait: before the process exits, the mount still over a folder is
taken off, detached (`fusermount3 -u -z`), so that only a crash leaves a mount whose daemon is gone.

### 8.3 A stale mount

A dead `k1drived` leaves its mount, and every path in it fails with "not connected".
`stale_mount.rs` detects this from the kernel's mount table and a `statfs` that fails at once, not
from the folder's attributes, which the kernel caches. A stale mount lets nothing into the folder.
The next start takes it off with `fusermount3 -u -z`, before the folder is looked at
(`account_folder/folder_lifecycle/bring_up.rs`) and again in the mount's build.

### 8.4 The write bits

While a mount covers the folder, the backing directory has its write bits. The build gives them
back before the start-up check; a stop and a failed build take them off (`0555`, `0444`), so that
nothing is put there by mistake while nothing serves the folder, and the daemon's stop tells the
desktop to re-read the folder, which is then a plain directory of the files on disk
([F296](../limitations/F296.md)). A Forget gives the write bits back for good.

Two ends leave them, until the next start gives them back: a stop that a second signal cut (§8.2)
leaves them as far as the cut came, and a daemon that dies takes nothing off. Its stale mount (§8.3)
covers the folder; after a reboot, which takes the mount away, the folder is a plain directory with
its write bits. What is changed there meanwhile is found by the start-up check alone.

Why: changes made while nothing serves the folder could be found only by the start-up check, which
does not see moves or removals.

## 9. Telling others what changed

The kernel tells inotify watchers what a program does through the mount. A step, a landing, a
free-up or a pin changes the disk and the rows behind the kernel's back, so nobody is told and the
kernel keeps its cache.

The inotify bridge (`item_inotify_bridge.rs`) queues announcements by local item id and place:
`Appeared`, `Vanished`, `ContentChanged` and `MarksChanged`. A move is a vanish and an appear.
`Vanished` carries the former place, which the step takes before its commit. Its
thread has each one performed as a system call through the mount (`mknod`, `unlink`, `utimensat` and
the like), so the kernel tells its watchers. The mount knows the bridge's requests by the thread id
they come from and answers them from the rows and the announcement, changing nothing. For `ContentChanged` the
kernel's cached pages are dropped first (`FUSE_NOTIFY_INVAL_INODE`).

`MarksChanged` makes a file manager re-read the attributes of §3.5: after a pin, after the plan
changes the sync mark, and on a directory when its counts below turn to or from zero, a download
below it starts or ends, or an item below it becomes blocked. A program's own requests are never
announced.

A change is announced only once everything its attributes are answered from says it: the row is
committed, and a download that ended runs no more in its states. A file manager reads the
attributes again on the event, once; it must read the change's end, never `hydrating`.

The system calls are made by a helper, a process of its own for each mount
(`announcing_helper.rs`): `k1drived` again, started with an argument of its own, with a socket to the
daemon and nothing else of it. A thread of the daemon that is in a system call in the daemon's own
mount when the daemon is killed waits for itself. It cannot be ended, the connection is never cut, and
the folder lets nobody in until the computer is started again. A helper is let go when the daemon is
gone, and ends. One that dies is replaced; while there is none, changes are not announced, and the
folder is served all the same.

Before mounting, the daemon chooses a random source name for this session. It finds the
connection by that name in the kernel's mount table. The helper checks the same source, device,
mount ID and FUSE root on an open directory descriptor. If any check fails, the bridge skips
announcements. The bridge publishes its
socket before the startup handshake so shutdown can interrupt a replacement helper too.

A helper opens the folder once, when it starts, only if it is the mount it is for, and makes every
call from there: one that comes late, after the mount is gone, fails, and never reaches the folder on
disk or the next mount. Its requests are known as the bridge's until its process has ended, also
after the bridge gave it up: taken for a person's, an `unlink` of it would delete the file. The stop
waits a few seconds for an answer, then gives the helper up, so that the mount's connection can be cut,
which ends whatever the helper waits for. The bridge waits up to three seconds for the
thread after giving up the helper and up to three more after cutting the connection.

Why: file managers watch with inotify, and a row written by `k1drived` raises nothing. Cost: each
announcement is extra requests through the mount.

## 10. Known limits

- No folder while `k1drived` is not running, only the files on disk, read-only
  ([F296](../limitations/F296.md)). Only the user who runs it reaches the folder
  ([F301](../limitations/F301.md)).
- A range is not checked against the content ([F297](../limitations/F297.md)); a file without a
  hash lands unverified ([F34](../limitations/F34.md)).
- A program that reads a file to look at it may download it ([K1](../limitations/K1.md)).
- No links, special files or user attributes ([F300](../limitations/F300.md)); the executable bit
  stays local ([F303](../limitations/F303.md)).
- Changes by hand while `k1drived` is not running are never a move or a removal in OneDrive, and
  an edit that keeps size and time is not seen ([F298](../limitations/F298.md)).
- A lost database costs a full listing and unsent changes that left nothing on disk
  ([D36](../limitations/D36.md)).
- An unfinished download does not survive a restart.
- A row the start-up check held stays held while that mount is up.
- A rename into or out of a folder shared with the account is `EXDEV`
  ([F312](../limitations/F312.md)); `rm -r` of one shared to view only stops at its first file
  ([F315](../limitations/F315.md)).
- During a throttle, a read through the page cache fails with `EIO`, not `EAGAIN`; so an open is
  refused at once instead, which a program sees as `EAGAIN`.
- A directory with nothing on disk shows the time the mount started.
- `k1drived` still asks its own mount in a few rare places: the state of one path asked over D-Bus, the
  conflicts looked over after a listing, the paths compared when a folder is added or an account is
  removed. Killed within such a question, which takes well under a millisecond, it does not end (§9).
