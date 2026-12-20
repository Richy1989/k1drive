# Sync

How `k1drived` keeps a folder and OneDrive in step: the item and its versions, the listing, the
sync plan, steps, and a folder's start and stop. The mount is in [mount.md](mount.md); what an
upload sends is in [writes.md](writes.md).

## 1. Scope

Everything here runs in `k1drived`, once per account's folder.

| Part | Entry point | Section |
|---|---|---|
| The database | `crates/k1drive-tree/src/item_store.rs` | §2, §3 |
| The listing | `crates/k1drived/src/listing/listing_cycle.rs` | §5 |
| The sync plan | `crates/k1drive-tree/src/sync_plan.rs` | §6 |
| The steps | `crates/k1drived/src/cloud_steps/`, `folder_steps/` | §7 |
| The plan's task | `crates/k1drived/src/sync_plan_task/` | §8 |
| Start and stop | `crates/k1drived/src/sync_tasks/` | §9 |

Three writers change rows: the mount's write operations, the listing, and the commit of a step.
Each wakes the plan's task, which reads what differs, makes a plan and starts its steps.

```mermaid
flowchart LR
  kernel --> ops[mount's write operations] --> rows[(rows)]
  feed[the drive's change feed] --> listing[listing] --> rows
  rows -- read --> task[plan's task] --> plan[make_sync_plan] --> steps
  steps -- commit --> rows
```

## 2. The item

### 2.1 The row

An item is one row of `items` (`Item`, `crates/k1drive-tree/src/model.rs`):

| Field | Holds |
|---|---|
| `local_item_id` | the key, never reused |
| `cloud_item` | the binding to a cloud item, unique |
| `kind` | file or directory; changed only by a listing, of an item the folder has nothing of ([cloud-services.md](cloud-services.md) §6.4.1) |
| `local`, `cloud` | the two sides' versions |
| `synced_place`, `synced_content` | what both sides last agreed on |
| `cloud_item_tag`, `cloud_mime` | the item tag a request is guarded by; the type for thumbnails |
| `content_presence` | on disk or not |
| `content_before_write` | the content before the first writer opened it |
| `placement` | whether the folder can show it ([P7](../limitations/P7.md)) |
| `is_name_ignored` | its name is on the ignore list |
| `confirmed_at_count` | the listing guard's stamp (§5.3) |
| `is_executable` | the owner's executable bit ([F303](../limitations/F303.md)) |
| `unsent_since` | a stamp while the local version differs from the synced one |

The row also keeps each name folded as OneDrive compares names (`FoldedName`). A directory's row
counts the files, online-only files and unsent items below it, which its emblem reads
([desktop.md](desktop.md) §11.1).

### 2.2 The three versions

