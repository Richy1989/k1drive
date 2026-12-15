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
    assert_eq!(files.label(&own).as_deref(), Some("KOneDrive: ann@outlook.com"));
    secrets.delete().await.unwrap();
    assert_eq!((files.current(&own), service.current(&own).as_deref()), (None, Some("RT-1")), "only the store named");
}

/// Uses the real Secret Service (KWallet) with an `application` of the tests' own.
/// Run explicitly: `cargo test -p konedrived secret_service_round_trip -- --ignored`
#[tokio::test]
#[ignore]
async fn secret_service_round_trip() {
    let store = SecretServiceStore::for_tests();
    let slot = SecretId::AccountToken(AccountId::new("0123456789ab"));
    store.store(&slot, "KOneDrive test", "test-value").await.unwrap();
    assert!(store.exists(&slot).await.unwrap());
    assert_eq!(store.load(&slot).await.unwrap().as_deref(), Some("test-value"));
    store.delete(&slot).await.unwrap();
    assert!(!store.exists(&slot).await.unwrap());
}
