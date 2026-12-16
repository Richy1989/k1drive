use std::path::Path;

use konedrive_proxy::proxy_setting::{ProxyAddress, ProxyLogin, ProxyServer, ProxySetting};

use super::*;
use crate::cloud_service::CloudService;

const CLIENT: &str = "0f8fad5b-d9cb-469f-a165-70867728950e";

fn open(paths: &Paths) -> ConfigStore {
    ConfigStore::open(paths)
}

fn id(text: &str) -> AccountId {
    AccountId::new(text)
}

fn drive(text: &str) -> DriveId {
    DriveId::new(text).unwrap()
}

fn account(id: &str, label: &str) -> AccountConfig {
    AccountConfig::new(AccountId::new(id), label)
}

/// Whether `TokenExport.ReadWrite` may hand a token out for the account's drive, as the file
/// says now.
fn export_allowed(store: &ConfigStore, id: &AccountId) -> bool {
    store.current().is_some_and(|config| {
        config.account(id).and_then(|account| account.drive_id.as_ref()).is_some_and(|drive| config.read_write_export_allowed(drive))
    })
}

#[test]
fn in_dir_places_every_file_in_the_directory() {
    let paths = Paths::in_dir(Path::new("/tmp/x"));
    assert_eq!(paths.config_file, Path::new("/tmp/x/config.toml"));
    assert_eq!(paths.thumbnails, Path::new("/tmp/x/thumbnails"));
}

/// Each account's state in its own directory; and an id that
/// is not an account id names no path at all.
#[test]
fn each_account_has_its_own_files() {
    let paths = Paths::in_dir(Path::new("/tmp/x"));
    assert_eq!(
        paths.account(&id("3f9a1c0e5b7d")),
        Some(AccountPaths {
            dir: "/tmp/x/accounts/3f9a1c0e5b7d".into(),
            account_cache: "/tmp/x/accounts/3f9a1c0e5b7d/account.json".into(),
            tree_db: "/tmp/x/accounts/3f9a1c0e5b7d/fuse.sqlite".into(),
            folder_record: "/tmp/x/accounts/3f9a1c0e5b7d/folder.toml".into(),
        })
    );
    for bad in ["", "..", "../../etc/xx", "3F9A1C0E5B7D", "3f9a1c0e5b7", "my-account"] {
        assert_eq!(paths.account(&id(bad)), None, "{bad:?}");
    }
}

/// The rule of a label is `konedrive_dbus::account_label`'s: here, what the daemon says of each
/// problem, and the label another account has.
#[test]
fn labels_follow_the_rules() {
    let config = Config { accounts: vec![account("3f9a1c0e5b7d", "Personal")], ..Config::default() };
    assert_eq!(check_label("  Family ", &config, None), Ok("Family".into()));
    for (label, refusal) in [
        ("   ", "the label is empty"),
        (&"x".repeat(41), "the label is 41 characters long; at most 40 are allowed"),
        ("Home/Work", "a label may not contain '/'"),
        ("tab\there", "a label may not contain '\\t'"),
        ("8C21D07A44E1", "a label may not be 12 hexadecimal digits, which is what an account id looks like"),
        ("PERSONAL", "the label \"Personal\" is already used"),
    ] {
        assert_eq!(check_label(label, &config, None), Err(refusal.to_owned()), "{label:?}");
    }
    assert_eq!(
        check_label("PERSONAL", &config, Some(&id("3f9a1c0e5b7d"))),
        Ok("PERSONAL".into()),
        "an account may change the case of its own label"
    );
}

/// The label of an account a sign-in added: its email, the next free `<email> N` when
/// another account has it, and `Personal` when there is no email or it cannot be a label.
#[test]
fn a_signed_in_account_is_labelled_by_its_email() {
    let me = id("aaaaaaaaaaaa");
    let mut config = Config { accounts: vec![account("aaaaaaaaaaaa", "aaaaaaaaaaaa")], ..Config::default() };
    assert_eq!(signed_in_label(&config, &me, Some("ann@live.com")), "ann@live.com");
    config.accounts.push(account("bbbbbbbbbbbb", "Ann@Live.com"));
    assert_eq!(signed_in_label(&config, &me, Some("ann@live.com")), "ann@live.com 2");
    config.accounts.push(account("cccccccccccc", "ann@live.com 2"));
    assert_eq!(signed_in_label(&config, &me, Some("ann@live.com")), "ann@live.com 3");
    for no_label in [None, Some(""), Some("  "), Some(&*format!("{}@live.com", "x".repeat(40))), Some("a/b@live.com")] {
        assert_eq!(signed_in_label(&config, &me, no_label), "Personal", "{no_label:?}");
    }
    config.accounts.push(account("dddddddddddd", "personal"));
    assert_eq!(signed_in_label(&config, &me, None), "Personal 2");
}

