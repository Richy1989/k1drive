use super::*;
use crate::account::testing::SecretMemoryStore;
use crate::config::Paths;

mod fake_wallet;
mod gnome_keyring;
mod kwallet;

use super::kwallet::{default_wallet, DefaultWallet};
use fake_wallet::{FakeKWallet, FakeWallet};

/// Waits until the Secret Service's name has an owner, or has none.
async fn wait_for_owner(bus: &zbus::fdo::DBusProxy<'_>, owned: bool) {
    for _ in 0..200 {
        if bus.name_has_owner(SECRET_SERVICE.try_into().unwrap()).await.unwrap() == owned {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("in 10 s, the Secret Service did not {}", if owned { "come up" } else { "go" });
}

/// What `store` answers when `operation` is asked of it for `slot`, as `{:?}` writes it.
async fn answer_of(store: &SecretServiceStore, slot: &SecretId, operation: &str) -> String {
    let said = async {
        match operation {
            "missing" => format!("{:?}", store.missing().await),
            "wait_for" => format!("{:?}", store.wait_for(Missing::DefaultCollection).await),
            "answers" => format!("{:?}", store.answers().await),
            "exists" => format!("{:?}", store.exists(slot).await),
            "load" => format!("{:?}", store.load(slot).await),
            "store" => format!("{:?}", store.store(slot, "K1Drive test", "RT-2").await),
            "delete" => format!("{:?}", store.delete(slot).await),
            "delete_while_open" => format!("{:?}", store.delete_while_open(slot).await),
            _ => panic!("the store has no operation {operation}"),
        }
    };
    tokio::time::timeout(std::time::Duration::from_secs(10), said).await.unwrap_or_else(|_| "no answer in 10 s".to_owned())
}

/// A configuration with one account, its two stores in memory, and the account's secrets.
fn one_account(dir: &std::path::Path) -> (Arc<ConfigStore>, Arc<SecretMemoryStore>, Arc<SecretMemoryStore>, AccountSecrets) {
    let config = Arc::new(ConfigStore::open(&Paths::in_dir(dir)));
    let id = config.add_account("Personal").unwrap().id;
    let (service, files) = (Arc::new(SecretMemoryStore::default()), Arc::new(SecretMemoryStore::default()));
    let stores = SecretStores { secret_service: Arc::clone(&service) as Arc<dyn SecretStore>, files: Arc::clone(&files) as Arc<dyn SecretStore> };
    let secrets = AccountSecrets::new(stores, Arc::clone(&config), &id);
    (config, service, files, secrets)
}

/// `docs/design/accounts.md` §4.4: the token is in the store `config.toml` names at each call,
/// the Secret Service until it says files; labelled with the email once it is known.
#[tokio::test]
async fn the_token_is_in_the_store_the_configuration_names() {
    let dir = tempfile::tempdir().unwrap();
    let (config, service, files, secrets) = one_account(dir.path());
    let id = config.snapshot().accounts[0].id.clone();
    let own = SecretId::AccountToken(id);

    secrets.store("RT-1").await.unwrap();
    assert_eq!((service.current(&own).as_deref(), files.count()), (Some("RT-1"), 0));
    assert_eq!(service.label(&own).as_deref(), Some(UNNAMED_LABEL));

    config.set_secret_store(SecretStoreKind::Files).unwrap();
    assert!(!secrets.exists().await.unwrap(), "the other store holds nothing of it");
    secrets.describe("ann@outlook.com");
    secrets.store("RT-2").await.unwrap();
    assert_eq!(secrets.load().await.unwrap().as_deref(), Some("RT-2"));
    assert_eq!(files.label(&own).as_deref(), Some("K1Drive: ann@outlook.com"));
    secrets.delete().await.unwrap();
    assert_eq!((files.current(&own), service.current(&own).as_deref()), (None, Some("RT-1")), "only the store named");
}

/// Whatever `config.toml` says, a password is stored in no file and read from none.
#[tokio::test]
async fn a_password_is_stored_in_no_file() {
    let dir = tempfile::tempdir().unwrap();
    let (config, service, files, secrets) = one_account(dir.path());
    let own = SecretId::AccountToken(config.snapshot().accounts[0].id.clone());
    config.update(|config| { config.accounts[0].service = crate::cloud_service::CloudService::Nextcloud; Ok::<_, crate::config::ConfigError>(()) }).unwrap();
    secrets.store("password").await.unwrap();
    assert_eq!(service.current(&own).as_deref(), Some("password"));
    config.set_secret_store(SecretStoreKind::Files).unwrap();
    assert!(matches!(secrets.store("password").await, Err(SecretError::Other(why)) if !why.contains("\"password\"")));
    assert_eq!(files.count(), 0);
    files.store(&own, "label", "left there").await.unwrap();
    assert!(secrets.load().await.is_err() && secrets.exists().await.is_err());
    secrets.delete().await.unwrap();
    assert_eq!(files.count(), 0);
}

/// `server` changed by hand in `config.toml` sends the password of one server to no other.
#[tokio::test]
async fn a_password_is_given_to_the_server_it_was_made_at_alone() {
    let dir = tempfile::tempdir().unwrap();
    let (config, service, files, _) = one_account(dir.path());
    let id = config.snapshot().accounts[0].id.clone();
    let own = SecretId::AccountToken(id.clone());
    let at = |server: &str| {
        config
            .update(|config| {
                config.accounts[0].service = crate::cloud_service::CloudService::Nextcloud;
                config.accounts[0].server = server.to_owned();
                Ok::<_, crate::config::ConfigError>(())
            })
            .unwrap();
        let stores = SecretStores { secret_service: Arc::clone(&service) as Arc<dyn SecretStore>, files: Arc::clone(&files) as Arc<dyn SecretStore> };
        AccountSecrets::new(stores, Arc::clone(&config), &id)
    };
    at("https://one.example/").store("ann:password").await.unwrap();
    assert_eq!(at("https://one.example").load().await.unwrap().as_deref(), Some("ann:password"), "the same address, written otherwise");
    for other in ["https://two.example/", "https://one.example/cloud", "https://one.example:8443/", ""] {
        assert_eq!(at(other).load().await.unwrap(), None, "{other}");
    }
    assert_eq!(at("https://one.example/").load().await.unwrap().as_deref(), Some("ann:password"), "it stays for its own");

    // One kept before the server was kept with it is the server's it is first read for.
    service.store(&own, "label", "ann:older").await.unwrap();
    assert_eq!(at("https://one.example/").load().await.unwrap().as_deref(), Some("ann:older"));
    assert_eq!(at("https://two.example/").load().await.unwrap(), None);
}

/// A password is given to an account that signs in with one alone: one whose service became
/// another in `config.toml`, the server line kept, gets none, and a password kept before the
/// server was kept with it is not given while which server it is for cannot be kept.
#[tokio::test]
async fn a_password_is_given_to_no_other_service_and_none_unbound() {
    use crate::cloud_service::CloudService;
    let dir = tempfile::tempdir().unwrap();
    let (config, service, files, _) = one_account(dir.path());
    let id = config.snapshot().accounts[0].id.clone();
    let of = |kind: CloudService, stores: SecretStores| {
        config
            .update(|config| {
                config.accounts[0].service = kind;
                config.accounts[0].server = "https://one.example/".to_owned();
                Ok::<_, crate::config::ConfigError>(())
            })
            .unwrap();
        AccountSecrets::new(stores, Arc::clone(&config), &id)
    };
    let stores = || SecretStores { secret_service: Arc::clone(&service) as Arc<dyn SecretStore>, files: Arc::clone(&files) as Arc<dyn SecretStore> };
    of(CloudService::Nextcloud, stores()).store("ann:password").await.unwrap();
    for other in [CloudService::OneDrive, CloudService::GoogleDrive] {
        assert_eq!(of(other, stores()).load().await.unwrap(), None, "{other:?}");
    }
    assert_eq!(of(CloudService::Nextcloud, stores()).load().await.unwrap().as_deref(), Some("ann:password"));

    // An older one, in a store that keeps nothing new.
    service.store(&SecretId::AccountToken(id.clone()), "label", "ann:older").await.unwrap();
    let read_only = Arc::new(ReadOnly(Arc::clone(&service)));
    let unbindable = SecretStores { secret_service: read_only as Arc<dyn SecretStore>, files: Arc::clone(&files) as Arc<dyn SecretStore> };
    assert_eq!(of(CloudService::Nextcloud, unbindable).load().await.unwrap(), None);
    assert_eq!(service.current(&SecretId::AccountToken(id.clone())).as_deref(), Some("ann:older"));
}

/// A store that reads and keeps nothing new.
struct ReadOnly(Arc<SecretMemoryStore>);

#[async_trait]
impl SecretStore for ReadOnly {
    async fn exists(&self, slot: &SecretId) -> Result<bool, SecretError> {
        self.0.exists(slot).await
    }
    async fn load(&self, slot: &SecretId) -> Result<Option<String>, SecretError> {
        self.0.load(slot).await
    }
    async fn store(&self, _: &SecretId, _: &str, _: &str) -> Result<(), SecretError> {
        Err(SecretError::Other("read only".into()))
    }
    async fn delete(&self, _: &SecretId) -> Result<(), SecretError> {
        Err(SecretError::Other("read only".into()))
    }
    async fn delete_while_open(&self, _: &SecretId) -> Result<(), SecretError> {
        Err(SecretError::Other("read only".into()))
    }
}

/// `docs/design/accounts.md` §9.1: a Secret Service whose name nobody owns, and that the bus
/// cannot start, is missing; the wait for it ends when a program takes the name, and not before.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_secret_service_is_waited_for_until_its_name_has_an_owner() {
    let bus = k1drive_dbus::testing::TestBus::start();
    let daemon = bus.connect().await;
    assert_eq!(secret_service_missing(&daemon).await, Some(Missing::Store), "no owner, and nothing the bus can start");
    let waiting = tokio::spawn({
        let daemon = daemon.clone();
        async move { wait_for_secret_service(&daemon, Missing::Store).await }
    });
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert!(!waiting.is_finished(), "nobody owns the name yet");

    let wallet = FakeWallet::on(&bus).await;
    wallet.make_default_collection().await;

    tokio::time::timeout(std::time::Duration::from_secs(10), waiting).await.expect("the wait ends").unwrap();
    assert_eq!(secret_service_missing(&daemon).await, None);
    drop(wallet);
}

/// `docs/design/accounts.md` §9.1: a Secret Service whose name has an owner, while its alias
/// `default` is no collection (`/`), misses only that collection: a wait for the store ends at
/// once, and `exists` finds no secret, as in a collection that keeps none. The wait for the
/// collection ends once a collection made is the default one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_secret_service_with_no_default_collection_is_waited_for_until_it_has_one() {
    let bus = k1drive_dbus::testing::TestBus::start();
    let daemon = bus.connect().await;
    let wallet = FakeWallet::on(&bus).await;
    let token = HashMap::from([("application", "k1drive".to_owned())]);
    assert_eq!(secret_service_missing(&daemon).await, Some(Missing::DefaultCollection), "an owner, and no default collection");
    assert!(!default_collection_has(&daemon, &token).await.unwrap(), "no collection keeps no secret");
    let store = std::time::Duration::from_secs(10);
    tokio::time::timeout(store, wait_for_secret_service(&daemon, Missing::Store)).await.expect("the store is there");
    let waiting = tokio::spawn({
        let daemon = daemon.clone();
        async move { wait_for_secret_service(&daemon, Missing::DefaultCollection).await }
    });
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert!(!waiting.is_finished(), "no default collection yet");

    wallet.make_default_collection().await;

    tokio::time::timeout(std::time::Duration::from_secs(10), waiting).await.expect("the wait ends").unwrap();
    assert_eq!(secret_service_missing(&daemon).await, None);
    assert!(!default_collection_has(&daemon, &token).await.unwrap(), "no item");
}

