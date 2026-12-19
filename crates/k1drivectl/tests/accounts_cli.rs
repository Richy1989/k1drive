//! Design test 12: `k1drivectl` with several accounts, against the daemon over a private
//! bus — the `account` commands; an account chosen by id, label or email, with `--account` or
//! `K1DRIVE_ACCOUNT`, and a command that needs one refused with exit status 2 when there are
//! several and none is chosen; the path commands, routed by `Files` whichever account holds
//! the path, and refusing `--account`; `status` and `sync status` over every account; and
//! `account add`, which signs in and adds the account under its email. No client ID is set:
//! the daemon's built-in one is what `status` shows and what a sign-in address carries.
//! An account that never signs in is added through the daemon's manager.

mod common;

use std::time::Duration;

use common::{err_text, out_text, run_env};
use k1drive_dbus::testing::TestBus;

use k1drived::config::DEFAULT_CLIENT_ID;

async fn wait_for(what: &str, mut check: impl FnMut() -> bool) {
    for _ in 0..250 {
        if check() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("timed out waiting for {what}");
}

/// Runs a command that must fail, and returns its exit status and what it said.
fn failed(bus: &TestBus, args: &[&str], env: &[(&str, &str)]) -> (i32, String) {
    let out = run_env(bus.address(), args, env);
    assert!(!out.status.success(), "{args:?} must fail: {out:?}");
    assert!(out_text(&out).is_empty(), "a refusal prints nothing on stdout: {out:?}");
    (out.status.code().unwrap(), err_text(&out))
}

/// Runs a command that must succeed, and returns what it printed.
fn succeeded(bus: &TestBus, args: &[&str], env: &[(&str, &str)]) -> String {
    let out = run_env(bus.address(), args, env);
    assert!(out.status.success(), "{args:?} must succeed: {out:?}");
    out_text(&out)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn accounts_are_added_chosen_renamed_and_removed() {
    let bus = TestBus::start();
    let dir = tempfile::tempdir().unwrap();
    let daemon = common::start_daemon(&bus, dir.path()).await;

    assert!(succeeded(&bus, &["account", "list"], &[]).starts_with("No accounts yet."));
    let (status, told) = failed(&bus, &["logout"], &[]);
    assert_eq!(status, 1, "{told}");
    assert!(told.contains("No account yet: `k1drivectl account add`"), "{told}");
    let (status, told) = failed(&bus, &["login"], &[(k1drivectl::ACCOUNT_VARIABLE, "Test")]);
    assert_eq!(status, 1, "{told}");
    assert!(told.contains("K1DRIVE_ACCOUNT names the account \"Test\", and there are no accounts yet"), "{told}");

    // `account add` adds a new account: it takes none to act on.
    let (status, told) = failed(&bus, &["--account", "x", "account", "add", "--mode", "read-only"], &[]);
    assert_eq!(status, 2, "{told}");
    assert!(told.contains("`account add` adds a new account: leave out --account"), "{told}");
    assert!(daemon.manager.accounts().is_empty());

    let personal = daemon.manager.add("Personal", &daemon.connection).await.unwrap().id.clone();
    daemon.manager.add("Family", &daemon.connection).await.unwrap();
    daemon.manager.accounts()[1].account.state().update(|s| s.email = "family.ann@live.com".into());

    let list = succeeded(&bus, &["account", "list"], &[]);
    let lines: Vec<&str> = list.lines().collect();
    assert_eq!(lines.len(), 3, "{list}");
    assert!(lines[0].starts_with("ID ") && lines[0].ends_with("FOLDER"), "{list}");
    assert!(lines[1].starts_with(&format!("{personal}  Personal")) && lines[1].contains("signed-out"), "{list}");
    assert!(lines[1].contains("read-only") && lines[1].ends_with('\u{2014}'), "{list}");
    assert!(lines[2].contains("Family") && lines[2].contains("family.ann@live.com"), "{list}");

    // Several accounts and none chosen: exit status 2, naming them.
    let (status, told) = failed(&bus, &["logout"], &[]);
    assert_eq!(status, 2, "{told}");
    assert!(told.contains("Several accounts: choose one with --account (Personal, Family)"), "{told}");

    // By id, by label or email in any case, and from the environment; --account first.
    let label_of = |text: String| text.lines().next().unwrap_or_default().to_owned();
    assert_eq!(label_of(succeeded(&bus, &["--account", &personal, "status"], &[])), "Label:      Personal");
    assert_eq!(label_of(succeeded(&bus, &["status", "--account", "FAMILY"], &[])), "Label:      Family");
    assert_eq!(label_of(succeeded(&bus, &["--account", "Family.Ann@LIVE.com", "status"], &[])), "Label:      Family");
    let env = [(k1drivectl::ACCOUNT_VARIABLE, "family")];
    assert_eq!(label_of(succeeded(&bus, &["status"], &env)), "Label:      Family");
    assert_eq!(label_of(succeeded(&bus, &["--account", "personal", "status"], &env)), "Label:      Personal");
    let (status, told) = failed(&bus, &["--account", "nobody", "logout"], &[]);
    assert_eq!(status, 2, "{told}");
    assert!(told.contains("there is no account \"nobody\"") && told.contains("Personal, Family"), "{told}");
    assert!(succeeded(&bus, &["--account", "family", "logout"], &[]).contains("Signed out of Family."));

    assert_eq!(succeeded(&bus, &["account", "rename", "family", "Home"], &[]).trim(), "Renamed Family to Home.");
    // A label may be an email; it may not hold a "/".
    assert_eq!(succeeded(&bus, &["account", "rename", "home", "a@b"], &[]).trim(), "Renamed Home to a@b.");
    assert_eq!(succeeded(&bus, &["account", "rename", "A@B", "Home"], &[]).trim(), "Renamed a@b to Home.");
    let (_, told) = failed(&bus, &["account", "rename", "home", "a/b"], &[]);
    assert!(told.contains("\"a/b\" cannot be an account's label"), "{told}");
    let (status, told) = failed(&bus, &["--account", "home", "account", "remove", "home"], &[]);
    assert_eq!(status, 2, "{told}");
    assert!(told.contains("leave out --account"), "{told}");

    // Always asked, also with nothing unsent: with no terminal to ask on, only `--yes` goes on.
    let (_, told) = failed(&bus, &["account", "remove", "home"], &[]);
    assert!(told.contains("there is no terminal to ask on") && told.contains("--yes"), "{told}");
    let removed = succeeded(&bus, &["account", "remove", "home", "--yes"], &[]);
    assert!(removed.starts_with("Removed the account Home:") && removed.contains("It had no folder."), "{removed}");
    let list = succeeded(&bus, &["account", "list"], &[]);
    assert!(!list.contains("Home") && list.contains("Personal"), "{list}");
    // One account again: nothing to choose.
    assert!(succeeded(&bus, &["logout"], &[]).contains("Signed out of Personal."));
}

/// `account add` signs in and adds the account under its email, in the mode it is told, with
/// no account and with one present; a OneDrive account that is added already is not added
/// again; a sign-in that fails adds nothing. With no mode it is refused.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn account_add_signs_in_and_names_the_account_by_its_email() {
    let bus = TestBus::start();
    let dir = tempfile::tempdir().unwrap();
    let server = wiremock::MockServer::start().await;
    common::mock_identity(&server, "ann-code", "AT1", "ann@outlook.com", "D1").await;
    common::mock_identity(&server, "bob-code", "AT2", "bob@live.com", "D2").await;
    let daemon = common::start_daemon_signing_in(&bus, dir.path(), &server).await;
    let add_in = |mode: &'static str, answer: &'static str| {
        let address = bus.address().to_owned();
        async move {
            tokio::task::spawn_blocking(move || common::run_signing_in(&address, &["account", "add", "--mode", mode], answer)).await.unwrap()
        }
    };
    let add = |answer: &'static str| add_in("read-only", answer);
    let labels = || daemon.manager.accounts().iter().map(|a| a.account.state().get().label).collect::<Vec<_>>();

    // The mode is asked for: none, or one that is not a mode, is refused before anything starts.
    for args in [&["account", "add"][..], &["account", "add", "--mode", "two-way"]] {
        let (status, told) = failed(&bus, args, &[]);
        assert_eq!(status, 2, "{told}");
        assert!(told.contains("--mode"), "{told}");
    }

    // A sign-in the browser refuses: no account.
    let out = add("error=access_denied").await;
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(err_text(&out).contains("the account was not added: Access was denied in the browser."), "{out:?}");
    assert!(labels().is_empty());
    let config = std::fs::read_to_string(dir.path().join("config.toml")).unwrap_or_default();
    assert!(!config.contains("[[accounts]]"), "a failed sign-in leaves no account: {config}");
    assert!(succeeded(&bus, &["account", "list"], &[]).starts_with("No accounts yet."));

    // With no account: the address is printed, with the built-in client ID and the scope of
    // the mode, and the account is named by its email.
    let out = add("code=ann-code").await;
    assert!(out.status.success(), "{out:?}");
    let said = out_text(&out);
    assert!(said.contains("Open this address in a browser:"), "{said}");
    let url = said.split_whitespace().find(|w| w.starts_with("http")).unwrap_or_default();
    assert!(url.contains(DEFAULT_CLIENT_ID) && url.contains("scope=Files.Read+"), "{said}");
    assert!(said.contains("Signed in. The account is called ann@outlook.com"), "{said}");
    assert_eq!(labels(), ["ann@outlook.com"]);

    // With one present: another one, by its own email, read-write.
    let out = add_in("read-write", "code=bob-code").await;
    assert!(out.status.success(), "{out:?}");
    let said = out_text(&out);
    assert!(said.contains("scope=Files.ReadWrite+") && said.contains("The account is called bob@live.com"), "{said}");
    assert_eq!(labels(), ["ann@outlook.com", "bob@live.com"]);
    let list = succeeded(&bus, &["account", "list"], &[]);
    let line = |label: &str| list.lines().find(|line| line.contains(label)).unwrap_or_default().to_owned();
    assert!(line("ann@outlook.com").contains("signed-in") && line("ann@outlook.com").contains("read-only"), "{list}");
    assert!(line("bob@live.com").contains("signed-in") && line("bob@live.com").contains("read-write"), "{list}");

    // The same OneDrive account again: not added, and told under which name it is.
    let out = add("code=ann-code").await;
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(err_text(&out).contains("this OneDrive account is already added, as ann@outlook.com"), "{out:?}");
    assert_eq!(labels().len(), 2);
}

/// A daemon that stops while `account add` waits for the browser sends no `SignInFinished`:
/// the command ends at once, and says the daemon stopped.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn account_add_ends_when_the_daemon_stops() {
    use std::io::Read;
    let bus = TestBus::start();
    let dir = tempfile::tempdir().unwrap();
    let daemon = common::start_daemon(&bus, dir.path()).await;
    let address = bus.address().to_owned();
    let mut waiting =
        tokio::task::spawn_blocking(move || common::start_signing_in(&address, &["account", "add", "--mode", "read-only"])).await.unwrap();
    assert!(waiting.address.is_some(), "no sign-in address: {}", waiting.printed);

    // The daemon leaves the bus, as one that exits does.
    daemon.connection.clone().close().await.unwrap();
    let child = waiting.child.0.as_mut().unwrap();
    let mut status = None;
    wait_for("`account add` to end", || {
        status = child.try_wait().unwrap();
        status.is_some()
    })
    .await;
    assert_eq!(status.unwrap().code(), Some(1));
    let mut said = String::new();
    child.stderr.take().unwrap().read_to_string(&mut said).unwrap();
    assert!(said.contains("the daemon stopped before the sign-in ended. Nothing was added"), "{said}");
}

