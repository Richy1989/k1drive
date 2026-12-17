use super::*;

#[test]
fn bytes_have_no_decimals() {
    assert_eq!(text(0), "0 bytes");
    assert_eq!(text(512), "512 bytes");
    assert_eq!(text(1023), "1023 bytes");
}

#[test]
fn larger_sizes_take_their_unit_with_two_decimals() {
    assert_eq!(text(1024), "1.00 KiB");
    assert_eq!(text(1536), "1.50 KiB");
    assert_eq!(text(812 * 1024 * 1024), "812.00 MiB");
    assert_eq!(text(5 * 1024 * 1024 * 1024 * 1024), "5.00 TiB");
}

#[test]
fn a_scale_has_no_decimals() {
    assert_eq!(with_decimals(2 * 1024 * 1024 + 100, 0), "2 MiB");
}
