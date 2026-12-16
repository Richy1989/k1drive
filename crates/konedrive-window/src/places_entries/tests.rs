use super::*;

const HEAD: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE xbel>
<xbel xmlns:bookmark="http://www.freedesktop.org/standards/desktop-bookmarks" xmlns:kdepriv="http://www.kde.org/kdepriv">
 <bookmark href="file:///home/u">
  <title>Home</title>
  <info>
   <metadata owner="http://freedesktop.org">
    <bookmark:icon name="user-home"/>
   </metadata>
   <metadata owner="http://www.kde.org">
    <ID>1/0</ID>
    <isSystemItem>true</isSystemItem>
   </metadata>
  </info>
 </bookmark>"#;

fn wanted(id: &str, label: &str, path: &str) -> Wanted {
    Wanted { id: id.into(), text: format!("OneDrive — {label}"), path: path.into() }
}

fn file(body: &str) -> String {
    format!("{HEAD}{body}\n</xbel>\n")
}

fn ours(id: &str, label: &str, path: &str) -> String {
    bookmark_text(&wanted(id, label, path), Some("folder-cloud"), "")
}

#[test]
fn an_entry_is_added_after_the_users_own_and_found_again_by_its_tag() {
    let text = file("");
    let accounts = [wanted("aaaaaaaaaaaa", "Personal", "/home/u/OneDrive")];
    let new = xbel(&text, true, Some(&accounts), "folder-cloud").unwrap();
    assert_eq!(new, file(&ours("aaaaaaaaaaaa", "Personal", "/home/u/OneDrive")));
    assert!(new.contains("<konedrive-account>aaaaaaaaaaaa</konedrive-account>"));
    // Again: nothing changes.
    assert_eq!(xbel(&new, true, Some(&accounts), "folder-cloud"), None);
    // Renamed: in its place.
    let renamed = [wanted("aaaaaaaaaaaa", "Work & Home", "/home/u/OneDrive")];
    let again = xbel(&new, true, Some(&renamed), "folder-cloud").unwrap();
    assert!(again.starts_with(HEAD));
    assert!(again.contains("<title>OneDrive — Work &amp; Home</title>"));
    assert_eq!(again.matches("<bookmark ").count(), 2);
}

#[test]
fn unwanted_and_second_entries_go_and_the_setting_off_takes_all_of_ours() {
    let text = file(&format!(
        "{}{}{}",
        ours("aaaaaaaaaaaa", "A", "/home/u/A"),
        ours("bbbbbbbbbbbb", "B", "/home/u/B"),
        ours("aaaaaaaaaaaa", "A", "/home/u/A")
    ));
    let accounts = [wanted("aaaaaaaaaaaa", "A", "/home/u/A")];
    assert_eq!(xbel(&text, true, Some(&accounts), "folder-cloud").unwrap(), file(&ours("aaaaaaaaaaaa", "A", "/home/u/A")));
    assert_eq!(xbel(&text, false, None, "folder-cloud").unwrap(), file(""));
    // Not known yet: nothing is touched.
    assert_eq!(xbel(&text, true, None, "folder-cloud"), None);
}

#[test]
fn the_single_account_versions_entry_is_taken_over_by_its_folders_account() {
    let old = "\n <bookmark href=\"file:///home/u/OneDrive\">\n  <title>OneDrive</title>\n  <info>\n   <metadata owner=\"http://www.kde.org\">\n    <ID>7/0</ID>\n    <konedrive>1</konedrive>\n   </metadata>\n  </info>\n </bookmark>";
    let text = file(old);
    let accounts = [wanted("aaaaaaaaaaaa", "Personal", "/home/u/OneDrive")];
    let new = xbel(&text, true, Some(&accounts), "folder-cloud").unwrap();
    assert_eq!(new, file(&bookmark_text(&accounts[0], Some("folder-cloud"), "7/0")));
    // With no account of its folder, it goes.
    let elsewhere = [wanted("aaaaaaaaaaaa", "Personal", "/home/u/Other")];
    let new = xbel(&text, true, Some(&elsewhere), "folder-cloud").unwrap();
    assert_eq!(new, file(&ours("aaaaaaaaaaaa", "Personal", "/home/u/Other")));
}