/// `docs/design/accounts.md` §9.1: a Secret Service the bus can start, as GNOME Keyring, misses
/// nothing though nobody owns its name, and asking so starts nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_secret_service_the_bus_can_start_is_there_and_the_check_starts_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let started = dir.path().join("started");
    let service = format!("[D-BUS Service]\nName={SECRET_SERVICE}\nExec=/usr/bin/touch {}\n", started.display());
    std::fs::write(dir.path().join("org.freedesktop.secrets.service"), service).unwrap();
    let bus = k1drive_dbus::testing::TestBus::start_with_services(dir.path());
    let daemon = bus.connect().await;

    assert_eq!(secret_service_missing(&daemon).await, None);
    tokio::time::timeout(std::time::Duration::from_secs(5), wait_for_secret_service(&daemon, Missing::DefaultCollection)).await.expect("no wait");
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert!(!started.exists(), "nothing started");
}

/// `docs/design/accounts.md` §9: whatever is asked of the Secret Service, the first call it gets is
/// the read of its `Collections`, with no other until that is answered, all on the store's one
/// connection; every session it is asked for is plain, and none is left open.
/// This service asks before it unlocks, so the prompt is gone through on that connection too.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_operation_opens_with_the_read_of_collections_on_one_connection() {
    let bus = k1drive_dbus::testing::TestBus::start();
    let mut wallet = FakeWallet::on(&bus).await;
    let daemon = bus.connect().await;
    let store = SecretServiceStore::for_tests_on(daemon.clone());
    let slot = SecretId::AccountToken(AccountId::new("0123456789ab"));

    assert_eq!(wallet.run_checked(&daemon, store.missing()).await, Some(Missing::DefaultCollection));
    assert!(!wallet.run_checked(&daemon, store.exists(&slot)).await.unwrap(), "no collection yet");
    wallet.run_checked(&daemon, store.store(&slot, "K1Drive test", "RT-1")).await.unwrap();
    assert_eq!(wallet.run_checked(&daemon, store.missing()).await, None, "the first secret made the collection");
    wallet.run_checked(&daemon, store.answers()).await.unwrap();
    wallet.run_checked(&daemon, store.wait_for(Missing::DefaultCollection)).await;

    wallet.lock();
    assert!(wallet.run_checked(&daemon, store.exists(&slot)).await.unwrap(), "found while locked");
    assert!(matches!(wallet.run_checked(&daemon, store.delete_while_open(&slot)).await, Err(SecretError::Locked)));
    assert_eq!(wallet.run_checked(&daemon, store.load(&slot)).await.unwrap().as_deref(), Some("RT-1"), "unlocked by its prompt");

    wallet.run_checked(&daemon, store.store(&slot, "K1Drive test", "RT-2")).await.unwrap();
    assert_eq!(wallet.run_checked(&daemon, store.load(&slot)).await.unwrap().as_deref(), Some("RT-2"));
    wallet.run_checked(&daemon, store.delete(&slot)).await.unwrap();
    assert_eq!(wallet.run_checked(&daemon, store.load(&slot)).await.unwrap(), None);
    wallet.run_checked(&daemon, store.store(&slot, "K1Drive test", "RT-3")).await.unwrap();
    wallet.run_checked(&daemon, store.delete_while_open(&slot)).await.unwrap();
    assert!(!wallet.run_checked(&daemon, store.exists(&slot)).await.unwrap());
}

