use super::*;

#[test]
fn a_line_names_the_program_the_version_and_the_short_commit() {
    assert_eq!(
        line("konedrived", "0.3.99", "52545951234567890abcdef1234567890abcdef1"),
        "konedrived 0.3.99 (commit 5254595)"
    );
    assert_eq!(line("konedrivectl", "0.4.0", "unknown"), "konedrivectl 0.4.0 (commit unknown)");
}

#[test]
fn a_build_shows_the_files_version_as_it_is() {
    let parts: Vec<&str> = VERSION.split('.').collect();
    assert_eq!(parts.len(), 3, "{VERSION}");
    assert!(parts.iter().all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit())), "{VERSION}");
    assert!(COMMIT == "unknown" || COMMIT.len() >= 40, "{COMMIT}");
}
