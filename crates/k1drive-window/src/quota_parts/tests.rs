use super::*;

fn reading(used: u64, in_recycle_bin: u64, in_other_services: u64) -> QuotaReading {
    QuotaReading { used, total: 0, in_recycle_bin, in_other_services }
}

#[test]
fn a_quota_not_read_adds_nothing_to_the_root() {
    assert_eq!(decide_rest(reading(0, 0, 0), 500), QuotaRest::NotRead);
    assert_eq!(parts_of(reading(0, 7, 9), 500), QuotaParts::default());
}

#[test]
fn what_the_quota_counts_beyond_the_files_the_recycle_bin_and_the_other_services_is_the_rest() {
    assert_eq!(decide_rest(reading(1000, 100, 300), 500), QuotaRest::Beyond(100));
    assert_eq!(parts_of(reading(1000, 100, 300), 500), QuotaParts { recycle_bin: 100, other_services: 300, versions_and_other: 100 });
    assert_eq!(decide_rest(reading(900, 100, 300), 500), QuotaRest::Beyond(0), "nothing left");
}

#[test]
fn files_that_take_more_than_the_quota_used_leave_no_rest_and_keep_the_recycle_bin() {
    assert_eq!(decide_rest(reading(1000, 100, 0), 950), QuotaRest::FilesTakeMore);
    assert_eq!(parts_of(reading(1000, 100, 0), 950), QuotaParts { recycle_bin: 100, other_services: 0, versions_and_other: 0 });
}
