# Google Drive

K1Drive syncs a Google Drive account as it syncs OneDrive: a folder whose files are downloaded
when they are opened, pins, and two-way sync. Google Drive is the second implementation of
the interface of [cloud-services.md](cloud-services.md): `CloudDrive` and `CloudService`. This
document is the implementation, the cases of the interface that are Google's, and what is Google's in
the store, the sign-in, the bus, the window and `k1drivectl`.

Google's own pages are the source (read 2026-12-15): the Drive API v3 reference (`files`,
`changes`, `generateIds`), its guides to uploads, changes and errors, and the OAuth 2.0 pages for
installed apps and devices. What they do not state was measured on a test account (§10), never
assumed.

## 1. What a person sees

- **Add Google Drive…** in the window, `k1drivectl account add --service google-drive`: with
  the person's own app registration (what Google's console calls an OAuth client: its client ID
  and secret, [google-app-registration.md]), and the mode, read-only or read-write, as for
  OneDrive.
- A folder of **My Drive**: online-only files, pins, two-way sync, conflicts, thumbnails, Issues,
  as for OneDrive. Shared drives and "Shared with me" are not in it (§8).
- **Google Docs, Sheets, Slides** and every other Google item that has no bytes are shown as a
  small read-only file, `Budget.gsheet.html`, which opens the item's page in the browser (§5).
- **Two items of one name in one Drive folder** are both shown; the second as `Report (2).docx`
  (§6).
- A change made elsewhere comes within a minute: no push channel of Google's reaches a computer
  at home (§3).
- What went wrong is said in the account's service's own words: Google's limits and causes for a
  Google Drive account, Microsoft's for OneDrive; and "Open in Google Drive" (§7.7).
- Dolphin's "Version History…" is not offered for a Google Drive file (§3).

[google-app-registration.md]: ../google-app-registration.md

## 2. The components

```mermaid
flowchart TB
    daemon["k1drived<br/>CloudService::GoogleDrive"]
    google["k1drive-google-drive<br/>GoogleDrive: CloudDrive<br/>Drive API v3, web links, MD5"]
    onedrive["k1drive-onedrive"]
    cloud["k1drive-cloud<br/>interface, capabilities"]
    oauth["k1drive-oauth<br/>sign-in, client secret"]
    tree["k1drive-tree<br/>store, plan"]
    proxy["k1drive-proxy"]
    daemon --> google
    daemon --> onedrive
    daemon --> tree
    google --> cloud
    google --> oauth
    google --> proxy
    tree --> cloud
```

| Crate | What of it is Google Drive's |
|---|---|
| `k1drive-google-drive` | the implementation (§2.1) |
| `k1drive-cloud` | `CloudService::GoogleDrive`; its capabilities (§3.4); `QuotaState::Unlimited` (§3.5); `CloudItemState::web_link_extension` (§5), OneNote's too; `CloudDrive::request_item_id` and the id a new item is made with (§3.2) |
| `k1drive-oauth` | a client secret in the code exchange and the refresh; the service's own parameters of the authorization address (§4) |
| `k1drive-tree` | the columns of §7.1; names compared by the store's `NameRule` (§6.1); the duplicate number (§6.2); the shown name of a web link (§5.2) |
| `k1drived` | `CloudService::GoogleDrive` in the dispatch; the sign-in by `SignInRule` (§4); the client secret in the secret store; the mount's refusals for a web link (§5.3); the steps' requested ids; the bus members of §7.4 |
| `k1drive-text` | the sentences of a cloud's answers that Google means otherwise (§7.7) |
| `k1drive-window`, `k1drivectl`, `dolphin/` | adding a Google Drive account; the sentences of the account's service (§7.5–§7.7) |
| `tests/write-account` | the guarded harness for a Google test account ([developing.md](../developing.md), "Google Drive's test account") |

### 2.1 `k1drive-google-drive`

The crate's name says the service, as `k1drive-onedrive` does. Its parts, each a type and its
module:

| Part | Owns | Answers for |
|---|---|---|
| `GoogleDrive` (`cloud_drive`) | nothing of the folder; the walk of My Drive under way (§3.1) | `CloudDrive` over Drive v3; the read before a guarded write (`read_before_write`, §3.2) |
| `DriveApiClient` (`drive_api`) | the account's tokens, `HttpClient`, pool and reachability | a request and its answer: addresses, fields, paging, retries |
| `cloud_drive/answer_error` | none | the `CloudError` of each answer (§3.3), a table |
| `cloud_drive/item_state` | none | the `CloudItemState` of a `files` resource: kind, content, tags, placement, web link |
| `FeedCursor`, `WalkMemory` (`cloud_drive/my_drive_walk`) | the folders of My Drive found, the page token of the batch being read | where a listing stands, and the batches of a full listing of My Drive (§3.1) |
| `cloud_drive/web_link` | none | which item is a web link and its extension (§5); its bytes are `k1drive_cloud::web_link`'s |
| `Md5Hasher` (`md5_hasher`) | the digest under way | the hash of a content as Google gives it |
| `sign_in` | none | Google's addresses, scopes, redirect host and authorization parameters (§4) |

MD5 comes from the RustCrypto crate `md-5` (MIT or Apache-2.0).

