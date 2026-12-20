//! The process that makes the inotify bridge's system calls in the mount (`docs/design/mount.md`
//! §9): the program itself, started with [`ARGUMENT`], one for each mount.
//!
//! **Why a process of its own.** The daemon answers what the mount is asked. A thread of the
//! daemon that is in a system call in the mount when the daemon is killed waits for an answer
//! nobody gives, and cannot be ended: the kernel cuts the mount's connection only when the last
//! thread of the daemon is gone, and that thread is it. The process stayed for good, with it a
//! folder that let nobody in and that no new daemon could take over. Another process is let
//! go when the connection is cut, as any program that has the folder open is.
//!
//! **State owned:** the helper's process and the daemon's end of the socket to it. The helper has
//! the other end as its standard input and nothing else of the daemon's: no descriptor, no
//! environment.
//!
//! **What is said on the socket.** First the helper's thread id, which is how the mount knows
//! its requests. Then, for each system call, its kind (a byte), the length of its path (four
//! bytes) and the path; and back the call's errno, 0 when it went through. Numbers are four bytes
//! in the machine's order. The helper ends when the socket does, and by no signal that asks it
//! to: systemd sends the daemon's SIGTERM to it as well, and the daemon's own stop comes first.
//!
//! **Tested without the rest**, as a process, in a directory in the mount's place:
// test: a_system_call_is_made_by_the_helper_and_its_error_told
// test: the_helper_ends_with_the_socket_and_not_by_a_signal_that_asks
// test: a_helper_that_is_gone_is_told_from_a_call_that_failed

use std::ffi::{CString, OsStr};
use std::io::{Error, ErrorKind, Read, Write};
use std::os::fd::{FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::net::UnixStream;
#[cfg(not(test))]
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use super::backing_directory::{to_mode_bits, EntryKind, WriteBits};
use super::item_announcements::AnnouncementSystemCall;

/// What the program is started with to be the helper. Not for a person, and in no usage.
const ARGUMENT: &str = "--announce-through-the-mount";

/// How long a helper just started is waited for, to say its thread id.
const START_WAIT: Duration = Duration::from_secs(10);

/// Makes the program the helper, and never returns, when it was started as one. The first thing
/// in the `main` of a program that serves a mount, before any thread and any descriptor of it.
pub fn run_if_asked() {
    if std::env::args_os().nth(1).as_deref() != Some(OsStr::new(ARGUMENT)) {
        return;
    }
    // What the daemon had open and did not mark to be closed: the connection of a mount that is
    // being made just now, which the helper would keep from being cut.
    // SAFETY: no thread runs yet and nothing here has a descriptor above the standard ones.
    unsafe { libc::syscall(libc::SYS_close_range, 3 as libc::c_uint, libc::c_uint::MAX, 0 as libc::c_uint) };
    run();
    std::process::exit(0);
}

/// The helper: makes the system calls asked for on its standard input until that ends.
fn run() {
    // SAFETY: signals set to be ignored, before anything is asked for; and the standard input,
    // which is the socket and used by nothing else.
    let mut socket = unsafe {
        for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
            libc::signal(signal, libc::SIG_IGN);
        }
        UnixStream::from(OwnedFd::from_raw_fd(0))
    };
    // SAFETY: a system call that takes nothing and cannot fail.
    let thread_id = unsafe { libc::gettid() } as u32;
    let _ = socket.write_all(&thread_id.to_ne_bytes()).and_then(|()| answer_calls(&mut socket));
}

/// Answers one call after the other; an error is the daemon's end of the socket gone.
fn answer_calls(socket: &mut UnixStream) -> std::io::Result<()> {
    loop {
        let (mut kind, mut length) = ([0], [0; 4]);
        socket.read_exact(&mut kind)?;
        socket.read_exact(&mut length)?;
        let mut path = vec![0; u32::from_ne_bytes(length) as usize];
        socket.read_exact(&mut path)?;
        let errno = make_system_call(kind[0], path).err().map_or(0, |error| error.raw_os_error().unwrap_or(libc::EINVAL));
        socket.write_all(&errno.to_ne_bytes())?;
    }
}

/// The byte that says which system call, and the path in the folder.
fn to_kind_and_path(system_call: &AnnouncementSystemCall) -> (u8, &Path) {
    match system_call {
        AnnouncementSystemCall::Mkdir(path) => (b'd', path),
        AnnouncementSystemCall::Mknod(path) => (b'f', path),
        AnnouncementSystemCall::Rmdir(path) => (b'r', path),
        AnnouncementSystemCall::Unlink(path) => (b'u', path),
        AnnouncementSystemCall::Utimensat(path) => (b't', path),
    }
}

