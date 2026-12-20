//! A fake OneDrive for the daemon's tests (`listing/`, `mount/`, `cloud_steps/`, `account_folder/`)
//! and the VM suite (built with `fault-injection`): an in-memory drive behind a wiremock server,
//! answering the requests `DriveClient` makes as Graph documents them — `If-Match` on eTag or cTag,
//! `409` on a name taken (without case), a folder's cTag changing with anything below it, deletes
//! to a recycle bin, upload sessions with `Content-Range` — a new file's session holding its name
//! with an empty file until it completes or is cancelled, as OneDrive's does. It serves the drive's
//! notification endpoint and a local Engine.IO / Socket.IO websocket that sends a `notification`
//! event whenever the drive changes. Other drives the account's token reaches are fakes of their
//! own on the same server, addressed `drives/{id}/…` ([`Cloud::other_drive`]): the drive of a
//! folder shared with the account, which a shortcut of the account's drive points to
//! ([`Cloud::add_shortcut`]), listed by its folder's delta and read for its permissions: a change
//! in a folder shared to view only is refused `403`, as is every request about one whose owner
//! stopped sharing it ([`Cloud::share`]). Never a real network.

mod sockets;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use k1drive_proxy::http_client::HttpClient;
use serde_json::{json, Value};
use url::Url;
use wiremock::matchers::any;
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

use k1drive_cloud::timestamps::format_rfc3339;
use k1drive_onedrive::drive::{DriveClient, RetryPolicy};
use k1drive_onedrive::quickxor::QuickXor;
use k1drive_oauth::token::StaticToken;

pub(crate) use sockets::FakeSockets;

pub(crate) const ROOT: &str = "R";
/// The address the account's profile (`GET me`) gives: whom a permission names when it is the
/// account's.
pub(crate) const ME_ADDRESS: &str = "me@example.com";

#[derive(Debug, Clone)]
pub struct FakeItem {
    pub id: String,
    pub parent: Option<String>,
    pub name: String,
    pub folder: bool,
    pub content: Vec<u8>,
    pub hash: Option<String>,
    pub size: u64,
    pub item_tag: String,
    pub content_tag: String,
    pub mtime: i64,
}

enum Target {
    New { parent: String, name: String },
    Existing { id: String },
}

struct Session {
    target: Target,
    size: u64,
    data: Vec<u8>,
    mtime: i64,
    /// For an existing item, the cTag its content had when the session was opened: a
    /// change of the content meanwhile ends the session.
    opened_on_content_tag: Option<String>,
}

pub(crate) fn qx(content: &[u8]) -> String {
    let mut hasher = QuickXor::new();
    hasher.update(content);
    hasher.finish_base64()
}

/// OneDrive's implementation over a client that reaches no server: for a decision that
/// asks the drive only what it says without the network (its hash, its preconditions).
#[cfg(test)]
pub(crate) fn unreached_drive() -> Arc<dyn k1drive_cloud::CloudDrive> {
    let base = Url::parse("http://127.0.0.1:9/").expect("an address");
    Arc::new(k1drive_onedrive::OneDrive::new(DriveClient::new(base, Arc::new(StaticToken::new("T")), &HttpClient::direct())))
}

fn error(status: u16, code: &str) -> ResponseTemplate {
    ResponseTemplate::new(status).set_body_json(json!({ "error": { "code": code, "message": code } }))
}