/// `[transfers] max`: 64 when missing, clamped into 1–256.
#[test]
fn the_transfer_ceiling_is_read_and_clamped() {
    let read = |text: &str| toml::from_str::<Config>(&format!("config_version = 2\n{text}")).unwrap().transfer_ceiling();
    assert_eq!(read(""), konedrive_cloud::transfer_pool::DEFAULT_CEILING);
    assert_eq!(read("[transfers]\nmax = 20"), 20);
    assert_eq!(read("[transfers]\nmax = 0"), 1);
    assert_eq!(read("[transfers]\nmax = 1000"), 256);
}

/// `[transfers] large`: 4 when missing, clamped into 1…`max`.
#[test]
fn the_large_file_limit_is_read_and_clamped() {
    let read = |text: &str| toml::from_str::<Config>(&format!("config_version = 2\n{text}")).unwrap().transfer_large();
    assert_eq!(read(""), 4);
    assert_eq!(read("[transfers]\nlarge = 2"), 2);
    assert_eq!(read("[transfers]\nlarge = 0"), 1);
    assert_eq!(read("[transfers]\nmax = 8\nlarge = 20"), 8);
    assert_eq!(read("[transfers]\nmax = 2"), 2, "the default never above the ceiling");
}

/// The hold's two settings are global keys, absent until set and read as
/// their defaults then (an unknown `on_battery` as `power-saver`); each setter writes its
/// own key at the top of the file and leaves the accounts alone.
#[tokio::test]
async fn the_hold_settings_are_global_keys() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::in_dir(dir.path());
    let store = open(&paths);
    let id = store.add_account("Personal").unwrap().id;
    let config = store.snapshot();
    assert_eq!((config.pause_on_metered, config.on_battery.clone()), (None, None));
    assert_eq!((config.pauses_on_metered(), config.on_battery()), (true, OnBattery::PowerSaver));

    store.set_pause_on_metered(false).unwrap();
    store.set_on_battery(OnBattery::Pause).unwrap();
    let text = std::fs::read_to_string(&paths.config_file).unwrap();
    let top = text.split("[[accounts]]").next().unwrap();
    assert!(top.contains("pause_on_metered = false") && top.contains("on_battery = \"pause\""), "{text}");
    let on_disk: Config = toml::from_str(&text).unwrap();
    assert_eq!((on_disk.pauses_on_metered(), on_disk.on_battery()), (false, OnBattery::Pause));
    let account = on_disk.account(&id).unwrap();
    assert_eq!((account.old_pause_on_metered, account.old_on_battery.clone()), (None, None));

    std::fs::write(&paths.config_file, text.replace("\"pause\"", "\"whenever\"")).unwrap();
    assert_eq!(store.current().unwrap().on_battery(), OnBattery::PowerSaver, "an unknown value falls back");
}

/// The proxy is three global keys, absent until set: `proxy`, read as the system's settings
/// when absent or unreadable, and `proxy_address` and `proxy_user_name`, kept when `proxy`
/// becomes `system`; `none` keeps the address alone. The password is never written.
#[tokio::test]
async fn the_proxy_is_a_choice_and_an_address_kept() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::in_dir(dir.path());
    let store = open(&paths);
    store.add_account("Personal").unwrap();
    let config = store.snapshot();
    assert_eq!((config.proxy.clone(), config.proxy_address.clone(), config.proxy_user_name.clone()), (None, None, None));
    assert_eq!((config.proxy(), config.kept_manual_proxy()), (ProxySetting::System, None));

    let address = ProxyAddress::parse("socks5://proxy.example:1080").unwrap();
    let server = ProxyServer { address: address.clone(), login: Some(ProxyLogin::new("ann", "secret")) };
    store.set_proxy(&ProxySetting::Manual(server.clone())).unwrap();
    store.set_proxy(&ProxySetting::System).unwrap();
    let text = std::fs::read_to_string(&paths.config_file).unwrap();
    let top = text.split("[[accounts]]").next().unwrap();
    assert!(
        top.contains("proxy = \"system\"") && top.contains("proxy_address = \"socks5://proxy.example:1080\"") && top.contains("proxy_user_name = \"ann\""),
        "{text}"
    );
    assert!(!text.contains("secret"), "{text}");
    let kept = ProxyServer { address: address.clone(), login: Some(ProxyLogin::new("ann", "")) };
    let on_disk: Config = toml::from_str(&text).unwrap();
    assert_eq!((on_disk.proxy(), on_disk.kept_manual_proxy()), (ProxySetting::System, Some(kept.clone())));

    let manual = text.replace("proxy = \"system\"", "proxy = \"manual\"");
    std::fs::write(&paths.config_file, &manual).unwrap();
    assert_eq!(store.current().unwrap().proxy(), ProxySetting::Manual(kept));
    for unreadable in [manual.replace("socks5://proxy.example:1080", "socks4://proxy.example:1080"), text.replace("\"system\"", "\"direct\"")] {
        std::fs::write(&paths.config_file, unreadable).unwrap();
        assert_eq!(store.current().unwrap().proxy(), ProxySetting::System, "an unreadable value falls back");
    }

    // `none` drops the user name and keeps the address; so does a manual proxy given without
    // a login.
    for forgets in [ProxySetting::NoProxy, ProxySetting::Manual(address.clone().into())] {
        store.set_proxy(&ProxySetting::Manual(server.clone())).unwrap();
        store.set_proxy(&forgets).unwrap();
        let config = store.snapshot();
        assert_eq!((config.proxy_address.as_deref(), config.proxy_user_name), (Some("socks5://proxy.example:1080"), None), "{forgets:?}");
    }
}

