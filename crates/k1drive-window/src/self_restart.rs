//! A newer package was installed while K1Drive ran: its daemon comes back as the new build,
//! and the program file this process runs was replaced. Then the window ends as Quit would, and
//! the installed program starts in its place ([`SelfRestart`]).

use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// The file a path names: its device and inode.
fn identity(path: &Path) -> Option<(u64, u64)> {
    std::fs::metadata(path).ok().map(|metadata| (metadata.dev(), metadata.ino()))
}

/// Whether the program file was replaced, and whether a restart was asked for already.
#[derive(Debug)]
pub struct SelfRestart {
    pub program: PathBuf,
    /// The file this process runs, whatever is at `program` by now.
    running: Option<(u64, u64)>,
    asked: bool,
}

impl SelfRestart {
    /// The running program; `program` is its path, read before anything was installed over it.
    pub fn new(program: PathBuf) -> Self {
        Self::with(program, Path::new("/proc/self/exe"))
    }

    pub fn with(program: PathBuf, running: &Path) -> Self {
        Self { program, running: identity(running), asked: false }
    }

    /// Another file is at the program's path, and it can be run: not an update half done.
    fn replaced(&self) -> bool {
        let Some(running) = self.running else { return false };
        let executable = std::fs::metadata(&self.program).is_ok_and(|metadata| metadata.mode() & 0o111 != 0);
        identity(&self.program).is_some_and(|now| now != running) && executable
    }

    /// The daemon is another build (`mismatch` says so): the program restarts when its file
    /// was replaced, once.
    pub fn wanted(&mut self, mismatch: &str) -> bool {
        if self.asked || mismatch.is_empty() || !self.replaced() {
            return false;
        }
        tracing::info!("the daemon is another build and this program was replaced: restarting");
        self.asked = true;
        true
    }
}

#[cfg(test)]
mod tests;
