//! A fake Google Drive for the daemon's tests and the VM suite (built with `fault-injection`):
//! My Drive in memory behind a wiremock server, answering the requests `GoogleDrive` makes as
//! the Drive API v3 documents them (`docs/design/google-drive.md` §9.3). Any number of items
//! under one name; a removal is a move to the trash, which takes a folder's items with it; a
//! change feed whose page token is a position in the drive's changes; ids handed out by
//! `files.generateIds`, a create with one taken refused `409`; multipart uploads; resumable
//! sessions that make or change their file at the last part, and answer a status query after
//! it with the file. Google's own documents (Docs, Sheets, shortcuts…) have no bytes: a
//! download of one is refused `403 fileNotDownloadable`. Never a real network.
//!
//! **Tested** against `GoogleDrive` itself:
// test: a_full_listing_walks_my_drive_and_the_feed_then_brings_each_change
// test: a_new_item_is_made_with_a_requested_id_and_a_create_again_with_it_answers_the_item
// test: an_upload_session_makes_its_file_at_the_last_part_and_answers_a_status_query_after_it
// test: a_download_is_ranged_and_a_document_reads_as_its_page
// test: two_items_of_one_name_are_both_listed_and_a_read_by_name_finds_the_first_made
// test: a_move_renames_and_moves_and_a_removal_trashes
// test: the_quota_is_the_drives_limit_or_none

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use k1drive_cloud::timestamps::{format_rfc3339, parse_rfc3339};
use k1drive_google_drive::drive_api::{DriveApiClient, RetryPolicy};
use k1drive_google_drive::md5_hasher::Md5Hasher;
use k1drive_google_drive::GoogleDrive;
use k1drive_oauth::token::StaticToken;
use k1drive_proxy::http_client::HttpClient;
use serde_json::{json, Value};
use url::Url;
use wiremock::matchers::any;
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

use crate::fake_onedrive::logged_route;

/// The id of My Drive's root folder.
pub const ROOT: &str = "R";

/// A folder's MIME type.
pub const FOLDER: &str = "application/vnd.google-apps.folder";

/// The MIME type of a Google Sheet: one of Google's documents, which have no bytes.
pub const SHEET: &str = "application/vnd.google-apps.spreadsheet";

/// When the drive's first item was made: each later one a second after the one before.
const FIRST_CREATED: i64 = 1_700_000_000;

/// An item of the drive.
#[derive(Debug, Clone)]
pub struct FakeFile {
    pub id: String,
    /// `None` for the root alone.
    pub parent: Option<String>,
    pub name: String,
    pub mime_type: String,
    /// A file's bytes; nothing for a folder or a document.
    pub content: Vec<u8>,
    /// Rises with every content: the file's `headRevisionId` is `r<revision>`.
    pub revision: u64,
    pub mtime: i64,
    pub created: i64,
    pub trashed: bool,
}

impl FakeFile {
    pub fn is_folder(&self) -> bool {
        self.mime_type == FOLDER
    }

    /// One of Google's own documents: no bytes, a page.
    fn is_document(&self) -> bool {
        !self.is_folder() && self.mime_type.starts_with("application/vnd.google-apps.")
    }

    fn has_bytes(&self) -> bool {
        !self.is_folder() && !self.is_document()
    }

    /// The page the item opens: Google's address for its kind.
    fn page(&self) -> String {
        let id = &self.id;
        match self.mime_type.strip_prefix("application/vnd.google-apps.") {
            Some("folder") => format!("https://drive.google.com/drive/folders/{id}"),
            Some("document") => format!("https://docs.google.com/document/d/{id}/edit"),
            Some("spreadsheet") => format!("https://docs.google.com/spreadsheets/d/{id}/edit"),
            Some("presentation") => format!("https://docs.google.com/presentation/d/{id}/edit"),
            _ => format!("https://drive.google.com/file/d/{id}/view"),
        }
    }
}

/// What an upload session writes.
enum SessionTarget {
    /// A new file of the metadata the session was opened with.
    New(Value),
    /// The content of an existing file, at the time the session was opened with.
    Existing { id: String, mtime: Option<i64> },
}

struct Session {
    target: SessionTarget,
    size: u64,
    data: Vec<u8>,
}

/// Requests of `method` whose route holds `fragment`: what a test asks of them, and how many
/// times.
struct Asked<T> {
    method: String,
    fragment: String,
    what: T,
    times: u32,
}

impl<T> Asked<T> {
    fn new(method: &str, fragment: &str, what: T, times: u32) -> Self {
        Self { method: method.into(), fragment: fragment.into(), what, times }
    }
}

