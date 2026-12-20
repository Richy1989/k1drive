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
//! **One mount, and no other folder.** The helper opens the folder once, when it starts, and is
//! refused it where it is not the very mount it is for ([`MountIdentity`]): a mount that is not known
//! has no helper. Every call is made from that descriptor, never by
//! the folder's path: after the mount is gone, a call that comes late fails, where by the path it
//! would remove a file in the folder on disk, or in the next mount over it. A path that leads out of
//! the folder, over a link or into another mount, is refused.
//!
//! **Whose request it is.** The mount does nothing at a request of a helper, and what it is asked at
//! one of anybody else: a file announced as gone would be deleted. So a helper's thread id stands in
//! the [`HelperThreads`] from before its first request until the kernel says that its process ended,
//! when none of its requests is left; only then can another process get the id.
//!
//! **What is said on the socket.** First the helper's thread id, which is how the mount knows
//! its requests. Then, as a call like the others, the folder to open. Then, for each system call, its kind (a byte), the length of its path (four
//! bytes) and the path; and back the call's errno, 0 when it went through. Numbers are four bytes
//! in the machine's order. The helper ends when the socket does, and by no signal that asks it
//! to: systemd sends the daemon's SIGTERM to it as well, and the daemon's own stop comes first.
//!
//! **Tested without the rest**, as a process, in a directory in the mount's place:
// test: a_system_call_is_made_by_the_helper_and_its_error_told
// test: the_helper_ends_with_the_socket_and_not_by_a_signal_that_asks
// test: a_helper_let_go_ends_by_itself_whoever_has_its_socket_too
// test: a_helper_that_is_gone_is_told_from_a_call_that_failed
// test: a_helper_stays_in_the_folder_it_opened
// test: a_helper_is_not_started_in_a_folder_that_is_not_its_mount
// test: a_helper_follows_no_path_out_of_its_folder
// test: a_helper_that_does_not_end_is_killed_and_known_until_it_has_ended

use std::ffi::{CString, OsStr};
use std::net::Shutdown;
use std::io::{Error, ErrorKind, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::net::UnixStream;
#[cfg(not(test))]
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::backing_directory::{to_mode_bits, EntryKind, WriteBits};
use super::fuse_connection::MountIdentity;
use super::item_announcements::AnnouncementSystemCall;

/// What the program is started with to be the helper. Not for a person, and in no usage.
const ARGUMENT: &str = "--announce-through-the-mount";

/// How long a helper just started is waited for, to say its thread id.
const START_WAIT: Duration = Duration::from_secs(10);

/// How long a helper is waited for to end by itself, once its socket is closed.
pub(super) const END_WAIT: Duration = Duration::from_secs(2);

/// The thread ids of the helpers of one mount whose processes have not ended.
pub(super) type HelperThreads = Arc<Mutex<Vec<u32>>>;

/// Makes the program the helper, and never returns, when it was started as one. The first thing
/// in the `main` of a program that serves a mount, before any thread and any descriptor of it.
pub fn run_if_asked() {
    if std::env::args_os().nth(1).as_deref() != Some(OsStr::new(ARGUMENT)) {
        return;
    }
    // What the daemon had open and did not mark to be closed: the connection of a mount that is
    // being made just now, which the helper would keep from being cut.
    // SAFETY: no thread runs yet and nothing here has a descriptor above the standard ones.
    let is_closed = unsafe { libc::syscall(libc::SYS_close_range, 3 as libc::c_uint, libc::c_uint::MAX, 0 as libc::c_uint) } == 0;
    if !is_closed && close_each().is_err() {
        // With one of them open it would be what it is there to prevent.
        std::process::exit(1);
    }
    run();
    std::process::exit(0);
}

/// Closes every descriptor above the standard ones, one by one: for a kernel that closes no range.
fn close_each() -> std::io::Result<()> {
    let open: Vec<i32> = std::fs::read_dir("/proc/self/fd")?.filter_map(|entry| entry.ok()?.file_name().to_str()?.parse().ok()).collect();
    for descriptor in open.into_iter().filter(|descriptor| *descriptor > 2) {
        // SAFETY: as of the range: nothing here has one of them. The directory's own is closed already.
        unsafe { libc::close(descriptor) };
    }
    Ok(())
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
    let mut folder = None;
    loop {
        let (mut kind, mut length) = ([0], [0; 4]);
        socket.read_exact(&mut kind)?;
        socket.read_exact(&mut length)?;
        let mut path = vec![0; u32::from_ne_bytes(length) as usize];
        socket.read_exact(&mut path)?;
        let made = match (kind[0], &folder) {
            (OPEN, _) => open_mount(&path).map(|opened| folder = Some(opened)),
            #[cfg(test)]
            (OPEN_UNCHECKED, _) => open_folder(&path).map(|opened| folder = Some(opened)),
            (kind, Some(folder)) => make_system_call(folder, kind, path),
            (_, None) => Err(ErrorKind::InvalidInput.into()),
        };
        let errno = made.err().map_or(0, |error| error.raw_os_error().unwrap_or(libc::EINVAL));
        socket.write_all(&errno.to_ne_bytes())?;
    }
}

/// The byte that asks for the folder to be opened; what follows is the identity of its mount
/// ([`MountIdentity::to_bytes`]) and its path.
const OPEN: u8 = b'o';

/// The byte that asks for a directory in a mount's place to be opened; what follows is its path. The
/// program that is installed knows no such request.
#[cfg(test)]
const OPEN_UNCHECKED: u8 = b'O';

/// Where a helper makes its calls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum HelperPlace {
    /// In this mount, and in no other folder.
    Mount(MountIdentity),
    /// In whatever directory is at the path: for tests without a mount.
    #[cfg(test)]
    UncheckedDirectory,
}

