use super::*;

#[test]
fn every_outcome_is_read_back_from_its_spelling_and_no_other_is_one() {
    for outcome in TransferOutcome::ALL {
        assert_eq!(TransferOutcome::parse(outcome.as_str()), Some(outcome));
    }
    assert_eq!(TransferOutcome::parse("finished"), None);
}
