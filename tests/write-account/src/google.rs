//! One run against Google Drive's test account (`docs/developing.md`, "Google Drive's test
//! account"): its own sign-in, the guards that must hold before anything is written (1 and 2), the
//! checks of what is assumed of Google (`docs/design/google-drive.md` §10), and the cleanup. Every request goes through the [`proxy`], decided
//! by the [`GoogleGuard`]; the run's writes go through k1drive's own `GoogleDrive` where it has
//! the operation, so the requests are the ones the steps towards Google send.

mod checks;
mod guard;
mod sign_in;
#[cfg(test)]
mod tests;

use std::sync::Arc;

use k1drive_google_drive::drive_api::DriveApiClient;
use k1drive_google_drive::GoogleDrive;
use k1drive_oauth::token::StaticToken;
use k1drive_proxy::http_client::HttpClient;
use k1drived::config::{Config, DriveId};
use reqwest::Method;
use serde_json::{json, Value};
use url::Url;

use crate::args::{read_config, Args};
use crate::checks::{show, Outcome};
use crate::guard::{Caps, MIB, TOP};
use crate::harness::{Api, Ended, Report, MAX_ITEMS, MAX_QUOTA_USED};
use crate::proxy;
pub use guard::GoogleGuard;
use guard::FOLDER;
pub use sign_in::AppRegistration;

/// The Drive API's base: the only place a run's requests to the drive go, through the proxy.
pub const DRIVE_API: &str = "https://www.googleapis.com/";

pub struct Options {
    /// The Drive API's base, ending in `/`: [`DRIVE_API`], or a mock server's in the tests.
    pub upstream: Url,
    /// The test account's access token, of the read-write scope.
    pub token: String,
    /// `--google-test-drive`: the id of the test account's My Drive root.
    pub test_drive: DriveId,
    /// The daemon's `config.toml`, for `write_test_drive_ids`.
    pub config: Config,
    pub caps: Caps,
    pub run_id: String,
    /// `--large-test-drive`: guard 2's size limits are not applied.
    pub large: bool,
    /// The registration and the refresh token, for the checks of the sign-in; none in the tests.
    pub sign_in: Option<(AppRegistration, String)>,
}

/// The run the arguments describe, after the sign-in where none was kept: or why it is refused.
pub async fn options(args: &Args, run_id: String) -> Result<Options, String> {
    let (Some(drive), Some(client), Some(token_file)) = (&args.google_test_drive, &args.google_client, &args.google_token) else {
        return Err("--google-test-drive, --google-client and --google-token name Google's test account".into());
    };
    let test_drive = DriveId::new(drive.as_str()).ok_or("--google-test-drive is empty")?;
    let config = read_config(&args.daemon_config)?;
    let registration = sign_in::read_registration(client)?;
    let refresh = sign_in::refresh_token(&registration, token_file).await?;
    let (token, granted) = sign_in::access_token(&registration, &refresh, k1drive_google_drive::sign_in::READ_WRITE_SCOPE).await?;
    println!("  the read-write token's scope: {granted}");
    Ok(Options {
        upstream: Url::parse(DRIVE_API).expect("the Drive API's base"),
        token,
        test_drive,
        config,
        caps: Caps::default(),
        run_id,
        large: args.large_test_drive,
        sign_in: Some((registration, refresh)),
    })
}

/// What the preflight found.
pub struct Preflight {
    pub root: String,
    /// Where the checks of the change feed start.
    pub start_token: String,
}

/// The drive of `token` through the proxy at `base`.
pub fn drive_through(base: &Url, token: &str) -> GoogleDrive {
    GoogleDrive::new(DriveApiClient::new(base.clone(), Arc::new(StaticToken::new(token)), &HttpClient::direct()))
}

pub async fn run(options: Options) -> Ended {
    let guard = Arc::new(GoogleGuard::new(options.caps, options.run_id.clone()));
    let proxy = match proxy::start(options.upstream.clone(), guard.clone()).await {
        Ok(proxy) => proxy,
        Err(e) => return Ended::Refused(format!("the guard's proxy did not start: {e}")),
    };
    let api = Api::new(proxy.base.clone(), &options.token);
    let preflight = match preflight(&options, &api).await {
        Ok(preflight) => preflight,
        Err(why) => return Ended::Refused(why),
    };
    if let Some(why) = guard.refused() {
        return Ended::Refused(why);
    }
    guard.arm();

    const CLEANUP: &str = "cleanup: the run folder is deleted";
    let mut done = Vec::new();
    let folder = match bootstrap(&api, &guard, &preflight.root, &options.run_id).await {
        Ok(folder) => {
            println!("  run folder /{TOP}/{} ({folder})", options.run_id);
            Some(folder)
        }
        Err(why) => {
            let outcome = Outcome::Fail(why);
            show("the run folder is made", &outcome);
            done.push(("the run folder is made", outcome));
            guard.run_folder()
        }
    };
    if let Some(folder) = folder {
        if done.is_empty() {
            let drive = drive_through(&proxy.base, &options.token);
            let mut run = checks::Run { drive, api: api.clone(), guard: Arc::clone(&guard), folder: folder.clone(), base: proxy.base.clone(), start_token: preflight.start_token, sign_in: options.sign_in.clone() };
            done = run.all().await;
        }
        guard.begin_cleanup();
        let outcome = match api.send(Method::DELETE, &["drive", "v3", "files", &folder], &[], None).await {
            Ok((204, _)) => Outcome::Pass(format!("/{TOP}/{} deleted for good", options.run_id)),
            Ok((status, answer)) => Outcome::Fail(format!("DELETE of the run folder answered {status}: {answer}")),
            Err(e) => Outcome::Fail(e),
        };
        show(CLEANUP, &outcome);
        done.push((CLEANUP, outcome));
    }
    let (requests, bytes) = guard.usage();
    Ended::Ran(Report { checks: done, refused: guard.refused(), requests, bytes })
}

