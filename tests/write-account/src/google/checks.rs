//! What the run checks against Google Drive itself: the table of what is assumed of Google
//! (`docs/design/google-drive.md` §10). Writes go through k1drive's own `GoogleDrive` where it
//! has the operation; what it has none for (a Google document, a change made by another client,
//! a question of the feed) goes through the harness's own requests, by the proxy all the same.
//! A `LOOK` line is a measurement to be read by hand; what was measured is in that table.

use std::sync::Arc;
use std::time::Instant;

use bytes::Bytes;
use k1drive_cloud::{
    CloudDrive, CloudError, CloudItemId, CloudItemState, ItemMove, UploadPartAnswer, UploadTarget, WritePrecondition,
};
use k1drive_google_drive::md5_hasher::Md5Hasher;
use k1drive_google_drive::sign_in::READ_ONLY_SCOPE;
use k1drive_google_drive::GoogleDrive;
use reqwest::Method;
use serde_json::{json, Value};
use url::Url;

use super::guard::{GoogleGuard, FOLDER};
use super::sign_in::{self, AppRegistration};
use crate::checks::{part_of, show, Outcome};
use crate::harness::Api;
use Outcome::{Fail, Manual, Pass};

/// The time every file is given, plus an offset per write: 2023-11-14.
const T0: i64 = 1_700_000_000;

/// The MD5 of no bytes.
const EMPTY_MD5: &str = "d41d8cd98f00b204e9800998ecf8427e";

/// A PNG of one pixel: a content Google can make a thumbnail of.
const PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8, 0xcf, 0xc0, 0xf0, 0x1f, 0x00, 0x05, 0x00, 0x01, 0xff, 0x89, 0x99, 0x3d, 0x1d, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

/// Google's kinds of item with no bytes, as a create of metadata names them.
const KINDS: &[&str] = &["document", "spreadsheet", "presentation", "drawing", "form"];

/// Pulls a `Result` out, or ends the check with a failure that says what was being done.
macro_rules! step {
    ($what:expr, $result:expr) => {
        match $result {
            Ok(value) => value,
            Err(e) => return Fail(format!("{}: {e}", $what)),
        }
    };
}

pub struct Run {
    pub drive: GoogleDrive,
    pub api: Api,
    pub guard: Arc<GoogleGuard>,
    pub folder: String,
    /// The proxy's base, for a drive of another token.
    pub base: Url,
    /// Where the feed stood before the run.
    pub start_token: String,
    pub sign_in: Option<(AppRegistration, String)>,
}

fn id(text: &str) -> CloudItemId {
    CloudItemId::new(text)
}

/// The precondition of a write planned from `state`.
fn planned_from(state: &CloudItemState) -> WritePrecondition {
    WritePrecondition { item_tag: state.item_tag.clone(), cloud_content_tag: state.content.as_ref().and_then(|content| content.content_tag.clone()), synced_content_tag: None }
}

