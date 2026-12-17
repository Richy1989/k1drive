use std::time::Duration;

use k1drive_cloud::{CloudError, ContentNotRead};

use super::*;

fn transient(detail: &str) -> RefusedRequest {
    RefusedRequest::Settled(StepRefusal::Transient { detail: detail.to_owned() })
}

fn lost(detail: &str) -> RefusedRequest {
    RefusedRequest::AnswerLost { detail: detail.to_owned() }
}

#[test]
fn a_taken_name_a_changed_item_a_missing_item_and_an_ended_session_are_the_steps_to_look_at() {
    let cases = [
        (CloudError::NameTaken, RefusedRequest::NameExists),
        (CloudError::ItemChanged, RefusedRequest::Changed),
        (CloudError::NotFound, RefusedRequest::NotFound),
        (CloudError::UploadSessionEnded, RefusedRequest::SessionGone),
        (CloudError::NoSpace, RefusedRequest::NoSpace),
    ];
    for (error, expected) in cases {
        assert_eq!(decide_refusal(&error), expected, "{error:?}");
    }
}

#[test]
fn a_refusal_that_is_certain_is_settled_at_once_as_its_case() {
    let cases = [
        (CloudError::Throttled { retry_after: Some(Duration::from_secs(7)) }, StepRefusal::Throttled { retry_after: Some(Duration::from_secs(7)) }),
        (CloudError::Throttled { retry_after: None }, StepRefusal::Throttled { retry_after: None }),
        (CloudError::Locked, StepRefusal::Locked),
        (CloudError::Forbidden, StepRefusal::Forbidden),
        (CloudError::TooLarge, StepRefusal::TooLarge),
        (CloudError::Refused("the name is not allowed".into()), StepRefusal::RefusedForGood { message: "the name is not allowed".to_owned() }),
        (CloudError::SignedOut, StepRefusal::SignedOut),
    ];
    for (error, expected) in cases {
        assert_eq!(decide_refusal(&error), RefusedRequest::Settled(expected), "{error:?}");
    }
}

/// `Transient` says nothing certain; `Failed` is a certain answer that nothing changed, as
/// is what a write is never answered with.
#[test]
fn a_transient_answer_is_an_answer_lost_and_a_failed_one_is_settled_as_transient() {
    assert_eq!(decide_refusal(&CloudError::Transient("x".into())), lost("x"));
    assert_eq!(decide_refusal(&CloudError::Failed("x".into())), transient("x"));
    assert!(matches!(decide_refusal(&CloudError::ChangeFeedExpired), RefusedRequest::Settled(StepRefusal::Transient { .. })));
    assert!(matches!(decide_refusal(&CloudError::Unsupported), RefusedRequest::Settled(StepRefusal::Transient { .. })));
}

#[test]
fn the_text_of_a_lost_answer_carries_no_address() {
    let error = CloudError::Transient("cannot reach https://graph.microsoft.com/v1.0/me/drive?x=1 now, nor http://a.b/c".into());
    assert_eq!(decide_refusal(&error), lost("cannot reach <url> now, nor <url>"));
    assert_eq!(decide_refusal(&CloudError::Failed("no address here".into())), transient("no address here"));
}

/// Where a taken name, a changed item, a missing item, a gone session and a lack of space
/// mean nothing of their own, each is said as it is and tried again; a lost answer is
/// `Transient` at once, and what is settled stays what it is.
#[test]
fn a_plain_refusal_is_the_settled_one_and_transient_for_all_else() {
    for error in [CloudError::NameTaken, CloudError::ItemChanged, CloudError::NotFound, CloudError::UploadSessionEnded, CloudError::NoSpace, CloudError::UploadPartNotRead(ContentNotRead::Changed)] {
        assert!(matches!(decide_plain_refusal(&error), StepRefusal::Transient { .. }), "{error:?}");
    }
    assert_eq!(decide_plain_refusal(&CloudError::Transient("the network".into())), StepRefusal::Transient { detail: "the network".to_owned() });
    assert_eq!(decide_plain_refusal(&CloudError::Locked), StepRefusal::Locked);
    assert_eq!(decide_plain_refusal(&CloudError::Forbidden), StepRefusal::Forbidden);
    assert_eq!(decide_plain_refusal(&CloudError::SignedOut), StepRefusal::SignedOut);
    assert_eq!(decide_plain_refusal(&CloudError::Throttled { retry_after: None }), StepRefusal::Throttled { retry_after: None });
}

#[test]
fn a_failed_read_is_read_as_the_refusal_of_its_error() {
    assert_eq!(decide_read_refusal(CloudError::SignedOut), StepRefusal::SignedOut);
    assert_eq!(decide_read_refusal(CloudError::Transient("the network".into())), StepRefusal::Transient { detail: "the network".to_owned() });
    assert_eq!(decide_read_refusal(CloudError::Failed("rejected".into())), StepRefusal::Transient { detail: "rejected".to_owned() });
    assert!(matches!(decide_read_refusal(CloudError::ChangeFeedExpired), StepRefusal::Transient { .. }));
}

#[test]
fn a_part_not_read_is_refused_with_why() {
    for why in [ContentNotRead::Changed, ContentNotRead::Failed { errno: 5 }, ContentNotRead::Ended] {
        assert_eq!(decide_refusal(&CloudError::UploadPartNotRead(why)), RefusedRequest::ContentNotRead(why));
    }
}
