//! The `sync` commands that take a path: `Files` finds the account by it.

use anyhow::{bail, Context as _};
use k1drive_dbus::accounts::FilesProxy;
use k1drive_dbus::rows::FileRevisions;
use k1drivectl::text::files::{
    decide_revision_choice, folders_unread_text, free_text, menu_text, pin_text, restore_question, restored_text, revision_choice_text, revisions_text,
    unpin_text, DOWNLOADED, FREED_UP, PLAIN_PREFIX,
};
use k1drivectl::text::folder as said;
use k1drivectl::text::formats::warning_text;

use super::explain::{absolute_str, explained_paths, fail_if_holders_unhealthy, PathAction};
use crate::cli::PathCmd;
use crate::commands::browser::{open_browser, spawn_browser};
use crate::daemon::Daemon;

pub(super) async fn path_command(daemon: &Daemon, command: PathCmd) -> anyhow::Result<()> {
    match command {
        PathCmd::Hydrate { path } => {
            let call = async |files: &FilesProxy<'_>, paths: &[&str]| files.hydrate(paths[0]).await;
            change(daemon, PathAction::Hydrate, &[path], call, |(), _| DOWNLOADED.to_owned()).await
        }
        PathCmd::Dehydrate { path } => {
            let call = async |files: &FilesProxy<'_>, paths: &[&str]| files.dehydrate(paths[0]).await;
            change(daemon, PathAction::Dehydrate, &[path], call, |(), _| FREED_UP.to_owned()).await
        }
        PathCmd::Pin { paths } => {
            let call = async |files: &FilesProxy<'_>, paths: &[&str]| files.pin(paths).await;
            change(daemon, PathAction::Pin, &paths, call, pin_text).await
        }
        PathCmd::Unpin { paths } => {
            let call = async |files: &FilesProxy<'_>, paths: &[&str]| files.unpin(paths).await;
            change(daemon, PathAction::Unpin, &paths, call, |unpinned, _| unpin_text(unpinned)).await
        }
        PathCmd::Free { paths } => {
            let call = async |files: &FilesProxy<'_>, paths: &[&str]| files.free_up(paths).await;
            change(daemon, PathAction::Free, &paths, call, |freed, _| free_text(&freed)).await
        }
        PathCmd::State { path } => {
            let absolute = absolute_str(&path)?;
            let files = FilesProxy::new(&daemon.connection).await?;
            println!("{}", files.item_state(&absolute).await?);
            // An item in a folder shared with the account: whose, with what access, and what keeps it from syncing.
            let folders = daemon.folders().await?;
            if let Some(holder) = folders.holder(&absolute) {
                let shared = holder.sync.folder.shared_folders().await?;
                if let Some(folder) = shared.iter().find(|folder| std::path::Path::new(&absolute).starts_with(&folder.path)) {
                    println!("{}", k1drive_text::shared_folders::item_text(&folder.owner, &folder.access));
                    if let Some(line) = k1drive_text::shared_folders::state_text(&folder.state, k1drive_text::Client::CommandLine, holder.service) {
                        println!("{line}");
                    }
                }
            }
            Ok(())
        }
        PathCmd::Menu { paths } => {
            let paths = paths.iter().map(|path| absolute_str(path)).collect::<anyhow::Result<Vec<String>>>()?;
            let refs: Vec<&str> = paths.iter().map(String::as_str).collect();
            let files = FilesProxy::new(&daemon.connection).await?;
            print!("{}", menu_text(&files.menu(&refs).await?));
            Ok(())
        }
        PathCmd::Open { path, print } => {
            let absolute = absolute_str(&path)?;
            let files = FilesProxy::new(&daemon.connection).await?;
            let result = files.web_url(&absolute).await;
            let url = explained_paths(daemon, PathAction::Open, std::slice::from_ref(&absolute), result).await?;
            println!("{url}");
            // Only an address of the web is handed to the opener, whatever answered.
            if !print && open_browser() && url.starts_with("https://") {
                spawn_browser(&url);
            }
            Ok(())
        }
        PathCmd::Revisions { path } => {
            let absolute = absolute_str(&path)?;
            let files = FilesProxy::new(&daemon.connection).await?;
            let result = files.revisions(&absolute).await;
            let answer = explained_paths(daemon, PathAction::Revisions, std::slice::from_ref(&absolute), result).await?;
            print!("{}", revisions_text(&answer.revisions));
            Ok(())
        }
        PathCmd::RestoreRevision { path, revision, yes } => restore_revision(daemon, &path, &revision, yes).await,
    }
}

