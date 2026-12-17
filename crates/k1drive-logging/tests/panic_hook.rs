//! The panic hook, alone in a test binary, since a hook is the process's.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use tracing::field::{Field, Visit};
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::filter::filter_fn;
use tracing_subscriber::layer::{Context, SubscriberExt};
use tracing_subscriber::Layer;

/// How many panics the hook before `set_panic_hook` was given.
static GIVEN_TO_THE_HOOK_BEFORE: AtomicUsize = AtomicUsize::new(0);

/// Each event's level, target and message.
#[derive(Clone, Default)]
struct Recorded(Arc<Mutex<Vec<(Level, String, String)>>>);

impl<S: Subscriber> Layer<S> for Recorded {
    fn on_event(&self, event: &Event<'_>, _context: Context<'_, S>) {
        let mut message = Message::default();
        event.record(&mut message);
        self.0.lock().unwrap().push((*event.metadata().level(), event.metadata().target().to_owned(), message.0));
    }
}

#[derive(Default)]
struct Message(String);

impl Visit for Message {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            self.0 = format!("{value:?}");
        }
    }
}

#[test]
fn a_panic_is_one_line_at_error_and_without_the_log_goes_to_the_hook_before() {
    std::panic::set_hook(Box::new(|_| {
        GIVEN_TO_THE_HOOK_BEFORE.fetch_add(1, Ordering::SeqCst);
    }));
    k1drive_logging::set_panic_hook();

    let recorded = Recorded::default();
    tracing::subscriber::with_default(tracing_subscriber::registry().with(recorded.clone()), || {
        std::panic::catch_unwind(|| panic!("the row of item {} is gone", 7)).unwrap_err();
    });
    let events = recorded.0.lock().unwrap().clone();
    let [(level, target, message)] = events.as_slice() else { panic!("one event: {events:?}") };
    assert_eq!((*level, target.as_str()), (Level::ERROR, "k1drive_panic"));
    assert!(message.starts_with("thread '"), "{message}");
    assert!(message.contains(" panicked at ") && message.contains("panic_hook.rs:"), "{message}");
    assert!(message.contains(": the row of item 7 is gone"), "{message}");
    assert_eq!(GIVEN_TO_THE_HOOK_BEFORE.load(Ordering::SeqCst), 0);

    // The panic's event off: the hook before writes it.
    let recorded = Recorded::default();
    let without_panics = recorded.clone().with_filter(filter_fn(|metadata| metadata.target() != "k1drive_panic"));
    tracing::subscriber::with_default(tracing_subscriber::registry().with(without_panics), || {
        std::panic::catch_unwind(|| panic!("a second one")).unwrap_err();
    });
    assert!(recorded.0.lock().unwrap().is_empty());
    assert_eq!(GIVEN_TO_THE_HOOK_BEFORE.load(Ordering::SeqCst), 1);
}
