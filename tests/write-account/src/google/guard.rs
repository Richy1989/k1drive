//! What every request must pass before the proxy forwards it to Google Drive
//! (`docs/design/google-drive.md` §9.4, guards 3 and 4): [`GoogleGuard`]. As OneDrive's guard, it
//! knows which phase the run is in, which items lie inside the run's own folder, and how much of
//! the run's budget is used; a request it refuses never leaves this machine, and after the first
//! refusal it admits nothing but the cleanup.
//!
//! No request of the Drive API names a path: each names items by id. Reads (`GET`) are admitted
//! anywhere. A create must name, as its one parent, an item inside the run folder, and may name
//! as its own id only one Google generated for this run; a change must name an item inside, and
//! move it only between items inside; an upload goes only to a session the run opened, within
//! the size it declared. The ids inside are learnt from Google's own answers: the run folder from
//! the answer that made it, then every item whose answer names an inside item as its parent.
//! The cleanup deletes the run folder for good, so nothing of the run stays in the trash.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, MutexGuard, PoisonError};

use percent_encoding::percent_decode_str;
use reqwest::header::{self, HeaderMap, HeaderValue};
use reqwest::Method;
use serde_json::{Map, Value};

use crate::guard::{check_name, content_range, object, Caps, Phase, CLEANUP_RESERVE, TOP};
use crate::proxy::{Forward, Gate, Links, Request, Target};

/// A folder's MIME type.
pub const FOLDER: &str = "application/vnd.google-apps.folder";

/// What a create or a change of an item's metadata may carry.
const METADATA_KEYS: &[&str] = &["name", "mimeType", "parents", "id", "modifiedTime", "trashed", "shortcutDetails"];

/// A Drive API path, decoded.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Route {
    /// `drive/v3/files`: a create of metadata.
    Files,
    /// `drive/v3/files/{id}`
    File(String),
    /// `upload/drive/v3/files`: a create with content.
    UploadNew,
    /// `upload/drive/v3/files/{id}`: an item's content.
    UploadInto(String),
    Other,
}

fn route(rel: &str) -> Route {
    let decoded: Vec<String> = rel.split('/').map(|segment| percent_decode_str(segment).decode_utf8_lossy().into_owned()).collect();
    match decoded.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["drive", "v3", "files"] => Route::Files,
        ["drive", "v3", "files", id] if !id.is_empty() => Route::File((*id).to_owned()),
        ["upload", "drive", "v3", "files"] => Route::UploadNew,
        ["upload", "drive", "v3", "files", id] if !id.is_empty() => Route::UploadInto((*id).to_owned()),
        _ => Route::Other,
    }
}

/// A query's value of `key`, decoded.
fn query_value(query: Option<&str>, key: &str) -> Option<String> {
    url::form_urlencoded::parse(query.unwrap_or_default().as_bytes()).find(|(name, _)| name == key).map(|(_, value)| value.into_owned())
}

struct Session {
    url: String,
    /// The content's size, as the session's opening declared it.
    size: u64,
}

struct State {
    phase: Phase,
    requests: u32,
    bytes: u64,
    root: Option<String>,
    /// The folders named [`TOP`] in the root: the run folder is made in one of them.
    tops: HashSet<String>,
    run_folder: Option<String>,
    inside: HashSet<String>,
    /// The ids Google generated for this run: the only ones a create may name.
    generated: HashSet<String>,
    sessions: HashMap<String, Session>,
    refused: Option<String>,
}

pub struct GoogleGuard {
    caps: Caps,
    run_id: String,
    state: Mutex<State>,
}

