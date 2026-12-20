//! A Nextcloud server for the tests and the VM suite ([`FakeNextcloud`]): a person's files in memory, answered over
//! real HTTP as the server answers them, the tags of the folders above a change moved with it.
//! Its refusals are those Nextcloud 35.0.4 was seen to make (2026-12-19).
//!
//! **State owned:** the files, the tags, what was asked, and the answers a test asks it to fail with.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use k1drive_oauth::token::StaticToken;
use k1drive_proxy::http_client::HttpClient;
use percent_encoding::percent_decode_str;
use wiremock::matchers::any;
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

use crate::sha1_hasher::Sha1Hasher;
use crate::{ServerAddress, WebDavClient};
use k1drive_cloud::ContentHasher;

pub const PASSWORD: &str = "app-password";
pub const SECRET: &str = "login:app-password";

/// `user` has a space, so that every address is escaped.
const ROOT: &str = "/nc/remote.php/dav/files/the user";

struct Item {
    id: u64,
    etag: u64,
    /// `None` for a folder.
    content: Option<Vec<u8>>,
    mtime: i64,
    sha1: Option<String>,
}

/// What a test does when a request comes, before it is answered: the method and the path.
type Hook = Box<dyn FnMut(&mut Files, &str, &str) + Send>;

#[derive(Default)]
pub struct Files {
    /// By path; the root's is empty.
    items: BTreeMap<String, Item>,
    last_number: u64,
    failing: Option<ResponseTemplate>,
    /// The folder that is not listed, nor any below it, by its path.
    refused: Option<String>,
    /// The item its folder's listing lacks, by its path.
    hidden: Option<String>,
    /// The chunks of each upload, by its name and their names.
    pub uploads: BTreeMap<String, BTreeMap<String, Vec<u8>>>,
    /// Whether the next content is damaged on its way.
    pub damages: bool,
    /// Every request, by its method and path; the listing of a folder as `LIST`.
    log: Vec<(String, String)>,
    /// How many bytes more than its 100 the person may store.
    more_space: u64,
    /// What an administrator who put a backup back has the server say.
    data_fingerprint: String,
    /// The paths of what requests deleted.
    trash: Vec<String>,
    /// How many of the next requests of a method are carried out and their answers lost.
    lost: BTreeMap<String, u32>,
    /// How many of the next requests of a method are answered late, and how late.
    late: BTreeMap<String, (Duration, u32)>,
}

/// The time every item has that no request gave one, `Sun, 06 Nov 1994 08:49:37 GMT`.
const MTIME: i64 = 784_111_777;

impl Files {
    fn number(&mut self) -> u64 {
        self.last_number += 1;
        self.last_number
    }

    /// A new tag for `path` and every folder above it.
    fn touch(&mut self, path: &str) {
        let mut at = Some(path);
        while let Some(path) = at {
            let etag = self.number();
            if let Some(item) = self.items.get_mut(path) {
                item.etag = etag;
            }
            at = if path.is_empty() { None } else { Some(path.rsplit_once('/').map_or("", |(folder, _)| folder)) };
        }
    }

    fn put(&mut self, path: &str, content: Option<Vec<u8>>) {
        let id = match self.items.get(path) {
            Some(item) => item.id,
            None => self.number(),
        };
        self.items.insert(path.to_owned(), Item { id, etag: 0, content, mtime: MTIME, sha1: None });
        self.touch(path);
    }

    /// Many items at once, each after its folder, without moving a tag for each.
    pub fn fill(&mut self, items: impl IntoIterator<Item = (String, Option<Vec<u8>>)>) {
        for (path, content) in items {
            let (id, etag) = (self.number(), self.number());
            self.items.insert(path, Item { id, etag, content, mtime: MTIME, sha1: None });
        }
        self.touch("");
    }

    pub fn file(&mut self, path: &str, content: &str) {
        self.put(path, Some(content.as_bytes().to_vec()));
    }

    pub fn file_of(&mut self, path: &str, content: Vec<u8>) {
        self.put(path, Some(content));
    }

    pub fn has(&self, path: &str) -> bool {
        self.items.contains_key(path)
    }

    pub fn folder(&mut self, path: &str) {
        self.put(path, None);
    }

