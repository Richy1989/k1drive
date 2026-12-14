//! Long downloads and uploads as jobs in Plasma's progress ([`TransferJobs`], one per account and
//! way): a transfer still running after 2 seconds becomes a job; at most 5 are shown, the rest
//! as one "and N more files"; a transfer that leaves the list is held 1.5 seconds, so that the
//! failure the activity log says a moment later ends it as one.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use konedrive_dbus::rows::Transfer;

pub const PROMOTE_AFTER: Duration = Duration::from_secs(2);
pub const REMOVAL_GRACE: Duration = Duration::from_millis(1500);
pub const MAX_VISIBLE: usize = 5;

/// Which way a [`TransferJobs`] tracks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Direction {
    Download,
    Upload,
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
    /// Gone with nothing to say: the setting was turned off, or the account went.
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
    first_seen: Instant,
    seq: u64,
    done: u64,
    total: u64,
    job: Option<Job>,
    in_overflow: bool,
    /// Left the list while shown: held until then for its failure.
    removal_until: Option<Instant>,
}

/// One account's jobs of one way.
#[derive(Debug)]
pub struct TransferJobs {
    direction: Direction,
    entries: HashMap<String, Entry>,
    next_seq: u64,
    visible: Vec<String>,
    overflow: Vec<String>,
    overflow_job: Option<Job>,
    /// What the overflow job last said: its line, its bytes done and its size.
    overflow_said: (String, u64, u64),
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
            entries: HashMap::new(),
            next_seq: 0,
            visible: Vec::new(),
            overflow: Vec::new(),
            overflow_job: None,
            overflow_said: (String::new(), 0, 0),
        }
    }

    /// The jobs' title; `account` names the account when there are several.
    fn title(&self, account: &str) -> String {
        let way = match self.direction {
            Direction::Download => "Downloading from OneDrive",
            Direction::Upload => "Uploading to OneDrive",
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

    /// The transfers listed now, in the order first seen.
    pub fn reconcile(&mut self, rows: &[Transfer], account: &str, ids: &mut JobIds, now: Instant) -> Vec<JobCommand> {
        let mut out = Vec::new();
        for row in rows {
            match self.entries.get_mut(&row.path) {
                None => {
                    let seq = self.next_seq;
                    self.next_seq += 1;
                    let entry = Entry {
                        first_seen: now,
                        seq,
                        done: row.done,
                        total: row.total,
                        job: None,
                        in_overflow: false,
                        removal_until: None,
                    };
                    self.entries.insert(row.path.clone(), entry);
                }
                Some(entry) => {
                    // Back within its grace: tracked as before.
                    entry.removal_until = None;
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
        let gone: Vec<String> = self
            .entries
            .iter()
            .filter(|(path, entry)| entry.removal_until.is_none() && !rows.iter().any(|row| &row.path == *path))
            .map(|(path, _)| path.clone())
            .collect();
        for path in gone {
            let entry = self.entries.get_mut(&path).expect("listed above");
            if entry.job.is_some() || entry.in_overflow {
                // Shown already: held, since a failed transfer leaves the list before its failure
                // is in the activity log.
                entry.removal_until = Some(now + REMOVAL_GRACE);
            } else {
                // Never shown: nothing to hold.
                self.finish(&path, None, account, ids, now, &mut out);
            }
        }
        if !self.overflow.is_empty() {
            self.update_overflow(account, ids, now, &mut out);
        }
        out
    }

    /// An event of the activity log: a failure of a transfer tracked ends its job with why.
    pub fn activity(&mut self, kind: &str, path: &str, why: &str, account: &str, ids: &mut JobIds, now: Instant) -> Vec<JobCommand> {
        let failure = match self.direction {
            Direction::Upload => kind == "upload-failed",
            Direction::Download => kind == "failed",
        };
        let mut out = Vec::new();
        if failure {
            self.finish(path, Some(why.to_owned()), account, ids, now, &mut out);
            self.promote_from_overflow(account, ids, now, &mut out);
        }
        out
    }

    /// The time passed: the transfers due are shown, and the held ones end as done.
    pub fn tick(&mut self, account: &str, ids: &mut JobIds, now: Instant) -> Vec<JobCommand> {
        let mut out = Vec::new();
        let mut due: Vec<(u64, String)> = self
            .entries
            .iter()
            .filter(|(_, entry)| entry.removal_until.is_none() && entry.job.is_none() && !entry.in_overflow)
            .filter(|(_, entry)| now.duration_since(entry.first_seen) >= PROMOTE_AFTER)
            .map(|(path, entry)| (entry.seq, path.clone()))
            .collect();
        // The earliest seen take the shown places first.
        due.sort();
        for (_, path) in due {
            self.promote(&path, account, ids, now, &mut out);
        }
        let expired: Vec<String> =
            self.entries.iter().filter(|(_, entry)| entry.removal_until.is_some_and(|until| now >= until)).map(|(path, _)| path.clone()).collect();
        for path in expired {
            self.finish(&path, None, account, ids, now, &mut out);
            self.promote_from_overflow(account, ids, now, &mut out);
        }
        out
    }

    /// The service left the bus: every job shown fails.
    pub fn fail_all(&mut self, reason: &str) -> Vec<JobCommand> {
        self.end_all(|id| JobCommand::Finish { id, error: Some(reason.to_owned()) })
    }

    /// The setting was turned off, or the account went: every job goes, saying nothing.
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
        self.entries.clear();
        self.visible.clear();
        self.overflow.clear();
        out
    }

    fn promote(&mut self, path: &str, account: &str, ids: &mut JobIds, now: Instant, out: &mut Vec<JobCommand>) {
        if !self.entries.contains_key(path) {
            return;
        }
        if self.visible.len() < MAX_VISIBLE {
            let mut job = self.new_job(ids, account, "File", file_name(path), out);
            let entry = self.entries.get_mut(path).expect("checked above");
            out.push(job.progress(entry.done, entry.total, now));
            entry.job = Some(job);
            self.visible.push(path.to_owned());
        } else {
            self.entries.get_mut(path).expect("checked above").in_overflow = true;
            self.overflow.push(path.to_owned());
            self.update_overflow(account, ids, now, out);
        }
    }

    fn finish(&mut self, path: &str, error: Option<String>, account: &str, ids: &mut JobIds, now: Instant, out: &mut Vec<JobCommand>) {
        let Some(entry) = self.entries.remove(path) else { return };
        if let Some(job) = entry.job {
            out.push(JobCommand::Finish { id: job.id, error });
            self.visible.retain(|shown| shown != path);
        } else if entry.in_overflow {
            self.overflow.retain(|held| held != path);
            self.update_overflow(account, ids, now, out);
        }
    }

    fn promote_from_overflow(&mut self, account: &str, ids: &mut JobIds, now: Instant, out: &mut Vec<JobCommand>) {
        if self.overflow.is_empty() || self.visible.len() >= MAX_VISIBLE {
            return;
        }
        let path = self.overflow.remove(0);
        if let Some(entry) = self.entries.get_mut(&path) {
            entry.in_overflow = false;
        }
        self.promote(&path, account, ids, now, out);
        self.update_overflow(account, ids, now, out);
    }

    fn update_overflow(&mut self, account: &str, ids: &mut JobIds, now: Instant, out: &mut Vec<JobCommand>) {
        if self.overflow.is_empty() {
            if let Some(job) = self.overflow_job.take() {
                out.push(JobCommand::Finish { id: job.id, error: None });
            }
            self.overflow_said = (String::new(), 0, 0);
            return;
        }
        let (mut done, mut total, mut total_known) = (0u64, 0u64, true);
        for path in &self.overflow {
            if let Some(entry) = self.entries.get(path) {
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