`ItemVersion` is a place (parent's local item id and name) and, for a file, a `ContentVersion`.
Parents are local item ids on every side, so places compare. A name is kept exactly as given,
bytes that are not UTF-8 included.

A content version has a size, a time and either `Hashed { hash, ctag }` or
`ChangedHere { change_count }` (changed by a program, no hash yet). A new time alone is not a
change of content (`sync_plan/side_change.rs`).

### 2.3 What holds of the rows at all times

The schema or the code keeps each rule (module doc of `item_store.rs`):

- A local parent exists and is a directory; no item is above itself; a directory holds one item per
  name.
- A binding belongs to one item, and moves only between items of one kind.
- An item with no binding has no synced version.
- The root is row 1, a directory with no place.
- `unsent_since` is set exactly while the local version is not the synced one (database triggers).

On the OneDrive side two rows may claim one name while a listing is written (§6.4).

### 2.4 The node id is the local item id

The kernel's node id is the local item id, and the root is 1. Ids are never reused, so the
generation is always 0 and no table of node ids exists. A request for a gone or hidden item gets
`ESTALE` ([mount.md](mount.md) §4). Why: a node means one item through every rename and restart.

### 2.5 What is derived and never stored

- The sync state of a file (`Item::file_sync_state`).
- The path.
- What is unsent and what the cloud changed, through the indexes `items_unsent` and
  `items_changed_in_cloud`.
- Whether an item stays here: no binding, and its name or an unbound directory's above it is
  ignored.
- Whether the folder can show an item (`FolderVisibility`). A name the folder can take is the name
  of a directory entry: not empty, not `.` or `..`, no `/` or NUL, at most 255 bytes. One rule
  says so (`k1drive_fs::directory_entry_name`), and the listing, the plan and the rows ask it.
  The rows do not ask the length: their names are ones the backing directory took.

Why: the difference from the synced version is the upload record, so no change queue can lose an
item.

### 2.6 The database

`$XDG_STATE_HOME/k1drive/accounts/<account id>/fuse.sqlite`, SQLite in WAL mode. One thread owns
the writing connection (`Store`); readers (`ItemReader`) never wait for it. It also holds the step
memory, the records of name changes ([mount.md](mount.md) §3.4), pins, conflicts, the activity log
and the change cursor. A database of an older release is brought to today's layout in place; one from
before 0.2.0 or of a newer version is rebuilt ([D36](../limitations/D36.md)).

## 3. Who writes what

| What | Written by |
|---|---|
| local version | the mount's write operations, the start-up check, steps towards the folder |
| cloud version, item tag, placement | the listing |
| duplicate number | the listing's end; kept or dropped with the cloud version ([google-drive.md](google-drive.md) §6.2) |
| OneDrive and synced versions after a request | a step towards OneDrive (§7.2) |
| synced version | steps towards the folder and of the rows |
| `content_presence` | a landing, a free-up, a make, the start-up check |
| `is_name_ignored` | every write of a local place; all rows when the ignore list changes |
| `unsent_since`, counts below | database triggers |
| the binding | the operations of §4, and the first listing or confirmation of an item |

The listing takes no tree lock, so a `mkdir` never waits behind a listing. Write operations and
commits take it ([mount.md](mount.md) §2.3).

**The mount reads the local version alone**, never the cloud version, the plan or the disk.
There are four exceptions:

1. The sync state is derived from the row (§2.5).
2. A file's blocks are the backing file's.
3. While a program holds a file open for writing, its size and times are the backing file's. The
   last close writes them into the row. This one is needed for correctness: the kernel places an
   append at the size it was told.
4. A web link, which the cloud version says a row is, is read-only: no write bit, and a write to
   it or a rename onto it is refused ([google-drive.md](google-drive.md) §5.3).

## 4. When one item takes another's place

The local item id follows the file the kernel holds. The binding follows what OneDrive must see as
one item. When they part, the binding moves by one of three operations
(`item_store/bindings.rs`):

| Operation | When | Result |
|---|---|---|
| `take_over_binding` | a new file replaces a bound one here | OneDrive sees one item with new content |
| `give_up_binding` | the step `GiveUpBinding` (§6.3) | the item becomes new to OneDrive |
| `merge_items` | the step `MergeItems` (§6.5) | two new items become one |

Take-over covers an editor's save by rename, and a file made where one was removed but not yet
sent. The OneDrive item keeps its id, history and sharing links. The cloud version, item tag and
pin go with the binding ([pinning.md](pinning.md)), and the step memory of the items is dropped
(§7.5).

## 5. The listing

### 5.1 A cycle

`ListingCycle::run` reads the drive's change feed (`CloudDrive::read_changes`; OneDrive's delta)
into the cloud versions, page by page:

1. Check that the token still reaches the folder's drive ([accounts.md](accounts.md) §6).
2. Resume a full listing, begin one, or ask for changes since the change cursor.
3. Place each item of a page: the drive says which of its items the folder cannot show, and the
   folder's own rules follow (`listing/folder_placement.rs`); write the page in one transaction,
   re-read the items the guard rejects (§5.3), and wake the plan.

Cycles never overlap. A cycle is cancelled only between requests.

**What a cycle lists is one cloud file system**: the account's own drive, or a folder shared with the
account. `cloud_file_systems` has a row for each, with its listing under way and its change cursor,
and every row of `items` says which one it is of (`cloud_file_system_id`), written with its cloud
version: the one inside the directory the item is in. So a listing's end, a full listing's sweep and a
removal by id take what is of their own file system by a condition on the row, and nothing walks the
tree to learn whose an item is.

