use std::sync::Arc;

use super::*;

#[test]
fn a_request_is_counted_while_its_guard_is_held() {
    let requests = Arc::new(RestoreRequests::new());
    assert!(!requests.has_request_in_flight());
    let first = requests.begin();
    let second = requests.begin();
    assert!(requests.has_request_in_flight());
    drop(first);
    assert!(requests.has_request_in_flight(), "one is still in flight");
    drop(second);
    assert!(!requests.has_request_in_flight());
}
