use std::fs;
use std::sync::Arc;

use k1drive_cloud::{ContentNotRead, UploadContent};
use k1drive_tree::ItemVersions;

use super::UploadContentFile;
use crate::mount::item_fixture::{ItemFixture, START_TIME};

#[tokio::test]
async fn a_read_is_the_files_bytes_and_a_changed_file_says_so() {
    let fixture = ItemFixture::new();
    let made = fixture.make_own_file("report.txt", b"the report");
    let file = fixture.make_content_files().open_to_send(&ItemVersions::of(&made)).expect("the file to send");
    let content = UploadContentFile::new(Arc::new(file));

    assert_eq!(content.read(4, 6).await.expect("a read").as_ref(), b"report");

    fs::write(fixture.disk_path("report.txt"), b"THE REPORT").expect("the file is written by hand");
    fixture.set_disk_mtime("report.txt", START_TIME + 60);
    assert_eq!(content.read(0, 10).await, Err(ContentNotRead::Changed));
}