/// Guards 1 and 2, with reads only: the token reaches the drive named, which the allow-list
/// lists, and it looks like a test account (unless `--large-test-drive` says it is a large one).
/// The root is read first, so a refusal names the drive the token reaches.
async fn preflight(options: &Options, api: &Api) -> Result<Preflight, String> {
    let (status, root) = api.send(Method::GET, &["drive", "v3", "files", "root"], &[("fields", "id")], None).await?;
    let id = root.get("id").and_then(Value::as_str).unwrap_or_default().to_owned();
    if status != 200 {
        return Err(format!("My Drive's root could not be read: GET files/root answered {status}: {root}"));
    }
    if options.test_drive != id.as_str() {
        return Err(format!("the token reaches My Drive {id:?}, not --google-test-drive {}", options.test_drive.as_str()));
    }
    if !options.config.read_write_export_allowed(&options.test_drive) {
        return Err(format!("My Drive {id} is not in write_test_drive_ids in the daemon's config.toml"));
    }
    let (status, about) = api.send(Method::GET, &["drive", "v3", "about"], &[("fields", "storageQuota")], None).await?;
    let used = about.pointer("/storageQuota/usage").and_then(|usage| usage.as_str()?.parse::<u64>().ok());
    let Some(used) = used.filter(|_| status == 200) else {
        return Err(format!("GET about gave no storageQuota.usage (answered {status}): a test account cannot be told from another"));
    };
    if used >= MAX_QUOTA_USED && !options.large {
        return Err(format!("the drive has {:.1} MiB in use: a test account holds less than {} MiB", used as f64 / MIB as f64, MAX_QUOTA_USED / MIB));
    }
    let items = match options.large {
        true => None,
        false => Some(count_items(api).await?),
    };
    let (status, start) = api.send(Method::GET, &["drive", "v3", "changes", "startPageToken"], &[], None).await?;
    let start_token = start.get("startPageToken").and_then(Value::as_str).filter(|_| status == 200).ok_or(format!("the feed's start token: GET answered {status}"))?.to_owned();
    let size = items.map_or_else(|| "a large test account (--large-test-drive)".to_owned(), |items| format!("{items} items"));
    println!("  preflight: My Drive {id}, as named and allowed; {:.1} MiB in use; {size}", used as f64 / MIB as f64);
    Ok(Preflight { root: id, start_token })
}

/// How many items the drive lists, up to [`MAX_ITEMS`]: more is refused.
async fn count_items(api: &Api) -> Result<u64, String> {
    let mut items: u64 = 0;
    let mut page_token: Option<String> = None;
    loop {
        let mut pairs = vec![("q", "trashed = false"), ("pageSize", "1000"), ("fields", "nextPageToken,files(id)")];
        if let Some(token) = &page_token {
            pairs.push(("pageToken", token));
        }
        let (status, page) = api.send(Method::GET, &["drive", "v3", "files"], &pairs, None).await?;
        if status != 200 {
            return Err(format!("listing the drive answered {status}"));
        }
        items += page.get("files").and_then(Value::as_array).map_or(0, Vec::len) as u64;
        if items >= MAX_ITEMS {
            return Err(format!("the drive lists {items} items or more: a test account holds fewer than {MAX_ITEMS}"));
        }
        match page.get("nextPageToken").and_then(Value::as_str) {
            Some(next) => page_token = Some(next.to_owned()),
            None => return Ok(items),
        }
    }
}

/// The folder [`TOP`] in the root, made where there is none, then the run's own folder in it:
/// the only writes the guard lets through before the run folder exists.
async fn bootstrap(api: &Api, guard: &GoogleGuard, root: &str, run_id: &str) -> Result<String, String> {
    let fields = "id,name,mimeType,parents";
    let query = format!("name = '{TOP}' and '{root}' in parents and mimeType = '{FOLDER}' and trashed = false");
    let (status, _) = api.send(Method::GET, &["drive", "v3", "files"], &[("q", &query), ("fields", &format!("files({fields})"))], None).await?;
    if status != 200 {
        return Err(format!("looking for /{TOP} answered {status}"));
    }
    if guard.tops().is_empty() {
        let (status, made) = api.send(Method::POST, &["drive", "v3", "files"], &[("fields", fields)], Some(&json!({ "name": TOP, "mimeType": FOLDER, "parents": [root] }))).await?;
        if status != 200 {
            return Err(format!("making /{TOP} answered {status}: {made}"));
        }
    }
    let top = guard.tops().into_iter().next().ok_or(format!("the guard did not learn /{TOP} from Google's answers"))?;
    let (status, made) = api.send(Method::POST, &["drive", "v3", "files"], &[("fields", fields)], Some(&json!({ "name": run_id, "mimeType": FOLDER, "parents": [top] }))).await?;
    let id = made.get("id").and_then(Value::as_str).filter(|_| status == 200).ok_or(format!("making /{TOP}/{run_id} answered {status}: {made}"))?;
    if guard.run_folder().as_deref() != Some(id) {
        return Err("the guard did not learn the run folder from Google's answer".into());
    }
    Ok(id.to_owned())
}
