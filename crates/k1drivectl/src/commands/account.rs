
use anyhow::{anyhow, bail, Context as _};
use k1drive_dbus::accounts::AccountProxy;
use k1drive_dbus::Refusal;
use k1drivectl::choice::{choose, Source};
use k1drivectl::text::accounts::{account_list_text, device_code_text, removed_text};
use k1drivectl::text::formats::warning_text;
use k1drivectl::text::refusals::{explain_account_error, explain_sync_error, AccountAction, Context, SyncAction};
use k1drivectl::text::status::{
    consent_not_asked_text, decide_read_only_asked, mode_shown_text, read_only_asked_text, registration_shown_text,
    ALREADY_ON_REGISTRATION, CONSENT_GIVEN, REGISTRATION_CHANGED, SWITCH_CANCELLED,
};

use k1drive_text::CloudService;

use super::browser::{device_code_wait, open_browser, spawn_browser};
use super::hidden_line::read_hidden_line;
use super::login::SIGN_IN_WAIT;
use crate::cli::AccountCmd;
use crate::daemon::Daemon;
use crate::{read, wait};

pub(crate) async fn account(daemon: &Daemon, option: Option<&str>, command: AccountCmd) -> anyhow::Result<()> {
    match command {
        AccountCmd::Mode { mode, force, device_code } => {
            return account_mode(daemon, option, mode.as_deref(), force, device_code).await;
        }
        AccountCmd::Consent { device_code } => return account_consent(daemon, option, device_code).await,
        AccountCmd::AppRegistration { client_id, tenant, k1drive, device_code } => {
            let asked = match (client_id, k1drive) {
                (Some(client_id), _) => Some((client_id, tenant.unwrap_or_default())),
                (None, true) => Some((String::new(), String::new())),
                (None, false) => None,
            };
            return app_registration(daemon, option, asked, device_code).await;
        }
        AccountCmd::List => {
            let mut rows = Vec::new();
            for path in daemon.manager.list().await? {
                match read::account_row(daemon, &path).await {
                    Ok(row) => rows.push(row),
                    // Removed while this ran.
                    Err(e) if Refusal::says_gone(&e) => {}
                    Err(e) => return Err(e.into()),
                }
            }
            print!("{}", account_list_text(&rows));
            let trouble = daemon.manager.last_error().await?;
            if !trouble.is_empty() {
                eprintln!("{}", warning_text(&trouble));
            }
        }
        AccountCmd::Add { mode, service, server, client_id, tenant, device_code } => {
            let service = CloudService::from_word(&service).context("a service --service does not take")?;
            return super::add::add(daemon, &mode, service, server.as_deref(), client_id.as_deref(), tenant.as_deref(), device_code).await;
        }
        AccountCmd::Rename { named, label } => {
            let accounts = daemon.accounts().await?;
            daemon.check_loaded(&accounts).await?;
            let target = choose(&accounts, Some((&named, Source::Argument)))?;
            let proxy = daemon.account(&target.path).await?;
            let result = proxy.set_label(&label).await;
            let action = AccountAction::Rename(&target.label, &label);
            result.map_err(|e| anyhow!(explain_account_error(action, &e)))?;
            println!("Renamed {} to {}.", target.label, label.trim());
        }
        AccountCmd::Remove { named, yes } => {
            let accounts = daemon.accounts().await?;
            daemon.check_loaded(&accounts).await?;
            let target = choose(&accounts, Some((&named, Source::Argument)))?;
            let sync = daemon.sync(&target.path).await?;
            let folder = sync.folder.path().await.unwrap_or_default();
            // Never refused for what is unsent: the user is told what stays only here, and may leave it.
            let leaving = k1drivectl::text::folder::remove_question_text(&target.label, &folder, target.service);
            super::sync::folder::ask_to_go_on(&sync, yes, target.service, &leaving).await?;
            // Without the answer limit: answered once the account's folder is forgotten.
            let result = daemon.unlimited_manager().await?.remove(&target.path.as_ref()).await;
            if let Err(error) = result {
                let source = sync.folder.source().await.unwrap_or_default();
                let context = Context { root: &folder, source: &source, service: target.service, ..Default::default() };
                let action = SyncAction::Remove(&target.label);
                bail!("{}", explain_sync_error(action, &error, context));
            }
            print!("{}", removed_text(&target.label, &folder, target.service));
        }
    }
    Ok(())
}

