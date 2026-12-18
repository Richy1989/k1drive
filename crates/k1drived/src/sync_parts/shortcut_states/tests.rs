use super::*;

const NOW: i64 = 10_000;

fn read(access: ItemAccess) -> ShortcutState {
    ShortcutState { access: Some(AccessReading { access, owner: None, read_at: NOW }), ..ShortcutState::default() }
}

fn troubled(trouble: ShortcutTrouble) -> ShortcutState {
    ShortcutState { trouble: Some(trouble), ..read(ItemAccess::Read) }
}

#[test]
fn a_refused_read_of_a_shared_folder_is_its_trouble_and_any_other_failure_none() {
    let table = [
        (CloudError::Forbidden, Some(ShortcutTrouble::TargetRefused)),
        (CloudError::NotFound, Some(ShortcutTrouble::TargetRefused)),
        (CloudError::Unsupported, Some(ShortcutTrouble::ChangesNotListed)),
        (CloudError::Transient("no network".into()), None),
        (CloudError::Failed("400".into()), None),
        (CloudError::SignedOut, None),
        (CloudError::ChangeFeedExpired, None),
    ];
    for (error, trouble) in table {
        assert_eq!(decide_shortcut_trouble(&error), trouble, "{error:?}");
    }
}

#[test]
fn a_trouble_holds_before_the_access_and_the_access_before_the_quiet_time() {
    let removed = Some(NOW);
    let given = AllFilesConsent::Given;
    assert_eq!(decide_shortcut_hold(&troubled(ShortcutTrouble::TargetRefused), given, removed, NOW), Some(ShortcutHold::Unreachable));
    assert_eq!(decide_shortcut_hold(&troubled(ShortcutTrouble::ChangesNotListed), given, removed, NOW), Some(ShortcutHold::ChangesNotListed));
    assert_eq!(decide_shortcut_hold(&read(ItemAccess::Read), given, removed, NOW), Some(ShortcutHold::ReadOnly));
    assert_eq!(decide_shortcut_hold(&read(ItemAccess::Write), given, removed, NOW), Some(ShortcutHold::RemovalsQuiet { until: NOW + REMOVALS_QUIET_SECONDS }));
    assert_eq!(decide_shortcut_hold(&read(ItemAccess::Unknown), given, None, NOW), None);
    assert_eq!(decide_shortcut_hold(&ShortcutState::default(), given, None, NOW), None);
}

#[test]
fn a_refused_folder_is_not_granted_while_the_account_has_not_given_its_consent() {
    let refused = troubled(ShortcutTrouble::TargetRefused);
    let table = [
        (AllFilesConsent::NotGiven, ShortcutHold::NotGranted),
        (AllFilesConsent::Given, ShortcutHold::Unreachable),
        (AllFilesConsent::NotNeeded, ShortcutHold::Unreachable),
        (AllFilesConsent::NotKnown, ShortcutHold::Unreachable),
    ];
    for (consent, hold) in table {
        assert_eq!(decide_shortcut_hold(&refused, consent, None, NOW), Some(hold), "{consent:?}");
    }
}

#[test]
fn removals_wait_two_seconds_after_the_folders_last_removal() {
    let state = read(ItemAccess::Write);
    let hold = |removed_at: i64| decide_shortcut_hold(&state, AllFilesConsent::NotNeeded, Some(removed_at), NOW);
    assert_eq!(hold(NOW - 1), Some(ShortcutHold::RemovalsQuiet { until: NOW + 1 }));
    assert_eq!(hold(NOW - REMOVALS_QUIET_SECONDS), None);
    assert_eq!(hold(NOW - 60), None);
}

#[test]
fn a_folder_to_view_only_and_one_whose_changes_are_not_listed_take_no_change() {
    assert!(is_shortcut_writable(&read(ItemAccess::Write)));
    assert!(is_shortcut_writable(&read(ItemAccess::Unknown)));
    assert!(is_shortcut_writable(&ShortcutState::default()));
    assert!(is_shortcut_writable(&ShortcutState { trouble: Some(ShortcutTrouble::TargetRefused), ..read(ItemAccess::Write) }));
    assert!(!is_shortcut_writable(&read(ItemAccess::Read)));
    assert!(!is_shortcut_writable(&ShortcutState { trouble: Some(ShortcutTrouble::ChangesNotListed), ..read(ItemAccess::Write) }));
}

