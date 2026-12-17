use super::*;

#[test]
fn the_hash_is_md5_in_lower_case_hexadecimal() {
    assert_eq!(Md5Hasher::of(b"").as_str(), "d41d8cd98f00b204e9800998ecf8427e");
    let mut hasher = Md5Hasher::new();
    hasher.update(b"The quick brown fox ");
    hasher.update(b"jumps over the lazy dog");
    assert_eq!(hasher.finish().as_str(), "9e107d9d372bb6826bd81d3542a419d6");
    assert_eq!(hasher.finish(), Md5Hasher::of(b"The quick brown fox jumps over the lazy dog"), "finishing takes nothing away");
}