/// The first of `asked` that `method` and `route` match and is not used up, used once.
fn take<'a, T>(asked: &'a mut [Asked<T>], method: &str, route: &str) -> Option<&'a mut T> {
    let found = asked.iter_mut().find(|asked| asked.method == method && route.contains(asked.fragment.as_str()) && asked.times > 0)?;
    found.times -= 1;
    Some(&mut found.what)
}

/// The drive: its items, its changes, and what a test asked of its answers.
#[derive(Default)]
pub struct MyDrive {
    files: BTreeMap<String, FakeFile>,
    /// Every item that changed, in order: a page token of the feed is a position in it.
    changes: Vec<String>,
    /// The ids `files.generateIds` handed out that no item has yet.
    generated: BTreeSet<String>,
    sessions: HashMap<String, Session>,
    /// The sessions that made or changed their file, with its id: a status query of one
    /// answers the file, as Google's does.
    finished: HashMap<String, String>,
    counter: u64,
    base: String,
    /// The storage limit; none for a drive with no limit.
    pub limit: Option<u64>,
    /// Every request: method and route ([`logged_route`]).
    pub log: Vec<(String, String)>,
    script: Vec<Asked<ResponseTemplate>>,
    /// Throttled requests, answered `429` with `Retry-After`: (how many to let through
    /// first, seconds).
    throttles: Vec<Asked<(u32, u32)>>,
    delays: Vec<Asked<Duration>>,
    /// Requests carried out whose answer is lost: `504`.
    lost: Vec<Asked<()>>,
    /// The bytes of the next part a session holds, fewer than were sent: Google may take less
    /// than a part, and its `308` says where it stands.
    next_part_held: Option<usize>,
}

impl MyDrive {
    fn next(&mut self) -> u64 {
        self.counter += 1;
        self.counter
    }

    fn insert(&mut self, file: FakeFile) {
        self.changes.push(file.id.clone());
        self.files.insert(file.id.clone(), file);
    }

    fn make(&mut self, id: &str, parent: &str, name: &str, mime_type: &str, content: Vec<u8>, mtime: Option<i64>) {
        let created = FIRST_CREATED + self.next() as i64;
        let file = FakeFile { id: id.into(), parent: Some(parent.into()), name: name.into(), mime_type: mime_type.into(), content, revision: 1, mtime: mtime.unwrap_or(created), created, trashed: false };
        self.insert(file);
    }

    /// A folder `id` in `parent` under `name`.
    pub fn add_folder(&mut self, id: &str, parent: &str, name: &str) {
        self.make(id, parent, name, FOLDER, Vec::new(), None);
    }

    /// A file `id` with `content` in `parent` under `name`.
    pub fn add_file(&mut self, id: &str, parent: &str, name: &str, content: &[u8]) {
        self.make(id, parent, name, "application/octet-stream", content.to_vec(), None);
    }

    /// One of Google's documents, of the MIME type `mime_type` ([`SHEET`]…).
    pub fn add_document(&mut self, id: &str, parent: &str, name: &str, mime_type: &str) {
        self.make(id, parent, name, mime_type, Vec::new(), None);
    }

    pub fn file(&self, id: &str) -> Option<&FakeFile> {
        self.files.get(id)
    }

    /// The paths of the items not in the trash, `a/b` below the root, sorted; an item of a
    /// name another holds too is there as often.
    pub fn paths(&self) -> Vec<String> {
        let mut paths: Vec<String> = self.files.values().filter(|file| !file.trashed && file.id != ROOT).filter_map(|file| self.path_of(&file.id)).collect();
        paths.sort();
        paths
    }

    /// The item not in the trash at `path`; of several of that path, the first made.
    pub fn at(&self, path: &str) -> Option<&FakeFile> {
        let mut found: Vec<&FakeFile> = self.files.values().filter(|file| !file.trashed && self.path_of(&file.id).as_deref() == Some(path)).collect();
        found.sort_by_key(|file| (file.created, file.id.clone()));
        found.into_iter().next()
    }

    /// The ids of the items in the trash, sorted.
    pub fn trashed(&self) -> Vec<String> {
        self.files.values().filter(|file| file.trashed).map(|file| file.id.clone()).collect()
    }

    fn path_of(&self, id: &str) -> Option<String> {
        let file = self.files.get(id)?;
        match file.parent.as_deref() {
            None => Some(String::new()),
            Some(ROOT) => Some(file.name.clone()),
            Some(parent) => Some(format!("{}/{}", self.path_of(parent)?, file.name)),
        }
    }

    /// The file `id` holds `content` from now on, as another client wrote it.
    pub fn edit(&mut self, id: &str, content: &[u8]) {
        let now = crate::clock::unix_now();
        if let Some(file) = self.files.get_mut(id) {
            file.content = content.to_vec();
            file.revision += 1;
            file.mtime = now;
        }
        self.changes.push(id.into());
    }

