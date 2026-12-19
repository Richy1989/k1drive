//! The store shared by the tasks of one folder: one thread owns each connection.

use std::path::PathBuf;

use super::{ReadStore, TreeError, TreeStore};

/// A job for a store's owner thread: a closure over the store, which sends
/// its own answer.
type Job = Box<dyn FnOnce(&mut TreeStore) + Send>;

/// Jobs a store's channel holds before a sender waits.
pub const QUEUE: usize = 1024;

/// Hands out the ids of the owner threads.
static NEXT_OWNER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

thread_local! {
    /// The id of the store this thread owns; 0 on any other thread.
    static OWNING: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// One thread that owns a connection and runs the jobs sent to it, one at a
/// time, in the order they arrive.
struct Owner {
    jobs: tokio::sync::mpsc::Sender<Job>,
    id: u64,
    /// True once the thread has dropped its connection ([`Store::close`]).
    closed: tokio::sync::watch::Receiver<bool>,
}

impl Owner {
    /// Starts the thread. It ends, dropping the connection, once every
    /// sender is gone and the jobs already queued have run.
    fn spawn(mut store: TreeStore, name: &str) -> Self {
        let id = NEXT_OWNER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let (jobs, mut queue) = tokio::sync::mpsc::channel::<Job>(QUEUE);
        let (closing, closed) = tokio::sync::watch::channel(false);
        // The thread's lines are in the span the store is opened in, as a task's started there.
        let span = tracing::Span::current();
        std::thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                let _span = span.enter();
                OWNING.with(|owning| owning.set(id));
                while let Some(job) = queue.blocking_recv() {
                    // A job that panics answers nobody (its caller gets an error);
                    // its transaction, if any, is rolled back as it is dropped.
                    if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| job(&mut store))).is_err() {
                        tracing::error!("a job of the tree store panicked; the store goes on");
                    }
                    // What the job changed of a folder's emblem is told once it is committed.
                    if let Err(error) = store.report_counts_below_turned() {
                        tracing::warn!("the folders whose emblem may have changed could not be told: {error}");
                    }
                }
                // The connection is closed before anyone is told so.
                drop(store);
                let _ = closing.send(true);
            })
            .expect("the tree store's thread starts");
        Owner { jobs, id, closed }
    }

    /// A call from inside one of this owner's jobs would wait for itself:
    /// a bug, which panics in debug and test builds and is an error otherwise.
    fn refuse_reentry(&self) -> Result<(), TreeError> {
        if OWNING.with(|owning| owning.get()) != self.id {
            return Ok(());
        }
        debug_assert!(false, "a job of the tree store called the store: it would wait for itself");
        Err(TreeError::Io(std::io::Error::other("a job of the tree store called the store")))
    }

    fn job<T: Send + 'static>(
        f: impl FnOnce(&mut TreeStore) -> Result<T, TreeError> + Send + 'static,
    ) -> (Job, tokio::sync::oneshot::Receiver<Result<T, TreeError>>) {
        let (answer, answered) = tokio::sync::oneshot::channel();
        let job: Job = Box::new(move |store| {
            let _ = answer.send(f(store));
        });
        (job, answered)
    }

    async fn call<T: Send + 'static>(&self, f: impl FnOnce(&mut TreeStore) -> Result<T, TreeError> + Send + 'static) -> Result<T, TreeError> {
        self.refuse_reentry()?;
        let (job, answered) = Self::job(f);
        self.jobs.send(job).await.map_err(|_| stopped())?;
        answered.await.map_err(|_| failed())?
    }

    fn call_blocking<T: Send + 'static>(&self, f: impl FnOnce(&mut TreeStore) -> Result<T, TreeError> + Send + 'static) -> Result<T, TreeError> {
        self.refuse_reentry()?;
        let (job, answered) = Self::job(f);
        self.jobs.blocking_send(job).map_err(|_| stopped())?;
        answered.blocking_recv().map_err(|_| failed())?
    }
}

fn stopped() -> TreeError {
    TreeError::Io(std::io::Error::other("the tree store's thread has stopped"))
}

fn failed() -> TreeError {
    TreeError::Io(std::io::Error::other("a job of the tree store failed"))
}

/// The store, shared by the tasks of one folder: the listing, the
/// mount, the plan's task and the D-Bus queries. One thread owns
/// its connection, and everyone else sends it jobs: `call` from
/// async code, `call_blocking` from plain threads. Only that thread holds a
/// read-write connection to the store; the bus's reads go to a second,
/// read-only connection with a thread of its own, and the reading of the space
/// below a directory, which goes over every row there, to a third.
#[derive(Clone)]
pub struct Store {
    owner: std::sync::Arc<Owner>,
    /// The read-only connection's owner ([`Store::read`]), started when
    /// first used; `None` inside when it cannot be opened.
    reader: std::sync::Arc<std::sync::OnceLock<Option<Owner>>>,
    /// As `reader`, for [`Store::read_space_breakdown`] alone.
    space_reader: std::sync::Arc<std::sync::OnceLock<Option<Owner>>>,
    path: Option<PathBuf>,
}

impl Store {
    pub fn new(store: TreeStore) -> Self {
        let path = store.path.clone();
        let owner = Owner::spawn(store, "k1drive-store");
        Self {
            owner: std::sync::Arc::new(owner),
            reader: Default::default(),
            space_reader: Default::default(),
            path,
        }
    }

