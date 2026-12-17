use super::*;

#[test]
fn a_path_becomes_a_file_uri() {
    assert_eq!(file_uri("/home/u/My File#1.txt").as_deref(), Some("file:///home/u/My%20File%231.txt"));
    assert_eq!(file_uri("relative"), None);
}

static SHOWN: std::sync::Mutex<Vec<(Vec<String>, String)>> = std::sync::Mutex::new(Vec::new());
static FOLDERS: std::sync::Mutex<Vec<(Vec<String>, String)>> = std::sync::Mutex::new(Vec::new());

/// The file manager's `ShowItems` and `ShowFolders`.
struct FakeFileManager;

#[zbus::interface(name = "org.freedesktop.FileManager1")]
impl FakeFileManager {
    fn show_items(&self, uris: Vec<String>, startup_id: String) {
        SHOWN.lock().unwrap().push((uris, startup_id));
    }

    fn show_folders(&self, uris: Vec<String>, startup_id: String) {
        FOLDERS.lock().unwrap().push((uris, startup_id));
    }
}

/// A private bus with the fake file manager on it.
async fn file_manager_bus() -> (k1drive_dbus::testing::TestBus, zbus::Connection) {
    let bus = k1drive_dbus::testing::TestBus::start();
    let manager = bus
        .builder()
        .serve_at("/org/freedesktop/FileManager1", FakeFileManager)
        .unwrap()
        .name("org.freedesktop.FileManager1")
        .unwrap()
        .build()
        .await
        .unwrap();
    (bus, manager)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_file_manager_shows_the_file_with_the_token() {
    let (bus, _manager) = file_manager_bus().await;
    show_items(&bus.connect().await, &["/home/u/OneDrive/a b.txt".into()], Some("token-1")).await.unwrap();
    assert_eq!(*SHOWN.lock().unwrap(), [(vec!["file:///home/u/OneDrive/a%20b.txt".to_owned()], "token-1".to_owned())]);
}

/// A folder goes to the file manager with the token, which it takes itself to bring forward its
/// window, also one that shows the folder already.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_file_manager_opens_the_folder_with_the_token() {
    let (bus, _manager) = file_manager_bus().await;
    show_folder(&bus.connect().await, "/home/u/OneDrive/My Files", Some("token-2")).await.unwrap();
    assert_eq!(*FOLDERS.lock().unwrap(), [(vec!["file:///home/u/OneDrive/My%20Files".to_owned()], "token-2".to_owned())]);
}

/// The portal's answer ends the opening only when it opened, or when the user turned the choice
/// of a program down: a failure goes on to xdg-open.
#[test]
fn only_an_opening_or_a_choice_turned_down_settles_it() {
    use ashpd::desktop::ResponseError;
    assert!(is_settled(&Ok(())));
    assert!(is_settled(&Err(ashpd::Error::Response(ResponseError::Cancelled))));
    assert!(!is_settled(&Err(ashpd::Error::Response(ResponseError::Other))));
    assert!(!is_settled(&Err(ashpd::Error::NoResponse)));
}
