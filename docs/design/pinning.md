# Pinning: "Always keep on this device"

A pin keeps a file or a folder on this computer, as "Always keep on this device" does in Windows'
Files On-Demand. This document covers the pin in the store, what the plan downloads for it, and
freeing up space around pins. How a download runs and lands, and how a copy is freed, is in
[mount.md](mount.md) §5 and §6. The plan itself is in [sync.md](sync.md) §6. The D-Bus calls, the
command line, Dolphin and the window are in [desktop.md](desktop.md).

## 1. What the user sees

- Dolphin's menu has **Always Keep on This Device**, a checkbox, and **Free Up Space**. There is
  no separate "Download": a pin is how a file is downloaded on purpose, and it stays downloaded.
- Pinning asks for no confirmation, however big the folder is. What a pinned folder gains later,
  in OneDrive or here, is downloaded too.
- A pinned item has an emblem of its own, and so has a folder a pin holds for.
- Unchecking the box only removes the pin, as on Windows. What the pin kept stays downloaded. What
  it was still downloading stops, unless a program asked for that file too. Only "Free up space"
  frees anything.
- Unchecking it for an item inside a pinned folder lets that item go and keeps the folder pinned.
  "Free up space" on the item does the same, and frees it.
- A pinned file is not downloaded while its download would leave less free space than the account
  keeps free (10 GiB by default). The window says how many files wait.

## 2. The pin

### 2.1 In the store

The store's table `pins` holds marks by cloud item reference, the drive and the item id, so that
a pin below a folder shared with the account follows its item in the owner's drive
(`crates/k1drive-tree/src/item_store/item_pins.rs`). A mark is one of two:

- **a pin** (`is_kept` 1): keep the item, and everything the folder shows below it;
- **an exception** (`is_kept` 0): "not this one", below a pinned directory.

The nearest mark at or above an item decides whether a pin holds for it. An exception below a pin
wins over the pin, and a pin below an exception wins over the exception. A pin holds for nothing the
folder does not show.

**One writer.** `ItemStore::set_item_pin` makes a pin hold for an item or not, in one transaction.
On a directory it takes off every mark below: what is asked of a directory is asked of all of it.
Then the item gets a mark of its own only where the marks above say otherwise.

**A mark follows the binding.** A pin stays with its item when OneDrive renames or moves it, and
moves with the binding to another item here ([sync.md](sync.md) §4). The mark goes, in the same
transaction, when OneDrive no longer has the item or the binding's row is deleted. So no mark
outlives its item, and nothing has to clean marks up.

**What can be pinned:** any item OneDrive has: a file, a directory or the folder itself. An item
made here and not uploaded yet has no binding, and is refused `NotManaged`.

The pins are rows of the store, so a store that is rebuilt loses them (D36).

### 2.2 What the mount answers

The mount answers the extended attribute `user.k1drive.pin` (`mount/item_lookup.rs`):

- `1` on every item a pin holds for, by its own mark or by a directory's above;
- `partial` on a pinned directory with an exception somewhere below it, which its emblem shows
  ([desktop.md](desktop.md) §11.1);
- nothing on any other item.

Nothing is written on disk. A change of a pin is announced on the item and on each directory above
it, so that a file manager reads the emblems again ([mount.md](mount.md) §9).

## 3. What a pin downloads

A pinned file whose content is not on disk is one more case of the plan ([sync.md](sync.md) §6).
When the two sides agree on everything else, the plan answers `FolderStep::DownloadContent` for it.

**Finding the files.** Such a file is neither unsent nor changed in OneDrive, so the plan's usual
readers miss it. One more reader lists the files below the pinned directories, a bounded number at
a time (`ItemStore::list_pinned_files_to_download`). No index bounds this reader, so the plan's
task asks it only while a pinned file may be missing its content
(`sync_plan_task/missing_pinned_files.rs`): from the task's start, and after anything that can
leave a file so, such as a listing's page, a new pin, a refresh, a failed download or a written
step. A reading that finds none missing stops the scans until the next such cause. The journal
says once when a download of pinned files begins, and once when it ends.

**The download.** The step hands the file to the mount's downloader, which joins a download of the
same content that already runs. The download takes a slot of the account's transfer pool, so a
program's read never waits behind a big pinned folder ([mount.md](mount.md) §5). A failed download
is tried again like any failed step ([sync.md](sync.md) §7).

**An unpin gives the download up.** Every round that makes a plan first checks which running
downloads a pin still holds for, and withdraws the others. An unpin or a free-up wakes such a round
at once. The withdrawal gives up only the plan's request, in one decision under the lock of the
download states:

- a download only the plan asked for is aborted, whether it waits for a slot or runs;
- a download a program asked for too (a read, an open for writing, `Files.Hydrate`) goes on, and
  lands for that program by its content alone;
- a download whose landing has begun is not given up: the step waits for the landing.

The step that was withdrawn ends as not run. The sync's stop withdraws every download the same way
([sync.md](sync.md) §8.5).