#[test]
fn the_access_is_read_at_the_first_listing_when_asked_again_and_hourly() {
    assert!(is_access_due(&ShortcutState::default(), NOW));
    assert!(!is_access_due(&read(ItemAccess::Write), NOW + 60));
    assert!(is_access_due(&ShortcutState { is_access_asked: true, ..read(ItemAccess::Write) }, NOW + 60));
    assert!(is_access_due(&read(ItemAccess::Write), NOW + ACCESS_READ_EVERY_SECONDS));
}

#[test]
fn the_states_hold_each_shortcut_and_forget_one_whose_row_went() {
    let (viewed, edited, gone) = (LocalItemId::new(1), LocalItemId::new(2), LocalItemId::new(3));
    let clock = Arc::new(std::sync::atomic::AtomicI64::new(NOW - 5));
    let states = ShortcutStates::new({
        let clock = Arc::clone(&clock);
        Arc::new(move || clock.load(std::sync::atomic::Ordering::SeqCst))
    });
    assert!(states.is_access_due(edited));
    states.note_removal();
    clock.store(NOW, std::sync::atomic::Ordering::SeqCst);
    states.set_access(viewed, ItemShare { access: ItemAccess::Read, owner: None });
    states.set_access(edited, ItemShare { access: ItemAccess::Write, owner: None });
    assert!(!states.is_access_due(edited));
    states.set_access(gone, ItemShare { access: ItemAccess::Unknown, owner: None });
    assert_eq!(states.take_access_changes(), vec![viewed, edited], "the mount answered `unknown` before: no change for the third");
    assert_eq!(states.take_access_changes(), Vec::new());
    states.set_trouble(gone, Some(ShortcutTrouble::TargetRefused));
    assert!(!states.set_consent(AllFilesConsent::NotKnown));
    assert!(states.set_consent(AllFilesConsent::NotGiven));
    states.note_removal();

    assert_eq!(states.list_holds(NOW), BTreeMap::from([(viewed, ShortcutHold::ReadOnly), (edited, ShortcutHold::RemovalsQuiet { until: NOW + 2 }), (gone, ShortcutHold::NotGranted)]));
    assert_eq!(states.list_unwritable(), BTreeSet::from([viewed]));

    states.ask_access_again();
    assert!(states.find(edited).is_access_asked);
    assert!(states.is_access_due(edited));
    states.set_access(edited, ItemShare { access: ItemAccess::Write, owner: None });
    assert!(!states.find(edited).is_access_asked);
    assert_eq!(states.take_access_changes(), Vec::new(), "read again, the same");

    states.keep_only(&BTreeSet::from([viewed, edited]));
    assert_eq!(states.find(gone), ShortcutState::default());
    assert_eq!(states.list_holds(NOW + 2), BTreeMap::from([(viewed, ShortcutHold::ReadOnly)]));
}

#[test]
fn a_shared_folder_is_said_by_its_trouble_the_consent_and_its_access() {
    use SharedFolderState::*;
    let cases = [
        (read(ItemAccess::Read), AllFilesConsent::NotGiven, Syncing),
        (ShortcutState::default(), AllFilesConsent::Given, Syncing),
        (troubled(ShortcutTrouble::TargetRefused), AllFilesConsent::NotGiven, NotGranted),
        (troubled(ShortcutTrouble::TargetRefused), AllFilesConsent::Given, Unreachable),
        (troubled(ShortcutTrouble::TargetRefused), AllFilesConsent::NotNeeded, Unreachable),
        (troubled(ShortcutTrouble::ChangesNotListed), AllFilesConsent::NotGiven, ChangesNotListed),
    ];
    for (state, consent, said) in cases {
        assert_eq!(decide_shared_folder_state(&state, consent), said, "{state:?} {consent:?}");
    }
    let states = ShortcutStates::new(Arc::new(|| NOW));
    states.set_access(LocalItemId::new(4), ItemShare { access: ItemAccess::Read, owner: Some("Owner".into()) });
    assert_eq!(states.describe(LocalItemId::new(4)), (Some("Owner".into()), Some(ItemAccess::Read), Syncing));
    assert_eq!(states.describe(LocalItemId::new(5)), (None, None, Syncing), "not read yet");
}