    /// The item `id` is in `parent` under `name` from now on.
    pub fn rename(&mut self, id: &str, parent: &str, name: &str) {
        if let Some(file) = self.files.get_mut(id) {
            file.parent = Some(parent.into());
            file.name = name.into();
        }
        self.changes.push(id.into());
    }

    /// The item `id`, and all below it, go to the trash (`trashed`) or come back from it.
    pub fn set_trashed(&mut self, id: &str, trashed: bool) {
        let mut below = vec![id.to_owned()];
        while let Some(at) = below.pop() {
            if let Some(file) = self.files.get_mut(&at) {
                file.trashed = trashed;
                self.changes.push(at.clone());
            }
            below.extend(self.files.values().filter(|file| file.parent.as_deref() == Some(at.as_str())).map(|file| file.id.clone()));
        }
    }

    /// The item `id` is gone for good: the feed says it removed.
    pub fn delete(&mut self, id: &str) {
        self.files.remove(id);
        self.changes.push(id.into());
    }

    /// The next `times` requests of `method` whose route holds `fragment` get `answer`.
    pub fn script(&mut self, method: &str, fragment: &str, answer: ResponseTemplate, times: u32) {
        self.script.push(Asked::new(method, fragment, answer, times));
    }

    /// Requests of `method` whose route holds `fragment` are throttled — `429` with
    /// `Retry-After: seconds` — once `pass` of them went through, `times` times: the VM
    /// suite's way of holding an upload session half sent.
    pub fn throttle(&mut self, method: &str, fragment: &str, pass: u32, seconds: u32, times: u32) {
        self.throttles.push(Asked::new(method, fragment, (pass, seconds), times));
    }

    /// The next `times` requests of `method` whose route holds `fragment` answer after
    /// `wait`, otherwise as they would.
    pub fn delay(&mut self, method: &str, fragment: &str, wait: Duration, times: u32) {
        self.delays.push(Asked::new(method, fragment, wait, times));
    }

    /// The next `times` requests of `method` whose route holds `fragment` are carried out,
    /// and their answer lost: `504`.
    pub fn lose_answers(&mut self, method: &str, fragment: &str, times: u32) {
        self.lost.push(Asked::new(method, fragment, (), times));
    }

    /// The next part sent to a session is held only up to its first `held` bytes.
    pub fn hold_next_part_short(&mut self, held: usize) {
        self.next_part_held = Some(held);
    }

    /// How many requests of `method` had a route that holds `fragment`.
    pub fn count(&self, method: &str, fragment: &str) -> usize {
        self.log.iter().filter(|(logged, route)| logged == method && route.contains(fragment)).count()
    }

    /// How many upload sessions are open.
    pub fn open_sessions(&self) -> usize {
        self.sessions.len()
    }

    /// Every open upload session ends: its address answers `404` from now on.
    pub fn expire_sessions(&mut self) {
        self.sessions.clear();
    }

    fn usage(&self) -> u64 {
        self.files.values().filter(|file| file.has_bytes()).map(|file| file.content.len() as u64).sum()
    }

    /// The item as `files.get` answers it, with every field `GoogleDrive` asks for.
    fn resource(&self, file: &FakeFile) -> Value {
        let mut value = json!({
            "id": file.id, "name": file.name, "mimeType": file.mime_type, "trashed": file.trashed,
            "modifiedTime": format_rfc3339(file.mtime), "createdTime": format_rfc3339(file.created), "webViewLink": file.page(),
        });
        if let Some(parent) = &file.parent {
            value["parents"] = json!([parent]);
        }
        if file.has_bytes() {
            value["size"] = json!(file.content.len().to_string());
            value["md5Checksum"] = json!(Md5Hasher::of(&file.content).as_str());
            value["headRevisionId"] = json!(format!("r{}", file.revision));
        }
        value
    }

    fn answer_file(&self, id: &str) -> ResponseTemplate {
        match self.files.get(id) {
            Some(file) => ResponseTemplate::new(200).set_body_json(self.resource(file)),
            None => not_found(id),
        }
    }

    fn handle(&mut self, request: &Request) -> ResponseTemplate {
        let method = request.method.to_string();
        let route = logged_route(request);
        self.log.push((method.clone(), route.clone()));
        if let Some(answer) = take(&mut self.script, &method, &route) {
            return answer.clone();
        }
        if let Some(seconds) = self.throttled(&method, &route) {
            return refusal(429, "rateLimitExceeded", "Rate Limit Exceeded").insert_header("Retry-After", seconds.to_string().as_str());
        }
        let delay = take(&mut self.delays, &method, &route).copied();
        let answer = self.answer(request, &method);
        match delay {
            Some(wait) => answer.set_delay(wait),
            None => answer,
        }
    }

