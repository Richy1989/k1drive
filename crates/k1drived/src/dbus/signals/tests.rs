use std::collections::{BTreeSet, HashMap};
use std::sync::Mutex;

use k1drive_dbus::rows::Transfer;
use zbus::Variant;

use super::*;
use crate::status::transfers::Transfers as Downloads;
use crate::status::snapshot::{RootState, SyncStateHandle};

/// A download moves its `Downloads` entry on with every
/// read, and a listing the counters with every page, but what goes on
/// the bus is at most four messages a second — each carrying everything
/// that changed — and the last value always arrives. A hundred changes
/// in one second, counted on the paused clock.
#[tokio::test(start_paused = true)]
async fn a_hundred_changes_in_a_second_are_at_most_five_messages() {
    let state = SyncStateHandle::new(SyncSnapshot::default());
    let transfers = Downloads::default();
    let sent: Arc<Mutex<Vec<Changed>>> = Arc::default();
    let log = Arc::clone(&sent);
    tokio::spawn(coalesce(state.subscribe(), transfers.subscribe(), Sent::default(), move |changed| {
        log.lock().unwrap().push(changed);
        std::future::ready(true)
    }));
    // What a client that applies every message holds.
    let held = |sent: &[Changed]| -> BTreeMap<&'static str, Variant<'static>> {
        sent.iter().flat_map(|message| message.values().flatten()).map(|(name, value)| (*name, value.try_clone().unwrap())).collect()
    };
    let downloads = |list: Vec<Transfer>| Variant::from(list);

    let entry = transfers.start(k1drive_tree::LocalItemId::new(1), "/r/f.bin".into(), 1000, false);
    for step in 1..=100u64 {
        entry.progress(step * 10, 1000);
        if step % 10 == 0 {
            state.update(|s| s.cycle.items_listed = step);
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let messages = sent.lock().unwrap().len();
    assert!((2..=5).contains(&messages), "{messages} messages for 100 changes in one second");

    tokio::time::sleep(COALESCE * 2).await;
    let last = held(&sent.lock().unwrap());
    assert_eq!(last["Downloads"], downloads(vec![Transfer { id: 0, path: "/r/f.bin".into(), done: 1000, total: 1000 }]));
    assert_eq!(last["ItemsListed"], Variant::from(100u64));

    drop(entry);
    tokio::time::sleep(COALESCE * 2).await;
    assert_eq!(held(&sent.lock().unwrap())["Downloads"], downloads(Vec::new()), "an ended download leaves the list");
}

/// `Overall`, `SyncReason` and `Trouble` go out when what they say changes, and only then: a
/// change of the published state, of the sign-in or of the downloads that leaves the account
/// in the same state for the same reason sends nothing.
#[tokio::test(start_paused = true)]
async fn the_overall_state_is_sent_when_it_changes_and_not_again_when_it_does_not() {
    use k1drive_dbus::overall::{Overall, Reason};
    use k1drive_dbus::FOLDER_INTERFACE_NAME;

    use crate::account::state::{SignInState, StateHandle};
    use crate::status::snapshot::RootState;
    use crate::status::sync_trouble::{CycleError, SyncTrouble};

    let state = SyncStateHandle::new(SyncSnapshot::default());
    let account = StateHandle::new(AccountSnapshot::default());
    let transfers = Downloads::default();
    let sent: Arc<Mutex<Vec<Changed>>> = Arc::default();
    let log = Arc::clone(&sent);
    let (mut states, mut accounts, mut downloads) = (state.subscribe(), account.subscribe(), transfers.subscribe());
    let shown = seen(&mut states, &mut accounts, &mut downloads);
    tokio::spawn(emit_at_once(states, accounts, downloads, LastSentFolderProperties::new(shown, Sent::default()), move |changed| {
        log.lock().unwrap().push(changed);
        std::future::ready(true)
    }));
    // The messages sent since the last call that say something of the whole: each the
    // decided properties it carries. The counters sent ahead of an `Overall`, and what is
    // sent at once with it, are other tests'.
    let mut read = 0;
    let mut since = |sent: &Mutex<Vec<Changed>>| -> Vec<Vec<(&'static str, Variant<'static>)>> {
        let sent = sent.lock().unwrap();
        let new = sent[read..]
            .iter()
            .filter(|message| message.get(FOLDER_INTERFACE_NAME).is_some_and(|folder| DECIDED.iter().any(|row| folder.contains_key(row.name()))))
            .map(|message| {
                let decided = message[FOLDER_INTERFACE_NAME].iter().filter(|(name, _)| DECIDED.iter().any(|row| row.name() == **name));
                let mut properties: Vec<_> = decided.map(|(name, value)| (*name, value.try_clone().unwrap())).collect();
                properties.sort_by_key(|(name, _)| *name);
                properties
            })
            .collect();
        read = sent.len();
        new
    };
    let settle = || tokio::time::sleep(Duration::from_millis(10));
    let overall = |reason: Reason| ("Overall", Variant::from(Overall::from(reason)));
    let sync = |reason: Reason| ("SyncReason", Variant::from(reason.as_str()));

    // Signed out, with no folder: a folder coming up changes nothing of the whole.
    state.update(|s| {
        s.folder.root_path = "/home/u/OneDrive".into();
        s.folder.root_state = RootState::Ready;
    });
    settle().await;
    assert!(since(&sent).is_empty(), "still signed out");

    account.update(|s| s.state = SignInState::SignedIn);
    settle().await;
    assert_eq!(since(&sent), [vec![overall(Reason::UpToDate), sync(Reason::UpToDate)]]);

    // What does not change the state or the reason sends nothing: a counter, the account's
    // name, a check with the cloud.
    state.update(|s| {
        s.cycle.items_listed = 7;
        s.cycle.last_checked = 1_700_000_000;
    });
    account.update(|s| s.display_name = "Somebody".into());
    settle().await;
    assert!(since(&sent).is_empty());

    // A download: sent when the first starts, and not again while it moves or a second joins.
    let first = transfers.start(k1drive_tree::LocalItemId::new(1), "/home/u/OneDrive/a".into(), 100, false);
    settle().await;
    assert_eq!(since(&sent), [vec![overall(Reason::Transferring), sync(Reason::Transferring)]]);
    first.progress(50, 100);
    let second = transfers.start(k1drive_tree::LocalItemId::new(2), "/home/u/OneDrive/b".into(), 100, false);
    settle().await;
    drop(first);
    settle().await;
    assert!(since(&sent).is_empty(), "still transferring");
    // A change waits to upload as the last download ends: transferring for another cause.
    state.update(|s| s.upload_queue.pending_count = 1);
    drop(second);
    settle().await;
    assert!(since(&sent).is_empty(), "the same state for the same reason");

    // Trouble: the reason and its sentence in one message, the sync still transferring; a
    // reworded sentence alone sends `Trouble` only.
    let trouble = |detail: &str| Some(SyncTrouble::Cycle(CycleError::Offline(detail.into())));
    state.update(|s| s.cycle.sync_trouble = trouble("timed out"));
    settle().await;
    assert_eq!(since(&sent), [vec![overall(Reason::Unreachable), ("Trouble", Variant::from("cannot reach OneDrive (timed out); trying again"))]]);
    state.update(|s| s.cycle.sync_trouble = trouble("refused"));
    settle().await;
    assert_eq!(since(&sent), [vec![("Trouble", Variant::from("cannot reach OneDrive (refused); trying again"))]]);

    // Back to what it was, each change by itself.
    state.update(|s| s.cycle.sync_trouble = None);
    settle().await;
    state.update(|s| s.upload_queue.pending_count = 0);
    settle().await;
    assert_eq!(
        since(&sent),
        [vec![overall(Reason::Transferring), ("Trouble", Variant::from(""))], vec![overall(Reason::UpToDate), sync(Reason::UpToDate)]]
    );
}

/// The reason never arrives ahead of its count: a first conflict while the coalescing task
/// waits out its 250 ms is emitted with its count first, and the reason after it. The
/// count is not sent a second time when the wait is over.
#[tokio::test(start_paused = true)]
async fn a_reason_is_not_sent_ahead_of_the_count_it_speaks_of() {
    use k1drive_dbus::overall::{Overall, Reason};
    use k1drive_dbus::{CONFLICTS_INTERFACE_NAME, FOLDER_INTERFACE_NAME};

    use crate::account::state::{SignInState, StateHandle};
    use crate::status::snapshot::RootState;

    let state = SyncStateHandle::new(SyncSnapshot::default());
    state.update(|s| {
        s.folder.root_path = "/home/u/OneDrive".into();
        s.folder.root_state = RootState::Ready;
    });
    let account = StateHandle::new(AccountSnapshot::default());
    account.update(|s| s.state = SignInState::SignedIn);
    let transfers = Downloads::default();
    // Both tasks send to one log, as both send on one connection.
    let sent: Arc<Mutex<Vec<Changed>>> = Arc::default();
    let (mut states, mut accounts, mut downloads) = (state.subscribe(), account.subscribe(), transfers.subscribe());
    let from = seen(&mut states, &mut accounts, &mut downloads);
    let counters: Sent = Arc::new(tokio::sync::Mutex::new(from.clone()));
    let log = Arc::clone(&sent);
    tokio::spawn(emit_at_once(states, accounts, downloads, LastSentFolderProperties::new(from, Arc::clone(&counters)), move |changed| {
        log.lock().unwrap().push(changed);
        std::future::ready(true)
    }));
    let log = Arc::clone(&sent);
    tokio::spawn(coalesce(state.subscribe(), transfers.subscribe(), counters, move |changed| {
        log.lock().unwrap().push(changed);
        std::future::ready(true)
    }));
    let settle = || tokio::time::sleep(Duration::from_millis(10));
    // Where in the log the messages that carry `name` of `interface` are, with its value.
    let carrying = |interface: &str, name: &str| -> Vec<(usize, Variant<'static>)> {
        let sent = sent.lock().unwrap();
        sent.iter().enumerate().filter_map(|(at, message)| Some((at, message.get(interface)?.get(name)?.try_clone().unwrap()))).collect()
    };

    // A counter goes out, and the coalescing task waits.
    state.update(|s| s.cycle.items_listed = 1);
    settle().await;
    assert_eq!(carrying(FOLDER_INTERFACE_NAME, "ItemsListed"), [(0, Variant::from(1u64))]);

    // The first conflict, well inside that wait.
    state.update(|s| s.local.conflict_count = 1);
    settle().await;
    let count = carrying(CONFLICTS_INTERFACE_NAME, "Count");
    let reason = carrying(FOLDER_INTERFACE_NAME, "Overall");
    assert_eq!(count, [(1, Variant::from(1u32))], "the count, at once");
    assert_eq!(reason, [(2, Variant::from(Overall::from(Reason::Conflicts)))], "the reason, after its count");

    tokio::time::sleep(COALESCE * 2).await;
    assert_eq!(carrying(CONFLICTS_INTERFACE_NAME, "Count").len(), 1, "not again when the wait is over");
    // A second conflict changes no reason: its count waits its turn as before.
    state.update(|s| s.local.conflict_count = 2);
    settle().await;
    assert_eq!(carrying(CONFLICTS_INTERFACE_NAME, "Count").last(), Some(&(3, Variant::from(2u32))));
    assert_eq!(carrying(FOLDER_INTERFACE_NAME, "Overall").len(), 1);
}

/// What one change says of the folder and of the account as a whole goes out in one message:
/// a pause's `Paused` with the `Overall` and the `SyncReason` it gives, an error's
/// `LastError` with its `Trouble`. A client never reads the one without the other.
#[tokio::test(start_paused = true)]
async fn what_a_change_says_of_the_folder_and_of_the_whole_goes_out_in_one_message() {
    use k1drive_dbus::overall::{Overall, Reason};
    use k1drive_dbus::FOLDER_INTERFACE_NAME;

    use crate::account::state::{SignInState, StateHandle};
    use crate::status::sync_trouble::{CycleError, SyncTrouble};

    let state = SyncStateHandle::new(SyncSnapshot::default());
    state.update(|s| {
        s.folder.root_path = "/home/u/OneDrive".into();
        s.folder.root_state = RootState::Ready;
    });
    let account = StateHandle::new(AccountSnapshot::default());
    account.update(|s| s.state = SignInState::SignedIn);
    let transfers = Downloads::default();
    let sent: Arc<Mutex<Vec<Changed>>> = Arc::default();
    let log = Arc::clone(&sent);
    let (mut states, mut accounts, mut downloads) = (state.subscribe(), account.subscribe(), transfers.subscribe());
    let shown = seen(&mut states, &mut accounts, &mut downloads);
    tokio::spawn(emit_at_once(states, accounts, downloads, LastSentFolderProperties::new(shown, Sent::default()), move |changed| {
        log.lock().unwrap().push(changed);
        std::future::ready(true)
    }));
    let settle = || tokio::time::sleep(Duration::from_millis(10));
    // The folder's part of each message sent since the last call.
    let taken = || -> Vec<HashMap<&'static str, Variant<'static>>> {
        std::mem::take(&mut *sent.lock().unwrap()).into_iter().map(|mut message| message.remove(FOLDER_INTERFACE_NAME).unwrap_or_default()).collect()
    };
    let names = |message: &HashMap<&'static str, Variant<'static>>| message.keys().copied().collect::<BTreeSet<_>>();

    state.update(|s| s.pause.paused_until = Some(0));
    settle().await;
    let paused = taken();
    assert_eq!(paused.len(), 1, "{paused:?}");
    assert_eq!((&paused[0]["Paused"], &paused[0]["Overall"]), (&Variant::from(true), &Variant::from(Overall::from(Reason::Paused))));
    assert_eq!(paused[0]["SyncReason"], Variant::from("paused"));

    state.update(|s| {
        s.pause.paused_until = None;
        s.cycle.sync_trouble = Some(SyncTrouble::Cycle(CycleError::Offline("timed out".into())));
    });
    settle().await;
    let failed = taken();
    assert_eq!(failed.len(), 1, "{failed:?}");
    assert!(names(&failed[0]).is_superset(&BTreeSet::from(["Paused", "LastError", "Overall", "Trouble"])), "{failed:?}");
    assert_eq!(failed[0]["Overall"], Variant::from(Overall::from(Reason::Unreachable)));

    // A pause while a conflict needs the person: the account stays in its reason, and only
    // what its sync is doing goes out with `Paused`.
    state.update(|s| {
        s.cycle.sync_trouble = None;
        s.local.conflict_count = 1;
    });
    settle().await;
    taken();
    state.update(|s| s.pause.paused_until = Some(0));
    settle().await;
    let paused = taken();
    assert_eq!(paused.len(), 1, "{paused:?}");
    assert_eq!(names(&paused[0]), BTreeSet::from(["Paused", "SyncReason"]), "{paused:?}");
    assert_eq!(paused[0]["SyncReason"], Variant::from("paused"));
}

/// Each end of a transfer goes out at once, as `Transfers.DownloadEnded` or `UploadEnded`
/// of the account's object, with its id, path, outcome and reason; the task returns when
/// nothing can tell an end any more. On a private bus, which another connection listens on.
#[tokio::test]
async fn the_end_of_a_transfer_is_sent_at_once_as_the_signal_of_its_list() {
    use futures_util::StreamExt;
    use k1drive_dbus::TransferOutcome;

    use crate::status::transfer_ends::TransferEnds;

    let bus = k1drive_dbus::testing::TestBus::start();
    let (sender, listener) = (bus.connect().await, bus.connect().await);
    let rule = zbus::MatchRule::builder().msg_type(zbus::message::Type::Signal).interface(k1drive_dbus::TRANSFERS_INTERFACE_NAME).build().unwrap();
    let mut heard = zbus::MessageStream::for_match_rule(rule, &listener, None).await.unwrap();
    let ends = TransferEnds::default();
    let emitter = SignalEmitter::new(&sender, "/io/github/kartas39/K1Drive/Account/a").unwrap().into_owned();
    let sending = tokio::spawn(emit_transfer_ends(emitter, ends.subscribe()));

    let end = |direction, id, outcome, reason: &str| TransferEnd { direction, id, path: format!("/r/{id}.bin"), outcome, reason: reason.to_owned() };
    ends.tell(end(Direction::Download, 3, TransferOutcome::Failed, "no-disk-space"));
    ends.tell(end(Direction::Upload, 3, TransferOutcome::Retry, "network"));
    for (member, outcome, reason) in [("DownloadEnded", "failed", "no-disk-space"), ("UploadEnded", "retry", "network")] {
        // The bound is the test's own guard against a signal that never comes, not a wait.
        let message = tokio::time::timeout(Duration::from_secs(30), heard.next()).await.expect("the end is sent").unwrap().unwrap();
        let header = message.header();
        assert_eq!((header.member().map(|m| m.as_str().to_owned()), header.path().map(|p| p.as_str().to_owned())), (Some(member.to_owned()), Some("/io/github/kartas39/K1Drive/Account/a".to_owned())));
        let body: (u64, String, String, String) = message.body().deserialize().unwrap();
        assert_eq!(body, (3, "/r/3.bin".to_owned(), outcome.to_owned(), reason.to_owned()));
    }
    drop(ends);
    tokio::time::timeout(Duration::from_secs(30), sending).await.expect("the task returns").unwrap();
}

/// A message that could not go out is not taken for sent: what it held goes with the next
/// change, and once it went, not again.
#[tokio::test]
async fn what_could_not_be_sent_goes_with_the_next_change() {
    let sent = LastSentFolderProperties::default();
    let with_thumbnails = || Seen {
        snapshot: SyncSnapshot { settings: crate::status::snapshot::FolderSettings { thumbnails: true, ..Default::default() }, ..SyncSnapshot::default() },
        ..Seen::default()
    };
    let tried = Mutex::new(Vec::new());
    let emit = |goes: bool| {
        let tried = &tried;
        move |changed: Changed| {
            tried.lock().unwrap().push(changed.get(k1drive_dbus::FOLDER_INTERFACE_NAME).is_some_and(|folder| folder.contains_key("Thumbnails")));
            std::future::ready(goes)
        }
    };
    send_at_once(&sent, with_thumbnails, &mut emit(false)).await;
    send_at_once(&sent, with_thumbnails, &mut emit(true)).await;
    send_at_once(&sent, with_thumbnails, &mut emit(true)).await;
    assert_eq!(*tried.lock().unwrap(), [true, true]);
}