**Drive v3 over `reqwest`, not `google-drive3`.** The generated client of `google-apis-rs` was
weighed and not taken. It brings its own `hyper` client, outside `k1drive-proxy`, so the
account's proxy (#209), the pool and the reachability would not reach its requests. Its upload
is one call that runs the whole loop of parts inside it: the session cannot be kept across a
restart, read for its progress, nor the item read before the last part (§3.2); nor are its
downloads ranges the mount asks (`Range`). And it would stand for only part of `drive_api`: the
token renewal, the waits of the rate limits, the paging and the answers' errors stay ours.

## 3. `CloudDrive` on Drive v3

| Operation | Request | Notes |
|---|---|---|
| `read_identity` | `GET about?fields=user` | display name and email |
| `read_drive_id` | `GET files/root?fields=id` | the id of My Drive's root folder: the account's identity |
| `read_quota` | `GET about?fields=storageQuota` | §3.5 |
| `read_changes` | `changes.list` from the cursor; a full listing is §3.1 | §3.1 |
| `read_item` | `GET files/{id}` | a trashed item is `NotFound` |
| `read_child` | `files.list`, `q` by parent and name | several: the one made first; read only for the lost answer of an upload whose session is gone (§3.2) |
| `read_content` | `GET files/{id}` (metadata), then `alt=media` with `Range` | a web link: its bytes, made here (§5) |
| `read_content_range` | `alt=media` with `Range` | a web link's range: from its bytes, after the refusal of a download |
| `make_directory` | `files.create`, folder MIME type, the requested id | |
| `send_empty_file` | `POST` or `PATCH upload/drive/v3/files[/{id}]?uploadType=multipart`, the metadata and no bytes | a new file with the requested id; an existing file: precondition read first; a new one is so given an MD5 as every file with bytes (§5) |
| `open_upload` | `POST` or `PATCH upload/drive/v3/files[/{id}]?uploadType=resumable` | the session's address is a credential, never logged |
| `send_upload_part` | `PUT` to the session, `Content-Range` and `Content-Length`, the part streamed from the file and sent once | `308` with `Range`: `More`; `200`/`201`: `Done` |
| `read_upload_progress` | empty `PUT`, `Content-Range: bytes */<size>` | `308` with or without `Range`: `More`; `200`/`201` once the last part went in: `Done` with the file |
| `cancel_upload` | no request | Google documents no cancel; a session holds nothing (§3.4) and ends after a week |
| `move_item` | `PATCH files/{id}`, `addParents`, `removeParents`, `name`, `modifiedTime` | precondition read first |
| `remove_item` | `PATCH files/{id}` `{"trashed": true}` | precondition read first; into Drive's trash, as OneDrive's recycle bin |
| `remove_directory` | the same, unguarded | the folder and all below it go to the trash |
| `read_thumbnail` | `thumbnailLink` of `files/{id}`, fetched with the token | its size is the `=s<pixels>` at its end (§10) |
| `list_revisions`, `restore_revision` | `Unsupported` | Drive v3 lists the revisions and has no restore: one would be a download and an upload (#454). The menu does not offer the entry, rather than a dialog whose Restore does nothing |
| `read_web_page`, `read_root_web_page` | `webViewLink` of the item, of `root` | |
| `open_push_channel` | `Unsupported` | no channel of Google's reaches a computer at home: below |
| `request_item_id` | `files.generateIds` | ids asked for in tens, handed out one at a time |

Every write is one item's own: no write names a path.

**No push channel.** Google tells changes as they happen in two ways, and neither serves here.
`changes.watch` calls a public HTTPS address, which a computer at home is not. The Workspace Events
API sends Drive's events to a Cloud Pub/Sub topic, whose subscription is read by pull with no
address ([Drive events](https://developers.google.com/workspace/drive/api/guides/events-overview)),
but: it needs a Cloud project with billing enabled of the person's own
([prerequisites](https://developers.google.com/workspace/events/guides/create-subscription));
`includeDescendants` "cannot be set on the root folder of My Drive", so no subscription takes the
drive whole; and Drive as a target is a Developer Preview, whose
[terms](https://developers.google.com/workspace/preview) let no one outside one's own domain use
an app built on it before it is generally available. The poller asks every minute (F309).

### 3.1 The change feed and the full listing

**Changes.** `changes.list` with `restrictToMyDrive=true`, `includeRemoved=true`, `spaces=drive`,
1000 a page. A change with `removed` is `Removed`; one whose file is trashed is `Removed` too, and
coming back from the trash is `Present` again. `nextPageToken` is `NextPage`, `newStartPageToken`
is `UpToDate`. Google says entries are "in chronological order" and the page token "doesn't
expire". A child may come before its parent; the store writes a page in any order
(`cloud_versions`: a parent's row is made at its first mention).

**A full listing** (`ChangeFeedFrom::Beginning`) is a walk of My Drive (`GoogleDrive::begin_walk`,
`go_on_walk`; `my_drive_walk`):

1. `changes.getStartPageToken`: where the changes after the walk start.
2. `files/root`: the root, `CloudChange::Root`.
3. Every folder the account sees (`files.list`, folder MIME type, not trashed): those whose chain
   of parents reaches the root are My Drive's, and are given as `Present`; the others are shared
   with the account and not shown (§8).
4. The children of My Drive's folders, 50 folders a request (`'a' in parents or 'b' in
   parents …`), 1000 a page. Google answers such a query with nothing at times, though the
   folders hold files ([issue 149522397](https://issuetracker.google.com/issues/149522397);
   rclone works around it the same way, its `fast_list_bug_fix`). Believed, the sweep would take
   those files for gone: the plan would remove their copies here and their pins, and send a file
   changed here again as a new item beside the old one. So a first page of a batch of more than
   one folder with no file and no next page is not believed, and that batch's folders are read
   one by one, up to its last; a batch of folders that hold only folders pays the same, a request
   a folder.
5. `NextPage` with the token of step 1. The full listing then reads the changes made during the
   walk before it takes what it did not see (`FullListingSweeps` comes at an `UpToDate` of a full
   listing), so an item moved during the walk into a folder already walked is not taken for gone.
   `UpToDate` comes at the end of those changes, from `newStartPageToken`.

A walk is not one query of every file: such a query also lists what others share with the account,
which can be many times My Drive. It costs a request per 1000 folders, and per batch of folders or
1000 items after. Google takes 200 folders in one `q` (measured, §10); 50 is rclone's number, and
the larger the batch, the more a batch answered with nothing costs. The cursor says whether it is
the walk's or the feed's. The walk's names the step, the token of step 1, the last batch of
folders finished, and, while a batch is read one by one, its last folder; it keeps no
`files.list` page token: Google says such a token "is typically
valid for several hours", and a stopped walk may resume the next day. After a restart the walk
lists the folders again (step 3), then goes on from the start of the unfinished batch; what it
gives again is the same version, written again.

**A folder that comes back** from the trash, or into My Drive from outside it, comes as `Present`;
its `Removed` had taken everything below it (`cloud_versions`). The feed names the children of a
folder back from the trash with it (§10), so `GoogleDrive` lists nothing below a folder a page of
changes gives. Listing it would cost a walk at every change of a child, for a folder is in the feed
then too. Whether the feed names the children of a folder moved into My Drive is not measured.

### 3.2 Writes, and what the item must still be

Google documents no conditional write (cloud-services.md §6.3). `read_before_write` reads the
item just before each write that has a precondition, and answers `ItemChanged` when the item is
not what the precondition says. `meets_precondition` is that same comparison, which a lost answer
reads too:

- **`WriteKind::Item`** (a move, a removal): the `ItemTag`, which `GoogleDrive` makes of what such
  a write must still find: the name, the parent, `trashed` and `headRevisionId`. Not `version`:
  Google says it "reflects every change made to the file on the server, even those not visible to
  the user", and a rise the feed never brings would leave the row's tag stale for good, every move
  or removal of the item then answered `ItemChanged`.
- **`WriteKind::Content`**: the `ContentTag`, which is `headRevisionId`, of the cloud version, else
  of the synced version, else the `ItemTag`. A rename in Drive does not hold such an upload back,
  as OneDrive's content tag does not.

An upload into an existing file reads the item when its session opens, and again before its last
part: Google takes the content only at the last part, so the moment the precondition is not held
is from that read to that part, not the whole upload. A change made by another client in that
moment is overwritten; Google keeps it as a revision of the file (F306). The second read
is by the target each part is given (`CloudDrive::send_upload_part`), which the step makes of its
row as for the opening: `GoogleDrive` keeps nothing of an upload, and a session the daemon goes on
with after a restart is read again before its last part as well.

**A new item of one request is made with an id asked for first.** `CloudDrive::request_item_id`
answers an id where the service takes one (Google), and `None` without a request where it does
not (OneDrive). A new directory (`make_directory`) and an empty file sent in one request
(`UploadTarget::NewFile`) ask for it before their request is on record, which keeps it
(`request_records.requested_item_id`), and are made with it. A lost answer is then read by that
id: there, as asked, it went through; not there, it did not. So a lost answer never takes another
item of the same name for the step's own, which under `NameRule::NotUnique` it could. Google
documents the retry: with the same pre-generated id it answers `409 Conflict` and makes no second
file (the uploads guide); `GoogleDrive` then reads the item by that id and answers as the create
would have. The id is kept across a restart. One was still taken after 50 s;
whether a generated id ever expires is not measured (§10).

An upload through a session asks for no id. Google makes its file at the last part, and the lost
answer of that part is read from the session the step memory keeps (`read_upload_progress`): the
session says what it made, and the step takes that as the last part's answer, with the hash of the
whole file. Only a session that is gone is followed by the name, and only a
file of the hash sent, bound to no row, is taken for the step's own: under `NotUnique` that may be
another item of the same bytes, which is then the one shown here, and nothing is lost.

### 3.3 Answers

`answer_error` maps an answer by its status and Google's `reason` to the `CloudError` the daemon
decides by. What a person reads of it is in §7.7:

| Google's answer | `CloudError` |
|---|---|
| `401` after the token's renewal | `Transient`, as OneDrive's; a token that cannot be renewed is `SignedOut`, the token layer's |
| `403 userRateLimitExceeded`, `403 rateLimitExceeded`, `429`, `503` | `Throttled`, with `Retry-After` where given |
| `403 dailyLimitExceeded`: the person's own Google project reached its daily quota | `Throttled` |
| `403 storageQuotaExceeded`, `403 quotaExceeded` | `NoSpace` |
| `403 accessNotConfigured`: the Drive API is not enabled in the project of the app registration | `Failed`, with the step that enables it |
| `403 insufficientFilePermissions`, another `403` | `Forbidden` |
| `404` from an item | `NotFound` |
| `404` from a session's address | `UploadSessionEnded` ("the upload session has expired") |
| `409` to a create with a requested id | none: the create went through (§3.2) |
| `400` from `changes.list` with a kept token | `ChangeFeedExpired` (measured, §10) |
| another `400` | `Refused`, with Google's message |
| another `4xx` | `Failed` |
| `408`, another `5xx`, the network, a timeout, an answer that cannot be read | `Transient` |

No answer is `NameTaken`: Google refuses no name taken ("This isn't necessarily unique within a
folder", the `files` reference). What that means for a name contest is §6.3.

### 3.4 The capabilities

| Capability | Google Drive | Read by |
|---|---|---|
| `NameRule` | `NotUnique` | §6 |
| `HashKind` | `Md5`: `md5Checksum`, documented for every file with binary content. It has no hash at offsets, so a large file comes in one stream, not in parts | `HashLocalContent`, the download's check |
| `UnfinishedUpload` | `HoldsNothing`: an open session holds no name (§10) | `name_holders` |
| `PushChannelOffer` | `NotOffered` | the poller: a cycle every minute |
| `ByteRanges` | `Served` | nothing decides by it |
| `CaseOnlyRename` | `Direct` | nothing decides by it |
| `upload_part_size` | 10 MiB: a multiple of 256 KiB, as Google asks | the uploads |

`sha256Checksum` is "if available", so it is not relied on.

`refuse_name` refuses only a name that is not UTF-8: Google documents no name it refuses. A Drive
name with `/` cannot be a directory entry, and the listing's own rule does not place it
(`SkipReason::Unsupported`, F310).

### 3.5 How full the drive is

Google gives `limit` and `usage`, and no state and no free space of its own. The daemon decides a
full cloud by what is left or by the state (`decide_is_full`), so with neither it would never
hold uploads for a full Google Drive, nor lift the hold `NoSpace` set.

- `remaining` is `limit − usage`, made by `GoogleDrive`: `Quota` (`drive_account.rs`) holds the
  service's own figure where it gives one, and for a service that gives only the limit and the
  usage, the limit less the usage, made by its implementation.
- A drive with no limit ("will not be present if the user has unlimited storage") is
  `QuotaState::Unlimited`, with `used` and no total: it is never full, the bus says `unlimited`
  in `Account.QuotaState`, and the window shows the space used with no bar.

## 4. Sign-in

`SignInRule` (cloud-services.md §3.3) of each service:

| | OneDrive | Google Drive |
|---|---|---|
| `registration` | `BuiltInOrOwn` | `OwnOnly`: the person's own app registration, an OAuth client of type "Desktop app"; the docs make it in Personal mode, and the code takes any client |
| `client_secret` | `NotUsed` | `Used` |
| `tenant` | `Used` | `NotUsed` |
| `device_code` | `Used` | `NotUsed`: Google's device flow takes only `drive.file` and `drive.appdata` |

Google's values (`k1drive-google-drive`'s `sign_in`):

- **Addresses**: `https://accounts.google.com/o/oauth2/v2/auth`,
  `https://oauth2.googleapis.com/token`.
- **Redirect**: `http://127.0.0.1:<port>`, the form Google recommends for Linux desktop apps; the
  listener is `k1drive-oauth`'s, as for OneDrive. A Desktop app client takes a loopback address
  with any port, none registered (measured, §10).
- **Scopes**: read-only `https://www.googleapis.com/auth/drive.readonly`, read-write
  `https://www.googleapis.com/auth/drive`. A granted scope writes when it holds `…/auth/drive`; it
  is read-only when each scope it holds ends in `.readonly`.
- **Authorization parameters**: `prompt=select_account` for a new account, and `login_hint` for
  an account's own sign-in. Google's page for desktop apps lists `login_hint` and says "refresh
  tokens are always returned for installed applications"; `prompt` and `access_type=offline` are
  from its page for web-server apps, the same endpoint. The sign-in measured gave a refresh token
  without `access_type=offline` and `prompt=consent` (§10), so neither is sent. The `prompt`
  values are each service's own, in its `sign_in` (`select_account`, and Microsoft's `login`).
- **The client secret** goes with the code exchange and every refresh. Google lists it as optional
  for a desktop client, but a refresh without it is refused ("client_secret is missing", §10): it
  is `Used`.

**Where the secret is kept.** In the secret store, beside the refresh token:
`SecretId::AccountClientSecret(id)`, kept by `AccountSecrets` in either store `config.toml`'s
`secret_store` chooses. In `SecretServiceStore` it is an item `application=k1drive`,
`kind=account-client-secret`, `account=<id>`; in `SecretFileStore` a file of its own, as the refresh
token is. Never in `config.toml`, a property, a signal, the journal or a refusal: it comes in as an
argument of a method (§7.4) and goes to the secret store. `config.toml` keeps the client ID
(`client_id`). Removing the account deletes both secrets; an account gone from `config.toml` has
both deleted at the next start (accounts.md §4.4); a sign-in that fails after storing them takes
both back. A change of `secret_store` (`Accounts.SetSecretStore`) moves no secret (accounts.md §9):
it deletes both with the token and signs the account out, and the person gives the secret again,
with the app registration, at the sign-in that follows; a sign-in that finds no secret says so.

**Signing in again** (`BeginSignIn`) and the switch to read-write take the client ID from
`config.toml` and the secret from the secret store. **Who signed in** (accounts.md §6.2) is asked
as for OneDrive: `read_drive_id` (the root folder's id) and `read_identity` (the email) on a drive
opened alone on the new token. The refusals say "Google account" where they say "Microsoft account".

**The access mode.** Read-write needs a grant of `…/auth/drive` for the account's own drive, by a
sign-in pinned with `login_hint`, as a OneDrive account's does. Google documents no `scope` in a
refresh, and one that asks for `drive.readonly` is refused (`invalid_scope`, §10), so a refresh names
no scope and a read-write account switched to read-only keeps a token that can write (F311): what
holds its writes is the code, the hold `FolderReadOnly` and the read-only mount, not Google. A new
sign-in for the read-only scope at every switch would narrow it, and would cost the person a sign-in
for a limit only a defect in the code would reach.

**The person's steps** are a page of the docs,
[google-app-registration.md](../google-app-registration.md), made like
[app-registration.md](../app-registration.md), for Google Cloud's Personal mode alone: under the
Google account that is synced, Personal mode, which makes its own project (`personal-mode-app`), or
takes a Personal mode project the account has already, and a client of type "Desktop app", whose
secret is kept at once, as Google shows it only then; the Google Drive API enabled in that project,
which Personal mode does not do (measured: a project made beforehand another way is not one Personal
mode makes its client in; Google: "existing External or Internal projects cannot be switched to
Personal"); its ID and secret into K1Drive. Each step links the console's screen. In Personal mode
only the account that made the project signs in with its clients; the person sets up no consent
screen, and Google asks for no verification and no publishing, so its refresh tokens do not expire
after 7 days as a "Testing" app's do. Another account makes its own client the same way. The page
names in plain words the errors Google shows, with the step that mends each: `invalid_client` (a
wrong client ID or secret, or a disabled secret), `client_user_mismatch` (another account than the
client's), `admin_policy_enforced` (a Workspace administrator's block), `deleted_client` (deleted by
hand, or by Google when unused; restorable for 30 days), and the Drive API not enabled
(`accessNotConfigured`). External clients and **Publish app** are not in the docs. There is no
client of K1Drive's own, which Google would have to verify (#396).

## 5. Documents as web links

Each Google Doc, Sheet and Slide is shown as a file that opens its page (`webViewLink`), and so is
every Google item without bytes but a folder: Forms, Drawings, My Maps, Sites, Apps Script,
shortcuts, whose page is their target's, and the rest.

The file, its content and what a local action does are the same for OneDrive's OneNote notebooks,
whose web link is made by the same code (`k1drive_cloud::web_link`): cloud-services.md §6.4.

**What is a web link**, by one rule: an item that is no folder and has no `md5Checksum`. Google
gives that checksum for "files with binary content" and only for them, so the rule needs no list
of Google's types and takes the types Google adds; measured so (§10).

### 5.1 The file

**An HTML file.** Dolphin and Nautilus both open `text/html` with the default browser, with no
setting and nothing installed. A `.desktop` file of `Type=Link` opens in Dolphin, but GLib, which
Nautilus opens files through, launches only `Type=Application` entries; a `.url` file needs a
handler of its own. The HTML file was seen to open from both, the `.desktop` one not from Nautilus.
The file holds a redirect and the address, and nothing that changes with the item's name, so a
rename downloads nothing again:

```html
<!DOCTYPE html>
<meta charset="utf-8">
<meta http-equiv="refresh" content="0; url=https://docs.google.com/spreadsheets/d/…/edit">
<a href="https://docs.google.com/spreadsheets/d/…/edit">https://docs.google.com/spreadsheets/d/…/edit</a>
```

Its content as the listing gives it: the size and the MD5 of those bytes, which `GoogleDrive` makes
of `webViewLink`; the time of the item; no content tag; the MIME type `text/html`, so no thumbnail
is asked. That MD5 is not Google's: a web link's `ContentHash` is the hash of the bytes the
implementation makes. A download is the same bytes, made again of
`webViewLink` read afresh; another address is another content, which the download answers
(mount.md §5.5).

**Its name** is the item's name and an extension of its kind, in the form Google's Drive for
desktop gives Docs, Sheets and Slides (`.gdoc`, `.gsheet`, `.gslides`), then `.html`. The kind
comes from the MIME type `application/vnd.google-apps.<kind>`: `.gdoc.html`, `.gsheet.html`,
`.gslides.html`, `.gform.html`, `.gdraw.html`, `.gmap.html`, `.gsite.html`, `.gscript.html`,
`.gjam.html`, `.gvid.html`; `.glink.html` for a shortcut and every other type. So `Budget` in
Drive is `Budget.gsheet.html` here. A plain `.html` would hide the kind and look like a page saved
from the web.

### 5.2 The web link in the interface and the store

- `CloudItemState::web_link_extension`, `Option<String>`: the extension the folder shows the item
  under, given by the implementation; `None` for an item shown as itself. The name stays the name
  the service stores.
- `items.cloud_web_link_extension` keeps it with the cloud version, written by the listing and by
  a step's confirmation.
- **`items.cloud_name` holds the name as the folder shows it**: the name the service stores, its
  duplicate number (§6.2), its web link extension: `Untitled document (2).gdoc.html`.
  `duplicate_number` and `cloud_web_link_extension` say what of it is not the service's. The
  listing and a step's confirmation write it so (`name_in_store_of`, then the number kept or
  dropped, §6.2); nothing composes a name when it is read, and the plan's tables compare it as they
  compare every name.
- **The length.** The listing's placement checks the name with its web link extension, as the
  folder shows it: one past 255 bytes is not shown (`SkipReason::NameTooLong`). A
  duplicate number that would take a shown name past 255 bytes shortens the name before it, at a
  character's edge, so that it fits.
- **A rename sent** takes the extension off a local name that ends with it (`to_stored_name` of
  `cloud_steps`, for every service), and sends the rest as typed: `Budget 2026.gsheet.html` here
  renames the sheet `Budget 2026`. A local name without the extension is sent whole; Drive's
  answer then shows it with the extension, and the folder follows, as for any name the cloud
  stores otherwise than it was sent (sync.md §6.5).

### 5.3 What a local action does

| Here | Result |
|---|---|
| open, read | the page opens in the browser; the file downloads like any other, a few hundred bytes |
| rename, move | the item is renamed or moved in Drive (§5.2) |
| delete | the item goes to Drive's trash, as any removal does |
| write, truncate, open for writing | refused, `EACCES`: the file has no write bits |
| a rename onto it | refused, `EPERM`: its content cannot be replaced |
| a copy of it | a new HTML file, uploaded as a file |

The mount reads `cloud_web_link_extension` for this: a web link is shown as `0444` and refused the
two changes of content. That is a fourth exception to "the mount reads the local version alone"
(sync.md §3). Why: an editor's save of a link would otherwise send an HTML file into a Google
document, which Google refuses for good, and the person would be left with a file that can neither
be sent nor freed up. The content is guarded at the mount; `GoogleDrive` also answers `Refused` to
a content written into a Google document, for a change no mount saw (a store rebuilt over an
edited copy).

## 6. Two items under one name

### 6.1 Names compare by the store's rule

A store compares names by its service's `NameRule`: `Unique(LowerCaseComposed)` folds them;
`NotUnique` folds nothing, and two names are one only byte for byte. The store keeps the rule
(`meta` `name_rule`; none is OneDrive's), written at every start of the folder's sync from the
drive's capabilities, after the store is opened and before the mount writes a row. It writes its
folded columns by it and gives it to the plan's input; `FoldedName::of` takes it, in every place
that folds. Why: under OneDrive's fold, `Makefile` and `makefile` made here would clash, and one
would be renamed to a conflict copy for a clash Google never has.

Under `NotUnique` a cloud name is compared as the folder shows it (§5.2), web link extension and
all: a Sheet `Budget` and a file `Budget.gsheet.html`, which a copy of the link here makes (§5.3),
have two names in Drive and one here, and clash on it.

### 6.2 The duplicate number

What cloud-services.md §6.2 needs for a service whose names are not unique:

- **`DuplicateNumber`** (`k1drive-tree`'s `duplicate_number`): the number a second item of one
  shown name (§6.1) is shown with, 2 or more, before the name's last dot as a conflict copy's mark
  is (`Report (2).docx`, `.bashrc (2)`), and before a web link's extension. It is the first number
  whose shown name is free among the local names and the cloud names of the directory; the name an
  item shows here is free for that item.
- **It is given in the store when a listing ends** (`give_duplicate_numbers`, in the last page's
  transaction), to the items of its file system, never while one of it is under way: a swap of names
  split over two pages looks like two holders for a moment, and a number given then would stay. The
  names asked are those of the rows
  whose cloud version is not what the two sides agree on (`items_changed_in_cloud`): a second
  holder comes no other way. Of the holders of one name, the item the folder shows under it keeps
  it, else the one the two sides agree is there, else the lowest id; each other is given its
  number, written into its cloud name.
- **`items.duplicate_number`** keeps it with the cloud version. Every writer of a cloud version,
  the listing and a step's confirmation, keeps it while the directory and the name from Drive stay
  and drops it when either changes, by one function (`shown_cloud_version`): a rename or a move in
  Drive decides the name again. It stays when the other item goes, so a path does not change
  under the person.
- **A local rename is sent as typed**, number and all; a move that keeps the name sends no name,
  and the number stays.

### 6.3 The plan's cases

- **The second holder** (`cloud_name_holders`). While a listing is under way, it waits under both
  rules. With none under way, under `NotUnique`, two rows of one cloud name are an item a
  step of this folder confirmed since the last listing ended and one Drive had: the second waits
  for the next listing's end, which gives it its number (§6.2). The plan gives no number. Under
  `Unique`, the second holder asks for a full listing.
- **The name contest, a swap of names, a merge of two new items, stepping aside** keep their rules
  under both, for what the store knows: a new item here whose name the listing has brought from
  Drive merges with it or steps aside, as for OneDrive.
- **A duplicate made from here.** Google refuses no name taken (§3.3), so a create, a rename or a
  move sent in the minute before the listing brings an item of that name from Drive makes a second
  item of one name in Drive. The listing then brings the other one, and it is shown under its
  number: the item shown here keeps its name. Nothing is lost. No read before each write closes
  that moment, only narrows it, so none is made.
- Each case has a test in `sync_plan/tests/item_relations.rs`, and the enumeration test runs every
  row against every relation under both rules.

A store rebuilt (D36) has lost its numbers: an entry `Report (2).docx` bound by its mark then reads
as a rename here, and is sent. Nothing is lost; the rare case gets no code of its own.

## 7. The data model

### 7.1 The store

| Table | Column | Holds |
|---|---|---|
| `items` | `duplicate_number INTEGER` | §6.2; only beside a cloud name |
| `items` | `cloud_web_link_extension TEXT` | §5.2; only beside a file's cloud version |
| `request_records` | `requested_item_id TEXT` | the id a new item of one request is made with (§3.2) |

The columns came with version 35. A store of a version before it, migrated in place
(`schema/old_store.rs`), has OneDrive's rows only, so its folded names are right as they are. The columns and the table of
the shortcuts to shared folders (shared-folders.md §3.3) are empty in a Google Drive store.

### 7.2 `config.toml`

```toml
[[accounts]]
id = "5b1c9e0a2f4d"
label = "ann@gmail.com"
service = "google-drive"
mode = "read-write"
drive_id = "0AFk…Uk9PVA"          # My Drive's root folder id
login_hint = "ann@gmail.com"
client_id = "1234…apps.googleusercontent.com"

[accounts.root]
path = "/home/ann/Google Drive"
source = "google-drive"
```

`service` takes `google-drive`; `tenant` is refused with it. `[accounts.root]`'s `source` is the
service's word, and a folder whose source is not its account's service is never brought up
(cloud-services.md §8.1). A client ID of Google ends in `.apps.googleusercontent.com`.

### 7.3 The secret store

The refresh token, as for every account; and for Google the client secret,
`SecretId::AccountClientSecret` (§4).

### 7.4 The bus

| Member | What it is for Google Drive |
|---|---|
| `Account.Service` (s) | `onedrive` or `google-drive` |
| `Accounts.SignInToService(service, client_id, client_secret, mode) → (sign_in, url)` | adds an account of a service whose registration is `OwnOnly`; ends with `SignInFinished`, as `SignIn` |
| `Account.SetAppRegistrationWithSecret(client_id, client_secret) → sign_in_url` | a Google account's app registration changed, by a sign-in that must reach its own drive, as `SetAppRegistration` for Microsoft |
| `Account.ClientId` | the client ID of a Google account's app registration |
| `Account.AppRegistrationChanges` (t) | how many changes of the app registration went through since the daemon started; a change's caller waits for its rise, as a sign-in again with the same client ID and another secret changes no other property |
| `Account.QuotaState` | the word `unlimited` (§3.5) |
| `Folder.Source` | `google-drive` for a Google account's folder |
| `SignIn`, `SetAppRegistration`, every `…WithDeviceCode` | refused for a Google account, `InvalidArgs` and `Failed`, saying what to call instead |
| `Files.Menu` | says the service of the paths, for "Open in …" (§7.7); offers no "Version History…" for a Google Drive file |

`InvalidArgs` for a client ID that is not Google's, an empty secret, a service not built in. The
secret is in no property and in no answer.

### 7.5 The window

- **Add Account** (sidebar's drop-down) and the first page offer "Add OneDrive…", "Add OneDrive
  with Own Application…" and "Add Google Drive…".
- **Add Google Drive…** opens a form: Client ID, Client secret (hidden as typed), a line "Make
  your own Google app first: How?" that opens the docs page, then the mode, as for OneDrive. It
  calls `SignInToService` and waits for `SignInFinished`.
- **Account Settings** of a Google account shows "App registration" with its client ID and
  Change…, as a OneDrive account does; Change… asks for the client ID and the secret. One word for
  the thing in every client and on the bus: app registration; the page for Google says that
  Google's console calls it an OAuth client.
- The sidebar, the pages, the tray's tooltips and Places name the account's service (`Google
  Drive — <label>`).

### 7.6 `k1drivectl`

- `account add --service google-drive --client-id <ID> --mode <MODE>` asks for the secret in the
  terminal without echo, or reads one line from standard input when that is no terminal, as
  `settings proxy` asks for a password. `--tenant` and `--device-code` are refused with it.
- `account app-registration --client-id <ID>` changes a Google account's app registration, asking
  for the secret the same way.
- `account list` and `status` show the service.

### 7.7 The service's own words

`CloudError` is one enum for every service: the daemon decides by it. What a person reads of a
cloud's answer is the service's own, so that it says that service's limits and causes: neutral words
would not, and the service's name filled in is not enough where the meaning differs.

- `k1drive-text`'s sentences are every service's and name it by `{service}`; a service whose meaning
  differs has an entry of its own (`reasons::own`): the storage that is full is the Google account's,
  which Google Drive, Gmail and Google Photos share. A key without its sentence fails the crate's
  tests.
- So that the sentences can be keyed by it, `CloudService` is in `k1drive-cloud`, beside
  `CloudError`; the dispatch (`DriveConnection`) is in `k1drived`.
- The daemon's sentences (`LastError`, the account's refusals) and the clients' (the window, the
  tray, `k1drivectl`, Dolphin) take the account's table; a client knows the service by
  `Account.Service`, Dolphin by `Files.Menu`.
- Sentences that name the service without being an answer of it ("Open in Google Drive", the
  Places entry) name the account's service.

The product, its programs, the bus names and the bus words of cloud-services.md §9 are one for every
service.

## 8. Shared drives and "Shared with me"

Neither is shown (#453): the requests ask My Drive alone (`restrictToMyDrive`), and
`DriveConnection::open_drive` opens no other drive for Google. A shortcut in My Drive to a shared
item is a web link (§5); what is shared and not added to My Drive is not in the folder.

## 9. Tests

### 9.1 No `FakeCloudDrive`

There is no `CloudDrive` in memory: the plan's cases of §6 are pure (`SyncPlanInput`); the duplicate
number and the web link extension are the store's, tested on a store; the mount's refusals of §5.3
are the mount fixture's, with rows; and every flow through a step, a listing and a download runs
against the fake Google Drive (§9.3) through the real `GoogleDrive`, as OneDrive's run through the
real `OneDrive`. A drive in memory would test a path no person runs.

### 9.2 The implementation against wiremock

As `k1drive-onedrive`'s: the `CloudError` of each answer (a table), the read before a write for each
kind and tag, the state of each kind of `files` resource (a file, a folder, each web link kind, a
shortcut, a trashed item), the walk of My Drive over folders shared from outside and a stop in the walk,
the web link's bytes, and each operation over a mock server: the request it sends and what it
makes of the answer.

### 9.3 The fake Google Drive and the VM suite

`FakeGoogleDrive` (`k1drived`'s `tests/fake_google_drive`): a wiremock server with the drive's
items in memory, as `FakeGraph` is for OneDrive. The daemon's tests of the second service use it,
and the VM suite has a group `google_drive`, run by `fake-google-drive` as `fake-onedrive` runs:
two items of one name and their numbers; a web link opened, refused a write and a rename onto it,
renamed, deleted; an empty file and a new folder with their requested ids; a download checked by
MD5; a change in Drive during an upload. The rest of the suite is the common code, and runs over the
fake OneDrive: the groups are not run twice.

### 9.4 The harness for the test account

`k1drive-write-test --service google-drive`, its guards and how it is run:
[developing.md](../developing.md), "Google Drive's test account". What it measured is §10.

## 10. What was measured on the test account

| Point | What leans on it | Measured on 2026-12-15 |
|---|---|---|
| Whether names differ by case, and whether one name twice is taken | `NameRule::NotUnique`, the fold (§6.1) | Both taken: `Name.txt` twice and `name.txt` are three items; no fold |
| Whether Drive keeps a name's Unicode as sent, or normalises it | names compared byte for byte (§6.1) | Kept as sent, a decomposed name too |
| Whether an open resumable session holds a name or an id; whether a `DELETE` ends it | `HoldsNothing`, `cancel_upload` | Holds no name; its `DELETE` answers `499`, and the session is gone after it |
| What a page token answers when old, and when not a token | `ChangeFeedExpired` | An old one still lists its changes; a value that is no token answers `400` (`invalid`) |
| That a second `files.create` with a taken id answers `409`, as documented | lost answers (§3.2) | `409`; `GoogleDrive` reads the first as made |
| Whether a generated id expires, and when | an id kept across a restart (§3.2) | Still taken after 50 s; longer not measured |
| How many folders one `q` of the walk may name | the walk's batch (§3.1) | 50, 100 and 200 are answered; 400 is refused with `400` |
| Whether the feed names the children of a folder brought back from the trash, or moved into My Drive; whether a folder is in the feed at a change of a child | §3.1 | The children of a folder back from the trash are named with it, so nothing below a folder is listed. A folder is in the feed at a change of a child; moved into My Drive not measured |
| Whether a sign-in and a refresh work without the client secret | `client_secret` | No: `invalid_request`, "client_secret is missing": the secret is `Used` |
| Whether a second sign-in of one account gives a refresh token without `access_type=offline` and `prompt=consent` | the authorization parameters (§4) | The sign-in gave one without them; a second of one client not measured |
| Whether a Desktop app client takes `127.0.0.1` with any port, none registered | the redirect (§4) | Yes |
| That a client in Personal mode, of type "Desktop app", is granted the `drive` scope through the loopback redirect | the docs' one way (§4) | Yes. Personal mode makes its own project, `personal-mode-app`, and its client; the Drive API is enabled apart |
| Whether a refresh with `scope=…drive.readonly` gives a narrower token | the access mode (§4) | No: `invalid_scope`. A refresh names no scope (F311) |
| What `restrictToMyDrive` gives for an item that leaves My Drive | §3.1 | Not measured: it needs a second account |
| Whether `sha256Checksum` is on every binary file | `HashKind` (§3.4) | On the binary file sent |
| That `md5Checksum` is on every file with bytes, an empty one included, and on no Google type | `HashKind`; what is a web link (§5) | Yes, the MD5 of no bytes for an empty file; none on a document, a sheet, a slide deck, a drawing, a form or a shortcut |
| An empty file sent with `uploadType=multipart` and no bytes, and one made with metadata alone: its size and MD5 | `send_empty_file` | Both: size `0`, the MD5 of no bytes |
| `modifiedTime` kept as sent, in whole seconds | times (writes.md §4.1) | Kept as sent |
| The refusal of `alt=media` for a Google document | a web link's range (§3) | `403` `fileNotDownloadable` |
| `thumbnailLink`'s size parameter | thumbnails | `=s220` at its end |
| `webViewLink` of each Google kind and of a shortcut | §5.1 | `docs.google.com/<kind>/d/<id>/edit`; a shortcut's is `drive.google.com/file/d/<id>/view` |
| A move and a rename in one `PATCH`; a trashed folder's children in the feed | `move_item`, `remove_directory` | One `PATCH`; the feed names none of the children |
| `storageQuota` of the test account, and its `403` when full | §3.5 | `limit`, `usage`, `usageInDrive`, `usageInDriveTrash`; the `403` not measured, the account not being full |