impl GoogleGuard {
    pub fn new(caps: Caps, run_id: String) -> GoogleGuard {
        let state = State {
            phase: Phase::Preflight,
            requests: 0,
            bytes: 0,
            root: None,
            tops: HashSet::new(),
            run_folder: None,
            inside: HashSet::new(),
            generated: HashSet::new(),
            sessions: HashMap::new(),
            refused: None,
        };
        GoogleGuard { caps, run_id, state: Mutex::new(state) }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Guards 1 and 2 have passed: writes may begin.
    pub fn arm(&self) {
        let mut state = self.state();
        if state.phase == Phase::Preflight {
            state.phase = Phase::Armed;
        }
    }

    /// The checks are over, or were cut short: from now on only reads and the run folder's own
    /// delete are admitted, with the requests held back for them.
    pub fn begin_cleanup(&self) {
        self.state().phase = Phase::Cleanup;
    }

    pub fn refused(&self) -> Option<String> {
        self.state().refused.clone()
    }

    pub fn run_folder(&self) -> Option<String> {
        self.state().run_folder.clone()
    }

    /// The folders named [`TOP`] in the root, as Google's answers showed them.
    pub fn tops(&self) -> Vec<String> {
        let mut tops: Vec<String> = self.state().tops.iter().cloned().collect();
        tops.sort();
        tops
    }

    /// Requests made and content bytes sent so far.
    pub fn usage(&self) -> (u32, u64) {
        let state = self.state();
        (state.requests, state.bytes)
    }

    /// Keeps the session at `url`, opened for `size` bytes, and answers the key the proxy hands
    /// out in its place.
    fn open_session(&self, url: String, size: u64) -> String {
        let mut state = self.state();
        let key = format!("s{}", state.sessions.len() + 1);
        state.sessions.insert(key.clone(), Session { url, size });
        key
    }

    fn decide(&self, state: &mut State, request: &Request<'_>) -> Result<Forward, String> {
        let cleanup = state.phase == Phase::Cleanup;
        if let Some(first) = state.refused.as_ref().filter(|_| !cleanup) {
            return Err(format!("the guard has already refused a request ({first}); nothing more is sent"));
        }
        let limit = if cleanup { self.caps.requests } else { self.caps.requests.saturating_sub(CLEANUP_RESERVE) };
        if state.requests >= limit {
            return Err(format!("the run's budget of {limit} requests is used up"));
        }
        match request.target {
            Target::Upload { key } => self.upload(state, request, key),
            Target::Api { rel, query } => self.api(state, request, rel, query),
        }
    }

    /// A part of a session's content, a question of where it stands (`bytes */<size>`), or its
    /// `DELETE`.
    fn upload(&self, state: &mut State, request: &Request<'_>, key: &str) -> Result<Forward, String> {
        let Some(session) = state.sessions.get(key) else {
            return Err("an upload address this run was not given".into());
        };
        let (url, size) = (session.url.clone(), session.size);
        if state.phase != Phase::Armed {
            return Err(format!("{} to an upload session after the checks", request.method));
        }
        match *request.method {
            Method::DELETE => Ok(Forward::Upload(url)),
            Method::PUT => {
                let range = request.header(header::CONTENT_RANGE).ok_or("a part without a Content-Range")?;
                if range == format!("bytes */{size}") && request.body.is_empty() {
                    return Ok(Forward::Upload(url));
                }
                let (first, last, total) = content_range(range).ok_or("a part without a readable Content-Range")?;
                if total != size || last >= total || last + 1 - first != request.body.len() as u64 {
                    return Err(format!("a part of bytes {first}-{last}/{total}, {} bytes long, does not fit its session of {size} bytes", request.body.len()));
                }
                self.content(state, request.body.len() as u64)?;
                Ok(Forward::Upload(url))
            }
            ref method => Err(format!("{method} to an upload session is not a request this run makes")),
        }
    }

    /// Counts `bytes` of content against the caps.
    fn content(&self, state: &mut State, bytes: u64) -> Result<(), String> {
        if bytes > self.caps.per_file {
            return Err(format!("{bytes} bytes in one request is over the cap of {} per file", self.caps.per_file));
        }
        if state.bytes + bytes > self.caps.per_run {
            return Err(format!("{bytes} more bytes would take the run past its cap of {} ({} sent so far)", self.caps.per_run, state.bytes));
        }
        state.bytes += bytes;
        Ok(())
    }

    fn api(&self, state: &mut State, request: &Request<'_>, rel: &str, query: Option<&str>) -> Result<Forward, String> {
        let method = request.method;
        if *method == Method::GET {
            return Ok(Forward::Api);
        }
        let what = format!("{method} {rel}");
        let route = route(rel);
        match state.phase {
            Phase::Preflight => return Err(format!("{what} before the preflight's guards passed")),
            Phase::Cleanup => {
                return match (&route, state.run_folder.as_deref()) {
                    (Route::File(id), Some(run)) if *method == Method::DELETE && id == run => Ok(Forward::Api),
                    _ => Err(format!("{what}: during the cleanup only the run folder's own delete is sent")),
                };
            }
            Phase::Armed => {}
        }
        let Some(run) = state.run_folder.clone() else {
            return self.bootstrap(state, method, &route, request.body, &what);
        };
        let changeable = |id: &str| -> Result<(), String> {
            match id == run {
                true => Err(format!("{what}: the run folder itself is changed only by the cleanup's delete")),
                false if state.inside.contains(id) => Ok(()),
                false => Err(format!("{what}: {id} is not inside the run folder /{TOP}/{}", self.run_id)),
            }
        };
        let upload_type = query_value(query, "uploadType");
        match (method, &route) {
            (&Method::POST, Route::Files) => {
                self.new_item(state, &object(request.body, &what)?, &what)?;
                Ok(Forward::Api)
            }
            (&Method::POST, Route::UploadNew) => {
                let metadata = self.content_metadata(state, request, upload_type.as_deref(), &what)?;
                self.new_item(state, &metadata, &what)?;
                Ok(Forward::Api)
            }
            (&Method::PATCH, Route::UploadInto(id)) => {
                changeable(id)?;
                let metadata = self.content_metadata(state, request, upload_type.as_deref(), &what)?;
                changed_metadata(&metadata, &what)?;
                Ok(Forward::Api)
            }
            (&Method::PATCH, Route::File(id)) => {
                changeable(id)?;
                for key in ["addParents", "removeParents"] {
                    for parent in query_value(query, key).iter().flat_map(|value| value.split(',')) {
                        if !state.inside.contains(parent) {
                            return Err(format!("{what}: {key} names {parent}, which is not inside the run folder"));
                        }
                    }
                }
                changed_metadata(&object(request.body, &what)?, &what)?;
                Ok(Forward::Api)
            }
            (&Method::DELETE, Route::File(id)) => {
                changeable(id)?;
                Ok(Forward::Api)
            }
            _ => Err(format!("{what} is not a request this harness makes")),
        }
    }

    /// A new item's metadata: in one folder inside, named plainly, with an id Google generated
    /// for this run where it names one.
    fn new_item(&self, state: &State, metadata: &Map<String, Value>, what: &str) -> Result<(), String> {
        if let Some(key) = metadata.keys().find(|key| !METADATA_KEYS.contains(&key.as_str())) {
            return Err(format!("{what}: {key} is not something a create here sends"));
        }
        check_name(metadata.get("name").and_then(Value::as_str).unwrap_or_default(), what)?;
        match metadata.get("parents").and_then(Value::as_array).map(Vec::as_slice) {
            Some([Value::String(parent)]) if state.inside.contains(parent) => {}
            _ => return Err(format!("{what}: a new item's one parent must be inside the run folder")),
        }
        if let Some(id) = metadata.get("id") {
            if !id.as_str().is_some_and(|id| state.generated.contains(id)) {
                return Err(format!("{what}: the id {id} is not one Google generated for this run"));
            }
        }
        if let Some(target) = metadata.get("shortcutDetails").and_then(|details| details.get("targetId")).and_then(Value::as_str) {
            if !state.inside.contains(target) {
                return Err(format!("{what}: a shortcut's target must be inside the run folder"));
            }
        }
        Ok(())
    }

    /// The metadata a request with content carries: the JSON body of a session's opening, whose
    /// declared size is within the cap; the first part of a content sent whole, whose bytes count
    /// against the caps.
    fn content_metadata(&self, state: &mut State, request: &Request<'_>, upload_type: Option<&str>, what: &str) -> Result<Map<String, Value>, String> {
        match upload_type {
            Some("resumable") => {
                let size: u64 = request.header("x-upload-content-length").and_then(|size| size.parse().ok()).ok_or_else(|| format!("{what}: a session's opening must declare its size"))?;
                if size > self.caps.per_file {
                    return Err(format!("{what}: a file of {size} bytes is over the cap of {} per file", self.caps.per_file));
                }
                if request.body.is_empty() {
                    return Ok(Map::new());
                }
                object(request.body, what)
            }
            Some("multipart") => {
                let content_type = request.header(header::CONTENT_TYPE).unwrap_or_default();
                let boundary = content_type.split(';').find_map(|part| part.trim().strip_prefix("boundary=")).ok_or_else(|| format!("{what}: a content sent whole with no boundary"))?;
                let metadata = first_part(request.body, boundary.trim_matches('"')).ok_or_else(|| format!("{what}: a content sent whole whose first part cannot be read"))?;
                self.content(state, request.body.len() as u64)?;
                object(metadata, what)
            }
            _ => Err(format!("{what}: only a session or a content sent whole is sent here")),
        }
    }

    /// Before the run folder exists, only a folder [`TOP`] in the root and the run folder in a
    /// folder [`TOP`] may be made, each exactly as the harness asks for it.
    fn bootstrap(&self, state: &State, method: &Method, route: &Route, body: &[u8], what: &str) -> Result<Forward, String> {
        let refused = || format!("{what}: nothing but the run folder may be made before it exists");
        if *method != Method::POST || *route != Route::Files {
            return Err(refused());
        }
        let body = object(body, what)?;
        let parent = match body.get("parents").and_then(Value::as_array).map(Vec::as_slice) {
            Some([Value::String(parent)]) => parent.clone(),
            _ => return Err(refused()),
        };
        let expected = if Some(&parent) == state.root.as_ref() {
            TOP
        } else if state.tops.contains(&parent) {
            self.run_id.as_str()
        } else {
            return Err(refused());
        };
        let exact = body.len() == 3 && body.get("name").and_then(Value::as_str) == Some(expected) && body.get("mimeType").and_then(Value::as_str) == Some(FOLDER);
        if !exact {
            return Err(format!("{what}: only the folder {expected} is made here"));
        }
        Ok(Forward::Api)
    }
}

/// A change of an item's metadata: its name, its time, whether it is in the trash.
fn changed_metadata(metadata: &Map<String, Value>, what: &str) -> Result<(), String> {
    for (key, value) in metadata {
        match key.as_str() {
            "name" => check_name(value.as_str().unwrap_or_default(), what)?,
            "modifiedTime" | "trashed" => {}
            other => return Err(format!("{what}: {other} is not something a change here sends")),
        }
    }
    Ok(())
}

/// The body of the first part of a `multipart/related` body.
fn first_part<'a>(body: &'a [u8], boundary: &str) -> Option<&'a [u8]> {
    let opening = format!("--{boundary}\r\n");
    let rest = body.strip_prefix(opening.as_bytes())?;
    let start = find(rest, b"\r\n\r\n")? + 4;
    let length = find(&rest[start..], format!("\r\n--{boundary}").as_bytes())?;
    Some(&rest[start..start + length])
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|window| window == needle)
}

