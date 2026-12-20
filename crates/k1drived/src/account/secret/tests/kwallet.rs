//! The store against KWallet itself, KDE's own Secret Service: run by `tests/kwallet/run.sh`
//! alone, on a session bus of its own.

use std::ffi::OsString;
use std::io::Write;
use std::os::fd::OwnedFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::process::{Child, Command};
use std::time::Duration;

use zbus::fdo::DBusProxy;

use super::super::*;
use super::{answer_of, wait_for_owner};

/// The salt of the wallet's password, as long as KWallet's own.
const SALT: &[u8; 56] = b"k1drive-test............................................";

/// The hash of the empty password with [`SALT`], as KWallet and its PAM module make it:
/// PBKDF2 with HMAC-SHA-512, 50,000 rounds. KWallet asks for a password in a dialog of its own
/// process, which nobody answers here; a wallet whose password is empty it opens without one.
const HASH: &[u8; 56] = b"\x67\xae\x63\x21\xa4\x7e\x65\x34\xb1\x50\xc8\x61\x93\x86\xc3\xb7\xc4\x00\xae\x03\x84\x14\x04\x07\xc0\xa9\x5e\x30\
    \x04\x52\xe2\x89\x7f\x1d\xc5\x67\x15\xe8\xa4\x55\xb0\x14\xba\xb1\xda\x0b\xff\x5c\x62\xc2\xee\x96\x80\x17\x8c\x5c";

/// The program that serves the Secret Service in the KWallet that is here: `ksecretd` since KDE
/// Frameworks 6.14, `kwalletd6` or `kwalletd5` before it.
fn program() -> OsString {
    std::env::var_os("K1DRIVE_TEST_KWALLET").expect("tests/kwallet/run.sh runs this")
}

/// How the wallet is once KWallet runs.
#[derive(Debug, Clone, Copy)]
enum Wallet {
    /// Open since the login to the desktop, as KWallet's PAM module has it; made when there was
    /// none. KWallet before 6.30 says it is locked all the same, until a program asks for it to be
    /// opened, and then shows no dialog.
    OpenSinceLogin,
    /// Locked, if there is one: the first program that needs it open asks for that.
    Locked,
}

/// KWallet on the session bus. The next one started with the same home finds its wallet.
struct KWallet(Child);

impl KWallet {
    /// Starts one and waits until it owns the Secret Service's name; what is asked of it then is
    /// answered once its wallet is as `wallet` says.
    async fn start(home: &Path, wallet: Wallet, bus: &DBusProxy<'_>) -> Self {
        let wallets = home.join("data/kwalletd");
        std::fs::create_dir_all(&wallets).unwrap();
        std::fs::write(wallets.join("kdewallet.salt"), SALT).unwrap();
        let mut command = match wallet {
            Wallet::Locked => Command::new(program()),
            Wallet::OpenSinceLogin => Self::opened_by_the_login(home),
        };
        command.env("HOME", home).env("XDG_RUNTIME_DIR", home).env("XDG_DATA_HOME", home.join("data"));
        command.env("XDG_CONFIG_HOME", home.join("config")).env("XDG_CACHE_HOME", home.join("cache")).env("QT_QPA_PLATFORM", "offscreen");
        let started = Self(command.spawn().expect("KWallet's program"));
        wait_for_owner(bus, true).await;
        started
    }

    /// The command as KWallet's PAM module runs it: with a pipe that has the password's hash, and
    /// a socket that a program of the desktop's start sends the environment to, here an empty one.
    fn opened_by_the_login(home: &Path) -> Command {
        let (hash, mut hash_in) = std::io::pipe().unwrap();
        hash_in.write_all(HASH).unwrap();
        let socket = home.join("environment");
        let _ = std::fs::remove_file(&socket);
        let environment = UnixListener::bind(&socket).unwrap();
        drop(UnixStream::connect(&socket).unwrap());
        // It is told both by number, and takes 0 for none.
        let mut command = Command::new("sh");
        command.args(["-c", "exec \"$0\" --pam-login 3 4 3<&0 4<&1 < /dev/null > /dev/null"]).arg(program());
        command.env("PAM_KWALLET5_LOGIN", "1").stdin(hash).stdout(OwnedFd::from(environment));
        command
    }

    /// Ends it as the end of the desktop's session does, which writes the wallet to its file (a
    /// change is written 5 s after it otherwise), and says whether it ran until then and ended
    /// well.
    async fn stop(mut self, bus: &DBusProxy<'_>) -> bool {
        let ran = self.0.try_wait().unwrap().is_none();
        if ran {
            let application = Some("org.qtproject.Qt.QCoreApplication");
            let _ = bus.inner().connection().call_method(Some(SECRET_SERVICE), "/MainApplication", application, "quit", &()).await;
        }
        wait_for_owner(bus, false).await;
        ran && self.0.wait().unwrap().success()
    }
}

