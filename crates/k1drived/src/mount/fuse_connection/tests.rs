use super::{DeadMount, FuseConnection, MountId, MountIdentity};

#[test]
fn a_connection_whose_number_could_not_be_read_is_no_mounts_and_its_abort_fails() {
    let connection = FuseConnection::find(1, b"");

    assert_eq!(connection, FuseConnection { number: 0 });
    assert_eq!(connection.abort_path(), std::path::PathBuf::from("/sys/fs/fuse/connections/0/abort"));
    assert!(connection.abort().is_err(), "the kernel has no connection 0");
}

/// The kernel's table of mounts as `/proc/self/mountinfo` writes it: the root, a FUSE mount of
/// connection 52 over the folder, and one of connection 61 over another.
const MOUNTINFO: &str = "\
22 1 0:21 / / rw,relatime shared:1 - btrfs /dev/vda3 rw
85 22 0:52 / /home/a/OneDrive rw,nosuid,nodev,relatime shared:44 - fuse.k1drive k1drive-00000000000000000000000000000001 rw,user_id=1000,group_id=1000
90 22 0:61 / /home/a/Other rw,nosuid,nodev,relatime shared:47 - fuse.k1drive k1drive-00000000000000000000000000000002 rw,user_id=1000,group_id=1000
";

#[test]
fn a_connection_is_found_in_the_table_by_its_device_and_not_by_the_path() {
    assert!(FuseConnection { number: 52 }.is_listed_in(MOUNTINFO.as_bytes()));
    assert!(FuseConnection { number: 61 }.is_listed_in(MOUNTINFO.as_bytes()));
    assert!(!FuseConnection { number: 5 }.is_listed_in(MOUNTINFO.as_bytes()), "0:5 is a part of no device here");
    assert!(!FuseConnection { number: 21 }.is_listed_in(b""), "a table that could not be read lists nothing");
    // A new mount over the same folder is another connection's: it is not taken off.
    let remounted = b"22 1 0:21 / / rw - btrfs /dev/vda3 rw\n97 22 0:70 / /home/a/OneDrive rw - fuse.k1drive k1drive-00000000000000000000000000000001 rw\n";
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

fn decide(device: (u32, u32), is_root: bool, mountinfo: &[u8]) -> Option<MountIdentity> {
    MountIdentity::decide(device, Some(MountId::Unique(85)), is_root, mountinfo, 1).ok()
}

#[test]
fn only_the_root_of_a_fuse_mount_the_table_lists_has_an_identity() {
    let table = MOUNTINFO.as_bytes();
    assert_eq!(decide((0, 52), true, table), Some(MountIdentity { session: 1, device: (0, 52), mount: MountId::Unique(85) }));
    assert_eq!(decide((0, 52), false, table), None, "a directory in the mount is not the mount");
    assert_eq!(decide((0, 21), true, table), None, "the root of another file system");
    assert_eq!(decide((0, 5), true, table), None, "0:5 is a part of no device here");
    assert_eq!(decide((8, 52), true, table), None, "a disk of the same minor number");
    assert_eq!(decide((0, 0), true, table), None, "a device that is not known");
    assert_eq!(decide((0, 52), true, b""), None, "a table that could not be read lists nothing");
    assert!(MountIdentity::decide((0, 52), None, true, table, 1).is_err(), "a kernel that does not tell the mount");
    // With no optional field and with more than one; and a kind that only begins like it.
    assert!(decide((0, 52), true, b"85 22 0:52 / /f rw - fuse k1drive-00000000000000000000000000000001 rw").is_some());
    assert!(decide((0, 52), true, b"85 22 0:52 / /f rw shared:1 master:2 - fuse.k1drive k1drive-00000000000000000000000000000001 rw").is_some());
    assert!(decide((0, 52), true, b"85 22 0:52 / /fuse.k rw - fusectl fuse rw").is_none());
}

#[test]
fn an_ordinary_directory_and_a_path_with_nothing_have_no_identity() {
    let directory = tempfile::tempdir().unwrap();
    let opened = std::os::fd::OwnedFd::from(std::fs::File::open(directory.path()).unwrap());
    for error in [MountIdentity::of_mount_at(directory.path(), 1), decide((0, 52), true, MOUNTINFO.as_bytes()).unwrap().of_open_folder(&opened), MountIdentity::of_mount_at(std::path::Path::new("/"), 1)] {
        assert_eq!(error.unwrap_err().raw_os_error(), Some(libc::ENOTCONN));
    }
    assert_eq!(MountIdentity::of_mount_at(&directory.path().join("gone"), 1).unwrap_err().raw_os_error(), Some(libc::ENOENT));
    // The kernel the tests run on says which mount a directory is in, and which one is a root.
    let told = super::look_at(libc::AT_FDCWD, c"/", libc::STATX_MNT_ID).unwrap();
    assert!(told.stx_mask & libc::STATX_MNT_ID != 0 && told.stx_attributes & libc::STATX_ATTR_MOUNT_ROOT as u64 != 0);
}

#[test]
fn an_identity_is_the_same_only_for_the_same_mount_on_the_same_device() {
    let identity = MountIdentity { session: 1, device: (0, 52), mount: MountId::Unique(7) };
    assert_eq!(MountIdentity::from_bytes(&identity.to_bytes()), Some(identity));
    let others = [MountIdentity { device: (0, 61), ..identity }, MountIdentity { device: (1, 52), ..identity }, MountIdentity { mount: MountId::Unique(8), ..identity }, MountIdentity { mount: MountId::Reusable(7), ..identity }];
    for other in others {
        assert_ne!(other, identity);
        assert_eq!(MountIdentity::from_bytes(&other.to_bytes()), Some(other));
    }
    assert_eq!(MountIdentity::from_bytes(&[9; MountIdentity::LENGTH]), None);
}

#[test]
fn another_fuse_session_already_over_the_path_cannot_receive_announcements() {
    let table = b"85 22 0:52 / /f rw - fuse.k1drive k1drive-00000000000000000000000000000002 rw\n";
    assert!(decide((0, 52), true, table).is_none());
    assert_eq!(FuseConnection::find(2, table).number, 52);
    assert_eq!(FuseConnection::find(1, table).number, 0);
    assert_eq!(FuseConnection::find(2, &[table.as_slice(), MOUNTINFO.as_bytes()].concat()).number, 0);
}