/// `docs/design/accounts.md` §4.2: a hand-edited file whose accounts collide loads every account, holds each
/// later one that collides, and is not rewritten. A drive id collides only within a service; a
/// Google Drive account with a tenant or another client ID than Google's is held.
#[tokio::test]
async fn colliding_accounts_are_held_and_the_file_is_not_rewritten() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::in_dir(dir.path());
    let text = r#"config_version = 2
client_id = ""

[[accounts]]
id = "3f9a1c0e5b7d"
label = "Personal"
drive_id = "D1"
[accounts.root]
path = "/home/ann/OneDrive"
id = "R1"

[[accounts]]
id = "3f9a1c0e5b7d"
label = "Same id"

[[accounts]]
id = "000000000002"
label = "personal"

[[accounts]]
id = "000000000003"
label = "Same drive"
drive_id = "D1"

[[accounts]]
id = "000000000004"
label = "Same root id"
[accounts.root]
path = "/home/ann/Elsewhere"
id = "R1"

[[accounts]]
id = "000000000005"
label = "Inside"
[accounts.root]
path = "/home/ann/OneDrive/Family"
id = "R5"

[[accounts]]
id = "my-account"
label = "Not an id"

[[accounts]]
id = "000000000007"
label = "Fine"
drive_id = "D7"
[accounts.root]
path = "/home/ann/OneDrive-Fine"
id = "R7"

[[accounts]]
id = "000000000008"
label = "Google, same drive id as Fine"
service = "google-drive"
drive_id = "D7"
client_id = "1-a.apps.googleusercontent.com"

[[accounts]]
id = "000000000009"
label = "Google with a tenant"
service = "google-drive"
client_id = "1-a.apps.googleusercontent.com"
tenant = "contoso.com"

[[accounts]]
id = "00000000000a"
label = "Google with Microsoft's client ID"
service = "google-drive"
client_id = "0f8fad5b-d9cb-469f-a165-70867728950e"
"#;
    std::fs::write(&paths.config_file, text).unwrap();
    let store = open(&paths);
    let config = store.snapshot();
    assert_eq!(config.accounts.len(), 11, "every account is loaded");
    let holds = config.holds();
    let google = Some("OAuth client of Google's");
    let expected = [None, Some("id is also"), Some("label"), Some("same Microsoft account"), Some("root id"), Some("inside"), Some("not 12"), None, None, google, google];
    for ((account, held), expected) in config.accounts.iter().zip(&holds).zip(expected) {
        match (held, expected) {
            (None, None) => {}
            (Some(why), Some(words)) => assert!(why.to_string().contains(words), "{}: {why}", account.label),
            _ => panic!("{}: held {held:?}, expected {expected:?}", account.label),
        }
    }
    assert_eq!(
        holds[6].as_ref().map(ToString::to_string).as_deref(),
        Some("its id \"my-account\" is not 12 lowercase hexadecimal characters"),
        "the sentence Accounts.LastError says, with the id as plain quoted text"
    );
    assert_eq!(std::fs::read_to_string(&paths.config_file).unwrap(), text);
    assert_eq!(store.last_error(), "");
}

