use super::*;
use crate::account::testing::SecretMemoryStore;
use crate::config::Paths;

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

    let default = Arc::new(Mutex::new(zbus::zvariant::OwnedObjectPath::try_from("/org/freedesktop/secrets/collection/login").unwrap()));
    let wallet = bus.builder().name(SECRET_SERVICE).unwrap().serve_at(SECRET_SERVICE_PATH, FakeSecretService { default }).unwrap().build().await.unwrap();

    tokio::time::timeout(std::time::Duration::from_secs(10), waiting).await.expect("the wait ends").unwrap();
    assert_eq!(secret_service_missing(&daemon).await, None);
    drop(wallet);
}

/// A Secret Service on a test bus that answers its alias `default` with `default`, `/` while
/// it has no default collection, and has no item.
struct FakeSecretService {
    default: Arc<Mutex<zbus::zvariant::OwnedObjectPath>>,
}

#[zbus::interface(name = "org.freedesktop.Secret.Service")]
impl FakeSecretService {
    fn read_alias(&self, _name: &str) -> zbus::zvariant::OwnedObjectPath {
        self.default.lock().unwrap().clone()
    }

    fn search_items(&self, _attributes: HashMap<String, String>) -> (Vec<zbus::zvariant::OwnedObjectPath>, Vec<zbus::zvariant::OwnedObjectPath>) {
        (Vec::new(), Vec::new())
    }

    #[zbus(signal)]
    async fn collection_created(emitter: &zbus::object_server::SignalEmitter<'_>, collection: zbus::zvariant::ObjectPath<'_>) -> zbus::Result<()>;
}

/// `docs/design/accounts.md` §9.1: a Secret Service whose name has an owner, while its alias
/// `default` is no collection (`/`), misses only that collection: a wait for the store ends at
/// once, and `exists` finds no secret, as in a collection that keeps none. The wait for the
/// collection ends once a collection made is the default one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_secret_service_with_no_default_collection_is_waited_for_until_it_has_one() {
    let bus = k1drive_dbus::testing::TestBus::start();
    let daemon = bus.connect().await;
    let default = Arc::new(Mutex::new(zbus::zvariant::OwnedObjectPath::try_from("/").unwrap()));
    let wallet = bus.builder().name(SECRET_SERVICE).unwrap().serve_at(SECRET_SERVICE_PATH, FakeSecretService { default: Arc::clone(&default) }).unwrap().build().await.unwrap();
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

    let login = zbus::zvariant::OwnedObjectPath::try_from("/org/freedesktop/secrets/collection/login").unwrap();
    *default.lock().unwrap() = login.clone();
    let made = wallet.object_server().interface::<_, FakeSecretService>(SECRET_SERVICE_PATH).await.unwrap();
    FakeSecretService::collection_created(made.signal_emitter(), login.as_ref()).await.unwrap();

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
