use super::*;

#[test]
fn a_machine_name_is_cut_and_cleaned() {
    assert_eq!(machine_name("work-laptop.example.org\n"), "work-laptop");
    assert_eq!(machine_name("a:b?c"), "a-b-c");
    assert_eq!(machine_name(""), "linux");
    assert_eq!(machine_name(&"x".repeat(40)).len(), 32);
}
