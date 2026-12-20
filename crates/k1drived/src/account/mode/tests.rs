use super::*;

/// A switch to read-only is made at once with nothing unsent and whenever it is forced;
/// asked with something unsent and not forced, the wish is kept. The count is carried
/// either way: what stays here under the hold, or what is still to send.
#[test]
fn a_switch_to_read_only_is_made_now_with_nothing_unsent_or_forced_and_is_a_wish_otherwise() {
    let cases = [
        (0, false, ReadOnlySwitch::SwitchNow { unsent: 0 }),
        (0, true, ReadOnlySwitch::SwitchNow { unsent: 0 }),
        (1, true, ReadOnlySwitch::SwitchNow { unsent: 1 }),
        (u64::MAX, true, ReadOnlySwitch::SwitchNow { unsent: u64::MAX }),
        (1, false, ReadOnlySwitch::KeepWish { unsent: 1 }),
        (250, false, ReadOnlySwitch::KeepWish { unsent: 250 }),
    ];
    for (unsent, is_forced, switch) in cases {
        assert_eq!(decide_read_only_switch(unsent, is_forced), switch, "{unsent} unsent, forced {is_forced}");
    }
}

const READ_WRITE: &str = "Files.ReadWrite User.Read offline_access";
const READ: &str = "Files.Read User.Read offline_access";

fn standing(mode: Mode, recorded_drive: Option<&str>) -> Option<WriteStanding> {
    Some(WriteStanding { mode, recorded_drive: recorded_drive.and_then(DriveId::new), service: CloudService::OneDrive })
}

/// The drive recorded is said as a drive id is kept: one spelling whatever the case of its
/// letters.
fn mismatch(live: &str) -> Option<WritesRefusal> {
    Some(WritesRefusal::DriveMismatch { live: live.into(), recorded: "d1".into() })
}

#[test]
fn a_read_write_account_with_its_grant_for_its_own_drive_may_write() {
    assert_eq!(decide_writes_refusal(standing(Mode::ReadWrite, Some("D1")).as_ref(), READ_WRITE, "D1"), None);
    assert_eq!(decide_writes_refusal(standing(Mode::ReadWrite, Some("D1")).as_ref(), READ_WRITE, "d1"), None, "one drive however it is spelled");
}

/// Each service's own scopes say whether a grant writes: for Google, its whole drive's scope,
/// and never Microsoft's words.
#[test]
fn a_grant_writes_by_the_scopes_of_the_accounts_service() {
    let google = Some(WriteStanding { mode: Mode::ReadWrite, recorded_drive: DriveId::new("R"), service: CloudService::GoogleDrive });
    assert_eq!(decide_writes_refusal(google.as_ref(), "https://www.googleapis.com/auth/drive", "R"), None);
    assert_eq!(decide_writes_refusal(google.as_ref(), "https://www.googleapis.com/auth/drive.readonly", "R"), Some(WritesRefusal::SignInToWrite));
    assert_eq!(decide_writes_refusal(google.as_ref(), READ_WRITE, "R"), Some(WritesRefusal::SignInToWrite));
}

/// Read-only is the user's choice, not a refusal, whatever else is amiss.
#[test]
fn a_read_only_account_is_refused_nothing() {
    assert_eq!(decide_writes_refusal(standing(Mode::ReadOnly, None).as_ref(), "", ""), None);
    assert_eq!(decide_writes_refusal(standing(Mode::ReadOnly, Some("D1")).as_ref(), READ, "D9"), None);
}

/// Fail closed: a file that cannot be read refuses whatever it last said and the token holds.
#[test]
fn a_config_toml_that_cannot_be_read_refuses_any_account() {
    assert_eq!(decide_writes_refusal(None, READ_WRITE, "D1"), Some(WritesRefusal::ConfigUnreadable));
    assert_eq!(decide_writes_refusal(None, "", ""), Some(WritesRefusal::ConfigUnreadable));
}