/// A wallet on a bus of its own, which keeps `RT-1` in `slot` and reads as locked, and a store
/// that asks it.
async fn a_locked_wallet_with_a_token(slot: &SecretId) -> (k1drive_dbus::testing::TestBus, FakeWallet, SecretServiceStore) {
    let bus = k1drive_dbus::testing::TestBus::start();
    let wallet = FakeWallet::on(&bus).await;
    let store = SecretServiceStore::for_tests_on(bus.connect().await);
    store.store(slot, "K1Drive test", "RT-1").await.unwrap();
    wallet.lock();
    (bus, wallet, store)
}

/// `docs/design/accounts.md` §9: a wallet that reads as locked, and is open by KWallet's own
/// word, is unlocked by its prompt and the secret deleted, whichever program KWallet is.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_wallet_that_kwallet_says_is_open_is_unlocked_for_a_delete_that_asks_nothing() {
    let slot = SecretId::AccountToken(AccountId::new("0123456789ab"));
    for (name, object) in
        [("org.kde.ksecretd", "/ksecretd"), ("org.kde.kwalletd6", "/modules/kwalletd6"), ("org.kde.kwalletd5", "/modules/kwalletd5")]
    {
        let (_bus, wallet, store) = a_locked_wallet_with_a_token(&slot).await;
        wallet.be_kwallet(name, object, FakeKWallet { open: Some(true) }).await;

        assert_eq!(default_wallet(&store.session_bus().await.unwrap()).await, DefaultWallet::Open, "{name}");
        store.delete_while_open(&slot).await.unwrap();
        assert_eq!(wallet.prompts(), ["Prompt"], "{name}");
        assert!(!store.exists(&slot).await.unwrap(), "{name}");
    }
}

