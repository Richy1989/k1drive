# K1Drive design

K1Drive is a OneDrive and Google Drive client for Linux that works like Windows' Files
On-Demand. Each account's folder is a FUSE mount that `k1drived` serves as the user. Every file
of the drive is there at its real name, size and time, and a file that is not on disk is fetched
when a program reads it.

These documents are for someone who will review or change the system: what the parts are, what
holds between them, and why. How one function works is in its module doc.

## What it supports

- **Accounts.** Several accounts, each with its own folder: of OneDrive, personal or work or school,
  and of Google Drive.
- **Folders shared with the account** and added to its files sync as its own, in the owner's
  drive ([shared-folders.md](shared-folders.md)). A SharePoint library added so is not synced.
- **Access mode**, chosen when an account is added and changeable later. A read-only folder
  refuses every change (`EROFS`), and its sign-in asks for a permission to read alone: OneDrive's
  `Files.Read` (with `User.Read` and `offline_access`), Google Drive's `drive.readonly`. A
  read-write folder
  ("Two-way sync") uploads what changes in it ([writes.md](writes.md)).
- **Desktops.** `k1drived`, `k1drivectl` and the window need no Qt or KDE library. The window
  runs on any desktop, under Wayland or X11. The Dolphin plugins need KDE Frameworks 6.13 or later.
  Below 6.21, "Move to Trash" in the folder downloads the file first (K34).
- **System.** FUSE 3. The folder's filesystem must support `O_TMPFILE`, sparse files and `user.*`
  extended attributes. A probe checks them when the folder is chosen.

## The parts

```mermaid
flowchart LR
    daemon["k1drived<br/>k1drived, k1drive-tree,<br/>k1drive-cloud, k1drive-onedrive,<br/>k1drive-google-drive, k1drive-oauth,<br/>k1drive-fs, k1drive-proxy"]
    program["Any program"] -- "open, read, write" --> kernel["Linux kernel<br/>FUSE"]
    dolphin["Dolphin plugins<br/>dolphin/, C++"] -- "lstat, getxattr" --> kernel
    kernel -- "FUSE requests" --> daemon

    subgraph clients["Clients"]
        window["k1drive: window and tray<br/>k1drive-window"]
        ctl["k1drivectl<br/>k1drivectl"]
    end
    window -- "D-Bus" --> daemon
    ctl -- "D-Bus" --> daemon
    dolphin -- "D-Bus: menu and actions" --> daemon

    daemon -- "HTTPS, through<br/>the proxy set" --> cloud["Cloud drive:<br/>Microsoft Graph or<br/>Google's Drive API"]
    backing[("Backing directory<br/>the folder on disk")]
    daemon -- "descriptor opened<br/>before the mount" --> backing
    daemon --> store[("Store, per account<br/>fuse.sqlite")]
    daemon --> secrets["Secret Service<br/>refresh tokens"]
```

- **`k1drived`** does all the work for every account. It is a systemd user service, started by
  D-Bus activation.
- **The window** (`k1drive`) shows what the daemon publishes and calls its methods. It never
  touches the folder.
- **`k1drivectl`** does from the command line everything the window does.
- **The Dolphin plugins** draw emblems from the attributes the mount answers, and add three
  entries to the context menu.

