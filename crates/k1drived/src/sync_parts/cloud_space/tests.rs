use std::sync::Arc;
use std::time::Duration;

use k1drive_onedrive::drive::{DriveClient, RetryPolicy};
use k1drive_onedrive::OneDrive;
use k1drive_oauth::token::StaticToken;
use k1drive_proxy::http_client::HttpClient;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::*;

const NOW: i64 = 1_700_000_000;
const GIBIBYTE: u64 = 1 << 30;
const MEBIBYTE: u64 = 1 << 20;

fn quota(remaining: Option<u64>, state: &str) -> CloudQuota {
    CloudQuota { total: 10 * GIBIBYTE, used: 0, remaining, state: QuotaState::parse(state), ..CloudQuota::default() }
}

fn space() -> CloudSpace {
    CloudSpace::new(Quota::detached())
}

/// What the account's quota says is left, and when it was read.
fn read_account_quota(space: &CloudSpace) -> (u64, i64) {
    let figures = space.quota.state().get().quota;
    (figures.remaining, figures.read_at)
}

/// A drive whose quota answers `status` with `quota`, and is asked `times` times.
async fn drive(status: u16, quota: serde_json::Value, times: u64) -> (MockServer, OneDrive) {
    let server = MockServer::start().await;
    Mock::given(method("GET")).and(path("/me/drive")).respond_with(ResponseTemplate::new(status).set_body_json(serde_json::json!({ "id": "drive", "quota": quota }))).expect(times).mount(&server).await;
    let retry = RetryPolicy { attempts: 1, default_wait: Duration::from_millis(1), max_wait: Duration::from_millis(1) };
    let client = DriveClient::new(url::Url::parse(&format!("{}/", server.uri())).unwrap(), Arc::new(StaticToken::new("T")), &HttpClient::direct()).with_retry(retry);
    (server, OneDrive::new(client))
}

#[test]
fn a_quota_that_says_exceeded_or_less_than_a_mebibyte_left_is_full() {
    assert_eq!(decide_is_full(&quota(Some(5 * GIBIBYTE), "exceeded")), Some(true));
    assert_eq!(decide_is_full(&quota(None, "exceeded")), Some(true));
    assert_eq!(decide_is_full(&quota(Some(MEBIBYTE - 1), "critical")), Some(true));
    assert_eq!(decide_is_full(&quota(Some(0), "")), Some(true));
    assert_eq!(decide_is_full(&quota(Some(MEBIBYTE), "critical")), Some(false));
    assert_eq!(decide_is_full(&quota(None, "normal")), Some(false));
    assert_eq!(decide_is_full(&quota(None, "")), None, "no remaining and no state say nothing");
    assert_eq!(decide_is_full(&quota(None, "unlimited")), Some(false), "a drive with no limit is never full");
}

#[test]
fn a_quota_that_says_nothing_of_the_space_changes_nothing() {
    let space = space();
    assert!(!space.is_full() && space.find_next_read().is_none(), "not full, nothing read yet");
    assert_eq!(space.apply_quota(&quota(None, ""), NOW), SpaceChange::NotKnown);
    assert!(!space.is_full() && space.find_next_read().is_none());
    assert_eq!(read_account_quota(&space), (0, 0), "nothing of it is written to the account's quota");
    // Nor when the cloud is full.
    assert_eq!(space.apply_quota(&quota(Some(0), "exceeded"), NOW), SpaceChange::Full);
    assert_eq!(space.apply_quota(&quota(None, ""), NOW + 60), SpaceChange::NotKnown);
    assert!(space.is_full());
    assert_eq!(space.find_next_read(), Some(NOW + 30 * 60));
}