    fn take(&mut self, path: &str) -> Vec<(String, Item)> {
        let below = format!("{path}/");
        let paths: Vec<String> = self.items.keys().filter(|at| *at == path || at.starts_with(&below)).cloned().collect();
        paths.into_iter().map(|at| { let item = self.items.remove(&at).unwrap(); (at, item) }).collect()
    }

    pub fn remove(&mut self, path: &str) {
        self.take(path);
        self.touch(path);
    }

    /// As on storage another program writes to: no tag moves.
    pub fn remove_unseen(&mut self, path: &str) {
        self.take(path);
    }

    /// The server has an older state again, and says so.
    pub fn say_restored(&mut self, fingerprint: &str) {
        self.data_fingerprint = fingerprint.to_owned();
        self.touch("");
    }

    /// The moved items keep their ids, and all but the one moved their tags.
    pub fn rename(&mut self, from: &str, to: &str) {
        let etag = self.items[from].etag;
        for (path, item) in self.take(from) {
            self.items.insert(format!("{to}{}", &path[from.len()..]), item);
        }
        self.touch(from);
        self.touch(to);
        self.items.get_mut(to).unwrap().etag = etag;
    }

    pub fn id(&self, path: &str) -> String {
        self.items[path].id.to_string()
    }

    pub fn fail_with(&mut self, answer: Option<ResponseTemplate>) {
        self.failing = answer;
    }

    pub fn refuse_to_list(&mut self, folder: Option<&str>) {
        self.refused = folder.map(str::to_owned);
    }

    /// The folder of the item at `path` is listed without it.
    pub fn hide(&mut self, path: Option<&str>) {
        self.hidden = path.map(str::to_owned);
    }

    /// The file at `path` is at `to` too, under the same id, as one that is shared with the person twice.
    pub fn link(&mut self, path: &str, to: &str) {
        let item = &self.items[path];
        let linked = Item { id: item.id, etag: item.etag, content: item.content.clone(), mtime: item.mtime, sha1: item.sha1.clone() };
        self.items.insert(to.to_owned(), linked);
        self.touch(to.rsplit_once('/').map_or("", |(folder, _)| folder));
    }

    pub fn text(&self, path: &str) -> Option<String> {
        self.items.get(path)?.content.as_ref().map(|content| String::from_utf8_lossy(content).into_owned())
    }

    pub fn content_len(&self, path: &str) -> Option<usize> {
        self.items.get(path)?.content.as_ref().map(Vec::len)
    }

    /// The path of every item but the root.
    pub fn paths(&self) -> Vec<String> {
        self.items.keys().filter(|path| !path.is_empty()).cloned().collect()
    }

    /// Room for what a person has, in place of 100 bytes.
    pub fn give_space(&mut self) {
        self.more_space = 1 << 40;
    }

    pub fn content(&self, path: &str) -> Option<&[u8]> {
        self.items.get(path)?.content.as_deref()
    }

    pub fn trashed(&self) -> &[String] {
        &self.trash
    }

    /// How many requests of `method` came whose path holds `fragment`; `LIST` for the listing of a
    /// folder.
    pub fn count(&self, method: &str, fragment: &str) -> usize {
        self.log.iter().filter(|(asked, path)| asked == method && path.contains(fragment)).count()
    }

    /// The next `times` requests of `method` are carried out, and nobody is told so.
    pub fn lose_answers(&mut self, method: &str, times: u32) {
        self.lost.insert(method.to_owned(), times);
    }

    /// The next `times` requests of `method` are carried out, and answered `late`.
    pub fn delay(&mut self, method: &str, late: Duration, times: u32) {
        self.late.insert(method.to_owned(), (late, times));
    }

    /// `answer` to a request of `method`, lost or late where that was asked for.
    fn deliver(&mut self, method: &str, answer: ResponseTemplate) -> ResponseTemplate {
        if let Some(left) = self.lost.get_mut(method).filter(|left| **left > 0) {
            *left -= 1;
            return ResponseTemplate::new(504);
        }
        match self.late.get_mut(method).filter(|(_, left)| *left > 0) {
            Some((late, left)) => {
                *left -= 1;
                answer.set_delay(*late)
            }
            None => answer,
        }
    }