/// `docs/design/accounts.md` §9: with any other word of KWallet's the delete is refused, the
/// secret stays, and no prompt is so much as asked for.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_locked_wallet_that_kwallet_does_not_say_is_open_is_left_alone() {
    let slot = SecretId::AccountToken(AccountId::new("0123456789ab"));
    for (kwallet, expected) in [
        (Some(FakeKWallet { open: Some(false) }), DefaultWallet::Closed),
        (Some(FakeKWallet { open: None }), DefaultWallet::Unknown),
        (None, DefaultWallet::NotKWallets),
    ] {
        let (bus, wallet, store) = a_locked_wallet_with_a_token(&slot).await;
        // With no KWallet of its own, one that serves no secrets runs beside it.
        let beside = bus.connect().await;
        match kwallet {
            Some(kwallet) => wallet.be_kwallet("org.kde.ksecretd", "/ksecretd", kwallet).await,
            None => FakeKWallet { open: Some(true) }.serve_on(&beside, "org.kde.kwalletd6", "/modules/kwalletd6").await,
        }

        assert_eq!(default_wallet(&store.session_bus().await.unwrap()).await, expected);
        assert!(matches!(store.delete_while_open(&slot).await, Err(SecretError::Locked)), "{expected:?}");
        assert!(wallet.prompts().is_empty(), "{expected:?}");
        assert!(store.exists(&slot).await.unwrap(), "{expected:?}");
    }
}