/// The folder of `asked` ([`OPEN`]), opened, if it is the mount it is said to be.
fn open_mount(asked: &[u8]) -> std::io::Result<OwnedFd> {
    let (identity, path) = asked.split_first_chunk().ok_or(ErrorKind::InvalidInput)?;
    let identity = MountIdentity::from_bytes(identity).ok_or(ErrorKind::InvalidInput)?;
    let folder = open_folder(path)?;
    // Asked of what is open, which stays what it is.
    if identity.of_open_folder(&folder)? != identity {
        return Err(Error::from_raw_os_error(libc::ENOTCONN));
    }
    Ok(folder)
}

fn open_folder(path: &[u8]) -> std::io::Result<OwnedFd> {
    let path = CString::new(path)?;
    // SAFETY: plain system calls on a path this function owns; the descriptor is owned from here on.
    unsafe {
        match libc::open(path.as_ptr(), libc::O_PATH | libc::O_DIRECTORY | libc::O_CLOEXEC) {
            -1 => Err(Error::last_os_error()),
            descriptor => Ok(OwnedFd::from_raw_fd(descriptor)),
        }
    }
}

/// The kernel's `struct open_how` (`openat2`).
#[repr(C)]
struct OpenHow {
    flags: u64,
    mode: u64,
    resolve: u64,
}

/// `RESOLVE_NO_XDEV`, `RESOLVE_NO_MAGICLINKS`, `RESOLVE_NO_SYMLINKS` and `RESOLVE_BENEATH`: into no
/// other mount, over no link, and never up out of the folder.
const STRAIGHT_DOWN: u64 = 0x01 | 0x02 | 0x04 | 0x08;

