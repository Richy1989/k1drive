use std::sync::Mutex;

use super::*;

fn quota(total: u64, used: u64, remaining: Option<u64>, state: &str) -> CloudQuota {
    CloudQuota { total, used, remaining, state: QuotaState::parse(state), ..CloudQuota::default() }
}

/// A read replaces what it gives and keeps the rest; an upload comes off what is left
/// and onto what is used, but only once a read has said what is left.
#[test]
fn a_read_replaces_what_it_gives_and_uploads_move_the_figures() {
    let kept: Arc<Mutex<Vec<QuotaFigures>>> = Arc::default();
    let log = Arc::clone(&kept);
    let q = Quota::new(
        StateHandle::new(AccountSnapshot::default()),
        Some(Arc::new(move |s: &AccountSnapshot| {
            log.lock().unwrap().push(s.quota.clone())
        })),
    );
    q.uploaded(10);
    assert_eq!(q.state().get().quota, QuotaFigures::default(), "nothing read yet");

    q.read(&quota(100, 40, Some(60), "normal"));
    q.uploaded(10);
    let s = q.state().get().quota;
    assert_eq!((s.used, s.total, s.remaining, s.state.as_str()), (50, 100, 50, "normal"));

    q.read(&quota(0, 0, None, "nearing"));
    let s = q.state().get().quota;
    assert_eq!((s.used, s.total, s.remaining, s.state.as_str()), (50, 100, 50, "nearing"));
    let read = CloudQuota { in_recycle_bin: Some(0), in_other_services: Some(0), ..quota(100, 50, Some(50), "nearing") };
    assert_eq!(q.read_within(10), Some(read));
    assert_eq!(kept.lock().unwrap().len(), 2, "kept at each read, not at each upload");
}

/// A drive with no limit gives no total: what it uses is taken all the same, and it is said to
/// be unlimited.
#[test]
fn a_drive_with_no_limit_has_its_used_space_read_without_a_total() {
    let q = Quota::new(StateHandle::new(AccountSnapshot::default()), None);
    q.read(&quota(0, 40, None, "unlimited"));
    let s = q.state().get().quota;
    assert_eq!((s.used, s.total, s.state.as_str()), (40, 0, "unlimited"));
}

/// The recycle bin and the other services are taken from a read that gives them. Through one
/// that does not, the other services are kept and the recycle bin is empty.
#[test]
fn a_read_that_does_not_say_the_recycle_bin_empties_it_and_keeps_the_other_services() {
    let q = Quota::new(StateHandle::new(AccountSnapshot::default()), None);
    q.read(&CloudQuota { in_recycle_bin: Some(7), in_other_services: Some(9), ..quota(100, 40, Some(60), "normal") });
    let s = q.state().get().quota;
    assert_eq!((s.in_recycle_bin, s.in_other_services), (7, 9));
    q.read(&quota(100, 41, Some(59), "normal"));
    let s = q.state().get().quota;
    assert_eq!((s.used, s.in_recycle_bin, s.in_other_services), (41, 0, 9));
}
