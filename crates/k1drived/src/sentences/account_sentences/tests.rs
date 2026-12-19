use crate::cloud_service::ForService;
use crate::cloud_service::CloudService;
use super::say_writes_refusal;
use crate::account::account_trouble::{AccountTrouble, AppRegistrationFailure, GrantFailure, Refused, SignInFailure};
use crate::account::grant_request::GrantRequest;
use crate::account::state::{ModeNote, WritesRefusal};
use crate::config::AccountId;

/// Each way a sign-in in the browser or with a device code gives no sign-in; a cancel says
/// nothing.
#[test]
fn each_failure_of_a_sign_in_says_what_happened() {
    let detail = || "connection reset".to_owned();
    let said = [
        (SignInFailure::Cancelled, ""),
        (SignInFailure::CannotListen { detail: detail() }, "cannot listen on localhost: connection reset"),
        (
            SignInFailure::BrowserTimedOut,
            "Timed out waiting for the browser. If Microsoft showed an error page, check the app registration: its client \
             ID, its tenant and the redirect URI http://localhost.",
        ),
        (SignInFailure::Browser { detail: detail() }, "connection reset"),
        (SignInFailure::AccessDenied, "Access was denied in the browser."),
        (
            SignInFailure::ServiceRefused { error: "invalid_request".into(), description: "bad scope".into() },
            "Microsoft reported an error: invalid_request: bad scope",
        ),
        (SignInFailure::CodeNotExchanged { detail: detail() }, "Sign-in failed: connection reset"),
        (SignInFailure::NoRefreshToken, "Microsoft did not return a refresh token."),
        (SignInFailure::Unidentified { detail: detail() }, "Could not check which account this is (connection reset); try again."),
        (
            SignInFailure::DeviceCodeNotIssued { detail: "invalid_client: AADSTS70002".into() },
            "Microsoft gave no sign-in code: invalid_client: AADSTS70002",
        ),
        (SignInFailure::DeviceCodeDeclined, "The sign-in was declined."),
        (SignInFailure::ServerNotAsked { detail: "there is no Nextcloud at this address".into() }, "Could not sign in to Nextcloud: there is no Nextcloud at this address"),
        (SignInFailure::DeviceCodeExpired, "The code expired before the sign-in was finished."),
    ];
    for (failure, sentence) in said {
        assert_eq!(failure.said(CloudService::OneDrive).to_string(), sentence);
    }
}

/// Each refusal of a sign-in for the account it was for, or for a new account.
#[test]
fn each_refusal_of_a_sign_in_says_why() {
    let id: AccountId = serde_json::from_str("\"0123456789ab\"").unwrap();
    let said = [
        (Refused::Failed(SignInFailure::AccessDenied), "Access was denied in the browser."),
        (Refused::AlreadyConnected { id, label: "Home".into() }, "This Microsoft account is already connected as 'Home'."),
        (Refused::NotToldApart, "Could not check which account this is; try again."),
        (Refused::Removed, "This account was removed."),
        (
            Refused::OtherAccount { who: "'Work' (w@example.com)".into() },
            "This account is 'Work' (w@example.com). You signed in as a different Microsoft account; to connect that one, \
             add a new account.",
        ),
        (Refused::NotStored { detail: "the secret store is locked".into() }, "the secret store is locked"),
        (Refused::NotSaved { detail: "config.toml cannot be written".into() }, "config.toml cannot be written"),
        (Refused::NotMade { detail: "no directory".into() }, "no directory"),
        (Refused::NotOnBus { detail: "name taken".into() }, "cannot put the account on the bus: name taken"),
    ];
    for (refused, sentence) in said {
        assert_eq!(refused.said(CloudService::OneDrive).to_string(), sentence);
    }
}

/// Each way a switch to read-write does not go through says that the account stays
/// read-only, where it does.
#[test]
fn each_failure_of_a_switch_to_read_write_says_the_account_stays_read_only() {
    let said = [
        (GrantFailure::Failed(SignInFailure::AccessDenied), "Access was denied in the browser.".to_owned()),
        (
            GrantFailure::NotGranted { granted: "Files.Read".into() },
            "Microsoft did not allow K1Drive to change files in OneDrive (the sign-in granted \"Files.Read\"); the account \
             stays read-only."
                .to_owned(),
        ),
        (GrantFailure::NoRefreshToken, "Microsoft did not return a refresh token; the account stays read-only.".to_owned()),
        (
            GrantFailure::Unidentified { detail: "timed out".into() },
            "Could not check which account this is (timed out); the account stays read-only.".to_owned(),
        ),
        (GrantFailure::Removed, "This account was removed.".to_owned()),
        (GrantFailure::DriveNotKnown, format!("{}; the account stays read-only.", crate::account::drive_not_known(CloudService::OneDrive))),
        (
            GrantFailure::OtherAccount { who: "'Work'".into() },
            "This account is 'Work', and the browser signed in as a different Microsoft account; the account stays read-only."
                .to_owned(),
        ),
        (
            GrantFailure::ConfigUnreadable,
            "config.toml cannot be read now, so the switch to read-write was not saved; the account stays read-only.".to_owned(),
        ),
        (GrantFailure::NotStored { detail: "the secret store is locked".into() }, "the secret store is locked; the account stays read-only.".to_owned()),
        (GrantFailure::NotSaved { detail: "config.toml cannot be written".into() }, "config.toml cannot be written".to_owned()),
    ];
    for (failure, sentence) in said {
        let trouble = AccountTrouble::Grant { request: GrantRequest::Writes, failure };
        assert_eq!(trouble.said(CloudService::OneDrive).to_string(), sentence);
    }
}

