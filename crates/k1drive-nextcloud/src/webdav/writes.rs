//! The requests that change something at the server. Each is sent once, and each carries what the
//! item must still be, so that the server itself refuses it otherwise: a new file or a move takes
//! no name that is taken, and a content or a removal of a file goes only to the content whose tag
//! it names.
//!
//! A large content goes in chunks to a folder of its own under the person's uploads, and takes
//! its place in one step when all are there (Nextcloud's chunked upload, version 2). The server
//! drops an upload left unfinished after a day.
//!
//! **State owned:** none.
//!
//! **Tested without the rest:** by the tests of `cloud_drive::writing`.

use std::sync::Arc;
use std::time::Duration;

use futures_util::TryStreamExt;
use k1drive_cloud::transfer_pool::TransferPool;
use k1drive_cloud::{CloudError, ContentHasher, UploadPart};
use reqwest::{header, RequestBuilder, Response, StatusCode};
use url::Url;

use super::multistatus::{read_etag, read_sha1, read_sizes};
use super::{check_done, method, one_header, WebDavClient, ANSWER_TIMEOUT, UPLOAD_TIMEOUT};
use crate::sha1_hasher::Sha1Hasher;

/// The bound on putting the chunks of a large file together, which the server does before it
/// answers.
const ASSEMBLY_TIMEOUT: Duration = Duration::from_secs(30 * 60);

/// What must hold at the place a content goes to.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Place<'a> {
    /// Nothing is there.
    Free,
    /// The content there has this tag.
    Holds(&'a str),
}

/// What a content is sent with.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ContentFacts<'a> {
    pub(crate) mtime: i64,
    pub(crate) sha1: &'a str,
}

/// What the server says of a content it took.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TakenContent {
    /// The id of the item the content went into, where the server said it.
    pub(crate) item: Option<String>,
    pub(crate) etag: Option<String>,
    /// The hash the server took of the bytes it got.
    pub(crate) sha1: Option<String>,
}

/// The SHA-1 of the content of `part` from its first byte to the part's end.
pub(crate) async fn sha1_up_to_end(part: &UploadPart) -> Result<String, CloudError> {
    // Read, and not sent: a pool of its own counts it.
    let mut reads = std::pin::pin!(part.up_to_end().reads(TransferPool::new(1)));
    let mut hasher = Sha1Hasher::new();
    while let Some(bytes) = reads.try_next().await.map_err(CloudError::UploadPartNotRead)? {
        hasher.update(&bytes);
    }
    Ok(hasher.finish().as_str().to_owned())
}

impl WebDavClient {
    /// The whole content `part` (none of an empty one) to the file at `path`.
    pub(crate) async fn put_file(&self, path: &str, place: Place<'_>, part: Option<&UploadPart>, facts: ContentFacts<'_>) -> Result<TakenContent, CloudError> {
        let url = self.file_url(path).await?;
        let answer = self
            .send_within(UPLOAD_TIMEOUT, &url, |client| {
                let request = match place {
                    Place::Free => client.put(url.clone()).header(header::IF_NONE_MATCH, "*"),
                    Place::Holds(etag) => client.put(url.clone()).header(header::IF_MATCH, quoted(etag)),
                };
                self.with_body(described(request, facts), part)
            })
            .await;
        taken(answer, place)
    }

    /// A new folder at `path`; the id of the folder made, where the server said it.
    pub(crate) async fn make_folder(&self, path: &str) -> Result<Option<String>, CloudError> {
        let url = self.file_url(path).await?;
        match self.send(&url, |client| client.request(method("MKCOL"), url.clone())).await {
            Ok(response) => {
                let made = one_header(&response, "oc-fileid").and_then(read_receipt);
                self.finish(response, &url).await.map(|()| made)
            }
            // `405`, for a name that is taken and for a server that takes no new folder.
            Err(CloudError::Failed(message)) => match self.read_entry(path).await {
                Ok(_) => Err(CloudError::NameTaken),
                Err(_) => Err(CloudError::Failed(message)),
            },
            Err(error) => Err(error),
        }
    }

