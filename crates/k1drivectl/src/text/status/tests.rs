use k1drive_text::CloudService;
use k1drive_dbus::overall::{Overall, Reason};
use super::{decide_read_only_asked, mode_shown_text, read_only_asked_text, status_text, AccountStatus, ReadOnlyAsked};

/// `status` says a newer release with its page, and nothing when there is none.
#[test]
fn the_newer_release_line_says_the_version_and_its_page() {
    let page = "https://github.com/kartas39/k1drive/releases/tag/v0.4.0";
    assert_eq!(
        super::newer_release_line(&("0.4.0".into(), page.into())),
        format!("Release:    K1Drive 0.4.0 is out: {page}\n")
    );
    assert_eq!(super::newer_release_line(&Default::default()), "");
}

/// `sync status` says whether changes from OneDrive arrive live, and nothing
/// while the socket is off (the pause or the hold says why).
#[test]
fn the_live_changes_line_says_live_or_every_minute() {
    assert_eq!(super::live_text("connected"), Some("live"));
    assert_eq!(super::live_text("connecting"), Some("every minute (connecting)"));
    assert_eq!(super::live_text("off"), None);
}

#[test]
fn the_local_scan_line_says_how_far_it_got_or_when_it_last_finished() {
    let now = 1_000_000;
    let running = super::LocalScan {
        state: "running".into(),
        reason: "start".into(),
        started: now - 130,
        ..Default::default()
    };
    assert_eq!(super::local_scan_text(&running, now), "running (2 min, as syncing started)");
    let idle = super::LocalScan { state: "idle".into(), finished: now - 300, took: 40, ..running.clone() };
    assert_eq!(super::local_scan_text(&idle, now), "last finished 5 min ago (took 40 s)");
    let never = super::LocalScan { state: "idle".into(), ..Default::default() };
    assert_eq!(super::local_scan_text(&never, now), "not yet since the daemon started");
    let none = super::LocalScan { state: "none".into(), ..Default::default() };
    assert_eq!(super::local_scan_text(&none, now), "not yet since the daemon started");
}

/// `sync status` of a folder that shows OneDrive: every line there can be, in its order, with
/// the commands it suggests starting as `prefix` says; and of an account with no folder.
#[test]
fn sync_status_prints_every_line_of_a_folder_that_shows_onedrive() {
    let now = 1_000_000;
    let status = super::FolderStatus {
        service: CloudService::OneDrive,
        path: "/home/u/OneDrive".into(),
        state: Some("ready".into()),
        last_error: "one file could not be placed".into(),
        overall: Some(Reason::Conflicts.into()),
        trouble: "one file could not be placed".into(),
        source: "onedrive".into(),
        items: Some((120, 118)),
        skipped: 2,
        last_checked: Some(now - 20),
        live_changes: "connected".into(),
        mode: Some("read-write".into()),
        writable: Some(true),
        download_left: Some((3, 3 << 20)),
        scan: Some(super::LocalScan { state: "idle".into(), finished: now - 300, took: 40, ..Default::default() }),
        pending: Some((2, 2048)),
        blocked: 14,
        removals_to_confirm: vec![super::RemovalsToConfirm { path: "/home/u/OneDrive/Trips".into(), count: 12 }, super::RemovalsToConfirm { path: "/home/u/OneDrive/Team".into(), count: 1 }],
        quota_full: true,
        quota_waiting: 4,
        quota_waiting_bytes: 1 << 30,
        too_big: 1,
        paused: true,
        paused_until: 0,
        held_back: "metered".into(),
        retry_after: 90,
        retry_after_refusal: "/home/u/OneDrive/budget.xlsx".into(),
        local_bytes: Some(5 << 20),
        pinned: Some((7, 12 << 20)),
        conflicts: 1,
    };
    let p = "k1drivectl --account Work";
    let expected = format!(
        "Folder:                 /home/u/OneDrive\n\
         Overall:                warning — changed files were moved out of the way\n\
         State:                  ready\n\
         Files:                  a file that is not downloaded is read from OneDrive when something reads it\n\
         Last error:             one file could not be placed\n\
         Items:                  120 in OneDrive, 118 in the folder\n\
         Skipped:                2 (see `{p} sync skipped`)\n\
         Last checked:           20 s ago\n\
         Changes from OneDrive:  live\n\
         Mode:                   read-write: changes made here are uploaded\n\
         Waiting to download:    3 files (3.0 MiB)\n\
         Local scan:             last finished 5 min ago (took 40 s)\n\
         Waiting to upload:      {waiting}\n\
         Blocked:                1 (see `{p} sync not-uploaded`)\n\
         Removed here:           12 items of /home/u/OneDrive/Trips are still in the owner's OneDrive (`{p} sync delete-removed <path>` deletes there too, `{p} sync restore-removed <path>` brings back)\n\
         Removed here:           1 item of /home/u/OneDrive/Team is still in the owner's OneDrive (`{p} sync delete-removed <path>` deletes there too, `{p} sync restore-removed <path>` brings back)\n\
         Waiting for space:      {space}\n\
         Too big for the space:  1 (see `{p} sync upload-queue`)\n\
         Paused until:           resumed (`{p} sync resume`)\n\
         Paused by itself:       metered connection (`{p} sync anyway` syncs now)\n\
         Asked to wait:          1 min left: OneDrive asked for it; a file that is not downloaded cannot be read until then (not read meanwhile: /home/u/OneDrive/budget.xlsx)\n\
         On this computer:       5.0 MiB\n\
         Always on this device:  7 (12.0 MiB)\n\
         Conflicts:              1 (see `{p} sync conflicts`)\n",
        waiting = crate::text::uploads::waiting_text(2, 2048),
        space = crate::text::uploads::space_waiting_text(4, 1 << 30, CloudService::OneDrive),
    );
    assert_eq!(super::sync_status_text(&status, p, now), expected);

    let none = super::FolderStatus { state: Some("none".into()), ..Default::default() };
    assert_eq!(
        super::sync_status_text(&none, p, now),
        "Folder:                 (none)\nState:                  none\n",
        "an account with no folder, in a list of several"
    );
}

