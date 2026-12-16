use std::path::PathBuf;

use crate::cloud_service::CloudService;
use crate::config::{AccountHold, AccountId, ConfigTrouble, SecretStoreKind, SecretStoreSetting};
use crate::daemon::manager::SecretStoreSwitch;

/// Each reason an account is held back, as `Accounts.LastError` and the folder say it.
#[test]
fn each_hold_says_what_the_earlier_account_has() {
    let other = || "Home".to_owned();
    let id: AccountId = serde_json::from_str("\"my-account\"").unwrap();
    let said = [
        (AccountHold::BadId { id }, "its id \"my-account\" is not 12 lowercase hexadecimal characters"),
        (AccountHold::SameId { other: other() }, "its id is also the id of \"Home\""),
        (AccountHold::SameLabel { other: other() }, "its label is also the label of \"Home\""),
        (AccountHold::SameDrive { other: other(), service: CloudService::OneDrive }, "it is the same Microsoft account as \"Home\""),
        (AccountHold::SameDrive { other: other(), service: CloudService::GoogleDrive }, "it is the same Google account as \"Home\""),
        (
            AccountHold::NotGoogleRegistration,
            "a Google Drive account signs in with the client ID of an OAuth client of Google's, ending in .apps.googleusercontent.com, and no tenant",
        ),
        (AccountHold::SameRoot { other: other() }, "its folder has the root id of the folder of \"Home\""),
        (
            AccountHold::NestedFolder { folder: PathBuf::from("/h/a/b"), other: other(), other_folder: PathBuf::from("/h/a") },
            "its folder /h/a/b is, is inside, or contains the folder of \"Home\", /h/a",
        ),
    ];
    for (hold, sentence) in said {
        assert_eq!(hold.to_string(), sentence);
    }
}

/// Each trouble of the file or of an account in it.
#[test]
fn each_trouble_of_the_file_says_what_happened_and_to_which_account() {
    let label = || "Work".to_owned();
    let said = [
        (ConfigTrouble::Unreadable { detail: "config.toml cannot be read".into() }, "config.toml cannot be read"),
        (
            ConfigTrouble::AccountNotLoaded { label: label(), hold: Some(AccountHold::SameLabel { other: "Home".into() }) },
            "the account \"Work\" is not loaded: its label is also the label of \"Home\"",
        ),
        (ConfigTrouble::AccountNotLoaded { label: label(), hold: None }, "the account \"Work\" is not loaded: its id repeats an earlier account's"),
        (ConfigTrouble::AccountNotBuilt { label: label(), detail: "no secret store".into() }, "the account \"Work\" cannot be loaded: no secret store"),
        (
            ConfigTrouble::HoldSettingsNotMoved { detail: "disk full".into() },
            "moving the accounts' pause_on_metered and on_battery failed: disk full",
        ),
        (
            ConfigTrouble::ClientIdNotMoved { detail: "disk full".into() },
            "moving the client_id of config.toml to its accounts failed: disk full",
        ),
        (
            ConfigTrouble::UnknownSecretStore { value: "file".into() },
            "secret_store = \"file\" in config.toml is not known: choose the store your sign-ins are in: konedrivectl settings \
             secret-store files on a machine without a desktop, or secret-service on a desktop",
        ),
    ];
    for (trouble, sentence) in said {
        assert_eq!(trouble.to_string(), sentence);
    }
}

/// A switch of the secret store says where the secrets are kept, who signs in again, the
/// proxy's password, and what the store left kept; the same store, that nothing changed; one
/// from a value of `config.toml` this version does not know, only where they are kept.
#[test]
fn a_switch_of_the_secret_store_says_what_to_do_now() {
    let switch = |left, kind, signed_out, proxy_user: Option<&str>, left_behind: Option<&str>| SecretStoreSwitch {
        left,
        kind,
        signed_out,
        proxy_user: proxy_user.map(str::to_owned),
        left_behind: left_behind.map(str::to_owned),
    };
    let (service, files) = (SecretStoreKind::SecretService, SecretStoreKind::Files);
    let known = SecretStoreSetting::Known;
    let said = [
        (switch(known(files), files, 0, None, None), "KOneDrive's secrets are kept in files only you can read already."),
        (switch(known(service), files, 0, None, None), "KOneDrive's secrets are kept in files only you can read from now on."),
        (
            switch(SecretStoreSetting::Unknown("file".to_owned()), files, 0, None, None),
            "KOneDrive's secrets are kept in files only you can read from now on.",
        ),
        (
            switch(known(service), files, 1, None, None),
            "KOneDrive's secrets are kept in files only you can read from now on. The account is signed out: sign it in again with `konedrivectl login`.",
        ),
        (
            switch(known(files), service, 2, Some("ann"), Some("cannot remove /s/proxy-passwords: denied")),
            "KOneDrive's secrets are kept in the Secret Service from now on. Every account is signed out: sign each in again with \
             `konedrivectl --account <account> login`. The manual proxy's password is given again with `konedrivectl settings proxy \
             manual --user=ann`; until then, connections go through it without one. The secrets in the files are not all deleted: \
             cannot remove /s/proxy-passwords: denied.",
        ),
    ];
    for (switch, sentence) in said {
        assert_eq!(switch.to_string(), sentence);
    }
}

/// The proxy's user name in the command a switch gives is one word of the shell, quoted when
/// it has to be, and joined to `--user` by `=`, so that one beginning with `-` is not taken for
/// an option.
#[test]
fn the_proxy_user_in_the_command_is_quoted_for_the_shell() {
    let said = |user: &str| {
        let switch = SecretStoreSwitch {
            left: SecretStoreSetting::Known(SecretStoreKind::SecretService),
            kind: SecretStoreKind::Files,
            signed_out: 0,
            proxy_user: Some(user.to_owned()),
            left_behind: None,
        };
        switch.to_string()
    };
    assert!(said("ann@contoso.com").contains("--user=ann@contoso.com`"), "{}", said("ann@contoso.com"));
    assert!(said(r"DOMAIN\Ann Smith").contains(r"--user='DOMAIN\Ann Smith'`"), "{}", said(r"DOMAIN\Ann Smith"));
    assert!(said("O'Brien").contains(r"--user='O'\''Brien'`"), "{}", said("O'Brien"));
    assert!(said("-Ann").contains("--user=-Ann`"), "{}", said("-Ann"));
}