/// Both modes load as written; one this version does not know loads as read-only, and the
/// next write says so.
#[tokio::test]
async fn an_unknown_mode_loads_as_read_only() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::in_dir(dir.path());
    std::fs::write(
        &paths.config_file,
        "config_version = 2\n\
         [[accounts]]\nid = \"3f9a1c0e5b7d\"\nlabel = \"Personal\"\nmode = \"read-write-all\"\n\
         [[accounts]]\nid = \"8c21d07a44e1\"\nlabel = \"Test\"\nmode = \"read-write\"\n",
    )
    .unwrap();
    let store = open(&paths);
    let loaded = store.account(&id("3f9a1c0e5b7d")).unwrap();
    assert_eq!(loaded.mode, Mode::ReadOnly);
    assert_eq!(store.account(&id("8c21d07a44e1")).unwrap().mode, Mode::ReadWrite);
    store.set_label(&id("3f9a1c0e5b7d"), "Home").unwrap();
    let text = std::fs::read_to_string(&paths.config_file).unwrap();
    assert!(text.contains("mode = \"read-only\""), "{text}");
    assert!(text.contains("mode = \"read-write\""), "{text}");
    assert_eq!(Mode::parse("rw"), None);
}

/// `write_test_drive_ids` is still read, and decides one thing: which drives the read-write
/// token export is handed out for. Empty, as it is by default, it refuses that export for
/// every drive and nothing else: what the file says of an account's writes — its mode and
/// its recorded drive — is the same with the list empty, and with the drive on it. An
/// account never signed in (no drive) is exported for by no list, whatever a hand wrote
/// into it.
#[tokio::test]
async fn the_list_refuses_the_read_write_token_export_and_nothing_else() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(&Paths::in_dir(dir.path()));
    let real = store.add_account("Personal").unwrap().id;
    let test = store.add_account("Test").unwrap().id;
    let fresh = store.add_account("New").unwrap().id;
    store.record_drive(&real, &drive("A1B2C3")).unwrap();
    store.record_drive(&test, &drive("7E57AB")).unwrap();
    store
        .update(|c| {
            c.account_mut(&real).unwrap().mode = Mode::ReadWrite;
            c.account_mut(&fresh).unwrap().mode = Mode::ReadWrite;
            Ok::<_, ConfigError>(())
        })
        .unwrap();
    assert!(store.snapshot().write_test_drive_ids.is_empty(), "empty by default");
    for id in [&real, &test, &fresh] {
        assert!(!export_allowed(&store, id), "{id}: no token is exported while the list is empty");
    }
    // The mode is the user's choice, whatever the list says: an unlisted drive may be written to.
    let standing = |id: &AccountId| store.write_standing(id);
    assert_eq!(standing(&real), Some(WriteStanding { mode: Mode::ReadWrite, recorded_drive: Some(drive("A1B2C3")), service: CloudService::OneDrive }));
    assert!(standing(&real).unwrap().allows_writes());
    assert_eq!(standing(&test), Some(WriteStanding { mode: Mode::ReadOnly, recorded_drive: Some(drive("7E57AB")), service: CloudService::OneDrive }));
    assert!(!standing(&test).unwrap().allows_writes(), "read-only is read-only");
    assert_eq!(standing(&fresh), Some(WriteStanding { mode: Mode::ReadWrite, recorded_drive: None, service: CloudService::OneDrive }));
    assert!(!standing(&fresh).unwrap().allows_writes(), "an account with no recorded drive is read-only");
    assert_eq!(standing(&id("000000000000")), None, "no such account");

    // A hand edit of the list counts at once, for the export alone.
    let empty = std::fs::read_to_string(store.file()).unwrap();
    let listed = format!("write_test_drive_ids = [\"7E57AB\", \"\"]\n{empty}");
    std::fs::write(store.file(), &listed).unwrap();
    assert!(export_allowed(&store, &test));
    assert!(!export_allowed(&store, &real), "a drive not listed is not exported for");
    assert!(!export_allowed(&store, &fresh), "an empty entry lets no account without a drive through");
    assert!(standing(&real).unwrap().allows_writes() && !standing(&test).unwrap().allows_writes(), "the list changes no mode");
    // The empty entry names no drive: it is not kept, and is gone at the next write.
    store.set_label(&fresh, "Newer").unwrap();
    let written = std::fs::read_to_string(store.file()).unwrap();
    // Written as the drive id is made: a personal drive's letters in lower case.
    assert!(written.contains("write_test_drive_ids = [\"7e57ab\"]\n"), "{written}");
    assert!(export_allowed(&store, &test), "the listed drive stays");

    std::fs::write(store.file(), &empty).unwrap();
    assert!(!export_allowed(&store, &test), "the drive taken off the list by hand");
    std::fs::write(store.file(), "config_version = 2\nthis is not [toml\n").unwrap();
    assert_eq!(store.write_standing(&real), None, "an unreadable file fails closed");
    assert!(!export_allowed(&store, &test));
}