/// A consent to reach all files that was refused, in the browser, on the device or by a token
/// without it, says what Microsoft's "Need admin approval" means, and so does one that timed
/// out, as that page goes no further; every other failure says what the switch to read-write
/// says, with the account syncing as before.
#[test]
fn each_failure_of_the_consent_to_reach_all_files_says_the_account_syncs_as_before() {
    let refused = "Microsoft did not give K1Drive access to files shared with you and your organization's libraries. If it \
                   said \"Need admin approval\", your organization's administrator must approve K1Drive first. Nothing changed: \
                   the account syncs as before.";
    let timed_out = "Timed out waiting for the sign-in. If it said \"Need admin approval\", your organization's administrator \
                     must approve K1Drive first. Nothing changed: the account syncs as before.";
    let said = [
        (GrantFailure::Failed(SignInFailure::AccessDenied), refused.to_owned()),
        (GrantFailure::Failed(SignInFailure::DeviceCodeDeclined), refused.to_owned()),
        (GrantFailure::NotGranted { granted: "Files.Read User.Read".into() }, refused.to_owned()),
        (GrantFailure::Failed(SignInFailure::BrowserTimedOut), timed_out.to_owned()),
        (GrantFailure::Failed(SignInFailure::DeviceCodeExpired), timed_out.to_owned()),
        (GrantFailure::Failed(SignInFailure::Browser { detail: "the answer was not understood".into() }), "the answer was not understood".to_owned()),
        (
            GrantFailure::OtherAccount { who: "'Work'".into() },
            "This account is 'Work', and the browser signed in as a different Microsoft account; nothing changed: the account \
             syncs as before."
                .to_owned(),
        ),
        (
            GrantFailure::ConfigUnreadable,
            "config.toml cannot be read now, so the access to all files was not saved; nothing changed: the account syncs as \
             before."
                .to_owned(),
        ),
        (
            GrantFailure::NotStored { detail: "the secret store is locked".into() },
            "the secret store is locked; nothing changed: the account syncs as before.".to_owned(),
        ),
        (GrantFailure::Removed, "This account was removed.".to_owned()),
    ];
    for (failure, sentence) in said {
        let trouble = AccountTrouble::Grant { request: GrantRequest::AllFiles, failure };
        assert_eq!(trouble.said(CloudService::OneDrive).to_string(), sentence);
    }
}

/// Each way a change of app registration does not go through says so: another cloud in
/// words of its own, everything else with "The app registration was not changed." after it.
#[test]
fn each_failure_of_a_change_of_registration_says_the_registration_was_not_changed() {
    let said = [
        (
            AppRegistrationFailure::Failed(SignInFailure::AccessDenied),
            "Access was denied in the browser. The app registration was not changed.",
        ),
        (
            AppRegistrationFailure::Failed(SignInFailure::ServiceRefused { error: "invalid_request".into(), description: "bad".into() }),
            "Microsoft reported an error: invalid_request: bad. The app registration was not changed.",
        ),
        (AppRegistrationFailure::Removed, "This account was removed."),
        (
            AppRegistrationFailure::DriveNotKnown,
            "config.toml records no OneDrive drive for this account. The app registration was not changed.",
        ),
        (
            AppRegistrationFailure::OtherCloud { who: "ann@contoso.com".into() },
            "The browser signed in to a different OneDrive than ann@contoso.com, so the app registration was not changed. \
             Another organization or another Microsoft account is a different OneDrive: add it as one more, or remove this \
             one and add that one.",
        ),
        (
            AppRegistrationFailure::ConfigUnreadable,
            "config.toml cannot be read now. The app registration was not changed.",
        ),
        (
            AppRegistrationFailure::NotStored { detail: "secret storage is locked".into() },
            "secret storage is locked. The app registration was not changed.",
        ),
        (
            AppRegistrationFailure::NotSaved { detail: "cannot save config.toml: disk full".into() },
            "cannot save config.toml: disk full. The app registration was not changed.",
        ),
    ];
    for (failure, sentence) in said {
        assert_eq!(failure.said(CloudService::OneDrive).to_string(), sentence);
    }
}