impl Run {
    /// Every check, in order, each printed as it ends. They stop at the guard's first refusal.
    pub async fn all(&mut self) -> Vec<(&'static str, Outcome)> {
        let mut done = Vec::new();
        let early_id = self.drive.request_item_id().await.ok().flatten();
        let began = Instant::now();
        macro_rules! check {
            ($name:expr, $call:expr) => {
                if self.guard.refused().is_none() {
                    let outcome = $call.await;
                    show($name, &outcome);
                    done.push(($name, outcome));
                }
            };
        }
        check!("names: one name twice, and names that differ by case, are all taken", self.names_not_unique());
        check!("a name's Unicode is kept as sent", self.unicode_kept());
        check!("an empty file sent whole has the MD5 of no bytes; one made of metadata alone", self.empty_files());
        check!("modifiedTime is kept as sent", self.time_kept());
        check!("an upload in parts: 308 with Range, the progress, then the file and its MD5, and the file again from the session", self.upload_in_parts());
        check!("an open session holds no name; what its DELETE does", self.session_holds_nothing());
        check!("a second create with a taken id answers 409, and GoogleDrive reads it as made", self.taken_id());
        check!("a move and a rename in one PATCH", self.move_and_rename());
        check!("a write refused when another client changed the item since", self.changed_since());
        check!("Google's kinds: no MD5, their webViewLink, their download refused", self.google_kinds());
        check!("a shortcut: no MD5, its webViewLink", self.shortcut());
        check!("sha256Checksum and thumbnailLink of a binary file", self.binary_extras());
        check!("a folder back from the trash: what the feed names", self.folder_back());
        check!("a child changed: is its folder in the feed", self.child_changed());
        check!("a folder trashed: what the feed names of its children", self.folder_trashed());
        check!("how many folders one query of the walk names", self.folders_per_query());
        check!("a page token that is old, and one that is no token", self.page_tokens());
        check!("the test account's quota", self.quota());
        check!("a generated id kept since the run's start", self.early_id(early_id, began));
        check!("a refresh without the client secret", self.refresh_without_secret());
        check!("a refresh asking drive.readonly: its scope, and a write with it", self.read_only_refresh());
        done
    }

    /// A new empty file `name` in `parent`, at `T0 + offset`.
    async fn empty(&self, parent: &str, name: &str, offset: i64) -> Result<CloudItemState, CloudError> {
        self.drive.send_empty_file(&UploadTarget::NewFile { parent: id(parent), name: name.into(), requested_id: None }, T0 + offset).await
    }

    /// The raw resource of `item`, with `fields`.
    async fn raw(&self, item: &str, fields: &str) -> Result<(u16, Value), String> {
        self.api.send(Method::GET, &["drive", "v3", "files", item], &[("fields", fields)], None).await
    }

    /// The changes since `token`, as Google lists them.
    async fn changes_since(&self, token: &str) -> Result<Vec<Value>, String> {
        let fields = "nextPageToken,newStartPageToken,changes(changeType,removed,fileId,file(id,name,trashed,parents))";
        let (status, page) = self.api.send(Method::GET, &["drive", "v3", "changes"], &[("pageToken", token), ("restrictToMyDrive", "true"), ("includeRemoved", "true"), ("fields", fields)], None).await?;
        match status {
            200 => Ok(page.get("changes").and_then(Value::as_array).cloned().unwrap_or_default()),
            _ => Err(format!("changes.list answered {status}: {page}")),
        }
    }

    async fn feed_token(&self) -> Result<String, String> {
        let (status, start) = self.api.send(Method::GET, &["drive", "v3", "changes", "startPageToken"], &[], None).await?;
        start.get("startPageToken").and_then(Value::as_str).filter(|_| status == 200).map(str::to_owned).ok_or(format!("startPageToken answered {status}"))
    }

    async fn names_not_unique(&self) -> Outcome {
        let mut ids = Vec::new();
        for (n, name) in ["Name.txt", "Name.txt", "name.txt"].into_iter().enumerate() {
            ids.push(step!(format!("sending {name}"), self.empty(&self.folder, name, n as i64).await).item.item_id);
        }
        ids.sort_by(|a, b| a.as_str().cmp(b.as_str()));
        ids.dedup();
        match ids.len() {
            3 => Pass("three items, of Name.txt twice and name.txt: NameRule::NotUnique, no fold".into()),
            n => Fail(format!("{n} distinct items of three creates")),
        }
    }

    async fn unicode_kept(&self) -> Outcome {
        let decomposed = "e\u{301}te\u{301}.txt";
        let made = step!("sending a decomposed name", self.empty(&self.folder, decomposed, 3).await);
        let read = step!("reading it back", self.drive.read_item(&made.item.item_id).await);
        match read.name.as_str() {
            name if name == decomposed => Pass("kept byte for byte, decomposed".into()),
            name => Manual(format!("sent {:?}, kept {:?}", decomposed.as_bytes(), name.as_bytes())),
        }
    }