/// `account mode` (`docs/design/writes.md` §2): the chosen account's mode, or a switch. A switch to
/// read-write opens the sign-in the daemon answers with, as `login` does — with `device_code`,
/// a sign-in on any device — and waits until the account is read-write or says why it is not.
async fn account_mode(daemon: &Daemon, option: Option<&str>, mode: Option<&str>, force: bool, device_code: bool) -> anyhow::Result<()> {
    let chosen = daemon.chosen(option).await?;
    let (label, tag, prefix, service) = (chosen.account.label.clone(), chosen.tag(), chosen.prefix(), chosen.account.service);
    let proxy = daemon.account(&chosen.account.path).await?;
    let Some(mode) = mode else {
        print!("{}", mode_shown_text(&tag, &prefix, &proxy.mode().await?, crate::read::read_only_wish(&proxy).await?, &proxy.last_error().await?));
        return Ok(());
    };
    // Read before the call: read-write asked of an account that waits to switch cancels the switch.
    let was_switching = proxy.read_only_wanted().await?;
    let explain = |e: zbus::Error| anyhow!(explain_account_error(AccountAction::SetMode(&label, mode, &prefix), &e));
    // The sign-in the switch needs, if it needs one: what the person is told to do, and how
    // long the command waits.
    let sign_in = if device_code {
        let (code, address, expires_in) = proxy.set_mode_with_device_code(mode, force).await.map_err(explain)?;
        let to = format!("To allow K1Drive to change the files of {label} in {}", service.name());
        (!code.is_empty()).then(|| (device_code_text(&to, &code, &address, expires_in), device_code_wait(expires_in)))
    } else {
        let url = proxy.set_mode(mode, force).await.map_err(explain)?;
        (!url.is_empty()).then(|| (read_write_sign_in_page(&label, &url, service), SIGN_IN_WAIT))
    };
    if mode == "read-only" {
        // Not refused while changes are unsent: the account says whether it switched or waits.
        // Uncached, as `login`'s: what the account says now, not what it said before the call.
        let after = AccountProxy::builder(&daemon.connection)
            .path(chosen.account.path.clone())?
            .cache_properties(zbus::proxy::CacheProperties::No)
            .build()
            .await?;
        let asked = decide_read_only_asked(&after.mode().await?, crate::read::read_only_wish(&after).await?);
        print!("{}", read_only_asked_text(&tag, &prefix, asked));
        return Ok(());
    }
    let Some((told, wait)) = sign_in else {
        println!("{tag}{}", if was_switching { SWITCH_CANCELLED } else { "Already read-write." });
        return Ok(());
    };
    print!("{told}");
    // Uncached, as `login`'s: the wait polls `Mode` directly.
    let wait_proxy = AccountProxy::builder(&daemon.connection)
        .path(chosen.account.path.clone())?
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()
        .await?;
    tokio::select! {
        result = tokio::time::timeout(wait, wait::wait_for_read_write(&wait_proxy)) => {
            result.context("timed out")??;
        }
        _ = tokio::signal::ctrl_c() => {
            proxy.cancel_sign_in().await?;
            bail!("cancelled; {label} stays read-only");
        }
    }
    println!("{tag}Read-write: the folder's files can be changed.");
    Ok(())
}

/// What `account mode read-write` prints for its sign-in in the browser at `url`, for the
/// account `label` of `service`; the page is opened in the browser here too when one is
/// ([`open_browser`]).
fn read_write_sign_in_page(label: &str, url: &str, service: CloudService) -> String {
    let (name, company) = (service.name(), service.company());
    if open_browser() {
        spawn_browser(url);
        format!(
            "Opening the {company} sign-in page in your browser, to allow K1Drive to change the files \
             of {label} in {name}. If it does not open, visit:\n\n  {url}\n\n"
        )
    } else {
        format!(
            "To allow K1Drive to change the files of {label} in {name}, sign in on the {company} \
             sign-in page. Open this address in a browser:\n\n  {url}\n\n"
        )
    }
}

/// `account consent` (`docs/design/account-drives.md` §4.5): asks for the chosen account's consent
/// to reach all files, opening the sign-in the daemon answers with as `login` does — with
/// `device_code`, a sign-in on any device — and waits until the consent is given or the account
/// says why it is not. Where none is needed, says so and changes nothing.
async fn account_consent(daemon: &Daemon, option: Option<&str>, device_code: bool) -> anyhow::Result<()> {
    let chosen = daemon.chosen(option).await?;
    let (label, tag, prefix, service) = (chosen.account.label.clone(), chosen.tag(), chosen.prefix(), chosen.account.service);
    // Uncached: the wait polls `AllFilesConsent` and `LastError` directly.
    let proxy = AccountProxy::builder(&daemon.connection)
        .path(chosen.account.path.clone())?
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()
        .await?;
    let explain = |e: zbus::Error| anyhow!(explain_account_error(AccountAction::AllFilesConsent(&label, &prefix), &e));
    let to = format!("To allow K1Drive to reach the files shared with {label} and its organization's libraries");
    // The sign-in the consent needs, if it needs one: what the person is told to do, and how
    // long the command waits.
    let sign_in = if device_code {
        let (code, address, expires_in) = proxy.begin_all_files_consent_with_device_code().await.map_err(explain)?;
        (!code.is_empty()).then(|| (device_code_text(&to, &code, &address, expires_in), device_code_wait(expires_in)))
    } else {
        let url = proxy.begin_all_files_consent().await.map_err(explain)?;
        (!url.is_empty()).then(|| (consent_sign_in_page(&to, &url, service), SIGN_IN_WAIT))
    };
    let Some((told, wait)) = sign_in else {
        print!("{}", consent_not_asked_text(&tag, &proxy.all_files_consent().await?));
        return Ok(());
    };
    print!("{told}");
    tokio::select! {
        result = tokio::time::timeout(wait, wait::wait_for_all_files_consent(&proxy)) => {
            result.context("timed out")??;
        }
        _ = tokio::signal::ctrl_c() => {
            proxy.cancel_sign_in().await?;
            bail!("cancelled; nothing changed for {label}");
        }
    }
    println!("{tag}{CONSENT_GIVEN}");
    Ok(())
}