    /// The `Retry-After` seconds a request of `method` to `route` is throttled with, where a
    /// throttle holds it: once the requests it lets through first went through.
    fn throttled(&mut self, method: &str, route: &str) -> Option<u32> {
        let throttle = self.throttles.iter_mut().find(|asked| asked.method == method && route.contains(asked.fragment.as_str()) && asked.times > 0)?;
        let (pass, seconds) = &mut throttle.what;
        if *pass > 0 {
            *pass -= 1;
            return None;
        }
        throttle.times -= 1;
        Some(*seconds)
    }

    fn answer(&mut self, request: &Request, method: &str) -> ResponseTemplate {
        let segments: Vec<String> = request.url.path_segments().map(|segments| segments.map(str::to_owned).collect()).unwrap_or_default();
        let segments: Vec<&str> = segments.iter().map(String::as_str).collect();
        let query: HashMap<String, String> = request.url.query_pairs().into_owned().collect();
        let json = || serde_json::from_slice::<Value>(&request.body).unwrap_or_else(|_| json!({}));
        let resolved = |id: &str| if id == "root" { ROOT.to_owned() } else { id.to_owned() };
        match (method, segments.as_slice()) {
            ("GET", ["drive", "v3", "about"]) => self.about(),
            ("GET", ["drive", "v3", "changes", "startPageToken"]) => ResponseTemplate::new(200).set_body_json(json!({ "startPageToken": self.changes.len().to_string() })),
            ("GET", ["drive", "v3", "changes"]) => self.list_changes(&query),
            ("GET", ["drive", "v3", "files", "generateIds"]) => self.generate_ids(&query),
            ("GET", ["drive", "v3", "files"]) => self.list_files(&query),
            ("GET", ["drive", "v3", "files", id]) if query.get("alt").is_some_and(|alt| alt == "media") => self.download(&resolved(id), request),
            ("GET", ["drive", "v3", "files", id]) => self.answer_file(&resolved(id)),
            ("POST", ["drive", "v3", "files"]) => {
                let made = self.create(&json(), Vec::new());
                self.answer_written(made)
            }
            ("PATCH", ["drive", "v3", "files", id]) => self.update(&resolved(id), &json(), &query),
            ("POST", ["upload", "drive", "v3", "files"]) => self.upload(None, request, &query),
            ("PATCH", ["upload", "drive", "v3", "files", id]) => self.upload(Some(resolved(id)), request, &query),
            ("PUT", ["upload", "drive", "v3", "files", ..]) => self.send_to_session(request, &query),
            _ => refusal(404, "notFound", "Not Found"),
        }
    }

    fn about(&self) -> ResponseTemplate {
        let mut quota = json!({ "usage": self.usage().to_string() });
        if let Some(limit) = self.limit {
            quota["limit"] = json!(limit.to_string());
        }
        ResponseTemplate::new(200).set_body_json(json!({ "user": { "displayName": "Ann", "emailAddress": "ann@example.com" }, "storageQuota": quota }))
    }

    fn generate_ids(&mut self, query: &HashMap<String, String>) -> ResponseTemplate {
        let count = query.get("count").and_then(|count| count.parse::<u32>().ok()).unwrap_or(10);
        let ids: Vec<String> = (0..count).map(|_| format!("g{}", self.next())).collect();
        self.generated.extend(ids.iter().cloned());
        ResponseTemplate::new(200).set_body_json(json!({ "kind": "drive#generatedIds", "space": "drive", "ids": ids }))
    }

    /// A page of the files the query names, in the order they were made.
    fn list_files(&self, query: &HashMap<String, String>) -> ResponseTemplate {
        let Some(conditions) = query.get("q").and_then(|q| parse_query(q)) else { return refusal(400, "invalid", "Invalid Value") };
        let mut found: Vec<&FakeFile> = self.files.values().filter(|file| file.id != ROOT && conditions.iter().all(|condition| condition.holds(file))).collect();
        found.sort_by_key(|file| (file.created, file.id.clone()));
        let (from, size) = page_of(query);
        let files: Vec<Value> = found.iter().skip(from).take(size).map(|file| self.resource(file)).collect();
        let mut answer = json!({ "files": files });
        if from + size < found.len() {
            answer["nextPageToken"] = json!((from + size).to_string());
        }
        ResponseTemplate::new(200).set_body_json(answer)
    }

