use super::*;

#[test]
fn ago_counts_in_the_largest_unit() {
    assert_eq!(ago(1000, 1005), "just now");
    assert_eq!(ago(1000, 990), "just now");
    assert_eq!(ago(1000, 1020), "20 s ago");
    assert_eq!(ago(0, 300), "5 min ago");
    assert_eq!(ago(0, 3 * 3600 + 5), "3 h ago");
    assert_eq!(ago(0, 86_400), "1 day ago");
    assert_eq!(ago(0, 3 * 86_400), "3 days ago");
}

#[test]
fn the_same_day_is_the_time_of_day_another_the_date_too() {
    let now = 1_765_000_000;
    assert_eq!(text(now, now).len(), 5);
    assert_eq!(text(now - 3 * 86_400, now).len(), 16);
}
