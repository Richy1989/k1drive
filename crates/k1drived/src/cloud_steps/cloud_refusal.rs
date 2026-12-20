//! A refusal of the cloud, by what a step does about it.
//!
//! **State owned:** none: pure functions.
//!
//! **Answers for:** a step that the cloud refuses decides nothing (`docs/design/sync.md`
//! §7.3): the outcome typed, and nothing written. Which answer of a service is which
//! `CloudError` is its implementation's (`docs/design/cloud-services.md` §3.4).
//!
//! **Tested without the rest**, a test per case of `CloudError`:
// test: a_taken_name_a_changed_item_a_missing_item_and_an_ended_session_are_the_steps_to_look_at
// test: a_refusal_that_is_certain_is_settled_at_once_as_its_case
// test: a_transient_answer_is_an_answer_lost_and_a_failed_one_is_settled_as_transient
// test: the_text_of_a_lost_answer_carries_no_address
// test: a_plain_refusal_is_the_settled_one_and_transient_for_all_else
// test: a_failed_read_is_read_as_the_refusal_of_its_error
// test: a_part_not_read_is_refused_with_why

use k1drive_cloud::{CloudError, ContentNotRead};

use crate::sync_parts::step_outcome::StepRefusal;

/// What a refused request leaves the step to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RefusedRequest {
    /// The name is taken: the step asks who holds it (`name_holders`).
    NameExists,
    /// The item is not as the guard said: the step asks once whether its own earlier
    /// request went through (`lost_answers`), and otherwise answers `ItemChanged`.
    Changed,
    /// The item or the directory, by which the request named, is not there.
    NotFound,
    /// The upload session is gone (`content_upload` asks whether the content is there).
    SessionGone,
    /// No space: the quota is read (`CloudSpace::refuse_for_space`, by the content upload
    /// for a content and by the runner for any other request).
    NoSpace,
    /// `CloudError::Transient`: nothing says whether the request reached the cloud. A step
    /// whose request changes the cloud reads once what became of it
    /// (`LostAnswers::read_request_outcome`); when that read says nothing certain either —
    /// the network is down — the step ends `StepRefusal::Transient { detail }` with its
    /// record standing (`k1drive_tree::RequestRecord`), which keeps the item and its
    /// destination busy until the record is settled (`LostAnswers::settle_lost_answer`). A
    /// request that only reads answers `Transient` at once.
    AnswerLost { detail: String },
    /// The content of a part could not be read, and the part was given up before its end:
    /// the local file's, which the upload answers (`content_upload`), not the cloud's.
    ContentNotRead(ContentNotRead),
    /// Nothing more to look at: the answer of the step.
    Settled(StepRefusal),
}

/// What `error` leaves a step to do. Pure. Settled at once: `Throttled`, `Locked`,
/// `Forbidden`, `TooLarge`, `Refused` as `RefusedForGood` with the service's message, a
/// signed-out account `SignedOut`, and `Failed` — a certain answer that the request changed
/// nothing — `Transient { detail }`, as is what a write is never answered with (an expired
/// change feed, a request the service does not offer). The text of a lost answer is kept
/// without any address in it (`remove_addresses`).
pub(crate) fn decide_refusal(error: &CloudError) -> RefusedRequest {
    match error {
        CloudError::ItemChanged => RefusedRequest::Changed,
        CloudError::NameTaken => RefusedRequest::NameExists,
        CloudError::NotFound => RefusedRequest::NotFound,
        CloudError::UploadSessionEnded => RefusedRequest::SessionGone,
        CloudError::NoSpace => RefusedRequest::NoSpace,
        CloudError::Throttled { retry_after } => RefusedRequest::Settled(StepRefusal::Throttled { retry_after: *retry_after }),
        CloudError::Locked => RefusedRequest::Settled(StepRefusal::Locked),
        CloudError::Forbidden => RefusedRequest::Settled(StepRefusal::Forbidden),
        CloudError::TooLarge => RefusedRequest::Settled(StepRefusal::TooLarge),
        CloudError::Refused(message) => RefusedRequest::Settled(StepRefusal::RefusedForGood { message: message.clone() }),
        CloudError::SignedOut => RefusedRequest::Settled(StepRefusal::SignedOut),
        CloudError::Transient(detail) => RefusedRequest::AnswerLost { detail: remove_addresses(detail) },
        CloudError::Failed(detail) => RefusedRequest::Settled(StepRefusal::Transient { detail: remove_addresses(detail) }),
        CloudError::ChangeFeedExpired | CloudError::ServerRestored | CloudError::Unsupported => RefusedRequest::Settled(StepRefusal::Transient { detail: error.to_string() }),
        CloudError::UploadPartNotRead(why) => RefusedRequest::ContentNotRead(*why),
    }
}

/// What a refusal leaves a step to answer where a taken name, a changed item, a missing
/// item, a gone session, a lack of space and a part not read have no meaning of their own for the request:
/// a read, a cancel, a removal of a leftover. A lost answer is `StepRefusal::Transient`
/// at once: such a request is asked again whatever became of it. Pure.
pub(crate) fn decide_plain_refusal(error: &CloudError) -> StepRefusal {
    match decide_refusal(error) {
        RefusedRequest::Settled(refusal) => refusal,
        RefusedRequest::AnswerLost { detail } => StepRefusal::Transient { detail },
        // Said as it is, and tried again.
        refused @ (RefusedRequest::NameExists | RefusedRequest::Changed | RefusedRequest::NotFound | RefusedRequest::SessionGone | RefusedRequest::NoSpace | RefusedRequest::ContentNotRead(_)) => {
            StepRefusal::Transient { detail: format!("the cloud answered {refused:?}") }
        }
    }
}

/// What a READ of the cloud that failed leaves a step to answer: [`decide_plain_refusal`]
/// of the error. `CloudError::NotFound` is not asked here: it is the read's answer
/// "nothing is there". Pure.
pub(crate) fn decide_read_refusal(error: CloudError) -> StepRefusal {
    decide_plain_refusal(&error)
}

/// `text` with every `http://…` and `https://…` cut out, up to the next whitespace: the
/// journal and the bus get no address.
fn remove_addresses(text: &str) -> String {
    let mut cleaned = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = [rest.find("http://"), rest.find("https://")].into_iter().flatten().min() {
        cleaned.push_str(&rest[..at]);
        cleaned.push_str("<url>");
        rest = &rest[at..];
        rest = &rest[rest.find(char::is_whitespace).unwrap_or(rest.len())..];
    }
    cleaned.push_str(rest);
    cleaned
}

#[cfg(test)]
mod tests;
