use super::{free_up_why, FREE_UP_WHY, NOT_IN_SERVICE, OPEN_ONLINE};
use crate::files::{entry, Operation};
use crate::{pieces, Client};

/// A tooltip of free-up is a whole sentence with no place to fill, and the refusal it speaks for has a sentence of the
/// plugin's for a free-up; the words of "Open in …" have the service's name alone.
#[test]
fn the_tooltips_are_whole_and_stand_beside_a_refusals_sentence() {
    let whole = |tooltip: &str| {
        assert!(tooltip.starts_with(char::is_uppercase) && tooltip.ends_with('.') && !tooltip.contains('%'), "{tooltip}");
        assert!(pieces(tooltip).iter().all(|piece| piece.is_ok()), "{tooltip}");
    };
    for text in &FREE_UP_WHY {
        whole(text.tooltip);
        assert_eq!(free_up_why(text.why), Some(text.tooltip));
        if let Some(refusal) = &text.refusal {
            let sentence = entry(refusal).and_then(|entry| entry.sentence.of(Operation::FreeUp));
            assert!(sentence.and_then(|sentence| sentence.of(Client::Desktop)).is_some(), "{}", text.why);
        }
    }
    whole(&crate::fill(NOT_IN_SERVICE, &[("service", "Google Drive")]));
    for words in [NOT_IN_SERVICE, OPEN_ONLINE] {
        assert_eq!(pieces(words).iter().filter_map(|piece| piece.err()).collect::<Vec<_>>(), ["service"], "{words}");
    }
    assert_eq!(free_up_why("a-new-code"), None);
}