#[test]
fn a_quota_read_with_space_again_ends_full_and_says_how_much_is_free() {
    let space = space();
    assert_eq!(space.apply_quota(&quota(Some(MEBIBYTE - 1), "critical"), NOW), SpaceChange::Full);
    assert!(space.is_full());
    assert_eq!(space.find_next_read(), Some(NOW + 30 * 60), "read again every 30 minutes while full");
    assert_eq!(read_account_quota(&space), (MEBIBYTE - 1, NOW), "the read is the account's quota's too");
    assert_eq!(space.apply_quota(&quota(Some(0), "exceeded"), NOW + 60), SpaceChange::Full);
    assert_eq!(space.find_next_read(), Some(NOW + 60 + 30 * 60));
    assert_eq!(space.apply_quota(&quota(Some(3 * GIBIBYTE), "normal"), NOW + 120), SpaceChange::HasSpace { free_space: 3 * GIBIBYTE });
    assert!(!space.is_full());
    // A file may still wait as too big for what is free: the next read stays set.
    assert_eq!(space.find_next_read(), Some(NOW + 120 + 30 * 60));
    assert_eq!(space.apply_quota(&quota(Some(4 * GIBIBYTE), "normal"), NOW + 180), SpaceChange::HasSpace { free_space: 4 * GIBIBYTE });
    // A drive that was never full and refused nothing is not read by itself.
    let space = self::space();
    assert_eq!(space.apply_quota(&quota(Some(GIBIBYTE), "normal"), NOW), SpaceChange::HasSpace { free_space: GIBIBYTE });
    assert_eq!(space.find_next_read(), None);
}

/// Graph gives work accounts quotas below 0: such a figure says nothing of the space, and read as
/// none left it would hold every upload of the account (#412).
#[tokio::test]
async fn a_drive_whose_quota_is_all_below_0_is_not_full_unless_its_state_says_so() {
    for (state, change, is_full) in [(None, SpaceChange::NotKnown, false), (Some("normal"), SpaceChange::HasSpace { free_space: 0 }, false), (Some("exceeded"), SpaceChange::Full, true)] {
        let (_server, drive) = drive(200, serde_json::json!({ "total": -1, "used": -1, "remaining": -1, "state": state }), 1).await;
        let space = space();
        assert_eq!(space.apply_quota(&drive.read_quota().await.unwrap(), NOW), change, "{state:?}");
        assert_eq!(space.is_full(), is_full, "{state:?}");
    }
}

#[tokio::test]
async fn a_507_with_space_left_is_the_files_own_refusal_and_not_a_full_cloud() {
    let (_server, drive) = drive(200, serde_json::json!({ "total": 10 * GIBIBYTE, "used": 7 * GIBIBYTE, "remaining": 3 * GIBIBYTE, "state": "normal" }), 1).await;
    let space = space();
    assert_eq!(space.refuse_for_space(&drive, 5 * GIBIBYTE, NOW).await, StepRefusal::NoSpace { free_space: Some(3 * GIBIBYTE) });
    assert!(!space.is_full(), "the file alone is too big");
    assert_eq!(space.find_next_read(), Some(NOW + 30 * 60), "read again while a file waits as too big");
    assert_eq!(read_account_quota(&space), (3 * GIBIBYTE, NOW));
}

#[tokio::test]
async fn a_507_with_no_space_left_makes_cloud_full() {
    let (_server, drive) = drive(200, serde_json::json!({ "total": 10 * GIBIBYTE, "used": 10 * GIBIBYTE, "remaining": 0, "state": "exceeded" }), 1).await;
    let space = space();
    assert_eq!(space.refuse_for_space(&drive, 1000, NOW).await, StepRefusal::NoSpace { free_space: None });
    assert!(space.is_full());
    assert_eq!(space.find_next_read(), Some(NOW + 30 * 60));
}

#[tokio::test]
async fn a_507_whose_quota_cannot_be_read_counts_as_a_full_cloud() {
    let (_server, drive) = drive(404, serde_json::json!({}), 1).await;
    let space = space();
    assert_eq!(space.refuse_for_space(&drive, 1000, NOW).await, StepRefusal::NoSpace { free_space: None }, "OneDrive just said so");
    assert!(space.is_full());
    assert_eq!(space.find_next_read(), Some(NOW + 30 * 60), "and the next read decides");
    // A quota that says nothing of the space is none either.
    let (_server, drive) = self::drive(200, serde_json::json!({ "total": 10 * GIBIBYTE }), 1).await;
    let space = self::space();
    assert_eq!(space.refuse_for_space(&drive, 1000, NOW).await, StepRefusal::NoSpace { free_space: None });
    assert!(space.is_full());
}