    fn parent_is_there(&self, path: &str) -> bool {
        self.items.get(path.rsplit_once('/').map_or("", |(folder, _)| folder)).is_some_and(|item| item.content.is_none())
    }

    /// A content put at `path` by `request`.
    fn take_content(&mut self, path: &str, request: &Request, mut content: Vec<u8>) -> ResponseTemplate {
        let header = |name: &str| request.headers.get(name).and_then(|value| value.to_str().ok());
        if std::mem::take(&mut self.damages) {
            content[0] ^= 1;
        }
        let mut hasher = Sha1Hasher::new();
        hasher.update(&content);
        self.put(path, Some(content));
        let item = self.items.get_mut(path).unwrap();
        item.mtime = header("x-oc-mtime").map_or(MTIME, |mtime| mtime.parse().unwrap());
        item.sha1 = header("oc-checksum").and_then(|sum| sum.strip_prefix("SHA1:")).map(str::to_owned);
        ResponseTemplate::new(201).insert_header("oc-etag", format!("\"{}\"", item.etag)).insert_header("x-hash-sha1", hasher.finish().as_str()).insert_header("oc-fileid", receipt(&item.id))
    }

    /// `412`, where the conditions of `request` do not hold for what is at `path`.
    fn refuses(&self, request: &Request, path: &str) -> Option<ResponseTemplate> {
        let header = |name: &str| request.headers.get(name).and_then(|value| value.to_str().ok());
        let item = self.items.get(path);
        // Of a folder no tag is known to the server's check.
        let has_tag = |tag: &str| item.is_some_and(|item| item.content.is_some() && format!("\"{}\"", item.etag) == tag);
        let holds = header("if-match").is_none_or(has_tag) && (header("if-none-match") != Some("*") || item.is_none());
        (!holds).then(|| ResponseTemplate::new(412))
    }

