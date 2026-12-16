//! Long downloads and uploads as jobs in Plasma's progress ([`TransferJobs`], one per account and
//! way): a transfer still running after 2 seconds becomes a job; at most 5 are shown, the rest
//! as one "and N more files". A job ends as the daemon says its transfer ended
//! (`Transfers.DownloadEnded`, `UploadEnded`): done, failed with why, or gone without a word
//! when it stopped or will be tried again — a try again is a new job. The one for the rest ends
//! as its transfers did: done when all were, failed with why once one failed, gone without a
//! word once one stopped or will be tried again. The end and the list that no longer has the
//! transfer come in either order: a shown transfer that left the list waits for its end, and
//! an end holds its transfer out of every reading of the list that comes after it — one read
//! before the end, answered late, too: the daemon gives no id twice while it runs.

use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

use konedrive_dbus::rows::Transfer;
use konedrive_dbus::TransferOutcome;
use konedrive_text::CloudService;

pub const PROMOTE_AFTER: Duration = Duration::from_secs(2);
pub const MAX_VISIBLE: usize = 5;
/// How many ends are remembered, the last ones: far more than the transfers a list read
/// before them can hold.
const ENDS_REMEMBERED: usize = 1024;

/// Which way a [`TransferJobs`] tracks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Direction {
    Download,
    Upload,
}

/// A transfer that ended, as `Transfers.DownloadEnded` or `UploadEnded` says it: its list, its
/// id there, how it ended and why (a code, empty where there is nothing to say).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransferEnd {
    pub direction: Direction,
    pub id: u64,
    pub outcome: TransferOutcome,
    pub reason: String,
}

/// What a job's view is told.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobCommand {
    /// A new job, with its title and its one line.
    Start { id: u64, title: String, label: String, value: String },
    /// Its line, anew.
    Describe { id: u64, label: String, value: String },
    /// Its bytes: done, the size when known, and the speed when known.
    Progress { id: u64, done: u64, total: Option<u64>, speed: Option<u64> },
    /// Ended: with why, for a failure.
    Finish { id: u64, error: Option<String> },
    /// Gone with nothing to say: the transfer stopped or will be tried again, the setting was
    /// turned off, or the account went.
    Kill { id: u64 },
}

/// A job shown: its id and its last sample, for the speed.
#[derive(Debug, Clone)]
struct Job {
    id: u64,
    last: Option<(u64, Instant)>,
}

impl Job {
    fn progress(&mut self, done: u64, total: u64, now: Instant) -> JobCommand {
        let speed = match self.last {
            Some((last_done, at)) if now > at && done >= last_done => {
                let millis = now.duration_since(at).as_millis().max(1) as u64;
                Some((done - last_done).saturating_mul(1000) / millis)
            }
            _ => None,
        };
        self.last = Some((done, now));
        JobCommand::Progress { id: self.id, done, total: (total > 0).then_some(total), speed }
    }
}

#[derive(Debug, Clone)]
struct Entry {
    /// The full path it is listed under last.
    path: String,
    first_seen: Instant,
    seq: u64,
    done: u64,
    total: u64,
    job: Option<Job>,
    in_overflow: bool,
    /// Left the list while shown: waits for its end.
    has_left: bool,
}

/// What the job for the rest ends with once it holds none, by how the transfers that ended in
/// it ended.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
enum RestEnd {
    /// Every one was done, or none ended.
    #[default]
    Done,
    /// One stopped or will be tried again, and none failed.
    Quiet,
    /// One failed: why, of the last.
    Failed(String),
}

impl RestEnd {
    /// And a transfer that ended `outcome`, with `why`.
    fn and(self, outcome: TransferOutcome, why: &str) -> Self {
        match (self, outcome) {
            (_, TransferOutcome::Failed) => Self::Failed(why.to_owned()),
            (Self::Failed(why), _) => Self::Failed(why),
            (_, TransferOutcome::Retry | TransferOutcome::Stopped) => Self::Quiet,
            (end, TransferOutcome::Done) => end,
        }
    }

    fn command(self, id: u64) -> JobCommand {
        match self {
            Self::Done => JobCommand::Finish { id, error: None },
            Self::Failed(why) => JobCommand::Finish { id, error: Some(why) },
            Self::Quiet => JobCommand::Kill { id },
        }
    }
}

/// One account's jobs of one way, by the ids of the transfers.
#[derive(Debug)]
pub struct TransferJobs {
    direction: Direction,
    /// The service of the account the jobs are of, which their title names.
    cloud: CloudService,
    entries: HashMap<u64, Entry>,
    /// Transfers that ended, the last [`ENDS_REMEMBERED`]: not taken from a list again.
    ended: VecDeque<u64>,
    /// Of which service the ends are: how many times the service had left when they came.
    service_departures: u64,
    next_seq: u64,
    visible: Vec<u64>,
    overflow: Vec<u64>,
    overflow_job: Option<Job>,
    /// What the overflow job last said: its line, its bytes done and its size.
    overflow_said: (String, u64, u64),
    /// What the overflow job ends with.
    overflow_end: RestEnd,
}

