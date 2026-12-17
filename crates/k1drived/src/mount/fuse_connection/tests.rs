use super::{DeadMount, FuseConnection};

#[test]
fn a_connection_whose_number_could_not_be_read_is_no_mounts_and_its_abort_fails() {
    let directory = tempfile::tempdir().unwrap();
    // Nothing is there: no device, so no number.
    let connection = FuseConnection::of_mount_at(&directory.path().join("gone"));

    assert_eq!(connection, FuseConnection { number: 0 });
    assert_eq!(connection.abort_path(), std::path::PathBuf::from("/sys/fs/fuse/connections/0/abort"));
    assert!(connection.abort().is_err(), "the kernel has no connection 0");
}

/// The kernel's table of mounts as `/proc/self/mountinfo` writes it: the root, a FUSE mount of
/// connection 52 over the folder, and one of connection 61 over another.
const MOUNTINFO: &str = "\
22 1 0:21 / / rw,relatime shared:1 - btrfs /dev/vda3 rw
85 22 0:52 / /home/a/OneDrive rw,nosuid,nodev,relatime shared:44 - fuse.k1drive k1drive rw,user_id=1000,group_id=1000
90 22 0:61 / /home/a/Other rw,nosuid,nodev,relatime shared:47 - fuse.k1drive k1drive rw,user_id=1000,group_id=1000
";

#[test]
fn a_connection_is_found_in_the_table_by_its_device_and_not_by_the_path() {
    assert!(FuseConnection { number: 52 }.is_listed_in(MOUNTINFO.as_bytes()));
    assert!(FuseConnection { number: 61 }.is_listed_in(MOUNTINFO.as_bytes()));
    assert!(!FuseConnection { number: 5 }.is_listed_in(MOUNTINFO.as_bytes()), "0:5 is a part of no device here");
    assert!(!FuseConnection { number: 21 }.is_listed_in(b""), "a table that could not be read lists nothing");
    // A new mount over the same folder is another connection's: it is not taken off.
    let remounted = b"22 1 0:21 / / rw - btrfs /dev/vda3 rw\n97 22 0:70 / /home/a/OneDrive rw - fuse.k1drive k1drive rw\n";
    assert!(!FuseConnection { number: 52 }.is_listed_in(remounted));
    // Another mount's path, written as it is on disk, need not be UTF-8.
    let with_a_latin1_path = [b"30 22 8:17 / /media/caf\xe9 rw - vfat /dev/sdb1 rw\n".as_slice(), MOUNTINFO.as_bytes()].concat();
    assert!(FuseConnection { number: 52 }.is_listed_in(&with_a_latin1_path));
}

#[test]
fn a_dead_mount_the_table_lists_no_more_is_taken_off() {
    let after = MOUNTINFO.lines().filter(|line| !line.contains(" 0:52 ")).collect::<Vec<_>>().join("\n");

    assert_eq!(FuseConnection { number: 52 }.decide_dead_mount(after.as_bytes(), String::new()), DeadMount::TakenOff);
}

#[test]
fn a_dead_mount_the_table_still_lists_is_told_with_what_fusermount3_said() {
    let said = "fusermount3: failed to unmount /home/a/OneDrive: Invalid argument".to_owned();

    assert_eq!(FuseConnection { number: 52 }.decide_dead_mount(MOUNTINFO.as_bytes(), said.clone()), DeadMount::StillListed { said });
}
