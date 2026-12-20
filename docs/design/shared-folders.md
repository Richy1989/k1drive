# Folders shared with the account

Someone shares a folder with the person, who adds it to their files: "Add to my OneDrive" or "Add
shortcut to My files". Until #51 the daemon skipped it ("shared", [P7](../limitations/P7.md)), so
the folder and all in it were missing here. This document is the design of #51: the shared folder
is shown at its place in the account's folder and syncs both ways, as the account's own files do,
within what its owner allows.

Stage 1 of #51: research and design. Section 9 holds the decisions that are the user's.

#51 is built on #422, merged before it: a `CloudDrive` for any drive the account's token reaches
(`DriveAddress::ById`, `DriveClient::with_drive`, `DriveConnection::open_drive`), the folder's
drives (`CloudDrives`), and the consent to reach all files (`AllFilesConsent`,
`Account.BeginAllFilesConsent`, `k1drivectl account consent`), as `account-drives.md` in main
says. This document uses them and does not build them again.

## 1. What OneDrive does

Read on 2026-12-18. The sources are listed at the end of the section; each point names its source
in brackets. What no source states is in §1.8, measured on test accounts before the code leans on
it.

### 1.1 A shortcut in the account's drive

- "Add to my OneDrive" (OneDrive personal) and "Add shortcut to My files" (both kinds, the name the
  support article uses today) make an item in the person's own drive that points to the folder in
  the owner's drive [R8]. In the listing it is a `driveItem` with a `remoteItem` facet: its own id
  and name in the person's drive, and `remoteItem.id` with `remoteItem.parentReference.driveId`,
  "the unique IDs of the source drive and target item" [R1, R5]. In Microsoft's example the item
  has no `folder` facet of its own; `remoteItem.folder` or `remoteItem.file` says what it points to
  [R1].
- Only folders can be added, "not individual shared files" [R8]. A work or school account can add
  a shortcut to a file; abraunegg shows such a shortcut as a `.url` file [R11]. Microsoft also says
  some folder shortcuts "might show up as .url internet shortcuts instead of actual folders", a
  fault of its service [R8].
- Adding needs Edit permission: "If you have Edit permissions to those shared folders, you can add
  them to the My files section" [R8]. A folder can still become view-only after it was added, when
  the owner changes the permission.
- Through the API, a shared folder "can only be added to the root of a user's drive" [R1]. On the
  web, "You can move a shortcut to a folder just like any other file or folder", and the same
  article says "you can't move shared folders on OneDrive.com" [R8]: §1.8.
- Limits: 100 folder shortcuts from one person's OneDrive or Teams site, 1,000 shortcuts in all
  [R8]. Work or school: only for internal users; "You can't add shortcuts to folders that are
  shared with external users" [R8]; abraunegg says Graph does not present such folders [R11].
- The name the person sees is the shortcut's own: "The new name you give to the folder is visible
  only to you" [R8].

### 1.2 Listing a shared folder and its changes

- The account's delta returns the shortcut, "but the items contained within a shared folder will
  not be returned. A separate call to delta and separate cached delta token is required for each
  shared folder" [R1]. Microsoft confirmed it for a personal account: "You should always be calling
  delta on the shared items to guarantee you notice all changes"; the shortcut is updated for some
  changes in it but not for "many" [R4].