/// `sync restore-version`: the file's revisions are read, the one named must be an earlier
/// one (else the command line has to change, status 2), and the question is asked — of a
/// terminal alone, before anything is read, unless `--yes`, as `sync forget` asks. The
/// restore is guarded by the eTag read with the revisions: a file changed in OneDrive
/// meanwhile is refused, and nothing is restored.
async fn restore_revision(daemon: &Daemon, path: &str, revision: &str, yes: bool) -> anyhow::Result<()> {
    use std::io::{IsTerminal as _, Write as _};
    let question = said::decide_unsent_question(yes, std::io::stdin().is_terminal());
    if question == said::UnsentQuestion::NoTerminal {
        bail!("{}", said::NO_TERMINAL_TO_ASK);
    }
    let absolute = absolute_str(path)?;
    let paths = std::slice::from_ref(&absolute);
    let files = FilesProxy::new(&daemon.connection).await?;
    let result = files.revisions(&absolute).await;
    let FileRevisions { etag, revisions } = explained_paths(daemon, PathAction::Revisions, paths, result).await?;
    if let Some(why) = revision_choice_text(decide_revision_choice(&revisions, revision), &absolute, revision) {
        return Err(crate::Usage(why).into());
    }
    if question == said::UnsentQuestion::Asked {
        eprint!("{}", restore_question(&absolute, revision));
        std::io::stderr().flush().context("cannot write the question")?;
        let mut line = String::new();
        let is_line_read = std::io::stdin().read_line(&mut line).context("cannot read the answer")? > 0;
        match said::decide_unsent_answer(is_line_read.then_some(line.as_str())) {
            said::UnsentAnswer::GoOn => {}
            said::UnsentAnswer::NotAnswered => bail!("{}", said::QUESTION_NOT_ANSWERED),
            said::UnsentAnswer::Declined => return Err(crate::Declined(said::NOTHING_CHANGED).into()),
        }
    }
    // Answered once OneDrive answered the restore, however long that takes.
    let result = daemon.unlimited_files().await?.restore_revision(&absolute, &etag, revision).await;
    explained_paths(daemon, PathAction::RestoreRevision, paths, result).await?;
    println!("{}", restored_text(&absolute, revision));
    Ok(())
}

/// The one sequence of the commands that change what is here, by path: the paths `given`
/// are made absolute, `call` is made with them, a refusal is explained against the folder
/// that holds the path it is about, what was done is said (`said`, which is given how a
/// command suggested about these paths starts), and the command fails after all when a
/// folder that holds one of the paths needs attention. Once the call went through, what was
/// done is always said.
async fn change<T>(
    daemon: &Daemon,
    action: PathAction,
    given: &[String],
    call: impl AsyncFnOnce(&FilesProxy<'static>, &[&str]) -> zbus::Result<T>,
    said: impl FnOnce(T, &str) -> String,
) -> anyhow::Result<()> {
    let paths = given.iter().map(|path| absolute_str(path)).collect::<anyhow::Result<Vec<String>>>()?;
    let refs: Vec<&str> = paths.iter().map(String::as_str).collect();
    // Without the answer limit: a download is answered when the file is here, and a folder
    // kept or freed up when every file in it was gone through.
    let files = daemon.unlimited_files().await?;
    let result = call(&files, &refs).await;
    let done = explained_paths(daemon, action, &paths, result).await?;
    // The call went through: what was done is said whatever happens next. The folders are
    // read only for the account a suggested command names and for the check afterwards; if
    // they cannot be read, the command still succeeded, and says so with a warning.
    let folders = match daemon.folders().await {
        Ok(folders) => folders,
        Err(error) => {
            println!("{}", said(done, PLAIN_PREFIX));
            eprintln!("{}", warning_text(&folders_unread_text(&error.to_string())));
            return Ok(());
        }
    };
    // A command suggested about the paths (`sync transfers`) is one account's: the one the
    // paths are in, if they are in one.
    let mut holders: Vec<_> = paths.iter().filter_map(|path| folders.holder(path)).collect();
    holders.dedup_by(|a, b| a.root == b.root);
    let one = match holders.as_slice() {
        [one] => Some(*one),
        _ => None,
    };
    println!("{}", said(done, &folders.prefix(one)));
    fail_if_holders_unhealthy(&folders, &paths).await
}