/// The ids of the jobs, across every [`TransferJobs`].
#[derive(Debug, Default)]
pub struct JobIds(u64);

impl JobIds {
    fn next(&mut self) -> u64 {
        self.0 += 1;
        self.0
    }
}

fn file_name(path: &str) -> String {
    crate::folder_text::name(path).to_owned()
}

impl TransferJobs {
    pub fn new(direction: Direction) -> Self {
        Self {
            direction,
            cloud: CloudService::default(),
            entries: HashMap::new(),
            ended: VecDeque::new(),
            service_departures: 0,
            next_seq: 0,
            visible: Vec::new(),
            overflow: Vec::new(),
            overflow_job: None,
            overflow_said: (String::new(), 0, 0),
            overflow_end: RestEnd::Done,
        }
    }

    /// The jobs' title; `account` names the account when there are several.
    fn title(&self, account: &str) -> String {
        let way = match self.direction {
            Direction::Download => format!("Downloading from {}", self.cloud.name()),
            Direction::Upload => format!("Uploading to {}", self.cloud.name()),
        };
        if account.is_empty() {
            way.to_owned()
        } else {
            format!("{way} — {account}")
        }
    }

    fn new_job(&self, ids: &mut JobIds, account: &str, label: &str, value: String, out: &mut Vec<JobCommand>) -> Job {
        let id = ids.next();
        out.push(JobCommand::Start { id, title: self.title(account), label: label.to_owned(), value });
        Job { id, last: None }
    }

    /// The transfers listed now, in the order first seen. One renamed meanwhile keeps its job,
    /// which says the new name.
    pub fn reconcile(&mut self, rows: &[Transfer], account: &str, ids: &mut JobIds, now: Instant) -> Vec<JobCommand> {
        let mut out = Vec::new();
        for row in rows.iter().filter(|row| !self.ended.contains(&row.id)) {
            match self.entries.get_mut(&row.id) {
                None => {
                    let seq = self.next_seq;
                    self.next_seq += 1;
                    let entry =
                        Entry { path: row.path.clone(), first_seen: now, seq, done: row.done, total: row.total, job: None, in_overflow: false, has_left: false };
                    self.entries.insert(row.id, entry);
                }
                Some(entry) => {
                    entry.has_left = false;
                    if entry.path != row.path {
                        entry.path = row.path.clone();
                        if let Some(job) = &entry.job {
                            out.push(JobCommand::Describe { id: job.id, label: "File".to_owned(), value: file_name(&row.path) });
                        }
                    }
                    if (entry.done, entry.total) == (row.done, row.total) {
                        continue;
                    }
                    entry.done = row.done;
                    entry.total = row.total;
                    if let Some(job) = &mut entry.job {
                        out.push(job.progress(row.done, row.total, now));
                    }
                }
            }
        }
        let gone: Vec<u64> = self.entries.iter().filter(|(id, entry)| !entry.has_left && !rows.iter().any(|row| row.id == **id)).map(|(id, _)| *id).collect();
        for id in gone {
            let entry = self.entries.get_mut(&id).expect("listed above");
            if entry.job.is_some() || entry.in_overflow {
                // Shown already: its end says how it ended, and may come after the list.
                entry.has_left = true;
            } else {
                // Never shown: nothing to end.
                self.entries.remove(&id);
            }
        }
        if !self.overflow.is_empty() {
            self.update_overflow(account, ids, now, &mut out);
        }
        out
    }

    /// The transfer `id` ended `outcome`: its job ends done, or failed with `why`, or goes
    /// without a word for a transfer that stopped or will be tried again; one in the job for
    /// the rest leaves it, and that job ends as its transfers did once it holds none.
    pub fn end(&mut self, id: u64, outcome: TransferOutcome, why: &str, account: &str, ids: &mut JobIds, now: Instant) -> Vec<JobCommand> {
        let mut out = Vec::new();
        if !self.ended.contains(&id) {
            if self.ended.len() == ENDS_REMEMBERED {
                self.ended.pop_front();
            }
            self.ended.push_back(id);
        }
        let Some(entry) = self.entries.remove(&id) else { return out };
        if let Some(job) = entry.job {
            out.push(match outcome {
                TransferOutcome::Done => JobCommand::Finish { id: job.id, error: None },
                TransferOutcome::Failed => JobCommand::Finish { id: job.id, error: Some(why.to_owned()) },
                TransferOutcome::Retry | TransferOutcome::Stopped => JobCommand::Kill { id: job.id },
            });
            self.visible.retain(|shown| *shown != id);
        } else if entry.in_overflow {
            self.overflow.retain(|held| *held != id);
            self.overflow_end = std::mem::take(&mut self.overflow_end).and(outcome, why);
            self.update_overflow(account, ids, now, &mut out);
        }
        self.promote_from_overflow(account, ids, now, &mut out);
        out
    }