/// A list that is not a list makes the whole file unreadable: the store is poisoned, no
/// account loads, and nothing is writable.
#[tokio::test]
async fn a_malformed_write_list_lets_nothing_through() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::in_dir(dir.path());
    std::fs::write(
        &paths.config_file,
        "config_version = 2\nwrite_test_drive_ids = \"D1\"\n\n[[accounts]]\nid = \"3f9a1c0e5b7d\"\nlabel = \"Test\"\nmode = \"read-write\"\ndrive_id = \"D1\"\n",
    )
    .unwrap();
    let store = open(&paths);
    assert!(store.is_poisoned());
    assert!(store.snapshot().accounts.is_empty(), "no account loads");
    assert_eq!(store.write_standing(&id("3f9a1c0e5b7d")), None);
}

/// A drive is one account, however it comes to be recorded (§6.2): a
/// drive another account has is refused, one of the account's own is kept.
#[tokio::test]
async fn a_drive_another_account_has_is_not_recorded_again() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(&Paths::in_dir(dir.path()));
    let (a, b) = (store.add_account("A").unwrap().id, store.add_account("B").unwrap().id);
    assert_eq!(store.record_drive(&a, &drive("DA")).unwrap(), "DA");
    assert_eq!(store.record_drive(&b, &drive("DA")), Err(ConfigError::DriveTaken { label: "A".into(), service: CloudService::OneDrive }));
    assert_eq!(store.account(&b).unwrap().drive_id, None, "nothing recorded");
    assert_eq!(store.record_drive(&a, &drive("DB")).unwrap(), "DA", "the drive recorded first stays");
}

/// Every write goes through one lock, so writers from many threads each keep
/// their change; a fresh account gets its own valid id.
#[tokio::test]
async fn writers_never_save_over_each_other() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::in_dir(dir.path());
    let store = open(&paths);
    assert!(!paths.config_file.exists(), "a missing file is not written at load");
    std::thread::scope(|s| {
        for i in 0..8 {
            let store = &store;
            s.spawn(move || store.add_account(&format!("Account {i}")).unwrap());
        }
    });
    let on_disk: Config = toml::from_str(&std::fs::read_to_string(&paths.config_file).unwrap()).unwrap();
    assert_eq!(on_disk, store.snapshot());
    let mut ids: Vec<&AccountId> = on_disk.accounts.iter().map(|a| &a.id).collect();
    assert!(ids.iter().all(|id| id.is_valid()), "{ids:?}");
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), 8);
    assert!(on_disk.accounts.iter().all(|a| a.mode == Mode::ReadOnly));
    assert_eq!(store.add_account("account 0"), Err(ConfigError::InvalidLabel("the label \"Account 0\" is already used".into())));
}

/// Each write starts from the file as it is — a hand edit made meanwhile is kept — and
/// writes nothing when the change is refused, or when the file can no longer be read.
#[tokio::test]
async fn every_write_starts_from_the_file_and_never_overwrites_what_it_cannot_read() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::in_dir(dir.path());
    let store = open(&paths);
    let id = store.add_account("Personal").unwrap().id;

    let mut edited = store.snapshot();
    edited.account_mut(&id).unwrap().client_id = CLIENT.into();
    std::fs::write(&paths.config_file, toml::to_string(&edited).unwrap()).unwrap();
    assert_eq!(store.record_drive(&id, &drive("D1")), Ok(drive("D1")));
    assert_eq!(store.app_registration(&id).own_client_id(), CLIENT, "the hand edit is kept");
    assert_eq!(store.record_drive(&id, &drive("D2")), Ok(drive("D1")), "a drive, once recorded, stays");
    let root = RootConfig {
        path: "/home/ann/OneDrive".into(),
        id: "R1".into(),
        source: "onedrive".into(),
        baloo_excluded: false,
    };
    store.set_root(&id, Some(root.clone())).unwrap();
    let on_disk: Config = toml::from_str(&std::fs::read_to_string(&paths.config_file).unwrap()).unwrap();
    assert_eq!(on_disk.account(&id).map(|a| (a.drive_id.clone(), a.root.clone())), Some((Some(drive("D1")), Some(root))));

    let before = std::fs::read_to_string(&paths.config_file).unwrap();
    let refused: Result<(), ConfigError> = store.update(|config| {
        config.accounts.clear();
        Err(ConfigError::NoAccount(AccountId::new("x")))
    });
    assert!(refused.is_err());
    let nobody = AccountId::new("000000000000");
    assert_eq!(store.record_drive(&nobody, &drive("D9")), Err(ConfigError::NoAccount(nobody.clone())));
    assert_eq!(std::fs::read_to_string(&paths.config_file).unwrap(), before, "nothing written");

    std::fs::write(&paths.config_file, "config_version = 2\nthis is not [toml\n").unwrap();
    assert!(matches!(store.set_label(&id, "Work"), Err(ConfigError::Unreadable(_))));
    std::fs::write(&paths.config_file, "config_version = 3\n").unwrap();
    assert!(matches!(store.remove_account(&id), Err(ConfigError::Unreadable(_))));
    assert_eq!(std::fs::read_to_string(&paths.config_file).unwrap(), "config_version = 3\n");
}