/// The directory at `path` below `folder`, opened by a way straight down ([`STRAIGHT_DOWN`]).
fn open_below(folder: &OwnedFd, path: &[u8]) -> std::io::Result<OwnedFd> {
    let path = CString::new(path)?;
    let how = OpenHow { flags: (libc::O_PATH | libc::O_DIRECTORY | libc::O_CLOEXEC) as u64, mode: 0, resolve: STRAIGHT_DOWN };
    // SAFETY: a system call that reads a path and a value this function owns; the descriptor is owned
    // from here on.
    unsafe {
        match libc::syscall(libc::SYS_openat2, folder.as_raw_fd(), path.as_ptr(), &how, std::mem::size_of::<OpenHow>()) {
            -1 => Err(Error::last_os_error()),
            descriptor => Ok(OwnedFd::from_raw_fd(descriptor as i32)),
        }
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

/// The system call of `kind` at `path` in `folder`: names alone, one below the other.
fn make_system_call(folder: &OwnedFd, kind: u8, path: Vec<u8>) -> std::io::Result<()> {
    if path.split(|byte| *byte == b'/').any(|name| matches!(name, b"" | b"." | b"..")) {
        return Err(ErrorKind::InvalidInput.into());
    }
    // The directory first, and then one name in it, which none of the calls follows as a link.
    let (parent, name) = match path.iter().rposition(|byte| *byte == b'/') {
        Some(at) => (Some(open_below(folder, &path[..at])?), &path[at + 1..]),
        None => (None, &path[..]),
    };
    let (folder, path) = (parent.as_ref().unwrap_or(folder).as_raw_fd(), CString::new(name)?);
    // SAFETY: plain system calls on a path this function owns.
    let answer = unsafe {
        match kind {
            b'd' => libc::mkdirat(folder, path.as_ptr(), to_mode_bits(EntryKind::Directory, WriteBits::Present)),
            b'f' => libc::mknodat(folder, path.as_ptr(), libc::S_IFREG | to_mode_bits(EntryKind::File, WriteBits::Present), 0),
            b'r' => libc::unlinkat(folder, path.as_ptr(), libc::AT_REMOVEDIR),
            b'u' => libc::unlinkat(folder, path.as_ptr(), 0),
            b't' => libc::utimensat(folder, path.as_ptr(), std::ptr::null(), libc::AT_SYMLINK_NOFOLLOW),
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
    /// `None` once it is dropped.
    process: Option<Child>,
    /// 0 until the helper said it.
    thread_id: u32,
    threads: HelperThreads,
}

impl AnnouncingHelper {
    /// Starts a helper, which is asked nothing yet, and answers nothing before
    /// [`open`](Self::open).
    pub(super) fn spawn(threads: &HelperThreads) -> std::io::Result<Self> {
        let (socket, of_helper) = UnixStream::pair()?;
        let process = command().stdin(Stdio::from(OwnedFd::from(of_helper))).stdout(Stdio::null()).current_dir("/").spawn()?;
        Ok(AnnouncingHelper { socket: Some(socket), process: Some(process), thread_id: 0, threads: Arc::clone(threads) })
    }

    /// Has the helper open `folder`, where it is `place`; waits until its thread id stands in the
    /// [`HelperThreads`] and it has the folder open. It is of no use where this fails.
    pub(super) fn open(&mut self, folder: &Path, place: HelperPlace) -> std::io::Result<()> {
        self.socket()?.set_read_timeout(Some(START_WAIT))?;
        self.thread_id = self.read_thread_id()?;
        crate::panic::lock(&self.threads).push(self.thread_id);
        let path = folder.as_os_str().as_bytes();
        let answer = match place {
            HelperPlace::Mount(identity) => self.ask(OPEN, &[&identity.to_bytes()[..], path].concat()),
            #[cfg(test)]
            HelperPlace::UncheckedDirectory => self.ask(OPEN_UNCHECKED, path),
        };
        match answer? {
            0 => self.socket()?.set_read_timeout(None),
            errno => Err(Error::from_raw_os_error(errno)),
        }
    }

    /// What ends the wait for an answer of this helper, from another thread: the helper is then
    /// gone for whoever waits ([`HelperAnswer::HelperGone`]).
    pub(super) fn try_clone_socket(&self) -> std::io::Result<UnixStream> {
        self.socket()?.try_clone()
    }

    /// The id of the helper's process.
    #[cfg(test)]
    pub(super) fn process_id(&self) -> u32 {
        self.process.as_ref().map_or(0, Child::id)
    }

    fn read_thread_id(&self) -> std::io::Result<u32> {
        let mut socket = self.socket()?;
        let mut thread_id = [0; 4];
        socket.read_exact(&mut thread_id)?;
        Ok(u32::from_ne_bytes(thread_id))
    }

    fn socket(&self) -> std::io::Result<&UnixStream> {
        self.socket.as_ref().ok_or_else(|| ErrorKind::NotConnected.into())
    }

    /// Has `system_call` made at its path in the folder, and waits for what came of it.
    pub(super) fn make(&self, system_call: &AnnouncementSystemCall) -> HelperAnswer {
        let (kind, path) = to_kind_and_path(system_call);
        match self.ask(kind, path.as_os_str().as_bytes()) {
            Ok(0) => HelperAnswer::Made,
            Ok(errno) => HelperAnswer::Failed(Error::from_raw_os_error(errno)),
            Err(error) => HelperAnswer::HelperGone(error),
        }
    }

    fn ask(&self, kind: u8, path: &[u8]) -> std::io::Result<i32> {
        let mut socket = self.socket()?;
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
    /// Ends the helper, and waits for its end no longer than [`END_WAIT`]: one that is in a call the
    /// mount does not answer is killed, and ends once the mount's connection does, a thread of its
    /// own waiting for that.
    fn drop(&mut self) {
        if let Some(socket) = self.socket.take() {
            // Not closed alone: a clone of it would keep the helper waiting.
            let _ = socket.shutdown(Shutdown::Both);
        }
        let Some(mut process) = self.process.take() else { return };
        let (thread_id, threads) = (self.thread_id, Arc::clone(&self.threads));
        let has_ended = has_ended_within(&process, END_WAIT);
        if !has_ended {
            let _ = process.kill();
        }
        let mut take_leave = move || {
            // Told by the kernel, and still not taken note of: until then nobody else gets its id.
            if wait_for_end(&process, 0) {
                crate::panic::lock(&threads).retain(|id| *id != thread_id);
            }
            let _ = process.wait();
        };
        match has_ended {
            true => take_leave(),
            // Where no thread starts, the id stays known: a request answered as the helper's does nothing.
            false => drop(crate::task_start::thread(std::thread::Builder::new().name("k1drive-helper".into()), take_leave)),
        }
    }
}

/// Whether `process`, a child nobody waited for, has ended, waited for as `options` of `waitid`
/// say; it is left to be waited for.
fn wait_for_end(process: &Child, options: libc::c_int) -> bool {
    loop {
        // SAFETY: a system call that writes into a value this function owns, for which all zeros is one.
        let mut told: libc::siginfo_t = unsafe { std::mem::zeroed() };
        let answer = unsafe { libc::waitid(libc::P_PID, process.id(), &mut told, libc::WEXITED | libc::WNOWAIT | options) };
        if answer == 0 {
            // With `WNOHANG` and nothing to tell, no process is named.
            // SAFETY: set by the call above, or zero.
            return unsafe { told.si_pid() } != 0;
        }
        if Error::last_os_error().kind() != ErrorKind::Interrupted {
            return false;
        }
    }
}

fn has_ended_within(process: &Child, limit: Duration) -> bool {
    let deadline = Instant::now() + limit;
    loop {
        if wait_for_end(process, libc::WNOHANG) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(1));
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