    fn write(&mut self, request: &Request, path: &str) -> ResponseTemplate {
        let header = |name: &str| request.headers.get(name).and_then(|value| value.to_str().ok());
        let decoded = |address: &str| percent_decode_str(url::Url::parse(address).unwrap().path()).decode_utf8().unwrap().strip_prefix(ROOT).unwrap().trim_matches('/').to_owned();
        let destination = header("destination").map(decoded);
        if let Some(rest) = path.strip_prefix("/nc/remote.php/dav/uploads/the user/") {
            let (upload, chunk) = rest.split_once('/').unwrap_or((rest, ""));
            if request.method.as_str() == "MKCOL" {
                self.uploads.insert(upload.to_owned(), BTreeMap::new());
                return ResponseTemplate::new(201);
            }
            let Some(chunks) = self.uploads.get_mut(upload) else { return ResponseTemplate::new(404) };
            return match request.method.as_str() {
                "PUT" => {
                    chunks.insert(chunk.to_owned(), request.body.clone());
                    ResponseTemplate::new(201)
                }
                "DELETE" => {
                    self.uploads.remove(upload);
                    ResponseTemplate::new(204)
                }
                "PROPFIND" => {
                    let total: usize = chunks.values().map(Vec::len).sum();
                    let entries: String = chunks.iter().map(|(name, chunk)| (name.as_str(), chunk.len())).chain([(".file", total)])
                        .map(|(name, size)| format!("<d:response><d:href>{}/{name}</d:href><d:propstat><d:prop><d:getcontentlength>{size}</d:getcontentlength></d:prop></d:propstat></d:response>", upload))
                        .collect();
                    ResponseTemplate::new(207).set_body_string(format!(r#"<d:multistatus xmlns:d="DAV:"><d:response><d:href>{upload}/</d:href></d:response>{entries}</d:multistatus>"#))
                }
                "MOVE" if chunk == ".file" => {
                    let destination = destination.unwrap();
                    let item = self.items.get(&destination);
                    let holds = match header("if") {
                        Some(condition) => {
                            let (address, tag) = condition.strip_prefix('<').unwrap().split_once("> ([").unwrap();
                            assert_eq!(decoded(address), destination);
                            item.is_some_and(|item| format!("\"{}\"", item.etag) == tag.trim_end_matches("])"))
                        }
                        None => header("overwrite") != Some("F") || item.is_none(),
                    };
                    if !holds {
                        return ResponseTemplate::new(412);
                    }
                    let content: Vec<u8> = self.uploads.remove(upload).unwrap().into_values().flatten().collect();
                    assert_eq!(header("oc-total-length"), Some(content.len().to_string().as_str()));
                    self.take_content(&destination, request, content)
                }
                _ => ResponseTemplate::new(405),
            };
        }
        let Some(path) = path.strip_prefix(ROOT).map(|path| path.trim_matches('/').to_owned()) else { return ResponseTemplate::new(405) };
        let is_there = self.items.contains_key(&path);
        if let Some(refused) = self.refuses(request, &path) {
            return refused;
        }
        match request.method.as_str() {
            "PUT" if !self.parent_is_there(&path) => ResponseTemplate::new(404),
            "PUT" => self.take_content(&path, request, request.body.clone()),
            "MKCOL" if is_there => ResponseTemplate::new(405),
            "MKCOL" if !self.parent_is_there(&path) => ResponseTemplate::new(409),
            "MKCOL" => {
                self.folder(&path);
                ResponseTemplate::new(201).insert_header("oc-fileid", receipt(&self.items[&path].id))
            }
            _ if !is_there => ResponseTemplate::new(404),
            "DELETE" => {
                self.remove(&path);
                self.trash.push(path);
                ResponseTemplate::new(204)
            }
            "MOVE" => {
                let to = destination.unwrap();
                if !self.parent_is_there(&to) {
                    return ResponseTemplate::new(409);
                }
                if self.items.contains_key(&to) && header("overwrite") == Some("F") {
                    return ResponseTemplate::new(412);
                }
                self.take(&to);
                self.rename(&path, &to);
                ResponseTemplate::new(201)
            }
            "PATCH" if header("x-recalculate-hash") == Some("sha1") => {
                let item = self.items.get_mut(&path).unwrap();
                let Some(content) = &item.content else { return ResponseTemplate::new(501) };
                let mut hasher = Sha1Hasher::new();
                hasher.update(content);
                let sha1 = hasher.finish().as_str().to_owned();
                item.sha1 = Some(sha1.clone());
                ResponseTemplate::new(204).insert_header("oc-checksum", format!("SHA1:{sha1}"))
            }
            "PROPPATCH" => {
                let body = String::from_utf8_lossy(&request.body).into_owned();
                let mtime = body.split("<d:lastmodified>").nth(1).and_then(|rest| rest.split('<').next()).unwrap().parse().unwrap();
                self.touch(&path);
                let item = self.items.get_mut(&path).unwrap();
                (item.mtime, item.sha1) = (mtime, None);
                let href = request.url.path();
                ResponseTemplate::new(207).set_body_string(format!(r#"<d:multistatus xmlns:d="DAV:"><d:response><d:href>{href}</d:href><d:propstat><d:prop><d:lastmodified/></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response></d:multistatus>"#))
            }
            _ => ResponseTemplate::new(405),
        }
    }

    fn describe(&self, path: &str) -> String {
        let item = &self.items[path];
        let href = ServerAddress::parse("http://localhost").unwrap().under(format!("{ROOT}/{path}").split('/').filter(|name| !name.is_empty())).path().to_owned();
        let kind = match &item.content {
            Some(content) => format!("<d:resourcetype/><d:getcontentlength>{}</d:getcontentlength><d:getcontenttype>text/plain</d:getcontenttype>", content.len()),
            None => "<d:resourcetype><d:collection/></d:resourcetype>".into(),
        };
        format!(
            "<d:response><d:href>{href}</d:href><d:propstat><d:prop>{kind}<d:getetag>&quot;{}&quot;</d:getetag><d:getlastmodified>{}</d:getlastmodified>\
             <oc:fileid>{}</oc:fileid><oc:checksums><oc:checksum>{}</oc:checksum></oc:checksums>{}</d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>",
            item.etag,
            httpdate(item.mtime),
            item.id,
            item.sha1.as_ref().map(|sha1| format!("SHA1:{sha1}")).unwrap_or_default(),
            format!("<oc:data-fingerprint>{}</oc:data-fingerprint>", self.data_fingerprint)
        )
    }

    fn multistatus<'a>(&self, paths: impl Iterator<Item = &'a String>) -> ResponseTemplate {
        let entries: String = paths.map(|path| self.describe(path)).collect();
        ResponseTemplate::new(207).set_body_string(format!(r#"<?xml version="1.0"?><d:multistatus xmlns:d="DAV:" xmlns:oc="http://owncloud.org/ns">{entries}</d:multistatus>"#))
    }

    fn answer(&mut self, request: &Request, path: &str) -> ResponseTemplate {
        // `login:app-password`.
        if request.headers.get("authorization").and_then(|value| value.to_str().ok()) != Some("Basic bG9naW46YXBwLXBhc3N3b3Jk") {
            return ResponseTemplate::new(401);
        }
        if let Some(failing) = &self.failing {
            return failing.clone();
        }
        let header = |name: &str| request.headers.get(name).and_then(|value| value.to_str().ok());
        match request.method.as_str() {
            "GET" if path == "/nc/ocs/v2.php/cloud/user" => ResponseTemplate::new(200).set_body_raw(
                format!(
                    r#"{{"ocs":{{"meta":{{"status":"ok"}},"data":{{"id":"the user","displayname":"The User","display-name":"The User","email":null,"quota":{{"free":{},"used":30,"total":{total},"relative":30,"quota":{total}}}}}}}}}"#,
                    70 + self.more_space,
                    total = 100 + self.more_space
                ),
                "application/json",
            ),
            "GET" if path == "/nc/index.php/core/preview" => {
                let id = request.url.query_pairs().find(|(key, _)| key == "fileId").unwrap().1.into_owned();
                match self.items.values().any(|item| item.content.is_some() && item.id.to_string() == id) {
                    true => ResponseTemplate::new(200).set_body_string("picture"),
                    false => ResponseTemplate::new(404),
                }
            }
            "PROPFIND" if path.starts_with("/nc/remote.php/dav/uploads/") => self.write(request, path),
            "SEARCH" => {
                let body = String::from_utf8_lossy(&request.body).into_owned();
                let ids: Vec<u64> = body.split("<d:literal>").skip(1).filter_map(|rest| rest.split('<').next()?.parse().ok()).collect();
                self.multistatus(self.items.iter().filter(|(_, item)| ids.contains(&item.id)).map(|(path, _)| path))
            }
            "PROPFIND" | "GET" => {
                let Some(path) = path.strip_prefix(ROOT).map(|path| path.trim_matches('/')) else { return ResponseTemplate::new(404) };
                let Some(item) = self.items.get(path) else { return ResponseTemplate::new(404) };
                if request.method.as_str() == "PROPFIND" {
                    let below = if path.is_empty() { String::new() } else { format!("{path}/") };
                    let is_child = |at: &str| at != path && at.strip_prefix(&below).is_some_and(|name| !name.contains('/'));
                    let at_path = self.items.range(path.to_owned()..).map(|(at, _)| at).take(1);
                    // All that is below a folder stands together.
                    let inside = self.items.range(below.clone()..).map(|(at, _)| at).take_while(|at| at.starts_with(&below)).filter(|at| header("depth") == Some("1") && is_child(at) && self.hidden.as_deref() != Some(at.as_str()));
                    return self.multistatus(at_path.chain(inside));
                }
                let Some(content) = &item.content else { return ResponseTemplate::new(405) };
                let etag = format!("\"{}\"", item.etag);
                match header("range").and_then(|range| range.strip_prefix("bytes=")).and_then(|range| range.split_once('-')) {
                    Some((from, last)) => {
                        let from: usize = from.parse().unwrap();
                        let end = last.parse::<usize>().map_or(content.len(), |last| (last + 1).min(content.len()));
                        ResponseTemplate::new(206)
                            .insert_header("etag", etag)
                            .insert_header("content-range", format!("bytes {from}-{}/{}", end - 1, content.len()))
                            .set_body_bytes(content[from..end].to_vec())
                    }
                    None => ResponseTemplate::new(200).insert_header("etag", etag).set_body_bytes(content.clone()),
                }
            }
            _ => self.write(request, path),
        }
    }
}

/// `seconds` as an HTTP date; the weekday says nothing.
fn httpdate(seconds: i64) -> String {
    let text = k1drive_cloud::timestamps::format_rfc3339(seconds);
    let month = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"][text[5..7].parse::<usize>().unwrap() - 1];
    format!("Sun, {} {month} {} {} GMT", &text[8..10], &text[..4], &text[11..19])
}

struct Answering {
    files: Arc<Mutex<Files>>,
    hook: Arc<Mutex<Option<Hook>>>,
}

impl Respond for Answering {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let path = percent_decode_str(request.url.path()).decode_utf8().unwrap().into_owned();
        let mut files = crate::lock(&self.files);
        if let Some(hook) = crate::lock(&self.hook).as_mut() {
            hook(&mut files, request.method.as_str(), path.strip_prefix(ROOT).unwrap_or(&path).trim_matches('/'));
        }
        let is_listing = request.method.as_str() == "PROPFIND" && request.headers.get("depth").is_some_and(|depth| depth == "1");
        let method = if is_listing { "LIST" } else { request.method.as_str() };
        files.log.push((method.to_owned(), path.strip_prefix(ROOT).unwrap_or(&path).trim_matches('/').to_owned()));
        let is_refused = |path: &str| files.refused.as_deref().is_some_and(|refused| path == refused || path.strip_prefix(refused).is_some_and(|rest| rest.starts_with('/')));
        if is_listing && path.strip_prefix(ROOT).is_some_and(|path| is_refused(path.trim_matches('/'))) {
            return ResponseTemplate::new(403);
        }
        let answer = files.answer(request, &path);
        files.deliver(method, answer)
    }
}

/// The client of the fake server at `address`, signed in as its person: for a process the server
/// does not run in.
/// The `OC-FileId` of the item `id` as Nextcloud writes it: the id with at least eight digits,
/// then the server's instance id.
fn receipt(id: &impl std::fmt::Display) -> String {
    format!("{:0>8}ocfake12345", id.to_string())
}

pub fn client_at(address: &str) -> WebDavClient {
    WebDavClient::new(address_of(address), Arc::new(StaticToken::new(SECRET)), &HttpClient::direct())
}

/// The id of the drive the fake server at `address` has.
pub fn drive_at(address: &str) -> String {
    format!("{}/the user", address_of(address).name())
}

fn address_of(address: &str) -> ServerAddress {
    ServerAddress::parse(&format!("{address}/nc")).unwrap()
}

pub struct FakeNextcloud {
    server: MockServer,
    files: Arc<Mutex<Files>>,
    hook: Arc<Mutex<Option<Hook>>>,
    /// How many requests [`requests`](Self::requests) gave.
    given: Mutex<usize>,
}

impl FakeNextcloud {
    /// A server whose person has an empty root.
    pub async fn start() -> Self {
        let server = MockServer::start().await;
        let (files, hook) = (Arc::new(Mutex::new(Files::default())), Arc::default());
        Mock::given(any()).respond_with(Answering { files: Arc::clone(&files), hook: Arc::clone(&hook) }).mount(&server).await;
        let fake = Self { server, files, hook, given: Mutex::default() };
        fake.change(|files| files.folder(""));
        fake
    }

    pub fn change<T>(&self, change: impl FnOnce(&mut Files) -> T) -> T {
        change(&mut crate::lock(&self.files))
    }

    pub fn on_request(&self, hook: impl FnMut(&mut Files, &str, &str) + Send + 'static) {
        *crate::lock(&self.hook) = Some(Box::new(hook));
    }

    pub fn id(&self, path: &str) -> String {
        self.change(|files| files.id(path))
    }

    /// Where it listens.
    pub fn uri(&self) -> String {
        self.server.uri()
    }

    pub fn client(&self) -> WebDavClient {
        client_at(&self.uri())
    }

    /// The requests that came since the last call, as `METHOD path`.
    pub async fn requests(&self) -> Vec<String> {
        let received = self.server.received_requests().await.unwrap();
        let given = std::mem::replace(&mut *crate::lock(&self.given), received.len());
        received[given..]
            .iter()
            .map(|request| {
                let path = percent_decode_str(request.url.path()).decode_utf8().unwrap().into_owned();
                format!("{} {}", request.method, path.strip_prefix(ROOT).unwrap_or(&path).trim_matches('/'))
            })
            .collect()
    }
}
