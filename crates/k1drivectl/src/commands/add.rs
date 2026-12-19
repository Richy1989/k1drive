use std::time::Duration;

use anyhow::{anyhow, bail};
use futures_util::StreamExt;
use k1drive_dbus::accounts::SignInFinishedStream;
use k1drive_dbus::sign_in::CANCELLED;
use k1drive_dbus::SERVICE_NAME;
use k1drive_text::CloudService;
use k1drivectl::text::accounts::{added_text, device_code_text};
use k1drivectl::text::refusals::{explain_account_error, AccountAction};
use zbus::fdo::NameOwnerChangedStream;

use super::browser::{device_code_wait, open_browser, spawn_browser};
use super::hidden_line::read_hidden_line;
use super::login::SIGN_IN_WAIT;
use crate::daemon::Daemon;

/// How long the command waits for its sign-in's `SignInFinished` when its `CancelSignIn`
/// got no answer, so that nothing says whether the sign-in was cancelled.
const LAST_WORD: Duration = Duration::from_secs(5);

/// How a sign-in ended: the outcome and the message of its `SignInFinished`.
type End = (String, String);

/// `account add`: a new account of `service` in `mode`, added by signing in. For OneDrive,
/// `Accounts.SignIn`, or `Accounts.SignInWithDeviceCode` with `device_code`, with the app
/// registration `client_id` at `tenant`, K1Drive's own without them; for Google Drive,
/// `Accounts.SignInToService` with the client `client_id` and its secret, read here
/// ([`read_hidden_line`]); for Nextcloud, `Accounts.SignInToServer` at `server`. The daemon makes the account only once the sign-in has succeeded,
/// names it by its email, and says how the sign-in ended in `SignInFinished`; a sign-in that
/// did not succeed made nothing.
pub(crate) async fn add(
    daemon: &Daemon,
    mode: &str,
    service: CloudService,
    server: Option<&str>,
    client_id: Option<&str>,
    tenant: Option<&str>,
    device_code: bool,
) -> anyhow::Result<()> {
    // What a Google Drive account does not take, before anything is asked.
    if service == CloudService::GoogleDrive {
        check_google_asked(client_id.unwrap_or_default(), tenant.unwrap_or_default(), device_code)?;
    }
    let server = check_server_asked(service, server, client_id.is_some() || device_code)?;
    // An unreadable configuration first: a sign-in would be refused for it too.
    let accounts = daemon.accounts().await?;
    daemon.check_loaded(&accounts).await?;
    // Both before the call: the daemon may say how the sign-in ended before its answer is
    // read, and may leave the bus at any time.
    let mut finished = daemon.manager.receive_sign_in_finished().await?;
    let bus = zbus::fdo::DBusProxy::new(&daemon.connection).await?;
    let mut owners = bus.receive_name_owner_changed_with_args(&[(0, SERVICE_NAME)]).await?;
    let (client_id, tenant) = (client_id.unwrap_or_default(), tenant.unwrap_or_default());
    let explain = |e: zbus::Error| anyhow!(explain_account_error(AccountAction::Add, &e));
    let company = service.company();
    let (sign_in, wait) = if let Some(server) = server {
        let (sign_in, url) = daemon.manager.sign_in_to_server(service.as_str(), server, mode).await.map_err(explain)?;
        print!("{}", sign_in_page_text(&url, company));
        (sign_in, SIGN_IN_WAIT)
    } else if service == CloudService::GoogleDrive {
        let secret = read_hidden_line("The client secret of the app registration: ", "the client secret")?;
        let (sign_in, url) = daemon.manager.sign_in_to_service(service.as_str(), client_id, &secret, mode).await.map_err(explain)?;
        print!("{}", sign_in_page_text(&url, company));
        (sign_in, SIGN_IN_WAIT)
    } else if device_code {
        let (sign_in, code, address, expires_in) =
            daemon.manager.sign_in_with_device_code(client_id, tenant, mode).await.map_err(explain)?;
        print!("{}", device_code_text("To add the account", &code, &address, expires_in));
        (sign_in, device_code_wait(expires_in))
    } else {
        let (sign_in, url) = daemon.manager.sign_in(client_id, tenant, mode).await.map_err(explain)?;
        print!("{}", sign_in_page_text(&url, company));
        (sign_in, SIGN_IN_WAIT)
    };

    // `Err`: the command gives the sign-in up, and what it then ends with.
    let ended = tokio::select! {
        result = tokio::time::timeout(wait, wait_for_end(&mut finished, &mut owners, sign_in)) => match result {
            Ok(end) => Ok(end?),
            Err(_) => Err("timed out"),
        },
        _ = tokio::signal::ctrl_c() => Err("cancelled"),
    };
    let (outcome, message) = match ended {
        Ok(end) => end,
        Err(why) => {
            let end = match daemon.manager.cancel_sign_in(sign_in).await {
                // This call ended it: nothing was added, and nothing will be.
                Ok(true) => bail!("{why}"),
                // Not cancelled: the sign-in ended by itself, or its account is being made
                // now. How it ended is what is said, however long the daemon takes to say
                // it; a daemon that leaves the bus ends the wait.
                Ok(false) => wait_for_end(&mut finished, &mut owners, sign_in).await?,
                // No answer: a few seconds for an outcome that was on its way.
                Err(_) => match tokio::time::timeout(LAST_WORD, wait_for_end(&mut finished, &mut owners, sign_in)).await {
                    Ok(end) => end?,
                    Err(_) => bail!("{why}"),
                },
            };
            // Cancelled all the same, by something else: what the command meant to do.
            if end.0 == CANCELLED {
                bail!("{why}");
            }
            end
        }
    };
    match added_text(&outcome, &message, service) {
        Ok(said) => print!("{said}"),
        Err(why) => bail!("{why}"),
    }
    Ok(())
}

