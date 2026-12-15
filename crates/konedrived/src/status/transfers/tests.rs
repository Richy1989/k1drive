use super::*;

/// `LargeFiles`: each large download once, a file being opened left out, and
/// the large uploads; small ones are not large files.
#[test]
fn large_files_are_the_large_downloads_but_opens_and_the_large_uploads() {
    let transfers = Transfers::default();
    let large = konedrive_cloud::transfer_pool::LARGE_FROM;
    let _pinned = transfers.start("/r/pinned.iso".into(), large);
    let _opened = transfers.start_as("/r/opened.iso".into(), large, true);
    let _small = transfers.start("/r/small.txt".into(), 10);
    let upload = |id, path: &str, total| konedrive_dbus::rows::Transfer { id, path: path.into(), done: 0, total };
    let uploads = vec![upload(0, "/r/up.iso", large + 1), upload(1, "/r/up.txt", 10)];
    let downloads = transfers.subscribe().borrow().clone();
    assert_eq!(large_files(&downloads, &uploads), 2);
}
