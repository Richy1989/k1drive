use crate::account_folder::folder_lifecycle::staged_folder::START;
use crate::account_folder::testing::FolderFixture;
use crate::config::ConfigError;
use crate::folder::root::SyncRoot;

/// A pause kept in `config.toml` is shown from the start: the folder `config.toml` records is
/// taken up, down, and published first, and then the pause is shown over it — in the state,
/// and on the account's pool, which hands out no new slot.
#[tokio::test]
async fn a_restore_shows_the_pause_config_toml_keeps_for_the_folder_it_takes_up() {
    let folder = tempfile::tempdir().unwrap();
    let base = FolderFixture::new();
    let root = SyncRoot { path: folder.path().to_owned(), root_id: "root-id".into() };
    base.account_section.save_root(Some(&base.account_section.make_root_config(&root, false))).unwrap();
    let paused_until = START + 3600;
    base.account_section.store().update_account(base.account_section.account_id(), |account| {
        account.paused_until = Some(paused_until);
        Ok::<_, ConfigError>(())
    }).unwrap();
    let lifecycle = base.with_folder_lifecycle(None, None);

    lifecycle.part.restore().await;
    assert_eq!(lifecycle.part.root().map(|root| root.path), Some(folder.path().to_owned()), "the recorded folder is taken up");
    assert_eq!(lifecycle.state.get().pause.paused_until, Some(paused_until));
    assert!(lifecycle.pool.set_paused(true), "the pool was paused already");
}