/// Refusals of steps that run together cost one request.
#[tokio::test]
async fn a_quota_read_less_than_ten_seconds_ago_answers_another_507() {
    let (_server, drive) = drive(200, serde_json::json!({ "total": 10 * GIBIBYTE, "used": 7 * GIBIBYTE, "remaining": 3 * GIBIBYTE, "state": "normal" }), 1).await;
    let space = space();
    let now = crate::clock::unix_now();
    assert_eq!(space.refuse_for_space(&drive, 5 * GIBIBYTE, now).await, StepRefusal::NoSpace { free_space: Some(3 * GIBIBYTE) });
    assert_eq!(space.refuse_for_space(&drive, 4 * GIBIBYTE, now).await, StepRefusal::NoSpace { free_space: Some(3 * GIBIBYTE) });
    // The account's own read of a moment ago is used likewise.
    let (_server, unasked) = self::drive(200, serde_json::json!({}), 0).await;
    let space = self::space();
    space.quota.read_at(&quota(Some(0), "exceeded"), now);
    assert_eq!(space.refuse_for_space(&unasked, 1000, now).await, StepRefusal::NoSpace { free_space: None });
    assert!(space.is_full());
}

#[test]
fn what_is_free_is_what_the_last_quota_applied_said_less_what_went_up_since() {
    let space = space();
    assert_eq!(space.find_free_space(), None, "before any quota was applied");
    // The account's own figures are not this folder's to go by before it applied a quota.
    space.quota.read_at(&quota(Some(7 * GIBIBYTE), "normal"), NOW);
    assert_eq!(space.find_free_space(), None);
    assert_eq!(space.apply_quota(&quota(None, ""), NOW), SpaceChange::NotKnown);
    assert_eq!(space.find_free_space(), None, "a quota that says nothing of the space is none applied");

    assert_eq!(space.apply_quota(&quota(Some(5 * GIBIBYTE), "normal"), NOW), SpaceChange::HasSpace { free_space: 5 * GIBIBYTE });
    assert_eq!(space.find_free_space(), Some(5 * GIBIBYTE));
    space.count_uploaded(GIBIBYTE);
    assert_eq!(space.find_free_space(), Some(4 * GIBIBYTE), "less what was uploaded since");

    // Full: none, whatever the figure; with space again, that read's.
    assert_eq!(space.apply_quota(&quota(Some(3 * GIBIBYTE), "exceeded"), NOW + 60), SpaceChange::Full);
    assert_eq!(space.find_free_space(), None);
    assert_eq!(space.apply_quota(&quota(Some(2 * GIBIBYTE), "normal"), NOW + 120), SpaceChange::HasSpace { free_space: 2 * GIBIBYTE });
    assert_eq!(space.find_free_space(), Some(2 * GIBIBYTE));
}

/// A read with a state and no `remaining` after one that said 5 GiB.
#[test]
fn a_quota_with_a_state_and_no_remaining_leaves_nothing_free_to_fit_into() {
    let space = space();
    space.apply_quota(&quota(Some(5 * GIBIBYTE), "normal"), NOW);
    assert_eq!(space.apply_quota(&quota(None, "nearing"), NOW + 60), SpaceChange::HasSpace { free_space: 0 });
    assert_eq!(read_account_quota(&space), (5 * GIBIBYTE, NOW + 60), "the account's figure stays what the read before said");
    assert_eq!(space.find_free_space(), Some(0), "and is not what this read said: nothing that waits is taken to fit");
    // The next read that says what is left is gone by again.
    space.apply_quota(&quota(Some(GIBIBYTE), "nearing"), NOW + 120);
    assert_eq!(space.find_free_space(), Some(GIBIBYTE));
}

#[tokio::test]
async fn what_is_free_after_a_507_is_what_the_read_it_made_said() {
    let (_server, drive) = drive(200, serde_json::json!({ "total": 10 * GIBIBYTE, "used": 0, "remaining": 2 * GIBIBYTE, "state": "normal" }), 1).await;
    let space = space();
    assert_eq!(space.refuse_for_space(&drive, 3 * GIBIBYTE, NOW).await, StepRefusal::NoSpace { free_space: Some(2 * GIBIBYTE) });
    assert_eq!(space.find_free_space(), Some(2 * GIBIBYTE), "the file alone was too big");
    // A 507 with a quota that cannot be read makes the cloud full: nothing is free.
    let (_server, drive) = self::drive(404, serde_json::json!({}), 1).await;
    let space = self::space();
    assert_eq!(space.refuse_for_space(&drive, 3 * GIBIBYTE, NOW).await, StepRefusal::NoSpace { free_space: None });
    assert_eq!(space.find_free_space(), None);
}

