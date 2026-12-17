use super::*;

#[test]
fn a_notice_has_the_buttons_of_what_it_carries() {
    let plain = Notice { title: "t".into(), ..Notice::default() };
    assert_eq!(actions(&plain), [DEFAULT, "Open K1Drive"]);
    let file = Notice { show_path: "/home/u/OneDrive/a.txt".into(), ..Notice::default() };
    assert_eq!(actions(&file), [SHOW, "Show in Folder", DEFAULT, "Open K1Drive"]);
    let release = Notice { link: "https://github.com/kartas39/k1drive/releases/tag/v0.3.0".into(), ..Notice::default() };
    assert_eq!(actions(&release), [DEFAULT, "Open Release Page", "release", "Open Release Page"]);
}

#[test]
fn markup_is_escaped() {
    assert_eq!(escape("a <b> & c"), "a &lt;b&gt; &amp; c");
}

static NOTIFIED: std::sync::Mutex<Vec<(String, String, Vec<String>)>> = std::sync::Mutex::new(Vec::new());
static CLICKED: std::sync::Mutex<Vec<NoticeClick>> = std::sync::Mutex::new(Vec::new());

fn clicked(click: NoticeClick) {
    CLICKED.lock().unwrap().push(click);
}

/// The desktop's notification server: it reads markup, and gives every notice the id 9.
struct FakeServer;

#[zbus::interface(name = "org.freedesktop.Notifications")]
impl FakeServer {
    fn get_capabilities(&self) -> Vec<String> {
        vec!["body".into(), "body-markup".into(), "actions".into()]
    }

    #[allow(clippy::too_many_arguments)]
    fn notify(
        &self,
        _app_name: String,
        _replaces_id: u32,
        _app_icon: String,
        summary: String,
        body: String,
        actions: Vec<String>,
        _hints: HashMap<String, zbus::zvariant::OwnedValue>,
        _expire_timeout: i32,
    ) -> u32 {
        NOTIFIED.lock().unwrap().push((summary, body, actions));
        9
    }

    #[zbus(signal)]
    async fn activation_token(emitter: &zbus::object_server::SignalEmitter<'_>, id: u32, token: &str) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn action_invoked(emitter: &zbus::object_server::SignalEmitter<'_>, id: u32, action: &str) -> zbus::Result<()>;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_notice_goes_out_and_its_click_comes_back_with_the_token() {
    let bus = k1drive_dbus::testing::TestBus::start();
    let server = bus.builder().serve_at(SERVER_PATH, FakeServer).unwrap().name(SERVER).unwrap().build().await.unwrap();
    let notifications = DesktopNotifications::start(bus.connect().await, &tokio::runtime::Handle::current(), clicked);
    let notice = Notice { title: "Download failed".into(), text: "a<b.txt could not be downloaded.".into(), show_path: "/o/a<b.txt".into(), ..Notice::default() };
    notifications.send(notice.clone());
    for _ in 0..500 {
        if !NOTIFIED.lock().unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    let actions: Vec<String> = [SHOW, "Show in Folder", DEFAULT, "Open K1Drive"].map(str::to_owned).into();
    assert_eq!(*NOTIFIED.lock().unwrap(), [("Download failed".to_owned(), "a&lt;b.txt could not be downloaded.".to_owned(), actions)]);

    // The token comes before the click; both are said again until the listener has them.
    let emitter = zbus::object_server::SignalEmitter::new(&server, SERVER_PATH).unwrap();
    for _ in 0..500 {
        if !CLICKED.lock().unwrap().is_empty() {
            break;
        }
        FakeServer::activation_token(&emitter, 9, "token-1").await.unwrap();
        FakeServer::action_invoked(&emitter, 9, SHOW).await.unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert_eq!(CLICKED.lock().unwrap()[0], NoticeClick { notice, action: SHOW.into(), token: Some("token-1".into()) });
}