    /// Lets go of this handle and waits until the store's connections are closed: that is,
    /// until every other clone has been dropped too and the owner threads have ended. For
    /// whoever removes the store's files, which must not go while a connection is open:
    /// SQLite's last close removes the journal beside the database by name, and would
    /// take a newer store's with it. The caller bounds the wait.
    pub fn close(self) -> impl std::future::Future<Output = ()> + Send + 'static {
        let mut waits = vec![self.owner.closed.clone()];
        for reader in [&self.reader, &self.space_reader] {
            if let Some(Some(reader)) = reader.get() {
                waits.push(reader.closed.clone());
            }
        }
        drop(self);
        async move {
            for mut closed in waits {
                // An owner thread that ended without saying so has closed too.
                let _ = closed.wait_for(|closed| *closed).await;
            }
        }
    }

    /// Runs `f` on the store's thread and waits for its answer: for async
    /// code. Jobs run one at a time, in the order they arrive; `f` may hold a
    /// transaction, and must never await, block on anything but SQLite, or
    /// call the store.
    pub async fn call<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut TreeStore) -> Result<T, TreeError> + Send + 'static,
    ) -> Result<T, TreeError> {
        self.owner.call(f).await
    }

    /// [`call`](Self::call) for plain threads (the mount's write-operation thread, the
    /// body of a `spawn_blocking`): waits for the answer.
    /// On an async runtime's thread it panics (tokio refuses to block there).
    pub fn call_blocking<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut TreeStore) -> Result<T, TreeError> + Send + 'static,
    ) -> Result<T, TreeError> {
        self.owner.call_blocking(f)
    }

    /// The owner in `reader` of a read-only connection, its thread named `name`, started
    /// when first asked for; `None` for a store in memory, or one that cannot be opened for
    /// reading alone.
    fn start_reader<'a>(&self, reader: &'a std::sync::OnceLock<Option<Owner>>, name: &str) -> Option<&'a Owner> {
        let path = self.path.as_ref()?;
        reader
            .get_or_init(|| match TreeStore::open_read_only(path) {
                Ok(opened) => Some(Owner::spawn(opened, name)),
                Err(e) => {
                    tracing::warn!("the tree store cannot be opened for reading alone ({e}): {name} is not started");
                    None
                }
            })
            .as_ref()
    }

    /// The owner of the connection the bus and the plan read through.
    fn reader(&self) -> Option<&Owner> {
        self.start_reader(&self.reader, "k1drive-store-read")
    }

    /// Runs `job` on the thread of the store's read-only connection, which never waits for
    /// a writer and sees what was last committed; on the store's own thread for a store in
    /// memory, or one whose second connection cannot be opened. What every read of the
    /// shared store goes through, whatever view of the store it hands out.
    pub(crate) async fn call_reading_connection<T: Send + 'static>(&self, job: impl FnOnce(&mut TreeStore) -> Result<T, TreeError> + Send + 'static) -> Result<T, TreeError> {
        match self.reader() {
            Some(reader) => reader.call(job).await,
            None => self.call(job).await,
        }
    }

    /// [`call_reading_connection`](Self::call_reading_connection) for plain threads.
    pub(crate) fn call_reading_connection_blocking<T: Send + 'static>(&self, job: impl FnOnce(&mut TreeStore) -> Result<T, TreeError> + Send + 'static) -> Result<T, TreeError> {
        match self.reader() {
            Some(reader) => reader.call_blocking(job),
            None => self.call_blocking(job),
        }
    }

    /// Runs `job` on the thread of the connection that reads the space alone, so that neither
    /// the plan's reads nor the bus's wait for it; where there is none, as
    /// [`call_reading_connection`](Self::call_reading_connection).
    pub(crate) async fn call_space_reading_connection<T: Send + 'static>(&self, job: impl FnOnce(&mut TreeStore) -> Result<T, TreeError> + Send + 'static) -> Result<T, TreeError> {
        match self.start_reader(&self.space_reader, "k1drive-store-space") {
            Some(reader) => reader.call(job).await,
            None => self.call_reading_connection(job).await,
        }
    }

    /// Runs `f` on the store's read-only connection, which never waits for a
    /// writer and sees what was last committed: the bus's lists and
    /// sums. A store in memory, or one whose second connection cannot be
    /// opened, is read through its own thread; `f` is handed the same
    /// [`ReadStore`] either way.
    pub async fn read<T: Send + 'static>(&self, f: impl FnOnce(&ReadStore<'_>) -> Result<T, TreeError> + Send + 'static) -> Result<T, TreeError> {
        self.call_reading_connection(move |store: &mut TreeStore| f(&ReadStore::of(store))).await
    }

    /// [`read`](Self::read) for plain threads.
    pub fn read_blocking<T: Send + 'static>(&self, f: impl FnOnce(&ReadStore<'_>) -> Result<T, TreeError> + Send + 'static) -> Result<T, TreeError> {
        self.call_reading_connection_blocking(move |store: &mut TreeStore| f(&ReadStore::of(store)))
    }

    /// Puts what was last committed on disk, as a commit with `synchronous = FULL` would: the
    /// store's write-ahead log synced. The store commits with `NORMAL`, whose last commits a
    /// power loss may take back; this is for a caller that tells a program its change is on
    /// disk (an fsync of a directory). Nothing for a store in memory, or one with no log on
    /// disk: nothing waits in it.
    pub fn sync_write_ahead_log(&self) -> std::io::Result<()> {
        let Some(path) = &self.path else { return Ok(()) };
        let mut log = path.clone().into_os_string();
        log.push("-wal");
        match std::fs::File::open(&log) {
            Ok(log) => log.sync_all(),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        }
    }

    /// How many handles of this store there are, this one among them: what a test asks to
    /// see that a part it stopped and dropped holds none any more.
    #[cfg(any(test, feature = "testing"))]
    pub fn count_handles(&self) -> usize {
        std::sync::Arc::strong_count(&self.owner)
    }

}
