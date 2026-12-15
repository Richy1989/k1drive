//! The restore of a file's earlier revision (issue #64), as the daemon sends it
//! (`konedrive_onedrive::drive::DriveClient::restore_revision`): one
//! `POST …/versions/{id}/restoreVersion` with no body, guarded by the file's eTag. A file in the
//! run folder is written three times, its revisions are listed, and the oldest is restored twice:
//! first with the eTag of the first write, then — when that one is refused — with the current one.
//! What is recorded is what the daemon's restore assumes, and what would let it drop the read of
//! the eTag it makes just before the restore (limitations log F305): whether OneDrive refuses the
//! stale guard `412`, what it answers the restore, whether the file has the revision's content at
//! once and a new cTag, whether the content it replaced is one more revision, and whether the delta
//! feed brings the new cTag. A stale guard that goes through is measured as the restore it is.

use konedrive_onedrive::drive::{DriveItem, WriteError};

use super::{follow, quickxor, show, Outcome, Run, T0};
use Outcome::{Fail, Manual, Pass};

impl Run {
    /// The restore check alone (`--only revisions`).
    pub async fn revisions(&mut self) -> Vec<(&'static str, Outcome)> {
        let mut done = Vec::new();
        if self.guard.refused().is_none() {
            let outcome = self.restored_revision().await;
            show(RESTORE, &outcome);
            done.push((RESTORE, outcome));
        }
        done
    }

    /// A restore with a stale eTag is refused `412`; one with the current eTag makes the oldest
    /// revision the file's content, at once, with a new cTag, one more revision, and the new
    /// cTag in the delta feed. A stale guard that goes through is that restore: what it changes
    /// is measured all the same, so that one run says all of it. A stale guard that goes
    /// through, a cTag that stays, or content that shows only a moment after the answer ends
    /// `LOOK`: the daemon's restore, and what it tells the user, are built on them.
    pub(super) async fn restored_revision(&mut self) -> Outcome {
        // Three sizes, so that a revision's size says which write it is.
        let contents = [self.content(1000), self.content(2000), self.content(3000)];
        let first = step!("revisions.bin", self.put("revisions.bin", contents[0].clone(), T0).await);
        let stale = first.e_tag.clone().unwrap_or_default();
        let second = step!("the second write", self.replace(&first.id, &stale, contents[1].clone(), T0 + 60).await);
        let etag = second.e_tag.clone().unwrap_or_default();
        step!("the third write", self.replace(&first.id, &etag, contents[2].clone(), T0 + 120).await);

        let listed = step!("the revisions", self.drive.list_revisions(&first.id).await);
        let Some(oldest) = listed.last().filter(|_| listed.len() >= 2) else {
            return Fail(format!("OneDrive lists {} revisions after three writes", listed.len()));
        };
        let Some(restored_content) = contents.iter().find(|content| oldest.size == Some(content.len() as u64)) else {
            return Fail(format!("the oldest revision {} has {:?} bytes: none of the three writes", oldest.id, oldest.size));
        };
        let before = step!("the file before the restore", self.drive.item(&first.id).await);
        let current = before.e_tag.clone().unwrap_or_default();

        let mut looks = Vec::new();
        let (guard, answered) = match self.drive.restore_revision(&first.id, &oldest.id, &stale).await {
            Err(WriteError::Changed) => {
                step!("the restore with the current eTag", self.drive.restore_revision(&first.id, &oldest.id, &current).await);
                (format!("a restore with the eTag of the first write was refused 412; with the current one revision {} was restored", oldest.id), self.status())
            }
            Ok(()) => {
                looks.push("If-Match is not honoured on restoreVersion, so the daemon's read of the eTag before it stays");
                (format!("a restore of revision {} with the eTag of the first write went through", oldest.id), self.status())
            }
            Err(e) => return Fail(format!("the restore with the eTag of the first write: {e}")),
        };

        let (restored, reads) = match self.restored(&first.id, &quickxor(restored_content)).await {
            Ok(restored) => restored,
            Err(why) => return Fail(format!("{guard}, answered {answered}, but {why}")),
        };
        self.note(&restored);
        let shown = if reads == 1 {
            "the file had its content at the first read after the answer".to_owned()
        } else {
            looks.push("the content shows only a moment after the answer, so the daemon's success text says too much");
            format!("the file had its content only at read {reads} after the answer")
        };
        let after = step!("the revisions after the restore", self.drive.list_revisions(&first.id).await);
        let more = after.len() as i64 - listed.len() as i64;
        let delta = self.delta_has(&first.id, restored.c_tag.as_deref()).await;
        let record = format!(
            "{guard}, answered {answered}; {shown}; {} revisions before, {} after; cTag {:?} → {:?}; {delta}",
            listed.len(),
            after.len(),
            before.c_tag,
            restored.c_tag
        );
        if more != 1 || !delta.starts_with("the delta feed has") {
            return Fail(format!("{record}{}", looks.iter().map(|look| format!("; {look}")).collect::<String>()));
        }
        if restored.c_tag.is_none() || restored.c_tag == before.c_tag {
            looks.push("the cTag did not change, so a listing may not see the restore");
        }
        if looks.is_empty() {
            Pass(record)
        } else {
            Manual(format!("{record}: {}", looks.join("; ")))
        }
    }

    /// The status of the last answer through the proxy, as words.
    fn status(&self) -> String {
        self.guard.last_status().map_or_else(|| "with no status".to_owned(), |status| status.to_string())
    }

    /// The file once its content hashes to `hash`, read a few times over the delta wait, and at
    /// which read it did: a restore OneDrive answers before it is done shows a moment later.
    async fn restored(&self, id: &str, hash: &str) -> Result<(DriveItem, u32), String> {
        const ATTEMPTS: u32 = 6;
        let mut last = None;
        for attempt in 1..=ATTEMPTS {
            let item = self.drive.item(id).await.map_err(|e| format!("reading the file after it: {e}"))?;
            if item.quick_xor_hash() == Some(hash) {
                return Ok((item, attempt));
            }
            last = item.quick_xor_hash().map(str::to_owned);
            if attempt < ATTEMPTS {
                tokio::time::sleep(self.delta_wait / ATTEMPTS).await;
            }
        }
        Err(format!("the file's hash is {last:?}, not the revision's {hash}"))
    }

    /// Whether the delta feed from the start of the run has the file with `c_tag`, read a few
    /// times over the delta wait.
    async fn delta_has(&self, id: &str, c_tag: Option<&str>) -> String {
        const ATTEMPTS: u32 = 6;
        let mut seen = None;
        for attempt in 1..=ATTEMPTS {
            match follow(&self.drive, &self.delta_link).await {
                Ok(latest) => {
                    seen = latest.get(id).map(|item| item.c_tag.clone());
                    if seen.as_ref().is_some_and(|tag| tag.as_deref() == c_tag) {
                        return "the delta feed has the new cTag".to_owned();
                    }
                }
                Err(e) => return format!("the delta feed could not be read: {e}"),
            }
            if attempt < ATTEMPTS {
                tokio::time::sleep(self.delta_wait / ATTEMPTS).await;
            }
        }
        match seen {
            Some(tag) => format!("the delta feed shows the file with cTag {tag:?}"),
            None => "the delta feed does not show the file".to_owned(),
        }
    }
}

pub const RESTORE: &str = "a revision is restored under its eTag, and what the restore changes";