**A shared folder's cycle** (`ListingCycle::run_shared_folder`) reads the folder's changes in the
owner's drive (`CloudDrive::read_folder_changes`) into the directory of its shortcut
([shared-folders.md](shared-folders.md) §3.3, §3.4).

### 5.2 The poller and the notification socket

`ListingPoller` runs a cycle at start, then every minute, or every 5 minutes while the drive's push
channel (`listing/live.rs`; OneDrive's notification socket) is up. A drive that offers none
(`PushChannelOffer::NotOffered`) is polled alone. An event, a reconnection or a refresh asks for a
cycle at once. No cycle runs while the account is paused or held back
([writes.md](writes.md) §6.3). The shared folders are listed after the account's cycle, one at a time:
every 5 minutes, at the start, on a refresh, when the account's listing writes a shortcut's row, and
when a full listing of one was asked for; a shared folder has no push channel
([F313](../limitations/F313.md)).

### 5.3 The guard against an outdated listing

A page fetched before a step's confirmation may be older than what the step wrote. So each
confirmation stamps its row with a rising count, and a page carries the count read before its
fetch. For a row stamped later, the page is taken only if it agrees with the confirmation;
otherwise the item is read again.

A confirmed removal keeps the row's binding until a newer listing ends, so no older page brings the
item back. Nothing is taken through a row left to re-read: a removal is written whole or not at
all, and a sweep (§5.4) spares that row and what is below it. Why: otherwise a listing could undo
an upload.

### 5.4 A full listing and its sweep

A full listing runs for a file system's first listing, after a `410`, when OneDrive refuses the kept link
of a stopped full listing, after the start-up check bound entries of it by their marks
([mount.md](mount.md) §7.4), after a OneDrive store of a version before 36 was migrated
([shared-folders.md](shared-folders.md) §3.3), after the cursor of another shared folder of the same
owner was refused (§3.4 there), after items came out of a shared folder that is inside another into
that other one (§3.3 there), after a full listing of a shared folder was given up as the folder could
not be read (§3.4 there), and when the plan finds rows no listing will mend
(`PlanFault::FullListingNeeded`). A request for one is kept across a stop. At its end every row of its
file system it did not see is taken as gone.

### 5.5 The change cursor

The database keeps the listing under way and the link to its next page. The link is written last,
and the change cursor only once nothing is left to re-read, so a stop loses nothing. While a full
listing is under way the cursor from before it stays, and no listing of changes begins: a file system
with no cursor is one that no listing read to its end.

The end of a listing is the cloud's whole answer about its own file system, and about no other, whose
listing may be stopped between two pages. So it gives duplicate numbers, and forgets the names found
taken that the cloud does not have any more, there alone.

## 6. The sync plan

`make_sync_plan` is one pure function: no disk, no network, no clock, no database. Why: every case
is a plain test, and each plan sees what the last steps did. The cost is a new plan every round.

### 6.1 What it is given

`SyncPlanInput`: a bounded set of rows, with their directories and the items that have or could
take their names; facts only `k1drived` knows (open files, running steps, a listing under way of
each cloud file system, OneDrive full, what holds the items of each shared folder:
`SharedFolderHold`); and
the step memory. The plan's own reading gathers it
(`k1drive-tree/src/sync_plan_reading.rs`): it reads the rows in one read transaction, closes the
set by the plan's rules (the conflict copy and temporary names the plan tries, a directory removed
here), and widens it by every row the plan says it was not given. `k1drived` tells it what only
the daemon knows (`sync_plan_task/plan_input.rs`). The convergence test plans through the same
reading, so the plan and its gathering are tested as the daemon runs them.

### 6.2 What it answers

`SyncPlan` gives at most one step per item, unsent items first. Every other item gets a wait, an
exclusion or a fault. All steps of one plan can run at once in any order, and every wait has an
end (`PlanFault::WaitWithoutEnd`). An item is not planned while a step runs for it, its request
is on record (§7.4), a program holds it open for writing, or the start-up check left it.

### 6.3 The tables

One item alone; each cell has a test (`sync_plan/tests/existence.rs`, `place.rs`, `content.rs`).
"Here" compares the local version with the synced one, "in the cloud" the cloud version.

**Whether the item exists:**