/// `docs/design/accounts.md` §9: whoever KWallet asks whether to allow the access to the open
/// wallet, and says no, keeps the secret.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_open_wallet_that_refuses_the_access_keeps_the_secret() {
    let slot = SecretId::AccountToken(AccountId::new("0123456789ab"));
    let (_bus, wallet, store) = a_locked_wallet_with_a_token(&slot).await;
    wallet.be_kwallet("org.kde.ksecretd", "/ksecretd", FakeKWallet { open: Some(true) }).await;
    wallet.refuse();

    assert!(matches!(store.delete_while_open(&slot).await, Err(SecretError::Locked)));
    assert_eq!(wallet.prompts(), ["Prompt", "Dismiss"]);
    assert!(store.exists(&slot).await.unwrap());
}

/// Uses the real Secret Service (KWallet) with an `application` of the tests' own.
/// Run explicitly: `cargo test -p k1drived secret_service_round_trip -- --ignored`
#[tokio::test]
#[ignore]
async fn secret_service_round_trip() {
    let store = SecretServiceStore::for_tests();
    let slot = SecretId::AccountToken(AccountId::new("0123456789ab"));
    store.store(&slot, "K1Drive test", "test-value").await.unwrap();
    assert!(store.exists(&slot).await.unwrap());
    assert_eq!(store.load(&slot).await.unwrap().as_deref(), Some("test-value"));
    store.delete(&slot).await.unwrap();
    assert!(!store.exists(&slot).await.unwrap());
}