The clients share `k1drive-dbus` (the bus names, and the rules of an account's label and of an
app registration) and `k1drive-text` (the sentences). The daemon and the window write their log
through `k1drive-logging` ([The log](#the-log)). Every connection to the network is the
daemon's, through `k1drive-proxy` ([accounts.md](accounts.md) §12): the clients make none. The
contract is `dbus/*.xml`. Each source file opens with a `//!` comment that says what it holds.

The mount is put on with `fusermount3`, as any user's FUSE filesystem is: `nosuid`, `nodev`,
without `allow_other`. There is no privileged helper.

## One folder inside the daemon

Each account's folder has its own threads and tasks. Solid arrows are calls. Dotted arrows wake
another part.

```mermaid
flowchart TB
    kernel["Kernel, FUSE"] --> mt["Mount threads, 4<br/>answer every request"]
    mt -- "read rows" --> rc[("Read connections<br/>one per mount thread")]
    wt["Write-operation thread<br/>one job at a time,<br/>under the tree lock"]
    mt -- "make, rename, remove,<br/>open for writing, last close" --> wt
    mt -- "a range or a download" --> rt["Runtime<br/>range fetches, downloads"]
    rt -- "HTTPS" --> cloud["Cloud drive"]
    rt -- "land" --> wt
    wt -- "names and files" --> backing[("Backing directory")]
    wt -- "write the row" --> st["Store thread<br/>the one writer"]
    st --> db[("fuse.sqlite")]
    rc --> db

    poller["Listing poller<br/>and notification socket"] -- "delta pages" --> st
    poller -- "HTTPS" --> cloud
    poller -.-> plan
    wt -.-> plan
    plan["Plan task<br/>makes the plan, runs its steps"] -- "steps towards the folder" --> wt
    plan -- "requests" --> cloud
    plan -- "conditional commit" --> st
    plan -- "read rows" --> db
    poller -.-> thumbs["Thumbnail filler"]
    thumbs -- "thumbnails" --> cloud
    thumbs --> cache[("~/.cache/thumbnails")]
    bridge["Inotify bridge thread"] -- "calls by path,<br/>so watchers are told" --> kernel
```

- **The mount threads** answer from the rows, and do not wait for the listing. One case waits on
  the tree lock indirectly: when a row says a file is on disk but its backing file is missing, the
  open waits for the repair the write-operation thread makes under that lock.
- **The write-operation thread** makes every change of the backing directory and its row, one job
  at a time: a program's changes, the steps towards the folder, landings, free-ups.
- **The store thread** owns the one connection that writes.
- **The listing poller** writes the cloud's changes into the rows. It takes no tree lock.
- **The inotify bridge** tells file managers of changes that did not come through the mount.

The details are in [mount.md](mount.md) §2 and [sync.md](sync.md) §8–§9.

**What bounds the memory.** The transfers of an account run in its transfer pool's slots
([mount.md](mount.md) §5.6), and each holds about 1 MiB: an upload's part goes as a stream from the
file, read 256 KiB at a time ([writes.md](writes.md) §4.3), and its hash reads 1 MiB at a time. At
most four hashes of a local content run at once ([sync.md](sync.md) §8.3). What a burst frees goes
back to the system: the daemon's `main` sets glibc's allocator to map every allocation of 128 KiB or
more of its own (`daemon::allocator`), which glibc gives back as it is freed. With 32 files of 50 MiB
uploaded at once the daemon held 44 MiB at its peak and 29 MiB in idle after it, against 60 MiB in
idle with glibc's own setting and 41 MiB with jemalloc (#404).

## Reading a file that is not on disk

```mermaid
sequenceDiagram
    participant P as Program
    participant M as Mount thread
    participant R as Runtime
    participant G as Cloud drive
    participant W as Write-operation thread
    participant S as Store
    P->>M: open report.pdf (through the kernel)
    M->>S: read the row: not on disk
    M-->>P: a handle that remembers the content opened
    P->>M: read a range
    M->>R: fetch this range of that content
    R->>G: GET with Range
    G-->>R: the bytes
    R-->>P: the bytes, through the mount
    Note over M,R: past download_after (1 MiB), the whole file downloads
    R->>G: GET the whole content
    R->>R: check size and hash, sync to disk
    R->>W: land
    W->>W: link under the row's current name, sync the directory
    W->>S: the row says "on disk"
    Note over P,M: later reads come from the backing file
```

If the file changes in the cloud meanwhile, the read fails with `ESTALE` rather than mix two contents
([mount.md](mount.md) §5).

## Uploading a local change

```mermaid
sequenceDiagram
    participant P as Program
    participant M as Mount thread
    participant W as Write-operation thread
    participant S as Store
    participant T as Plan task
    participant G as Cloud drive
    P->>M: open for writing
    M->>W: job: open for writing
    W->>S: the row: local content "changed here"
    W-->>P: opened
    P->>M: write bytes
    M->>M: into the backing file, no row touched
    P->>M: last close
    M->>W: job: release
    W->>S: the row: size and time, unsent_since set
    W--)T: wake
    Note over T: waits 2 s of quiet
    T->>S: read the rows that differ, make the plan
    T->>G: upload session, guarded by the content tag
    G-->>T: the item and its hash
    T->>S: commit if the row is still as planned
    Note over S: synced version = local version, unsent_since cleared
```

A file not on disk is downloaded before it opens for writing, unless the open truncates it
(`O_TRUNC`): then nothing is downloaded ([mount.md](mount.md) §4.1). Changes made in the cloud travel
the other way: the listing writes them into the rows, and the plan makes the folder follow
([writes.md](writes.md), [sync.md](sync.md)).

## Invariants

The rest of the design serves these properties.

1. **What the folder shows is the rows.** Every name, place and attribute comes from the item's
   local version, never from the disk, the plan or OneDrive. Three exceptions are named: the sync
   state, a file's blocks, and the size and times of a file open for writing ([sync.md](sync.md)
   §3).
2. **A program never reads bytes of the wrong content.** A file not on disk is read as ranges of
   the content it was opened as. A download lands only after its size and hash are checked. A row
   says "on disk" only once the disk holds the file for good ([mount.md](mount.md) §3, §5).
3. **Local changes are never lost.** The first writer's open marks the content changed before any
   byte is written. A copy is freed only while it is synced and nobody writes it. A file changed
   on both sides is kept twice. A file missing from the disk at start is not removed in OneDrive
   ([mount.md](mount.md) §7; [sync.md](sync.md) §6).
4. **Every step is conditional.** A step runs outside the lock and commits only if the row still
   has the versions it was planned from. Otherwise it changes nothing, and the next plan decides
   ([sync.md](sync.md) §7).
5. **A crash loses nothing that costs the user.** A name change in the backing directory is on
   record before the disk is touched, and the start-up check finishes or undoes it. A request that
   changes OneDrive is on record before it leaves, and is settled at start. Losing the store costs
   one listing: downloaded copies carry their OneDrive id ([mount.md](mount.md) §3, §7;
   [sync.md](sync.md) §7).
6. **Nothing runs as root.** `fusermount3`, the system's, is the only setuid program involved.

## The store

One SQLite database per account, `$XDG_STATE_HOME/k1drive/accounts/<id>/fuse.sqlite`, with the
schema in `crates/k1drive-tree/src/schema.rs`.

| Table | Holds |
|---|---|
| `items` | One row per item: three versions, binding, on disk or not, `unsent_since` |
| `step_memory` | What a step keeps of an item between tries and across a stop |
| `request_records` | Each request that changes the cloud, until it is settled; a new item's requested id |
| `upload_session_openings` | Upload sessions about to open for new files |
| `upload_session_cancellations` | Upload sessions left to cancel |
| `mismatched_item_removals` | Items an upload left in the cloud with the wrong content, to remove |
| `own_upload_contents` | Content an upload left in the cloud in place of what it sent |
| `place_change_records` | Backing-directory name changes, from before the disk is touched |
| `thumbnail_marks` | Which content and path a thumbnail was last made for |
| `listed_folders` | The cloud folders whose inside the rows hold as listed, with the tag each had then (Nextcloud) |
| `pins` | Pins and exceptions from a folder's pin, by cloud item reference |
| `cloud_file_systems` | The account's own drive and each folder shared with it: where it is shown, its listing under way and its change cursor |
| `activity` | The activity log |
| `conflicts` | Conflict copies and the files they came from |
| `meta` | Schema version, the rule of names, counters |

Triggers keep `unsent_since` and the per-folder counts for emblems, so no writer can forget them.

## The log

`k1drived`, the window and the VM suite's service write one line an event on their standard
error, through `k1drive-logging`. `k1drivectl` writes for the person at the terminal and has no
log.

| Started by | Its standard error leads to | Written as |
|---|---|---|
| `k1drived`: its unit, D-Bus activation, the window's **Start** | the journal's stream of `k1drived.service` | `<N>`, no time |
| the window: the desktop's autostart or launcher | the journal's stream of its unit, `app-io.github.kartas39.K1Drive@….service` | `<N>`, no time |
| either, in a terminal | the terminal | the time, in colour unless `NO_COLOR` |
| either, redirected to a file or a pipe; a container's process | that | the time, no colour |

```
<4>WARN [kartas39] k1drive_cloud::transfer_pool: transfer pool throttled: 8 -> 4
2026-12-16T21:12:28.571559Z WARN [kartas39] k1drive_cloud::transfer_pool: transfer pool throttled: 8 -> 4
```

- **Always**: the level word, the account's label in brackets on a line of the account's own
  work, the target (the module path), the message, and the event's fields as ` name=value`. The
  level word is what shows an error in a log read without the journal's priorities: a pasted
  report, `podman logs`, the window's service log.
- **One line**: journald makes an entry of each line, so a newline is written as `⏎` and every
  other control character escaped. A backtrace stays one entry.
- **On the journal's stream**: the line starts with its priority, `<3>` error, `<4>` warn, `<6>`
  info, `<7>` debug and trace, which journald reads (`SyslogLevelPrefix=`), so
  `journalctl -p warning` lists the warnings and errors; no time, since the journal keeps its own.
  The standard error is that stream only when its device and inode are those `JOURNAL_STREAM`
  names (`systemd.exec(5)`): a process started in a terminal inherits the variable from its
  terminal emulator's unit.
- **The filter**: `warn,k1drive=info,fuser=info`, every crate of ours at `info` (a target matches
  as a prefix), fuser's lines of a mount, and every other library's warnings. `RUST_LOG` replaces
  it; one that cannot be read gives the default and a warning.
- **A panic** is one line at `error` (target `k1drive_panic`, always on, whatever `RUST_LOG`
  says), with its backtrace when `RUST_BACKTRACE` asks for one. A place that catches it and goes on
  writes its own line too: what stops because of it.

**Not native entries.** `tracing-journald` sends an event's message alone as `MESSAGE`, and a
span's fields as journal fields of their own, so what a span carries cannot be in the text a person
reads: tokio-rs/tracing#2348. A line on the stream needs neither that crate nor the journal's
protocol, and so there are no journal fields of ours: a line is found by its text
(`journalctl --grep`).

`k1drive-logging` decides where the standard error leads from what the process was given, with no
descriptor in the decision; `init` reads `JOURNAL_STREAM`, `RUST_LOG` and descriptor 2, and sets
the subscriber and the panic hook. Only the programs depend on it.

**The account.** Each account has a span (`account_span`, target `k1drive_account`, always on),
made by `AccountService::new` from the account's entry in `config.toml`, with its label as a
field; its folder (`SyncService`) and each of the folder's parts have the same one. A line in it
names the account by its label, as a person knows it (`k1drivectl account list`; an email for an
account a sign-in added), and `SetLabel` records the new label on it. One account's lines are found by their text:
`journalctl --user -u k1drived --grep '\[kartas39\]'`. The service's own lines (the start and
the stop, a metered connection, the battery, the network, the release check) name no account.
A line is in the span in one of three ways:

1. **The entry points.** Every method of `AccountService`, `SyncService` and the folder's parts
   (`FolderLifecycle`, `SyncSettings`, `FileCalls`, `UnsyncedItems`, `FolderActivity`) but the
   private ones runs in a span of its own under the account's
   (`#[tracing::instrument(parent = &self.span, …)]`), whoever calls it: a bus object, the
   manager, the registry.
2. **The starts.** A task or a thread starts in no span unless it is handed one: every start in
   `k1drived` goes through `task_start`, which hands on the current span. The library crates take
   no part of ours: the tree store's thread enters the span it is opened in, and the transfer
   pool's tasks and the sign-in's loopback task are started in the caller's.
3. **The mount's requests.** fuser answers them on threads of its own. `KernelRequests` keeps the
   span the mount is served in, and each request enters it. fuser's own answers to the requests
   left to it name no account.

`scripts/check-structure.sh` holds the first and the third, and that the second has no way
around it (CONTRIBUTING.md, rule 9).

**The levels.** A line's level says what a person does with it:

- `error`: something went wrong and needs a person or a fix: a folder stops syncing, the
  configuration cannot be used, a store, a disk or a task fails, an invariant does not hold, a
  panic. An item the person removed meanwhile is not a failure: its step has nothing left to do.
- `warn`: something unusual that the daemon handled itself: the cloud throttles, a request is
  tried again, a fallback is taken, a value of `config.toml` is out of range and clamped.