| here \ in OneDrive | is there | removed | never was |
|---|---|---|---|
| **is there** | the next tables | removed here (a) | `MakeDirectory`, `SendNewFile` |
| **removed** | `SendFileRemoval` (b) | `AgreeOnRemoval` | — |
| **never was** | `ShowItem` | — | — |

- (a) A file changed here, or moved here and on disk, gets `GiveUpBinding` and is sent as new.
  Otherwise it is removed here. A directory goes once it is empty; one holding the user's items is
  in §6.4.
- (b) Guarded by the item tag. If OneDrive changed the content, the file comes back instead.
- What the rows say OneDrive removed waits while a listing is under way.

**Its place:**

| here \ in OneDrive | same | moved |
|---|---|---|
| **same** | — | `MoveItem` |
| **moved** | `SendMove` | `AgreeOnPlace`, or OneDrive's place wins (c) |

- (c) Where the folder cannot follow (name taken, directory removed here), the local place is sent.

**Its content:**

| here \ in OneDrive | same | changed |
|---|---|---|
| **same** | — | `TakeCloudContent` |
| **changed** | `SendContent` | `AgreeOnContent` or a conflict (d) |

- `TakeCloudContent` drops the copy on disk; a pinned file is then downloaded again.
- (d) Same hash: agreed. Another hash: `GiveUpBinding`, and the local file becomes a conflict copy
  (§6.5). No hash here: `HashLocalContent` first.

An upload of this folder that left other content in OneDrive is not OneDrive's change
([writes.md](writes.md) §4.3). A pinned file that agrees and is not on disk gets
`DownloadContent`.

### 6.4 Between items

Each case has a test (`sync_plan/tests/item_relations.rs`). An enumeration of every row against
every relation proves the plan always moves forward (`sync_plan/tests/enumeration.rs`).

- **What frees a name goes before what takes it** (`name_contest`).
- **Swapped names, or a circle of moves**: one item passes through a temporary name
  (`name_exchange`), on record before the disk or the request.
- **A directory moved here into its own subtree in OneDrive**: OneDrive's move wins, and
  `TakeMoveBack` undoes the local move (`move_cycle`).
- **A directory before its contents**; removals the other way.
- **A directory removed here** (`removed_directory`): sent as one unguarded
  `SendDirectoryRemoval`, only when everything OneDrive has below it was shown and removed here
  and none of it changed since. Otherwise only the local copy goes, and each removed item below is
  decided alone ([F299](../limitations/F299.md)). The plan, the step and the commit ask one
  function, `ItemStore::can_directory_removal_be_sent`. Why: an unguarded removal takes all of
  OneDrive's directory. What OneDrive has below a file, a OneNote notebook's sections, is not
  asked of: the file stands for it (`leave_out_inside_of_files`,
  [cloud-services.md](cloud-services.md) §6.4.1).
- **A directory OneDrive removed that holds the user's items**: the clean items go, then the
  directory and the user's items are sent again ([F255](../limitations/F255.md)).
- **The name of an item the folder cannot show**: the mount refuses that name here
  ([F304](../limitations/F304.md)). A new item made with it before a listing brought the other
  steps aside.
- **Two rows claiming one cloud name** (`cloud_name_holders`): the second waits for the
  listing to finish.
- **A wait is followed to its end** (`wait_chain`).

### 6.5 Names

Names follow the service's `NameRule` ([cloud-services.md](cloud-services.md) §4). OneDrive's is
`Unique(LowerCaseComposed)`: it treats names that differ only in case as one, and does not publish
its rule. Google Drive's is `NotUnique`: a folder holds any number of items of one name, and the
second is shown under a duplicate number ([google-drive.md](google-drive.md) §6). The store keeps
the rule in `meta`, written at every start before the mount, and every name it folds, the plan's
included, is folded by it.

- **The service is the judge.** The plan predicts clashes with a cautious rule (`FoldedName`). When
  OneDrive says a name is taken anyway, the step memory keeps that and the next plan treats the two
  names as one. A wrong guess costs one refused request, never a loop.
- **A new item of one name on each side**: two directories, or two files with one content, merge
  (`MergeItems`). Otherwise the local item steps aside, as a directory does for a shortcut, whose
  content is its owner's ([shared-folders.md](shared-folders.md) §3.3).