    /// The changes from the page token on: each item as it is now, once a page.
    fn list_changes(&self, query: &HashMap<String, String>) -> ResponseTemplate {
        let Some(from) = query.get("pageToken").and_then(|token| token.parse::<usize>().ok()).filter(|from| *from <= self.changes.len()) else {
            return refusal(400, "invalid", "Invalid Value");
        };
        let size = query.get("pageSize").and_then(|size| size.parse::<usize>().ok()).unwrap_or(100);
        let end = (from + size).min(self.changes.len());
        let mut ids: Vec<&String> = Vec::new();
        for id in self.changes[from..end].iter().rev() {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        ids.reverse();
        let changes: Vec<Value> = ids
            .into_iter()
            .map(|id| match self.files.get(id) {
                Some(file) => json!({ "changeType": "file", "removed": false, "fileId": id, "file": self.resource(file) }),
                None => json!({ "changeType": "file", "removed": true, "fileId": id }),
            })
            .collect();
        let mut answer = json!({ "changes": changes });
        match end < self.changes.len() {
            true => answer["nextPageToken"] = json!(end.to_string()),
            false => answer["newStartPageToken"] = json!(end.to_string()),
        }
        ResponseTemplate::new(200).set_body_json(answer)
    }

    fn download(&self, id: &str, request: &Request) -> ResponseTemplate {
        let Some(file) = self.files.get(id) else { return not_found(id) };
        if !file.has_bytes() {
            return refusal(403, "fileNotDownloadable", "Only files with binary content can be downloaded. Use Export with Docs Editors files.");
        }
        let total = file.content.len();
        let range = request.headers.get("range").and_then(|value| value.to_str().ok()).and_then(|value| value.strip_prefix("bytes="));
        let Some((first, last)) = range.and_then(|range| range.split_once('-')) else {
            return ResponseTemplate::new(200).set_body_bytes(file.content.clone());
        };
        let first: usize = first.parse().unwrap_or(0);
        let last = last.parse::<usize>().map_or(total.saturating_sub(1), |last| last.min(total.saturating_sub(1)));
        if first >= total {
            return refusal(416, "requestedRangeNotSatisfiable", "Request range not satisfiable");
        }
        ResponseTemplate::new(206).insert_header("Content-Range", format!("bytes {first}-{last}/{total}").as_str()).set_body_bytes(file.content[first..=last].to_vec())
    }

    /// `files.create`, and the end of an upload of a new file: an item of `metadata` with
    /// `content` (a folder's MIME type makes a folder). Its id; Google's refusal otherwise.
    fn create(&mut self, metadata: &Value, content: Vec<u8>) -> Result<String, ResponseTemplate> {
        let parent = metadata["parents"][0].as_str().map_or(ROOT, |parent| if parent == "root" { ROOT } else { parent }).to_owned();
        if !self.files.get(&parent).is_some_and(|folder| folder.is_folder() && !folder.trashed) {
            return Err(not_found(&parent));
        }
        let id = match metadata["id"].as_str() {
            Some(id) if self.files.contains_key(id) => return Err(refusal(409, "duplicate", "A file already exists with the provided ID.")),
            Some(id) if !self.generated.remove(id) => return Err(refusal(400, "invalid", "The provided file ID is not usable.")),
            Some(id) => id.to_owned(),
            None => format!("f{}", self.next()),
        };
        if self.limit.is_some_and(|limit| self.usage() + content.len() as u64 > limit) {
            return Err(refusal(403, "storageQuotaExceeded", "The user's Drive storage quota has been exceeded."));
        }
        let mime_type = metadata["mimeType"].as_str().unwrap_or("application/octet-stream");
        let name = metadata["name"].as_str().unwrap_or("Untitled");
        let mtime = metadata["modifiedTime"].as_str().and_then(parse_rfc3339);
        self.make(&id, &parent, name, mime_type, content, mtime);
        Ok(id)
    }

    /// `result` as Google answers it: the file, or the refusal.
    fn answer_written(&self, result: Result<String, ResponseTemplate>) -> ResponseTemplate {
        match result {
            Ok(id) => self.answer_file(&id),
            Err(refused) => refused,
        }
    }

    /// `files.update` of the metadata: the name, the time, the trash, and the folder by
    /// `addParents` and `removeParents`.
    fn update(&mut self, id: &str, metadata: &Value, query: &HashMap<String, String>) -> ResponseTemplate {
        let Some(file) = self.files.get(id) else { return not_found(id) };
        let parent = match (query.get("addParents"), query.get("removeParents")) {
            (Some(added), removed) => {
                if !self.files.get(added).is_some_and(|folder| folder.is_folder() && !folder.trashed) {
                    return not_found(added);
                }
                if removed.is_some_and(|removed| file.parent.as_ref() != Some(removed)) {
                    return refusal(400, "invalid", "The parent to remove is not a parent of the file.");
                }
                Some(added.clone())
            }
            (None, _) => None,
        };
        if let Some(trashed) = metadata["trashed"].as_bool() {
            self.set_trashed(id, trashed);
        }
        let Some(file) = self.files.get_mut(id) else { return not_found(id) };
        if let Some(parent) = parent {
            file.parent = Some(parent);
        }
        if let Some(name) = metadata["name"].as_str() {
            file.name = name.into();
        }
        if let Some(mtime) = metadata["modifiedTime"].as_str().and_then(parse_rfc3339) {
            file.mtime = mtime;
        }
        self.changes.push(id.into());
        self.answer_file(id)
    }

    /// The content of the existing file `id`, at `mtime` (now when none is given). Its id;
    /// Google's refusal otherwise.
    fn write_content(&mut self, id: &str, content: Vec<u8>, mtime: Option<i64>) -> Result<String, ResponseTemplate> {
        let Some(file) = self.files.get(id) else { return Err(not_found(id)) };
        if !file.has_bytes() {
            return Err(refusal(403, "forbidden", "The content of this file cannot be written."));
        }
        let grows = (content.len() as u64).saturating_sub(file.content.len() as u64);
        if self.limit.is_some_and(|limit| self.usage() + grows > limit) {
            return Err(refusal(403, "storageQuotaExceeded", "The user's Drive storage quota has been exceeded."));
        }
        let now = crate::clock::unix_now();
        if let Some(file) = self.files.get_mut(id) {
            file.content = content;
            file.revision += 1;
            file.mtime = mtime.unwrap_or(now);
        }
        self.changes.push(id.into());
        Ok(id.to_owned())
    }

    /// An upload to `upload/drive/v3/files`: the whole file in one request (`multipart`), or
    /// a session opened (`resumable`), its address in `Location`.
    fn upload(&mut self, existing: Option<String>, request: &Request, query: &HashMap<String, String>) -> ResponseTemplate {
        if let Some(id) = existing.as_deref().filter(|id| !self.files.contains_key(*id)) {
            return not_found(id);
        }
        match query.get("uploadType").map(String::as_str) {
            Some("multipart") => {
                let content_type = request.headers.get("content-type").and_then(|value| value.to_str().ok()).unwrap_or_default();
                let Some((metadata, content)) = read_multipart(content_type, &request.body) else { return refusal(400, "badContent", "The multipart body cannot be read.") };
                let written = match existing {
                    Some(id) => self.write_content(&id, content, metadata["modifiedTime"].as_str().and_then(parse_rfc3339)),
                    None => self.create(&metadata, content),
                };
                self.answer_written(written)
            }
            Some("resumable") => {
                let size = request.headers.get("x-upload-content-length").and_then(|value| value.to_str().ok()).and_then(|value| value.parse::<u64>().ok());
                let Some(size) = size else { return refusal(400, "badRequest", "No X-Upload-Content-Length") };
                let metadata = serde_json::from_slice::<Value>(&request.body).unwrap_or_else(|_| json!({}));
                let target = match existing {
                    Some(id) => SessionTarget::Existing { id, mtime: metadata["modifiedTime"].as_str().and_then(parse_rfc3339) },
                    None => SessionTarget::New(metadata),
                };
                let session = format!("s{}", self.next());
                self.sessions.insert(session.clone(), Session { target, size, data: Vec::new() });
                let address = format!("{}/upload/drive/v3/files?uploadType=resumable&upload_id={session}", self.base);
                ResponseTemplate::new(200).insert_header("Location", address.as_str())
            }
            _ => refusal(400, "badRequest", "Unknown uploadType"),
        }
    }

    /// A `PUT` to a session: a part (`Content-Range: bytes a-b/size`), or a status query
    /// (`bytes */size`). `308` with the bytes held while the file is not whole; the file
    /// once it is, also to a session that ended so.
    fn send_to_session(&mut self, request: &Request, query: &HashMap<String, String>) -> ResponseTemplate {
        let Some(session_id) = query.get("upload_id").cloned() else { return refusal(400, "badRequest", "No upload_id") };
        if let Some(id) = self.finished.get(&session_id).cloned() {
            return self.answer_file(&id);
        }
        let Some(session) = self.sessions.get_mut(&session_id) else { return refusal(404, "notFound", "The upload session is not there.") };
        let range = request.headers.get("content-range").and_then(|value| value.to_str().ok()).unwrap_or_default();
        let part = range.strip_prefix("bytes ").and_then(|range| range.split_once('/')).map(|(span, _)| span);
        if let Some((first, _)) = part.filter(|span| *span != "*").and_then(|span| span.split_once('-')) {
            let Ok(first) = first.parse::<usize>() else { return refusal(400, "badRequest", "Content-Range cannot be read") };
            if first > session.data.len() {
                return refusal(400, "badRequest", "A part begins after the bytes the session holds.");
            }
            session.data.truncate(first);
            let held = self.next_part_held.take().map_or(request.body.len(), |held| held.min(request.body.len()));
            session.data.extend_from_slice(&request.body[..held]);
        }
        if (session.data.len() as u64) < session.size {
            let held = session.data.len();
            let answer = ResponseTemplate::new(308);
            return match held {
                0 => answer,
                held => answer.insert_header("Range", format!("bytes=0-{}", held - 1).as_str()),
            };
        }
        let Some(Session { target, data, .. }) = self.sessions.remove(&session_id) else { return refusal(404, "notFound", "The upload session is not there.") };
        let written = match target {
            SessionTarget::New(metadata) => self.create(&metadata, data),
            SessionTarget::Existing { id, mtime } => self.write_content(&id, data, mtime),
        };
        if let Ok(id) = &written {
            self.finished.insert(session_id, id.clone());
        }
        self.answer_written(written)
    }
}

/// One condition of a `files.list` query, of the forms `GoogleDrive` writes.
#[derive(Debug, PartialEq, Eq)]
enum Condition {
    /// `'a' in parents`, or several joined by `or` in parentheses.
    InParents(Vec<String>),
    Name(String),
    Trashed(bool),
    MimeType(String),
    NotMimeType(String),
}

impl Condition {
    fn holds(&self, file: &FakeFile) -> bool {
        match self {
            Condition::InParents(parents) => file.parent.as_ref().is_some_and(|parent| parents.contains(parent)),
            Condition::Name(name) => file.name == *name,
            Condition::Trashed(trashed) => file.trashed == *trashed,
            Condition::MimeType(mime_type) => file.mime_type == *mime_type,
            Condition::NotMimeType(mime_type) => file.mime_type != *mime_type,
        }
    }
}

/// The conditions of `q`, all of which must hold; `None` for a form this fake does not read.
fn parse_query(q: &str) -> Option<Vec<Condition>> {
    split_outside(q, " and ").into_iter().map(|term| parse_term(term.trim())).collect()
}

fn parse_term(term: &str) -> Option<Condition> {
    if let Some(inner) = term.strip_prefix('(').and_then(|term| term.strip_suffix(')')) {
        let parents: Option<Vec<String>> = split_outside(inner, " or ").into_iter().map(|part| part.trim().strip_suffix(" in parents").and_then(unquote)).collect();
        return parents.map(Condition::InParents);
    }
    if let Some(parent) = term.strip_suffix(" in parents") {
        return unquote(parent).map(|parent| Condition::InParents(vec![parent]));
    }
    let (field, value) = match term.split_once(" != ") {
        Some((field, value)) => (format!("{field}!"), value),
        None => term.split_once(" = ").map(|(field, value)| (field.to_owned(), value))?,
    };
    match field.as_str() {
        "name" => unquote(value).map(Condition::Name),
        "trashed" => value.parse().ok().map(Condition::Trashed),
        "mimeType" => unquote(value).map(Condition::MimeType),
        "mimeType!" => unquote(value).map(Condition::NotMimeType),
        _ => None,
    }
}

/// `text` cut at each `separator` outside quotes and parentheses.
fn split_outside<'a>(text: &'a str, separator: &str) -> Vec<&'a str> {
    let (mut parts, mut start, mut depth, mut quoted, mut escaped) = (Vec::new(), 0, 0, false, false);
    let mut at = 0;
    while at < text.len() {
        let rest = &text[at..];
        let next = rest.chars().next().map_or(1, char::len_utf8);
        match rest.as_bytes()[0] {
            _ if escaped => escaped = false,
            b'\\' if quoted => escaped = true,
            b'\'' => quoted = !quoted,
            b'(' if !quoted => depth += 1,
            b')' if !quoted => depth -= 1,
            _ if !quoted && depth == 0 && rest.starts_with(separator) => {
                parts.push(&text[start..at]);
                at += separator.len();
                start = at;
                continue;
            }
            _ => {}
        }
        at += next;
    }
    parts.push(&text[start..]);
    parts
}

