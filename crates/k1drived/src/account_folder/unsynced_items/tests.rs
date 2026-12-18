use std::collections::BTreeMap;
use std::sync::Arc;

use k1drive_tree::{Reason, WaitReason};

use super::*;
use crate::account_folder::folder_lifecycle::folder::{Down, Folder, Is, Sync, Why};
use crate::account_folder::folder_lifecycle::staged_folder::{end_published_folder, make_kept_parts, make_record, publish_folder, publish_running_view, the_cause};
use crate::account_folder::testing::make_unsynced_items;
use crate::folder::root::SyncRoot;
use crate::mount::item_fixture::ItemFixture;
use crate::sync_parts::running_steps::{RunningStep, StepClass};

fn waiting_for_the_user() -> ItemAnswer {
    ItemAnswer::Waiting(WaitReason::User(Reason::NameCharacters))
}

/// With a running sync an answer of the bus is made over the last plan's answers, the
/// steps that run and the state of sending now.
#[test]
fn the_sources_of_a_running_sync_are_the_plans_answers_the_running_steps_and_the_holds() {
    let fixture = ItemFixture::new();
    let directory = fixture.show_cloud_directory("docs");
    let file = fixture.show_cloud_file("a.txt", b"content");
    fixture.runtime().block_on(async {
        let items = make_unsynced_items(None);
        let kept = make_kept_parts(&fixture);
        let mount = Arc::clone(&kept.mount);
        publish_running_view(&items.published_folder, &fixture, kept);

        let answers = BTreeMap::from([(directory.local_item_id, waiting_for_the_user()), (file.local_item_id, ItemAnswer::Planned(StepClass::Content))]);
        fixture.published_plan.publish(answers.clone());
        assert!(fixture.running_steps.begin(RunningStep { id: 0, class: StepClass::Content, item: file.local_item_id, other_items: Vec::new(), destination: None, sent: 3, total: 7 }));
        fixture.sending_holds.set_paused(Some(None));

        let sources = items.part.read_queue_sources().expect("the folder's sync runs");
        assert_eq!(sources.answers, answers);
        assert_eq!(sources.running.iter().map(|step| (step.item, step.sent, step.total)).collect::<Vec<_>>(), [(file.local_item_id, 3, 7)]);
        assert!(sources.conditions.is_sync_running);
        assert_eq!(sources.conditions.hold, Some(crate::sync_parts::sending_holds::SendingHold::Paused { until: None }));
        assert_eq!(sources.folder, fixture.folder());

        // The next plan replaces them.
        fixture.published_plan.publish(BTreeMap::new());
        let sources = items.part.read_queue_sources().unwrap();
        assert!(sources.answers.is_empty());
        drop(sources);
        end_published_folder(&items.published_folder, mount).await;
    });
}

/// With no running sync the store is read all the same, with no answer, no step and the
/// conditions of a stopped sync: what the last plan published is not taken for what holds now.
#[test]
fn the_sources_of_a_stopped_sync_are_its_store_alone() {
    let fixture = ItemFixture::new();
    let file = fixture.show_cloud_file("a.txt", b"content");
    fixture.runtime().block_on(async {
        let items = make_unsynced_items(None);
        let kept = make_kept_parts(&fixture);
        let mount = Arc::clone(&kept.mount);
        fixture.published_plan.publish(BTreeMap::from([(file.local_item_id, waiting_for_the_user())]));
        publish_folder(&items.published_folder, &fixture.folder(), Sync::Stopped(Why::NotStarted), Some(kept));

        let sources = items.part.read_queue_sources().expect("the folder keeps an open store");
        assert!(sources.answers.is_empty() && sources.running.is_empty());
        assert_eq!(sources.conditions, upload_queue::describe_stopped_sync());
        drop(sources);
        assert!(items.part.upload_queue(0).await.unwrap().is_empty());
        end_published_folder(&items.published_folder, mount).await;
    });
}

#[tokio::test]
async fn the_queue_is_refused_with_no_folder_and_with_no_open_store() {
    let items = make_unsynced_items(None);
    assert!(matches!(items.part.upload_queue(0).await, Err(SyncError::NoRoot)));

    let folder = tempfile::tempdir().unwrap();
    publish_folder(&items.published_folder, folder.path(), Sync::Stopped(Why::CannotStart(the_cause())), None);
    for refused in [items.part.upload_queue(0).await.map(drop), items.part.not_uploaded().await.map(drop), items.part.not_uploaded_summary().await.map(drop)] {
        assert!(matches!(&refused, Err(SyncError::NotUp(why)) if why.contains("the cause")), "{refused:?}");
    }
}

#[tokio::test]
async fn nothing_is_unsent_for_an_account_with_no_folder() {
    let items = make_unsynced_items(None);
    assert_eq!(items.part.count_unsent().await.unwrap(), 0);
}

/// The warning before a Forget counts through the folder's open store, whether or not its
/// sync runs: every change made here that is not sent.
#[test]
fn what_is_unsent_is_counted_through_the_open_store_of_a_folder_whose_sync_does_not_run() {
    let fixture = ItemFixture::new();
    fixture.make_own_file("a.txt", b"one");
    fixture.make_own_file("b.txt", b"two");
    let sent = fixture.show_cloud_file("sent.txt", b"as in onedrive");
    fixture.remove_here(sent.local_item_id).expect("a removal to send");
    fixture.runtime().block_on(async {
        let items = make_unsynced_items(None);
        let kept = make_kept_parts(&fixture);
        let mount = Arc::clone(&kept.mount);
        publish_folder(&items.published_folder, &fixture.folder(), Sync::Stopped(Why::CannotStart(the_cause())), Some(kept));
        assert_eq!(items.part.count_unsent().await.unwrap(), 3, "two new files and a removal");
        end_published_folder(&items.published_folder, mount).await;
    });
}

/// A held-back account publishes no record of its folder, and `config.toml` still names it:
/// its unsent changes are counted from its closed store, not taken for none.
#[test]
fn a_held_back_account_counts_the_unsent_changes_of_its_closed_store() {
    let fixture = ItemFixture::new();
    fixture.make_own_file("a.txt", b"one");
    fixture.make_own_file("b.txt", b"two");
    fixture.runtime().block_on(async {
        let items = make_unsynced_items(Some(fixture.store_path.clone()));
        let root = SyncRoot { path: fixture.folder(), root_id: "root-id".into() };
        items.account_section.save_root(Some(&items.account_section.make_root_config(&root, false))).unwrap();
        assert_eq!(items.part.count_unsent().await.unwrap(), 2, "two new files");
    });
}

/// A folder recorded and down, which keeps no open store, while `config.toml` names none
/// (its section was edited by hand): its unsent changes are counted from its closed store.
#[test]
fn a_recorded_folder_missing_from_config_toml_counts_the_unsent_changes_of_its_closed_store() {
    let fixture = ItemFixture::new();
    fixture.make_own_file("a.txt", b"one");
    fixture.runtime().block_on(async {
        let items = make_unsynced_items(Some(fixture.store_path.clone()));
        let mut folder = Folder::new();
        folder.is = Is::Down(make_record(&fixture.folder(), None), Down::NotYetUp);
        items.published_folder.send_replace(crate::account_folder::folder_lifecycle::publish::publish(&folder, items.account_section.service()).published_folder);
        assert!(items.account_section.read_root().is_none());
        assert_eq!(items.part.count_unsent().await.unwrap(), 1, "the new file");
    });
}