- **Stepping aside** is `RenameToConflictCopy`: a rename here to a name free on both sides
  ([writes.md](writes.md) §5).
- **A name OneDrive stores differently from the one sent** counts as OneDrive's rename; the folder
  follows.
- **A name OneDrive cannot hold** is not sent or changed ([writes.md](writes.md) §3).

### 6.6 What is not sent

Before a step towards OneDrive, `sync_plan/sending_obstacle.rs` checks what holds the item back: an
ignored name, a name OneDrive refuses, a kept refusal, the quiet time, a retry not due, a full
OneDrive, a hold of the shared folder the item is in (view only, unreachable, the consent not given,
its changes not listed: [shared-folders.md](shared-folders.md) §3.6), or, for a removal in one, the
person's answer not given yet (§3.11 there). The list and its order are in [writes.md](writes.md)
§3. A refusal for good is kept until the item changes.

### 6.7 The access mode's part

The plan knows no access mode. A read-only folder is a hold on all sending
(`SendingHold::FolderReadOnly`), set before the first plan ([writes.md](writes.md) §2).

### 6.8 What a removal takes

There is no mass-removal guard ([F302](../limitations/F302.md)); a removal in a folder shared with
the account waits for the person's answer ([F315](../limitations/F315.md)). The plan only bounds
what a removal takes: a directory's removal takes only what the user saw and removed; a file missing
at start removes nothing ([F298](../limitations/F298.md)); an ignored name removes nothing.

## 7. A step

A step is one case of `SyncStep`: `CloudStep` (one request), `FolderStep` (the backing
directory and the local version) or `RowStep` (rows alone).

### 7.1 Every step is conditional

A step carries the versions it was planned from. It runs outside every lock, and its commit
(`item_store/step_commit.rs`) runs in one transaction under the tree lock. The commit writes only
if the row still has those versions; otherwise it writes nothing (`RowsChanged`) and the next plan
decides. A landing and a free-up follow the same rule.

A step that made, moved or filled an item in OneDrive checks only the OneDrive and synced versions,
because a program may rename or edit the item meanwhile. What OneDrive confirmed is written to the
row that has the binding by then. A step towards the folder that finds the row changed undoes its
disk change ([mount.md](mount.md) §3.3).

Why: a commit that wrote over changes made meanwhile would undo the user's or OneDrive's work.

### 7.2 What OneDrive confirms

A confirmation writes the cloud version, item tag and listing stamp (§5.3) together. An upload
becomes the local content only if the file did not change meanwhile. If the item was removed here
while it was being created in OneDrive, the step removes it there (`cloud_steps/made_items.rs`).

### 7.3 Refusals

A refused step writes nothing. A taken name (`409`) or a changed item (`412`) asks for a listing,
and the next plan decides. Two causes no listing shows are handled by the step itself: an upload
session's empty file ([writes.md](writes.md) §4.4) and its own lost answer
([writes.md](writes.md) §4.5). Every outcome is settled in one table,
`sync_plan_task/step_settlement.rs`. A throttle or a sign-out holds all sending and counts no
try.

### 7.4 Requests on record

A request with one answer (a new directory, a move, a removal, an empty file) is recorded before
it is sent (`step_memory/request_records.rs`). Where the service makes a new item with an id asked
for first (Google Drive), the record keeps that id, and a lost answer is read by it
([google-drive.md](google-drive.md) §3.2). The record goes with the commit, a certain refusal,
or once the outcome was read ([writes.md](writes.md) §4.5). While it stands, the plan treats the
item as busy, across restarts too. So a lost answer is never invisible to the plan.

### 7.5 The step memory

What a step learnt beyond the versions, by local item id. It is not a source of truth: a fact
counts only while the row still says what it was learnt for (`ItemMemory::split_by_standing`), and
each fact names what voids it.

