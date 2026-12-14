use super::*;

#[test]
fn each_problem_is_named() {
    assert_eq!(check_label(""), Err(LabelProblem::Empty));
    assert_eq!(check_label("   "), Err(LabelProblem::Empty), "white space alone");
    assert_eq!(check_label(&"x".repeat(41)), Err(LabelProblem::TooLong { characters: 41 }));
    assert_eq!(check_label("Home/Work"), Err(LabelProblem::Slash));
    assert_eq!(check_label("tab\there"), Err(LabelProblem::ControlCharacter('\t')));
    assert_eq!(check_label("8c21d07a44e1"), Err(LabelProblem::LooksLikeAccountId));
    assert_eq!(check_label("8C21D07A44E1"), Err(LabelProblem::LooksLikeAccountId), "in any case");
}

#[test]
fn a_label_is_given_back_trimmed() {
    assert_eq!(check_label("  Family "), Ok("Family"));
    assert_eq!(check_label(&format!(" {} ", "x".repeat(40))).map(str::len), Ok(40), "the white space around it is not counted");
}

#[test]
fn the_length_is_counted_in_characters_not_bytes() {
    assert_eq!(check_label(&"é".repeat(40)), Ok("é".repeat(40).as_str()));
    assert_eq!(check_label(&"é".repeat(41)), Err(LabelProblem::TooLong { characters: 41 }));
}

#[test]
fn of_a_slash_and_a_control_character_the_first_is_named() {
    assert_eq!(check_label("a/b\u{7}"), Err(LabelProblem::Slash));
    assert_eq!(check_label("a\u{7}/b"), Err(LabelProblem::ControlCharacter('\u{7}')));
}

#[test]
fn what_only_resembles_an_id_or_a_path_is_a_label() {
    for label in ["ann@outlook.com", "8c21d07a44e", "8c21d07a44e1f", "8c21d07a44eg", "Home\\Work", "..", "Personal 2"] {
        assert_eq!(check_label(label), Ok(label), "{label:?}");
    }
}

#[test]
fn the_sentence_of_the_rule_says_its_length() {
    assert!(LABEL_RULE.contains(&format!("1 to {LABEL_MAX_CHARACTERS} characters")), "{LABEL_RULE}");
}