/// `%XX` decoded.
fn decode(segment: &str) -> String {
    let bytes = segment.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(byte) = u8::from_str_radix(&segment[i + 1..i + 3], 16) {
                out.push(byte);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A request as the log keeps it: the decoded path below the server and, when it has
/// one, `?` and the decoded query (`me/drive?$select=quota`).
pub(crate) fn logged_route(request: &Request) -> String {
    let path = request.url.path_segments().map(|segments| segments.map(decode).collect::<Vec<_>>().join("/")).unwrap_or_default();
    match request.url.query() {
        Some(query) => format!("{path}?{}", decode(query)),
        None => path,
    }
}

/// An item moved to another directory of its drive ([`Cloud::rename`]): what the deltas of the
/// folders it left and came into answer of it.
struct Move {
    /// How many changes the drive had before it: a cursor up to this one is older.
    after: usize,
    item: String,
    from: String,
    to: String,
}

#[derive(Default)]
pub struct Cloud {
    pub(crate) items: BTreeMap<String, FakeItem>,
    /// OneDrive's recycle bin.
    pub bin: BTreeMap<String, FakeItem>,
    /// The items that are OneNote notebooks ([`add_notebook`](Self::add_notebook)): listed
    /// with a `package` facet beside a folder's, and the page that opens them, as Graph
    /// lists one.
    pub(crate) notebooks: BTreeSet<String>,
    sessions: HashMap<String, Session>,
    /// The empty file an open session of a new file holds its name with, by
    /// session: `child` finds it, and a new file of that name is refused
    /// `409` (`conflictBehavior: fail`), until the session completes or is
    /// cancelled. Not in the delta feed.
    placeholders: HashMap<String, FakeItem>,
    counter: u64,
    base: String,
    /// Scripted answers: (method, a fragment of the path, the answer, how many times).
    script: Vec<(String, String, ResponseTemplate, u32)>,
    /// Every request: method and decoded path below the server, with its query
    /// ([`logged_route`]).
    pub log: Vec<(String, String)>,
    /// The `If-Match` of every request that had one: path, tag.
    pub(crate) guards: Vec<(String, String)>,
    /// Every item that changed, in order: the delta feed's cursor is a
    /// position in it, as Graph's is.
    changes: Vec<String>,
    /// The moves between two directories, in order.
    moves: Vec<Move>,
    /// Each delta answers the whole drive again, whatever its token: a feed
    /// that repeats what did not change (an opt-in; Graph may do it).
    pub(crate) full_deltas: bool,
    /// Throttled requests: (method, a fragment of the path, how many to let
    /// through first, `Retry-After` seconds, how many to throttle, the status).
    throttles: Vec<(String, String, u32, u32, u32, u16)>,
    /// Requests answered late, otherwise as they normally would be: (method,
    /// a fragment of the path, how long, how many times) — proves two
    /// requests are in flight together without changing what either answers.
    delays: Vec<(String, String, Duration, u32)>,
    /// When items were made (`createdDateTime`, Unix seconds): every
    /// session's empty file and every file a request made, at the wall clock; others
    /// as a test sets them. None for an item not in it.
    pub(crate) created: HashMap<String, i64>,
    /// A delete of a session's empty file (`DELETE /items/{its id}`) is
    /// refused `403` while set; otherwise it deletes the empty file and ends
    /// its session. What OneDrive does is unmeasured: both are
    /// modelled.
    pub(crate) refuse_placeholder_delete: bool,
    /// Requests carried out whose answer is lost (a timeout after OneDrive
    /// acted): (method, a fragment of the path, how many times), answered
    /// `504`.
    lost: Vec<(String, String, u32)>,
    /// The space left, when the drive has a quota: content larger is refused
    /// `507` as it lands, and `GET me/drive` says it (`remaining`, and
    /// `state` `exceeded` at 0). No quota at all while `None`.
    pub free: Option<u64>,
    /// The notification URL the endpoint hands out: the fake's own websocket.
    socket_url: String,
    /// How long, in seconds from the request, an endpoint lives: `expirationDateTime`.
    /// Left out of the answer while `None`.
    pub(crate) socket_lifetime: Option<i64>,
    /// The drive an item's `parentReference` names; `D` while `None`. A test whose store
    /// knows another drive sets it, so that an answer is of the store's drive.
    pub(crate) drive_id: Option<String>,
    /// The id this drive is addressed by, `drives/{id}/…`, when it is another drive than the
    /// account's (`me/drive/…`, `None`).
    address: Option<String>,
    /// The other drives the account's token reaches, by their id ([`other_drive`](Self::other_drive)).
    other_drives: BTreeMap<String, Cloud>,
    /// The items that are shortcuts ([`add_shortcut`](Self::add_shortcut)): the drive and the
    /// folder each points to, listed as its `remoteItem`.
    shortcuts: HashMap<String, (String, String)>,
    /// What `GET …/items/{id}/permissions` answers of an item, by its id: none while not set
    /// ([`share`](Self::share)).
    permissions: HashMap<String, Vec<Value>>,
    /// The role the account has in each folder of this drive shared with it, by the folder's
    /// id: `read`, `write`, or `none` once the owner stopped sharing it ([`share`](Self::share)).
    roles: HashMap<String, String>,
    /// The shortcuts ([`add_shortcut`](Self::add_shortcut)) into a SharePoint library: listed
    /// with the `driveType` `documentLibrary`.
    library_shortcuts: BTreeSet<String>,
    /// Every file is answered with a size below 0, as a work account's now and then, its content
    /// and its tags as they are.
    pub(crate) gives_sizes_below_0: bool,
}

impl Cloud {
    fn tag(&mut self, prefix: &str, id: &str) -> String {
        self.counter += 1;
        self.changes.push(id.to_owned());
        format!("{prefix}-{id}-v{}", self.counter)
    }

    pub fn add(&mut self, item: FakeItem) {
        self.changes.push(item.id.clone());
        self.items.insert(item.id.clone(), item);
    }

    /// Item `id`, and everything below it, deleted in OneDrive (another
    /// device): to the recycle bin.
    pub fn trash(&mut self, id: &str) {
        let parent = self.items.get(id).and_then(|i| i.parent.clone());
        let mut gone = self.below(id);
        gone.push(id.to_owned());
        for id in gone {
            if let Some(item) = self.items.remove(&id) {
                self.changes.push(id.clone());
                self.bin.insert(id, item);
            }
        }
        self.touch_above(parent);
    }

    pub fn add_file(&mut self, id: &str, parent: &str, name: &str, content: &[u8]) {
        self.add(FakeItem {
            id: id.into(),
            parent: Some(parent.into()),
            name: name.into(),
            folder: false,
            content: content.to_vec(),
            hash: Some(qx(content)),
            size: content.len() as u64,
            item_tag: format!("e-{id}"),
            content_tag: format!("c-{id}"),
            mtime: 0,
        });
    }

    pub fn item(&self, id: &str) -> Option<&FakeItem> {
        self.items.get(id)
    }

    /// The drive `id`, another one the account's token reaches, with its root `R`: made the
    /// first time it is asked for. Its changes send no notification: the account's socket is
    /// of its own drive.
    pub fn other_drive(&mut self, id: &str) -> &mut Cloud {
        let base = self.base.clone();
        self.other_drives.entry(id.to_owned()).or_insert_with(|| {
            let mut drive = Cloud { base, address: Some(id.to_owned()), drive_id: Some(id.to_owned()), ..Cloud::default() };
            drive.add(FakeItem { id: ROOT.into(), parent: None, name: String::new(), folder: true, content: Vec::new(), hash: None, size: 0, item_tag: "e-R".into(), content_tag: "c-R".into(), mtime: 0 });
            drive
        })
    }

    /// A shortcut `name` in `parent` to the folder `target` of the drive `drive`: a folder
    /// shared with the account, added to its files.
    pub fn add_shortcut(&mut self, id: &str, parent: &str, name: &str, drive: &str, target: &str) {
        self.shortcuts.insert(id.to_owned(), (drive.to_owned(), target.to_owned()));
        self.add(FakeItem { id: id.into(), parent: Some(parent.into()), name: name.into(), folder: false, content: Vec::new(), hash: None, size: 0, item_tag: format!("e-{id}"), content_tag: format!("c-{id}"), mtime: 0 });
    }

    /// The folder `id` of this drive shared with the account with `role` (`read`, `write`), by
    /// its owner Ann: what its permissions answer, and what a request below it may do. `none`:
    /// she stopped sharing it, and every request about it or below it is refused `403`.
    pub fn share(&mut self, id: &str, role: &str) {
        let permissions = vec![
            json!({ "roles": ["owner"], "grantedToV2": { "user": { "displayName": "Ann", "email": "ann@example.com" } } }),
            json!({ "roles": [role], "grantedToV2": { "user": { "displayName": "Me", "email": ME_ADDRESS } } }),
        ];
        self.permissions.insert(id.to_owned(), permissions);
        self.roles.insert(id.to_owned(), role.to_owned());
    }

    /// The shortcut `id` points into a SharePoint library ([`add_shortcut`](Self::add_shortcut)).
    pub fn point_into_library(&mut self, id: &str) {
        self.library_shortcuts.insert(id.to_owned());
    }

    /// The role the account has where the request `method` of the drive path `route` (as
    /// [`route`](Self::route) takes it) is about: that of the nearest folder shared with it at or
    /// above the item named; `None` when the request names none, or none is shared above it.
    fn role_of_request(&self, route: &[&str]) -> Option<&str> {
        let named = match route {
            ["me", "drive", "items", id, ..] => id.trim_end_matches(':').to_owned(),
            ["dl", id] => (*id).to_owned(),
            ["upload", session] => match &self.sessions.get(*session)?.target {
                Target::New { parent, .. } => parent.clone(),
                Target::Existing { id } => id.clone(),
            },
            _ => return None,
        };
        let mut at = Some(named);
        while let Some(id) = at {
            if let Some(role) = self.roles.get(&id) {
                return Some(role);
            }
            at = self.items.get(&id).and_then(|item| item.parent.clone());
        }
        None
    }

    /// What the account's role refuses of the request `method` of `route`: `403 accessDenied`
    /// for any request in a folder no longer shared with it, and for a change in one shared to
    /// view only, as Graph refuses them.
    fn refuse_by_role(&self, method: &str, route: &[&str]) -> Option<ResponseTemplate> {
        match self.role_of_request(route)? {
            "none" => Some(error(403, "accessDenied")),
            "read" if method != "GET" => Some(error(403, "accessDenied")),
            _ => None,
        }
    }

    /// An address of this drive: `{server}/me/drive/{tail}`, or `{server}/drives/{id}/{tail}`.
    fn drive_link(&self, tail: &str) -> String {
        match &self.address {
            None => format!("{}/me/drive/{tail}", self.base),
            Some(id) => format!("{}/drives/{id}/{tail}", self.base),
        }
    }

    /// An address of the server this drive answers: `{server}/{tail}`, or
    /// `{server}/drives/{id}/{tail}` for another drive, which its fake answers.
    fn server_link(&self, tail: &str) -> String {
        match &self.address {
            None => format!("{}/{tail}", self.base),
            Some(id) => format!("{}/drives/{id}/{tail}", self.base),
        }
    }

    /// Whether the item `id`, here or in the recycle bin, is `scope` or below it; every item is
    /// in no scope (`None`), the whole drive.
    fn is_in_scope(&self, id: &str, scope: Option<&str>) -> bool {
        let Some(folder) = scope else { return true };
        let mut at = Some(id.to_owned());
        while let Some(id) = at {
            if id == folder {
                return true;
            }
            at = self.items.get(&id).or_else(|| self.bin.get(&id)).and_then(|item| item.parent.clone());
        }
        false
    }

    /// Where item `id` is, `a/b/c` below the root.
    pub(crate) fn path_of(&self, id: &str) -> Option<String> {
        let mut parts = Vec::new();
        let mut at = self.items.get(id)?;
        while let Some(parent) = &at.parent {
            parts.push(at.name.clone());
            at = self.items.get(parent)?;
        }
        parts.reverse();
        Some(parts.join("/"))
    }

    /// The item at `path` (`a/b/c`), names compared exactly.
    pub fn at(&self, path: &str) -> Option<&FakeItem> {
        self.items.values().find(|i| self.path_of(&i.id).as_deref() == Some(path))
    }

    /// Every path in the drive, sorted.
    pub fn paths(&self) -> Vec<String> {
        let mut out: Vec<String> = self.items.keys().filter(|id| id.as_str() != ROOT).filter_map(|id| self.path_of(id)).collect();
        out.sort();
        out
    }

    fn child_named(&self, parent: &str, name: &str, except: Option<&str>) -> Option<&FakeItem> {
        let lower = name.to_lowercase();
        self.items
            .values()
            .chain(self.placeholders.values())
            .find(|i| i.parent.as_deref() == Some(parent) && i.name.to_lowercase() == lower && Some(i.id.as_str()) != except)
    }

    /// A change inside a folder changes its cTag, and its parents'.
    fn touch_above(&mut self, parent: Option<String>) {
        let mut at = parent;
        while let Some(id) = at {
            let content_tag = self.tag("c", &id);
            let Some(folder) = self.items.get_mut(&id) else { break };
            folder.content_tag = content_tag;
            at = folder.parent.clone();
        }
    }

    /// An edit made in OneDrive (another device).
    pub fn edit(&mut self, id: &str, content: &[u8]) {
        let (item_tag, content_tag) = (self.tag("e", id), self.tag("c", id));
        let item = self.items.get_mut(id).expect("no such item");
        item.content = content.to_vec();
        item.hash = Some(qx(content));
        item.size = content.len() as u64;
        item.item_tag = item_tag;
        item.content_tag = content_tag;
        let parent = item.parent.clone();
        self.touch_above(parent);
    }

    /// A rename or move made in OneDrive.
    pub fn rename(&mut self, id: &str, parent: &str, name: &str) {
        let after = self.changes.len();
        let item_tag = self.tag("e", id);
        let old = self.items[id].parent.clone();
        if let Some(from) = old.clone().filter(|old| old != parent) {
            self.moves.push(Move { after, item: id.into(), from, to: parent.into() });
        }
        let item = self.items.get_mut(id).expect("no such item");
        item.name = name.into();
        item.parent = Some(parent.into());
        item.item_tag = item_tag;
        self.touch_above(old);
        self.touch_above(Some(parent.into()));
    }

    /// Requests of `method` whose path holds `fragment` are throttled — `503`
    /// with `Retry-After: seconds` — once `pass` of them went through, `times`
    /// times: the VM suite's way of holding an upload session half sent.
    pub fn throttle(&mut self, method: &str, fragment: &str, pass: u32, seconds: u32, times: u32) {
        self.throttles.push((method.into(), fragment.into(), pass, seconds, times, 503));
    }

    /// As [`throttle`](Self::throttle), answering `429 Too Many Requests`.
    #[cfg(test)]
    pub(crate) fn throttle_429(&mut self, method: &str, fragment: &str, pass: u32, seconds: u32, times: u32) {
        self.throttles.push((method.into(), fragment.into(), pass, seconds, times, 429));
    }

    /// The names the open sessions' empty files hold, `a/b/c` below
    /// the root, sorted.
    #[cfg(test)]
    pub(crate) fn placeholders(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .placeholders
            .values()
            .map(|p| match p.parent.as_deref().and_then(|parent| self.path_of(parent)) {
                Some(dir) if !dir.is_empty() => format!("{dir}/{}", p.name),
                _ => p.name.clone(),
            })
            .collect();
        out.sort();
        out
    }

    /// How many upload sessions are open.
    #[cfg(test)]
    pub(crate) fn open_sessions(&self) -> usize {
        self.sessions.len()
    }

    /// The next `times` requests of `method` whose path holds `fragment`
    /// get `answer`.
    pub fn script(&mut self, method: &str, fragment: &str, answer: ResponseTemplate, times: u32) {
        self.script.push((method.into(), fragment.into(), answer, times));
    }

    /// The next `times` requests of `method` whose path holds `fragment`
    /// answer after `wait`, otherwise exactly as they normally would: a way
    /// to hold a request in flight so a test can catch several at once.
    pub fn delay(&mut self, method: &str, fragment: &str, wait: Duration, times: u32) {
        self.delays.push((method.into(), fragment.into(), wait, times));
    }

    /// How many times the quota was read: `GET me/drive` that asks for it. A look at the
    /// drive's id alone (`$select=id`, each listing's) is not one.
    #[cfg(test)]
    pub(crate) fn quota_reads(&self) -> usize {
        let asks_for_quota = |route: &str| route.strip_prefix("me/drive?$select=").is_some_and(|fields| fields.split(',').any(|field| field == "quota"));
        self.log.iter().filter(|(method, route)| method == "GET" && asks_for_quota(route)).count()
    }

    /// An upload session for a new file at (`parent`, `name`) opened by
    /// another device (or abandoned by an older version): its empty file
    /// holds the name, and nothing of this folder knows it — made `age`
    /// seconds ago. Its id.
    #[cfg(test)]
    pub(crate) fn open_elsewhere(&mut self, parent: &str, name: &str, age: i64) -> String {
        self.open_session(Target::New { parent: parent.into(), name: name.into() }, &json!({ "item": {} }));
        self.created.insert(format!("P{}", self.counter), crate::clock::unix_now() - age);
        format!("s{}", self.counter)
    }

    /// The next `times` requests of `method` whose path holds `fragment` are
    /// carried out, and their answer lost: `504`.
    pub fn lose_answers(&mut self, method: &str, fragment: &str, times: u32) {
        self.lost.push((method.into(), fragment.into(), times));
    }

    fn answer_lost(&mut self, request: &Request) -> bool {
        let method = request.method.to_string();
        let joined = request.url.path_segments().map(|s| s.map(decode).collect::<Vec<_>>().join("/")).unwrap_or_default();
        let Some(lost) = self.lost.iter_mut().find(|(m, f, left)| *m == method && joined.contains(f.as_str()) && *left > 0) else { return false };
        lost.2 -= 1;
        true
    }

    /// Every open upload session expires: its URL answers `404` from now on.
    #[cfg(test)]
    pub(crate) fn expire_sessions(&mut self) {
        self.sessions.clear();
        self.placeholders.clear();
    }

    pub fn count(&self, method: &str, fragment: &str) -> usize {
        self.log.iter().filter(|(m, p)| m == method && p.contains(fragment)).count()
    }

    /// The delta feed as the drive is now (the listing's cycles): every item, and
    /// what went to the recycle bin as deleted — a feed may repeat what did
    /// not change, and the store takes an entry for what it holds already as
    /// no change. One page, ending with a delta link.
    #[cfg(test)]
    pub(crate) fn delta_body(&self) -> Value {
        self.delta_of(None)
    }

    /// [`delta_body`](Self::delta_body) of `scope`: the whole drive, or a folder's delta, the
    /// folder and what is below it.
    fn delta_of(&self, scope: Option<&str>) -> Value {
        let mut value: Vec<Value> = self.items.values().filter(|item| self.is_in_scope(&item.id, scope)).map(|item| self.json(item)).collect();
        value.extend(self.bin.values().filter(|item| self.is_in_scope(&item.id, scope)).map(|item| json!({ "id": item.id, "deleted": {}, "parentReference": { "id": item.parent } })));
        json!({ "value": value, "@odata.deltaLink": self.delta_link(scope) })
    }

    /// The link a delta of `scope` hands out now: the cursor at the latest change.
    fn delta_link(&self, scope: Option<&str>) -> String {
        match scope {
            None => self.drive_link(&format!("root/delta?token=t{}", self.changes.len())),
            Some(folder) => self.drive_link(&format!("items/{folder}/delta?token=t{}", self.changes.len())),
        }
    }

    /// Whether the delta of `scope` refuses the cursor `from`, as measured
    /// (`docs/design/shared-folders.md` §1.8, F1 and F2): a directory was moved out of the folder
    /// since, or into it from another folder shared with the account, or the folder itself was
    /// moved, or a directory it is in.
    fn is_cursor_refused(&self, scope: Option<&str>, from: usize) -> bool {
        let Some(folder) = scope else { return false };
        self.moves.iter().filter(|moved| moved.after >= from && self.items.get(&moved.item).is_some_and(|item| item.folder)).any(|moved| {
            let (was_in_it, is_in_it) = (self.is_in_scope(&moved.from, scope), self.is_in_scope(&moved.to, scope));
            let is_from_shared_folder = self.permissions.keys().any(|shared| self.is_in_scope(&moved.from, Some(shared)));
            self.is_in_scope(folder, Some(&moved.item)) || (was_in_it && !is_in_it) || (!was_in_it && is_in_it && is_from_shared_folder)
        })
    }

    /// Whether a file was moved out of `scope` since cursor `from`: its delta names it gone, by its
    /// id (F6, measured).
    fn is_file_moved_out(&self, id: &str, scope: Option<&str>, from: usize) -> bool {
        self.moves.iter().any(|moved| moved.after >= from && moved.item == id && self.is_in_scope(&moved.from, scope)) && !self.is_in_scope(id, scope)
    }

    /// What changed in `scope` since cursor `from`, each item once, as it is now — a
    /// deleted one, or a file moved out of it, as deleted — with the link to go on from.
    fn delta_since(&self, scope: Option<&str>, from: usize) -> Value {
        let mut seen = std::collections::HashSet::new();
        let mut value = Vec::new();
        for id in self.changes.iter().skip(from) {
            if !seen.insert(id.clone()) {
                continue;
            }
            if self.is_file_moved_out(id, scope, from) {
                value.push(json!({ "id": id, "deleted": {} }));
            }
            if !self.is_in_scope(id, scope) {
                continue;
            }
            if let Some(item) = self.items.get(id) {
                value.push(self.json(item));
            } else if let Some(item) = self.bin.get(id) {
                value.push(json!({ "id": item.id, "deleted": {}, "parentReference": { "id": item.parent } }));
            }
        }
        json!({ "value": value, "@odata.deltaLink": self.delta_link(scope) })
    }

    /// The answer of a delta of `scope` to `request`: from its token, or the whole of it.
    fn delta_answer(&self, scope: Option<&str>, request: &Request) -> ResponseTemplate {
        let from = request.url.query_pairs().find(|(k, _)| k == "token").and_then(|(_, v)| v.strip_prefix('t').and_then(|n| n.parse::<usize>().ok()));
        if from.is_some_and(|from| self.is_cursor_refused(scope, from)) {
            return error(410, "resyncRequired");
        }
        let body = match from {
            Some(from) if !self.full_deltas => self.delta_since(scope, from),
            _ => self.delta_of(scope),
        };
        ResponseTemplate::new(200).set_body_json(body)
    }

    /// A OneNote notebook `name` in `parent`, as another device made it, with what Graph
    /// lists in one: a section, a section group with a section, and the notebook's recycle
    /// bin with a section deleted, each an item whose id is the notebook's and a letter. A
    /// folder shows the notebook alone, as the web link `<name>.onenote.html`.
    pub fn add_notebook(&mut self, id: &str, parent: &str, name: &str) {
        self.notebooks.insert(id.to_owned());
        let item = |id: &str, parent: &str, name: &str, folder: bool| FakeItem {
            id: id.into(),
            parent: Some(parent.into()),
            name: name.into(),
            folder,
            content: Vec::new(),
            hash: None,
            size: 0,
            item_tag: format!("e-{id}"),
            content_tag: format!("c-{id}"),
            mtime: 0,
        };
        self.add(item(id, parent, name, true));
        self.add(item(&format!("{id}S"), id, "Untitled Section.one", false));
        self.add(item(&format!("{id}G"), id, "Group", true));
        self.add(item(&format!("{id}GS"), &format!("{id}G"), "Inside.one", false));
        self.add(item(&format!("{id}B"), id, "OneNote_RecycleBin", true));
        self.add(item(&format!("{id}BS"), &format!("{id}B"), "Deleted.one", false));
    }

    /// The page of the notebook `id`: what its web link opens.
    pub fn notebook_page(&self, id: &str) -> String {
        format!("{}/onenote/{id}", self.base)
    }

    fn json(&self, item: &FakeItem) -> Value {
        let mut value = json!({
            "id": item.id,
            "name": item.name,
            "eTag": item.item_tag,
            "cTag": item.content_tag,
            "size": item.size,
            "fileSystemInfo": { "lastModifiedDateTime": format_rfc3339(item.mtime) },
        });
        if let Some(created) = self.created.get(&item.id) {
            value["createdDateTime"] = json!(format_rfc3339(*created));
        }
        match &item.parent {
            Some(parent) => value["parentReference"] = json!({ "id": parent, "driveId": self.drive_id.as_deref().unwrap_or("D") }),
            None => value["root"] = json!({}),
        }
        if self.notebooks.contains(&item.id) {
            value["package"] = json!({ "type": "oneNote" });
            value["webUrl"] = json!(self.notebook_page(&item.id));
        }
        if let Some((drive, target)) = self.shortcuts.get(&item.id) {
            let drive_type = if self.library_shortcuts.contains(&item.id) { "documentLibrary" } else { "personal" };
            value["remoteItem"] = json!({ "id": target, "folder": { "childCount": 0 }, "parentReference": { "driveId": drive, "driveType": drive_type } });
            return value;
        }
        if item.folder {
            let children = self.items.values().filter(|i| i.parent.as_deref() == Some(item.id.as_str())).count();
            value["folder"] = json!({ "childCount": children });
        } else {
            if self.gives_sizes_below_0 {
                value["size"] = json!(-4783);
            }
            value["file"] = json!({ "mimeType": "application/octet-stream", "hashes": { "quickXorHash": item.hash } });
            value["@microsoft.graph.downloadUrl"] = json!(self.server_link(&format!("dl/{}", item.id)));
        }
        value
    }

    fn answer(&self, status: u16, id: &str) -> ResponseTemplate {
        ResponseTemplate::new(status).set_body_json(self.json(&self.items[id]))
    }

    /// Whether `if_match` lets a change of `item` through: OneDrive takes its eTag or its
    /// cTag (measured on OneDrive personal, 2026-10-14).
    fn guard(item: &FakeItem, if_match: Option<&str>) -> bool {
        if_match.is_none_or(|tag| tag == item.item_tag || tag == item.content_tag)
    }

    fn below(&self, id: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut stack = vec![id.to_owned()];
        while let Some(at) = stack.pop() {
            for child in self.items.values().filter(|i| i.parent.as_deref() == Some(at.as_str())) {
                out.push(child.id.clone());
                stack.push(child.id.clone());
            }
        }
        out
    }

    fn new_id(&mut self) -> String {
        self.counter += 1;
        format!("N{}", self.counter)
    }

    fn handle(&mut self, request: &Request) -> ResponseTemplate {
        let method = request.method.to_string();
        let segments: Vec<String> = request.url.path_segments().map(|s| s.map(decode).collect()).unwrap_or_default();
        let joined = segments.join("/");
        self.log.push((method.clone(), logged_route(request)));
        if let Some(throttle) = self.throttles.iter_mut().find(|(m, f, _, _, left, _)| *m == method && joined.contains(f.as_str()) && *left > 0) {
            if throttle.2 > 0 {
                throttle.2 -= 1;
            } else {
                throttle.4 -= 1;
                let code = if throttle.5 == 429 { "activityLimitReached" } else { "serviceNotAvailable" };
                return error(throttle.5, code).insert_header("Retry-After", throttle.3.to_string().as_str());
            }
        }
        if let Some(scripted) = self.script.iter_mut().find(|(m, f, _, left)| *m == method && joined.contains(f.as_str()) && *left > 0) {
            scripted.3 -= 1;
            return scripted.2.clone();
        }
        let if_match = request.headers.get("if-match").and_then(|v| v.to_str().ok()).map(str::to_owned);
        if let Some(tag) = &if_match {
            self.guards.push((joined.clone(), tag.clone()));
        }
        let body: Value = serde_json::from_slice(&request.body).unwrap_or(Value::Null);
        let s: Vec<&str> = segments.iter().map(String::as_str).collect();
        let answer = match s.as_slice() {
            // Another drive, by its id: answered by that drive's own fake, as the account's own.
            ["drives", id, rest @ ..] if self.other_drives.contains_key(*id) => {
                let route: Vec<&str> = match rest.first() {
                    Some(&"dl" | &"upload") => rest.to_vec(),
                    _ => ["me", "drive"].into_iter().chain(rest.iter().copied()).collect(),
                };
                let drive = self.other_drives.get_mut(*id).expect("checked by the guard");
                match drive.refuse_by_role(&method, &route) {
                    Some(refused) => refused,
                    None => drive.route(&method, &route, if_match.as_deref(), &body, request),
                }
            }
            _ => self.route(&method, &s, if_match.as_deref(), &body, request),
        };
        match self.delays.iter_mut().find(|(m, f, _, left)| *m == method && joined.contains(f.as_str()) && *left > 0) {
            Some(delay) => {
                delay.3 -= 1;
                answer.set_delay(delay.2)
            }
            None => answer,
        }
    }

    /// The answer of this drive to the request `method` of the path `s` (the drive as
    /// `me/drive`), with its `If-Match` and its body.
    fn route(&mut self, method: &str, s: &[&str], if_match: Option<&str>, body: &Value, request: &Request) -> ResponseTemplate {
        match (method, s) {
            ("GET", ["me", "drive", "items", parent, name]) if parent.ends_with(':') => self.child(parent.trim_end_matches(':'), name),
            ("POST", ["me", "drive", "items", parent, name, "createUploadSession"]) if parent.ends_with(':') => {
                self.session_new(parent.trim_end_matches(':'), name.trim_end_matches(':'), body)
            }
            ("PUT", ["me", "drive", "items", parent, name, "content"]) if parent.ends_with(':') => {
                self.put_new(parent.trim_end_matches(':'), name.trim_end_matches(':'))
            }
            ("GET", ["me", "drive", "items", id]) => match self.items.contains_key(*id) {
                true => self.answer(200, id),
                false => error(404, "itemNotFound"),
            },
            ("PATCH", ["me", "drive", "items", id]) => self.patch(id, if_match, body),
            ("DELETE", ["me", "drive", "items", id]) => self.delete(id, if_match),
            ("GET", ["me", "drive", "items", id, "children"]) => {
                let value: Vec<Value> = self.items.values().filter(|i| i.parent.as_deref() == Some(*id)).map(|i| self.json(i)).collect();
                ResponseTemplate::new(200).set_body_json(json!({ "value": value }))
            }
            ("POST", ["me", "drive", "items", id, "children"]) => self.mkdir(id, body),
            ("POST", ["me", "drive", "items", id, "createUploadSession"]) => self.session_existing(id, if_match, body),
            ("PUT", ["me", "drive", "items", id, "content"]) => self.put_existing(id, if_match),
            ("PUT", ["upload", sid]) => {
                let range = request.headers.get("content-range").and_then(|v| v.to_str().ok()).unwrap_or_default().to_owned();
                self.fragment(sid, &range, &request.body)
            }
            ("GET", ["upload", sid]) => match self.sessions.get(*sid) {
                Some(session) => ResponseTemplate::new(200).set_body_json(json!({
                    "nextExpectedRanges": [format!("{}-", session.data.len())],
                    "expirationDateTime": "2099-01-01T00:00:00Z",
                })),
                None => error(404, "itemNotFound"),
            },
            ("DELETE", ["upload", sid]) => {
                self.sessions.remove(*sid);
                self.placeholders.remove(*sid);
                ResponseTemplate::new(204)
            }
            // the listing's cycles: the account's drive, the delta feed, the bytes.
            ("GET", ["me", "drive"]) => match self.free {
                Some(free) => ResponseTemplate::new(200).set_body_json(json!({
                    "id": "D",
                    "quota": { "remaining": free, "state": if free == 0 { "exceeded" } else { "normal" } },
                })),
                None => ResponseTemplate::new(200).set_body_json(json!({ "id": "D" })),
            },
            ("GET", ["me", "drive", "root", "delta"]) => self.delta_answer(None, request),
            // A folder's delta, and its permissions: a folder shared with the account.
            ("GET", ["me", "drive", "items", folder, "delta"]) => match self.items.contains_key(*folder) {
                true => self.delta_answer(Some(folder), request),
                false => error(404, "itemNotFound"),
            },
            ("GET", ["me", "drive", "items", id, "permissions"]) => match self.items.contains_key(*id) {
                true => ResponseTemplate::new(200).set_body_json(json!({ "value": self.permissions.get(*id).cloned().unwrap_or_default() })),
                false => error(404, "itemNotFound"),
            },
            // Who the token is for.
            ("GET", ["me"]) => ResponseTemplate::new(200).set_body_json(json!({ "displayName": "Me", "mail": ME_ADDRESS })),
            // Graph's change notifications.
            ("GET", ["me", "drive", "root", "subscriptions", "socketIo"]) => {
                let mut body = json!({ "id": "sub", "notificationUrl": self.socket_url });
                if let Some(lifetime) = self.socket_lifetime {
                    body["expirationDateTime"] = json!(format_rfc3339(crate::clock::unix_now() + lifetime));
                }
                ResponseTemplate::new(200).set_body_json(body)
            }
            ("GET", ["dl", id]) => match self.items.get(*id) {
                Some(item) => ResponseTemplate::new(200).set_body_bytes(item.content.clone()),
                None => error(404, "itemNotFound"),
            },
            _ => error(400, "invalidRequest"),
        }
    }

    fn child(&self, parent: &str, name: &str) -> ResponseTemplate {
        match self.child_named(parent, name, None) {
            Some(item) => ResponseTemplate::new(200).set_body_json(self.json(item)),
            None => error(404, "itemNotFound"),
        }
    }

    fn mkdir(&mut self, parent: &str, body: &Value) -> ResponseTemplate {
        if !self.items.get(parent).is_some_and(|p| p.folder) {
            return error(404, "itemNotFound");
        }
        let name = body["name"].as_str().unwrap_or_default().to_owned();
        if self.child_named(parent, &name, None).is_some() {
            return error(409, "nameAlreadyExists");
        }
        let id = self.new_id();
        let (item_tag, content_tag) = (self.tag("e", &id), self.tag("c", &id));
        self.add(FakeItem { id: id.clone(), parent: Some(parent.into()), name, folder: true, content: Vec::new(), hash: None, size: 0, item_tag, content_tag, mtime: 0 });
        self.touch_above(Some(parent.into()));
        self.answer(201, &id)
    }

    fn patch(&mut self, id: &str, if_match: Option<&str>, body: &Value) -> ResponseTemplate {
        let Some(item) = self.items.get(id).cloned() else { return error(404, "itemNotFound") };
        if !Self::guard(&item, if_match) {
            return error(412, "preconditionFailed");
        }
        let parent = body["parentReference"]["id"].as_str().map(str::to_owned).or(item.parent.clone()).unwrap_or_default();
        let name = body["name"].as_str().map(str::to_owned).unwrap_or(item.name.clone());
        if !self.items.get(&parent).is_some_and(|p| p.folder) {
            return error(404, "itemNotFound");
        }
        if parent == id || self.below(id).contains(&parent) {
            return error(400, "invalidRequest");
        }
        if self.child_named(&parent, &name, Some(id)).is_some() {
            return error(409, "nameAlreadyExists");
        }
        let item_tag = self.tag("e", id);
        let moved = Some(&parent) != item.parent.as_ref() || name != item.name;
        {
            let entry = self.items.get_mut(id).expect("checked");
            entry.parent = Some(parent.clone());
            entry.name = name;
            entry.item_tag = item_tag;
            if let Some(time) = body["fileSystemInfo"]["lastModifiedDateTime"].as_str() {
                entry.mtime = k1drive_cloud::timestamps::parse_rfc3339(time).unwrap_or(0);
            }
        }
        if moved {
            self.touch_above(item.parent.clone());
            self.touch_above(Some(parent));
        }
        self.answer(200, id)
    }

    fn delete(&mut self, id: &str, if_match: Option<&str>) -> ResponseTemplate {
        if let Some((sid, placeholder)) = self.placeholders.iter().find(|(_, p)| p.id == id).map(|(sid, p)| (sid.clone(), p.clone())) {
            if !Self::guard(&placeholder, if_match) {
                return error(412, "preconditionFailed");
            }
            if self.refuse_placeholder_delete {
                return error(403, "accessDenied");
            }
            self.placeholders.remove(&sid);
            self.sessions.remove(&sid);
            return ResponseTemplate::new(204);
        }
        let Some(item) = self.items.get(id).cloned() else { return error(404, "itemNotFound") };
        if !Self::guard(&item, if_match) {
            return error(412, "preconditionFailed");
        }
        for below in self.below(id) {
            if let Some(gone) = self.items.remove(&below) {
                self.changes.push(below.clone());
                self.bin.insert(below, gone);
            }
        }
        self.items.remove(id);
        self.changes.push(id.to_owned());
        self.bin.insert(id.into(), item.clone());
        self.touch_above(item.parent);
        ResponseTemplate::new(204)
    }

    fn open_session(&mut self, target: Target, body: &Value) -> ResponseTemplate {
        // As OneDrive does for a personal drive: `fileSize` is refused. The size comes
        // from the fragments' `Content-Range` instead.
        if body["item"].get("fileSize").is_some() {
            return error(400, "invalidRequest");
        }
        let size = 0;
        let mtime = body["item"]["fileSystemInfo"]["lastModifiedDateTime"].as_str().and_then(k1drive_cloud::timestamps::parse_rfc3339).unwrap_or(0);
        self.counter += 1;
        let sid = format!("s{}", self.counter);
        if let Target::New { parent, name } = &target {
            let id = format!("P{}", self.counter);
            let placeholder = FakeItem {
                id: id.clone(),
                parent: Some(parent.clone()),
                name: name.clone(),
                folder: false,
                content: Vec::new(),
                hash: Some(qx(b"")),
                size: 0,
                item_tag: format!("e-{id}"),
                content_tag: format!("c-{id}"),
                mtime: 0,
            };
            self.created.insert(id.clone(), crate::clock::unix_now());
            self.placeholders.insert(sid.clone(), placeholder);
        }
        // As OneDrive does for a personal drive (measured, 2026-10-14): a session of an
        // existing item opened with the file's time raises the item's eTag, not its cTag.
        let opened_on_content_tag = match &target {
            Target::Existing { id } => {
                if body["item"].get("fileSystemInfo").is_some() {
                    let item_tag = self.tag("e", id);
                    self.items.get_mut(id).expect("checked by the caller").item_tag = item_tag;
                }
                Some(self.items[id].content_tag.clone())
            }
            Target::New { .. } => None,
        };
        self.sessions.insert(sid.clone(), Session { target, size, data: Vec::new(), mtime, opened_on_content_tag });
        ResponseTemplate::new(200).set_body_json(json!({
            "uploadUrl": self.server_link(&format!("upload/{sid}")),
            "expirationDateTime": "2099-01-01T00:00:00Z",
        }))
    }

    fn session_new(&mut self, parent: &str, name: &str, body: &Value) -> ResponseTemplate {
        if !self.items.get(parent).is_some_and(|p| p.folder) {
            return error(404, "itemNotFound");
        }
        if self.child_named(parent, name, None).is_some() {
            return error(409, "nameAlreadyExists");
        }
        self.open_session(Target::New { parent: parent.into(), name: name.into() }, body)
    }

    fn session_existing(&mut self, id: &str, if_match: Option<&str>, body: &Value) -> ResponseTemplate {
        let Some(item) = self.items.get(id) else { return error(404, "itemNotFound") };
        if !Self::guard(item, if_match) {
            return error(412, "notAllowed");
        }
        self.open_session(Target::Existing { id: id.into() }, body)
    }

    /// Writes `content` as the file the target names; the item's id.
    #[allow(clippy::result_large_err)]
    fn land(&mut self, target: &Target, content: Vec<u8>, mtime: i64) -> Result<(u16, String), ResponseTemplate> {
        if let Some(free) = self.free.as_mut() {
            if content.len() as u64 > *free {
                return Err(error(507, "quotaLimitReached"));
            }
            *free -= content.len() as u64;
        }
        match target {
            Target::New { parent, name } => {
                if !self.items.contains_key(parent) {
                    return Err(error(404, "itemNotFound"));
                }
                if self.child_named(parent, name, None).is_some() {
                    return Err(error(409, "nameAlreadyExists"));
                }
                let id = self.new_id();
                let (item_tag, content_tag) = (self.tag("e", &id), self.tag("c", &id));
                self.created.insert(id.clone(), crate::clock::unix_now());
                self.add(FakeItem {
                    id: id.clone(),
                    parent: Some(parent.clone()),
                    name: name.clone(),
                    folder: false,
                    hash: Some(qx(&content)),
                    size: content.len() as u64,
                    content,
                    item_tag,
                    content_tag,
                    mtime,
                });
                self.touch_above(Some(parent.clone()));
                Ok((201, id))
            }
            Target::Existing { id } => {
                if !self.items.contains_key(id) {
                    return Err(error(404, "itemNotFound"));
                }
                self.edit(id, &content);
                self.items.get_mut(id).expect("checked").mtime = mtime;
                Ok((200, id.clone()))
            }
        }
    }

    fn fragment(&mut self, sid: &str, range: &str, body: &[u8]) -> ResponseTemplate {
        let Some(session) = self.sessions.get_mut(sid) else { return error(404, "itemNotFound") };
        let start: u64 = range.strip_prefix("bytes ").and_then(|r| r.split('-').next()).and_then(|n| n.parse().ok()).unwrap_or(u64::MAX);
        if start != session.data.len() as u64 {
            return error(416, "invalidRange");
        }
        if let Some(total) = range.rsplit('/').next().and_then(|n| n.parse::<u64>().ok()) {
            session.size = total;
        }
        session.data.extend_from_slice(body);
        if (session.data.len() as u64) < session.size {
            return ResponseTemplate::new(202).set_body_json(json!({
                "nextExpectedRanges": [format!("{}-", session.data.len())],
                "expirationDateTime": "2099-01-01T00:00:00Z",
            }));
        }
        let session = self.sessions.remove(sid).expect("checked");
        // As OneDrive does for a personal drive (measured, 2026-10-14): the last fragment of
        // an existing item whose content changed since the session was opened is refused,
        // and the content stays; a rename or a move meanwhile is no change of it.
        if let (Target::Existing { id }, Some(opened_on_content_tag)) = (&session.target, &session.opened_on_content_tag) {
            if self.items.get(id).is_some_and(|item| item.content_tag != *opened_on_content_tag) {
                return error(404, "itemNotFound");
            }
        }
        // The session's own empty file becomes the file.
        self.placeholders.remove(sid);
        match self.land(&session.target, session.data, session.mtime) {
            Ok((status, id)) => self.answer(status, &id),
            Err(answer) => answer,
        }
    }

    fn put_new(&mut self, parent: &str, name: &str) -> ResponseTemplate {
        match self.land(&Target::New { parent: parent.into(), name: name.into() }, Vec::new(), 0) {
            Ok((status, id)) => self.answer(status, &id),
            Err(answer) => answer,
        }
    }

    fn put_existing(&mut self, id: &str, if_match: Option<&str>) -> ResponseTemplate {
        let Some(item) = self.items.get(id) else { return error(404, "itemNotFound") };
        if !Self::guard(item, if_match) {
            return error(412, "notAllowed");
        }
        match self.land(&Target::Existing { id: id.into() }, Vec::new(), 0) {
            Ok((status, id)) => self.answer(status, &id),
            Err(answer) => answer,
        }
    }
}

struct Responder(Arc<Mutex<Cloud>>, Arc<FakeSockets>);

impl Respond for Responder {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let mut cloud = self.0.lock().unwrap();
        let before = cloud.changes.len();
        let lost = cloud.answer_lost(request);
        let answer = cloud.handle(request);
        if cloud.changes.len() != before {
            self.1.changed();
        }
        if lost { error(504, "gatewayTimeout") } else { answer }
    }
}

pub struct FakeGraph {
    pub server: MockServer,
    pub(crate) cloud: Arc<Mutex<Cloud>>,
    /// The drive's notification socket.
    pub(crate) sockets: Arc<FakeSockets>,
}

impl FakeGraph {
    /// An empty drive: its root, `R`.
    pub async fn start() -> Self {
        let server = MockServer::start().await;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("a local port for the notification socket");
        let socket_url = format!("http://{}/notifications?token=fake", listener.local_addr().expect("its address"));
        let sockets = Arc::new(FakeSockets::new());
        tokio::spawn(Arc::clone(&sockets).listen(listener));
        let cloud = Arc::new(Mutex::new(Cloud { base: server.uri(), socket_url, socket_lifetime: Some(86_400), ..Cloud::default() }));
        cloud.lock().unwrap().add(FakeItem {
            id: ROOT.into(),
            parent: None,
            name: String::new(),
            folder: true,
            content: Vec::new(),
            hash: None,
            size: 0,
            item_tag: "e-R".into(),
            content_tag: "c-R".into(),
            mtime: 0,
        });
        // Behind anything a test mounts itself: an answer given by hand wins.
        Mock::given(any()).respond_with(Responder(Arc::clone(&cloud), Arc::clone(&sockets))).with_priority(u8::MAX).mount(&server).await;
        Self { server, cloud, sockets }
    }

    /// Runs `f` on the drive; a change it makes sends a notification.
    pub fn with<T>(&self, f: impl FnOnce(&mut Cloud) -> T) -> T {
        let mut cloud = self.cloud.lock().unwrap();
        let before = cloud.changes.len();
        let out = f(&mut cloud);
        if cloud.changes.len() != before {
            self.sockets.changed();
        }
        out
    }

    pub fn client(&self) -> DriveClient {
        let base = Url::parse(&format!("{}/", self.server.uri())).unwrap();
        DriveClient::new(base, Arc::new(StaticToken::new("T")), &HttpClient::direct())
            .with_retry(RetryPolicy { attempts: 2, default_wait: Duration::from_millis(5), max_wait: Duration::from_millis(20) })
    }

    /// The drive as the daemon reaches it: OneDrive's implementation over [`client`](Self::client).
    pub fn drive(&self) -> Arc<dyn k1drive_cloud::CloudDrive> {
        Arc::new(k1drive_onedrive::OneDrive::new(self.client()))
    }

    /// The account's connection to this server, which opens the other drives too
    /// (`DriveConnection::open_drive`).
    #[cfg(test)]
    pub(crate) fn connection(&self) -> crate::cloud_service::DriveConnection {
        let base = Url::parse(&format!("{}/", self.server.uri())).unwrap();
        crate::cloud_service::connect(crate::cloud_service::CloudService::OneDrive, &crate::cloud_service::ServiceEndpoints::at(&base), Arc::new(StaticToken::new("T")), &HttpClient::direct())
    }
}
