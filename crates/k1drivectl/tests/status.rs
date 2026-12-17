mod common;

use k1drive_dbus::testing::TestBus;

const CLIENT_ID: &str = "0f8fad5b-d9cb-469f-a165-70867728950e";

/// `status` says the account's state; an account on K1Drive's app registration has no
/// line of it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn status_reports_state() {
    let bus = TestBus::start();
    let dir = tempfile::tempdir().unwrap();
    let daemon = common::start_daemon(&bus, dir.path()).await;
    daemon.manager.add("Personal", &daemon.connection).await.unwrap();

    let out = common::run(bus.address(), &["status"]);
    assert!(out.status.success(), "{out:?}");
    let text = common::out_text(&out);
    assert!(text.lines().any(|l| l == "Label:      Personal"), "{text}");
    assert!(text.lines().any(|l| l == "State:      signed-out"), "{text}");
    assert!(text.lines().any(|l| l == "Overall:    offline — signed out of OneDrive"), "by `Folder.Overall`: {text}");
    assert!(!text.contains("Client ID:") && !text.contains("Tenant:"), "{text}");
    assert!(!text.contains("Account:"), "{text}");
}

/// An account on its own app registration: `status` and `account app-registration` say its
/// client ID and its tenant, and `account list` says it is the account's own.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_own_registration_is_shown_by_status_list_and_app_registration() {
    let bus = TestBus::start();
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("config.toml"),
        format!(
            "[[accounts]]\nid = \"3f9a1c0e5b7d\"\nlabel = \"Work\"\nmode = \"read-only\"\nservice = \"onedrive\"\n\
             client_id = \"{CLIENT_ID}\"\ntenant = \"contoso.onmicrosoft.com\"\n\n\
             [[accounts]]\nid = \"8c21d07a9e44\"\nlabel = \"Home\"\nmode = \"read-only\"\nservice = \"onedrive\"\n"
        ),
    )
    .unwrap();
    let _daemon = common::start_daemon(&bus, dir.path()).await;
    let lines = format!("Client ID:  {CLIENT_ID} (your own app registration)\nTenant:     contoso.onmicrosoft.com\n");

    let out = common::run(bus.address(), &["status"]);
    assert!(out.status.success(), "{out:?}");
    let text = common::out_text(&out);
    assert!(text.contains(&lines.lines().map(|l| format!("  {l}\n")).collect::<String>()), "{text}");
    assert_eq!(text.matches("Client ID:").count(), 1, "Home is on K1Drive's: {text}");

    let out = common::run(bus.address(), &["--account", "Work", "account", "app-registration"]);
    assert_eq!(common::out_text(&out), format!("Work:\n{lines}"), "{out:?}");
    let out = common::run(bus.address(), &["--account", "Home", "account", "app-registration"]);
    assert_eq!(common::out_text(&out), "Home: K1Drive's own app registration\n", "{out:?}");

    let out = common::run(bus.address(), &["account", "list"]);
    let list = common::out_text(&out);
    let column = |label: &str| list.lines().find(|l| l.contains(label)).unwrap_or_default().to_owned();
    assert!(list.lines().next().unwrap().contains(" MODE  ") && list.lines().next().unwrap().contains("  APP REGISTRATION  FOLDER"), "{list}");
    assert!(column("Work").contains("your own"), "{list}");
    assert!(column("Home").contains("K1Drive's own"), "{list}");
}

/// What `status` and `sync status` take for "the daemon has no such property" is what the
/// daemon answers for one: a daemon of an older build then leaves a line out, and no more.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_property_the_daemon_does_not_have_is_known_as_such() {
    let bus = TestBus::start();
    let dir = tempfile::tempdir().unwrap();
    let daemon = common::start_daemon(&bus, dir.path()).await;
    let client = bus.connect().await;
    let path = daemon.manager.add("Personal", &daemon.connection).await.unwrap().path.clone();

    for interface in [k1drive_dbus::ACCOUNT_INTERFACE_NAME, k1drive_dbus::FOLDER_INTERFACE_NAME] {
        for cache in [zbus::proxy::CacheProperties::Lazily, zbus::proxy::CacheProperties::No] {
            let proxy = zbus::proxy::Builder::<zbus::Proxy>::new(&client)
                .destination(k1drive_dbus::SERVICE_NAME)
                .unwrap()
                .path(path.clone())
                .unwrap()
                .interface(interface)
                .unwrap()
                .cache_properties(cache)
                .build()
                .await
                .unwrap();
            let error = proxy.get_property::<String>("NotInThisBuild").await.unwrap_err();
            assert!(k1drive_dbus::is_unknown_property(&error), "{interface}: {error:?}");
        }
    }
}

/// An account whose `Folder` is not on the bus yet (it is put there after `Account`) is
/// still printed by `status`, without its `Overall:` line: the command does not fail.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn status_prints_an_account_whose_folder_is_not_on_the_bus() {
    let bus = TestBus::start();
    let dir = tempfile::tempdir().unwrap();
    let daemon = common::start_daemon(&bus, dir.path()).await;
    let path = daemon.manager.add("Personal", &daemon.connection).await.unwrap().path.clone();
    daemon.connection.object_server().remove::<k1drived::dbus::Folder, _>(&path).await.unwrap();

    let out = common::run(bus.address(), &["status"]);
    assert!(out.status.success(), "{out:?}");
    let text = common::out_text(&out);
    assert!(text.lines().any(|l| l == "Label:      Personal"), "{text}");
    assert!(text.lines().any(|l| l == "State:      signed-out"), "{text}");
    assert!(!text.contains("Overall:"), "{text}");
}