/// What `account consent` prints for its sign-in in the browser at `url`, `to` saying what it is
/// for; the page is opened in the browser here too when one is ([`open_browser`]).
fn consent_sign_in_page(to: &str, url: &str, service: CloudService) -> String {
    let company = service.company();
    if open_browser() {
        spawn_browser(url);
        format!("Opening the {company} sign-in page in your browser. {to}, sign in there. If it does not open, visit:\n\n  {url}\n\n")
    } else {
        format!("{to}, sign in on the {company} sign-in page. Open this address in a browser:\n\n  {url}\n\n")
    }
}

/// `account app-registration` (`docs/design/accounts.md` §8.1): the app registration the chosen
/// account signs in with, or a change to `asked`, a client ID and a tenant, two empty strings
/// for K1Drive's own. A change opens the sign-in the daemon answers with, as `login` does —
/// with `device_code`, a sign-in on any device — and waits until the account has the new
/// registration or says why it has not.
async fn app_registration(daemon: &Daemon, option: Option<&str>, asked: Option<(String, String)>, device_code: bool) -> anyhow::Result<()> {
    let chosen = daemon.chosen(option).await?;
    let (label, tag, service) = (chosen.account.label.clone(), chosen.tag(), chosen.account.service);
    // Uncached: the wait polls `AppRegistrationChanges` and `LastError` directly.
    let proxy = AccountProxy::builder(&daemon.connection)
        .path(chosen.account.path.clone())?
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()
        .await?;
    let Some((client_id, tenant)) = asked else {
        print!("{}", registration_shown_text(&tag, &proxy.client_id().await?, &proxy.tenant().await?, service));
        return Ok(());
    };
    let changes_before = proxy.app_registration_changes().await?;
    let explain = |e: zbus::Error| anyhow!(explain_account_error(AccountAction::SetAppRegistration(&label), &e));
    let company = service.company();
    let wait = if service == CloudService::GoogleDrive {
        super::add::check_google_asked(&client_id, &tenant, device_code)?;
        let secret = read_hidden_line("The client secret of the app registration: ", "the client secret")?;
        let url = proxy.set_app_registration_with_secret(&client_id, &secret).await.map_err(explain)?;
        print!("{}", app_registration_sign_in_page(&label, &url, company));
        SIGN_IN_WAIT
    } else if device_code {
        let (code, address, expires_in) = proxy.set_app_registration_with_device_code(&client_id, &tenant).await.map_err(explain)?;
        if code.is_empty() {
            println!("{tag}{ALREADY_ON_REGISTRATION}");
            return Ok(());
        }
        let to = format!("To sign {label} in with the new app registration");
        print!("{}", device_code_text(&to, &code, &address, expires_in));
        device_code_wait(expires_in)
    } else {
        let url = proxy.set_app_registration(&client_id, &tenant).await.map_err(explain)?;
        if url.is_empty() {
            println!("{tag}{ALREADY_ON_REGISTRATION}");
            return Ok(());
        }
        print!("{}", app_registration_sign_in_page(&label, &url, company));
        SIGN_IN_WAIT
    };
    tokio::select! {
        result = tokio::time::timeout(wait, wait::wait_for_app_registration(&proxy, changes_before)) => {
            result.context("timed out")??;
        }
        _ = tokio::signal::ctrl_c() => {
            proxy.cancel_sign_in().await?;
            bail!("cancelled; {label} keeps its app registration");
        }
    }
    println!("{tag}{REGISTRATION_CHANGED}");
    Ok(())
}

/// What `account app-registration` prints for its sign-in in the browser at `url`, for the
/// account `label`, on the sign-in page of `company`; the page is opened in the browser here
/// too when one is ([`open_browser`]).
fn app_registration_sign_in_page(label: &str, url: &str, company: &str) -> String {
    if open_browser() {
        spawn_browser(url);
        format!(
            "Opening the {company} sign-in page in your browser, to sign {label} in with the new app registration. \
             If it does not open, visit:\n\n  {url}\n\n"
        )
    } else {
        format!(
            "To change the app registration of {label}, sign in on the {company} sign-in page. Open this address \
             in a browser:\n\n  {url}\n\n"
        )
    }
}