/// The text of a quoted string of a query: `'a\'b'` is `a'b`.
fn unquote(quoted: &str) -> Option<String> {
    let inner = quoted.trim().strip_prefix('\'')?.strip_suffix('\'')?;
    let (mut text, mut escaped) = (String::new(), false);
    for character in inner.chars() {
        match character {
            '\\' if !escaped => escaped = true,
            _ => {
                text.push(character);
                escaped = false;
            }
        }
    }
    Some(text)
}

/// Where a page of a list begins (`pageToken`, a position) and how long it is (`pageSize`).
fn page_of(query: &HashMap<String, String>) -> (usize, usize) {
    let from = query.get("pageToken").and_then(|token| token.parse().ok()).unwrap_or(0);
    let size = query.get("pageSize").and_then(|size| size.parse().ok()).unwrap_or(100);
    (from, size)
}

/// The metadata and the content of a `multipart/related` body of two parts.
fn read_multipart(content_type: &str, body: &[u8]) -> Option<(Value, Vec<u8>)> {
    let boundary = content_type.split("boundary=").nth(1)?.trim_matches('"');
    let first = format!("--{boundary}\r\n");
    let delimiter = format!("\r\n--{boundary}");
    let mut at = first.len().min(body.len());
    if !body.starts_with(first.as_bytes()) {
        return None;
    }
    let mut parts = Vec::new();
    loop {
        let content = find(body, b"\r\n\r\n", at)? + 4;
        let end = find(body, delimiter.as_bytes(), content)?;
        parts.push(&body[content..end]);
        at = end + delimiter.len();
        if body[at..].starts_with(b"--") {
            break;
        }
        at += 2;
    }
    let metadata = serde_json::from_slice(parts.first()?).ok()?;
    Some((metadata, parts.get(1).map(|content| content.to_vec()).unwrap_or_default()))
}