impl Drop for KWallet {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// What the Secret Service says of its default wallet.
async fn default_wallet_is_locked(session_bus: &zbus::Connection) -> bool {
    let service = oo7::dbus::api::Service::new(session_bus).await.unwrap();
    service.read_alias("default").await.unwrap().expect("there is a wallet").is_locked().await.unwrap()
}

/// `docs/design/accounts.md` §9: every operation does its work in KWallet, one after another in
/// one that runs, and as the first thing one just started hears from the store, over the
/// connection the store had to the one before; with the wallet open since the login, and with it
/// locked, where only the delete that asks the user nothing is refused.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore]
async fn every_operation_passes_kwallet() {
    let home = tempfile::tempdir().unwrap();
    let session_bus = zbus::Connection::session().await.unwrap();
    let bus = DBusProxy::new(&session_bus).await.unwrap();
    let store = SecretServiceStore::for_tests();
    let slot = SecretId::AccountToken(AccountId::new("0123456789ab"));

    // The login that finds no wallet makes it.
    let kwallet = KWallet::start(home.path(), Wallet::OpenSinceLogin, &bus).await;
    assert!(kwallet.stop(&bus).await);

    let mut wrong = Vec::new();
    for wallet in [Wallet::OpenSinceLogin, Wallet::Locked] {
        let kwallet = KWallet::start(home.path(), wallet, &bus).await;
        for (step, (operation, expected)) in [
            ("missing", "None"),
            ("wait_for", "()"),
            ("answers", "Ok(())"),
            ("exists", "Ok(false)"),
            ("load", "Ok(None)"),
            ("store", "Ok(())"),
            ("exists", "Ok(true)"),
            ("load", "Ok(Some(\"RT-2\"))"),
            ("store", "Ok(())"),
            ("load", "Ok(Some(\"RT-2\"))"),
            ("delete", "Ok(())"),
            ("exists", "Ok(false)"),
            ("store", "Ok(())"),
            ("delete_while_open", "Ok(())"),
            ("load", "Ok(None)"),
        ]
        .into_iter()
        .enumerate()
        {
            let said = answer_of(&store, &slot, operation).await;
            if said != expected {
                wrong.push(format!("{wallet:?}, step {step}, {operation}: {said}"));
            }
        }
        if !kwallet.stop(&bus).await {
            wrong.push(format!("{wallet:?}: KWallet did not run until it was stopped"));
        }
    }

    for wallet in [Wallet::OpenSinceLogin, Wallet::Locked] {
        let (deleted_while_open, token_after_it) = match wallet {
            Wallet::OpenSinceLogin => ("Ok(())", None),
            Wallet::Locked => ("Err(Locked)", Some("RT-1")),
        };
        for (operation, expected, token_after) in [
            ("missing", "None", Some("RT-1")),
            ("wait_for", "()", Some("RT-1")),
            ("answers", "Ok(())", Some("RT-1")),
            ("exists", "Ok(true)", Some("RT-1")),
            ("load", "Ok(Some(\"RT-1\"))", Some("RT-1")),
            ("store", "Ok(())", Some("RT-2")),
            ("delete", "Ok(())", None),
            ("delete_while_open", deleted_while_open, token_after_it),
        ] {
            let kwallet = KWallet::start(home.path(), Wallet::OpenSinceLogin, &bus).await;
            store.store(&slot, "K1Drive test", "RT-1").await.unwrap();
            kwallet.stop(&bus).await;

            let kwallet = KWallet::start(home.path(), wallet, &bus).await;
            let said = answer_of(&store, &slot, operation).await;
            // Its prompt would have opened the wallet, whose password is empty.
            if said == "Err(Locked)" && !default_wallet_is_locked(&session_bus).await {
                wrong.push(format!("{wallet:?}, {operation}: refused, after a prompt"));
            }
            let ran = kwallet.stop(&bus).await;

            let kwallet = KWallet::start(home.path(), Wallet::OpenSinceLogin, &bus).await;
            let token = store.load(&slot).await.unwrap();
            kwallet.stop(&bus).await;
            if (said.as_str(), token.as_deref(), ran) != (expected, token_after, true) {
                wrong.push(format!("{wallet:?}, {operation}: {said}; the token after it: {token:?}; KWallet ran until it was stopped: {ran}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// `docs/design/accounts.md` §9.1: the start waits for KWallet to come, and for the wallet that a
/// login makes, through a KWallet that has none yet and the one that follows it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore]
async fn kwallet_is_waited_for_until_it_has_a_wallet() {
    let home = tempfile::tempdir().unwrap();
    let session_bus = zbus::Connection::session().await.unwrap();
    let bus = DBusProxy::new(&session_bus).await.unwrap();
    let store = Arc::new(SecretServiceStore::for_tests());
    let waiting = |missing| {
        let store = Arc::clone(&store);
        tokio::spawn(async move { store.wait_for(missing).await })
    };
    let ends = |wait: tokio::task::JoinHandle<()>| async { tokio::time::timeout(Duration::from_secs(10), wait).await.expect("the wait ends").unwrap() };

    assert_eq!(store.missing().await, Some(Missing::Store));
    let (for_kwallet, for_a_wallet) = (waiting(Missing::Store), waiting(Missing::DefaultCollection));
    let kwallet = KWallet::start(home.path(), Wallet::Locked, &bus).await;
    ends(for_kwallet).await;
    assert_eq!(store.missing().await, Some(Missing::DefaultCollection), "nobody has made a wallet yet");
    assert!(!for_a_wallet.is_finished());
    assert!(kwallet.stop(&bus).await);

    // KWallet 5.103 says nothing of a wallet the login has just made until it is started again.
    if program().to_string_lossy().ends_with("kwalletd5") {
        for_a_wallet.abort();
        return;
    }
    let kwallet = KWallet::start(home.path(), Wallet::OpenSinceLogin, &bus).await;
    ends(for_a_wallet).await;
    assert_eq!(store.missing().await, None);
    assert!(kwallet.stop(&bus).await);
}
