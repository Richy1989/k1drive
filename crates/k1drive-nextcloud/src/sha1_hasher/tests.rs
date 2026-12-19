use super::*;

#[test]
fn the_hash_is_sha1_in_lower_case_hexadecimal() {
    let mut hasher = Sha1Hasher::new();
    assert_eq!(hasher.finish().as_str(), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
    hasher.update(b"a");
    hasher.update(b"bc");
    assert_eq!(hasher.finish().as_str(), "a9993e364706816aba3e25717850c26c9cd0d89d");
}