/// Where `needle` is in `haystack` from `from` on.
fn find(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    haystack.get(from..)?.windows(needle.len()).position(|window| window == needle).map(|at| at + from)
}

/// Google's refusal: `status`, with an error of `reason`.
fn refusal(status: u16, reason: &str, message: &str) -> ResponseTemplate {
    ResponseTemplate::new(status).set_body_json(json!({ "error": { "code": status, "message": message, "errors": [{ "domain": "global", "reason": reason, "message": message }] } }))
}

fn not_found(id: &str) -> ResponseTemplate {
    refusal(404, "notFound", &format!("File not found: {id}."))
}

struct Responder(Arc<Mutex<MyDrive>>);

impl Respond for Responder {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let mut drive = self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let route = logged_route(request);
        let lost = take(&mut drive.lost, &request.method.to_string(), &route).is_some();
        let answer = drive.handle(request);
        if lost { refusal(504, "backendError", "Gateway Timeout") } else { answer }
    }
}

/// The fake's server and its drive.
pub struct FakeGoogleDrive {
    pub server: MockServer,
    drive: Arc<Mutex<MyDrive>>,
}

impl FakeGoogleDrive {
    /// An empty My Drive: its root, [`ROOT`].
    pub async fn start() -> Self {
        let server = MockServer::start().await;
        let mut drive = MyDrive { base: server.uri(), ..MyDrive::default() };
        drive.insert(FakeFile { id: ROOT.into(), parent: None, name: "My Drive".into(), mime_type: FOLDER.into(), content: Vec::new(), revision: 1, mtime: FIRST_CREATED, created: FIRST_CREATED, trashed: false });
        let drive = Arc::new(Mutex::new(drive));
        // Behind anything a test mounts itself: an answer given by hand wins.
        Mock::given(any()).respond_with(Responder(Arc::clone(&drive))).with_priority(u8::MAX).mount(&server).await;
        Self { server, drive }
    }

    /// Runs `f` on the drive.
    pub fn with<T>(&self, f: impl FnOnce(&mut MyDrive) -> T) -> T {
        f(&mut self.drive.lock().unwrap_or_else(std::sync::PoisonError::into_inner))
    }

    pub fn client(&self) -> DriveApiClient {
        client_at(&self.server.uri())
    }

    /// The drive as the daemon reaches it: Google Drive's implementation over [`client`](Self::client).
    pub fn drive(&self) -> Arc<dyn k1drive_cloud::CloudDrive> {
        Arc::new(GoogleDrive::new(self.client()))
    }
}

/// The client of a fake Google Drive that listens at `address`, also one in another process
/// (the VM suite's `fake-google-drive`): a fixed token, a short wait when asked to wait.
pub fn client_at(address: &str) -> DriveApiClient {
    let base = Url::parse(&format!("{address}/")).expect("the fake's address");
    DriveApiClient::new(base, Arc::new(StaticToken::new("T")), &HttpClient::direct())
        .with_retry(RetryPolicy { attempts: 2, default_wait: Duration::from_millis(5), max_wait: Duration::from_millis(20) })
}

#[cfg(test)]
mod tests;
