use std::path::Path;

use super::{ask_statistics, decide_is_mount_stale, is_stale_mount_at, lists_fuse_mount_at, StatisticsAnswer};

#[test]
fn a_mount_is_stale_when_its_statistics_are_refused_as_not_connected() {
    assert!(decide_is_mount_stale(StatisticsAnswer::Refused { errno: libc::ENOTCONN }));
    assert!(decide_is_mount_stale(StatisticsAnswer::Refused { errno: libc::ECONNABORTED }), "the request that was under way when the daemon went");
    assert!(!decide_is_mount_stale(StatisticsAnswer::Answered), "its daemon runs");
    assert!(!decide_is_mount_stale(StatisticsAnswer::NoneInTime), "a slow daemon is not a dead one");
    assert!(!decide_is_mount_stale(StatisticsAnswer::Refused { errno: libc::EACCES }), "another refusal says nothing of the daemon");
    assert!(!decide_is_mount_stale(StatisticsAnswer::Refused { errno: libc::EIO }));
}

/// A plain directory answers its statistics, a path that is not there is refused, and
/// neither is a stale mount.
#[test]
fn a_directory_with_no_mount_over_it_is_no_stale_mount() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(ask_statistics(dir.path()), StatisticsAnswer::Answered);
    assert_eq!(ask_statistics(&dir.path().join("absent")), StatisticsAnswer::Refused { errno: libc::ENOENT });
    assert!(!is_stale_mount_at(dir.path()));
    assert!(!is_stale_mount_at(&dir.path().join("absent")));
    assert!(!is_stale_mount_at(Path::new("/proc")), "a mount of another kind");
}

/// Whether a folder is mounted is read off the kernel's table of mounts: a FUSE mount at the
/// folder's own path, and neither a mount of another kind there nor a FUSE mount elsewhere.
#[test]
fn a_folder_is_mounted_when_the_table_of_mounts_has_a_fuse_mount_at_its_path() {
    let mounts = "/dev/sda2 /home ext4 rw,relatime 0 0\nk1drive /home/u/OneDrive fuse.k1drive rw,nosuid,nodev,relatime,user_id=1000,group_id=1000 0 0\nportal /run/user/1000/doc fuse.portal rw 0 0\n";
    assert!(lists_fuse_mount_at(mounts, Path::new("/home/u/OneDrive")));
    assert!(!lists_fuse_mount_at(mounts, Path::new("/home/u/OneDrive/docs")));
    assert!(!lists_fuse_mount_at(mounts, Path::new("/home")), "a mount of another kind");
    assert!(!lists_fuse_mount_at(mounts, Path::new("/home/u/Other")));
    assert!(!lists_fuse_mount_at("", Path::new("/home/u/OneDrive")));
}

/// The table writes a space of a path as `\\040`: a folder whose name has one is found.
#[test]
fn a_folder_whose_path_has_a_space_is_found_in_the_table_of_mounts() {
    let mounts = "k1drive /home/u/OneDrive\\040-\\040Personal fuse.k1drive rw 0 0\nk1drive /home/u/back\\134slash fuse.k1drive rw 0 0\n";
    assert!(lists_fuse_mount_at(mounts, Path::new("/home/u/OneDrive - Personal")));
    assert!(lists_fuse_mount_at(mounts, Path::new("/home/u/back\\slash")));
    assert!(!lists_fuse_mount_at(mounts, Path::new("/home/u/OneDrive\\040-\\040Personal")));
}