/// The next `SignInFinished` of the sign-in `sign_in`; `None` when the signals have ended.
async fn own_end(finished: &mut SignInFinishedStream, sign_in: u32) -> anyhow::Result<Option<End>> {
    while let Some(signal) = finished.next().await {
        let said = signal.args()?;
        if said.sign_in == sign_in {
            return Ok(Some((said.outcome.clone(), said.message.clone())));
        }
    }
    Ok(None)
}

/// How the sign-in `sign_in` ended. A daemon that stops sends no `SignInFinished`, and the
/// signals do not end with it: the wait ends with an error once the daemon's name has left
/// the bus, or has gone to another daemon, which knows nothing of the sign-in.
async fn wait_for_end(finished: &mut SignInFinishedStream, owners: &mut NameOwnerChangedStream, sign_in: u32) -> anyhow::Result<End> {
    let stopped = || anyhow!("the daemon stopped before the sign-in ended. Nothing was added");
    tokio::select! {
        // An outcome that was said before the daemon left is the answer.
        biased;
        end = own_end(finished, sign_in) => end?.ok_or_else(stopped),
        _ = owners.next() => Err(stopped()),
    }
}

/// The server an account of `service` signs in at, `None` for a service that has no servers of the
/// person's own. Refused: a Nextcloud account with no server or with Microsoft's and Google's
/// options (`has_others`), and any other account with one.
fn check_server_asked(service: CloudService, server: Option<&str>, has_others: bool) -> anyhow::Result<Option<&str>> {
    match (service.signs_in_with_password(), server) {
        (true, None) => bail!("give the address of the Nextcloud server with --server"),
        (true, Some(_)) if has_others => bail!("a Nextcloud account has no app registration and no device code: leave --client-id and --device-code out"),
        (false, Some(_)) => bail!("--server is Nextcloud's: add --service nextcloud"),
        (_, server) => Ok(server),
    }
}

/// Refuses what a Google Drive account's app registration does not take: K1Drive's own (no
/// client ID), a tenant, a sign-in with a device code.
pub(super) fn check_google_asked(client_id: &str, tenant: &str, device_code: bool) -> anyhow::Result<()> {
    if client_id.is_empty() {
        bail!(
            "a Google Drive account signs in with an app registration of your own alone, an OAuth client of type \
             Desktop app: give its client ID with --client-id (docs/google-app-registration.md)"
        );
    }
    if !tenant.is_empty() {
        bail!("--tenant is Microsoft's: a Google Drive account's app registration names no tenant");
    }
    if device_code {
        bail!("--device-code is Microsoft's: a Google Drive account signs in in the browser");
    }
    Ok(())
}

/// What `account add` prints for its sign-in in the browser at `url`, on the sign-in page of
/// `company`; the page is opened in the browser here too when one is ([`open_browser`]).
fn sign_in_page_text(url: &str, company: &str) -> String {
    if open_browser() {
        spawn_browser(url);
        format!("Opening the {company} sign-in page in your browser. If it does not open, visit:\n\n  {url}\n\n")
    } else {
        format!("Sign in on the {company} sign-in page to add the account. Open this address in a browser:\n\n  {url}\n\n")
    }
}
