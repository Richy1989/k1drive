use super::*;

#[test]
fn only_done_is_a_start_that_worked() {
    assert_eq!(job_result_error("done"), None);
    assert_eq!(job_result_error("failed").as_deref(), Some("The service stopped as it started (failed)."));
}

/// Just enough of systemd's manager: a start it refuses, or one whose job then fails.
struct FakeSystemd {
    refuse: bool,
}

#[zbus::interface(name = "org.freedesktop.systemd1.Manager")]
impl FakeSystemd {
    fn subscribe(&self) {}

    fn reset_failed_unit(&self, _unit: String) {}

    async fn start_unit(
        &self,
        unit: String,
        _mode: String,
        #[zbus(signal_emitter)] emitter: zbus::object_server::SignalEmitter<'_>,
    ) -> zbus::fdo::Result<OwnedObjectPath> {
        if self.refuse {
            return Err(zbus::fdo::Error::Failed(format!("Unit {unit} not found.")));
        }
        let job = OwnedObjectPath::try_from("/org/freedesktop/systemd1/job/7").unwrap();
        let emitter = emitter.to_owned();
        let removed = job.clone();
        // The job ends after the start is answered, as systemd's does.
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            let _ = Self::job_removed(&emitter, 7, removed.as_ref(), &unit, "failed").await;
        });
        Ok(job)
    }

    #[zbus(signal)]
    async fn job_removed(
        emitter: &zbus::object_server::SignalEmitter<'_>,
        id: u32,
        job: zbus::zvariant::ObjectPath<'_>,
        unit: &str,
        result: &str,
    ) -> zbus::Result<()>;
}

async fn systemd(bus: &k1drive_dbus::testing::TestBus, refuse: bool) -> zbus::Connection {
    bus.builder().serve_at(MANAGER_PATH, FakeSystemd { refuse }).unwrap().name(SYSTEMD).unwrap().build().await.unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_start_systemd_refuses_ends_with_why() {
    let bus = k1drive_dbus::testing::TestBus::start();
    let _systemd = systemd(&bus, true).await;
    assert_eq!(start(&bus.connect().await).await, Err("The service could not be started: Unit k1drived.service not found.".into()));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_start_whose_job_fails_ends_with_how() {
    let bus = k1drive_dbus::testing::TestBus::start();
    let _systemd = systemd(&bus, false).await;
    assert_eq!(start(&bus.connect().await).await, Err("The service stopped as it started (failed).".into()));
}
