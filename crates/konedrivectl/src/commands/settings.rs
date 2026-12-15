use std::io::{BufRead, IsTerminal, Write};

use anyhow::{anyhow, bail, Context};
use konedrivectl::text::refusals::{explain_account_error, AccountAction};
use konedrivectl::text::settings::{on_battery_text, on_metered_text, proxy_text, secret_store_text};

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
                            let password = read_password(&format!("The password for {user} at {}: ", address.trim()))?;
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

/// The password of a proxy: typed in the terminal after `prompt`, which is not shown as it is
/// typed; or, when stdin is not a terminal, its first line. Never an argument, which other
/// users' `ps` would read. Empty: the one kept for the same address and user name.
fn read_password(prompt: &str) -> anyhow::Result<String> {
    let stdin = std::io::stdin();
    let mut line = String::new();
    if stdin.is_terminal() {
        eprint!("{prompt}");
        std::io::stderr().flush().context("cannot ask for the password")?;
        let fd = libc::STDIN_FILENO;
        // SAFETY: `termios` is plain data, filled by `tcgetattr` before it is read.
        let mut shown: libc::termios = unsafe { std::mem::zeroed() };
        // SAFETY: `fd` is open, and `shown` is a `termios` to fill.
        if unsafe { libc::tcgetattr(fd, &mut shown) } != 0 {
            bail!("cannot ask for the password: {}", std::io::Error::last_os_error());
        }
        let mut hidden = shown;
        // Not shown as typed; the newline that ends it still is.
        hidden.c_lflag &= !libc::ECHO;
        hidden.c_lflag |= libc::ECHONL;
        // SAFETY: as above; `hidden` is `shown` with two flags changed.
        if unsafe { libc::tcsetattr(fd, libc::TCSANOW, &hidden) } != 0 {
            bail!("cannot ask for the password: {}", std::io::Error::last_os_error());
        }
        let read = stdin.lock().read_line(&mut line);
        // SAFETY: as above: the terminal as it was.
        unsafe { libc::tcsetattr(fd, libc::TCSANOW, &shown) };
        read.context("cannot read the password")?;
    } else {
        stdin.lock().read_line(&mut line).context("cannot read the password")?;
    }
    Ok(line.trim_end_matches(['\n', '\r']).to_owned())
}
