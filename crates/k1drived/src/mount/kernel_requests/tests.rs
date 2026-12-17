//! The pure pieces of the kernel's interface and the requests it keeps for the kernel's
//! interrupt and the mount's stop. The requests themselves are tested under it
//! (`item_kernel_requests/tests.rs`); the session is the VM suite's.

use std::sync::{mpsc, Arc};
use std::time::{Duration, UNIX_EPOCH};

use fuser::{Errno, RenameFlags, TimeOrNow};

use super::*;
use crate::mount::item_fixture::ItemFixture;

#[test]
fn an_extended_attribute_is_answered_by_the_size_of_the_callers_buffer() {
    let cases = [
        // (the value's length, the buffer's size, the answer)
        (5, 0, Ok(XattrReply::Length(5))),
        (0, 0, Ok(XattrReply::Length(0))),
        (5, 4, Err(Errno::ERANGE)),
        (5, 5, Ok(XattrReply::Value)),
        (5, 64, Ok(XattrReply::Value)),
        (0, 8, Ok(XattrReply::Value)),
    ];
    for (value_length, size, reply) in cases {
        assert_eq!(decide_xattr_reply(value_length, size), reply, "a value of {value_length} into a buffer of {size}");
    }
}

#[test]
fn the_kernels_flags_of_a_rename_say_what_becomes_of_the_new_name() {
    let cases = [
        (RenameFlags::empty(), RenameMode::Replace),
        (RenameFlags::RENAME_NOREPLACE, RenameMode::NoReplace),
        (RenameFlags::RENAME_EXCHANGE, RenameMode::Exchange),
        // An exchange is refused below whatever else is asked with it.
        (RenameFlags::RENAME_EXCHANGE | RenameFlags::RENAME_NOREPLACE, RenameMode::Exchange),
    ];
    for (flags, mode) in cases {
        assert_eq!(to_rename_mode(flags), mode, "{flags:?}");
    }
}

#[test]
fn a_time_asked_of_setattr_is_in_whole_seconds_and_the_rest() {
    assert_eq!(to_unix_time(TimeOrNow::SpecificTime(UNIX_EPOCH + Duration::new(1_700_000_000, 123))), (1_700_000_000, 123));
    assert_eq!(to_unix_time(TimeOrNow::SpecificTime(UNIX_EPOCH)), (0, 0));
    assert_eq!(to_unix_time(TimeOrNow::SpecificTime(UNIX_EPOCH - Duration::from_secs(5))), (0, 0), "a time before 1970 is 0");
    assert!(to_unix_time(TimeOrNow::Now).0 > 1_700_000_000, "now is read from the clock");
}

/// How long a test waits for a request to be answered.
const ANSWER_WAIT: Duration = Duration::from_secs(5);

/// Starts, as request `number`, a wait that ends only when it is given up; the wait holds the
/// `Arc` answered while it runs, and what the request is answered comes through the receiver.
fn start_endless_wait(requests: &Arc<InterruptibleRequests>, runtime: &tokio::runtime::Handle, number: u64) -> (mpsc::Receiver<Result<(), Errno>>, Arc<()>) {
    let held = Arc::new(());
    let in_wait = Arc::clone(&held);
    let (answered, answer) = mpsc::channel();
    let wait = async move {
        let _held = in_wait;
        std::future::pending::<Result<(), Errno>>().await
    };
    requests.start(runtime, number, wait, move |answer| {
        let _ = answered.send(answer);
    });
    (answer, held)
}

fn kept_count(requests: &InterruptibleRequests) -> usize {
    crate::panic::lock(&requests.0).by_number.len()
}

#[test]
fn the_kernels_interrupt_gives_up_the_wait_of_its_request_with_eintr_and_no_other() {
    let fixture = ItemFixture::new();
    let runtime = fixture.runtime();
    let requests = Arc::new(InterruptibleRequests::default());
    let (first, _) = start_endless_wait(&requests, &runtime, 1);
    let (second, _) = start_endless_wait(&requests, &runtime, 2);

    assert_eq!(requests.interrupt(1), Ok(()), "a request that waits");
    assert_eq!(requests.interrupt(7), Ok(()), "a request that waits for nothing here");

    assert_eq!(first.recv_timeout(ANSWER_WAIT), Ok(Err(Errno::EINTR)), "request 1 is answered EINTR");
    assert_eq!(kept_count(&requests), 1, "request 2 still waits");
    assert_eq!(requests.interrupt(1), Ok(()), "an interrupt of a request that was answered");
    assert!(second.try_recv().is_err(), "and is not answered");
    requests.stop();
}

#[test]
fn a_request_whose_wait_ended_is_answered_what_it_gave_and_kept_no_more() {
    let fixture = ItemFixture::new();
    let requests = Arc::new(InterruptibleRequests::default());
    let (answered, answer) = mpsc::channel();

    requests.start(&fixture.runtime(), 3, async { Ok(5) }, move |answer| {
        let _ = answered.send(answer);
    });

    assert_eq!(answer.recv_timeout(ANSWER_WAIT), Ok(Ok(5)));
    assert_eq!(kept_count(&requests), 0);
    assert_eq!(requests.interrupt(3), Ok(()), "an interrupt that comes late gives up nothing");
}

#[test]
fn a_stop_gives_up_every_wait_with_eio_and_each_one_started_after_it() {
    let fixture = ItemFixture::new();
    let runtime = fixture.runtime();
    let requests = Arc::new(InterruptibleRequests::default());
    let (first, first_held) = start_endless_wait(&requests, &runtime, 1);
    let (second, second_held) = start_endless_wait(&requests, &runtime, 2);

    requests.stop();

    assert_eq!(first.recv_timeout(ANSWER_WAIT), Ok(Err(Errno::EIO)));
    assert_eq!(second.recv_timeout(ANSWER_WAIT), Ok(Err(Errno::EIO)));
    assert_eq!((Arc::strong_count(&first_held), Arc::strong_count(&second_held)), (1, 1), "what the waits held is let go");
    assert_eq!(kept_count(&requests), 0);

    // The session's threads answer until the unmount: a request that waits now is given up at once.
    let (late, late_held) = start_endless_wait(&requests, &runtime, 3);
    assert_eq!(late.recv_timeout(ANSWER_WAIT), Ok(Err(Errno::EIO)));
    assert_eq!(Arc::strong_count(&late_held), 1);
    assert_eq!(kept_count(&requests), 0, "and is not kept");
}