- `info`: what a person wants to read later: the start and the stop, an account added or
  removed, a folder mounted, a sync begun and ended, a pause, a mode switched, the machine
  metered, a connection the service ended and that opens again.
- `debug`: what follows one request or one item in its normal course: each range read, a step
  put off because its file changed, a step of an item that is gone, each upload's stop.

## Read next

| Document | Covers |
|---|---|
| [sync.md](sync.md) | The item and its versions, the listing, the plan, steps, start and stop |
| [mount.md](mount.md) | The mount, the backing directory, downloads, free-up, the start-up check |
| [writes.md](writes.md) | Uploads: the access mode, what is sent, guards, conflicts, holds |
| [pinning.md](pinning.md) | "Always keep on this device" and freeing up around pins |
| [accounts.md](accounts.md) | Several accounts, the configuration and files, adding and removing |
| [cloud-services.md](cloud-services.md) | The interface to a cloud drive service, OneDrive's implementation, the capabilities |
| [google-drive.md](google-drive.md) | Google Drive's implementation: two items under one name, web links, requested ids |
| [account-drives.md](account-drives.md) | An account's drives on one sign-in, the folder's drives, the all-files consent |
| [shared-folders.md](shared-folders.md) | Folders shared with the account and added to its files: shortcuts, their listings, writes, view-only |
| [desktop.md](desktop.md) | The D-Bus API, window, tray, notifications, thumbnails, Dolphin |
| [packaging.md](packaging.md) | The deb and rpm packages, upgrades, the developer install |
| [`../limitations/`](../limitations/README.md) | Limits we cannot simply remove (K1, F296, …) |

