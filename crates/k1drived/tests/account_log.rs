//! The account in the log (`docs/design/README.md`, "The log"): a line of an account's own work
//! names the account by its label, wherever the work runs. The lines are written as the
//! daemon's are (`k1drive_logging`), into a buffer, by a subscriber set for the whole test
//! binary, since the work crosses threads; each test tells its lines by a label of its own.

mod common;

use std::io;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use common::*;
use k1drive_dbus::accounts::{AccountProxy, FolderProxy};
use k1drive_dbus::testing::TestBus;
use k1drive_logging::account_label::{account_span, AccountLabels};
use k1drive_logging::line_format::LineFormat;
use k1drive_logging::log_filter::LogFilter;
use k1drive_logging::stderr_destination::StderrDestination;
use k1drived::account::testing::SecretMemoryStore;
use k1drived::cloud_service::ServiceEndpoints;
use k1drived::task_start;
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::layer::SubscriberExt;

/// Every line the test binary wrote.
#[derive(Clone, Default)]
struct Lines(Arc<Mutex<Vec<u8>>>);

impl io::Write for Lines {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for Lines {
    type Writer = Lines;

    fn make_writer(&'a self) -> Lines {
        self.clone()
    }
}

/// The lines written so far, the subscriber set first if it is not.
fn written() -> Vec<String> {
    static LINES: OnceLock<Lines> = OnceLock::new();
    let lines = LINES.get_or_init(|| {
        let lines = Lines::default();
        let format = tracing_subscriber::fmt::layer().event_format(LineFormat::new(StderrDestination::Journal)).with_writer(lines.clone()).with_ansi(false);
        let subscriber = tracing_subscriber::registry().with(LogFilter::Default.env_filter()).with(AccountLabels).with(format);
        tracing::subscriber::set_global_default(subscriber).expect("the test binary's one subscriber");
        lines
    });
    let bytes = lines.0.lock().unwrap().clone();
    String::from_utf8_lossy(&bytes).lines().map(str::to_owned).collect()
}

/// The lines that hold `text`.
fn written_with(text: &str) -> Vec<String> {
    written().into_iter().filter(|line| line.contains(text)).collect()
}

/// Waits until a line holds `text`, and gives the lines that do.
async fn wait_for_line(text: &str) -> Vec<String> {
    for _ in 0..500 {
        let found = written_with(text);
        if !found.is_empty() {
            return found;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("no line holds {text:?}: {:#?}", written());
}

/// The daemon brings up a folder whose directory is not the one recorded: its error names the
/// account, from the start's `resume_all`, from a call on the account's bus, and by its new
/// label after `SetLabel`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_line_of_the_accounts_work_names_its_label() {
    written();
    let (config, folders) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    // A directory that does not carry the folder's id: the bring-up refuses it.
    let folder = folders.path().join("Elsewhere");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(
        config.path().join("config.toml"),
        format!(
            "[[accounts]]\nid = \"3f9a1c0e5b7d\"\nlabel = \"LogCheck\"\nmode = \"read-only\"\nservice = \"onedrive\"\n\n\
             [accounts.root]\npath = \"{}\"\nid = \"R1\"\nsource = \"onedrive\"\nbaloo_excluded = true\n",
            folder.display()
        ),
    )
    .unwrap();
    let bus = TestBus::start();
    let daemon = start_daemon(&bus, config.path(), ServiceEndpoints::real(), Arc::new(SecretMemoryStore::default()), Duration::from_secs(5)).await;
    let shown = folder.display().to_string();
    let at_start = wait_for_line(&shown).await;
    assert!(at_start.iter().all(|line| line.contains(" [LogCheck] ")), "{at_start:#?}");

    let client = bus.connect().await;
    let path = daemon.manager.paths().into_iter().next().expect("the account");
    let folder_on_bus = FolderProxy::new(&client, path.clone()).await.unwrap();
    let before = written_with(&shown).len();
    folder_on_bus.refresh().await.expect_err("the folder stays down");
    let after_call = written_with(&shown);
    assert!(after_call.len() > before, "{after_call:#?}");
    assert!(after_call.iter().all(|line| line.contains(" [LogCheck] ")), "{after_call:#?}");

    AccountProxy::new(&client, path).await.unwrap().set_label("Renamed").await.unwrap();
    folder_on_bus.refresh().await.expect_err("the folder stays down");
    let renamed = wait_for_line(" [Renamed] ").await;
    assert!(renamed.iter().all(|line| line.contains(&shown)), "{renamed:#?}");
}

/// Each way `k1drived` starts a task or a thread hands on the span it is started in.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_start_hands_on_the_span_it_is_made_in() {
    written();
    let span = account_span("Starts");
    let runtime = tokio::runtime::Handle::current();
    let mut tasks = tokio::task::JoinSet::new();
    let started = span.in_scope(|| {
        std::thread::scope(|scope| {
            task_start::scoped_thread(scope, || tracing::info!(target: "k1drived::task_start", "started: a scoped thread")).join().unwrap();
        });
        task_start::thread(std::thread::Builder::new(), || tracing::info!(target: "k1drived::task_start", "started: a thread")).unwrap().join().unwrap();
        task_start::task_in(&mut tasks, async { tracing::info!(target: "k1drived::task_start", "started: a task of a set") });
        [
            task_start::task(async { tracing::info!(target: "k1drived::task_start", "started: a task") }),
            task_start::task_on(&runtime, async { tracing::info!(target: "k1drived::task_start", "started: a task on a handle") }),
            task_start::blocking(|| tracing::info!(target: "k1drived::task_start", "started: a blocking job")),
        ]
    });
    for task in started {
        task.await.unwrap();
    }
    tasks.join_next().await.unwrap().unwrap();
    let mut lines = written_with("started: ");
    lines.sort();
    assert_eq!(lines.len(), 6, "{lines:#?}");
    assert!(lines.iter().all(|line| line.starts_with("<6>INFO [Starts] ")), "{lines:#?}");
}
