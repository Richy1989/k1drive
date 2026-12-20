use super::*;

#[test]
fn a_notice_has_the_buttons_of_what_it_carries() {
    let plain = Notice { title: "t".into(), ..Notice::default() };
    assert_eq!(actions(&plain), [DEFAULT, "Open K1Drive"]);
    let file = Notice { show_path: "/home/u/OneDrive/a.txt".into(), ..Notice::default() };
    assert_eq!(actions(&file), [SHOW, "Show in Folder", DEFAULT, "Open K1Drive"]);
    let removals = Notice { shared_folder: "/home/u/OneDrive/Trips".into(), ..Notice::default() };
    assert_eq!(actions(&removals), [DELETE_REMOVED, "Delete for Everyone", RESTORE_REMOVED, "Restore", DEFAULT, "Open K1Drive"]);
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

/// The desktop's notification server as it is asked about one question: what it was told, and
/// the id of each notice, counted from 1 unless it takes the place of another.
#[derive(Default)]
struct QuestionServer {
    told: Arc<std::sync::Mutex<Vec<String>>>,
    last: u32,
}

#[zbus::interface(name = "org.freedesktop.Notifications")]
impl QuestionServer {
    fn get_capabilities(&self) -> Vec<String> {
        vec!["body".into(), "actions".into()]
    }

    #[allow(clippy::too_many_arguments)]
    fn notify(
        &mut self,
        _app_name: String,
        replaces_id: u32,
        _app_icon: String,
        summary: String,
        _body: String,
        _actions: Vec<String>,
        _hints: HashMap<String, zbus::zvariant::OwnedValue>,
        expire_timeout: i32,
    ) -> u32 {
        self.told.lock().unwrap().push(format!("{summary}, in the place of {replaces_id}, for {expire_timeout}"));
        if replaces_id != 0 {
            return replaces_id;
        }
        self.last += 1;
        self.last
    }

    async fn close_notification(&self, id: u32, #[zbus(signal_emitter)] emitter: zbus::object_server::SignalEmitter<'_>) {
        self.told.lock().unwrap().push(format!("close {id}"));
        Self::notification_closed(&emitter, id, 3).await.unwrap();
    }

    #[zbus(signal)]
    async fn notification_closed(emitter: &zbus::object_server::SignalEmitter<'_>, id: u32, reason: u32) -> zbus::Result<()>;
}

/// A shared folder's question is one notice that stands: a new count takes its place, and it is
/// closed once nothing waits. Closed already, a smaller count does not bring it back, and a
/// larger one does. Asked to close before the server answered the show, it is closed all the same;
/// and one that stands when the program ends is closed with it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_question_is_one_notice_until_it_is_closed() {
    let bus = k1drive_dbus::testing::TestBus::start();
    let server = QuestionServer::default();
    let told = server.told.clone();
    let _server = bus.builder().serve_at(SERVER_PATH, server).unwrap().name(SERVER).unwrap().build().await.unwrap();
    let notifications = DesktopNotifications::start(bus.connect().await, &tokio::runtime::Handle::current(), |_| {});
    let account = OwnedObjectPath::try_from("/io/github/kartas39/K1Drive/Accounts/aaaaaaaaaaaa").unwrap();
    let trips = |title: &str| Notice { title: title.into(), account: Some(account.clone()), shared_folder: "/o/Trips".into(), ..Notice::default() };
    let close = NoticeChange::Close { account: account.clone(), shared_folder: "/o/Trips".into() };
    // Each change is made once the one before it is known here: by the number of notices kept.
    let settle = async |change: NoticeChange, shown: usize, titled: &str| {
        notifications.change(change);
        for _ in 0..500 {
            let sent = notifications.server.sent.lock().await;
            if sent.notices.len() == shown && sent.notices.values().all(|notice| notice.title == titled) {
                return;
            }
            drop(sent);
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        panic!("{:?}", told.lock().unwrap());
    };
    settle(NoticeChange::Show(trips("1 item")), 1, "1 item").await;
    settle(NoticeChange::Show(trips("3 items")), 1, "3 items").await;
    settle(NoticeChange::Update(trips("2 items")), 1, "2 items").await;
    settle(close.clone(), 0, "").await;
    settle(NoticeChange::Update(trips("1 item")), 0, "").await;
    settle(close.clone(), 0, "").await;
    settle(NoticeChange::Show(trips("4 items")), 1, "4 items").await;
    notifications.change(close.clone());
    notifications.change(NoticeChange::Show(trips("5 items")));
    notifications.change(close);
    notifications.change(NoticeChange::Show(trips("6 items")));
    notifications.finish().await.unwrap();
    assert_eq!(
        *told.lock().unwrap(),
        [
            "1 item, in the place of 0, for 0",
            "3 items, in the place of 1, for 0",
            "2 items, in the place of 1, for 0",
            "close 1",
            "4 items, in the place of 0, for 0",
            "close 2",
            "5 items, in the place of 0, for 0",
            "close 3",
            "6 items, in the place of 0, for 0",
            "close 4",
        ]
    );
}