## Glossary

One word per thing, in these documents, in the code and in the window.

| Word | Meaning |
|---|---|
| sync folder, folder | Where an account's cloud drive is shown: a FUSE mount the daemon serves |
| backing directory | The directory on disk under the mount: downloaded copies and the user's own |
| item | One file or directory the folder shows or the cloud has, until it is gone from both sides |
| local item id | The store's number for an item, never reused; also the kernel's node id |
| the cloud | The service an account's drive is at, OneDrive or Google Drive, as the code and these documents name its side |
| cloud item reference | A drive id and a cloud item id: the name of one item in the cloud |
| drive address | How Graph's client names the drive it asks: the account's own (`me/drive`) or one by its id (`drives/{id}`) |
| all-files consent | Microsoft's consent that K1Drive reach every file a work or school account can open, not only its own: a consent of its own, never part of the sign-in |
| binding | Which item a cloud item reference belongs to; it can move to another item |
| shortcut | An item of the account's drive that points to a folder of another drive, shown as a directory with that folder's items |
| shared folder | The folder a shortcut points to, in its owner's drive; the word a person reads |
| shortcut target | The cloud item reference of the shared folder |
| cloud file system | One file system in the cloud that the account syncs, and what one listing lists: the account's own drive from its root, or a shared folder |
| place | The directory an item is in, and its name there |
| content version | The cloud's hash and content tag, or a count of local changes before a hash is known |
| item tag | The cloud's tag of a whole item, which any change of it moves: OneDrive's eTag |
| content tag | The cloud's tag of a content alone: OneDrive's cTag |
| version | What an item is on one side: its place and, for a file, its content |
| local version | What the folder shows |
| cloud version | What the cloud had when last asked |
| synced version | What the two sides last agreed on |
| on disk, not on disk | Whether the backing directory holds a file's whole content |
| unsent | An item whose local version differs from the synced one; `unsent_since` orders them |
| listing | The cloud's change feed (OneDrive's delta), written into the rows page by page; it goes on from a change cursor |
| sync plan | The steps that make the local and cloud versions agree; a pure function of rows |
| step | One thing the plan does: a request to the cloud, a change of the folder, or of rows only |
| step memory | What a step keeps of an item between tries and across a stop; no source of truth |
| tree lock | The folder's lock: each write-operation job and each commit towards the cloud take it |
| start-up check | The walk of the backing directory before the mount goes over it |
| download | Fetch a file's whole content into a file with no name |
| land | Give a downloaded file its name, then mark the row "on disk" |
| free up | Remove a file's downloaded copy; the row says "not on disk" first |
| pin | "Always keep on this device": a file, or what is in a folder, stays on disk |
| access mode | Read-only or read-write: whether the folder takes changes and uploads them |
| conflict copy | The local side of a file changed on both sides, as `<name>-<machine>.<ext>` |
| duplicate number | The number a second item of one name in a Google Drive folder is shown under, `Report (2).docx` |
| web link | A Google document with no bytes, shown as a read-only HTML file that opens its page |
| transfer pool | The account's limit on transfers at once; it adapts to throttling |
| account | A signed-in account of a cloud drive service, Microsoft's or Google's, with its own folder; identified by its drive |
