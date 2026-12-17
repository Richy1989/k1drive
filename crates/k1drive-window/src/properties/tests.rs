use super::*;
use zbus::zvariant::Value;

#[test]
fn a_present_value_of_the_type_is_taken() {
    let properties = testing::of([("Label", Value::from("Work")), ("Count", Value::from(3u32))]);
    let mut label = String::new();
    let mut count = 0u32;
    take(&properties, "Label", &mut label);
    take(&properties, "Count", &mut count);
    assert_eq!(label, "Work");
    assert_eq!(count, 3);
}

#[test]
fn a_missing_value_or_one_of_another_type_leaves_the_field() {
    let properties = testing::of([("Count", Value::from("three"))]);
    let mut count = 7u32;
    let mut label = "kept".to_owned();
    take(&properties, "Count", &mut count);
    take(&properties, "Label", &mut label);
    assert_eq!(count, 7);
    assert_eq!(label, "kept");
}
