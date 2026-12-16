use anyhow::{anyhow, bail};
use konedrivectl::text::refusals::{explain_account_error, AccountAction};
use konedrivectl::text::settings::{on_battery_text, on_metered_text, proxy_text, secret_store_text};

use super::hidden_line::read_hidden_line;
use crate::cli::SettingsCmd;
use crate::daemon::Daemon;

/// `settings`: the manager's `PauseOnMetered`, `OnBattery`, `Proxy` and `SecretStore`, one of
/// each for every account.
pub(crate) async fn settings(daemon: &Daemon, command: SettingsCmd) -> anyhow::Result<()> {
    let manager = &daemon.manager;
    match command {
        SettingsCmd::OnMetered { choice: None } => println!("{}", on_metered_text(manager.pause_on_metered().await?)),
        SettingsCmd::OnMetered { choice: Some(choice) } => {
            let pause = choice == "pause";
            manager.set_pause_on_metered(pause).await.map_err(|e| anyhow!(explain_account_error(AccountAction::Settings, &e)))?;
            println!("{}", on_metered_text(pause));
        }
        SettingsCmd::OnBattery { choice: None } => println!("{}", on_battery_text(&manager.on_battery().await?)),
        SettingsCmd::OnBattery { choice: Some(choice) } => {
            manager.set_on_battery(&choice).await.map_err(|e| anyhow!(explain_account_error(AccountAction::Settings, &e)))?;
            println!("{}", on_battery_text(&choice));
        }
        SettingsCmd::Proxy { proxy, user } => {
            let refused = |e: zbus::Error| anyhow!(explain_account_error(AccountAction::Settings, &e));
            match (proxy.as_deref(), user) {
                (None, None) => {}
                (Some("system" | "none") | None, Some(_)) => bail!("--user goes with an address, or with manual for the one kept"),
                (Some(choice @ ("system" | "none")), None) | (Some(choice @ "manual"), None) => manager.set_proxy(choice).await.map_err(refused)?,
                (Some(proxy), user) => {
                    let address = if proxy == "manual" { manager.proxy_address().await? } else { proxy.to_owned() };
                    if address.is_empty() {
                        // The daemon's own refusal, which says what to give.
                        manager.set_proxy("manual").await.map_err(refused)?;
                    }
                    let (user, password) = match user {
                        Some(user) => {
                            let password = read_hidden_line(&format!("The password for {user} at {}: ", address.trim()), "the password")?;
                            (user, password)
                        }
                        None => (String::new(), String::new()),
                    };
                    manager.set_manual_proxy(&address, &user, &password).await.map_err(refused)?;
                }
            }
            // As the daemon keeps it: an address given is written back in its own form.
            println!("{}", proxy_text(&manager.proxy().await?, &manager.proxy_address().await?, &manager.proxy_user_name().await?));
        }
        SettingsCmd::SecretStore { store: None } => println!("{}", secret_store_text(&manager.secret_store().await?)),
        // What was done and what to do now, as the daemon says it. Without the answer limit:
        // answered once every account is signed out, which waits for a refresh under way.
        SettingsCmd::SecretStore { store: Some(store) } => {
            let switched = daemon.unlimited_manager().await?.set_secret_store(&store).await;
            println!("{}", switched.map_err(|e| anyhow!(explain_account_error(AccountAction::Settings, &e)))?);
        }
    }
    Ok(())
}