/// A daemon of an older build has not every property this build reads: a value it does not
/// have is absent, its line is left out, and the rest is printed. `Overall` is one of them:
/// without it no state of the whole is printed, and none is worked out here.
#[test]
fn a_value_the_daemon_does_not_have_leaves_its_line_out() {
    let folder = super::FolderStatus {
        path: "/home/u/OneDrive".into(),
        state: Some("ready".into()),
        source: "onedrive".into(),
        items: Some((3, 3)),
        ..Default::default()
    };
    assert_eq!(
        super::sync_status_text(&folder, "k1drivectl", 1_000),
        "Folder:                 /home/u/OneDrive\n\
         State:                  ready\n\
         Files:                  a file that is not downloaded is read from OneDrive when something reads it\n\
         Items:                  3 in OneDrive, 3 in the folder\n"
    );
    let account = super::AccountStatus { state: Some("signed-in".into()), email: "ann@outlook.com".into(), ..Default::default() };
    assert_eq!(super::status_text(&account, true), "Service:    OneDrive\nState:      signed-in\n");
}

/// A OneDrive account on its own app registration has its client ID and its tenant in
/// `status`, under `Overall:`; `common` is said in words. An account on K1Drive's has neither
/// line.
#[test]
fn status_shows_an_own_registration_and_nothing_for_the_built_in_one() {
    let account = |client_id: &str, tenant: &str| super::AccountStatus {
        label: Some("ann@contoso.com".into()),
        state: Some("signed-in".into()),
        overall: Some(Reason::UpToDate.into()),
        mode: Some("read-only".into()),
        registration: Some((client_id.into(), tenant.into())),
        ..Default::default()
    };
    let id = "0f8fad5b-d9cb-469f-a165-70867728950e";
    assert_eq!(
        status_text(&account(id, "contoso.onmicrosoft.com"), true),
        "Label:      ann@contoso.com
Service:    OneDrive
State:      signed-in
Overall:    ok — up to date
Client ID:  0f8fad5b-d9cb-469f-a165-70867728950e (your own app registration)
Tenant:     contoso.onmicrosoft.com
Mode:       read-only
"
    );
    assert!(status_text(&account(id, ""), false).contains("Tenant:     common (any organization and personal accounts)\n"));
    let built_in = status_text(&account("", ""), false);
    assert!(!built_in.contains("Client ID:") && !built_in.contains("Tenant:"), "{built_in}");
}

