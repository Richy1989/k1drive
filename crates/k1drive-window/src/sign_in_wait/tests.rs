use k1drive_text::CloudService;

use super::*;
use crate::app_registration::AppRegistration;

const PATH: &str = "/io/github/kartas39/K1Drive/Accounts/0123456789ab";

fn nowhere(_: &str) -> bool {
    false
}

fn everywhere(_: &str) -> bool {
    true
}

#[test]
fn the_page_is_opened_once_sign_in_answers() {
    let mut wait = SignInWait::new(1, SignInRequest::default());
    assert_eq!(wait.started(7, "https://login".into(), &nowhere), SignInStep::Open("https://login".into()));
    assert_eq!(wait.url, "https://login");
}

#[test]
fn signed_in_ends_once_the_account_is_listed() {
    let mut wait = SignInWait::new(1, SignInRequest::default());
    wait.started(7, "https://login".into(), &nowhere);
    assert_eq!(wait.finished(7, sign_in::SIGNED_IN, "Work", PATH, &nowhere), SignInStep::Wait);
    assert_eq!(wait.listed(&nowhere), SignInStep::Wait);
    assert_eq!(wait.listed(&everywhere), SignInStep::End(SignInEnd::Added(PATH.into())));
}

#[test]
fn signed_in_with_the_row_there_ends_at_once() {
    let mut wait = SignInWait::new(1, SignInRequest::default());
    wait.started(7, "https://login".into(), &nowhere);
    assert_eq!(wait.finished(7, sign_in::SIGNED_IN, "Work", PATH, &everywhere), SignInStep::End(SignInEnd::Added(PATH.into())));
}

#[test]
fn another_clients_sign_in_is_not_this_one() {
    let mut wait = SignInWait::new(1, SignInRequest::default());
    wait.started(7, "https://login".into(), &nowhere);
    assert_eq!(wait.finished(8, sign_in::FAILED, "boom", "/", &nowhere), SignInStep::Wait);
}

#[test]
fn an_end_before_the_answer_is_kept_for_its_number() {
    let mut wait = SignInWait::new(1, SignInRequest::default());
    assert_eq!(wait.finished(8, sign_in::FAILED, "other", "/", &nowhere), SignInStep::Wait);
    assert_eq!(wait.finished(7, sign_in::CANCELLED, "", "/", &nowhere), SignInStep::Wait);
    assert_eq!(wait.started(7, "https://login".into(), &nowhere), SignInStep::End(SignInEnd::NotAdded(None)));
}

#[test]
fn each_outcome_says_its_words() {
    let end = |outcome: &str, message: &str| {
        let mut wait = SignInWait::new(1, SignInRequest::default());
        wait.started(7, "https://login".into(), &nowhere);
        wait.finished(7, outcome, message, "/", &nowhere)
    };
    assert_eq!(end(sign_in::CANCELLED, ""), SignInStep::End(SignInEnd::NotAdded(None)));
    assert_eq!(
        end(sign_in::ALREADY_ADDED, "Work"),
        SignInStep::End(SignInEnd::NotAdded(Some("This account is already added as Work.".into())))
    );
    assert_eq!(end(sign_in::FAILED, "timed out"), SignInStep::End(SignInEnd::NotAdded(Some("timed out".into()))));
    assert_eq!(end(sign_in::FAILED, ""), SignInStep::End(SignInEnd::NotAdded(Some("The account could not be added.".into()))));
}

#[test]
fn cancel_before_the_number_cancels_once_it_comes() {
    let mut wait = SignInWait::new(1, SignInRequest::default());
    assert_eq!(wait.cancel(), SignInStep::Wait);
    assert_eq!(wait.started(7, "https://login".into(), &nowhere), SignInStep::Cancel(7));
}

#[test]
fn cancel_with_a_number_cancels_it_and_a_failed_cancel_ends() {
    let mut wait = SignInWait::new(1, SignInRequest::default());
    wait.started(7, "https://login".into(), &nowhere);
    assert_eq!(wait.cancel(), SignInStep::Cancel(7));
    assert_eq!(wait.cancel_failed(7), SignInStep::End(SignInEnd::NotAdded(None)));
}

#[test]
fn cancel_after_signing_in_just_ends() {
    let mut wait = SignInWait::new(1, SignInRequest::default());
    wait.started(7, "https://login".into(), &nowhere);
    wait.finished(7, sign_in::SIGNED_IN, "Work", PATH, &nowhere);
    assert_eq!(wait.cancel(), SignInStep::End(SignInEnd::NotAdded(None)));
}

#[test]
fn a_failed_sign_in_says_why_unless_cancel_was_pressed() {
    let mut wait = SignInWait::new(1, SignInRequest::default());
    assert_eq!(wait.failed("no client id", ServiceBuild::Same), SignInStep::End(SignInEnd::NotAdded(Some("no client id".into()))));
    assert_eq!(wait.failed("", ServiceBuild::Same), SignInStep::End(SignInEnd::NotAdded(Some("The account could not be added.".into()))));
    wait.cancel();
    assert_eq!(wait.failed("no client id", ServiceBuild::Same), SignInStep::End(SignInEnd::NotAdded(None)));
}

/// A service of another build refuses the call in D-Bus words: the user is told to restart it.
#[test]
fn a_sign_in_a_service_of_another_build_refuses_says_to_restart_it() {
    let mut wait = SignInWait::new(1, SignInRequest::default());
    let step = wait.failed("Signature mismatch: got `(sss)`, expected `(ss)`", ServiceBuild::Other);
    assert!(
        matches!(&step, SignInStep::End(SignInEnd::NotAdded(Some(why))) if why.starts_with("The K1Drive service is another build") && why.contains("restart k1drived")),
        "{step:?}"
    );
}

#[test]
fn own_application_is_a_client_id_of_the_users() {
    assert!(!SignInWait::new(1, SignInRequest::default()).own_application());
    let request = SignInRequest { service: CloudService::OneDrive, registration: AppRegistration { client_id: "1234".into(), tenant: String::new(), secret: String::new(), ..AppRegistration::default() }, mode: "read-only".into() };
    assert!(SignInWait::new(1, request).own_application());
}

#[test]
fn the_service_stopping_ends_the_adding() {
    let wait = SignInWait::new(1, SignInRequest::default());
    assert!(matches!(wait.service_gone(), SignInStep::End(SignInEnd::NotAdded(Some(error))) if error.starts_with("The K1Drive service stopped")));
    let mut wait = SignInWait::new(1, SignInRequest::default());
    wait.cancel();
    assert_eq!(wait.service_gone(), SignInStep::End(SignInEnd::NotAdded(None)));
}
