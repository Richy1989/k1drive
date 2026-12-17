mod cli;
mod commands;
mod daemon;
mod read;
mod wait;

use std::process::ExitCode;

use anyhow::anyhow;
use clap::Parser;
use k1drivectl::choice::NoChoice;
use k1drivectl::text::refusals::{explain_account_error, is_unanswered, unanswered_text, AccountAction};

use cli::{AccountCmd, Cli, Cmd, FolderCmd, SyncCmd};
use commands::account::account;
#[cfg(feature = "dev-tools")]
use commands::dev::dev;
use commands::login::login;
use commands::settings::settings;
use commands::status::status;
use commands::sync::sync;
use commands::version::print_version;
use daemon::Daemon;

/// A command line that has to change: exits with status 2, as clap's own usage errors do.
#[derive(Debug)]
pub(crate) struct Usage(pub(crate) String);

impl std::fmt::Display for Usage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Usage {}

/// The user answered "no" to a command's question: nothing was changed, and the command
/// exits with status 1 — it did not do what it was asked, so `k1drivectl … && next`
/// does not go on. The sentence is said as it is, not as an error.
#[derive(Debug)]
pub(crate) struct Declined(pub(crate) &'static str);

impl std::fmt::Display for Declined {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for Declined {}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            if let Some(declined) = error.downcast_ref::<Declined>() {
                eprintln!("{declined}");
                return ExitCode::FAILURE;
            }
            // A call the daemon did not answer, not explained by its command: said the same way everywhere.
            if error.chain().any(|cause| cause.downcast_ref::<zbus::Error>().is_some_and(is_unanswered)) {
                eprintln!("Error: {}", unanswered_text());
                return ExitCode::FAILURE;
            }
            eprintln!("Error: {error:?}");
            if error.downcast_ref::<Usage>().is_some() {
                ExitCode::from(2)
            } else if let Some(no_choice) = error.downcast_ref::<NoChoice>() {
                ExitCode::from(no_choice.exit_status())
            } else {
                ExitCode::FAILURE
            }
        }
    }
}

/// Why `command` takes no `--account`, if it takes none: it names its account itself, acts on
/// every account, or (a path command) acts on the account whose folder holds the path. Given
/// anyway, `--account` is refused rather than ignored, so a mistaken option never silently
/// does something else. `K1DRIVE_ACCOUNT`, a default for a whole shell, is ignored by them.
fn takes_no_account(command: &Cmd) -> Option<&'static str> {
    match command {
        Cmd::Settings { .. } => Some("the settings are one for every account"),
        Cmd::Account { command: AccountCmd::List } => Some("`account list` shows every account"),
        Cmd::Account { command: AccountCmd::Add { .. } } => Some("`account add` adds a new account"),
        #[cfg(feature = "dev-tools")]
        Cmd::Dev { command: cli::DevCmd::AddAccount { .. } } => Some("`dev add-account` adds a new account"),
        Cmd::Account { command: AccountCmd::Rename { .. } | AccountCmd::Remove { .. } } => {
            Some("`account rename` and `account remove` take the account as their first argument")
        }
        Cmd::Sync { command: SyncCmd::Path(_) } => Some("the path decides the account"),
        Cmd::Sync { command: SyncCmd::Folder(FolderCmd::Anyway { all: true }) } => Some("`sync anyway --all` acts on every account"),
        _ => None,
    }
}

async fn run(cli: Cli) -> anyhow::Result<()> {
    if cli.version {
        print_version().await;
        return Ok(());
    }
    let Some(command) = cli.command else {
        return Err(Usage("a command is needed: see k1drivectl --help".to_owned()).into());
    };
    if let (Some(_), Some(why)) = (&cli.account, takes_no_account(&command)) {
        return Err(Usage(format!("{why}: leave out --account")).into());
    }
    let daemon = Daemon::connect().await?;
    let option = cli.account.as_deref();
    match command {
        Cmd::Account { command } => account(&daemon, option, command).await,
        Cmd::Settings { command } => settings(&daemon, command).await,
        Cmd::Login { device_code } => login(&daemon, option, device_code).await,
        Cmd::Logout => {
            let chosen = daemon.chosen(option).await?.account;
            let proxy = daemon.account(&chosen.path).await?;
            let result = proxy.sign_out().await;
            result.map_err(|e| anyhow!(explain_account_error(AccountAction::SignOut(&chosen.label), &e)))?;
            println!("Signed out of {}.", chosen.label);
            Ok(())
        }
        Cmd::Status => status(&daemon, option).await,
        Cmd::Sync { command } => sync(&daemon, option, command).await,
        #[cfg(feature = "dev-tools")]
        Cmd::Dev { command } => dev(&daemon, option, command).await,
    }
}