    /// The time passed: the transfers due are shown.
    pub fn tick(&mut self, account: &str, ids: &mut JobIds, now: Instant) -> Vec<JobCommand> {
        let mut out = Vec::new();
        let mut due: Vec<(u64, u64)> = self
            .entries
            .iter()
            .filter(|(_, entry)| !entry.has_left && entry.job.is_none() && !entry.in_overflow)
            .filter(|(_, entry)| now.duration_since(entry.first_seen) >= PROMOTE_AFTER)
            .map(|(id, entry)| (entry.seq, *id))
            .collect();
        // The earliest seen take the shown places first.
        due.sort();
        for (_, id) in due {
            self.promote(id, account, ids, now, &mut out);
        }
        out
    }

    /// The jobs are of an account of `cloud`: the title of each started from now names it.
    pub fn follow_account(&mut self, cloud: CloudService) {
        self.cloud = cloud;
    }

    /// The service has left `departures` times: the ends of one that left are forgotten, as the
    /// next gives ids anew. The only way ends are forgotten, but by the cap.
    pub fn follow_service(&mut self, departures: u64) {
        if self.service_departures != departures {
            self.ended.clear();
            self.service_departures = departures;
        }
    }

    /// The service is not read, or left the bus: every job shown fails. The ends are kept.
    pub fn fail_all(&mut self, reason: &str) -> Vec<JobCommand> {
        self.end_all(|id| JobCommand::Finish { id, error: Some(reason.to_owned()) })
    }

    /// The setting was turned off, or the account went: every job goes, saying nothing. The
    /// ends are kept, for the lists that come after them once the setting is on again.
    pub fn kill_all(&mut self) -> Vec<JobCommand> {
        self.end_all(|id| JobCommand::Kill { id })
    }

    fn end_all(&mut self, end: impl Fn(u64) -> JobCommand) -> Vec<JobCommand> {
        let mut ids: Vec<(u64, u64)> = self.entries.values().filter_map(|entry| entry.job.as_ref().map(|job| (entry.seq, job.id))).collect();
        ids.sort();
        let mut out: Vec<JobCommand> = ids.into_iter().map(|(_, id)| end(id)).collect();
        if let Some(job) = self.overflow_job.take() {
            out.push(end(job.id));
        }
        self.overflow_said = (String::new(), 0, 0);
        self.overflow_end = RestEnd::Done;
        self.entries.clear();
        self.visible.clear();
        self.overflow.clear();
        out
    }

    fn promote(&mut self, id: u64, account: &str, ids: &mut JobIds, now: Instant, out: &mut Vec<JobCommand>) {
        let Some(path) = self.entries.get(&id).map(|entry| entry.path.clone()) else { return };
        if self.visible.len() < MAX_VISIBLE {
            let mut job = self.new_job(ids, account, "File", file_name(&path), out);
            let entry = self.entries.get_mut(&id).expect("checked above");
            out.push(job.progress(entry.done, entry.total, now));
            entry.job = Some(job);
            self.visible.push(id);
        } else {
            self.entries.get_mut(&id).expect("checked above").in_overflow = true;
            self.overflow.push(id);
            self.update_overflow(account, ids, now, out);
        }
    }

    fn promote_from_overflow(&mut self, account: &str, ids: &mut JobIds, now: Instant, out: &mut Vec<JobCommand>) {
        if self.overflow.is_empty() || self.visible.len() >= MAX_VISIBLE {
            return;
        }
        let id = self.overflow.remove(0);
        if let Some(entry) = self.entries.get_mut(&id) {
            entry.in_overflow = false;
        }
        self.promote(id, account, ids, now, out);
        self.update_overflow(account, ids, now, out);
    }

    fn update_overflow(&mut self, account: &str, ids: &mut JobIds, now: Instant, out: &mut Vec<JobCommand>) {
        if self.overflow.is_empty() {
            let end = std::mem::take(&mut self.overflow_end);
            if let Some(job) = self.overflow_job.take() {
                out.push(end.command(job.id));
            }
            self.overflow_said = (String::new(), 0, 0);
            return;
        }
        let (mut done, mut total, mut total_known) = (0u64, 0u64, true);
        for id in &self.overflow {
            if let Some(entry) = self.entries.get(id) {
                done += entry.done;
                if entry.total > 0 {
                    total += entry.total;
                } else {
                    total_known = false;
                }
            }
        }
        let more = match self.overflow.len() {
            1 => "and 1 more file".to_owned(),
            count => format!("and {count} more files"),
        };
        let total = if total_known { total } else { 0 };
        let (said, said_done, said_total) = std::mem::take(&mut self.overflow_said);
        let mut job = match self.overflow_job.take() {
            Some(job) => {
                if said != more {
                    out.push(JobCommand::Describe { id: job.id, label: String::new(), value: more.clone() });
                }
                job
            }
            None => self.new_job(ids, account, "", more.clone(), out),
        };
        if job.last.is_none() || (said_done, said_total) != (done, total) {
            out.push(job.progress(done, total, now));
        }
        self.overflow_said = (more, done, total);
        self.overflow_job = Some(job);
    }
}

#[cfg(test)]
mod tests;
