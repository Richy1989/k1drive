use std::path::Path;

use k1drive_tree::ConflictRow;

use super::*;
use crate::account_folder::testing::{make_folder_activity, FolderFixture};
use crate::status::activity::{event, Kind};

/// The activity over a store of its own, of the folder at `/r`, as a start that opens the
/// folder's store attaches it. Made off the runtime: the attach waits for the store.
fn make_logged_activity() -> FolderFixture<FolderActivity> {
    let logged = make_folder_activity();
    logged.state.update(|s| s.folder.root_path = "/r".into());
    let store = k1drive_tree::Store::new(k1drive_tree::TreeStore::in_memory().expect("a store in memory"));
    logged.report.activity.attach(store, Path::new("/r"));
    logged
}

fn run(test: impl std::future::Future<Output = ()>) {
    tokio::runtime::Builder::new_current_thread().enable_all().build().expect("a runtime").block_on(test);
}

#[test]
fn recent_activity_lists_the_newest_events_first() {
    let logged = make_logged_activity();
    run(async {
        let events = vec![event(Kind::Downloaded, "/r/a.txt", "1 B"), event(Kind::Uploaded, "/r/b.txt", "2 B"), event(Kind::Freed, "/r/c.txt", "3 B")];
        logged.report.activity.record(events).await;
        let recent = logged.part.recent_activity(2).await.unwrap();
        assert_eq!(recent.iter().map(|event| event.path.as_str()).collect::<Vec<_>>(), ["/r/c.txt", "/r/b.txt"]);
    });
}

/// `Conflicts.List` gives the conflicts whose kept copy is there; `Dismiss` takes one off the
/// list and leaves its file, and a path that names no conflict is refused by that path.
#[test]
fn a_dismissed_conflict_comes_off_the_list_and_another_path_is_refused_by_name() {
    let logged = make_logged_activity();
    run(async {
        let copies = tempfile::tempdir().unwrap();
        let kept_copy = |name: &str| copies.path().join(name).display().to_string();
        for name in ["a (conflict).txt", "b (conflict).txt"] {
            std::fs::write(copies.path().join(name), b"kept").unwrap();
        }
        let rows = vec![
            ConflictRow { at: 1, original: "/r/a.txt".into(), kept_copy: kept_copy("a (conflict).txt") },
            ConflictRow { at: 2, original: "/r/b.txt".into(), kept_copy: kept_copy("b (conflict).txt") },
        ];
        let activity = std::sync::Arc::clone(&logged.report.activity);
        crate::task_start::blocking(move || activity.add_conflicts(rows)).await.unwrap();
        let listed = |rows: Vec<ConflictRow>| rows.into_iter().map(|row| row.original).collect::<Vec<_>>();
        assert_eq!(listed(logged.part.conflicts().await.unwrap()), ["/r/b.txt", "/r/a.txt"]);

        logged.part.dismiss_conflict(&kept_copy("a (conflict).txt")).await.unwrap();
        assert_eq!(listed(logged.part.conflicts().await.unwrap()), ["/r/b.txt"]);
        assert!(copies.path().join("a (conflict).txt").exists(), "the file stays where it is");
        let refused = logged.part.dismiss_conflict("/r/no conflict.txt").await.unwrap_err();
        assert!(matches!(&refused, SyncError::NoConflict(path) if path == "/r/no conflict.txt"), "{refused:?}");
    });
}

#[test]
fn the_machine_name_is_the_one_config_toml_gives() {
    let activity = make_folder_activity();
    let section = &activity.account_section;
    section.store().update_account(section.account_id(), |account| {
        account.machine_name = "Laptop".into();
        Ok::<_, crate::config::ConfigError>(())
    }).unwrap();
    assert_eq!(activity.part.machine_name(), "Laptop");
}