/// `docs/design/accounts.md` §3.2, step 2: a file that cannot be read — or that a newer version wrote — loads no
/// account, is not written, and `LastError` names it.
#[tokio::test]
async fn an_unreadable_or_newer_file_poisons_the_store() {
    for text in [
        "sync_root = \"/home/u/OneDrive\"\nthis is not [toml\n",
        "pause_on_metered = 5\n",
        "config_version = 3\n[[accounts]]\nid = \"3f9a1c0e5b7d\"\nlabel = \"Personal\"\n",
    ] {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::in_dir(dir.path());
        std::fs::write(&paths.config_file, text).unwrap();
        let store = ConfigStore::open(&paths);
        assert!(store.is_poisoned(), "{text:?}");
        assert_eq!(store.snapshot(), Config::default());
        assert!(store.last_error().contains(&paths.config_file.display().to_string()), "{}", store.last_error());
        assert!(matches!(store.add_account("Personal"), Err(ConfigError::Unreadable(_))));
        assert_eq!(std::fs::read_to_string(&paths.config_file).unwrap(), text, "never written");
    }
}

/// The app registration an account signs in with: its own, else the top-level key not moved
/// yet, else konedrive's.
#[test]
fn an_account_signs_in_with_its_own_registration_else_the_key_not_moved_else_konedrives() {
    let mut config = Config { accounts: vec![account("3f9a1c0e5b7d", "Own"), account("8c21d07a44e1", "Other")], ..Config::default() };
    let (own, other) = (id("3f9a1c0e5b7d"), id("8c21d07a44e1"));
    config.account_mut(&own).unwrap().set_app_registration(&AppRegistration::Own { client_id: CLIENT.into(), tenant: Tenant::Named("consumers".into()) });
    assert_eq!(config.app_registration(&own), AppRegistration::Own { client_id: CLIENT.into(), tenant: Tenant::Named("consumers".into()) });
    assert_eq!(config.app_registration(&other), AppRegistration::KOneDrive);
    config.old_client_id = Some(String::new());
    assert_eq!(config.app_registration(&other), AppRegistration::KOneDrive, "the empty key is konedrive's");
    config.old_client_id = Some("11111111-2222-3333-4444-555555555555".into());
    assert_eq!(
        config.app_registration(&other),
        AppRegistration::Own { client_id: "11111111-2222-3333-4444-555555555555".into(), tenant: Tenant::Common }
    );
    assert_eq!(config.app_registration(&own).own_client_id(), CLIENT, "an account's own comes first");
}

