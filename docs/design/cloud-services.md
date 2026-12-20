# Cloud drive services

`k1drived` syncs with OneDrive through Microsoft Graph and with Google Drive through the Drive API v3.
This document is the interface between the daemon and a cloud drive service. Each service is one
implementation of it.

## 1. The two services

From each service's own API reference, read on 2026-12-15. A point the reference does not state
says "not documented", or what was measured.

| | OneDrive (Graph) | Google Drive (v3) |
|---|---|---|
| Sign-in | OAuth 2.0; the program's app or the person's own; a tenant | OAuth 2.0; only an app the person makes, in Personal mode, with a client secret (§3.3) |
| An item is named by | drive id and item id | file id |
| Change feed | delta: item states, a link to continue | `changes.list`: item states with `removed`, a page token |
| The feed starts over | `410` (resync) | "the page token doesn't expire"; an old one lists its changes, a value that is no token answers `400` (measured) |
| First listing | delta from the start | `getStartPageToken`, then a walk of the files |
| Content written only if unchanged | `If-Match` eTag or cTag | not documented; v3 has no eTag |
| Move written only if unchanged | `If-Match` eTag | not documented |
| Removal only if unchanged | `If-Match` eTag | not documented |
| A new item at a taken name | `409` (`conflictBehavior: fail`) | made: names are not unique, the same name twice and names that differ by case alike (measured) |
| Names in a folder | one item per name, case ignored, rule not published | "not necessarily unique"; one parent per file |
| Content hash | QuickXorHash | `md5Checksum`, `sha1Checksum`, `sha256Checksum` |
| Tag of the content | cTag | `headRevisionId` (binary files) |
| Tag of the whole item | eTag | none that only a change of the item moves: `version` rises also with changes a person does not see |
| Items with no content | OneNote notebooks (`package` of type `oneNote`): a folder of sections without hashes (measured, §6.4) | Docs, Sheets, Slides: exported, at most 10 MB |
| Byte ranges | yes | yes (`alt=media`) |
| Resumable upload | upload session; a new file's session holds its name ([F172](../limitations/F172.md)) | resumable session, one week; holds no name (measured) |
| Told of changes | notification socket | `changes.watch`: only to an HTTPS address with a valid certificate |
| A removal | recycle bin | `files.delete` is final; trash is `trashed: true` |
| Throttling | `429`, `503`, `Retry-After` | `429`, `403` with a rate limit's reason |

rclone is no dependency: it has no conditional write and no store of its own state.

## 2. The components

### 2.1 What stays common

Everything a person sees and every rule of the sync is common: the mount and the backing
directory, the store, the sync plan and its steps, pins, free-up, the transfer pool, the holds,
status, the D-Bus API, the window, `k1drivectl` and Dolphin. The code of the store, the plan and
the daemon speaks of "the cloud": the cloud version, a cloud step, a cloud item. What a person
reads names the account's service (§9).

### 2.2 What is behind the interface

In each service's crate, and nowhere else:

| | `k1drive-onedrive` | `k1drive-google-drive` |
|---|---|---|
| How a request is made and answered | `drive` | `drive_api` |
| What each answer means, as a `CloudError` | `cloud_drive/answer_error.rs` | `cloud_drive/answer_error.rs` |
| How a guarded write is held to its precondition | in the request: `drive/write_guard.rs` | by a read just before it: `cloud_drive.rs` (`read_before_write`) |
| What an item is: a file, a directory, the root, one the folder cannot show | `cloud_drive/item_state.rs` | `cloud_drive/item_state.rs` |
| Which items are web links, and their extension (§6.4) | `cloud_drive/web_link.rs` | `cloud_drive/web_link.rs` |
| A download's address | `cloud_drive.rs`, with its cache | none: `alt=media` |
| The content's hash | `quickxor.rs` | `md5_hasher.rs` |
| The names the service refuses | `names.rs` | a name that is not UTF-8 alone |
| The channel that says the drive changed | `drive/socket.rs`, `cloud_drive/notification_channel.rs` | none |
| A full listing | the feed itself | a walk: `cloud_drive/my_drive_walk.rs` |
| The sign-in's values | `sign_in.rs` | `sign_in.rs` |

What the daemon does of a `CloudError` is in its `cloud_steps/cloud_refusal.rs`, and the folder's own
rules of which items it can show are in `listing/folder_placement.rs`.

### 2.3 The crates

```mermaid
flowchart TB
    daemon["k1drived<br/>accounts, mount, listing, steps<br/>DriveConnection"]
    tree["k1drive-tree<br/>store and sync plan"]
    cloud["k1drive-cloud<br/>CloudDrive and its types,<br/>CloudService, capabilities, errors,<br/>transfer pool, reachability"]
    oauth["k1drive-oauth<br/>OAuth 2.0 sign-in and tokens"]
    onedrive["k1drive-onedrive<br/>OneDrive: CloudDrive<br/>Graph, QuickXorHash, socket"]
    google["k1drive-google-drive<br/>GoogleDrive: CloudDrive<br/>Drive API v3, MD5"]
    proxy["k1drive-proxy"]
    daemon --> tree
    daemon --> cloud
    daemon --> oauth
    daemon --> onedrive
    daemon --> google
    tree --> cloud
    onedrive --> cloud
    onedrive --> oauth
    google --> cloud
    google --> oauth
    oauth --> proxy
    onedrive --> proxy
    google --> proxy
```