/// A development build's `dev add-account <label>` adds a signed-out account under the
/// label, as `account add <label>` did; a release build has no such command.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn dev_add_account_adds_a_signed_out_account() {
    let bus = TestBus::start();
    let dir = tempfile::tempdir().unwrap();
    let daemon = common::start_daemon(&bus, dir.path()).await;
    if !cfg!(feature = "dev-tools") {
        let (status, told) = failed(&bus, &["dev", "add-account", "Local"], &[]);
        assert_eq!(status, 2, "{told}");
        assert!(daemon.manager.accounts().is_empty());
        return;
    }
    let added = succeeded(&bus, &["dev", "add-account", "Local"], &[]);
    let account = daemon.manager.accounts()[0].clone();
    assert!(added.contains(&format!("Added the account Local ({})", account.id)), "{added}");
    assert_eq!(account.account.state().get().state, k1drived::account::state::SignInState::SignedOut);
    let list = succeeded(&bus, &["account", "list"], &[]);
    assert!(list.contains("Local") && list.contains("signed-out"), "{list}");
    let (_, told) = failed(&bus, &["dev", "add-account", "local"], &[]);
    assert!(told.contains("cannot be an account's label") && told.contains("already used"), "{told}");
    let (status, told) = failed(&bus, &["--account", "Local", "dev", "add-account", "Other"], &[]);
    assert_eq!(status, 2, "{told}");
    assert!(told.contains("leave out --account"), "{told}");
}

