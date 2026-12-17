use super::*;

#[test]
fn progress_says_the_bytes_and_their_share() {
    let fields = fields(&JobCommand::Progress { id: 1, done: 25, total: Some(200), speed: Some(10) });
    assert_eq!(fields["processedBytes"], Value::from(25u64));
    assert_eq!(fields["totalBytes"], Value::from(200u64));
    assert_eq!(fields["percent"], Value::from(12u32));
    assert_eq!(fields["speed"], Value::from(10u64));
    let unknown = super::fields(&JobCommand::Progress { id: 1, done: 25, total: None, speed: None });
    assert_eq!(unknown.len(), 1);
}

const VIEW: &str = "/JobViewServer/JobView_1";

static SEEN: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// Plasma's server of job views, its methods named as Plasma names them: every view it gives
/// is the one below.
struct FakeServer;

#[zbus::interface(name = "org.kde.JobViewServerV2")]
impl FakeServer {
    #[zbus(name = "requestView")]
    fn request_view(&self, desktop_entry: String, _capabilities: i32, _hints: HashMap<String, zbus::zvariant::OwnedValue>) -> OwnedObjectPath {
        SEEN.lock().unwrap().push(format!("requestView {desktop_entry}"));
        OwnedObjectPath::try_from(VIEW).unwrap()
    }
}

/// One job's view: what it is told, written down by key.
struct FakeView;

#[zbus::interface(name = "org.kde.JobViewV3")]
impl FakeView {
    #[zbus(name = "update")]
    fn update(&self, fields: HashMap<String, zbus::zvariant::OwnedValue>) {
        let mut keys: Vec<String> = fields.into_keys().collect();
        keys.sort();
        SEEN.lock().unwrap().push(format!("update {}", keys.join(" ")));
    }

    #[zbus(name = "terminate")]
    fn terminate(&self, code: u32, message: String, _hints: HashMap<String, zbus::zvariant::OwnedValue>) {
        SEEN.lock().unwrap().push(format!("terminate {code} {message}"));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_job_gets_its_view_is_kept_up_to_date_and_ends_with_why() {
    let bus = k1drive_dbus::testing::TestBus::start();
    let _plasma = bus
        .builder()
        .serve_at(SERVER_PATH, FakeServer)
        .unwrap()
        .serve_at(VIEW, FakeView)
        .unwrap()
        .name(SERVER)
        .unwrap()
        .build()
        .await
        .unwrap();
    let view = PlasmaJobView::start(bus.connect().await, &tokio::runtime::Handle::current());
    view.send(JobCommand::Start { id: 1, title: "Downloading from OneDrive".into(), label: "File".into(), value: "a.iso".into() });
    view.send(JobCommand::Progress { id: 1, done: 5, total: Some(10), speed: None });
    view.send(JobCommand::Finish { id: 1, error: Some("the connection was reset".into()) });
    // A job never started has no view: nothing goes out for it.
    view.send(JobCommand::Kill { id: 2 });
    view.finish().await.unwrap();
    assert_eq!(
        *SEEN.lock().unwrap(),
        [
            "requestView io.github.kartas39.K1Drive",
            "update descriptionLabel1 descriptionValue1 title",
            "update percent processedBytes totalBytes",
            "terminate 100 the connection was reset",
        ]
    );
}
