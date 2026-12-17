use super::*;

#[test]
fn glibc_takes_the_threshold_of_mapped_allocations() {
    assert!(map_large_allocations());
}