/// What an account's `LastError` says of each trouble.
#[test]
fn each_trouble_of_an_account_says_what_went_wrong() {
    let said = [
        (AccountTrouble::SignIn(Refused::Removed), "This account was removed."),
        (AccountTrouble::Grant { request: GrantRequest::Writes, failure: GrantFailure::Removed }, "This account was removed."),
        (AccountTrouble::ProfileNotRead { detail: "timed out".into() }, "Could not load account info: timed out"),
        (AccountTrouble::AppRegistration(AppRegistrationFailure::Removed), "This account was removed."),
        (AccountTrouble::StoredSignInLost, "The stored sign-in was lost. Sign in again."),
        (AccountTrouble::Token { detail: "the session expired".into() }, "the session expired"),
    ];
    for (trouble, sentence) in said {
        assert_eq!(trouble.said(CloudService::OneDrive).to_string(), sentence);
    }
}

/// Why an account runs read-only, in `LastError` and as the upload queue says it.
#[test]
fn each_note_of_the_mode_says_why_the_account_runs_read_only_and_why_nothing_is_uploaded() {
    let mismatch = || WritesRefusal::DriveMismatch { live: "D2".into(), recorded: "D1".into() };
    let said = [
        (WritesRefusal::ConfigUnreadable, "config.toml cannot be read now, so this account runs read-only until it can", "config.toml cannot be read"),
        (
            WritesRefusal::NoDriveRecorded,
            "config.toml sets this account to read-write, but records no OneDrive drive for it; it runs read-only until a \
             sign-in records one",
            "config.toml records no drive for the account",
        ),
        (
            WritesRefusal::DriveNotSeen,
            "config.toml sets this account to read-write, but which OneDrive its sign-in reaches has not been checked yet; \
             it runs read-only until it is",
            "which OneDrive drive the account's sign-in reaches has not been seen yet",
        ),
        (
            mismatch(),
            "this account's sign-in reaches the OneDrive drive D2, but config.toml records drive D1 for it; it runs \
             read-only until the two agree",
            "the account's token was last seen to reach drive \"D2\", not drive \"D1\", which config.toml records",
        ),
        (
            WritesRefusal::SignInToWrite,
            "Changes made here are not uploaded: this account's sign-in does not allow K1Drive to change files in \
             OneDrive. Switch it to read-write again to sign in with that permission.",
            "the account's sign-in does not allow changes",
        ),
    ];
    for (why, last_error, refusal) in said {
        assert_eq!(ModeNote::WritesRefused(why.clone()).said(CloudService::OneDrive).to_string(), last_error);
        assert_eq!(say_writes_refusal(&why, CloudService::OneDrive), refusal);
    }
    let wider = ModeNote::WiderGrant("Files.ReadWrite".into()).said(CloudService::OneDrive).to_string();
    assert!(wider.starts_with("Microsoft answered a request for read-only access with a token that can also change files (Files.ReadWrite)"), "{wider}");
}

/// What names the service says Google and Google Drive for a Google Drive account, and the
/// mends a Google client needs.
#[test]
fn a_google_drive_accounts_troubles_name_google() {
    let google = CloudService::GoogleDrive;
    let said = [
        (AccountTrouble::SignIn(Refused::Failed(SignInFailure::ServiceRefused { error: "invalid_client".into(), description: "The OAuth client was not found.".into() })),
         "Google reported an error: invalid_client: The OAuth client was not found."),
        (AccountTrouble::SignIn(Refused::Failed(SignInFailure::NoRefreshToken)), "Google did not return a refresh token."),
        (AccountTrouble::SignIn(Refused::AlreadyConnected { id: crate::config::AccountId::new("0123456789ab"), label: "Home".into() }),
         "This Google account is already connected as 'Home'."),
        (AccountTrouble::SignIn(Refused::OtherAccount { who: "'Home'".into() }),
         "This account is 'Home'. You signed in as a different Google account; to connect that one, add a new account."),
        (AccountTrouble::Grant { request: GrantRequest::Writes, failure: GrantFailure::NotGranted { granted: "https://www.googleapis.com/auth/drive.readonly".into() } },
         "Google did not allow K1Drive to change files in Google Drive (the sign-in granted \"https://www.googleapis.com/auth/drive.readonly\"); the account stays read-only."),
        (AccountTrouble::AppRegistration(AppRegistrationFailure::OtherCloud { who: "'Home'".into() }),
         "The browser signed in to a different Google Drive than 'Home', so the app registration was not changed. Another Google account is a different Google Drive: add it as one more, or remove this one and add that one."),
    ];
    for (trouble, sentence) in said {
        assert_eq!(trouble.said(google).to_string(), sentence);
    }
    let timed_out = SignInFailure::BrowserTimedOut.said(google).to_string();
    assert!(timed_out.contains("If Google showed an error page") && timed_out.contains("Desktop app") && !timed_out.contains("tenant"), "{timed_out}");
    let wider = ModeNote::WiderGrant("https://www.googleapis.com/auth/drive".into()).said(google).to_string();
    assert!(wider.starts_with("Google keeps this account's permission to change files") && wider.ends_with("https://myaccount.google.com/connections"), "{wider}");
    assert_eq!(say_writes_refusal(&WritesRefusal::DriveNotSeen, google), "which Google Drive the account's sign-in reaches has not been seen yet");
}