/// Taking the key: none changes nothing; an empty one, or konedrive's own client ID, goes and
/// gives nothing; one with no account goes; one with accounts goes to every account without its own, with no tenant.
#[test]
fn the_old_client_id_is_taken_by_every_account_without_its_own() {
    const OLD: &str = "11111111-2222-3333-4444-555555555555";
    let fresh = || Config { accounts: vec![account("3f9a1c0e5b7d", "A"), account("8c21d07a44e1", "B")], ..Config::default() };
    let mut none = fresh();
    assert_eq!(none.take_old_client_id(), None);
    assert_eq!(none, fresh());

    let mut empty = Config { old_client_id: Some(String::new()), ..fresh() };
    assert_eq!(empty.take_old_client_id(), Some(String::new()));
    assert_eq!(empty, fresh());

    let mut konedrives = Config { old_client_id: Some(DEFAULT_CLIENT_ID.into()), ..fresh() };
    assert_eq!(konedrives.take_old_client_id(), Some(DEFAULT_CLIENT_ID.into()));
    assert_eq!(konedrives, fresh(), "konedrive's own client ID goes and gives nothing");

    let mut alone = Config { old_client_id: Some(OLD.into()), ..Config::default() };
    assert_eq!(alone.take_old_client_id(), Some(OLD.into()));
    assert_eq!(alone, Config::default());

    let mut both = Config { old_client_id: Some(OLD.into()), ..fresh() };
    both.account_mut(&id("3f9a1c0e5b7d")).unwrap().tenant = "organizations".into();
    both.account_mut(&id("8c21d07a44e1")).unwrap().set_app_registration(&AppRegistration::Own { client_id: CLIENT.into(), tenant: Tenant::Common });
    assert_eq!(both.take_old_client_id(), Some(OLD.into()));
    assert_eq!(both.old_client_id, None);
    let taken: Vec<(&str, &str)> = both.accounts.iter().map(|a| (a.client_id.as_str(), a.tenant.as_str())).collect();
    assert_eq!(taken, [(OLD, ""), (CLIENT, "")]);
}

/// An account entry holding konedrive's own client ID at `common` is on konedrive's
/// registration, and loses the key with its tenant at the next write; at another tenant it is
/// a registration of the user's choice and stays.
#[tokio::test]
async fn an_account_entry_with_konedrives_client_id_loses_it_at_the_next_write() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::in_dir(dir.path());
    let text = format!(
        "config_version = 2\n\n[[accounts]]\nid = \"3f9a1c0e5b7d\"\nlabel = \"A\"\nclient_id = \"{DEFAULT_CLIENT_ID}\"\ntenant = \"common\"\n\n\
         [[accounts]]\nid = \"8c21d07a44e1\"\nlabel = \"B\"\nclient_id = \"{DEFAULT_CLIENT_ID}\"\ntenant = \"consumers\"\n"
    );
    std::fs::write(&paths.config_file, &text).unwrap();
    let store = open(&paths);
    let (a, b) = (id("3f9a1c0e5b7d"), id("8c21d07a44e1"));
    let at_consumers = AppRegistration::Own { client_id: DEFAULT_CLIENT_ID.into(), tenant: Tenant::Named("consumers".into()) };
    assert_eq!((store.app_registration(&a), store.app_registration(&b)), (AppRegistration::KOneDrive, at_consumers.clone()));
    assert_eq!(std::fs::read_to_string(&paths.config_file).unwrap(), text, "read, and not written for it");

    store.set_label(&b, "C").unwrap();
    let written = std::fs::read_to_string(&paths.config_file).unwrap();
    let on_disk: Config = toml::from_str(&written).unwrap();
    let keys: Vec<(&str, &str)> = on_disk.accounts.iter().map(|a| (a.client_id.as_str(), a.tenant.as_str())).collect();
    assert_eq!(keys, [("", ""), (DEFAULT_CLIENT_ID, "consumers")], "{written}");
    assert_eq!(on_disk.accounts[1].app_registration(), at_consumers);
}

/// An account on konedrive's registration writes neither key; one on its own writes both, and
/// reads them back.
#[test]
fn the_registration_keys_are_written_only_for_an_own_registration() {
    let mut config = Config { accounts: vec![account("3f9a1c0e5b7d", "A")], ..Config::default() };
    let written = toml::to_string(&config).unwrap();
    assert!(!written.contains("client_id") && !written.contains("tenant"), "{written}");
    let own = AppRegistration::Own { client_id: CLIENT.into(), tenant: Tenant::Named("contoso.onmicrosoft.com".into()) };
    config.accounts[0].set_app_registration(&own);
    let written = toml::to_string(&config).unwrap();
    assert!(written.contains(&format!("client_id = \"{CLIENT}\"")) && written.contains("tenant = \"contoso.onmicrosoft.com\""), "{written}");
    let read: Config = toml::from_str(&written).unwrap();
    assert_eq!(read.accounts[0].app_registration(), own);
    config.accounts[0].set_app_registration(&AppRegistration::Own { client_id: CLIENT.into(), tenant: Tenant::Common });
    assert!(!toml::to_string(&config).unwrap().contains("tenant"), "common is no key");
    config.accounts[0].set_app_registration(&AppRegistration::KOneDrive);
    assert_eq!(config, Config { accounts: vec![account("3f9a1c0e5b7d", "A")], ..Config::default() });
}

