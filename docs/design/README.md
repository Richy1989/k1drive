# KOneDrive design

KOneDrive is a OneDrive and Google Drive client for Linux that works like Windows' Files
On-Demand. Each account's folder is a FUSE mount that `konedrived` serves as the user. Every file
of the drive is there at its real name, size and time, and a file that is not on disk is fetched
when a program reads it.

These documents are for someone who will review or change the system: what the parts are, what
holds between them, and why. How one function works is in its module doc.

## What it supports

- **Accounts.** Several Microsoft accounts, personal or work or school, each with its own folder.
- **Access mode**, chosen when an account is added and changeable later. A read-only folder
  refuses every change (`EROFS`), and its sign-in asks for `Files.Read` as its only file
  permission (with `User.Read` and `offline_access`). A read-write folder
  ("Two-way sync") uploads what changes in it ([writes.md](writes.md)).
- **Desktops.** `konedrived`, `konedrivectl` and the window need no Qt or KDE library. The window
  runs on any desktop, under Wayland or X11. The Dolphin plugins need KDE Frameworks 6.13 or later.
  Below 6.21, "Move to Trash" in the folder downloads the file first (K34).
- **System.** FUSE 3. The folder's filesystem must support `O_TMPFILE`, sparse files and `user.*`
  extended attributes. A probe checks them when the folder is chosen.

## The parts

```mermaid
flowchart LR
    daemon["konedrived<br/>konedrived, konedrive-tree,<br/>konedrive-cloud, konedrive-onedrive,<br/>konedrive-oauth, konedrive-fs,<br/>konedrive-proxy"]
    program["Any program"] -- "open, read, write" --> kernel["Linux kernel<br/>FUSE"]
    dolphin["Dolphin plugins<br/>dolphin/, C++"] -- "lstat, getxattr" --> kernel
    kernel -- "FUSE requests" --> daemon

    subgraph clients["Clients"]
        window["konedrive: window and tray<br/>konedrive-window"]
        ctl["konedrivectl<br/>konedrivectl"]
    end
    window -- "D-Bus" --> daemon
    ctl -- "D-Bus" --> daemon
    dolphin -- "D-Bus: menu and actions" --> daemon

    daemon -- "HTTPS, through<br/>the proxy set" --> msgraph["Microsoft Graph"]
    backing[("Backing directory<br/>the folder on disk")]
    daemon -- "descriptor opened<br/>before the mount" --> backing
    daemon --> store[("Store, per account<br/>fuse.sqlite")]
    daemon --> secrets["Secret Service<br/>refresh tokens"]
```

- **`konedrived`** does all the work for every account. It is a systemd user service, started by
  D-Bus activation.
- **The window** (`konedrive`) shows what the daemon publishes and calls its methods. It never
  touches the folder.
- **`konedrivectl`** does from the command line everything the window does.
- **The Dolphin plugins** draw emblems from the attributes the mount answers, and add three
  entries to the context menu.

The clients share `konedrive-dbus` (the bus names, and the rules of an account's label and of an
app registration) and `konedrive-text` (the sentences). Every connection to the network is the
daemon's, through `konedrive-proxy` ([accounts.md](accounts.md) §12): the clients make none. The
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
    rt -- "HTTPS" --> msgraph["Microsoft Graph"]
    rt -- "land" --> wt
    wt -- "names and files" --> backing[("Backing directory")]
    wt -- "write the row" --> st["Store thread<br/>the one writer"]
    st --> db[("fuse.sqlite")]
    rc --> db

    poller["Listing poller<br/>and notification socket"] -- "delta pages" --> st
    poller -- "HTTPS" --> msgraph
    poller -.-> plan
    wt -.-> plan
    plan["Plan task<br/>makes the plan, runs its steps"] -- "steps towards the folder" --> wt
    plan -- "requests" --> msgraph
    plan -- "conditional commit" --> st
    plan -- "read rows" --> db
    poller -.-> thumbs["Thumbnail filler"]
    thumbs -- "thumbnails" --> msgraph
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

## Reading a file that is not on disk

```mermaid
sequenceDiagram
    participant P as Program
    participant M as Mount thread
    participant R as Runtime
    participant G as Microsoft Graph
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

If OneDrive changes the file meanwhile, the read fails with `ESTALE` rather than mix two contents
([mount.md](mount.md) §5).

## Uploading a local change

```mermaid
sequenceDiagram
    participant P as Program
    participant M as Mount thread
    participant W as Write-operation thread
    participant S as Store
    participant T as Plan task
    participant G as Microsoft Graph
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
    T->>G: upload session, guarded by the cTag
    G-->>T: the item and its hash
    T->>S: commit if the row is still as planned
    Note over S: synced version = local version, unsent_since cleared
```

A file not on disk is downloaded before it opens for writing, unless the open truncates it
(`O_TRUNC`): then nothing is downloaded ([mount.md](mount.md) §4.1). Changes made in OneDrive travel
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

One SQLite database per account, `$XDG_STATE_HOME/konedrive/accounts/<id>/fuse.sqlite`, with the
schema in `crates/konedrive-tree/src/schema.rs`.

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
| `pins` | Pins and exceptions from a folder's pin, by cloud item id |
| `activity` | The activity log |
| `conflicts` | Conflict copies and the files they came from |
| `meta` | Schema version, drive, the rule of names, the listing under way and its change cursor, counters |

Triggers keep `unsent_since` and the per-folder counts for emblems, so no writer can forget them.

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
| [desktop.md](desktop.md) | The D-Bus API, window, tray, notifications, thumbnails, Dolphin |
| [packaging.md](packaging.md) | The deb and rpm packages, upgrades, the developer install |
| [`../limitations/`](../limitations/README.md) | Limits we cannot simply remove (K1, F296, …) |

## Glossary

One word per thing, in these documents, in the code and in the window.

| Word | Meaning |
|---|---|
| sync folder, folder | Where an account's OneDrive is shown: a FUSE mount the daemon serves |
| backing directory | The directory on disk under the mount: downloaded copies and the user's own |
| item | One file or directory the folder shows or the cloud has, until it is gone from both sides |
| local item id | The store's number for an item, never reused; also the kernel's node id |
| the cloud | The service an account's drive is at, OneDrive or Google Drive, as the code and these documents name its side |
| cloud item reference | A drive id and a cloud item id: the name of one item in the cloud |
| binding | Which item a cloud item reference belongs to; it can move to another item |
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
| account | A signed-in Microsoft account with its own folder; identified by its drive |
