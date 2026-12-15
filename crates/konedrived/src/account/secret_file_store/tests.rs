use std::os::unix::fs::PermissionsExt;

use super::*;
use crate::config::AccountId;

fn mode(path: &Path) -> u32 {
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

fn proxy(address: &str, user: &str) -> SecretId {
    SecretId::ProxyPassword { address: address.into(), user: user.into() }
}

/// A secret is stored, read back, counted and deleted, in a file of mode 0600 in a directory
/// of mode 0700, whatever the umask lets through.
#[tokio::test]
async fn a_secret_is_a_file_only_its_user_reads() {
    let dir = tempfile::tempdir().unwrap();
    let store = SecretFileStore::new(&Paths::in_dir(dir.path()));
    let slot = proxy("http://proxy.example:3128", "ann");
    assert!(!store.exists(&slot).await.unwrap());
    assert_eq!(store.load(&slot).await.unwrap(), None);

    store.store(&slot, "label", "s3cret").await.unwrap();

    let file = store.file(&slot).unwrap();
    assert_eq!(mode(&file), 0o600);
    assert_eq!(mode(file.parent().unwrap()), 0o700);
    assert!(store.exists(&slot).await.unwrap());
    assert_eq!(store.load(&slot).await.unwrap().as_deref(), Some("s3cret"));

    store.store(&slot, "label", "n3w").await.unwrap();
    assert_eq!(store.load(&slot).await.unwrap().as_deref(), Some("n3w"));
    assert!(!temporary(&file).exists(), "the write leaves no temporary file");

    store.delete(&slot).await.unwrap();
    assert!(!file.exists());
    assert_eq!(store.load(&slot).await.unwrap(), None);
    store.delete(&slot).await.unwrap();
}

/// An account's refresh token is in `accounts/<id>/`, which goes with the account.
#[tokio::test]
async fn an_accounts_token_is_in_its_directory() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::in_dir(dir.path());
    let store = SecretFileStore::new(&paths);
    let id = AccountId::new("0123456789ab");

    store.store(&SecretId::AccountToken(id.clone()), "label", "RT").await.unwrap();

    let account = paths.account(&id).unwrap();
    assert_eq!(std::fs::read_to_string(account.dir.join("refresh-token")).unwrap(), "RT");
    assert_eq!(mode(&account.dir), 0o700);
    // An id that names no account's directory has no file, and is never stored in one.
    let stray = SecretId::AccountToken(AccountId::new("../x"));
    assert!(!store.exists(&stray).await.unwrap());
    assert!(store.store(&stray, "label", "RT").await.is_err());
}

/// Each login of the manual proxy has a file of its own: another address or another user name
/// never reads it, and two are kept at once while the proxy changes.
#[tokio::test]
async fn each_proxy_login_has_a_file_of_its_own() {
    let dir = tempfile::tempdir().unwrap();
    let store = SecretFileStore::new(&Paths::in_dir(dir.path()));
    let ann = proxy("http://proxy.example:3128", "ann");
    store.store(&ann, "label", "ann's").await.unwrap();
    store.store(&proxy("http://proxy.example:3128", "bob"), "label", "bob's").await.unwrap();

    assert_eq!(store.load(&ann).await.unwrap().as_deref(), Some("ann's"));
    assert_eq!(store.load(&proxy("http://proxy.example:3129", "ann")).await.unwrap(), None);
    // The address's end and the user name's start do not run together.
    assert_eq!(store.load(&proxy("http://proxy.example:312", "8ann")).await.unwrap(), None);

    store.delete(&ann).await.unwrap();
    assert_eq!(store.load(&proxy("http://proxy.example:3128", "bob")).await.unwrap().as_deref(), Some("bob's"));
}

/// A temporary file a crash left in the middle of a write goes with the secret's delete.
#[tokio::test]
async fn a_delete_takes_a_temporary_file_a_crash_left() {
    let dir = tempfile::tempdir().unwrap();
    let store = SecretFileStore::new(&Paths::in_dir(dir.path()));
    let slot = proxy("socks5://proxy.example:1080", "");
    store.store(&slot, "label", "s3cret").await.unwrap();
    let file = store.file(&slot).unwrap();
    std::fs::write(temporary(&file), "half").unwrap();

    store.delete_while_open(&slot).await.unwrap();

    assert!(!file.exists() && !temporary(&file).exists());
}

/// Every proxy password goes, of whatever login, a temporary file a crash left too; the
/// accounts' tokens stay. With none kept, there is nothing to do.
#[tokio::test]
async fn every_proxy_password_goes_and_the_tokens_stay() {
    let dir = tempfile::tempdir().unwrap();
    let store = SecretFileStore::new(&Paths::in_dir(dir.path()));
    store.delete_every_proxy_password().await.unwrap();
    let token = SecretId::AccountToken(AccountId::new("0123456789ab"));
    store.store(&token, "label", "RT").await.unwrap();
    let (ann, bob) = (proxy("http://proxy.example:3128", "ann"), proxy("socks5://other.example:1080", "bob"));
    store.store(&ann, "label", "ann's").await.unwrap();
    store.store(&bob, "label", "bob's").await.unwrap();
    std::fs::write(temporary(&store.file(&ann).unwrap()), "half").unwrap();

    store.delete_every_proxy_password().await.unwrap();

    assert_eq!(std::fs::read_dir(store.proxy_passwords()).unwrap().count(), 0);
    assert_eq!(store.load(&token).await.unwrap().as_deref(), Some("RT"));
}

/// Writes of one secret at the same time, as a sign-in's and a refresh's can be, each go
/// through: the file holds one of them whole, and no temporary file is left.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn writes_of_one_secret_at_once_leave_one_of_them_whole() {
    let dir = tempfile::tempdir().unwrap();
    let store = std::sync::Arc::new(SecretFileStore::new(&Paths::in_dir(dir.path())));
    let slot = proxy("http://proxy.example:3128", "ann");
    let (short, long) = ("RT-short".to_owned(), "RT-long-".repeat(4096));
    let writers: Vec<_> = (0..8)
        .map(|n| {
            let (store, slot) = (std::sync::Arc::clone(&store), slot.clone());
            let secret = if n % 2 == 0 { short.clone() } else { long.clone() };
            tokio::spawn(async move {
                for _ in 0..50 {
                    store.store(&slot, "label", &secret).await.unwrap();
                }
            })
        })
        .collect();
    for writer in writers {
        writer.await.unwrap();
    }

    let file = store.file(&slot).unwrap();
    let kept = store.load(&slot).await.unwrap().unwrap();
    assert!(kept == short || kept == long, "{} bytes, neither secret whole", kept.len());
    assert!(!temporary(&file).exists());
}