/// A Google Drive account has its client ID in `status` and no tenant, which Google has not.
#[test]
fn status_shows_a_google_drive_registration_without_a_tenant() {
    let account = super::AccountStatus {
        service: CloudService::GoogleDrive,
        label: Some("ann@gmail.com".into()),
        state: Some("signed-in".into()),
        overall: Some(Reason::UpToDate.into()),
        registration: Some(("1234-abc.apps.googleusercontent.com".into(), String::new())),
        ..Default::default()
    };
    assert_eq!(
        status_text(&account, true),
        "Label:      ann@gmail.com
Service:    Google Drive
State:      signed-in
Overall:    ok — up to date
Client ID:  1234-abc.apps.googleusercontent.com (your own app registration)
"
    );
}

/// `account app-registration` with no option: the two lines of a OneDrive account's own
/// registration, under the account's label when there are several; K1Drive's in words.
#[test]
fn the_registration_shown_is_status_lines_or_the_built_in_one() {
    let id = "0f8fad5b-d9cb-469f-a165-70867728950e";
    assert_eq!(
        super::registration_shown_text("", id, "consumers", CloudService::OneDrive),
        "Client ID:  0f8fad5b-d9cb-469f-a165-70867728950e (your own app registration)\nTenant:     consumers\n"
    );
    assert_eq!(
        super::registration_shown_text("Work: ", id, "", CloudService::OneDrive),
        "Work:\nClient ID:  0f8fad5b-d9cb-469f-a165-70867728950e (your own app registration)\n\
         Tenant:     common (any organization and personal accounts)\n"
    );
    assert_eq!(super::registration_shown_text("Work: ", "", "", CloudService::OneDrive), "Work: K1Drive's own app registration\n");
}

/// `account app-registration` with no option, for a Google Drive account: its client ID alone.
#[test]
fn the_registration_shown_of_a_google_drive_account_has_no_tenant() {
    let id = "1234-abc.apps.googleusercontent.com";
    assert_eq!(
        super::registration_shown_text("", id, "", CloudService::GoogleDrive),
        "Client ID:  1234-abc.apps.googleusercontent.com (your own app registration)\n"
    );
}

/// The `Overall:` line says the state the daemon decided, in words by its reason; the
/// sentence of `Trouble` is printed for the reasons that are about it, and for no other.
#[test]
fn the_overall_line_says_the_state_in_words_by_the_reason() {
    let text = |reason: Reason, trouble: &str| super::overall_text(&reason.into(), trouble, 0, CloudService::OneDrive);
    assert_eq!(text(Reason::UpToDate, ""), "ok — up to date");
    assert_eq!(text(Reason::SignedOut, ""), "offline — signed out of OneDrive");
    assert_eq!(
        text(Reason::WaitingForSecretService, ""),
        "offline — waiting for the wallet: open it, or keep the secrets in files (k1drivectl settings secret-store files) and sign in again"
    );
    assert_eq!(text(Reason::Listing, ""), "syncing — listing your OneDrive");
    assert_eq!(text(Reason::Paused, ""), "paused — you paused syncing");
    assert_eq!(text(Reason::HeldBack, ""), "paused — the account holds back by itself");
    assert_eq!(text(Reason::Blocked, ""), "warning — changes made here wait for you");

    let unreachable = "cannot reach OneDrive (timed out); trying again";
    assert_eq!(text(Reason::Unreachable, unreachable), format!("offline — {unreachable}"));
    assert_eq!(text(Reason::Trouble, "part of the folder is scanned"), "warning — part of the folder is scanned");
    // Under a reason that ranks higher the sentence is there too, and is not said on this
    // line.
    assert_eq!(text(Reason::Paused, "part of the folder is scanned"), "paused — you paused syncing");
    assert_eq!(text(Reason::Stopped, "signed out"), "warning — syncing has stopped: signed out");
    assert_eq!(text(Reason::Stopped, ""), "warning — syncing has stopped");

    // Every reason has words of its own, and its state in front of them.
    let mut said = std::collections::BTreeSet::new();
    for reason in Reason::ALL {
        let line = text(reason, "");
        assert!(line.starts_with(&format!("{} — ", reason.state().as_str())), "{line}");
        assert!(said.insert(line.clone()), "{line} is said for two reasons");
    }
    // The wait OneDrive asked for, with what is left of it.
    assert_eq!(super::overall_text(&Reason::Throttled.into(), "", 300, CloudService::OneDrive), "paused — OneDrive asked to wait: 5 min left");
    assert_eq!(super::overall_text(&Reason::Throttled.into(), "", 45, CloudService::OneDrive), "paused — OneDrive asked to wait: 45 s left");
    // A reason of a newer daemon is printed as it is spelled, under the state it came with.
    let newer = Overall { state: "warning".into(), reason: "on-fire".into() };
    assert_eq!(super::overall_text(&newer, "", 0, CloudService::OneDrive), "warning — on-fire");
    assert_eq!(super::overall_text(&newer, "part of the folder is scanned", 0, CloudService::OneDrive), "warning — on-fire");
}