| Kept | For | Void when |
|---|---|---|
| an upload session | resuming after a stop | content changed; commit |
| a session about to open | recognising this folder's empty file | address known; it expires |
| a session to cancel | freeing a held name | cancelled |
| failed tries | retry timing, the reason shown | item changed; confirmation; refresh |
| a refusal for lack of space | waiting for room | the quota fits; item changed |
| a refusal for good | waiting for the item to change | item changed; for `403`, sign-in or refresh |
| a name answered taken | treating two names as one (§6.5) | OneDrive answers again |
| a temporary name | finishing a swap after a crash | swap done; item gone or moved |
| an item an upload left with wrong content | removing it before resending | the folder has it; a listing differs |
| this folder's own upload content | not mistaking it for OneDrive's change | a listing shows other content; resent |
| a request on record | settling a lost answer (§7.4) | commit; certain refusal; outcome read |

When the binding moves (§4), the facts about the item's unsent change are dropped, and an open
upload session is cancelled.

## 8. The plan's task

`SyncPlanTask` runs one loop per folder, in either access mode. It keeps only what the loop alone
changes: the steps of the last plan not started yet, the next wake, the steps that ended and wait
to be settled, the plan count, the cleaning that runs and its next try, the uploads
`Transfers.Uploads` listed (`upload_queue::listed_uploads`), and its own parts under
`sync_plan_task/` (`LocalStepTries`, `FirstFilling`, `MissingPinnedFiles`, `PlanFaults`).
Everything else belongs to an owner that the loop calls:

| Owner | What it owns and decides |
|---|---|
| `RunningSteps` | the steps that run; a download withdrawn |
| `SendingHolds` | what holds all sending |
| `CloudSpace` | whether OneDrive is full; when the task reads the quota itself |
| `PublishedPlan` | the last plan's answers; which marks turn and which items are blocked |
| `SessionCancellations` | the failed tries of the cleaning; what one cleaning does |
| `upload_queue` | the queue's status on the bus, and its note |
| the store | the rows and the step memory, read at each plan |

### 8.1 A round

A round settles the steps that ended, then makes a plan, continues the last one, or sleeps
(`decide_round`). A round that makes a plan does this, in order:

1. Gives up the downloads of files no pin holds any more.
2. Forgets old openings of upload sessions, once a day.
3. Applies the wake causes:
   - a quota another read, or the task's own read when `CloudSpace` says it is due, lets what
     now fits be asked again;
   - a refresh forgets what was not allowed and makes the next tries due;
   - a listing that ended lets the full listings be asked again;
   - a cleaning starts if none runs and sending is not held.
4. Makes the plan.
5. Publishes it: the answers in `PublishedPlan` for the bus and the sync mark
   ([writes.md](writes.md) §7), the marks that turned, the counts and the note in one update of
   the folder's state, the new faults once, and a full listing for each item that needs one.
6. Publishes the queue's status (`upload_queue::publish_queue_status`).
7. Sets the next wake and starts the steps.

A plan that cannot be read is tried again a minute later.

### 8.2 What bounds the plans

A plan reads a bounded number of rows of each kind (`sync_plan_reading.rs`). A new plan replaces
the steps the last one left; every step is conditional, so an old step is safe.

### 8.3 How many steps run at once

One step per item. Uploads and pinned downloads share the transfer pool
([mount.md](mount.md) §5.6). Every other request to OneDrive goes one at a time
(`step_choice.rs`). At most four hashes of a local content run at once (`StepClass::Hash`): each
holds a blocking thread and a buffer of 1 MiB, and a hash is bound by the disk; one beyond them is
offered again in the plan's next round, and nothing holds them back. A step stopped while it
hashes stops its hash too: the hash asks a token between its reads, which the step's abort
cancels (`LocalContentFile::hash_range`), so a hash of a stopped step ends within one read and the
limit holds across a restart of the sync. A download starts only if it leaves the free space the account keeps
(`disk_space.rs`). What holds steps back is in [writes.md](writes.md) §6.1.

### 8.4 What wakes it

`SyncPlanWake` collects the causes (`WakeCause`): a row written, a listing page, a finished step,
a pin, a refresh, a quota read, a hold changed, a request record settled, the cleaning's next try
changed. The loop also wakes at the soonest of these times: a plan's next timed wait, the end of a
hold, the quota's next read (`CloudSpace::find_next_read_try`), the cleaning's next try, and, while
a download waits for space on the disk, a minute after the plan (`disk_space::SPACE_CHECKED_EVERY`):
nothing else says that space was freed. While an upload runs, it also wakes every second to
publish its bytes. The folder's start makes the wake before the mount, so write operations can use
it from their first job.