fn make_system_call(kind: u8, path: Vec<u8>) -> std::io::Result<()> {
    let path = CString::new(path)?;
    // SAFETY: plain system calls on a path this function owns.
    let answer = unsafe {
        match kind {
            b'd' => libc::mkdir(path.as_ptr(), to_mode_bits(EntryKind::Directory, WriteBits::Present)),
            b'f' => libc::mknod(path.as_ptr(), libc::S_IFREG | to_mode_bits(EntryKind::File, WriteBits::Present), 0),
            b'r' => libc::rmdir(path.as_ptr()),
            b'u' => libc::unlink(path.as_ptr()),
            b't' => libc::utimensat(libc::AT_FDCWD, path.as_ptr(), std::ptr::null(), 0),
            _ => return Err(ErrorKind::InvalidInput.into()),
        }
    };
    match answer {
        0 => Ok(()),
        _ => Err(Error::last_os_error()),
    }
}

/// What came of a system call asked of the helper.
#[derive(Debug)]
pub(super) enum HelperAnswer {
    Made,
    /// The call failed, with this error.
    Failed(Error),
    /// No answer: the helper is gone, and whether the call was made is not known.
    HelperGone(Error),
}

/// The daemon's side of one helper, which ends with it.
pub(super) struct AnnouncingHelper {
    /// `None` once it is dropped, which ends the helper.
    socket: Option<UnixStream>,
    process: Child,
    thread_id: u32,
}

impl AnnouncingHelper {
    /// Starts a helper, and waits until it said its thread id.
    pub(super) fn start() -> std::io::Result<Self> {
        let (socket, of_helper) = UnixStream::pair()?;
        let process = command().stdin(Stdio::from(OwnedFd::from(of_helper))).stdout(Stdio::null()).current_dir("/").spawn()?;
        let mut helper = AnnouncingHelper { socket: Some(socket), process, thread_id: 0 };
        helper.thread_id = helper.read_thread_id()?;
        Ok(helper)
    }

    fn read_thread_id(&self) -> std::io::Result<u32> {
        let mut socket = self.socket()?;
        let mut thread_id = [0; 4];
        socket.set_read_timeout(Some(START_WAIT))?;
        socket.read_exact(&mut thread_id)?;
        socket.set_read_timeout(None)?;
        Ok(u32::from_ne_bytes(thread_id))
    }

    fn socket(&self) -> std::io::Result<&UnixStream> {
        self.socket.as_ref().ok_or_else(|| ErrorKind::NotConnected.into())
    }

    /// The kernel's id of the thread the helper's requests come from.
    pub(super) fn thread_id(&self) -> u32 {
        self.thread_id
    }

    /// Has `system_call` made at its path in `folder`, and waits for what came of it.
    pub(super) fn make(&self, folder: &Path, system_call: &AnnouncementSystemCall) -> HelperAnswer {
        match self.ask(folder, system_call) {
            Ok(0) => HelperAnswer::Made,
            Ok(errno) => HelperAnswer::Failed(Error::from_raw_os_error(errno)),
            Err(error) => HelperAnswer::HelperGone(error),
        }
    }

    fn ask(&self, folder: &Path, system_call: &AnnouncementSystemCall) -> std::io::Result<i32> {
        let mut socket = self.socket()?;
        let (kind, path) = to_kind_and_path(system_call);
        let path = folder.join(path);
        let path = path.as_os_str().as_bytes();
        let mut message = vec![kind];
        message.extend((path.len() as u32).to_ne_bytes());
        message.extend(path);
        socket.write_all(&message)?;
        let mut errno = [0; 4];
        socket.read_exact(&mut errno)?;
        Ok(i32::from_ne_bytes(errno))
    }
}

impl Drop for AnnouncingHelper {
    /// Ends the helper and waits for its end. It is in no call that the daemon still waits for;
    /// one that did not say its thread id in time is killed, not waited for without end.
    fn drop(&mut self) {
        self.socket = None;
        if self.thread_id == 0 {
            let _ = self.process.kill();
        }
        let _ = self.process.wait();
    }
}

/// The program that runs, as the helper: by the kernel's link to it, which holds also after an
/// update put another one at its path.
#[cfg(not(test))]
fn command() -> Command {
    let mut command = Command::new("/proc/self/exe");
    command.arg0("k1drived").arg(ARGUMENT).env_clear();
    command
}

/// The tests' program, as the helper: the one test that is it.
#[cfg(test)]
fn command() -> Command {
    let mut command = Command::new("/proc/self/exe");
    command.args(["--exact", "mount::announcing_helper::tests::this_program_as_the_helper", "--nocapture"]).env(tests::AS_THE_HELPER, "1").stderr(Stdio::null());
    command
}

#[cfg(test)]
mod tests;