/// The daemon takes a label with an "@" (`config::check_label`: an account is commonly named
/// by its email), and the CLI says nothing else in what it adds to a refused label,
/// whatever it was refused for.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_the_cli_says_of_a_label_is_what_the_daemon_takes() {
    let bus = TestBus::start();
    let dir = tempfile::tempdir().unwrap();
    let daemon = common::start_daemon(&bus, dir.path()).await;

    // The rule itself: an email is a label.
    daemon.manager.add("ann@outlook.com", &daemon.connection).await.unwrap();
    assert!(succeeded(&bus, &["account", "rename", "ann@outlook.com", "a@b"], &[]).contains("to a@b"));
    assert_eq!(daemon.manager.accounts()[0].account.state().get().label, "a@b");

    // Refused for its length, and told no rule about "@" on the way.
    let (_, told) = failed(&bus, &["account", "rename", "a@b", &"x".repeat(41)], &[]);
    assert!(told.contains("at most 40"), "{told}");
    assert!(!told.contains("no \"@\""), "the CLI says a label has no \"@\", and the daemon takes one: {told}");
}

/// `account add --client-id --tenant` adds the account with its own app registration, whose
/// address is the tenant's; `account app-registration` changes it, by a sign-in that must
/// reach the account's own OneDrive, and says what it is. The command line refuses `--tenant`
/// alone and `--k1drive` with `--client-id`; the daemon refuses what is not a registration.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_account_is_added_with_its_own_registration_and_changed_back() {
    const OWN: &str = "0f8fad5b-d9cb-469f-a165-70867728950e";
    let bus = TestBus::start();
    let dir = tempfile::tempdir().unwrap();
    let server = wiremock::MockServer::start().await;
    common::mock_identity(&server, "ann-code", "AT1", "ann@outlook.com", "D1").await;
    common::mock_identity(&server, "bob-code", "AT2", "bob@live.com", "D2").await;
    let _daemon = common::start_daemon_signing_in(&bus, dir.path(), &server).await;
    let signing_in = |args: &'static [&'static str], answer: &'static str| {
        let address = bus.address().to_owned();
        async move { tokio::task::spawn_blocking(move || common::run_signing_in(&address, args, answer)).await.unwrap() }
    };

    for args in [&["account", "add", "--mode", "read-only", "--tenant", "consumers"][..], &["account", "app-registration", "--tenant", "consumers"]] {
        assert_eq!(failed(&bus, args, &[]).0, 2, "{args:?}");
    }
    let (status, told) = failed(&bus, &["account", "add", "--mode", "read-only", "--client-id", OWN, "--tenant", "a/b"], &[]);
    assert_eq!(status, 1);
    assert!(told.contains("cannot start signing in, and no account was added: invalid tenant: expected a Directory"), "{told}");

    let out = signing_in(&["account", "add", "--mode", "read-only", "--client-id", OWN, "--tenant", "contoso.onmicrosoft.com"], "code=ann-code").await;
    assert!(out.status.success(), "{out:?}");
    let url = out_text(&out).split_whitespace().find(|w| w.starts_with("http")).unwrap_or_default().to_owned();
    assert!(url.contains("/contoso.onmicrosoft.com/oauth2/v2.0/authorize") && url.contains(OWN), "{url}");
    assert!(succeeded(&bus, &["account", "list"], &[]).contains("your own"));
    assert!(succeeded(&bus, &["account", "app-registration"], &[]).contains("Tenant:     contoso.onmicrosoft.com\n"));

    assert_eq!(failed(&bus, &["account", "app-registration", "--client-id", OWN, "--k1drive"], &[]).0, 2);
    let (_, told) = failed(&bus, &["account", "app-registration", "--client-id", "abc"], &[]);
    assert!(told.contains("cannot change the app registration of ann@outlook.com: invalid client ID"), "{told}");
    let said = succeeded(&bus, &["account", "app-registration", "--client-id", OWN, "--tenant", "contoso.onmicrosoft.com"], &[]);
    assert_eq!(said, "Already on this app registration.\n");

    // Another OneDrive: refused, and the account keeps its registration.
    let out = signing_in(&["account", "app-registration", "--k1drive"], "code=bob-code").await;
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(err_text(&out).contains("signed in to a different OneDrive than ann@outlook.com"), "{out:?}");
    assert!(succeeded(&bus, &["account", "list"], &[]).contains("your own"));

    let out = signing_in(&["account", "app-registration", "--k1drive"], "code=ann-code").await;
    assert!(out.status.success(), "{out:?}");
    let said = out_text(&out);
    assert!(said.starts_with("To change the app registration of ann@outlook.com, sign in on the Microsoft sign-in page."), "{said}");
    assert!(said.contains(DEFAULT_CLIENT_ID), "{said}");
    assert!(said.ends_with("Signed in with the new app registration.\n"), "{said}");
    assert_eq!(succeeded(&bus, &["account", "app-registration"], &[]), "K1Drive's own app registration\n");
}