impl Gate for GoogleGuard {
    fn admit(&self, request: &Request<'_>) -> Result<Forward, String> {
        let mut state = self.state();
        let verdict = self.decide(&mut state, request);
        match &verdict {
            Ok(_) => state.requests += 1,
            Err(why) => {
                if state.refused.is_none() {
                    state.refused = Some(why.clone());
                }
            }
        }
        verdict
    }

    fn record_refusal(&self, why: &str) {
        let mut state = self.state();
        if state.refused.is_none() {
            state.refused = Some(why.to_owned());
        }
    }

    /// No check of Google's reads the status of an answer it has no body of.
    fn answered(&self, _status: u16) {}

    /// Learns the root, the folders [`TOP`] in it, the run folder (only from the answer to the
    /// request that made it), the items inside, and the ids Google generated.
    fn learn(&self, method: &Method, rel: Option<&str>, status: u16, answer: &Value) {
        if !(200..300).contains(&status) {
            return;
        }
        let mut state = self.state();
        let route = rel.map(route);
        if rel == Some("drive/v3/files/root") {
            if let Some(id) = answer.get("id").and_then(Value::as_str) {
                state.root = Some(id.to_owned());
            }
        }
        if rel == Some("drive/v3/files/generateIds") {
            let ids = answer.get("ids").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str);
            state.generated.extend(ids.map(str::to_owned));
        }
        let made = *method == Method::POST && route == Some(Route::Files) && state.run_folder.is_none();
        let mut files: Vec<&Value> = vec![answer];
        files.extend(answer.get("files").and_then(Value::as_array).into_iter().flatten());
        files.extend(answer.get("changes").and_then(Value::as_array).into_iter().flatten().filter_map(|change| change.get("file")));
        for file in files {
            let Some(id) = file.get("id").and_then(Value::as_str) else { continue };
            let parents: Vec<&str> = file.get("parents").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).collect();
            let is_folder = file.get("mimeType").and_then(Value::as_str) == Some(FOLDER);
            let name = file.get("name").and_then(Value::as_str);
            if is_folder && name == Some(TOP) && state.root.as_deref().is_some_and(|root| parents.contains(&root)) {
                state.tops.insert(id.to_owned());
            }
            if made && is_folder && name == Some(self.run_id.as_str()) && parents.iter().any(|parent| state.tops.contains(*parent)) {
                state.run_folder = Some(id.to_owned());
                state.inside.insert(id.to_owned());
            }
            if parents.iter().any(|parent| state.inside.contains(*parent)) {
                state.inside.insert(id.to_owned());
            }
        }
    }

    /// A session's address is kept here and replaced by one of the proxy's own; a thumbnail's
    /// address, which the account's token would be sent to past the guard, is left only as the
    /// host and the size it names, for the run to report.
    fn rewrite(&self, links: &Links<'_>, request: &Request<'_>, status: u16, headers: &mut HeaderMap, answer: Option<&mut Value>) {
        let opening = matches!(request.target, Target::Api { query, .. } if query_value(query, "uploadType").as_deref() == Some("resumable"));
        if let (true, 200, Some(location)) = (opening, status, headers.get(header::LOCATION).and_then(|value| value.to_str().ok())) {
            let size = request.header("x-upload-content-length").and_then(|size| size.parse().ok()).unwrap_or(0);
            let key = self.open_session(location.to_owned(), size);
            if let Ok(value) = HeaderValue::from_str(&links.upload(&key)) {
                headers.insert(header::LOCATION, value);
            }
        }
        let Some(answer) = answer else { return };
        redact(answer);
        for key in ["files", "changes"] {
            for item in answer.get_mut(key).and_then(Value::as_array_mut).into_iter().flatten() {
                redact(item);
                if let Some(file) = item.get_mut("file") {
                    redact(file);
                }
            }
        }
    }
}

/// `file` with its thumbnail's address redacted ([`redact_thumbnail`]).
fn redact(file: &mut Value) {
    if let Some(redacted) = file.get("thumbnailLink").and_then(Value::as_str).map(redact_thumbnail) {
        file["thumbnailLink"] = Value::String(redacted);
    }
}

/// A thumbnail's address as the run reports it: `redacted://<host>/…<size>`, which no client
/// takes for an address it may send the token to.
pub fn redact_thumbnail(link: &str) -> String {
    let host = url::Url::parse(link).ok().and_then(|url| url.host_str().map(str::to_owned)).unwrap_or_default();
    let size = link.rsplit_once('=').map(|(_, size)| format!("={size}")).unwrap_or_default();
    format!("redacted://{host}/…{size}")
}