    /// What is at `from` goes to `to`, where nothing may be; a file only while its tag is `etag`.
    pub(crate) async fn move_entry(&self, from: &str, to: &str, etag: Option<&str>) -> Result<(), CloudError> {
        let (url, destination) = (self.file_url(from).await?, self.file_url(to).await?);
        let moved = self
            .send(&url, |client| {
                let request = client.request(method("MOVE"), url.clone()).header("Destination", destination.as_str()).header("Overwrite", "F");
                match etag {
                    Some(etag) => request.header(header::IF_MATCH, quoted(etag)),
                    None => request,
                }
            })
            .await;
        match moved {
            Ok(response) => self.finish(response, &url).await,
            // One status for both: the item changed, or the name is taken.
            Err(CloudError::ItemChanged) => match self.read_entry(to).await {
                Ok(_) => Err(CloudError::NameTaken),
                Err(CloudError::NotFound) => Err(CloudError::ItemChanged),
                Err(error) => Err(error),
            },
            Err(error) => Err(error),
        }
    }

    /// The file at `path`, while its tag is `etag`, was last modified at `mtime`.
    pub(crate) async fn set_mtime(&self, path: &str, etag: &str, mtime: i64) -> Result<(), CloudError> {
        let url = self.file_url(path).await?;
        let body = format!(r#"<?xml version="1.0"?><d:propertyupdate xmlns:d="DAV:"><d:set><d:prop><d:lastmodified>{mtime}</d:lastmodified></d:prop></d:set></d:propertyupdate>"#);
        let request = |client: &reqwest::Client| {
            client.request(method("PROPPATCH"), url.clone()).header(header::CONTENT_TYPE, "text/xml; charset=utf-8").header(header::IF_MATCH, quoted(etag)).body(body)
        };
        let response = self.send(&url, request).await?;
        self.finish_setting(response, &url, &[("DAV:", "lastmodified")]).await
    }

    /// The SHA-1 of the file at `path`, while its tag is `etag`, which the server takes of the bytes
    /// it has and keeps in place of the one a client told it. `None` where it takes none: an older
    /// server, or a file that may only be read.
    pub(crate) async fn take_sha1(&self, path: &str, etag: &str) -> Result<Option<String>, CloudError> {
        let url = self.file_url(path).await?;
        let answer = self
            .send_within(ASSEMBLY_TIMEOUT, &url, |client| client.request(method("PATCH"), url.clone()).header(header::IF_MATCH, quoted(etag)).header("X-Recalculate-Hash", "sha1"))
            .await;
        match answer {
            Ok(response) => {
                check_done(response.status())?;
                Ok(one_header(&response, "oc-checksum").and_then(read_sha1))
            }
            Err(CloudError::Forbidden | CloudError::Refused(_) | CloudError::Failed(_)) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Verify the actual bytes if the server cannot recalculate the hash. Never hash
    /// a partial response, a replacement version or an error page as the uploaded file.
    pub(crate) async fn hash_download(&self, path: &str, etag: &str, size: u64) -> Result<String, CloudError> {
        let url = self.file_url(path).await?;
        let response = self.send_within(UPLOAD_TIMEOUT, &url, |client| client.get(url.clone()).header(header::IF_MATCH, quoted(etag))).await?;
        let tag = one_header(&response, header::ETAG).and_then(read_etag);
        if response.status() != StatusCode::OK || tag.as_deref() != Some(etag) {
            return Err(CloudError::Transient("Nextcloud did not return the version being verified".into()));
        }
        hash_exact(self.body(response), size).await
    }

    /// The file at `path`, while its tag is `etag`, goes to the trash. A folder goes with all that
    /// is in it and the server checks no tag of it: `None`, after the caller checked.
    pub(crate) async fn delete(&self, path: &str, etag: Option<&str>) -> Result<(), CloudError> {
        if path.split('/').all(str::is_empty) {
            return Err(CloudError::Failed("the root of the drive is never removed".into()));
        }
        let url = self.file_url(path).await?;
        let answer = self
            .send(&url, |client| match etag {
                Some(etag) => client.delete(url.clone()).header(header::IF_MATCH, quoted(etag)),
                None => client.delete(url.clone()),
            })
            .await;
        match answer {
            Ok(response) => self.finish(response, &url).await,
            // `409` reads so too, of an item that may still be there: not found is not gone.
            Err(CloudError::NotFound) => match self.read_entry(path).await {
                Ok(_) => Err(CloudError::Transient("Nextcloud did not remove an item that it has".into())),
                Err(error) => Err(error),
            },
            Err(error) => Err(error),
        }
    }

    /// Opens the upload `name` of a content that goes to `path`.
    pub(crate) async fn open_chunks(&self, name: &str, path: &str) -> Result<(), CloudError> {
        let (url, destination) = (self.chunks_url(name, None).await?, self.file_url(path).await?);
        let response = self.send(&url, |client| client.request(method("MKCOL"), url.clone()).header("Destination", destination.as_str())).await?;
        self.finish(response, &url).await
    }

    /// The chunk `number`, from 1, of the upload `name` of `size` bytes that go to `path`.
    pub(crate) async fn put_chunk(&self, name: &str, number: u64, path: &str, size: u64, part: &UploadPart) -> Result<(), CloudError> {
        let (url, destination) = (self.chunks_url(name, Some(&format!("{number:05}"))).await?, self.file_url(path).await?);
        let response = self
            .send_within(UPLOAD_TIMEOUT, &url, |client| self.with_body(client.put(url.clone()).header("Destination", destination.as_str()).header("OC-Total-Length", size), Some(part)))
            .await?;
        self.finish(response, &url).await
    }

    /// The size of each chunk the upload `name` has, by its number.
    pub(crate) async fn list_chunks(&self, name: &str) -> Result<Vec<(u64, u64)>, CloudError> {
        let url = self.chunks_url(name, None).await?;
        let body = r#"<?xml version="1.0"?><d:propfind xmlns:d="DAV:"><d:prop><d:getcontentlength/></d:prop></d:propfind>"#;
        let response = self
            .send(&url, |client| client.request(method("PROPFIND"), url.clone()).header("Depth", "1").header(header::CONTENT_TYPE, "text/xml; charset=utf-8").body(body))
            .await?;
        if response.status() != StatusCode::MULTI_STATUS {
            return Err(CloudError::Transient("Nextcloud's answer says nothing of the upload".into()));
        }
        let answer = self.read_body(response).await?;
        let sizes = read_sizes(&String::from_utf8_lossy(&answer)).map_err(|e| CloudError::Transient(format!("unreadable answer of Nextcloud: {e}")))?;
        // Beside the chunks there is the whole to be (`.file`).
        Ok(sizes.into_iter().filter_map(|(name, size)| Some((name.parse().ok()?, size))).collect())
    }

    /// The chunks of the upload `name` take their place at `path`, as one file of `size` bytes.
    pub(crate) async fn put_chunks_together(&self, name: &str, path: &str, place: Place<'_>, size: u64, facts: ContentFacts<'_>) -> Result<TakenContent, CloudError> {
        let (url, destination) = (self.chunks_url(name, Some(".file")).await?, self.file_url(path).await?);
        let answer = self
            .send_within(ASSEMBLY_TIMEOUT, &url, |client| {
                let request = client.request(method("MOVE"), url.clone()).header("Destination", destination.as_str()).header("OC-Total-Length", size);
                let request = match place {
                    Place::Free => request.header("Overwrite", "F"),
                    // `If-Match` would be asked of the chunks; this names the file.
                    Place::Holds(etag) => request.header("If", format!("<{destination}> ([{}])", quoted(etag))),
                };
                described(request, facts)
            })
            .await;
        taken(answer, place)
    }

    /// The upload `name` is given up with its chunks.
    pub(crate) async fn drop_chunks(&self, name: &str) -> Result<(), CloudError> {
        let url = self.chunks_url(name, None).await?;
        match self.send_within(ANSWER_TIMEOUT, &url, |client| client.delete(url.clone())).await {
            Ok(response) => self.finish(response, &url).await,
            Err(CloudError::NotFound) => Ok(()),
            Err(error) => Err(error),
        }
    }

    async fn chunks_url(&self, name: &str, chunk: Option<&str>) -> Result<Url, CloudError> {
        let user = self.user_id().await?;
        Ok(self.server.under(["remote.php", "dav", "uploads", &user, name].into_iter().chain(chunk)))
    }

    fn with_body(&self, request: RequestBuilder, part: Option<&UploadPart>) -> RequestBuilder {
        match part {
            Some(part) => request.header(header::CONTENT_LENGTH, part.length()).body(reqwest::Body::wrap_stream(part.reads(Arc::clone(&self.pool)))),
            None => request.header(header::CONTENT_LENGTH, 0),
        }
    }
}

/// `request` with the content's time and hash, the hash taken by the server too asked for.
fn described(request: RequestBuilder, facts: ContentFacts<'_>) -> RequestBuilder {
    request.header("X-OC-Mtime", facts.mtime).header("OC-Checksum", format!("SHA1:{}", facts.sha1)).header("X-Hash", "sha1")
}

fn taken(answer: Result<Response, CloudError>, place: Place<'_>) -> Result<TakenContent, CloudError> {
    let response = match (answer, place) {
        (Ok(response), _) => response,
        (Err(CloudError::ItemChanged), Place::Free) => return Err(CloudError::NameTaken),
        (Err(error), _) => return Err(error),
    };
    check_done(response.status())?;
    // Every tag the answer says, under either name, must be the same one.
    let mut tags = ["oc-etag", "etag"].into_iter().flat_map(|name| response.headers().get_all(name).iter()).map(|value| value.to_str().ok().and_then(read_etag));
    let etag = tags.next().flatten().filter(|first| tags.all(|tag| tag.as_ref() == Some(first)));
    let sha1 = one_header(&response, "x-hash-sha1").filter(|hash| hash.len() == 40 && hash.bytes().all(|b| b.is_ascii_hexdigit())).map(str::to_ascii_lowercase);
    Ok(TakenContent { item: one_header(&response, "oc-fileid").and_then(read_receipt), etag, sha1 })
}

/// The id of the item a write made or wrote, from its `OC-FileId`: the id with at least eight
/// digits, then the server's instance id, which begins with letters (`00000042oc…`). `None` where
/// it is not written so.
pub(crate) fn read_receipt(text: &str) -> Option<String> {
    let text = text.trim();
    let (number, instance) = text.split_at(text.find(|c: char| !c.is_ascii_digit()).unwrap_or(text.len()));
    if number.len() < 8 || instance.chars().next().is_some_and(|first| !first.is_ascii_alphabetic()) {
        return None;
    }
    let number = number.trim_start_matches('0');
    (!number.is_empty()).then(|| number.to_owned())
}

/// There must be exactly the advertised number of bytes, including an actual EOF.
pub(super) async fn hash_exact(mut body: impl tokio::io::AsyncRead + Unpin, size: u64) -> Result<String, CloudError> {
    use tokio::io::AsyncReadExt;
    let mut hash = Sha1Hasher::new();
    let mut left = size;
    let mut buffer = vec![0; 64 * 1024];
    loop {
        let count = body.read(&mut buffer).await.map_err(|e| CloudError::Transient(e.to_string()))?;
        if count == 0 && left == 0 {
            return Ok(hash.finish().as_str().to_owned());
        }
        if count == 0 || count as u64 > left {
            return Err(CloudError::Transient("the size of the file being verified changed".into()));
        }
        hash.update(&buffer[..count]);
        left -= count as u64;
    }
}

fn quoted(etag: &str) -> String {
    format!("\"{etag}\"")
}