    async fn empty_files(&self) -> Outcome {
        let sent = step!("sending an empty file whole", self.empty(&self.folder, "empty.bin", 4).await);
        let hash = sent.content.as_ref().and_then(|content| content.hash.clone());
        let fields = "id,size,md5Checksum,mimeType";
        let (status, made) = step!("making a file of metadata alone", self.api.send(Method::POST, &["drive", "v3", "files"], &[("fields", fields)], Some(&json!({ "name": "metadata-only.bin", "parents": [self.folder] }))).await);
        let whole = match hash.as_ref().map(|hash| hash.as_str()) {
            Some(EMPTY_MD5) => "sent whole: the MD5 of no bytes".to_owned(),
            other => format!("sent whole: MD5 {other:?}"),
        };
        Manual(format!("{whole}; made of metadata alone ({status}): size {}, md5Checksum {}, mimeType {}", made["size"], made["md5Checksum"], made["mimeType"]))
    }

    async fn time_kept(&self) -> Outcome {
        let sent = step!("sending a file at T0+5", self.empty(&self.folder, "timed.txt", 5).await);
        let (_, raw) = step!("reading its time", self.raw(sent.item.item_id.as_str(), "modifiedTime").await);
        match sent.content.as_ref().map(|content| content.mtime) {
            Some(mtime) if mtime == T0 + 5 => Pass(format!("modifiedTime {}", raw["modifiedTime"])),
            other => Fail(format!("sent {}, kept {other:?} ({})", T0 + 5, raw["modifiedTime"])),
        }
    }

    async fn upload_in_parts(&self) -> Outcome {
        const UNIT: usize = 256 * 1024;
        let bytes: Bytes = (0..UNIT + 1000).map(|n| (n % 251) as u8).collect();
        let size = bytes.len() as u64;
        let target = UploadTarget::NewFile { parent: id(&self.folder), name: "parts.bin".into(), requested_id: None };
        let session = step!("opening a session", self.drive.open_upload(&target, size, T0 + 6).await);
        let first = step!("the first part", self.drive.send_upload_part(&target, &session, &part_of(&bytes, 0, UNIT as u64)).await);
        let UploadPartAnswer::More(progress) = first else { return Fail("the first part made the file".into()) };
        let UploadPartAnswer::More(asked) = step!("the session's progress", self.drive.read_upload_progress(&session).await) else { return Fail("the session answered a file before its last part".into()) };
        let last = step!("the last part", self.drive.send_upload_part(&target, &session, &part_of(&bytes, UNIT as u64, size)).await);
        let UploadPartAnswer::Done(made) = last else { return Fail("the last part did not make the file".into()) };
        let hash = made.content.as_ref().and_then(|content| content.hash.clone());
        // A lost answer of the last part is read from the session.
        let ended = step!("the session's progress after its last part", self.drive.read_upload_progress(&session).await);
        let answers_the_file = matches!(&ended, UploadPartAnswer::Done(file) if file.item.item_id == made.item.item_id);
        match (progress.next_offset, asked.next_offset, hash == Some(Md5Hasher::of(&bytes)), answers_the_file) {
            (next, again, true, true) if next == UNIT as u64 && again == next => Pass(format!("{size} bytes in two parts; the MD5 is the content's; the session answers the file after its last part")),
            (next, again, matches, answers) => Fail(format!("next offset {next}, asked again {again}, MD5 matches: {matches}, the session answers the file after its last part: {answers}")),
        }
    }