- The content is reached in the owner's drive: `GET /drives/{remote drive id}/items/{remote item
  id}/children` [R1]; Microsoft's example reads a shared item at `/drives/{remoteItem's driveId}/items/{id}`
  [R10]. A request to
  the shortcut's own id "will result in an error" [R1]. rclone and abraunegg address every item in
  a shared folder by the remote drive and id [R11, R12].
- Delta of a folder that is not a drive's root: the Graph reference documents only `…/root/delta`
  [R2]. The OneDrive reference it replaced said "In OneDrive for Business and SharePoint, `delta`
  is only supported on the `root` folder" [R3]. rclone found in September 2026 that "The delta API
  now works on any folder", and keeps a fall-back to the drive's root "for drives which only
  support delta there", naming "some older OneDrive for Business and SharePoint drives" [R12].
  abraunegg reads no delta for a shared folder at all: it walks `/children` of each one in every
  sync, personal and business, because delta there gave paths from the other person's root [R11].
- **A work or school account hides its shortcuts into SharePoint libraries** by default: the
  account's `/children` and `delta` leave them out; they show by path, in `search` and in
  `/drive/list/items` [R16]. The issue was closed in 2023 without a fix; Microsoft's answer was the
  undocumented header `Prefer: Include-Feature=AddToOneDrive` [R17]. Measured on the test tenant on
  2026-12-18 [R18]: without the header neither `/children` nor `delta` of the account lists the
  shortcut "Albumi - Documents"; with it both do, with `remoteItem.parentReference.driveType`
  `documentLibrary`. abraunegg closed its request as "Unable to Support" [R16].
- **The same header lists shortcuts at all, on both account kinds.** abraunegg sends it on every
  `delta` and `/children` of a personal account: "From March 1st 2025, this needs to be added to
  ensure that Shared Folders are sent in the Delta Query Response"; on a work or school account it
  sends it when its option for business shared folders is on (`onedrive.d`,
  `addIncludeFeatureRequestHeader`) [R11].
- No notification socket is documented for another person's folder: Graph's is a subscription of
  the drive's root (`docs/design/cloud-services.md` §3.1). §1.8.
- A personal drive id in `parentReference.driveId` sometimes comes with 15 characters, its leading
  zero dropped; abraunegg pads it to 16 [R11, issue #3072]. rclone documents that listing a
  shortcut can fail with "The provided drive id appears to be malformed" [R12].

### 1.3 The rights of a share

- `GET /drives/{d}/items/{id}/permissions`: "For a non-owner caller, only the sharing permissions
  that apply to the caller are returned", each with `roles` (`read`, `write`, `owner`) [R6]. Its
  least permission is `Files.Read` [R6].
- The `shared` facet says who owns and who shared the item, not what the person may do [R5].
- What Graph answers a write into a folder shared to view only is not documented. abraunegg reads a
  `403` on an upload as "shared with us as read-only" [R11]. §1.8.

### 1.4 Writes into a shared folder

- "New items can be created in the folder by using the regular upload actions and targeting the
  remoteItem driveId and id" [R1].
- "The OneDrive API does not support moving or copying items into a shared folder" [R1]. A move
  between the person's own files and a shared folder is therefore a copy and a removal. The web
  says: "When you move files between shared folders, they lose their existing permissions" [R8].
- A removal inside: the item goes "to the recycle bin of only the shared folder's owner", and
  "Only the owner of a shared folder can restore an item deleted from the folder" [R8].
- **Into a SharePoint library** (the target's drive has `driveType` `documentLibrary`), measured on a
  work tenant for #70 [R15]; nothing changes in a person's OneDrive for Business:
  - SharePoint rewrites a `.docx` and an `.xlsx` on every upload, and an `.html` when
    `fileSystemInfo` is sent; the upload's answer already holds the final size and hash. Text and
    PDF stay as sent. The daemon's check of the sent content against the answer would take the
    rewritten file as a failed upload and send it again, without end.
  - Replacing such a file by an upload session with `fileSystemInfo`, as the daemon does: the last
    fragment gets `404 itemNotFound`, the old file's eTag and cTag change anyway, and a retry with
    the old `If-Match` gets `412`, a conflict that is none. Without `fileSystemInfo`, and the dates
    set by a `PATCH` afterwards, it works.
  - Check-out and approval show only in the file's `publication` after an upload.
  - A folder named `forms` at the library's top is refused, `400`.

### 1.5 The pointer's life

- **The person removes it from their files**: `DELETE` of the shortcut's own item, `204`; "This
  does not delete the shared folder or items contained in the shared folder" [R1]. The web calls
  it Remove shortcut; Windows has OneDrive > Remove shortcut in File Explorer, which "removes the
  shortcut from your OneDrive only" [R8, R9].
- **The person deletes it instead**: "If you delete the folder instead, it's deleted from
  everyone's OneDrive and the folder owner must restore it" [R8]. On Windows, "Deleting an expanded
  shortcut deletes the folder and its contents for everyone", and Microsoft advises "Use Remove
  shortcut, not Delete" [R9].
- **The owner stops sharing**, or takes the person's permission away: "If a folder is no longer
  shared with you, it is removed from your OneDrive" [R8].
- **The owner deletes or moves the folder**: no source says what the shortcut becomes. §1.8.
- **The owner's own shortcut inside a folder they share**: Windows' sync app refuses it, "Unable to
  sync shortcut" [R9].
- **A folder with a shortcut of its own inside another shared folder**: OneDrive does not let the
  person add such a shortcut, but the owner can move the one folder into the other, and the shortcut
  stays. §1.8, F2.
- **Storage**: "Shared folders added to your OneDrive don't use any of your OneDrive storage space.
  They only count against the folder owner's storage space" [R8]. abraunegg finds the owner's
  quota "restricted or not available" [R11].

### 1.6 What the token must allow

- `Files.Read` "Allows the app to read the signed-in user's files"; `Files.Read.All` "all files the
  signed-in user can access"; the same for `Files.ReadWrite` and `.All` [R7].
- For personal accounts, `Files.Read` and `Files.ReadWrite` "also grant access to files shared with
  the signed-in user" [R7]. A work or school account needs `Files.Read.All` or
  `Files.ReadWrite.All`: without them a library's drive, its files and its delta answer
  `403 accessDenied` [R15].
- Graph marks both "Admin consent required: No" [R7], but a tenant's consent policy decides. The
  policy "Let Microsoft manage your consent settings" (`microsoft-user-default-recommended`) lets
  users consent to delegated permissions "EXCEPT" a list that names `Files.Read.All`,
  `Files.ReadWrite.All`, `Sites.Read.All` and `Sites.ReadWrite.All`; "This is also the default for a
  new tenant" [R13]. A secondary source says tenants with default settings were moved to it from
  mid-August 2025 [R14]. An ordinary employee of such a tenant gets no consent page for the `.All`
  scopes, only a request for an administrator's approval, where the tenant has that workflow
  [R13]. The policy for verified publishers only (`microsoft-user-default-low`) allows no user
  consent to an app of an unverified publisher at all [R13]; that is a question of sign-in as a
  whole, not of #51.
- The daemon asks `Files.Read` or `Files.ReadWrite` today (`k1drive-onedrive`'s `sign_in.rs`). A
  refresh may ask only what was granted, so a scope is never widened by a refresh: a new consent is
  a sign-in.

### 1.7 Other clients

- **abraunegg/onedrive** 2.5.12 [R11]: syncs personal shared folders always, and business ones with
  `sync_business_shared_items`; keeps each in its database by the remote drive and id; walks
  `/children` of each in every sync; reads a `403` as read-only. A shared folder removed on the
  computer removes only the shortcut online: "technically we do not own this and should not be
  deleting this online. We should however be deleting the 'link' in our account online". It is a
  batch sync, so it sees an `rm -r` whole, and sends the removal of the topmost directory alone.
- **rclone** 1.76.1 [R12]: a shortcut is a folder addressed by `remoteItem`'s drive and id, listed by
  `/children`; delta of the folder with the fall-back to the root; no sync state of its own, so no
  change listing per folder.
- **Windows' sync app** [R8, R9]: shows the shortcut as a folder in My files; Remove shortcut and
  Delete are two actions; moving a shared folder on the computer copies it and removes it.

### 1.8 Measured on the test accounts before the code leans on it

Two test accounts, one sharing with the other (§9, question 5). Reads with an exported token of the
test account; writes through the guarded harness only.

1. Delta of a shared folder (`/drives/{d}/items/{id}/delta`) on a personal and on a work or school
   account: does it answer, does its first page hold the folder itself, and the items' parents.
2. An item the owner moves out of the shared folder, and one moved in: what the folder's delta says.
3. The owner stops sharing, makes it view-only, deletes the folder, moves it: what the account's
   delta and the folder's delta say, and when.
4. `permissions` of the shared folder, for an editor and for a viewer.
5. A write into a view-only folder: the status and code (expected `403`, `accessDenied`).
6. A move across drives (`PATCH` with another drive's parent): the answer.
7. A rename and a move of the shortcut itself, on each account kind.
8. Whether a notification socket opens on a shared folder; whether the account's socket fires on a
   change inside one.
9. The 15-character drive id of §1.2, in `remoteItem` and in the folder's delta.
10. On the personal test account: the account's `delta` and `/children` with and without
    `Prefer: Include-Feature=AddToOneDrive`.

**Measured on 2026-12-18** [R19], on the personal test account, with a shortcut to a folder another
personal account shared with Edit:

- 1: the folder's delta answers. Its first page holds the folder itself, whose parent is the
  owner's root, outside the share; the items' parents and paths are the owner's
  (`/drives/{owner}/root:/shared_test/…`). A removed item comes with its id alone, no name or
  parent.
- 4: as an editor, `permissions` hold the person's own entry (`grantedToIdentitiesV2` with their
  email) with the role `write`, and the owner's `owner`.
- 6: a move into another drive (`PATCH` with that drive's parent) answers `401 unauthenticated`.
  It is no fault of the sign-in; the plan never sends it (§3.5).
- 7: renaming the shortcut renames it alone; the owner's folder keeps its name. Moving the
  shortcut into a folder of the account and back answers `200`, and it keeps `remoteItem`.
- 8: `subscriptions/socketIo` of the shared folder answers `200` with a notification address;
  whether it fires for a change inside is not measured.
- 9: `remoteItem.parentReference.driveId` has 16 characters in lower case (`f3c0…`), while the
  item ids and the parents in the owner's drive have it in upper case (`F3C0…!s…`). Drive ids are
  compared without case.
- Writes into it, as the daemon sends them: a folder made, a small file by `PUT`, a replace by `PUT`
  with `If-Match`, a replace by an upload session with `fileSystemInfo` and `If-Match` (the date
  kept), a rename, a removal: each answered `2xx`, as in the account's own drive.
- 10: the account's whole `delta` (32,410 items) lists the shortcut with the header and without
  it. `/children` of the root lists it either way; without the header it also lists "Personal
  Vault" as an item with `remoteItem`, with the header not. The header is sent on personal
  accounts too: it changes nothing there but the vault, and abraunegg found it needed from March
  2025 [R11].

- 3: the owner removed the edit link the folder was shared by. The account's delta said nothing;
  the shortcut stayed, with its `remoteItem`; the folder and its delta answered `404
  itemNotFound`, not `403`. The owner shared it again by a view link: with no change to the
  shortcut and nothing in the account's delta, the folder read again (`200`), now view-only. A
  personal share by link cannot be turned from edit to view; it is removed and made anew.
- 4, again: under a view link "anyone with the link", `permissions` hold the link (`read`) and the
  owner, and no entry names the person: their access is unknown.
- 5: in the view-only folder, making a folder (`POST …/children`) and a new file's upload session
  by path (`…:/name:/createUploadSession`, the daemon's request) answer `403 accessDenied`; a
  `PUT` by path answers `404 itemNotFound`. A `PATCH` with a stale `If-Match` answers `412` before
  any `403`. The folder's delta still answers.

**Measured on 2026-12-20** [R19], on two personal accounts, with two folders A and B shared with Edit
and a shortcut to each; the deltas read with the person's token:

- **F1, a directory moved between A and B**, by the owner or by the person: the deltas of both answer
  `410 resyncRequired`, and the account's own delta says nothing. Nothing names the directory gone. A
  rename inside A is an ordinary change of A's delta alone.
- **F2, B moved into A by the owner** (`200`): the shortcut to B stays, and the account's own delta says
  nothing. A's delta names B as a subfolder, an ordinary change; B's own answers `410`. A file then
  put into B comes in both deltas with the same id. B moved out again: both answer `410`. So one item
  can be in two shared folders at once.
- **F6 (item 2), a file moved out of A to a place not shared**: A's delta names it gone by its id, with
  its new parent's id, and no `410`.
- A shortcut cannot be added through Graph on a personal account (`503`).

A work pair (a second user in the test tenant) costs a licence, and the user does not buy one now
(2026-12-18). The work case rests on the same mechanism as the personal one, abraunegg's support of
business shared folders with the same header [R11], and the tests against wiremock and the fake
OneDrive; items 1 and 4 on a work account wait for such a pair.

### Sources

- [R1] Microsoft, "Accessing shared files and folders" (OneDrive API, "Using remote items"):
  <https://learn.microsoft.com/en-us/onedrive/developer/rest-api/concepts/using-sharing-links>
  (source: `OneDrive/onedrive-api-docs`, `docs/rest-api/concepts/using-sharing-links.md`).
- [R2] Microsoft Graph, driveItem: delta, v1.0:
  <https://learn.microsoft.com/en-us/graph/api/driveitem-delta?view=graph-rest-1.0>.
- [R3] OneDrive API reference, `driveitem_delta.md`, its last version before it moved to Graph
  (2018-06-17): <https://github.com/OneDrive/onedrive-api-docs/blob/ba68723adf49570d7d4cc1261f57cff82f9610b1/docs/rest-api/api/driveitem_delta.md>.
- [R4] OneDrive/onedrive-api-docs#764, answered by Microsoft:
  <https://github.com/OneDrive/onedrive-api-docs/issues/764>.
- [R5] Microsoft Graph, remoteItem and shared resource types:
  <https://learn.microsoft.com/en-us/graph/api/resources/remoteitem?view=graph-rest-1.0>,
  <https://learn.microsoft.com/en-us/graph/api/resources/shared?view=graph-rest-1.0>.
- [R6] Microsoft Graph, List permissions on a driveItem:
  <https://learn.microsoft.com/en-us/graph/api/driveitem-list-permissions?view=graph-rest-1.0>.
- [R7] Microsoft Graph permissions reference, `Files.*`:
  <https://learn.microsoft.com/en-us/graph/permissions-reference>.
- [R8] Microsoft support, "Add shortcuts to shared folders in OneDrive":
  <https://support.microsoft.com/en-us/office/add-shortcuts-to-shared-folders-in-onedrive-d66b1347-99b7-4470-9360-ffc048d35a33>.
- [R9] Microsoft support, "Unable to sync shortcut":
  <https://support.microsoft.com/en-us/onedrive/onedrive-sync-app-error-unable-to-sync-shortcut>.
- [R10] Microsoft Graph, drive: sharedWithMe (and its example of reaching the shared item):
  <https://learn.microsoft.com/en-us/graph/api/drive-sharedwithme?view=graph-rest-1.0>. It "is
  deprecated and will operate in a degraded state until November, 2026, after which it will stop
  returning data".
- [R11] abraunegg/onedrive v2.5.12: `src/sync.d` (`syncOneDriveAccountToLocalDisk`,
  `fetchOneDriveDeltaAPIResponse`, the `403` cases), `docs/usage.md` ("How to synchronise OneDrive
  Personal Shared Folders?"), `docs/business-shared-items.md`; issue #3072.
- [R12] rclone v1.76.1: `backend/onedrive/onedrive.go`, `backend/onedrive/api/types.go`,
  `docs/content/onedrive.md` ("Can not access Shared with me files"); commit 3ac301e (2026-09-23).
- [R13] Microsoft Entra, "Manage app consent policies" and "Configure how users consent to
  applications": <https://learn.microsoft.com/en-us/entra/identity/enterprise-apps/manage-app-consent-policies>,
  <https://learn.microsoft.com/en-us/entra/identity/enterprise-apps/configure-user-consent>.
- [R14] office365itpros.com, 2025-06-19 (secondary):
  <https://office365itpros.com/2025/06/19/app-consent-policy-user-app-consent/>.
- [R15] Measurements on a work tenant, #70, 2026-12-18:
  <https://github.com/kartas39/k1drive/issues/70>.
- [R16] OneDrive/onedrive-api-docs#1427, "ODB: OneDrive API does not report 'sharepoint links'
  when using /delta" (2021, closed 2023 unfixed):
  <https://github.com/OneDrive/onedrive-api-docs/issues/1427>; abraunegg/onedrive#1224:
  <https://github.com/abraunegg/onedrive/issues/1224>.
- [R17] OneDrive/onedrive-api-docs#1674, the answer of 2023-04-03 "Prefer:
  Include-Feature=AddToOneDrive": <https://github.com/OneDrive/onedrive-api-docs/issues/1674>.
- [R18] Measurements on the user's test tenant (a work account, a shortcut to a site's library),
  2026-12-18: the header of [R17]; the library's drive and its root's `delta` read with
  `Files.ReadWrite.All`; its `permissions` list the site's groups (Members `write`, Owners
  `owner`, Visitors `read`), not the person.
- [R19] Measurements on the personal test account and test folders shared to it, 2026-12-18 and
  2026-12-20, read and written with the account's own token through Graph.

## 2. What a person sees

- A shared folder they added is in their folder at the shortcut's place and name, with an emblem of
  its own. Its files are online-only until opened or pinned, as everywhere.
- In a folder they can edit, every change syncs: it is the owner's folder, so others see it, and a
  removal goes to the owner's recycle bin.
- A folder shared to view only shows no write bits and refuses every change (`EROFS`), as a
  read-only account's folder does.
- A move between their own files and a shared folder, or between two shared folders, is a copy and
  a removal, as between two accounts.
- Removing the shared folder itself removes it from their files only; the owner and the others
  keep it. Removing what is in it removes that for everyone.
- When the share ends, the folder goes from here as a folder removed in OneDrive does; changes not
  uploaded stay (§3.9).
- The window's Status page lists the shared folders: whose, whether they can edit, and what holds
  one back; `k1drivectl sync state <path>` says it of one. A shared folder leaves the skipped list.
- The account's quota stays its own drive's: a shared folder takes the owner's space. The window's
  Space page shows it on this device alone (§3.8).
- A SharePoint library added to My files is not synced here: it stays in the skipped list as "a
  SharePoint library". Libraries are synced on their own (#70).

## 3. The design

### 3.1 Words

| Word | Meaning |
|---|---|
| shortcut | An item of the account's drive that points to a folder of another drive: what "Add to my OneDrive" and "Add shortcut to My files" make; Graph's item with `remoteItem` |
| shared folder | The folder a shortcut points to, in its owner's drive, and what the folder here shows at the shortcut's place |
| shortcut target | The cloud item reference of the shared folder: `remoteItem`'s drive and id |
| cloud file system | One file system in the cloud that the account syncs: the account's own drive from its root, or a shared folder the account has a shortcut to. What one listing lists |

"Shared folder" is the word a person reads. In the code it is a cloud file system that is not the
account's own.

### 3.2 The parts

| Type, module | Crate | State it holds | Changed by | Tested without the rest |
|---|---|---|---|---|
| `CloudItemState::shortcut_target`, field | `k1drive-cloud` | the target an item points to, `Option<CloudItemReference>` | the implementation, from the answer | — |
| `ItemAccess`, `item_access` | `k1drive-cloud` | what the person may do with an item: `Write`, `Read` | — | — |
| `CloudDrive::read_folder_changes`, `read_access` | `k1drive-cloud` | two optional operations (§3.4, §3.6); `Unsupported` where a service has none | — | — |
| `CloudFileSystem { id, folder, shown_at, inside }`, `CloudFileSystemId`, `CloudFileSystems`, `cloud_file_system` | `k1drive-tree` | none: a row of the table as a value, and all of them as one read gave them, with the questions about a directory (which is shown at it, which is inside it, what its contents are bound to) | — | per question, over values |
| `item_store/cloud_file_systems` | `k1drive-tree` | the table `cloud_file_systems`: which there are and the directory each is shown at | a page of the account's listing, the end of the account's listing, the commit of a removal sent of a shortcut or of a directory above one, the check at start of a lost store | a store in memory |
| `ListingUnderWay`, `item_store/cloud_versions/listing_under_way` | `k1drive-tree` | the cursor columns of that table: change cursor, the listing under way | the listing cycle of that file system | a store in memory; `decide_page_end` per case |
| `item_store/full_listing_request` | `k1drive-tree` | the column `full_listing_requested` of that table | the plan's fault, the check at start, a cursor the cloud refused, a shared folder that came back inside another | a store in memory |
| `items.cloud_file_system_id` | `k1drive-tree` | the file system each row is of | whoever writes the row's cloud version or makes the row (§3.3) | the rule of §3.3, checked over every row at the end of each test of shared folders |
| `SharedFolderStates`, `sync_parts/shared_folder_states` | `k1drived` | in memory, per shared folder: the access and the owner's name as last read (`ItemShare`), and when; why the cloud did not list it when last asked (`FolderRefused`, `ChangesNotListed`); for the whole folder: the account's consent to reach all files, and the shared folders whose access changed since the plan's task announced them | the shared folder's listing, the account's watcher, a refresh and a step refused `Forbidden` (`ask_access_again`) | pure decisions per case |
| `SharedFolderHold`, `sync_plan/shared_folder_hold` | `k1drive-tree` | — (what holds the items of a shared folder, given to the plan with the daemon's facts) | — | the plan's tests |
| `SharedFolderTimers`, `listing_poller/shared_folder_timers` | `k1drived` | per shared folder: when its next listing is due, its failures in a row | the poller's task | per case |
| `shared_folder_writability` | `k1drived` | none: the mount's decisions of a change in a shared folder | — | per case |

The decisions, each a function of typed cases with a test per case:

- `decide_shared_folder_hold(state, consent) -> Option<SharedFolderHold>`: `ReadOnly`,
  `Unreachable`, `NotGranted`, `ChangesNotListed`; what holds an item of the shared folder (§3.6,
  §3.9). `FirstListingNotEnded` is the store's: the file system has no change cursor yet. A later
  full listing holds nothing back, as in the account's own files. It goes before `ReadOnly` and after
  the three that say the folder cannot be read.
- `decide_file_system(file systems, listed, row, parent's row) -> Option<CloudFileSystemId>` in
  `cloud_versions/listed_change.rs`: whose an item is that a page names, `None` for one the page
  leaves to the inner folder's listing (§3.3).
- `decide_shared_removal(case) -> SharedRemoval` in the plan: whether a removal made in a shared
  folder is sent or waits for the person's answer (§3.11).
- `decide_rename_across(renamed, source, target) -> RenameAcross`: a rename the mount answers
  `EXDEV`, or `EPERM` for a shortcut and for a directory of the account's that holds one (§3.5).
- `decide_item_writability(folder's mode, file system, unwritable shared folders) -> AccessMode` for
  `EROFS` (§3.6), with `is_shared_folder_writable(state)`.
- `decide_shared_folder_wait(schedule, end)` in `listing_poller/poll_wait.rs`: when a shared folder's
  next listing is due after one ended (§3.4); `is_access_due(state, now)`: when its access is read
  again.
- `decide_shared_folder_trouble(CloudError) -> Option<SharedFolderTrouble>` for a refused listing
  (§3.9), and `decide_shared_folder_state(state, consent)` for the bus (§4).

Names, checked as a Type and module pair: "cloud file system" is what one listing lists and one
`rename` stays within, the two things a file system is; "shortcut" is Microsoft's own word for the
item, and stays where the item is meant (`SendShortcutRemoval`, `RenamedItem::Shortcut`,
`RemovalObstacle::ShownAtShortcut`); "target" is what a shortcut points to. No name says `shared`
alone.

### 3.3 Where a shared folder lives

**In the store, as rows of the account's one store.** Every row's binding already carries its
drive (`cloud_drive_id`, `cloud_item_id`), so an item of the owner's drive is a row like any other.
The mount, its node ids, pins, the plan and the bus need no second store.

**Every row says which cloud file system it is of.** What is in the cloud and how far it was read are
two things, so they are two tables: `items` has a row per item, `cloud_file_systems` a row per file
system with its cursor. A listing of changes writes the cursor there and no row of `items` but those
it names.

`cloud_file_systems`:

| Column | Holds |
|---|---|
| `cloud_file_system_id` | the key; 1 is the account's own. Never given again |
| `drive_id`, `folder_id` | the folder it is: the account's drive and its root, or a shortcut's target. `UNIQUE`: OneDrive has one shortcut to a folder. Null for the account's own alone, until the first listing says them |
| `shown_at_id` | the row of the directory it is shown at: row 1, or the shortcut's. `UNIQUE` |
| `change_cursor` | where its next listing of changes is read from. Null until a listing of it ended; a later full listing leaves it, and its end writes the next |
| `listing_id`, `is_listing_full`, `listing_began_at_count`, `listing_next_page` | the listing under way, all null when none is |
| `full_listing_requested` | why a full listing was asked for that has not begun |

It takes the place of `meta`'s `drive_id` and its keys of the account's listing, so each fact is kept
once; `meta` keeps the count the listing ids come from, and so a page's id names its file system too.
The cursors are on disk as before: after a restart a listing asks what changed, a stopped first
listing goes on from its next page, and a refused cursor begins a full one.

**`items.cloud_file_system_id`, on every row.** One rule: **a row is of the file system that is
inside its directory**: the one shown at the directory, else the directory's own. The directory is
the one the cloud has the item in, and for a row the cloud does not have, the one the folder shows it
in. That is one lookup when the row is written, and the reader then asks the row. Nothing walks the
tree to learn it, so a listing that stopped between two pages, a directory named before it was
listed, and an item no directory leads to are all rows with an answer.

| Row | Written by | Of |
|---|---|---|
| one a listing names | the page, in the statement of its cloud version | the file system inside the directory the page names. That is the listing's own, but for an item inside an inner shared folder (below) |
| a directory or an item a page names first as a parent | the same page | the listing's |
| one a step of this client made or moved in the cloud | the commit, with what the cloud confirmed | the one inside the directory confirmed |
| one made here and not sent | the mount or the check at start, as the row is made | the one inside its directory. A rename into another is `EXDEV` or `EPERM` (§3.5), so it stays true |
| one whose cloud version was taken away | — | the one it was of |
| a shortcut's own | the account's page | the account's own: the shortcut is an item of the account's drive |

A directory that comes into another file system takes what is below it along, whatever wrote it:
`take_below(directory, file system)`, one statement down from the directory by the cloud's places,
and by the folder's for what the cloud does not have. A listing of changes may name the directory
alone.

- **The shortcut's row** is bound to the shortcut, the item of the account's drive: its name and
  place are the shortcut's, as Windows shows them. That it is a shortcut, and where to, is said by the
  file system shown at it; `items` has no column of it.
- **A directory made here and not sent, under the name of a shortcut that comes, stays the
  person's.** It steps aside under a conflict copy's name (`RenameToConflictCopy`) and is sent into
  the account's own files with what is in it; the shortcut is shown beside it, at its name. Two
  ordinary directories of one name are one item ([sync.md](sync.md) §6.5), but a shortcut's content
  is the owner's: merged, what the person made would go to the owner, and to everyone the folder is
  shared with, without a question. `decide_name_contest` decides it, and `merge_items` refuses a
  shortcut.
- **The rows in it** are bound in the target's drive. A listed item whose directory is the target is
  in the shortcut's row, and so is one a step's answer says is there (the commit's
  `find_bound_directory`); what is made in the shortcut's row is sent into the target
  (`CloudFileSystems::find_contents_binding`).
- **The target itself is the shortcut's row.** What its own listing says of it is not a place: its
  name and place in the owner's drive are not the person's.
- **A shortcut a shared folder's listing names is not the account's**, and is not shown: its row
  has the reason `shared`, like a shortcut to a file. Its owner put their own shortcut into the folder
  they share, to a third person's folder or to one of the person's. Windows refuses to sync such a
  one [R9]. A folder is synced by the account's own shortcut to it and by nothing else.

**A shortcut renamed, moved, or removed and added again** leaves the file system as it is. Its key is
the folder, and the shortcut only says where it is shown. A shortcut that comes to a folder that is
shown already is the directory that shows it, under another id: the row takes the new binding, with
its pin, and everything in it stays, with its downloads and what is unsent. A file system whose
shortcut the account's listing named gone stands until that listing ends, so a shortcut removed and
added again within one listing costs nothing. Once the listing has ended without it, it goes (§3.9).

**A folder inside a shared folder that has a shortcut of its own.** It is real: the owner moves one
shared folder into another, and the shortcut to it stays (§1.8, F2). The inner one wins: the folder is
shown at its own shortcut alone.

- The outer folder keeps a row of it, with the owner's place and name for it and the placement
  `shown-at-shortcut` (`Item::is_shown_at_shortcut`).
- What is in it is in the shortcut's directory, and its own listing says it. The outer folder's delta
  names the inner one's items too, with the same ids (F2). **A page writes a row of another file
  system only to make it, or to bring it into that file system.** A row that is of the inner file
  system already, and that the page puts there again, it leaves (`decide_file_system`,
  `ListedChangeOutcome::LeftToInnerListing`): the outer listing may be behind the inner one, after a
  stop between two pages. So:
  - a directory or a file the owner made in the inner folder, named first by the outer listing: made,
    of the inner file system;
  - an item moved from the inner folder to the outer: taken by the outer listing, its file system
    changes. What is below it goes along, and one full listing of the outer folder is asked for, as
    its earlier pages may have left something of them to the inner one. What is taken so counts as
    seen by a full listing of the outer folder under way, whose earlier pages left it;
  - an item of the inner folder named by the outer listing with an older version: left as the inner
    listing wrote it.
- This holds for a folder inside the listed one alone. Of two shared folders side by side, a page that
  names an item in a directory that is still the other's writes it: the owner moved that directory
  here, and a page may name what is in it first (F1).
- A removal by id acts on the rows of the listing's own file system alone: an item that left one
  shared folder for another is named gone by the first (F6), maybe after the second named it.
- **No directory above it is removed in the owner's drive.** The row of it is an item the folder does
  not show in that directory, so the rule of every such item holds
  ([F299](../limitations/F299.md)): `rmdir` answers `ENOTEMPTY`; a removal made before the folder
  came there, or before its shortcut did, is of this folder alone and is neither asked about nor
  sent (`ItemBelowRemovedDirectory::ShownAtShortcut`, asked by the plan, by the step before its
  request leaves and by its commit). It holds its name as they all do
  ([F304](../limitations/F304.md)), and Issues and `k1drivectl` list it with the reason. What is
  said of a directory that cannot be removed (`k1drive_dbus::RemovalObstacle`) names the shortcut,
  and nowhere in a shared folder says to remove the directory in OneDrive, as of one of the
  account's own: there, that deletes what it holds for everyone. Nor does what is said of a name
  that an item not shown holds (`k1drive_dbus::NameObstacle`) say to rename that item, which is the
  owner's.

**When the folder goes from one place to the other, the directory here stays one row.** The kernel's
directory, its downloads and what was made in it belong to the row that shows it; only what the cloud
calls that directory changes. So its binding is exchanged (`bindings::exchange_binding`, and the pin
of the directory with it), and the plan sees one directory the cloud moved, and moves it whole:

- **The inner shortcut goes**, and the outer folder's listing has the folder: the row takes the
  binding and the place of the outer folder's row of it, which goes; the rows of the inner file system
  are the outer one's from then on, what is unsent among them; and a full listing of the outer one is
  asked for, as it took no removal by id of them. Where the directory was removed here, nothing of it
  is on disk: what was agreed on is forgotten with it, and the folder appears in the outer one as new.
  So it does for a while also when its owner had moved it out of the outer one, and that one's
  full listing is between two pages: the outer one's row of it stands until that ends. The folder is
  shown there online-only until the full listing asked for; nothing is sent for it to its owner.
  Where the shortcut was removed on the web instead, and the account's listing ends without it in that
  window, the directory here moves into the outer folder, and a file in it that is still not sent when
  the full listing asked for ends is sent as new into a directory made there, not into the account's
  own files (§3.9): nothing is lost, but whoever the outer folder is shared with sees it. Accepted: to
  wait for the outer one's listing before the rows go is a mechanism for a rare case.
- **A shortcut comes to a folder the outer one shows**: the row takes the shortcut's binding and
  place; a new row keeps the owner's, with the placement `shown-at-shortcut`; what is below the
  directory is the new file system's.

**The other tables.**

- **`pins`** names an item by its id alone: it gains the drive, as every other table that names a
  cloud item has it. In the account's own files a full listing's end takes the pin of what it did not
  see. In a shared folder it does not: another shared folder may have the item, and say so later (F1).
  There the pin goes with the row, once the plan took the item off the folder and the next page of any
  listing is written. The pin of the directory a shared folder is shown at goes with the shared folder,
  not before: a shortcut removed and added again within one listing keeps it.
- **The schema** goes from 35 to 36, in place (`schema/old_store`), in one step with what the
  OneNote notebooks need ([cloud-services.md](cloud-services.md) §6.4.1): the table, with the
  account's own file system made of what `meta` kept; the column, every row being the account's own, as
  a store of 35 has no row of another drive; the drive of every pin; and in a OneDrive store one full
  listing asked for, so that the shortcuts skipped until now are listed with their targets. An older
  build wrote a shortcut as a file skipped `shared`; the listing makes that row a directory, as it may
  of an item the folder has nothing of. A personal drive's id stored with 15 digits is given its
  leading zero, as `DriveId` spells it from then on.
- **A OneNote notebook in a shared folder** is what it is in the account's own files: one read-only
  file that opens it, its sections neither shown nor counted. Its removal waits for the person's
  answer as that of any item of the owner's (§3.11). A shortcut to a notebook is a shortcut to a
  file, skipped `shared`.

**On disk**, the backing directory holds a shared folder like any directory. A shortcut's directory
alone carries `user.k1drive.cloud-file-system`: the folder it shows, `<drive id>/<folder id>`. Two
folders of one owner have one drive, so the drive alone does not tell them apart. The check at start
writes it on every directory a file system is shown at but the folder's own, and reads it on the way
down: in a store that was lost, such a directory is the place of that file system, made again from the
mark, and what is below it is bound by its `item-id` marks in that drive (`mount.md` §3.5, §7.4). The
account's first listing then names the shortcut, and finds both. A store lost between a new
shortcut's first listing and the next start finds no mark there, and its entries are bound in the
account's drive, which has none of them: they are taken as the person's own and sent again as new
([F255](../limitations/F255.md)'s case).

**The drive of a request** is #422's: every call that names a cloud item takes the drive of the
item's binding from `CloudDrives`. #51 calls `CloudDrives::open` with a shortcut target's drive when
the account's listing first writes that shortcut, so the target's drive is opened before any row
of it exists; its requests share the folder's token, transfer pool and reachability.

A drive id in an answer goes through `DriveId`'s spelling rule: a personal drive id is compared
without case, and one of 15 digits is given back the leading zero Graph dropped (§1.2). Measured,
the test account's id in `remoteItem` has its 16 characters (§1.8, item 9), but it begins with no
zero, so the measurement cannot rule the dropped zero out.

### 3.4 Its change listing

**What is read.** `CloudDrive::read_folder_changes(folder, from)`: OneDrive's
`GET /drives/{d}/items/{id}/delta`, then the links Graph gives. Its pages are written by the same
`ItemStore::write_listed_changes`, given the listing's id, which names its file system:

- an item's directory is found by its binding, or is the directory its folder is shown at when a file
  system has that key; the item is of the file system inside it, or left to the inner folder's listing
  (§3.3);
- the folder's own entry writes no place; its removal takes the cloud version of what is in it, and
  the shortcut stays as the account's listing has it;
- a folder that has a shortcut of its own is written as one that is shown there;
- an entry of another drive than the folder's is refused, that item alone;
- a removal by id takes a row of the listing's own file system, and no other;
- the end of a full listing takes the rows of its own file system it did not see:
  `cloud_file_system_id` and `seen_in_full_listing`, two columns and one index. An item whose
  directory no page ever placed is a row of its file system like the others, and goes with them.

**When it runs.** The poller runs the account's cycle as now, and after it each shared folder whose
listing is due, one cycle at a time: every 5 minutes, and at once at the folder's start, on Refresh,
when the account's listing writes the shortcut's row (Graph updates the pointer for some changes
inside [R4]), and when a full listing of it was asked for. One whose last cycle failed is not run at
once for such a request: it is on the retry schedule, so two folders whose cursors are refused time
and again do not ask each other without a wait; one whose drive lists no changes waits for a refresh.
No order is kept between two of them, and
one that stopped between two pages holds no other back: it goes on from its next page at its own
next cycle. A step sent into it needs no listing after it: its answer is the version confirmed, as in
the account's drive. A shortcut gets no push channel (§1.8, item 8). Its first listing is a full one.

**A folder the owner moves between two shared folders** (§1.8, F1). Both folders' cursors are
refused (`410`), and neither names it gone. If the old one's full listing ends first, it takes the
rows it did not see, and for the time until the new one's has ended they look removed by the owner:
the plan would take the directory and its downloads away here, and send a file changed here and not
sent yet again as new, in a directory made again at the old place. So a cursor refused so asks for a
full listing of every other shared folder in the same drive, in one transaction with the beginning of
its own (`CursorRefusal::FeedExpired`); a kept next page the cloud does not take for another cause
begins that folder's own anew, and asks nothing of the others. And while one is asked for or under
way, what the plan would do for an item of that drive because the cloud no longer has it waits (`WaitReason::Listing`), as it does for its own listing. Then the new
folder's listing finds the rows by their bindings, and the plan moves the directory with all that is in
it. Only what would be done because the cloud no longer has an item waits: uploads of new items and
of changes in that drive go. A shared folder that cannot be read (§3.9) is not waited for: its
listing is given up (`ItemStore::give_up_listing`), as it may never end; a full one that was not its
first is asked for again in that transaction, for when the folder can be read. After a restart the
requests stand.

**A shared folder that was not read to its end** says nothing of what it does not have. While its
first listing has not ended, a full listing of it is asked for or under way, or the cloud does not let
it be read, an item of it that the rows say the cloud does not have is not known to be gone
(`ItemCase::may_be_listed_yet`): it waits for the listing, nothing is taken away here, and nothing
bound is sent as new. With the shortcut gone the items are the account's own (§3.9), and this ends.

**Rows that cannot be read** are read again on the retry schedule, as a cycle that failed is run
again; what was due then, a refresh too, is due still.

**What it costs.** One request per shortcut every 5 minutes while nothing changes, 12 an hour, and
one read of its rights an hour (§3.6). 100 shortcuts cost 1,300 requests an hour; Microsoft allows
1,000 shortcuts [R8]. A pause that grows while a shortcut does not change is the step after this,
if measured to be needed; it is not built.

**The account's own listing shows its shortcuts.** Every OneDrive account's `delta` and
`/children` are sent with `Prefer: Include-Feature=AddToOneDrive` (§1.2, [R11, R17]). Without it
Graph leaves shortcuts out: on a work account at least a shortcut into a library, which then never
reaches the skipped list (§3.6); on a personal account abraunegg found it so from March 2025, and
on 2026-12-18 the shortcut came either way (§1.8, item 10). A cursor taken without the header does not replay
the shortcuts made before, so on its first run #51 lists such an account anew once, from no cursor.
The header is undocumented: a test against the test tenant in the guarded harness says when it
stops working.

**A drive that refuses delta of a folder** (§1.2, §9 question 3). The shortcut's directory stays
empty and has the state `changes-not-listed`. `sync state`, Issues and the Status group say "the
owner's drive does not list this folder's changes; open it on the web". The directory has no
write bits, and a change in it gets `EROFS`, as in a view-only share (§3.6). A file written into a
folder whose content is unknown would meet names it cannot see, and its later changes would never
come. A refused listing is tried again only on Refresh and at the folder's start, not every 5
minutes. Once the drive gives a page of it, the trouble is over, and a cycle that fails after that is
tried again on the retry schedule as any. It is not walked with `/children`.

**The plan's input.** "A listing under way" is one per file system: an item waits for the listing of
its own (and as above for those of its drive after a refused cursor), so the account's first listing
does not wait for the shared folders', nor theirs for it. The one thing of the account's a shared
folder's item waits for is its shortcut: while the account's listing is under way and has named the
shortcut gone or not yet, whether the folder can show the item is not known.

### 3.4.1 What goes with this, and what stays

Until 2026-12-20 a row did not say whose it was. The store worked it out by a walk up to a shortcut's
row, and down from one, and every state between two pages broke the walk: four reviews in a row found
a bug in that one place.

| Goes | Because |
|---|---|
| `ListingRoot`, `find_listing_root`, `find_listing_root_within`, `walk_to_listing_root`, `RootStep` | the row has the answer |
| `BELOW_SHORTCUT`, `BELOW_ANY_SHORTCUT`, `list_in_shared_folders`, the walk of `find_directories_in_shared_folders` on the Space page | a condition on the column |
| `is_in_other_shortcut`, `is_other_shortcut`, the targets read for every page | the one rule of §3.3 |
| `give_target_to_shortcut`, `move_children_in_cloud`, `list_left_by_shortcuts`, `LocalDirectoryBinding` of a folder shown elsewhere, the commit's `find_sent_directory` | the directory here stays one row |
| the table `shortcut_listings`, its two triggers, `target_drive_id` and `target_item_id` with `items_shortcut` and `Item::shortcut_target` | `cloud_file_systems` |
| the bound of the account's sweep by drive (`own_drive`) | the bound by file system |
| the order of listings into one drive: `list_shortcuts_listed_in_part`, `is_listed_in_part`, what it holds back, its place in the retry schedule, the listing begun anew for a `403` on a kept page | nothing of one listing is decided by another's rows |
| the wait for an item in no shared folder: `owner_drives_under_listing`, `is_in_no_shared_folder`, `take_what_is_in_no_shared_folder`, `list_owner_drives`, `clear_cloud_versions_in_no_shared_folder` | there is no such row |
| the check that a shortcut points to the account's own drive | no shortcut a shared folder's listing names is shown |

| Stays | Because |
|---|---|
| `seen_in_full_listing`, `confirmed_at_count` | what a full listing saw, and what is newer than a page: neither is about whose a row is |
| the placement `shown-at-shortcut`, and `list_holding_shown_at_shortcut` up from it | F2 is real, and a removal of a directory above it would delete the folder for everyone |
| `is_shortcut_shown_below`, up from the few shortcuts | `mv` of a directory of the account's that holds a shortcut into a shared folder is the person's own, whatever OneDrive allows; a copy would put one owner's files into another's folder |
| `PlanFault::FullListingNeeded` | the account's own drive has it since before #51, for rows no listing under way explains |
| `PlanFault::MoveAcrossDrives` | Graph moves nothing across drives |

### 3.5 Writes

- **Into a shared folder.** A new item in the shortcut's directory is sent into the target:
  `LocalDirectoryBinding::Bound` of the directory a file system is shown at is that folder
  (`sync_plan/item_decision.rs`); below that, items are bound in the target's drive and every request goes to it. The guards, sessions,
  name rule and request records are OneDrive's, unchanged.
- **Moves across drives.** Graph moves nothing into a shared folder [R1]. The mount answers a
  rename from one cloud file system into another with `EXDEV` (`decide_rename_across`), so `mv` and
  file managers copy and remove, as between two accounts. The shortcut's own row is of the account's
  file system: renaming it and moving it within the account's
  files is a move of the shortcut (§1.8, item 7). Into another shared folder it is refused `EPERM`,
  not `EXDEV`: a program would copy all of the owner's items and then remove them. So is a
  directory of the account's own files that holds a shortcut, at any depth
  (`ItemReader::is_shortcut_shown_below`); within the account's files it moves. The plan never
  plans a move across drives; a step that would is a plan fault, with a test.
- **A removal inside** goes to the owner's recycle bin [R8], and not by itself, as other removals do
  ([F302](../limitations/F302.md)): it waits for the person's answer (§3.11).
- **The removal of the shared folder itself removes the shortcut alone** (§9, question 2): the
  shortcut's row removed here is sent as one unguarded `DELETE` of the shortcut, whatever the cloud
  has below it, since that removal takes nothing of the owner's; what was removed below waits for
  it and is forgotten with it, unanswered ([F315](../limitations/F315.md)).
- **The owner's drive is full.** A `NoSpace` from another drive is no case of `CloudSpace`, which
  owns "the account's OneDrive is full": the step is refused `OwnerFull`
  (`CloudAccess::refuse_for_space`), a failed try of that file with the reason `owner-full`, tried
  again with the growing wait. `CloudSpace` is not told, and the owner's quota is not read.

### 3.6 A share to view only

- **A shortcut into a SharePoint library is not synced by #51** (§9, question 4): #70 syncs a
  library, read and write, in a folder of its own, and the same library must not be on disk twice.
  `remoteItem.parentReference.driveType` `documentLibrary` comes with the shortcut, so no request
  decides it. The shortcut is listed in `Folder.Skipped` with the kind `library` and the text "a
  SharePoint library: K1Drive does not sync libraries through a shortcut". No drive is opened for
  it.
- **Its rights** are read with `CloudDrive::read_access(target)` (OneDrive: `permissions`, `Write`
  when a role is `write` or `owner` [R6]): at the shortcut's first listing in a run, on Refresh,
  after a step in it is refused `Forbidden`, and once an hour. The same read gives the owner's
  name: the first `displayName` of the entry with the role `owner`, kept in memory only.
  `SharedFolderStates` keeps them; an unknown access counts as `Write`, and Graph's `403` is then the
  answer.
- **The mount**: an item in a view-only shared folder has no write bits, and every change in it or
  into it gets `EROFS`, checked in the job on the write-operation thread, after the account's
  access mode (`decide_item_writability`).
  The shortcut's own row stays the account's: it can be renamed and moved. An `rm -r` of the
  folder itself is refused with its first child: the folder is removed from the files on the web
  (a limitation entry says it).
- **What was unsent there** when the share turned view-only waits under the hold
  `SharedFolderHold::ReadOnly`, shown as `waiting` with the reason `shared-read-only`, and is sent if
  the owner gives Edit back. Nothing is dropped, as with a read-only account (`writes.md` §2.3).
- **`k1drivectl`**: `sync state <path>` says "In a folder Ann shared with you to view only: nothing
  in it can be changed." (§4).

### 3.7 Pins, free-up, conflicts, versions

All as in the account's own files, by the item's drive:

- **Pins and free-up**: the same calls and rules; a pin follows its binding, and its row's drive.
- **Conflicts**: the conflict copy is made in the shared folder, so its owner and the others see
  it, as on Windows.
- **Version history**: `versions` of the item in its drive; a restore needs a folder that takes
  changes, refused `NotAllowed` otherwise (`RestoreRefusal::SharedFolderReadOnly`): "the file is
  in a folder shared with you that takes no change here".
- **Thumbnails, "Open in OneDrive"**: by the item's drive; the page is the owner's.
- **Ignore list, quiet time, conflict copy names**: the account's.

### 3.8 Quota

A shared folder takes the owner's space [R8]. The window's quota bar and `Account.Quota*` stay the
account's own drive. The owner's full drive holds only that file (§3.5).

So the window's Space page has no shared folder in its rings by the size in the cloud, which are
what the account's quota is used by, and has it in those by the size on this device, with what is
downloaded. The store leaves what is of another file system than the account's, and the shortcuts, out
of the sums in the cloud (`item_store/directory_usages`); `desktop.md` §4 says what the
page shows.

### 3.9 When a share ends

- **The shortcut goes** from the account's listing (the person removed it; the web says the owner's
  stopping does it too [R8], but on a personal account the shortcut stayed, §1.8 item 3). When the
  account's listing ends without it, its file system goes, in that transaction: where an outer shared
  folder has the folder, its rows are the outer one's (§3.3); else every row of it, found by the one
  column, has no cloud version and is of the account's own file system, and its cursor goes with it.
  The folder then goes from here as any directory removed in OneDrive: clean copies go; a file changed
  here and not sent stays, and with its directory is sent again as new into the account's own files
  ([F255](../limitations/F255.md)). Nothing of the person's is lost. The same is done by the commit of
  a removal sent from here, of the shortcut or of a directory above it, for the file systems shown at
  what it removed and for no other: one whose shortcut an earlier page of the account's listing named
  gone, or that is shown by its mark alone, stands until that listing ends.
- **The shortcut stands, its target cannot be read** (the owner deleted it or stopped sharing:
  Graph answers `403`/`404`, and the account's delta says nothing, §1.8 item 3):
  `decide_shared_folder_trouble` gives `Unreachable`, or `NotGranted` for a work or school
  token without `.All` (§3.10). The folder keeps what it shows, sending into it is held, and the
  trouble is shown (§4). The next cycle tries again: a share made anew reaches the same folder
  through the same shortcut, measured.
- **The owner moves the folder in their drive**: the target's id stays; nothing changes here.

### 3.10 The account's scopes

Work or school accounts need `Files.Read.All` / `Files.ReadWrite.All` to read a shared folder;
personal accounts do not (§1.6), and their shared folders sync with no step of the person's. The
consent is #422's: the ordinary sign-in asks what it asks today, and the person allows access to
all files (`k1drivectl account consent`, or Allow Access… on the Account card). #51 adds:

- A shortcut whose target answers `403` while the account's `AllFilesConsent` is `NotGiven` is no
  trouble of the account: the account syncs as before, and the shortcut is listed with the state
  `not-granted` and the sentence "allow access to files shared with you"
  (`k1drivectl account consent`).
- The same `403` with the consent `Given` is the share's: `Unreachable` (§3.9).
- The window's "Shared With You" group says the same while a shortcut is `not-granted` and points to
  the Account card's Allow Access… (#422); it adds no button of its own.

### 3.11 Removals of the owner's items wait for an answer (decided, 2026-12-19)

In place of the 2 s with no removal that §9, question 2 first had. Why: a file manager moves a
folder out file by file, each copied and then removed (KIO's `CopyJob`, a `file_move` per file); a
copy that takes longer than 2 s let the removals made before it go to the owner's drive.

**The rule.** A removal here of an item the owner's drive has is not sent by itself. It waits,
with no time limit, for one of two events:

- **The shortcut's own directory is removed here.** Only the shortcut's removal is sent; what
  waited below it is dropped and its rows forgotten, as today (`decide_shortcut_removal`). So ends
  a move out by `mv` (copy all, then `rm`) and by a file manager: a copy outside, the shortcut
  gone, the owner's items where they were.
- **The person answers** for the whole shared folder: Delete sends every removal that waits then
  to the owner's drive; Restore shows the items here again, as files in the cloud only.

Not asked: an item not uploaded yet, which the owner's drive does not have; and a file another file
replaced at its place, as `mv a.txt b.txt` does to `b.txt` (**decided**, 2026-12-19: the person
replaced it, and the new `b.txt` could not reach the owner before an answer). In a folder shared to
view only nothing is removed (`EROFS`), and the account's own drive is as before
([F302](../limitations/F302.md)).

**The state.** The list is not kept twice: a row with no local version that the cloud has and
something was agreed on of is a removal not sent, and it stands in the store across restarts. New is
one fact, that the person answered Delete.

| State | Where | Who changes it |
|---|---|---|
| A removal that waits | the item's row (`items`), as any unsent removal | the mount's removal; a listing that says the owner changed or removed the item; Restore |
| The answer Delete | `step_memory`, `is_removal_confirmed`, under the stamp of the unsent change (`ItemMemory`): void by itself once the row is another change | `ItemStore::confirm_removals(file_system)`, from the bus alone |
| The answer Restore | none is kept: what was agreed on is forgotten in one transaction, as `RowStep::ForgetSyncedVersion` does for one item, and the plan shows the items | `ItemStore::restore_removed(file_system)`, from the bus alone |
| The counts shown | `UploadQueue.RemovalsToConfirm`, and these removals in `BlockedCount`, the rows of `Changes()` and what is not uploaded: all from the rows (`ItemReader::list_removals_to_confirm`), never from the plan's answers (`decide_entry_answer`) | the plan's task (`publish_queue_status`), after each plan |
| The notification shown | the window's `RemovalsNotices`, in memory, and the desktop's server | a change of that property, the person closing it |

**The decisions**, each a pure function with a test per case:

- `decide_shared_removal(case) -> SharedRemoval { IsSent, WaitsForAnswer, WaitsForAnswerOf(item) }`,
  in `k1drive-tree`, `sync_plan/shared_removal.rs`; asked before any hold of the shortcut, so that
  Restore is there also while the folder is view only or not reachable:
  1. of the account's own file system, a shortcut's own row among it: sent;
  2. a file, confirmed: sent;
  3. a file another file replaced at its place: sent;
  4. any other file: waits;
  5. a directory, it and all that was removed with it confirmed: sent;
  6. a directory confirmed, with an item removed with it that is not: waits for that item. An
     item the owner moved into it after the answer is never removed by that answer;
  7. any other directory: waits.

  `SharedRemovalCase` has a case for each.
- A directory that waits holds nothing below it (`wait_for_removals_of_directories`): each item
  below waits for the answer itself, so each is in the queue with the reason and the count is right.
  Below a shortcut that was removed, everything waits for the shortcut, and nothing is asked.
- `decide_rename_across(renamed, source, target)` in `shared_folder_writability`, answering
  `RenameAcross { Within, CopiedByProgram, Refused }` for `RenamedItem { Shortcut,
  DirectoryWithShortcut, DirectoryOrFile }`: one file system, it goes on; a file or an ordinary
  directory across two, `EXDEV` (F312); a shortcut's own directory across two, `EPERM`; a directory that
  holds a shortcut, `EPERM` from the account's own files into a shared folder, else `EXDEV`. `mv`
  and Dolphin then say so and copy nothing.
- `decide_remove`: the directory of a shortcut is removed also when the shared folder holds what
  the folder cannot show (F299 is for directories whose removal takes that with it; a shortcut's
  takes nothing). Without it, such a folder could never be moved out. A directory inside the shared
  folder that holds a folder with a shortcut of its own is not (§3.3).
- `decide_removals_notice(shown, waiting, now) -> RemovalsNotice { Nothing, Show, Update, Close }`
  in the window: the first is shown once the removals have stood 2 s, so that an `rm -r` of the
  folder flashes nothing (this delays the notice, never a removal); a new count replaces it; none
  left closes it; closed by the person, it is shown again only when the count grows, or at the
  window's next start. It stands until then, with no end of its own: Plasma takes the buttons off
  a notification whose time is over.

**Where the person sees it.**

- A notification per shared folder, by the window's program, as every other: "Trips: 12 items
  removed here", "They are still in Ann's OneDrive. …", with the buttons Delete for Everyone and
  Restore.
- Issues, "Removed From Shared Folders": a row per folder with the count, the same two buttons and
  the files. These are not listed under Can't Upload as well.
- `k1drivectl sync status`: the same line and the commands. `sync upload-queue`: each item with
  "the owner's, waiting for your answer" (`Reason::RemovalNotConfirmed`, `removal-not-confirmed`;
  the group `one-action`, so it counts as needing the person).
- The answer: `k1drivectl sync delete-removed <shared folder>` and `sync restore-removed <shared
  folder>`; on the bus `UploadQueue.DeleteRemoved(path)` and `RestoreRemoved(path)`, each answering
  how many items it was for. The window calls the same two.

**What follows.**

- A file made again at a removed file's name takes that file over: a change of content, and nothing
  waits any more (as today). A directory made again at a removed directory's name waits for the
  answer; after Restore the two are one directory.
- A removed file whose content the owner changes comes back by itself; one the owner removes leaves
  the list.
- Delete answered with no network is kept and sent later; if the shortcut is removed before that,
  nothing of the owner's is.
- A lost store brings the items back, as Restore does.
- A file moved from a shared folder into the account's own files is a copy and a removal (F312), so
  it asks as well; until the answer it is in both.

F302 stays, for the account's own files. The column `is_removal_confirmed` goes into the step to
schema 36, which no release has.

## 4. On the bus, in `k1drivectl`, the window and Dolphin

- **The bus**:
  - `Folder.SharedFolders`, a property `a(ssss)`, coalesced as the folder's counts: each shared
    folder the folder shows, by its path, its owner, the access (`write`, `read`, `unknown`) and
    the state (`syncing`, `unreachable`, `not-granted`, `changes-not-listed`). The listing
    publishes it at the end of every round of the shortcuts' cycles; a property needs no signal of
    its own, and the window reads it as it reads the counts.
  - `Files.ItemState` is unchanged: `k1drivectl sync state` finds the shared folder an item is in
    from `Folder.SharedFolders`, by its path.
  - `Folder.Skipped`'s `shared` now means a shortcut to a file or a notebook, to a folder of the
    account's own drive, or inside a shared folder; its text changes. A new kind, `library`, is a
    shortcut into a SharePoint library (§3.6).
  - `UploadQueue.RemovalsToConfirm`, a property `a(su)`: each shared folder with removals that wait
    for an answer, and how many; `DeleteRemoved(path)` and `RestoreRemoved(path)` answer (§3.11).
  - New reasons (`k1drive-reason`): `shared-read-only`, `owner-full`, `not-granted`,
    `removal-not-confirmed`.
- **`k1drivectl`** manages and does not show (`desktop.md` §1), so the list of shared folders has no
  command of its own: `sync state <path>` says the owner, access and state of one, and for a work
  or school account `account consent`, #422's, allows access (§3.10). Removing a shared folder is
  `rm -r` of its directory (§3.5); `sync delete-removed` and `sync restore-removed` answer for what
  was removed inside one (§3.11).
- **The window**: the Status page gains "Shared With You": each folder's name, owner, "Can edit" or
  "Can view", and a line when it cannot sync; for `not-granted` the line points to the Account
  card's Allow Access… (§3.10). Issues lists a shared folder that cannot be read, with
  what to do (sign in again, ask the owner), and first of all what was removed in shared folders
  and waits for an answer (§3.11). Nothing is removed from the window.
- **Dolphin**: the overlay plugin shows `emblem-shared` on a shortcut's directory, from a new
  attribute `user.k1drive.shared` the mount answers there (`write`, `read`, `unknown` until it is
  read), and `emblem-readonly` with `read`. When an access read differs from the one before, the
  plan's task announces the directory's marks (`SharedFolderStates::take_access_changes`), and the
  plugin reads them again. Delete and Move to Trash of a shortcut's directory remove the shortcut
  alone (§3.5).
- **Texts** in `k1drive-text`, for both services' words.

## 5. Google Drive, #52 and #70

- **Google Drive** (not built): shared drives are drives of their own, which `CloudDrives` and a
  cloud file system per drive carry, with `changes.list?driveId=…` as each one's feed. A Google shortcut
  to a folder (`shortcutDetails.targetId`) is a shortcut in this design's sense; whether its
  target's changes come through the person's own feed is to be measured with that piece. It would
  add Google's `read_folder_changes` (a walk where no feed of a folder exists) and `read_access`
  (`capabilities.canEdit`).
- **#52, "Shared with me" without adding**: would reuse `CloudDrives`, the file system per shared
  folder, `SharedFolderStates` and the view-only handling. It would add a directory whose entries are
  no items of the account's drive, and a source for the list: Graph's `sharedWithMe` stopped
  returning data after November 2026 [R10], so #52 needs another way first.
- **#70, SharePoint libraries as account entries with folders of their own**: shares the base
  #422 with this piece. Each library has its own store and folder, so it is that store's own file system.
  Libraries are #70's alone, read and write: a library a person added to My files as a shortcut is
  skipped by this piece (§3.6, §9 question 4). The finding of §1.2, that a work account hides such
  a shortcut without a header, is #70's to use if it ever maps a shortcut to its library.

## 6. Tests

- **`k1drive-onedrive`, wiremock**: a `remoteItem` folder is a directory with its target; one of a
  file is skipped `shared`; `read_folder_changes` is the
  folder's delta; `read_access` from each `permissions` answer; a write's `403` is `Forbidden`.
- **`k1drive-tree`**. At the end of every test with a shared folder the rule of §3.3 is checked over
  every row: the file system of a row is the one inside its directory, and each file system but the
  account's is shown at a shortcut's row (`cloud_file_systems::row_rules`).
  - *A row's file system*: a test per line of the table in §3.3; a directory that comes into another
    file system takes what is below it along, named by the listing or not, sent or not.
  - *Pages*: a shared folder's pages land in its shortcut's row; the folder's own entry writes no
    place, its removal takes what is in it; an entry of another drive is refused; a shortcut named in a
    shared folder is not shown; each full listing's end takes the unseen rows of its own file system
    alone; a removal by id takes no row of another, whichever of the two listings ran first (F6); a
    cursor is written to its own row and no row of `items` changes.
  - *A folder moved by the owner between two shared folders* (F1), in both orders of the two full
    listings, and with a directory named after what is in it: its rows, downloads and unsent changes
    go along, nothing is removed or sent in between, also across a restart; a shared folder that
    cannot be read is not waited for.
  - *A folder inside another* (F2): shown once, at its own shortcut, in both orders of the two
    listings, also when the outer one names a new directory of the inner one first, or an older version
    of an item of it; what moves from the inner one to the outer is taken; no removal of a directory
    above it is asked about or sent, whether the plan made the step before or after; when its shortcut
    goes, removed here or on the web, it is in the outer one with its downloads and what is unsent, and
    one full listing is asked for; a shortcut that comes to a folder the outer one shows takes it the
    same way.
  - *A shortcut* renamed, moved, and removed and added again within one listing keeps the rows; gone at
    the listing's end, it takes its file system.
  - *What the reviews of the first build found*, each a test of its own: a `410` and a removed shortcut
    after a listing that stopped between two pages leave no row behind; what such a page wrote goes
    with a full listing begun anew; the plan asks for no full listing a second time; a second shared
    folder of the same owner is listed while the first has stopped between two pages.
  - A directory made here steps aside for a shortcut of its name, and is one with an ordinary
    directory; a notebook's removal is asked about and its sections are not; the migration 35 → 36; the
    plan sends into a shortcut's target, holds what is in a held shared folder, and faults on a move
    across drives; the removal of a shortcut's row (§9, question 2).
- **`k1drived`**: a shortcut opens its target's drive before any row of it; each decision of §3.2
  per case; a `403` per consent (`not-granted`, `Unreachable`); the
  listing cycle of a shared folder against the fake OneDrive; the poller listing a shared folder at
  once when a full listing of it was asked for, each by its own clock when one stopped between two
  pages, and Google Drive's `403` on a kept page going on from that page; a lost store finding two
  folders of one owner by their marks; the mount's
  `EXDEV` and `EROFS` in the fixture, and its `ENOTEMPTY` for a directory that holds a folder shown
  at its own shortcut; the removals that wait, counted beside what is blocked, right after a start,
  below a directory that waits for an item still shown and below one answered for; the bus,
  `k1drivectl` and the window's model.
- **The fake OneDrive** (`crates/k1drived/src/tests/fake_onedrive/` and the VM suite's
  `tests/fuse-probe/src/fake_onedrive_commands.rs`) gains other drives, each a fake of its own on
  the same server addressed `drives/{d}/…`: a shortcut item with `remoteItem` in the person's
  drive, a folder's delta, `permissions` and `GET me`; and the commands `drive <d> <command>`,
  `shortcut` (into a SharePoint library too) and `access`. A folder's delta answers a move as measured
  (F1, F2, F6): `410` for a directory, an explicit removal for a file moved out. A folder shared to
  view only refuses a change with `403`, and one no longer shared every request about it; each drive has its own space
  left (`drive <d> free`). A view-only folder's `403` is the mount's to spare: nothing is sent.
- **The VM suite**: a group `shared_folders.sh`, against the fake: the folder appears, reads, is
  pinned and freed up; every change in a folder shared to edit (a file, a folder, an edit, a
  rename, a move in it and out of it, a removal answered Delete, an upload whose last answer is
  lost or that a kill cuts) is made in the owner's drive once; the folder moved out by `mv`, and
  file by file as a file manager does, with pauses, leaves all of it with the owner; a move out that
  stops half-way waits across a restart, and is answered Delete, then Restore; a file replaced by
  another is not asked about; a shortcut, and a folder that holds one, moved into another shared
  folder is refused `EPERM` and nothing is copied; a shortcut that comes to a folder inside a shared
  one takes it over, the directory that holds it cannot be removed, and it comes back with its
  downloads when the shortcut goes; a folder the owner moves from one shared folder into another is
  there with its downloads and an unsent change; one that comes to the name of a directory made here leaves that one the account's;
  offline, the changes wait and go once; what the owner does arrives, and a
  change made on both sides keeps both; a change waits while the folder is view only, not reachable
  or its owner's drive full; a view-only folder refuses with `EROFS` and its shortcut is renamed; the shortcut removed here or on the web goes alone, an unsent change kept
  (§3.9); a shortcut into a library is not synced. Run once at the end, all groups, `kio_trash` by
  its name too.
- **What the fake cannot show**: what Graph answers when a share ends or a drive is full, its tags
  and its timing of removals (§1.8 measured them once); the poll of a shortcut every 300 s (the
  suite refreshes; `decide_shared_folder_wait` is tested alone); a version restored in a shared folder
  (its refusal is tested in `file_revisions`); the window and Dolphin on a screen.
- **A real account**: two test accounts, §1.8 and §9 question 5. The user's own account is never
  written to.

## 7. Documents

- New: this document.
- `README.md` (design): the glossary (§3.1), the store's tables, "Read next".
- `sync.md`: §5 a listing per cloud file system and the bounds of a listing's end; §6 the shortcut's
  target as a directory's binding, holds per shared folder; §11 drops "Graph lists a drive only from its root".
- `mount.md`: `EXDEV` across roots, `EROFS` and write bits in a view-only shared folder, the drive
  mark below a shortcut.
- `writes.md`: requests into another drive, the owner's full drive, the hold `ReadOnly` of a
  shortcut, the removal of a shortcut.
- `pinning.md`: pins by drive and id.
- `cloud-services.md`: the two optional operations, `shortcut_target`, §8.2 built for shortcuts.
- `accounts.md`: the consent to reach all files lets a work or school account's shared folders
  sync (§9, question 1).
- `desktop.md`: the bus member, the Status and Issues groups, the emblems.
- `docs/user-guide.md`: "Folders shared with you"; the known problem of P7 narrowed.
- `docs/command-line.md`: `sync state` in a shared folder; `account consent` (#422's) says it lets a work or school
  account sync folders shared with it.
- `docs/limitations/`: P7 narrowed to a shortcut to a file; new entries for what Microsoft decides:
  a move between the account's files and a shared folder is a copy and a removal (§1.4); a change
  in a shared folder comes within five minutes (no push channel, if §1.8 item 8 confirms it); and
  with §9's answers, a drive that lists no folder's changes, and the removal of a shared folder.
- `README.md` (top): the line "Folders other people shared with you … are not shown" goes.
- `docs/release-notes/0.5.0.md` (made by this PR as `releasing.md` says), under `## New`: "Folders
  others shared with you and you added to your files sync like your own (#51)".

## 8. Size and order

About 8,000 changed lines, half of them tests, in one branch from main after #422 is merged, and
one pull request:

1. This document, then the measurements of §1.8 on the test accounts.
2. `k1drive-cloud` and `k1drive-onedrive`: `shortcut_target`, `read_folder_changes`,
   `read_access`.
3. `k1drive-tree`: schema 36 and its migration, cloud file systems, the bounds of a listing's end,
   pins by drive, the plan's cases.
4. `k1drived`: opening a target's drive, the listing of each shortcut and the poller,
   `SharedFolderStates` and the holds, the mount's `EXDEV`, `EROFS` and attributes, the removal of a
   shortcut, `not-granted`.
5. The bus, `k1drivectl`, the window, Dolphin, the texts.
6. The fake OneDrive's second drive and the VM group; the documents; the release notes; the whole
   checks and the VM suite once.

Other work in the code now: #381 is in the window's folder choice and `folder/root/`, which this
piece does not touch; #405/#413 are in tests and `scripts/check-packages.sh`; #420 changes
`decide_placement` in `k1drive-onedrive`'s `cloud_drive/item_state.rs`, the line of a `package`,
where this piece changes the line of a `remoteItem`: whichever merges second merges main in. Main
is merged in before the VM run.

## 9. Decisions for the user

1. **The scopes of a work or school account.** Microsoft gives a work or school token shared items
   only with `Files.Read.All` / `Files.ReadWrite.All` (§1.6); a personal one has them today.
   - First decided (2026-12-18): every sign-in asks the `.All` scope, as rclone and abraunegg do
     [R11, R12]. Reopened the same day: under Microsoft's default consent policy an ordinary
     employee could then not sign in at all (§1.6).
   - **Decided** (2026-12-18, with the split into #422): the sign-in asks what it asks today; the
     `.All` scope is a consent of its own, #422's `k1drivectl account consent`; refused, the account
     syncs as before and its shortcuts are `not-granted` (§3.10).
2. **What removing the shared folder itself does** (`rm -r`, Delete in Dolphin). The daemon sends
   a removal as soon as it is made, so during an `rm -r` the files inside go one by one before the
   folder itself; without a rule, a part decided by timing would be deleted for everyone, and then
   only the shortcut removed.
   - B: removing the shared folder removes only the shortcut, as abraunegg does [R11]; nothing of
     the owner's is deleted. A removal inside a shared folder waits until 2 s pass with no removal
     in it, so an `rm -r` of the whole folder is one removal of the shortcut. Removing what is
     inside (`rm -r Shared/*`) still deletes it for everyone. Needs no new action.
   - A: as Windows' Delete: the folder and its content are deleted for everyone, and removing only
     the shortcut is a new action.
   **Decided** (2026-12-18): B, "we remove the shortcut, not the files". **Changed** (2026-12-19):
   a file manager's move out takes longer than 2 s between two removals, so no time is waited for:
   a removal inside waits for the person's answer or the shortcut's own removal (§3.11).
3. **A drive that refuses delta of a folder** (older work drives, §1.2).
   - A: its shared folders stay empty, read-only, with the state `changes-not-listed`, said in
     `sync state`, Issues and Status, and a limitation entry (§3.4).
   - B: walk the folder with `/children` at every cycle, as abraunegg does: one request per
     directory per cycle, thousands on a large library.
   **Decided** (2026-12-18, left to the design): A. Nothing is written where the content is
   unknown, and there is no second listing mechanism for a rare drive. If the measurement on a
   work account (§1.8) shows such drives are common, this comes back to the user.
4. **A shortcut into a SharePoint library** (`documentLibrary`, §1.4). Uploads there need rules of
   their own: no `fileSystemInfo` in a replacing upload, dates by a `PATCH` after it, and the
   version SharePoint returns taken as sent. #70 builds them for libraries, with a tenant to
   measure on.
   - Proposed: in #51 a shortcut into a library is shown and listed but writes are refused, as in a
     folder shared to view only, with the reason "uploads to SharePoint libraries are not supported
     yet" (`library-read-only`); #70 lifts it. A shortcut into another person's OneDrive for
     Business writes as designed. Recommended.
   - Or #51 builds the library upload rules itself, and #70 reuses them.
   First decided (2026-12-18): #51 builds them. Reopened the same day: #70 syncs libraries, read
   and write, so a library read by #51 through a shortcut could be on disk twice.
   **Decided** (2026-12-18): libraries are #70's alone. #51 does not sync a shortcut into a
   SharePoint library; it is skipped with the kind `library` (§3.6).
5. **Test accounts.** Done so far (2026-12-18): kartasdrive has a shortcut to a folder shared from
   another personal account with Edit, made by the user on the web. A Can view folder cannot be
   added (§1.1): the view-only case is the owner switching that same folder to Can view after it
   was added, and back to Can edit; the user does it on the web when a test asks, so the tests in
   it run one after another. One folder is enough (the user's word). The work pair is still open.
   The first plan, two personal test accounts sharing two folders (Can edit, Can view), a work
   pair, and a guarded harness that writes into the shared folder, is not needed: the owner's
   drive of that one folder is the user's own, which no harness is given, and the writes of §1.8
   were measured once in a run folder of their own, removed after, with the user's word. What the
   code sends into another drive is tested against wiremock, the fake OneDrive and the VM suite.
6. **How a row knows its shared folder.** The first build found it by a walk up the tree, and four
   reviews found bugs in that walk alone.
   **Decided** (2026-12-19): each row holds it, and the folders are a table of their own with their
   cursors, `cloud_file_systems` (§3.3).
7. **Decided** (2026-12-20):
   - *A folder the owner moves between two shared folders* (F1): the plan waits for the other folder's
     full listing, with what would be done because the cloud no longer has an item and with nothing
     else (§3.4). Without it the directory goes here and comes back without its downloads and
     pins, and a file changed here and not sent is sent into a directory made again at the old place.
   - *A shared folder's access* stays in the daemon's memory, and is no column: it says nothing of what
     was read. Unknown after a start, it counts as Edit until the first read, so a change is kept and
     waits rather than refused by what was true yesterday.
   - *What an outer folder's listing says of an inner one's items* is written only to make a row, or to
     bring it into another file system (§3.3). To skip a new item as well, a page would have to know
     whose a directory is that no listing has named yet.
   - *#437*: of its cases 1 and 2 the code stays, as F2 shows the state is real; of case 3 it goes: a
     shortcut a shared folder's listing names is not shown, whomever it points to; 4 and 5 are refusals
     of the person's own `mv` here, whatever OneDrive allows, and stay.
