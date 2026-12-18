# The drives of an account

An account signs in once and reaches more than its own drive: folders other people share with it
are in their owners' drives (#51), and an organization's SharePoint libraries are drives of their
own (#70). This piece, #422, is the base both build on. It changes nothing a person sees in
syncing; it gives the daemon:

1. a Graph client and a `CloudDrive` for any drive the account's token reaches, on the account's
   one sign-in, token, transfer pool and reachability (§2);
2. the folder's drives, from which every request that names a cloud item takes the drive of that
   item (§3);
3. a consent of its own to the wider permission a work or school account needs to reach other
   people's files, asked only when the person asks for it (§4).

Not here: where another drive's items are stored, listed and shown. #51 keeps a shared folder in
the account's own folder and store; #70 gives each library a folder and a store of its own
([cloud-services.md](cloud-services.md) §8.2).

## 1. What Microsoft does

- Graph reaches any drive by its id: `/drives/{drive-id}/items/{item-id}` and the other forms of
  `/me/drive/…` under `/drives/{drive-id}/…`
  (<https://learn.microsoft.com/en-us/graph/api/resources/drive?view=graph-rest-1.0>). The
  account's own drive stays `me/drive`, as today. A drive's `driveType` is `personal` (a personal
  account's OneDrive), `business` (a work or school account's) or `documentLibrary` (a SharePoint
  library).
- Throttling is per app and user: a `429` or `503` with `Retry-After` on one drive's request holds
  the others too (<https://learn.microsoft.com/en-us/graph/throttling>). So every drive of the
  account reports into one transfer pool (`k1drive-cloud`'s `transfer_pool`), which already halves
  and waits on a throttle of any request, and into one reachability.
- **Permissions.** `Files.Read` and `Files.ReadWrite` reach the signed-in user's own files; for a
  personal account they "also grant access to files shared with the signed-in user". A work or
  school account reaches other people's files only with `Files.Read.All` or `Files.ReadWrite.All`
  (<https://learn.microsoft.com/en-us/graph/permissions-reference>). Measured on a work tenant for
  #70: without them, a library's drive, its files and its delta answer `403 accessDenied`, and the
  list of a site's drives answers `200` with an empty list (#70, 2026-12-18).
- **Consent.** Graph marks those permissions "Admin consent required: No", but the tenant's
  consent policy decides. "Let Microsoft manage your consent settings"
  (`microsoft-user-default-recommended`), "the default for a new tenant", lets users consent to
  delegated permissions "EXCEPT" a list that names `Files.Read.All`, `Files.ReadWrite.All`,
  `Sites.Read.All` and `Sites.ReadWrite.All`
  (<https://learn.microsoft.com/en-us/entra/identity/enterprise-apps/manage-app-consent-policies>).
  An ordinary employee of such a tenant is shown "Need admin approval" instead of a consent page,
  and where the tenant has the admin consent workflow, a request for an administrator's approval
  (<https://learn.microsoft.com/en-us/entra/identity/enterprise-apps/configure-user-consent>).
  "Return to the application without granting consent" comes back as the redirect's
  `error=access_denied`. So asking them in the ordinary sign-in would keep such a person from
  signing in at all; they are a consent of their own (§4).
- A refresh asks for what was granted, never more (`writes.md` §2.1): the wider permission is had
  only through a sign-in that asks for it. A refresh that asks for less may still be answered with
  a token valid for all that was granted ([F66](../limitations/F66.md)).
- Google Drive's scopes (`drive.readonly`, `drive`) already reach every file the person can open.

## 2. A drive by its id

### 2.1 `k1drive-onedrive`

**`DriveAddress`** (`drive/drive_address.rs`): how Graph's client names its drive.

| Case | Path |
|---|---|
| `Own` | `me/drive`: the default, today's |
| `ById(DriveId)` | `drives/{id}`, the id one path segment whatever it holds (a business id holds `!`) |

`DriveClient` (`drive/mod.rs`) gains the field `address: DriveAddress`, `Own` from `new`, and
`with_drive(id: DriveId) -> DriveClient`, beside `with_pool` and `with_reachability`: the client
at `ById(id)`, its `http`, `tokens`, `retry`, `pool` and `reachability` the same. Every path that
says `me/drive` today is built from the address instead:

- `drive_id` (`?$select=id`), `quota` (`?$select=quota`), `delta`'s first page (`root/delta`),
  `root_item` (`root`);
- `item_url` and `child_url` (`items/<id>…`, `items/<parent>:/<name>…`), which every item
  operation goes through;
- the notification socket's endpoint (`drive/socket.rs`, `root/subscriptions/socketIo`).

Links Graph hands out (next pages, delta links, download and upload session addresses) are
followed as they are, through `same_host` as today. `me` (who signed in) is the account's, never a
drive's. A move's body names the new parent by its id alone, as today: it moves an item within its
own drive.

**`OneDrive`** (`cloud_drive.rs`) of a `ById` client knows its drive from the start: `drive_id` is
set when it is made, so `known_drive` makes no request. `read_drive_id` still asks Graph
(`drives/{id}?$select=id`): that one request tells whether the token reaches the drive (a `403`
is `CloudError::Failed`, as any read's refusal). `read_quota` is that drive's quota. Its capabilities are
the own drive's. "The account's own" in the type's comment becomes "one drive the account's token
reaches".

**The kind of account.** `CloudIdentity` (`k1drive-cloud`'s `drive_account`) gains `kind:
Option<AccountKind>`, `AccountKind` being `Personal` or `Organization` (a work or school
account), where the service says it. OneDrive's `read_identity` asks `GET /me` and, once it answered,
`GET me/drive?$select=driveType`, the account's own drive whatever the client's address (after it,
not beside it: a `/me` that fails sends no other request, so a rejected token is renewed no more
often than before):
`personal` is `Personal`, `business` `Organization`, any other word says nothing. Google Drive's
says nothing: no scope of it needs a consent of its own.

### 2.2 The account's connection: `k1drived`'s `cloud_service`

`DriveConnection` (`cloud_service.rs`) is what an account's drives are opened with. Today an enum of
the service's client, it becomes a struct: the client (`ServiceClient`, the enum, `OneDrive` or
`GoogleDrive`), the account's **one transfer pool and one reachability**. `connect` makes both with
the client, so every drive opened from the connection, in every folder of the account, reports
into them: a `429` from any of them holds them all, and Microsoft being out of reach is one state.

| Operation | Answers |
|---|---|
| `open()` | the account's own drive, reporting into the pool and the reachability. It took them as arguments; the folder took its own |
| `open_drive(id)` | `Option<Arc<dyn CloudDrive>>`: another drive the account's token reaches, into the same pool and reachability. `Some` for OneDrive (`OneDrive::new(client.with_drive(id))`), `None` for Google Drive, which opens no drive but its own until its shared drives are a piece of their own ([google-drive.md](google-drive.md) §8) |
| `open_alone()` | as today: the own drive with a pool and a reachability of its own, for the account's own questions, where a throttle is answered at once |
| `pool()`, `reachability()` | the account's, for what shows them and sets the pool's limits: the folder (`SyncService::new`), which set its own pool's observer and limits the same way |

The account (`AccountService`) makes its connection once, as today, and gives a clone to its
folder; a clone shares the pool and the reachability. A connection made on a token alone (the
sign-in's check of who signed in, `attempt::confirm`, `drive_of_token`) opens only `open_alone`
drives: its pool and reachability are never asked for.

## 3. The folder's drives

**`CloudDrives`** (`k1drived/src/cloud_drives.rs`): the drives one folder sends requests to.

| | |
|---|---|
| State | the own drive (today's `drive`, `DriveConnection::open`); the drives opened since, by `DriveId`, behind a `Mutex`, shared by every clone |
| Changed by | `open(&DriveConnection, DriveId)` alone, which adds a drive; nothing is removed while the folder lives |
| Answers | `own()`; `of(&DriveId)`: the drive opened for that id, else the own drive; `open`: opens it once (`DriveConnection::open_drive`) and answers it, `None` where the service opens no other drive; `is_opened(&DriveId)` |
| Tested alone | `of` before and after `open`; a second `open` answers the same drive; Google's `open` is `None`. That a drive opened reports into the account's pool is `DriveConnection`'s test (a `429` from it narrows the pool the own drive takes its slots from) |

It is made where the folder opens its drive today (`account_folder/mod.rs`), from the account's
connection, and takes the place of `drive` in every part that names a cloud item. `CloudAccess`
(`cloud_steps/mod.rs`) gains `drive_of(&CloudItemReference)`, `own_drive()` and `is_reached(&DriveId)`
(the own drive's id, or a drive opened):

- **Item requests take `drives.of(&reference.drive_id)`**, where `reference` is the item's binding
  (the row's `CloudItemReference`, or the step's `ItemVersions` and `parent`): the cloud steps
  (`cloud_steps/`: `mod.rs`, `content_upload.rs`, `session_cancellations.rs`, `name_holders.rs`,
  `made_items.rs`, `lost_answers.rs`), `sync_plan_task/row_steps.rs` and `plan_input.rs`, the
  content source (`content_source/cloud_source.rs`: `ContentSource` takes the item's reference
  where it took its id), the file calls (`account_folder/file_calls/`: `mod.rs`,
  `file_revisions.rs`) and thumbnails (`desktop/thumbs.rs`). About 40 calls. An upload goes to the
  drive of its target: the new file's directory, or the item. A read of a lost answer goes to the
  drive of what it reads (the directory a new item was made in, else the item), and what it finds
  is referenced in that drive. `refuse_name`, `content_hasher` and `meets_precondition` are the
  service's and are asked of the drive the item is in, where a step has one.
- **What is the own drive's keeps `drives.own()`**: the listing (`listing/listing_cycle.rs`,
  `listing/live.rs`, `listing/listing_poller.rs`), the drive's check at start
  (`sync_tasks/start_order.rs`), the quota (`quota_reader`, and the read after a refusal for space,
  `CloudSpace::refuse_for_space`: the account's space), the push channel, `read_root_web_page`,
  and the account's own questions (`account/`, which keeps its `open_alone` drive). The service's
  questions where no item names a drive keep it too: the plan's check of a name
  (`plan_input::find_name_refusal`) and the hash of a local content (`row_steps.rs`).
  `cancel_upload` names a session by its whole address, which the client of any drive of the
  service cancels: the own drive's.
- **A step about another drive.** `CloudAccess::check_drive` (`cloud_steps/mod.rs`) refuses today a
  reference of another drive than the folder's. It accepts a reference of a drive `is_reached`,
  and so do the upload's checks (`content_upload.rs`) and the clean-up of what an upload left
  (`session_cancellations.rs`); `to_confirmed_item` (`cloud_steps/confirmed_item.rs`) keeps an
  answer's reference in its own drive. A move whose item and new parent are of two drives is
  refused (`AnswerUnreadable`, nothing sent): Graph moves nothing across drives.

**Nothing changes while no drive is opened**: `of` answers the own drive for every id, which is
what every request reaches today, and the steps refuse what they refuse today. In this piece
nothing calls `open` but tests, and it is `#[cfg(test)]` (`scripts/check-dead-code.sh`); #51
opens a shared folder's drive, #70 opens a library's.

## 4. The consent to reach all files

### 4.1 What it is

The **all-files consent** of an account: Microsoft's consent that K1Drive reach every file the
person can open, not only the account's own: folders shared with them, their organization's
libraries. Only a work or school account of OneDrive needs it; a personal account and a Google
account reach those with the scopes they have.

- It is the grant, nothing else: what the account's token was granted (`granted_scopes`, from the
  token response's `scope`, `accounts.md` §10), never guessed from refused requests and never kept
  as a wish of its own in `config.toml`. A grant that has it, however it came (the consent of
  §4.4, or Microsoft answering a refresh with all it holds, F66), is it.
- Every refresh asks for it where the grant has it, and only there: an account is never signed out
  for asking more than it was granted.
- Nothing takes it back from K1Drive's side: Microsoft keeps a consent until the person or their
  administrator removes it on Microsoft's own page, as for the consent to write (F66).

### 4.2 The scopes

`AccessScopes` (`k1drive-oauth/src/access_scopes.rs`), a service's values, gains `all_files:
Option<AllFilesScopes>`: `None` for a service whose scopes reach all files already (Google Drive).
`AllFilesScopes` (same module) has the scope of each mode with the wider permission, and the
reading of a granted scope:

| Field | OneDrive (`k1drive-onedrive/src/sign_in.rs`) |
|---|---|
| `read_only` | `Files.Read.All User.Read offline_access` |
| `read_write` | `Files.ReadWrite.All User.Read offline_access` |
| `is_granted(granted, read_write)` | whether `granted` names every `.All` permission of that mode's scope, each itself (not a `….Read.All` by its `….ReadWrite.All`: a refresh asks it, and one never consented may be refused, which signs the account out), in any case, with or without the resource |

`for_grant(read_write, is_all_files_granted)` joins `for_mode(read_write)`: the mode's scope, or
its all-files scope; a sign-in still asks `for_mode`'s. The two strings are written by one macro
(`all_files_scope!`) that puts the permissions both modes ask beside the mode's `Files….All`, so
adding `Sites.Read.All` there, as #70's measurements may ask, is one line. `is_granted` reads every
`.All` permission of the mode's string from the grant, so a grant of before then lacks it, the
refresh asks the mode's scope as before, and the person is asked the consent again.

`grants_writes` and `is_read_only` already read the `.All` permissions.

### 4.3 The account: `AllFilesConsent`

**`AllFilesConsent`** (`k1drived/src/account/all_files_consent.rs`): where the account's
consent stands.

| Case | When |
|---|---|
| `NotNeeded` | a service with no `all_files` (Google Drive), or a OneDrive account whose kind is `Personal` |
| `NotGiven` | a OneDrive account of an organization whose grant does not have it for the mode it runs in |
| `Given` | a OneDrive account of an organization whose grant has it for that mode |
| `NotKnown` | a OneDrive account whose kind has not been read yet: it is read at every start and sign-in (§2.1); the consent is refused meanwhile, as it could not be told given |

`decide_all_files_consent(scopes, kind, mode, granted) -> AllFilesConsent` is the one rule, pure,
with a test per case. A read-write account granted `Files.Read.All` alone is `NotGiven`: what it
asks for is `Files.ReadWrite.All`; and a read-only account granted `Files.ReadWrite.All` alone, as
after the switch to read-only of an account given it read-write: its refresh would ask
`Files.Read.All`, never consented. So a switch of mode may leave the consent to be asked again.

- **State.** The kind is kept in `account.json` (`account_kind`) and in the account's state
  (`AccountSnapshot::account_kind`), written by `refresh_account_info` (which every start and
  sign-in runs) from `CloudIdentity::kind`; a read that does not say it keeps the kind kept, and a
  sign-out keeps it too: the account is the same one. The consent is worked out with the mode (`update_with_mode`), from the
  kind, the mode and what Microsoft holds: `granted_scopes`, or, where a read-only request was
  answered with a token that can write, that answer (`wider_grant`): its token is used to read
  only, but the consent it names is held all the same. It is published as
  `AccountSnapshot::all_files_consent`.
  Only the account changes them.
- **The scope a refresh asks** is `for_grant(mode == ReadWrite, consent == Given)`, set where the
  mode's is set today (`update_with_mode`). A new account's sign-in, signing in again and the
  switch to read-write ask the mode's scope, as today: the wider permission is asked only by its
  own consent (§4.4). Microsoft may answer them with it all the same (F66); it is then given.

### 4.4 Asking for it: `GrantRequest`

The switch to read-write (`account/mode.rs`) is a sign-in pinned to the account that asks a wider
grant, is taken only for the account's own drive, and changes nothing but `LastError` when it is
refused. The consent is the same, with another scope and another commit, so the two become one:

**`GrantRequest`** (`k1drived/src/account/grant_request.rs`): `Writes`, `AllFiles`.

| | `Writes` (the switch to read-write) | `AllFiles` (the consent) |
|---|---|---|
| Scope asked | `Files.ReadWrite User.Read offline_access` | the mode's all-files scope (§4.2) |
| Granted when | `grants_writes` | `AllFilesScopes::is_granted` for the mode |
| Commit | grant and drive recorded, `mode = "read-write"` written, the mode worked out again | grant and drive recorded, the mode and the consent worked out again; nothing in `config.toml` |
| Not needed when | the account is read-write | the consent is `NotNeeded` or `Given`; refused while `NotKnown` |
| Pinned to the account | yes (`Files.ReadWrite` asked) | yes (`authorize_url` pins the all-files scope too) |

The sign-in, its generation and its cancel, the check that the token reaches the account's own
drive, the refresh token stored and the token cached under the refresh lock move from `mode.rs`
to `grant_request.rs` (`begin_grant_request`, `finish_…`, `commit_…`, `abort_…`), once for
both. `ReadWriteFailure` becomes `GrantFailure`, and `AccountTrouble::ReadWrite` becomes
`AccountTrouble::Grant { request, failure }`, its sentence by the request. The switch to read-only
and the wish for it stay in `mode.rs`.

Why a consent did not go through, in `LastError`:

| Case | Sentence |
|---|---|
| Refused in the browser or on the device (`access_denied`, a code declined), or a token without it | "Microsoft did not give K1Drive access to files shared with you and your organization's libraries. If it said "Need admin approval", your organization's administrator must approve K1Drive first. Nothing changed: the account syncs as before." |
| The browser or the code timed out: Microsoft's "Need admin approval" page goes no further, so this is what a person who met it sees | "Timed out waiting for the sign-in. If it said "Need admin approval", your organization's administrator must approve K1Drive first. Nothing changed: the account syncs as before." |
| Another account signed in, the token not stored, `config.toml` unreadable, any other failure of the sign-in | as the switch to read-write says them, the tail "the account stays read-only." becoming "nothing changed: the account syncs as before." |
| A cancel | nothing, as for every sign-in |

The browser's page says what any sign-in refused there says ("Access was denied in the browser.");
`LastError`, which the command line and the window show, says the sentence above.

The account keeps syncing through all of it, with the token it has.

### 4.5 On the bus, in `k1drivectl` and in the window

- **The bus** (`Account`, `dbus/io.github.kartas39.K1Drive.Account.xml`):
  - property `AllFilesConsent`: `not-needed`, `not-given`, `given`, or empty while not known;
  - `BeginAllFilesConsent() -> sign_in_url` and `BeginAllFilesConsentWithDeviceCode() -> user_code,
    verification_uri, expires_in`, worded as `SetMode`'s: an empty answer where none is needed;
    refused `NotSignedIn` for an account not signed in. A sign-in under way is ended by
    `CancelSignIn`, as any other.
- **`k1drivectl account consent [--device-code]`**, for the account `--account` names: begins the
  consent, prints the sign-in page's address and opens it as `account mode read-write` does, waits
  for `AllFilesConsent` to read `given` or for `LastError`, and says which: "Allowed: K1Drive
  reaches the files shared with this account and its organization's libraries.", or the sentence
  of §4.4 with exit status 1. Where none is needed it says so ("Already allowed: …" or "Nothing to
  allow: …") and changes nothing, but `--device-code` on a Google Drive account, which has no
  such sign-in, is refused before that, as `account mode … --device-code` is; refused, it says why ("cannot allow access to all files for
  <account>: …", with `login` for one not signed in). It is an action; nothing new
  is shown by `status` or `account list` (`desktop.md` §1: a view has no command).
- **The window**, Account Settings, the Account card: a row "Files shared with you" while the
  consent is `not-given` or `given`, never for one that needs none:
  - `given`: "K1Drive can reach files shared with you and your organization's libraries.";
  - `not-given`: "Only this account's own files. Your organization's administrator may have to
    approve more." with a button **Allow Access…**, enabled when no other sign-in of the account
    is under way (and, while it is, no other is offered: Change… and Two-way sync wait for it);
  - while its sign-in waits: "Waiting for you to allow access in your browser…", **Copy Sign-In
    Link** and **Cancel**, as for a change of app registration;
  - refused: `LastError` at the top of the page, as for the switch to read-write, and the row
    stays `not-given`.

  No visible item is removed.

## 5. Tests

- **`k1drive-onedrive`, wiremock**: a `ById` client sends every request under `drives/{id}/`:
  quota, delta's first page, root, item, child, content, upload session, move, removal,
  thumbnails, versions, web page, the socket's endpoint; an id with `!` stays one segment; a
  `ById` drive makes no request to know its drive; its `read_drive_id`'s `403` is a refusal; the
  identity's kind from each `driveType`. The own drive's tests stand unchanged. `DriveAddress`'s
  path of each case, alone.
- **`k1drive-oauth` and the services' `sign_in`**: each mode and grant asks its scope;
  `is_granted` of each spelling and each mode, `ReadWrite.All` never reading as `Read.All`.
- **`k1drived`**:
  - `DriveConnection`: two drives opened from one connection share the pool (a `429` with
    `Retry-After` from one holds the other's next request) and the reachability; `open_alone`
    shares neither;
  - `CloudDrives` per §3; a step about an opened drive is sent to it, one of an unopened other
    drive refused as today, a move across drives refused;
  - `decide_all_files_consent` per case; the refresh's scope per mode and consent;
  - `GrantRequest`: the read-write switch's tests stand, moved with it; `AllFiles` granted, not
    granted, refused in the browser, cancelled, for another account, not needed; nothing in
    `config.toml` changes;
  - the account's kind read at a start and at a sign-in, and kept in `account.json`;
  - the bus's `AllFilesConsent` and the two methods.
- **`k1drivectl`**: `account consent` and its sentences, against the test daemon.
- **The window**: the account record's consent row per case, its waiting and its cancel.
- Today's whole test suite, and the VM suite once at the end (`tests/fuse-probe/run.sh`, every
  group but `kio_trash`): nothing of the own drive may change.

## 6. Documents

- This document; `docs/design/README.md` links it, and its words go to the glossary (drive
  address, all-files consent).
- `cloud-services.md`: §3.1 `read_identity`'s kind; §7 `DriveConnection` with the account's pool and
  reachability; §8.2 what is built now, and what stays #70's (a folder and a store per library).
- `accounts.md`: §2 the account's kind; §3.1 the connection; §10 the refresh's scope with the
  consent, and the consent itself.
- `writes.md` §2.1: the refresh asks the all-files scope where the grant has it.
- `desktop.md`: `Account.AllFilesConsent`, `BeginAllFilesConsent…`, the Account Settings row.
- `docs/command-line.md`, "Accounts": `account consent`.
- `docs/user-guide.md`: where the access mode is explained, a paragraph: what the consent asks,
  that an organization may require its administrator's approval, that personal accounts and Google
  Drive need none of it.
- No release-notes line: nothing changes in what syncs until #51 or #70 uses it, and their lines
  name it.

## 7. Size and order

About 3,500 changed lines, half of them tests, in one branch and one pull request from main:

1. This document.
2. `k1drive-cloud` and `k1drive-onedrive`: `DriveAddress`, `with_drive`, the `ById` drive,
   `AccountKind` from `driveType`, with their tests.
3. `k1drived`: `DriveConnection` with the account's pool and reachability, `CloudDrives`, every
   call site of §3.
4. The scopes, `AllFilesConsent`, `GrantRequest`, the bus, `k1drivectl`, the window, the texts.
5. The documents of §6; the whole checks; the VM suite once.