    async fn session_holds_nothing(&self) -> Outcome {
        let target = UploadTarget::NewFile { parent: id(&self.folder), name: "held.bin".into(), requested_id: None };
        let session = step!("opening a session", self.drive.open_upload(&target, 10, T0 + 7).await);
        let held = step!("looking for its name", self.drive.read_child(&id(&self.folder), "held.bin").await);
        let http = reqwest::Client::new();
        let deleted = step!("the session's DELETE", http.delete(&session.address).send().await.map_err(|e| e.without_url().to_string())).status().as_u16();
        let after = match self.drive.read_upload_progress(&session).await {
            Ok(UploadPartAnswer::More(progress)) => format!("goes on at {}", progress.next_offset),
            Ok(UploadPartAnswer::Done(file)) => format!("answers the file {}", file.item.item_id.as_str()),
            Err(error) => format!("answers {error:?}"),
        };
        let holds = if held.is_some() { "an item of its name is there" } else { "no item of its name" };
        Manual(format!("while open: {holds}; its DELETE answered {deleted}; after it, the session {after}"))
    }

    async fn taken_id(&self) -> Outcome {
        let requested = step!("asking for an id", self.drive.request_item_id().await).ok_or("no id");
        let requested = step!("asking for an id", requested);
        let made = step!("making a folder with it", self.drive.make_directory(&id(&self.folder), "with-id", Some(&requested)).await);
        let body = json!({ "name": "with-id-again", "mimeType": FOLDER, "parents": [self.folder], "id": requested.as_str() });
        let (status, answer) = step!("making another with the same id", self.api.send(Method::POST, &["drive", "v3", "files"], &[], Some(&body)).await);
        let again = step!("GoogleDrive making it again", self.drive.make_directory(&id(&self.folder), "with-id", Some(&requested)).await);
        match (made.item.item_id == requested, status, again.item.item_id == requested) {
            (true, 409, true) => Pass("made with the id; a second create answered 409; GoogleDrive read the first as made".into()),
            (kept, status, read) => Fail(format!("made with the id: {kept}; a second create answered {status} ({answer}); read as made: {read}")),
        }
    }

    async fn move_and_rename(&self) -> Outcome {
        let to = step!("making a folder", self.drive.make_directory(&id(&self.folder), "moved-into", None).await);
        let file = step!("sending a file", self.empty(&self.folder, "to-move.txt", 8).await);
        let change = ItemMove { name: Some("moved.txt".into()), parent: Some(to.item.item_id.clone()), mtime: Some(T0 + 9) };
        let moved = step!("moving and renaming it", self.drive.move_item(&file.item.item_id, &change, &planned_from(&file)).await);
        match (moved.name.as_str(), moved.parent.map(|parent| parent.item_id), moved.content.map(|content| content.mtime)) {
            ("moved.txt", Some(parent), Some(mtime)) if parent == to.item.item_id && mtime == T0 + 9 => Pass("name, folder and time in one PATCH".into()),
            other => Fail(format!("after the PATCH: {other:?}")),
        }
    }

    async fn changed_since(&self) -> Outcome {
        let file = step!("sending a file", self.empty(&self.folder, "changed.txt", 10).await);
        let body = json!({ "name": "changed-elsewhere.txt" });
        let (status, _) = step!("renaming it as another client", self.api.send(Method::PATCH, &["drive", "v3", "files", file.item.item_id.as_str()], &[], Some(&body)).await);
        match (status, self.drive.remove_item(&file.item.item_id, &planned_from(&file)).await) {
            (200, Err(CloudError::ItemChanged)) => Pass("the read before the removal found the rename: ItemChanged".into()),
            (status, answer) => Fail(format!("the rename answered {status}; the removal {answer:?}")),
        }
    }

    async fn google_kinds(&self) -> Outcome {
        let mut found = Vec::new();
        for kind in KINDS {
            let body = json!({ "name": format!("a {kind}"), "mimeType": format!("application/vnd.google-apps.{kind}"), "parents": [self.folder] });
            let (status, made) = step!(format!("making a {kind}"), self.api.send(Method::POST, &["drive", "v3", "files"], &[("fields", "id,md5Checksum,webViewLink")], Some(&body)).await);
            let Some(item) = made.get("id").and_then(Value::as_str).filter(|_| status == 200) else {
                found.push(format!("{kind}: made? {status}"));
                continue;
            };
            let (download, refusal) = step!(format!("downloading the {kind}"), self.api.send(Method::GET, &["drive", "v3", "files", item], &[("alt", "media")], None).await);
            let reason = refusal.pointer("/error/errors/0/reason").and_then(Value::as_str).unwrap_or_default();
            found.push(format!("{kind}: md5 {}, page {}, download {download} {reason}", made["md5Checksum"], made["webViewLink"]));
        }
        Manual(found.join("; "))
    }