| Crate | Holds |
|---|---|
| `k1drive-cloud` | the interface `CloudDrive`, its types, `CloudError`, `CloudCapabilities`, `ContentHash`, an item's `Placement`; `CloudService` and `SignInRule` (§7, §3.3); the account's `TransferPool` and `Reachability`, which every implementation reports into. No network. |
| `k1drive-oauth` | OAuth 2.0 for any service: PKCE, the loopback listener, the token endpoint, device codes (RFC 8628), the refresh-token manager, the secret store |
| `k1drive-onedrive` | `OneDrive`, the implementation; Graph's client; QuickXorHash; the notification socket; Microsoft's sign-in values |
| `k1drive-google-drive` | `GoogleDrive`, the implementation; the Drive API's client; MD5; Google's sign-in values ([google-drive.md](google-drive.md)) |
| `k1drive-tree` | the store and the sync plan, in neutral words; its item identity, tags and hash are `k1drive-cloud`'s |
| `k1drived` | everything else, over `Arc<dyn CloudDrive>`; the dispatch (§7) |

The tests that reach OneDrive itself (`tests/write-account`, `tests/fuse-probe`, `k1drivectl`'s) take
Graph's client from `k1drive-onedrive`.

## 3. The interface

### 3.1 `CloudDrive`

`CloudDrive` (`k1drive_cloud::cloud_drive`) is one drive at a service, as `k1drived` asks it.
It is made for an account's drive with the account's tokens, `HttpClient`, `TransferPool` and
`Reachability`, and holds no state of the folder.

```rust
#[async_trait]
pub trait CloudDrive: Send + Sync {
    fn capabilities(&self) -> &CloudCapabilities;
    /// Why the service would refuse `name`, before a request is spent on it.
    fn refuse_name(&self, name: &OsStr) -> Option<NameRefusal>;
    /// A hasher of the service's `HashKind`, from the content's start; and one of a part
    /// that begins at `offset`, where the kind allows parts.
    fn content_hasher(&self) -> Box<dyn ContentHasher>;
    fn content_hasher_at(&self, offset: u64) -> Option<Box<dyn ContentHasher>>;
    /// Whether `found` still is what `precondition` describes, as a write of `kind`
    /// guarded with it would find it: what a step whose answer was lost reads.
    fn meets_precondition(&self, found: &CloudItemState, precondition: &WritePrecondition, kind: WriteKind) -> bool;

    // Who the token reaches, and room.
    async fn read_identity(&self) -> Result<CloudIdentity, CloudError>;
    async fn read_drive_id(&self) -> Result<DriveId, CloudError>;
    async fn read_quota(&self) -> Result<Quota, CloudError>;

    // The change feed, and single items.
    /// Hands over what the folder's rows know of the drive, for a service without a feed of
    /// changes, which finds them by comparing (Nextcloud); held weakly. Nothing elsewhere.
    fn compare_with(&self, known: Weak<dyn KnownFolders>) {}
    async fn read_changes(&self, from: &ChangeFeedFrom) -> Result<ChangePage, CloudError>;
    /// Optional, `CloudError::Unsupported` where not given: the feed of a folder and what is below
    /// it, and the person's access to an item and its owner: a folder shared with the account
    /// (shared-folders.md).
    async fn read_folder_changes(&self, folder: &CloudItemId, from: &ChangeFeedFrom) -> Result<ChangePage, CloudError>;
    async fn read_access(&self, item: &CloudItemId) -> Result<ItemShare, CloudError>;
    async fn read_item(&self, item: &CloudItemId) -> Result<CloudItemState, CloudError>;
    async fn reread_listed_item(&self, item: &CloudItemId) -> Result<CloudItemState, CloudError> { self.read_item(item).await }
    async fn read_child(&self, parent: &CloudItemId, name: &str) -> Result<Option<CloudItemState>, CloudError>;

    /// `found`, whose hash is that of a content whose answer was lost, with the hash the service
    /// takes of the bytes it has. The default is `found`: the service takes every hash itself.
    async fn confirm_content(&self, found: CloudItemState) -> Result<CloudItemState, CloudError> { Ok(found) }
    async fn confirm_content_while(&self, found: CloudItemState, may_change: &(dyn Fn() -> bool + Send + Sync)) -> Result<CloudItemState, CloudError> { self.confirm_content(found).await }

    // Bytes: a download, and a program's read of a piece, as cheaply as the service serves it.
    async fn read_content(&self, item: &CloudItemId, range: ByteRange) -> Result<ContentRead, CloudError>;
    async fn read_content_range(&self, item: &CloudItemId, range: ByteRange) -> Result<ContentRead, CloudError>;
    fn forget_content_range(&self, item: &CloudItemId);

    // Writes. Each answers the item as the service has it after the write.
    /// An id a new item is made with, asked for before it is made; `None` where the service takes none.
    async fn request_item_id(&self) -> Result<Option<CloudItemId>, CloudError>;
    async fn make_directory(&self, parent: &CloudItemId, name: &str, requested_id: Option<&CloudItemId>) -> Result<CloudItemState, CloudError>;
    async fn send_empty_file(&self, target: &UploadTarget, mtime: i64) -> Result<CloudItemState, CloudError>;
    async fn open_upload(&self, target: &UploadTarget, size: u64, mtime: i64) -> Result<UploadSession, CloudError>;
    async fn send_upload_part(&self, target: &UploadTarget, session: &UploadSession, part: &UploadPart) -> Result<UploadPartAnswer, CloudError>;
    async fn read_upload_progress(&self, session: &UploadSession) -> Result<UploadPartAnswer, CloudError>;
    async fn cancel_upload(&self, address: &str) -> Result<(), CloudError>;
    async fn move_item(&self, item: &CloudItemId, to: &ItemMove, precondition: &WritePrecondition) -> Result<CloudItemState, CloudError>;
    async fn remove_item(&self, item: &CloudItemId, precondition: &WritePrecondition) -> Result<(), CloudError>;
    async fn remove_directory(&self, item: &CloudItemId) -> Result<(), CloudError>;

    // Optional: `CloudError::Unsupported` where the service has none.
    async fn read_thumbnail(&self, item: &CloudItemId, size: ThumbnailSize) -> Result<Thumbnail, CloudError>;
    async fn list_revisions(&self, item: &CloudItemId) -> Result<Vec<FileRevision>, CloudError>;
    async fn restore_revision(&self, item: &CloudItemId, revision: &RevisionId, precondition: &WritePrecondition) -> Result<(), CloudError>;
    async fn read_web_page(&self, item: &CloudItemId) -> Result<Option<Url>, CloudError>;
    async fn read_root_web_page(&self) -> Result<Option<Url>, CloudError>;
    async fn open_push_channel(&self) -> Result<Box<dyn PushChannel>, CloudError>;
}
```

Google Drive's requests are in [google-drive.md](google-drive.md) §3.

| Operation | OneDrive's Graph call | Who asks |
|---|---|---|
| `read_identity` | `GET /me`, then the own drive's `driveType` | sign-in's check of who signed in, the account page, the kind of account ([account-drives.md](account-drives.md) §2.1) |
| `read_drive_id` | `GET /me/drive` | sign-in's drive checks, a switch of the access mode, each listing cycle's drive check |
| `read_quota` | `GET /me/drive` quota | the account, `CloudSpace` |
| `read_changes` | `GET …/delta` | the listing cycle |
| `read_folder_changes` | `GET /drives/{d}/items/{id}/delta` | a shortcut's listing cycle ([shared-folders.md](shared-folders.md) §3.4) |
| `read_access` | `GET …/items/{id}/permissions`, and `GET /me` once for the person's address | a shortcut's listing cycle, when its access is due (§3.6 there) |
| `read_item`, `read_child` | `GET /items/{id}`, `GET /items/{parent}:/{name}` | lost answers, name holders, the listing's re-read |
| `reread_listed_item` | `read_item` by default. Nextcloud retries an absent item through the folder listing | outdated entries in a listing |
| `confirm_content` | none: OneDrive takes the hash itself. Nextcloud recalculates the hash or K1Drive checks a full conditional download. A listing digest alone cannot establish equality | a listed file that may have been sent from here, lost answers, name holders, an upload that did not match |
| `confirm_content_while` | none: as `confirm_content`. Nextcloud keeps a hash it recalculates, so it asks `may_change` when it starts and again right before that request, and while the answer is no (the folder read-only, the account paused or not allowed to write), K1Drive checks a download alone | a listed file that may have been sent from here |
| `read_content` | item metadata, then the download URL with `Range` | downloads |
| `read_content_range`, `forget_content_range` | the download URL, kept for 30 minutes, with `Range` | the mount's read of a file not on disk |
| `request_item_id` | none, and no request (Google Drive: `files.generateIds`) | `MakeDirectory`, `SendNewFile` of 0 bytes |
| `make_directory` | `POST …/children` | `MakeDirectory` |
| `send_empty_file` | `PUT …:/{name}:/content`, `PUT /items/{id}/content` | `SendNewFile`, `SendContent` of 0 bytes |
| `open_upload`, `send_upload_part`, `read_upload_progress`, `cancel_upload` | `createUploadSession`, fragments (each one `PUT` streamed from the file, sent once), the session's status, `DELETE` of the session | `SendNewFile`, `SendContent`, session cancellations |
| `move_item` | `PATCH /items/{id}` | `SendMove` |
| `remove_item`, `remove_directory` | `DELETE /items/{id}` with and without `If-Match` | `SendFileRemoval`, `SendDirectoryRemoval`, `SendShortcutRemoval` |
| optional ones | thumbnails, `versions`, `restoreVersion`, `webUrl` of `GET /items/{id}` and of `GET /me/drive/root`, the socket's endpoint | thumbnail filler, `Files`, the listing poller |

The drive's id is a read of its own, apart from who signed in: each listing cycle asks it alone.
`meets_precondition` keeps the choice of tag a service guards with inside it: the daemon asks it
of an item read after a lost answer instead of comparing tags itself.

### 3.2 The types

| Type | Holds |
|---|---|
| `CloudItemReference` | `DriveId` and `CloudItemId`: one item at the service |
| `CloudItemState` | an item at one moment: its reference, parent's reference (none for the root), name as the service stores it, kind (file or directory), a file's `CloudContent`, its `ItemTag`, its `Placement`, and where the answer says them, a directory's count of children, when the item was made, and a shortcut's target (`shortcut_target`: the folder of another drive it points to) |
| `ItemShare` | what `read_access` answers: the person's `ItemAccess` (`Write`, `Read`, `Unknown`) and the owner's name |
| `CloudContent` | size, time, `Option<ContentHash>`, `Option<ContentTag>`, MIME type |
| `ItemTag` | the tag of the whole item, which any change of it moves: OneDrive's eTag; made by `GoogleDrive` of what a write must still find |
| `ContentTag` | the service's tag of the content alone: OneDrive's cTag, Google Drive's `headRevisionId` |
| `ContentHash` | a hash's text, of the drive's one `HashKind` (§4) |
| `ContentHasher` | takes bytes in order and gives a `ContentHash`; one made at an offset combines with the others, where its kind allows |
| `NameRefusal` | why the service refuses a name: the `Reason`s `name-characters`, `name-spaces`, `name-reserved`, `name-not-utf8` |
| `CloudChange` | one entry of the feed: `Root(state)`, `Present(state)`, `Removed(id)`, or `Unread(id)`: a directory whose inside a full listing could not read, so that its end takes nothing known to be below it |
| `ChangeFeedFrom` | `Beginning` (a full listing) or `Cursor(ChangeCursor)` |
| `ChangeCursor` | the service's own token, kept as text: Graph's link, Google's page token or the place in its walk |
| `ChangePage` | the changes, and how the page ends (`ChangePageEnd`): `NextPage(cursor)` or `UpToDate(cursor)` |
| `ByteRange` | from an offset, to an end or the content's end |
| `ContentRead` | where the bytes start, what the answer says of the content (size, time, `ContentTag`, `ContentHash`, each where it says it), the stream |
| `WritePrecondition` | what the item must still be, as the step's row knows it: its `ItemTag`, and the `ContentTag` of its cloud version and of its synced version. `guard(kind)` gives the one tag a write of that kind is held to (`WriteGuard`), `is_met_by` compares it with an item read |
| `UploadTarget` | `NewFile { parent, name, requested_id }`, or `Existing { item, precondition }`: given to an upload's opening, and again to each of its parts |
| `WriteKind` | what a write guarded by a precondition writes: a content, or the item |
| `UploadSession` | the session's address, as text, when it expires, and the size of the content it takes |
| `UploadPart` | one part of an upload: where it lies in the content (offset, a length never 0) and the content it is read from; `reads(pool)`, its bytes as a stream of reads of at most `UploadPart::READ` (256 KiB), each counted into the account's transfer pool as the HTTP client takes it, made anew for each send. The services send it once, as the body of one request that says its `Content-Length` |
| `UploadContent` | the content an upload sends, read by offset: `read(offset, len)`, its bytes or why not. The daemon's is the local file (`cloud_steps/upload_content_file.rs`); `Bytes` is one, for tests and the write harness |
| `ContentNotRead` | why a read of an upload's content failed: `Changed` (its size or time moved, or it ended early), `Failed { errno }`, `Ended` (the read's task ended first); `find_in` finds it among an error's sources |
| `UploadProgress` | the offset the session expects next, and when it expires |
| `UploadPartAnswer` | `More(UploadProgress)`, or `Done(CloudItemState)`: a part's answer, and a session's read (`read_upload_progress`), where a session whose last part went in answers its item (Google Drive; OneDrive's is gone by then) |
| `ItemMove` | a new name, as the service is to store it (a web link's without its extension), a new parent, a time: any of them |
| `CloudIdentity` | who signed in: a name to show, an address, and the kind of account (`AccountKind`: personal or an organization's; `None` where the service does not say); the drive is `read_drive_id`'s |
| `Quota` | total, used, remaining where the service says it, and `QuotaState` (`normal`, `nearing`, `critical`, `exceeded`, `unlimited`, or not said); what of used the recycle bin takes and what the account's other services take, where the service says it (`desktop.md` §4, the Space page) |
| `PushChannel` | `hear()`: the drive changed, or the channel is alive, or it ended; `host()` for the journal; `close()` |

The implementation decides which of the service's items the folder cannot show, because only it
knows them (OneDrive's Personal Vault, a shortcut to a file or into a SharePoint library):
`Placement` and `SkipReason` are in `k1drive-cloud` with `CloudItemState`. The folder's own rules,
a name too long and a reserved name (`k1drive_fs::directory_entry_name`), are common: the listing
applies them to every item the implementation places, after the service's reasons
(`listing/folder_placement.rs`).

### 3.3 Sign-in and token refresh

Sign-in comes before any drive, so it is not on `CloudDrive`: it is `CloudService`'s (§7). OneDrive
and Google Drive sign in with OAuth 2.0 as an installed app: an authorization code, PKCE, a redirect
to a listener on this machine's loopback, a refresh token. That flow, the token manager and the
secret store are `k1drive-oauth`'s. The listener takes a port of its own each time, on `127.0.0.1`
and `::1`, whatever the service; the host the redirect names is the service's.

An account signs in through an `AppRegistration`: a client ID, a client secret where the service
uses one, a tenant where the service has them. What a service needs of it is its `SignInRule`
(`k1drive_cloud::cloud_service`, `CloudService::sign_in_rule`):

| `SignInRule` | Cases | OneDrive | Google Drive |
|---|---|---|---|
| `registration` | `BuiltInOrOwn`, `OwnOnly` | `BuiltInOrOwn`: the program's, or the person's own | `OwnOnly` |
| `client_secret` | `Used`, `NotUsed` | `NotUsed` | `Used` |
| `tenant` | `Used`, `NotUsed` | `Used`: `common`, `consumers`, `organizations` or a tenant's id | `NotUsed` |
| `device_code` | `Used`, `NotUsed` | `Used` | `NotUsed`: its device flow reaches no file the person already has |

| Given by the service | OneDrive's |
|---|---|
| the authorization, token and device-code addresses | `login.microsoftonline.com/<tenant>/oauth2/v2.0/` |
| the redirect's host | `http://localhost`, which a person's own registration lists ([app-registration.md](../app-registration.md)); Entra matches the host, so it never changes |
| the scope for read-only and for read-write | `Files.Read …`, `Files.ReadWrite …` |
| whether a granted scope writes, whether it is read-only | `grants_writes`, `is_read_only` |
| who signed in: `read_drive_id` and `read_identity` on a drive made with the new token | `GET /me/drive`, `GET /me` |

Google Drive's values are in [google-drive.md](google-drive.md) §4.

The client ID and the tenant are in `config.toml`. A client secret goes to the secret store beside the
refresh token, and is never written to `config.toml` or to the log.

**Why a Google Drive account has only the person's own app** (Google's own pages, read 2026-12-15). The
scope that reaches every file, `https://www.googleapis.com/auth/drive`, is restricted, as are
`drive.readonly` and `drive.metadata.readonly`; `drive.file`, which reaches only the files this app
made or was given, is not. An app for everyone with a restricted scope needs Google's verification,
with "an annual security assessment from an independent, third-party assessor". It is not needed "if
you are the only user of your app or if your app is used by only a few users, all of whom are known
personally to you".

### 3.4 The errors

`CloudError` says what the daemon does next. Every implementation maps its answers onto it
(`cloud_drive/answer_error.rs` of each; Google Drive's: [google-drive.md](google-drive.md) §3.3);
the daemon never reads a status. The third column is what the daemon does
(`cloud_steps/cloud_refusal.rs`, `listing/listing_cycle/listing_start.rs`); what follows a refusal,
tries and waits, is `sync_plan_task::step_settlement`'s.

| Case | OneDrive's answer | What the step does |
|---|---|---|
| `SignedOut` | the token cannot be refreshed | settled at once |
| `Throttled { retry_after }` | `429`, `503` | settled at once; the account waits |
| `ItemChanged` | `412` | asks once whether its own earlier request went through (`lost_answers`), else `ItemChanged` |
| `NameTaken` | `409`, `nameAlreadyExists` | asks who holds the name (`name_holders`, §4) |
| `NotFound` | `404` | read as the item or the directory the request named |
| `UploadSessionEnded` | the session's address takes no more | asks whether the content is there |
| `NoSpace` | `507`, `quotaLimitReached` | the quota is read (`CloudSpace`) |
| `Locked`, `Forbidden`, `TooLarge` | `423`, `403`, `413` | settled at once |
| `Refused(detail)` | `400` | settled at once, for good, with the service's message |
| `ChangeFeedExpired` | `410` with either resync code | a full listing |
| `ServerRestored` | none; Nextcloud's data fingerprint is another than when the drive was listed | the cycle fails and says so; nothing is taken over, no copy on disk is freed, and nothing is written there: each write asks the same of the item it finds |
| `Unsupported` | — | the optional operation is left out |
| `Transient(detail)` | the network, a timeout (`408`), a `5xx` but `503`, an answer that cannot be read; for a read also a throttle that kept coming and a token rejected again after its renewal | a write reads once what became of it (`lost_answers`); a read fails, and is tried again |
| `UploadPartNotRead(why)` | none: the part's content could not be read, and the request was given up before its end; the account's reachability is told nothing | the local file's trouble (`ContentNotRead`): a changed file gives the session up, a failed read keeps it |
| `Failed(detail)` | another `4xx`: refused, for certain changing nothing; for a write also a `401` | a write is tried again later; a page cursor kept from a stopped full listing begins a full listing |

An expired download address is no case: the OneDrive implementation asks a new one itself.

A read of content that answers another content than asked is not an error of the service: the
caller compares `ContentRead`'s content with the one it asked for.

## 4. The capabilities

`CloudCapabilities` is what a service declares, as typed cases.

| Capability | Cases | OneDrive | Google Drive | Read by |
|---|---|---|---|---|
| `NameRule`: how names of one directory are told apart | `Unique(NameFold)`: one item per name as `NameFold` folds it; `NotUnique`: any number of items under one name | `Unique(LowerCaseComposed)` | `NotUnique` | the store's folded names; the plan's name contest, conflict copy name, merge of two new items, and the second holder of a name (`cloud_name_holders`) |
| `HashKind` | `QuickXor`, `Md5` | `QuickXor` | `Md5` | `HashLocalContent`'s hasher; the download's check; the download in parts, which needs a hash taken at offsets (QuickXorHash). An implementation gives hashes of its kind only, none of another |
| `UnfinishedUpload` | `HoldsItsName`, `HoldsNothing` | `HoldsItsName` | `HoldsNothing` | `name_holders` on `NameTaken` (`decide_name_holder`): whether the holder may be the empty file of an upload session (this folder's is removed, another's waited for). Taking the step's own earlier upload, and a holder that is another item, are every service's |
| `PushChannelOffer` | `Offered`, `NotOffered` | `Offered`: the notification socket | `NotOffered` | the listing poller (`poll_wait::decide_live_timing`): a cycle every 5 minutes while a channel is up, else every minute; with `NotOffered` no channel is kept |
| `ByteRanges` | `Served` | `Served` | `Served` | nothing decides by it: the mount's read of a file not on disk and the download in parts ask ranges of every service |
| `CaseOnlyRename` | `Direct` | `Direct` | `Direct` | nothing decides by it: a rename that changes only the case is sent as any |
| `upload_part_size` | the size of each part of an upload but the last | 10 MiB | 10 MiB | the upload (`content_upload::Limits`) |

Two differences between the services are no capability of the common code, on purpose:

- **The conditional write.** Every write carries the `WritePrecondition` it was planned from. An
  implementation enforces it in the request where the service can (OneDrive), and by reading the
  item just before the write where it cannot (Google Drive). No decision of the plan differs: it
  plans from versions, and every commit writes only if the rows still hold them
  (`item_store/step_commit.rs`). What differs is a moment in which another client's change can be
  overwritten; it is a limit of that service (§6.3).
- **Documents with no content.** The implementation gives each as a web link, a read-only HTML
  file that opens its page (§6.4); an item that has no page is one the folder cannot show, and the
  plan reads its placement (`FolderVisibility`).

The access mode is not a capability: a read-only account asks for the service's read-only scope at its
sign-in, and at every refresh where the service takes one there (`k1drive_oauth::access_scopes`).
Google does not, so the code alone holds the writes of an account switched to read-only
([F311](../limitations/F311.md)).

## 5. The data model

Names are folded by the store's `NameRule` (`FoldedName::of`): OneDrive's `Unique(LowerCaseComposed)`,
or Google Drive's `NotUnique`, which folds nothing ([google-drive.md](google-drive.md) §6.1).

`DriveId` is the account's identity: the id of its own drive. Its spelling rule is the type's: Graph
varies the case of a personal drive's hexadecimal id, and drops its leading zero now and then in a
shared folder's `driveId` ([shared-folders.md](shared-folders.md) §1.2).

### 5.2 The store's words

The store's columns and keys have neutral names, so that it says what it holds for every service:
`cloud_*` for the cloud version, `cloud_item_tag`, `*_content_tag`, `change_cursor`. A store of a
version before 34 has OneDrive's names; they are renamed in place, in one transaction with the new
number, and nothing is lost (`schema/old_store.rs`).

No column says the hash's kind: a store holds the hashes of its service's one `HashKind`, and a
change of an implementation's kind is a new schema version, as a change of the folded-name rule is
(`folded_name.rs`).

### 5.3 What stays OneDrive's

Inside `k1drive-onedrive`, and nowhere else: QuickXorHash; the eTag and the cTag as `If-Match` (which
tag guards a write is `WritePrecondition::guard`'s, for every service); Graph's error codes; the download address and its cache of 30 minutes; the socket and its
renewal; `fileSize` left out of a session ([F39](../limitations/F39.md)); 10 MiB fragments; the
names OneDrive refuses (`names.rs`), which the plan's input reads through `refuse_name`. The
machine's name in a conflict copy's name is cleaned in the daemon (`local/machine_name.rs`) of
every character a cloud name may not hold.

What only OneDrive uses stays common where a capability says when it applies: the records
of upload sessions opening and to cancel, the empty file a session leaves and `NameHolders`
(`UnfinishedUpload::HoldsItsName`), the items an upload left with the wrong content, and this
folder's own upload content (every service answers an upload with a hash).

### 5.4 What keeps its spelling

Stored and published words keep their spelling, under neutral names in the code: the marks on
disk (`user.k1drive.ctag`, `.item-id`, `.drive`), `config.toml`'s `source = "onedrive"`, and the
bus words of §9.

## 6. The two services on the interface

| Operation | OneDrive | Google Drive |
|---|---|---|
| `read_changes` | delta | `changes.list`; a full listing walks the files after `getStartPageToken` |
| `read_content` | download URL, `Range` | `alt=media`, `Range` |
| a precondition | `If-Match` | read just before (§6.3) |
| a new item | `conflictBehavior: fail` | made with an id asked for first (`generateIds`), §6.3 |
| `open_upload` | upload session | resumable session |

### 6.2 Google Drive: two items under one name

Google Drive has items of one name in one folder; a folder here cannot. The second is shown under
a duplicate number, `Report (2).docx`, given in the store when a listing ends and kept while its
directory and its name in Drive stay: [google-drive.md](google-drive.md) §6.

### 6.3 Google Drive: a change made meanwhile

Google Drive documents no conditional write. `GoogleDrive` reads the item just before each write
that has a precondition, and a new item of one request is made with an id asked for first, so a
lost answer is settled by reading that id: [google-drive.md](google-drive.md) §3.2,
[F306](../limitations/F306.md).

### 6.4 Documents with no content

An item the service holds with no bytes of its own is shown as a web link: a read-only HTML file
that opens its page, named the item's name and an extension of its kind. The file, its content and
what a local action does are one for every service ([google-drive.md](google-drive.md) §5.1,
§5.3); `k1drive_cloud::web_link` makes its bytes, its content (their size and their hash, by the
drive's own `HashKind`) and its reads. Each implementation decides which of its items are web
links and gives their states with `web_link_extension`. The store puts the extension on the name
a row shows, and the step of a move takes it off the name it sends (`to_stored_name` in
`cloud_steps`), so an implementation stores and answers the service's own names alone. Every name
the plan makes for a web link has the extension whole: a duplicate number, a conflict copy's mark
(`Notes-pc.onenote.html`) and the temporary name of an exchange of names
(`.k1drive-swap-7.onenote.html`) come back from the service as they were sent.

| Service | Items | Extension | Page |
|---|---|---|---|
| Google Drive | every item that is no folder and has no `md5Checksum` | `.gdoc.html`, `.gsheet.html`, … ([google-drive.md](google-drive.md) §5) | `webViewLink` |
| OneDrive | a OneNote notebook, the account's or one in a folder shared with it | `.onenote.html` | `webUrl` |

#### 6.4.1 OneDrive: a OneNote notebook

**What Graph gives** (measured on a personal account, 2026-12-18, a notebook made in OneNote for
the web): the notebook is one item with both a `package` facet of type `oneNote` and a `folder`
facet with its `childCount`, an `eTag`, no `cTag`, a `size` that is the sum of what is in it, and
a `webUrl` of the form `https://onedrive.live.com/personal/<cid>/_layouts/15/doc.aspx?resid=…&cid=…`,
which opens it in OneNote for the web. What is in it are ordinary items with no mark of the
notebook: `Open Notebook.onetoc2` (`application/octet-stream`), a section `.one` for each section
(`application/msonenote`), a folder for each section group and `OneNote_RecycleBin`, each file with
`hashes: {}`. The delta lists the notebook and then what is in it, by `parentReference.id`.

**One item, a file.** `OneDrive` gives a notebook under its own Graph id as a web link
(`cloud_drive/web_link.rs`): a file of the notebook's name, parent, `eTag` and time, with
`web_link_extension` `.onenote.html`, whose content is the HTML of its `webUrl`. A notebook without
a `webUrl` is a file the folder cannot show (`Skipped(Unsupported)`), and a package of another type
a directory the folder cannot show. A notebook in a folder shared with the account is the same file
there ([shared-folders.md](shared-folders.md) §3.3); a shortcut to a notebook is skipped as one to
any file. `read_content` and `read_content_range` read the item and make the bytes; a move, a
removal, a read of its state and of its page are those of any item. Nothing is uploaded into it: the
mount opens no web link for writing, and no made file takes its binding over, so that a file saved
at its name after it was removed here is a new item beside the removal. Microsoft says only OneNote
writes a notebook (MS-FSSHTTP).

**What is in it is the file's inside.** Graph lists the sections with the notebook as their parent
and no mark of it, in any order, so the store keeps their rows below the notebook's: the cloud may
have items below a file, the folder and what the two sides agreed on may not (the triggers of
`schema.rs`). By one rule, whatever the service: **the folder never shows what the cloud has below
a file, no step is made of it, and it goes with the file.** So it is not shown
(`decide_folder_visibility`); Can't Be Shown neither lists nor counts it; a removal sent of the
file takes it (`confirm_removal_below`); and a directory removed here is not asked of it, the file
standing for it (`leave_out_inside_of_files`, one function for the plan, the step, its commit and
the mount's `rmdir`). An item the folder showed that the cloud then moved there is asked of as
any: it is one the cloud took from its place.

**The kind a listing says.** A row of an item the folder has nothing of takes the kind listed: a
parent named before it was listed is a directory's row by a guess, and a section may come before
its notebook. An item the folder shows, or that something was agreed on of or in, keeps its kind.
When such a directory is listed as a notebook, its row becomes one the folder cannot show
(`fit_to_kind_of_row`): the plan takes it off the folder, and the next listing that names it makes
it the file. A refusal of it would leave it unseen by each full listing, and ask for the next
without end.

**The name.** The notebook has the name `Notes` in OneDrive, where names are unique, and
`Notes.onenote.html` here. A directory or file made here at `Notes` is refused (`EEXIST`,
[F304](../limitations/F304.md)) while OneDrive has the notebook at it, also when it was renamed here
and the rename is not sent yet: the mount asks the web links of the directory by their own names
(`list_web_links_by_name_in_cloud`). A `Notes` made before a listing brought the notebook gets
OneDrive's `409` and steps aside once, as beside any item.

A file `Notes.onenote.html` beside it in OneDrive, which Graph allows, makes the notebook the second
holder: it is shown numbered, `Notes (2).onenote.html`, and the file keeps its name
([google-drive.md](google-drive.md) §6.2). The number is chosen from the notebook's own name, whose
case may differ from the file's. A notebook holds its numbered name by the number alone: an item
that comes under it as its own name takes it, and the notebook is given the next number of its own
name, `Notes (3).onenote.html`. A move of a numbered notebook that sends no name keeps its own name
in OneDrive; when that name is taken where it goes, the holder is looked for under it.

**What a person sees.** One read-only file that opens the notebook. Renamed, moved or deleted, the
notebook is: deleted, it goes to the recycle bin with everything in it. It has no thumbnail, and
the menu does not show Version History… for it. An `rm -r` of a directory that holds it removes
the directory in OneDrive, the notebook with it. A notebook not shown yet, or one the folder
cannot show, keeps the directory as any such item does ([F299](../limitations/F299.md)).

**A store of version 35 or before** has a notebook as a directory placed `skipped:onenote`, with
its inside below. The change to 36 keeps the rows and has the notebook as an item the folder cannot
show (`skipped:unsupported`). The full listing it asks every OneDrive store for
([shared-folders.md](shared-folders.md) §3.3) makes its row the file; so a directory that holds it
is not removed in OneDrive before the folder showed it.

## 7. Dispatch: a trait for the drive, an enum for the service

- **`CloudDrive` is a trait**, held as `Arc<dyn CloudDrive>`. A dynamic call costs nothing next to a
  request over the network. The daemon's other seams are traits too (`ContentSource`, `TokenSource`,
  `SecretStore`).
- **`CloudService` is an enum** (`k1drive-cloud`'s `cloud_service`): the services built into the
  program, `OneDrive` and `GoogleDrive`. It is what `config.toml` names. It is beside `CloudError`, so
  that a sentence can be keyed by both ([google-drive.md](google-drive.md) §7.7). A closed set, so
  every place that must answer a new service is a `match` the compiler names.
- **The dispatch** is `k1drived`'s `cloud_service`, the one place each service's crate is named:
  `connect` ties an account's tokens to its service, and the `DriveConnection` it answers holds the
  service's client (`ServiceClient`), the account's transfer pool and its reachability, and opens the
  account's `CloudDrive`s from them: its own drive for the folder (`open`), a drive of the account by
  its id (`open_drive`, OneDrive's alone; every drive of one connection shares that pool and
  reachability, so a `429` from one holds them all, [account-drives.md](account-drives.md) §2.2), and
  alone for the account's own questions, where a throttle is answered at once and not waited out
  (`open_alone`). Each service's sign-in values are dispatched there too (`access_scopes`,
  `oauth_endpoints`, `redirect_host`).

## 8. Accounts

### 8.1 The service of an account

- **`config.toml`**: `service` in the account's section, in every account. The files of 0.2.x and
  0.3.x have none: the start gives their accounts `onedrive` once, before the file is read
  ([accounts.md](accounts.md) §4.1). `[accounts.root]`'s `source` is what the folder shows, the same
  word; a folder whose source is not its account's service is never brought up, as a folder of a
  source the program does not know is not.
- **The bus**: `Account.Service` says the account's service (`onedrive`, `google-drive`), and
  `Folder.Source` its folder's; every client names an account by it ([google-drive.md](google-drive.md)
  §7.4, §7.5).
- **Adding an account**: `Accounts.SignIn(client_id, tenant, mode)` and `Account.SetAppRegistration`
  have Microsoft's shape: no service, no client secret. A service whose `SignInRule` (§3.3) takes a
  secret has its way in beside them: `Accounts.SignInToService(service, client_id, client_secret,
  mode)` and `Account.SetAppRegistrationWithSecret`; where `device_code` is `NotUsed`, the
  `…WithDeviceCode` methods answer that the service has none.

### 8.2 An account with more than one drive

`CloudDrive` is one drive, not one account, and an item's reference carries its drive. So an
account whose folder shows folders of other people's drives has one sign-in, one token manager, one
transfer pool and one reachability, and a `CloudDrive` per drive. Its identity is its own drive.

Graph's client asks a drive by its id (`drives/{id}`) as it asks the own one (`me/drive`); the daemon
sends every request about an item to the drive of its binding (`CloudDrives`), the own drive among
them; and an organization's account can be given the consent to reach every file the person can open
(`Files.Read.All`) ([account-drives.md](account-drives.md)). Each account has one folder and one store.
A folder shared with the account is shown in them, at its shortcut's place, its rows bound in the
owner's drive ([shared-folders.md](shared-folders.md)). SharePoint libraries (#70) and Google's shared
drives (#453) are not synced.

## 9. What a person sees

Every client says the account's service and its company: the sentences (`k1drive-text`, `{service}`),
the window, `k1drivectl`, the Dolphin plugin ([google-drive.md](google-drive.md) §7.7). One for every
service are:

- **The product**: K1Drive, `k1drived`, `k1drivectl`, the bus names `io.github.kartas39.K1Drive.*`, the
  unit, the packages.
- **The words on the bus**, which keep OneDrive's spelling: the key for an account of any service.
  `Transfers`' end reason `changed-in-onedrive`; `ActivityLog`'s `name-taken-in-onedrive`; the reason
  `parent-not-in-onedrive` (`k1drive-reason`); `Account.QuotaState`'s words are Graph's, with
  `unlimited` beside them.
- **Microsoft's shape on the bus**, for a OneDrive account alone: `Accounts.SignIn` and
  `…WithDeviceCode` (client ID, tenant), `Account.SetAppRegistration…` and its properties,
  `TokenExport` (a Graph token). Google Drive has members of its own beside them (§8.1).

## 10. Tests

- **The implementation against wiremock.** `k1drive-onedrive` has the Graph client's tests,
  and its own of what it decides: the `CloudError` of each answer (`answer_error`, a table),
  the guard of each precondition (`write_guard`), the state it makes of an answer (`item_state`),
  and its operations over a mock server (`cloud_drive/tests.rs`): the request each sends and what
  it makes of the answer.
- **The common part over the real implementation.** The daemon's tests and the VM suite reach the
  fake OneDrive (`FakeGraph`: a wiremock server, the drive's items in memory) through the real
  `OneDrive`, and the fake Google Drive through the real `GoogleDrive`: a step, a listing and a
  download run the code a person runs. There is no `CloudDrive` in memory
  ([google-drive.md](google-drive.md) §9.1).
- **Each case of a capability that a decision reads has a test**, pure: `UnfinishedUpload::HoldsNothing`
  in `name_holders`, `PushChannelOffer::NotOffered` in `poll_wait`, `NameRule::NotUnique` in the plan's
  item relations.
- **The migration**: a store of an earlier version with rows, pins, activity, conflicts and step memory
  keeps all of it, and its schema is a new store's (`schema/old_store/tests.rs`).