/// A file without `config_version`, or of version 1, is read as version 2: its keys version 2
/// does not know are ignored, it has no accounts, and the next write leaves them out.
#[test]
fn a_file_without_a_version_is_read_as_version_2() {
    for text in ["sync_root = \"/home/u/OneDrive\"\nsync_root_source = \"onedrive\"\n", "config_version = 1\nsync_root = \"/home/u/OneDrive\"\n"] {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::in_dir(dir.path());
        std::fs::write(&paths.config_file, text).unwrap();
        let store = open(&paths);
        assert!(!store.is_poisoned(), "{}", store.last_error());
        assert!(store.snapshot().accounts.is_empty());
        store.set_pause_on_metered(false).unwrap();
        assert_eq!(std::fs::read_to_string(&paths.config_file).unwrap(), "config_version = 2\npause_on_metered = false\n", "{text:?}");
    }
}

/// `secret_store`: absent, the Secret Service, which is never written; `files`, kept; a value
/// this version does not know, kept as it is, written back so and said by
/// `Accounts.LastError` until a switch names a store.
#[test]
fn the_secret_store_is_a_store_this_version_knows_or_the_value_as_it_is() {
    let unknown = SecretStoreSetting::Unknown("keyring".to_owned());
    for (text, setting, written_as) in [
        ("config_version = 2\n", SecretStoreSetting::Known(SecretStoreKind::SecretService), None),
        ("config_version = 2\nsecret_store = \"files\"\n", SecretStoreSetting::Known(SecretStoreKind::Files), Some("secret_store = \"files\"")),
        ("config_version = 2\nsecret_store = \"secret-service\"\n", SecretStoreSetting::Known(SecretStoreKind::SecretService), None),
        ("config_version = 2\nsecret_store = \"keyring\"\n", unknown.clone(), Some("secret_store = \"keyring\"")),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::in_dir(dir.path());
        std::fs::write(&paths.config_file, text).unwrap();
        let store = open(&paths);
        assert_eq!(store.secret_store(), setting, "{text:?}");
        let said = store.last_error();
        assert_eq!(said.contains("secret_store = \"keyring\" in config.toml is not known"), setting == unknown, "{said}");
        store.set_pause_on_metered(false).unwrap();
        let written = std::fs::read_to_string(&paths.config_file).unwrap();
        assert_eq!(written.lines().find(|line| line.starts_with("secret_store")), written_as, "{written}");
        store.set_secret_store(SecretStoreKind::Files).unwrap();
        assert!(store.last_error().is_empty(), "{text:?}: {}", store.last_error());
    }
}

/// `secret_store` changes only by `set_secret_store`: a file that says otherwise while the
/// daemon runs, as a switch whose write failed after the rename leaves it, is not taken up by
/// another write, which writes the store in use back.
#[test]
fn another_write_keeps_the_secret_store_in_use() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::in_dir(dir.path());
    std::fs::write(&paths.config_file, "config_version = 2\n").unwrap();
    let store = open(&paths);
    std::fs::write(&paths.config_file, "config_version = 2\nsecret_store = \"files\"\n").unwrap();

    store.set_pause_on_metered(false).unwrap();

    assert_eq!(store.secret_store(), SecretStoreSetting::Known(SecretStoreKind::SecretService));
    let written = std::fs::read_to_string(&paths.config_file).unwrap();
    assert!(!written.contains("secret_store") && written.contains("pause_on_metered = false"), "{written}");
    store.set_secret_store(SecretStoreKind::Files).unwrap();
    assert_eq!(store.secret_store(), SecretStoreSetting::Known(SecretStoreKind::Files));
}

/// An account's keys this version no longer has, `origin`, `legacy_token` and `migrate_files`,
/// are read without an error and go at the next write.
#[test]
fn keys_this_version_no_longer_has_go_at_the_next_write() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::in_dir(dir.path());
    std::fs::write(
        &paths.config_file,
        "config_version = 2\n[[accounts]]\nid = \"3f9a1c0e5b7d\"\nlabel = \"Personal\"\norigin = \"migrated\"\nlegacy_token = true\nmigrate_files = true\n",
    )
    .unwrap();
    let store = open(&paths);
    assert!(!store.is_poisoned(), "{}", store.last_error());
    store.set_label(&id("3f9a1c0e5b7d"), "Home").unwrap();
    let text = std::fs::read_to_string(&paths.config_file).unwrap();
    for key in ["origin", "legacy_token", "migrate_files"] {
        assert!(!text.contains(key), "{text}");
    }
}