/// `status` prints the same line under the sign-in's state.
#[test]
fn status_prints_the_overall_line() {
    let account = super::AccountStatus {
        state: Some("signed-in".into()),
        overall: Some(Reason::Unreachable.into()),
        trouble: "cannot reach OneDrive (timed out); trying again".into(),
        ..Default::default()
    };
    assert_eq!(
        super::status_text(&account, false),
        "Service:    OneDrive
State:      signed-in
Overall:    offline — cannot reach OneDrive (timed out); trying again
"
    );
}

/// A folder that is not writable though its account is read-write reads so in the `Mode:`
/// line; a read-only account reads as before, whatever the folder.
#[test]
fn the_mode_line_says_a_read_write_account_whose_folder_is_read_only_for_now() {
    assert!(super::mode_text("read-write", Some(false)).contains("read-only for now"));
    assert!(super::mode_text("read-write", Some(true)).contains("changes made here are uploaded"));
    assert_eq!(super::mode_text("read-only", Some(false)), super::mode_text("read-only", Some(true)));
    // A daemon that does not say leaves the account's mode alone.
    assert_eq!(super::mode_text("read-write", None), super::mode_text("read-write", Some(true)));
}

/// An account that waits to switch to read-only: `status` says it with the mode, beside
/// whatever `LastError` says; `account mode` adds the two ways out.
#[test]
fn a_switch_to_read_only_that_waits_is_shown_with_its_count() {
    let waits = AccountStatus { mode: Some("read-write".to_owned()), read_only_wish: Some(1), ..AccountStatus::default() };
    assert_eq!(status_text(&waits, false), "Service:    OneDrive\nMode:       read-write, switching to read-only: 1 change still to send\n");
    let failed = AccountStatus { last_error: "no network".to_owned(), ..waits.clone() };
    assert_eq!(
        status_text(&failed, false),
        "Service:    OneDrive\nMode:       read-write, switching to read-only: 1 change still to send\nLast error: no network\n"
    );
    let plain = AccountStatus { read_only_wish: None, ..failed.clone() };
    assert_eq!(status_text(&plain, false), "Service:    OneDrive\nMode:       read-write\nLast error: no network\n");

    let shown = mode_shown_text("Test: ", "k1drivectl --account Test", "read-write", Some(3), "");
    assert!(shown.starts_with("Test: read-write\nSwitching to read-only: 3 changes still to send. "), "{shown}");
    assert!(shown.contains("`k1drivectl --account Test account mode read-only --force` switches now"), "{shown}");
    assert!(shown.contains("`k1drivectl --account Test account mode read-write` cancels"), "{shown}");
    assert!(!shown.contains("Last error"), "{shown}");
    assert_eq!(mode_shown_text("", "k1drivectl", "read-only", None, ""), "read-only\n");
    assert_eq!(mode_shown_text("", "k1drivectl", "read-only", None, "config.toml cannot be written"), "read-only\nLast error: config.toml cannot be written\n");
}

