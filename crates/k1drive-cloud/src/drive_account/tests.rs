use super::*;

/// Each of Graph's words, and `unlimited`, is its state and is written back the same; a word not known here, and
/// none, is a state not said, written as nothing.
#[test]
fn a_quota_state_is_read_from_its_word_and_an_unknown_one_is_not_said() {
    for (word, state) in [("normal", QuotaState::Normal), ("nearing", QuotaState::Nearing), ("critical", QuotaState::Critical), ("exceeded", QuotaState::Exceeded), ("unlimited", QuotaState::Unlimited)] {
        assert_eq!(QuotaState::parse(word), state);
        assert_eq!(state.as_str(), word);
    }
    assert_eq!(QuotaState::parse("full"), QuotaState::NotSaid);
    assert_eq!(QuotaState::parse(""), QuotaState::NotSaid);
    assert_eq!(QuotaState::NotSaid.as_str(), "");
}

/// Each kind is read from its word and written back the same; any other word is none.
#[test]
fn an_account_kind_is_read_from_its_word() {
    for kind in [AccountKind::Personal, AccountKind::Organization] {
        assert_eq!(AccountKind::parse(kind.as_str()), Some(kind));
    }
    assert_eq!(AccountKind::parse("business"), None);
    assert_eq!(AccountKind::parse(""), None);
}