    async fn shortcut(&self) -> Outcome {
        let target = step!("sending its target", self.empty(&self.folder, "target.txt", 11).await);
        let body = json!({ "name": "a shortcut", "mimeType": "application/vnd.google-apps.shortcut", "parents": [self.folder], "shortcutDetails": { "targetId": target.item.item_id.as_str() } });
        let (status, made) = step!("making a shortcut", self.api.send(Method::POST, &["drive", "v3", "files"], &[("fields", "id,md5Checksum,webViewLink")], Some(&body)).await);
        Manual(format!("made {status}: md5 {}, page {}", made["md5Checksum"], made["webViewLink"]))
    }

    async fn binary_extras(&self) -> Outcome {
        let target = UploadTarget::NewFile { parent: id(&self.folder), name: "pixel.png".into(), requested_id: None };
        let session = step!("opening a session", self.drive.open_upload(&target, PNG.len() as u64, T0 + 12).await);
        let sent = step!("sending the PNG", self.drive.send_upload_part(&target, &session, &part_of(&Bytes::from_static(PNG), 0, PNG.len() as u64)).await);
        let UploadPartAnswer::Done(made) = sent else { return Fail("the one part did not make the file".into()) };
        let (_, raw) = step!("reading its extras", self.raw(made.item.item_id.as_str(), "sha256Checksum,thumbnailLink,hasThumbnail").await);
        Manual(format!("sha256Checksum {}; thumbnailLink {} (hasThumbnail {}; a thumbnail may come later)", raw["sha256Checksum"], raw["thumbnailLink"], raw["hasThumbnail"]))
    }

    /// The names of the items `changes` lists, with what they say.
    fn named(changes: &[Value]) -> String {
        let named: Vec<String> = changes
            .iter()
            .map(|change| match change.get("file") {
                Some(file) => format!("{}{}", file["name"].as_str().unwrap_or_default(), if file["trashed"] == json!(true) { " (trashed)" } else { "" }),
                None => format!("{} (removed)", change["fileId"].as_str().unwrap_or_default()),
            })
            .collect();
        format!("[{}]", named.join(", "))
    }

    async fn folder_back(&self) -> Outcome {
        let folder = step!("making a folder", self.drive.make_directory(&id(&self.folder), "back", None).await);
        step!("sending a file into it", self.empty(folder.item.item_id.as_str(), "below-back.txt", 13).await);
        step!("trashing the folder", self.drive.remove_directory(&folder.item.item_id).await);
        let token = step!("the feed's token", self.feed_token().await);
        let (status, _) = step!("bringing it back", self.api.send(Method::PATCH, &["drive", "v3", "files", folder.item.item_id.as_str()], &[], Some(&json!({ "trashed": false }))).await);
        let changes = step!("reading the feed", self.changes_since(&token).await);
        Manual(format!("brought back ({status}); the feed names {}", Self::named(&changes)))
    }

    async fn child_changed(&self) -> Outcome {
        let folder = step!("making a folder", self.drive.make_directory(&id(&self.folder), "parent-of-changed", None).await);
        let child = step!("sending a file into it", self.empty(folder.item.item_id.as_str(), "child.txt", 14).await);
        let token = step!("the feed's token", self.feed_token().await);
        let change = ItemMove { name: Some("child-renamed.txt".into()), parent: None, mtime: None };
        step!("renaming the child", self.drive.move_item(&child.item.item_id, &change, &planned_from(&child)).await);
        let changes = step!("reading the feed", self.changes_since(&token).await);
        Manual(format!("the feed names {}", Self::named(&changes)))
    }