### 8.5 The stop

At the stop, sending is held, requests in flight are aborted before they write anything, and
downloads are withdrawn: one a
program also waits for goes on for that program ([pinning.md](pinning.md) §3). A step whose commit
began, and every step towards the folder, finishes. Each new plan also withdraws downloads that no
pin holds any more. The loop settles the steps that still run, publishes an empty queue
(`upload_queue::publish_stopped_queue`), and waits for the cleaning that runs before it returns.

## 9. A folder's start and stop

### 9.1 Who owns them

`FolderLifecycle` (`account_folder/folder_lifecycle/`), one per account, starts and stops a
folder while holding the folder's write lock ([accounts.md](accounts.md) §7.3). No task of the
sync starts or takes down a folder. `SyncTasks` holds the poller, the plan's task, the thumbnail
filler and the stop token. A switch of access mode does not stop the tasks.

### 9.2 The start

`start_order::start_folder_sync` runs as its own task and is never cut:

1. Open, make or rebuild the database.
2. Decide the drive for the start-up check.
3. Build the mount, which runs the start-up check, and serve it ([mount.md](mount.md) §7).
4. Ask for a full listing of each cloud file system in which the check bound entries by their marks.
5. Set the holds and the access mode, before any plan.
6. Read the quota.
7. Start the step runners, the poller (a first cycle at once), the thumbnail filler and the plan's
   task.

Nothing is sent until the first listing ends.

### 9.3 The stop

The owner cancels the stop token, then takes the write lock, then awaits the stop
(`stop_order::stop_folder_sync`). At the daemon's end a start under way is not stopped but cut: its
requests end at once (`FolderStartInput::daemon_end`), and the stop then ends what it made. Cancel
comes first because a step towards the folder holds a read of that lock. The tasks end in order:
poller, plan's task (§8.5), thumbnail filler. The database and the mount are then started again,
taken down, or forgotten (`forget_folder` gives the backing directory its write bits back).

### 9.4 The take-down and its growing pause

When the mount asks to be taken down ([mount.md](mount.md) §8.1), the owner takes the folder down
and restarts it from scratch after a growing pause, so the start-up check runs
(`account_folder/folder_lifecycle/take_down.rs`).

## 10. How it is tested

- A test per table cell, relation case, settlement line and step memory voider.
- Enumeration of every row against every relation (`sync_plan/tests/enumeration.rs`).
- Convergence: random changes on both sides until no step is left, with the rules checked after
  every step (`sync_plan/tests/convergence.rs`). Each plan is gathered by the daemon's reading
  (§6.1), which must give every row the plan asks for.
- Races: steps towards the folder against programs, listings and crashes, in seeded orders
  (`folder_steps/tests/races.rs`).
- The fixture (`mount/item_fixture.rs`): a database, a backing directory, the fake OneDrive and a
  mount that is built but not served.
- The VM suite (`tests/fuse-probe/run.sh`) mounts a real folder over the fake OneDrive.

## 11. Known limits

From [`../limitations/`](../limitations/README.md):

- Some OneDrive items are never shown ([P7](../limitations/P7.md)).
- A removal is sent with no confirmation ([F302](../limitations/F302.md)), but one in a folder
  shared with the account waits for it ([F315](../limitations/F315.md)).
- A directory holding what the folder cannot show cannot be removed here
  ([F299](../limitations/F299.md)), and that item's name cannot be used here
  ([F304](../limitations/F304.md)).
- A file never uploaded keeps a directory OneDrive removed ([F255](../limitations/F255.md)).
- A change made on disk while `k1drived` is not running is never a move or a removal in
  OneDrive ([F298](../limitations/F298.md)).
- An unfinished upload holds its name ([F172](../limitations/F172.md)).
- A database from before 0.2.0, one a newer version wrote, or a lost one is rebuilt
  ([D36](../limitations/D36.md)).
- A move between the account's files and a folder shared with it is a copy and a removal
  ([F312](../limitations/F312.md)), and a change in a shared folder comes within five minutes
  ([F313](../limitations/F313.md)).