#[test]
fn gtk_lines_of_ours_are_matched_by_folder_and_the_users_stay() {
    let text = "file:///home/u/Music Music\nfile:///home/u/Old%20Drive OneDrive — Old\nfile:///home/u/A OneDrive — A\nfile:///home/u/A Mine\n";
    let accounts = [wanted("a", "Renamed", "/home/u/A"), wanted("b", "B", "/home/u/My B")];
    assert_eq!(
        gtk(text, true, Some(&accounts)).unwrap(),
        "file:///home/u/Music Music\nfile:///home/u/A OneDrive — Renamed\nfile:///home/u/A Mine\nfile:///home/u/My%20B OneDrive — B\n"
    );
    assert_eq!(gtk(text, true, None), None);
    assert_eq!(gtk(text, false, None).unwrap(), "file:///home/u/Music Music\nfile:///home/u/A Mine\n");
    assert_eq!(gtk("", true, Some(&[])), None);
}

/// A Google Drive's line is ours as a OneDrive's is; a name that only starts as a service's is
/// the user's.
#[test]
fn gtk_lines_of_a_google_drive_are_ours_too() {
    let text = "file:///home/u/G Google Drive — Old
file:///home/u/H Google Drive notes
";
    let accounts = [Wanted { id: "g".into(), text: "Google Drive — me@gmail.com".into(), path: "/home/u/G".into() }];
    assert_eq!(gtk(text, true, Some(&accounts)).unwrap(), "file:///home/u/G Google Drive — me@gmail.com
file:///home/u/H Google Drive notes
");
}

#[test]
fn the_files_are_written_only_where_and_when_they_must_be() {
    let dir = tempfile::tempdir().unwrap();
    let mut places = PlacesEntries::at(dir.path().join("user-places.xbel"), dir.path().join("gtk-3.0/bookmarks"), "folder-cloud");
    let mut list = AccountList::new(String::new(), "1", "c");
    list.service_available = true;
    places.reconcile(&list, true);
    // No KDE file: none is made; GTK's has nothing to say yet.
    assert!(!places.xbel.exists());
    assert!(!places.gtk.exists());
}

#[test]
fn a_bookmarks_file_that_cannot_be_read_is_left_alone() {
    use zbus::zvariant::{OwnedObjectPath, Value};
    let dir = tempfile::tempdir().unwrap();
    let mut places = PlacesEntries::at(dir.path().join("user-places.xbel"), dir.path().join("gtk-3.0/bookmarks"), "folder-cloud");
    let mut list = AccountList::new(String::new(), "1", "c");
    list.service_available = true;
    let path = "/org/konedrive/Accounts/aaaaaaaaaaaa";
    let paths = vec![OwnedObjectPath::try_from(path).unwrap()];
    list.apply_daemon(crate::daemon_connection::DaemonEvent::Fetched(Ok(crate::properties::testing::of([("List", Value::from(paths))]))));
    let record = list.record_mut(path).unwrap();
    record.account_available = true;
    record.sync_available = true;
    record.folder.path = "/home/u/OneDrive".into();
    // Not text: read as nothing, it would be written over with our entry alone.
    std::fs::create_dir_all(places.gtk.parent().unwrap()).unwrap();
    let theirs = b"file:///home/u/Music Musik\nfile:///home/u/\xff\n".to_vec();
    std::fs::write(&places.gtk, &theirs).unwrap();
    places.reconcile(&list, true);
    assert_eq!(std::fs::read(&places.gtk).unwrap(), theirs);
    // Readable again: the next start adds the entry after the user's own.
    std::fs::write(&places.gtk, "file:///home/u/Music Musik\n").unwrap();
    let mut places = PlacesEntries::at(places.xbel.clone(), places.gtk.clone(), "folder-cloud");
    places.reconcile(&list, true);
    let text = std::fs::read_to_string(&places.gtk).unwrap();
    assert!(text.starts_with("file:///home/u/Music Musik\n"), "{text}");
    assert!(text.contains("file:///home/u/OneDrive"), "{text}");
}