**What a withdrawn download leaves.** After a stop, its partial file is kept, so that the download
resumes later. After an unpin, nothing is kept and the space is given back at once. Every round
also deletes the partial files the plan alone left for files no pin holds any more, so an unpin
after a pause keeps nothing either. A partial file a program's download left is kept. A file that
is pinned again is downloaded from its start.

**The landing checks the pin once more.** A download lands in one job of the write-operation
thread ([mount.md](mount.md) §5.4). For a download the plan started, the job checks the pin before
it records or links anything:

- no pin holds any more and only the plan asked: nothing lands, and the download is closed;
- a program asked too: the file lands for that program by its content alone;
- the job read the pin before the unpin: the landing goes on to its end, since the file was whole
  by then. A free-up that comes during this landing leaves the file as busy (§4.1); the next
  free-up frees it.

**What holds a download back:**

- the folder's sync stopping, the sign-out, the user's pause, the automatic hold, or no answer
  from Microsoft (`SendingHolds`, [writes.md](writes.md) §6). Of its holds, only these hold a
  download: a read-only folder or a throttle of uploads does not;
- the free space the account keeps (`sync_plan_task/disk_space.rs`): a download that would leave
  less free is not started, and a smaller one after it still is.

**The free space kept** is `free_space_reserve_gb` in the account's section of `config.toml`, 10 by
default. `Folder.SetFreeSpaceReserve`, `k1drivectl sync free-space` and Account Settings change
it. The free space is measured anew for every choice, on the filesystem of the backing directory.
A running download counts with its whole size, and space that cannot be measured holds nothing.
After a plan held a download for space, the next plan is made a minute later. `Folder.LastError`
and `Trouble` say how many files wait. A program's read and `Files.Hydrate` are never held: the
disk answers them `ENOSPC` itself.

**New and changed items.** What OneDrive adds to a pinned directory, or what moves into one, is a
pinned file not on disk, and the next plan downloads it. A pinned file that changes in OneDrive
loses its old copy, as any downloaded file does, and is then
downloaded again.

## 4. The calls

`Pin`, `Unpin` and `FreeUp` are members of `io.github.kartas39.K1Drive.Files`. What each does to the marks,
and what it answers, is in `dbus/io.github.kartas39.K1Drive.Files.xml`. The owners are `account_folder/file_calls/pins.rs`
and `free_up.rs`. What the interface does not say:

- Every path is checked before any mark changes. A mark that cannot be written stops the call, and
  the marks written before it stay.
- The mark is written first and the downloads follow, so a crash in between loses nothing: the
  plan of the next start finds the pinned files that are not on disk.
- `Unpin` gives up the plan's downloads of the files no pin holds any more (§3). Unpinning the
  account's folder itself lets every pin and exception go: the window's **Unpin All…** does that.

### 4.1 Freeing up around pins

The mount frees a file ([mount.md](mount.md) §6): the row says "not on disk" first, then the copy
goes. Its decision (`decide_item_free_up`) takes the first rule that holds:

1. a file a pin holds for is left;
2. a file changed here, open for writing, or busy with a download or a step is left;
3. a clean copy is freed.

The three calls that free:

- **`FreeUp(paths)`** takes the pins off first, as `Unpin` does, then frees each path. It frees a
  directory file by file, each in its own job of the write-operation thread, so a program's write
  waits for one file of a long free-up, not for all of them. A file the plan alone was downloading
  has nothing on disk to free: it does not land, and its partial file is deleted (§3). One whose
  landing had begun lands, and is left. Each path that freed anything gets one `freed` event.
- **`Files.Dehydrate(path)`** frees one file. It is refused `NotAllowed` for a file a pin holds for,
  with the message `<path> is pinned: unpin it first`, which `k1drivectl` reads back.
- **`Folder.FreeUpSpace()`** frees every downloaded file of the folder. It leaves every file a pin
  holds for, and counts it with the others it left.

### 4.2 What the menu is told

`Files.Menu(paths)` (`account_folder/file_calls/menu.rs`) answers what `Pin`, `Unpin`, `FreeUp` and `WebUrl`
would do with a selection, so the menu and the calls cannot drift apart. It asks the mount the same
questions the calls ask, on the store's reading connection, which never waits for a sync that is
writing. Its keys are in `dbus/io.github.kartas39.K1Drive.Files.xml`.

## 5. The clients

- `k1drivectl sync pin`, `unpin`, `free`, `menu`, `dehydrate`, `free-up-space` and
  `free-space` call the members above ([command-line.md](../command-line.md)).
- Dolphin shows the emblems and the menu ([desktop.md](desktop.md) §11.1, §11.2).
- The window's Status shows the pins and **Unpin All…**, Account Settings has the free space to
  keep, and the context menu of the Space page pins, unpins and frees one item
  ([desktop.md](desktop.md) §4).

## 6. Known limits

- The pins are lost with the store (D36).
- Pinning a big folder downloads everything in it, with no prompt. The free space kept is the only
  bound.
- Dolphin opens some files just to show them, which downloads them, pinned or not (K1).