#[test]
fn a_refresh_reads_the_quota_and_a_due_read_waits_after_one_that_failed() {
    let (retry_wait, now) = (60, 1_000);
    assert!(!decide_is_quota_read(false, None, None, retry_wait, now), "never full: nothing is due");
    assert!(decide_is_quota_read(true, None, None, retry_wait, now), "a refresh reads it");
    assert!(decide_is_quota_read(true, Some(now + 500), Some(now - 1), retry_wait, now), "a refresh reads it whatever was read before");
    assert!(!decide_is_quota_read(false, Some(now + 1), None, retry_wait, now), "the next read is still to come");
    assert!(decide_is_quota_read(false, Some(now), None, retry_wait, now), "the next read is due");
    assert!(!decide_is_quota_read(false, Some(now - 10), Some(now - 59), retry_wait, now), "a due read that failed is not asked again at once");
    assert!(decide_is_quota_read(false, Some(now - 10), Some(now - 60), retry_wait, now));
}

/// The plan's task's own read: a due read that failed, or said nothing of the space, is
/// not asked again for a minute, and the timer wakes for it then; a refresh reads at once.
#[test]
fn an_own_read_that_failed_holds_a_due_read_a_minute_and_a_refresh_reads_at_once() {
    let space = space();
    assert!(!space.is_own_read_due(false, NOW), "never full: nothing is due");
    assert_eq!(space.find_next_read_try(NOW), None, "and the timer has nothing to wake for");
    assert!(space.is_own_read_due(true, NOW), "a refresh reads it");

    assert_eq!(space.apply_quota(&quota(Some(0), "exceeded"), NOW), SpaceChange::Full);
    assert!(!space.is_own_read_due(false, NOW + 30 * 60 - 1));
    assert_eq!(space.find_next_read_try(NOW), Some(NOW + 30 * 60), "the next read, still to come");
    let due = NOW + 30 * 60;
    assert!(space.is_own_read_due(false, due), "the next read is due");

    // It could not be read: the next is a minute on, and so is the timer's.
    assert_eq!(space.apply_own_read(None, due), None);
    assert!(!space.is_own_read_due(false, due + 59), "not again at once");
    assert_eq!(space.find_next_read_try(due), Some(due + 60));
    assert!(space.is_own_read_due(true, due + 1), "a refresh reads all the same");
    assert!(space.is_own_read_due(false, due + 60));
    // One that says nothing of the space waits likewise.
    assert_eq!(space.apply_own_read(Some(&quota(None, "")), due + 60), None);
    assert!(!space.is_own_read_due(false, due + 119));
    assert!(space.is_own_read_due(false, due + 120));
}

/// An own read that says the cloud has space answers what is free, ends the wait after a
/// failed one, and keeps the next read while a file may wait as too big; one that says
/// the cloud is full answers nothing.
#[test]
fn an_own_read_with_space_answers_what_is_free_and_ends_the_wait() {
    let space = space();
    assert_eq!(space.apply_own_read(Some(&quota(Some(0), "exceeded")), NOW), None, "full: nothing fits");
    assert!(space.is_full());
    assert_eq!(space.apply_own_read(None, NOW + 30 * 60), None);
    assert_eq!(space.apply_own_read(Some(&quota(Some(3 * GIBIBYTE), "normal")), NOW + 31 * 60), Some(3 * GIBIBYTE));
    assert!(!space.is_full());
    assert_eq!(read_account_quota(&space), (3 * GIBIBYTE, NOW + 31 * 60), "applied as any read");
    let next = NOW + 31 * 60 + 30 * 60;
    assert_eq!(space.find_next_read_try(NOW + 31 * 60), Some(next));
    assert!(space.is_own_read_due(false, next), "no failed read holds it any more");
}