/// `account mode read-only` says what came of it: switched, or waiting with the count and
/// the two ways out; a case per answer of the account.
#[test]
fn read_only_asked_says_whether_it_switched_or_waits() {
    assert_eq!(decide_read_only_asked("read-only", None), ReadOnlyAsked::Switched);
    assert_eq!(decide_read_only_asked("read-only", Some(2)), ReadOnlyAsked::Switched);
    assert_eq!(decide_read_only_asked("read-write", Some(2)), ReadOnlyAsked::Waits { unsent: 2 });
    assert_eq!(decide_read_only_asked("read-write", Some(0)), ReadOnlyAsked::Waits { unsent: 0 });
    assert_eq!(decide_read_only_asked("read-write", None), ReadOnlyAsked::NotSaid);

    let switched = read_only_asked_text("", "k1drivectl", ReadOnlyAsked::Switched);
    assert!(switched.starts_with("Read-only: ") && switched.contains("stays on this computer"), "{switched}");
    let waits = read_only_asked_text("Test: ", "k1drivectl --account Test", ReadOnlyAsked::Waits { unsent: 2 });
    assert!(waits.starts_with("Test: Switching to read-only: 2 changes still to send. It switches by itself"), "{waits}");
    assert!(waits.contains("account mode read-only --force") && waits.contains("account mode read-write` cancels"), "{waits}");
    let not_said = read_only_asked_text("", "k1drivectl", ReadOnlyAsked::NotSaid);
    assert!(not_said.contains("`k1drivectl account mode`"), "{not_said}");
}

/// While OneDrive's `Retry-After` runs, `status` and `sync status` say so in the `Overall:`
/// line, and `sync status` has a line with the time left and the first file refused.
#[test]
fn the_wait_onedrive_asked_for_is_said_with_the_time_left_and_the_file_refused() {
    let folder = super::FolderStatus {
        path: "/home/u/OneDrive".into(),
        state: Some("listing".into()),
        overall: Some(Reason::Throttled.into()),
        source: "onedrive".into(),
        retry_after: 240,
        retry_after_refusal: "/home/u/OneDrive/budget.xlsx".into(),
        ..Default::default()
    };
    let text = super::sync_status_text(&folder, "k1drivectl", 1_000_000);
    assert!(text.contains("Overall:                paused — OneDrive asked to wait: 4 min left\n"), "{text}");
    assert!(text.contains("Asked to wait:          4 min left: OneDrive asked for it; a file that is not downloaded cannot be read until then (not read meanwhile: /home/u/OneDrive/budget.xlsx)\n"), "{text}");
    assert_eq!(super::asked_to_wait_text(30, "", CloudService::OneDrive), "30 s left: OneDrive asked for it; a file that is not downloaded cannot be read until then");
    // No wait: no line.
    let calm = super::FolderStatus { retry_after: 0, retry_after_refusal: String::new(), overall: Some(Reason::Listing.into()), ..folder };
    assert!(!super::sync_status_text(&calm, "k1drivectl", 1_000_000).contains("Asked to wait:"));

    let account = super::AccountStatus { state: Some("signed-in".into()), overall: Some(Reason::Throttled.into()), retry_after: 240, ..Default::default() };
    assert!(super::status_text(&account, false).contains("Overall:    paused — OneDrive asked to wait: 4 min left\n"));
}

/// A Google Drive account: `status` names its service, and every line of the folder that names
/// the cloud names Google Drive, `Changes from Google Drive:` widening the column.
#[test]
fn a_google_drive_accounts_status_names_google_drive() {
    let account = super::AccountStatus {
        service: CloudService::GoogleDrive,
        state: Some("signed-in".into()),
        overall: Some(Reason::Throttled.into()),
        retry_after: 30,
        ..Default::default()
    };
    assert_eq!(status_text(&account, false), "Service:    Google Drive\nState:      signed-in\nOverall:    paused — Google Drive asked to wait: 30 s left\n");
    let folder = super::FolderStatus {
        service: CloudService::GoogleDrive,
        path: "/home/u/Google Drive".into(),
        state: Some("ready".into()),
        source: "google-drive".into(),
        items: Some((3, 3)),
        live_changes: "connected".into(),
        ..Default::default()
    };
    let text = super::sync_status_text(&folder, "k1drivectl", 0);
    assert!(text.contains("Files:                      a file that is not downloaded is read from Google Drive when something reads it\n"), "{text}");
    assert!(text.contains("Items:                      3 in Google Drive, 3 in the folder\n"), "{text}");
    assert!(text.contains("Changes from Google Drive:  live\n"), "{text}");
}

/// `account consent` that asked for no sign-in says why: given already, or not needed.
#[test]
fn a_consent_not_asked_says_whether_it_is_given_or_not_needed() {
    assert_eq!(
        super::consent_not_asked_text("Work: ", "given"),
        "Work: Already allowed: K1Drive reaches the files shared with this account and its organization's libraries.\n"
    );
    assert_eq!(super::consent_not_asked_text("", "not-needed"), "Nothing to allow: this account reaches the files shared with it with the access it has.\n");
}