    async fn folder_trashed(&self) -> Outcome {
        let folder = step!("making a folder", self.drive.make_directory(&id(&self.folder), "trashed", None).await);
        step!("sending a file into it", self.empty(folder.item.item_id.as_str(), "below-trashed.txt", 15).await);
        let token = step!("the feed's token", self.feed_token().await);
        step!("trashing the folder", self.drive.remove_directory(&folder.item.item_id).await);
        let changes = step!("reading the feed", self.changes_since(&token).await);
        Manual(format!("the feed names {}", Self::named(&changes)))
    }

    async fn folders_per_query(&self) -> Outcome {
        let mut answers = Vec::new();
        for count in [50, 100, 200, 400] {
            let parents: Vec<String> = (0..count).map(|_| format!("'{}' in parents", self.folder)).collect();
            let query = format!("({}) and trashed = false", parents.join(" or "));
            let (status, _) = step!(format!("a query of {count} folders"), self.api.send(Method::GET, &["drive", "v3", "files"], &[("q", &query), ("pageSize", "1"), ("fields", "files(id)")], None).await);
            answers.push(format!("{count}: {status}"));
        }
        Manual(answers.join(", "))
    }

    async fn page_tokens(&self) -> Outcome {
        let old = self.changes_since("1").await.map(|changes| format!("{} changes", changes.len())).unwrap_or_else(|e| e);
        let none = self.changes_since("not-a-token").await.map(|changes| format!("{} changes", changes.len())).unwrap_or_else(|e| e);
        let start = self.changes_since(&self.start_token).await.map(|changes| format!("{} changes", changes.len())).unwrap_or_else(|e| e);
        Manual(format!("token 1: {old}; no token: {none}; the run's start token: {start}"))
    }

    async fn quota(&self) -> Outcome {
        let (status, about) = step!("about", self.api.send(Method::GET, &["drive", "v3", "about"], &[("fields", "storageQuota")], None).await);
        Manual(format!("{status}: {}", about["storageQuota"]))
    }

    async fn early_id(&self, early: Option<CloudItemId>, began: Instant) -> Outcome {
        let Some(early) = early else { return Fail("no id was given at the run's start".into()) };
        match self.drive.make_directory(&id(&self.folder), "with-early-id", Some(&early)).await {
            Ok(made) if made.item.item_id == early => Pass(format!("taken after {} s", began.elapsed().as_secs())),
            other => Fail(format!("after {} s: {other:?}", began.elapsed().as_secs())),
        }
    }

    async fn refresh_without_secret(&self) -> Outcome {
        let Some((registration, refresh)) = &self.sign_in else { return Manual("no sign-in in this run".into()) };
        let without = AppRegistration { client_secret: String::new(), ..registration.clone() };
        let client = k1drive_oauth::oauth_client::OAuthClient::new(
            k1drive_proxy::http_client::HttpClient::direct(),
            k1drive_google_drive::sign_in::Endpoints::google().oauth_endpoints(),
            without.client_id,
            k1drive_google_drive::sign_in::READ_WRITE_SCOPE,
        );
        match client.refresh(refresh).await {
            Ok(_) => Manual("refreshed without the secret".into()),
            Err(error) => Manual(format!("refused without the secret: {error}")),
        }
    }

    async fn read_only_refresh(&self) -> Outcome {
        let Some((registration, refresh)) = &self.sign_in else { return Manual("no sign-in in this run".into()) };
        let (token, granted) = match sign_in::access_token(registration, refresh, READ_ONLY_SCOPE).await {
            Ok(answer) => answer,
            Err(error) => return Manual(format!("a refresh asking drive.readonly: {error}")),
        };
        let narrowed = super::drive_through(&self.base, &token);
        let write = narrowed.make_directory(&id(&self.folder), "written-read-only", None).await;
        Manual(format!("granted {granted}; a folder made with that token: {:?}", write.map(|made| made.name)))
    }
}