#[test]
fn a_read_write_account_with_no_drive_recorded_is_refused_first() {
    assert_eq!(decide_writes_refusal(standing(Mode::ReadWrite, None).as_ref(), READ_WRITE, "D1"), Some(WritesRefusal::NoDriveRecorded));
    assert_eq!(decide_writes_refusal(standing(Mode::ReadWrite, None).as_ref(), READ, ""), Some(WritesRefusal::NoDriveRecorded));
}

/// Another drive comes before a grant that cannot write: signing in again cannot cure it.
#[test]
fn a_token_for_another_drive_is_refused_before_a_grant_that_cannot_write() {
    assert_eq!(decide_writes_refusal(standing(Mode::ReadWrite, Some("D1")).as_ref(), READ_WRITE, "D9"), mismatch("D9"));
    assert_eq!(decide_writes_refusal(standing(Mode::ReadWrite, Some("D1")).as_ref(), READ, "D9"), mismatch("D9"));
}

/// A grant that cannot write comes before a drive not seen yet: a sign-in that grants writes
/// also sees the drive.
#[test]
fn a_grant_that_cannot_write_is_refused_before_a_drive_not_seen() {
    assert_eq!(decide_writes_refusal(standing(Mode::ReadWrite, Some("D1")).as_ref(), READ, "D1"), Some(WritesRefusal::SignInToWrite));
    assert_eq!(decide_writes_refusal(standing(Mode::ReadWrite, Some("D1")).as_ref(), READ, ""), Some(WritesRefusal::SignInToWrite));
    assert_eq!(decide_writes_refusal(standing(Mode::ReadWrite, Some("D1")).as_ref(), "", ""), Some(WritesRefusal::SignInToWrite), "nothing granted yet");
}

/// The drive not seen yet is said as that, not as a drive "" that differs.
#[test]
fn a_drive_not_seen_yet_is_refused_last() {
    assert_eq!(decide_writes_refusal(standing(Mode::ReadWrite, Some("D1")).as_ref(), READ_WRITE, ""), Some(WritesRefusal::DriveNotSeen));
}

/// `config.toml` edited while the account runs, to say another service and to list its drive for
/// the harness: the account runs as Nextcloud still, and exports nothing.
#[tokio::test]
async fn an_account_that_signs_in_with_a_password_exports_nothing_whatever_the_file_says_now() {
    use crate::cloud_service::{CloudService, ServiceEndpoints};
    use crate::config::{ConfigError, ConfigStore, Paths};
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::in_dir(dir.path());
    let drive = DriveId::new("cloud.example/ann").unwrap();
    let store = ConfigStore::open(&paths);
    let id = store.add_account("Cloud").unwrap().id;
    let make_nextcloud = |config: &mut crate::config::Config| {
        let account = config.accounts.iter_mut().find(|account| account.id == id).unwrap();
        (account.service, account.server) = (CloudService::Nextcloud, "https://cloud.example".into());
        Ok::<_, ConfigError>(())
    };
    store.update(make_nextcloud).unwrap();
    store.record_drive(&id, &drive).unwrap();
    let secrets = Arc::new(k1drive_oauth::secret::RefreshTokenMemoryStore::default());
    let account = crate::account::testing::single_account(dir.path(), ServiceEndpoints::real(), secrets, std::time::Duration::from_secs(1)).await.unwrap();
    assert_eq!(account.service(), CloudService::Nextcloud);
    store
        .update(|config| {
            let account = config.accounts.iter_mut().find(|account| account.id == id).unwrap();
            (account.service, account.server, account.mode) = (CloudService::OneDrive, String::new(), Mode::ReadWrite);
            config.write_test_drive_ids = vec![drive.clone()];
            Ok::<_, ConfigError>(())
        })
        .unwrap();
    assert!(matches!(account.read_write_token().await, Err(ModeError::WritesNotAllowed(why)) if why == PASSWORD_NOT_EXPORTED));
    #[cfg(feature = "dev-tools")]
    assert_eq!(account.read_only_token().await, Err(AuthError::Transient(PASSWORD_NOT_EXPORTED.into())));
}
