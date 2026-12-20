//! The kernel's interface of a served mount: the one `fuser::Filesystem`, over
//! [`ItemKernelRequests`].
//!
//! **State owned:** the requests that wait on the runtime, each by the kernel's number of
//! it, for the kernel's interrupt and the mount's stop ([`InterruptibleRequests`]).
//! Everything else is `ItemKernelRequests`'.
//!
//! **Answers for:** one function of `ItemKernelRequests` per request, and its answer
//! turned into the kernel's reply; and the requests that file leaves here (init, statfs,
//! access, interrupt, symlink, link, setxattr, removexattr, copy_file_range, lseek, ioctl,
//! poll, fallocate, statx, tmpfile). The kernel's numbers come in fuser's types and are the
//! mount's own from the first line on: a node id is a local item id, a file handle an
//! [`Fh`], the caller's id the id of its thread (by which the inotify bridge's own requests
//! are told).
//!
//! A reply that goes to the write-operation thread is moved into a closure ([`ReplyTo`]);
//! dropped unanswered — the thread stopped — it answers the kernel an error by itself. One
//! whose request waits on the runtime is answered by the request's task, also when the wait
//! is given up ([`InterruptibleRequests`]).
//!
//! Made by `ItemMount::serve`, which gives it to the session.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::future::Future;
use std::io;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use fuser::{
    AccessFlags, BsdFileFlags, CopyFileRangeFlags, Errno, FileAttr, FileHandle, FileType, Filesystem, FopenFlags, Generation, INodeNo, InitFlags, IoctlFlags, KernelConfig, LockOwner, OpenFlags, Owner, PollEvents, PollFlags, PollNotifier, RenameFlags, ReplyAttr, ReplyCopyFileRange, ReplyCreate, ReplyData, ReplyDirectory,
    ReplyDirectoryPlus, ReplyEmpty, ReplyEntry, ReplyIoctl, ReplyLseek, ReplyOpen, ReplyPoll, ReplyStatfs, ReplyStatx, ReplyWrite, ReplyXattr, Request, SecurityContext, StatxMask, TimeOrNow, WriteFlags,
};
use k1drive_tree::{Item, ItemKind};
use tokio::sync::oneshot;

use super::access_mode_switch::AccessModeSwitch;
use super::backing_directory::BackingDirectory;
use super::errno::{to_errno, THROTTLE_WAIT_ERRNO};
use super::item_attributes::{has_executable_bit, to_local_item_id, to_node_id};
use super::item_downloader::ItemToDownload;
use super::item_handles::Fh;
use super::item_kernel_requests::{ItemKernelRequests, ATTRIBUTE_LIFETIME, LookupAnswer, MadeEntry, OpenedFile, RangeToFetch, ReadAnswer, ReplyTo};
use super::item_write_operations::{FileToFill, MadeKind, RenameMode};

/// The longest name the folder takes, as statfs says it.
const LONGEST_NAME: u32 = 255;

/// Where a read is fetched on the runtime.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RangeFetch {
    /// The range itself, from the cloud.
    Range,
    /// The range, once the whole download of its content was asked for and landed.
    AfterWholeDownload,
}

/// The value a getxattr or listxattr is answered with, by the size the caller's buffer
/// has: the length for a buffer of none, `ERANGE` for one too small. Pure.
fn decide_xattr_reply(value_length: usize, size: u32) -> Result<XattrReply, Errno> {
    match size {
        0 => Ok(XattrReply::Length(value_length as u32)),
        size if (size as usize) < value_length => Err(Errno::ERANGE),
        _ => Ok(XattrReply::Value),
    }
}

/// What a request for an extended attribute is answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum XattrReply {
    Length(u32),
    Value,
}

/// How a rename is to treat what is at the new name, from the kernel's flags. Pure.
fn to_rename_mode(flags: RenameFlags) -> RenameMode {
    if flags.contains(RenameFlags::RENAME_EXCHANGE) {
        RenameMode::Exchange
    } else if flags.contains(RenameFlags::RENAME_NOREPLACE) {
        RenameMode::NoReplace
    } else {
        RenameMode::Replace
    }
}

/// The time a setattr asks for, in whole Unix seconds and the rest in nanoseconds; "now"
/// read here. A time before 1970 is 0. Pure but for the clock.
fn to_unix_time(time: TimeOrNow) -> (i64, u32) {
    let time = match time {
        TimeOrNow::SpecificTime(time) => time,
        TimeOrNow::Now => SystemTime::now(),
    };
    time.duration_since(UNIX_EPOCH).map_or((0, 0), |since| (since.as_secs() as i64, since.subsec_nanos()))
}

/// The name a listing shows an item under; `None` for an item with no local version.
fn find_listed_name(item: &Item) -> Option<&OsStr> {
    item.local.as_ref()?.place.as_ref().map(|place| place.name.as_os_str())
}

fn to_file_handle(fh: Fh) -> FileHandle {
    FileHandle(fh.0)
}

fn to_fh(fh: FileHandle) -> Fh {
    Fh(fh.0)
}

fn to_fopen_flags(opened: &OpenedFile) -> FopenFlags {
    if opened.keeps_cache {
        FopenFlags::FOPEN_KEEP_CACHE
    } else {
        FopenFlags::empty()
    }
}

/// The reply of an open, as what an operation answers goes into.
fn reply_to_open(reply: ReplyOpen) -> ReplyTo<OpenedFile> {
    Box::new(move |opened| match opened {
        Ok(opened) => reply.opened(to_file_handle(opened.fh), to_fopen_flags(&opened)),
        Err(errno) => reply.error(errno),
    })
}

/// The reply of a setattr.
fn reply_to_attributes(reply: ReplyAttr) -> ReplyTo<FileAttr> {
    Box::new(move |attributes| match attributes {
        Ok(attributes) => reply.attr(&ATTRIBUTE_LIFETIME, &attributes),
        Err(errno) => reply.error(errno),
    })
}

/// The reply of a mkdir or a mknod.
fn reply_to_made_entry(reply: ReplyEntry) -> ReplyTo<MadeEntry> {
    Box::new(move |made| match made {
        Ok(made) => reply.entry(&ATTRIBUTE_LIFETIME, &made.entry.attributes, Generation(0)),
        Err(errno) => reply.error(errno),
    })
}

/// The reply of a create.
fn reply_to_created(reply: ReplyCreate) -> ReplyTo<MadeEntry> {
    Box::new(move |made| match made {
        Ok(made) => reply.created(&ATTRIBUTE_LIFETIME, &made.entry.attributes, Generation(0), to_file_handle(made.fh), FopenFlags::empty()),
        Err(errno) => reply.error(errno),
    })
}

/// The reply of an unlink, an rmdir or a rename.
fn reply_to_done(reply: ReplyEmpty) -> ReplyTo<()> {
    Box::new(move |done| match done {
        Ok(()) => reply.ok(),
        Err(errno) => reply.error(errno),
    })
}

/// The requests that wait on the runtime, each by its number with what gives its wait up;
/// and whether the mount stopped, after which none is kept.
#[derive(Default)]
struct KeptRequests {
    by_number: HashMap<u64, oneshot::Sender<Errno>>,
    is_stopped: bool,
}

/// The requests of one served mount that wait on the runtime: a read that waits for the
/// cloud, and an open for writing or a truncation that waits for a download. Made by
/// `ItemMount::serve`, which keeps it beside the session: the kernel's interface starts
/// them and the kernel's interrupt gives one up, the mount's stop gives them all up — a
/// wait left running would hold the mount's parts, and with them the store, past the stop.
///
/// A wait given up is dropped where it is — a fetch ends; a download goes on, and only its
/// waiter is dropped — and the request is answered by its own task, with the errno it was
/// given up with: `EINTR` for the kernel's interrupt, which a program that handles the
/// signal reads again after; `EIO` for the stop. No reply is dropped unanswered.
#[derive(Default)]
pub(super) struct InterruptibleRequests(Mutex<KeptRequests>);

impl InterruptibleRequests {
    /// Runs `wait`, the wait of the request `number`, as a task of `runtime`, kept by that
    /// number until it ends; then hands what it gave, or the errno it was given up with, to
    /// `answer`, in the task. Kept before the task starts, so the task's own
    /// [`remove`](Self::remove) never comes before it. After the stop the wait is given up
    /// `EIO` at once.
    fn start<T: Send + 'static>(self: &Arc<Self>, runtime: &tokio::runtime::Handle, number: u64, wait: impl Future<Output = Result<T, Errno>> + Send + 'static, answer: impl FnOnce(Result<T, Errno>) + Send + 'static) {
        let (give_up, given_up) = oneshot::channel();
        {
            let mut kept = crate::panic::lock(&self.0);
            if kept.is_stopped {
                let _ = give_up.send(Errno::EIO);
            } else {
                kept.by_number.insert(number, give_up);
            }
        }
        let requests = Arc::clone(self);
        crate::task_start::task_on(runtime, async move {
            let ended = tokio::select! {
                biased;
                Ok(errno) = given_up => Err(errno),
                ended = wait => {
                    requests.remove(number);
                    ended
                }
            };
            answer(ended);
        });
    }

    /// The wait of `number` ended: it is kept no more. Before its request is answered, after
    /// which the kernel may give a new request the same number.
    fn remove(&self, number: u64) {
        crate::panic::lock(&self.0).by_number.remove(&number);
    }

    /// The mount stops: every wait is given up `EIO`, and each one started later is given up
    /// so as it starts. Called by `ItemMount::stop`.
    pub(super) fn stop(&self) {
        let kept = {
            let mut kept = crate::panic::lock(&self.0);
            kept.is_stopped = true;
            std::mem::take(&mut kept.by_number)
        };
        for give_up in kept.into_values() {
            let _ = give_up.send(Errno::EIO);
        }
    }

    /// The kernel interrupts the request `number`: its wait, when one is kept, is given up
    /// `EINTR`. What fuser is answered, always `Ok`: a request that was answered, or waits for
    /// nothing here, needs nothing, and a wait that is not kept yet is kept before its handler
    /// returns, after which fuser passes the interrupt on again. Never `EAGAIN`, which fuser
    /// would pass on again every second for a request this never keeps, nor `ENOSYS`, which
    /// ends the kernel's interrupts of the mount.
    fn interrupt(&self, number: u64) -> Result<(), Errno> {
        let give_up = crate::panic::lock(&self.0).by_number.remove(&number);
        if let Some(give_up) = give_up {
            let _ = give_up.send(Errno::EINTR);
        }
        Ok(())
    }
}

/// What answers the kernel's requests of one served mount.
pub(super) struct KernelRequests {
    requests: Arc<ItemKernelRequests>,
    /// For statfs: the space of the filesystem the folder is on.
    backing_directory: Arc<BackingDirectory>,
    /// For access and for what is refused whatever the folder holds.
    access_mode_switch: Arc<AccessModeSwitch>,
    interruptible_requests: Arc<InterruptibleRequests>,
    runtime: tokio::runtime::Handle,
    /// The span the mount is served in, the account's: every request is answered in it, so that
    /// its lines name the account. fuser's own answers, to the requests left to it, are not.
    span: tracing::Span,
}

impl KernelRequests {
    /// Made by `ItemMount::serve` over what the mount's build answered, with the requests
    /// that wait on the runtime, which the mount's stop gives up, in the span it serves the
    /// mount in.
    pub(super) fn new(requests: ItemKernelRequests, backing_directory: Arc<BackingDirectory>, access_mode_switch: Arc<AccessModeSwitch>, interruptible_requests: Arc<InterruptibleRequests>, runtime: tokio::runtime::Handle) -> Self {
        KernelRequests { requests: Arc::new(requests), backing_directory, access_mode_switch, interruptible_requests, runtime, span: tracing::Span::current() }
    }

    /// The errno of a request the folder never takes: `refusal` in a folder that takes
    /// changes, `EROFS` in one that takes none.
    fn refuse_unsupported(&self, refusal: Errno) -> Errno {
        match self.access_mode_switch.check_read_write() {
            Ok(()) => refusal,
            Err(read_only) => read_only,
        }
    }

    /// Fetches `range` on the runtime and answers `reply` there, the request kept for the
    /// kernel's interrupt and the mount's stop ([`InterruptibleRequests`]).
    fn fetch_on_runtime(&self, req: &Request, range: RangeToFetch, fetch: RangeFetch, reply: ReplyData) {
        let requests = Arc::clone(&self.requests);
        let fetched = async move {
            match fetch {
                RangeFetch::Range => requests.fetch_read_range(range).await,
                RangeFetch::AfterWholeDownload => requests.fetch_range_after_download(range).await,
            }
        };
        self.interruptible_requests.start(&self.runtime, req.request_id().0, fetched, |fetched| match fetched {
            Ok(bytes) => reply.data(&bytes),
            Err(errno) => reply.error(errno),
        });
    }

    /// Downloads `file` on the runtime before the change a request makes of it, the request
    /// kept for the kernel's interrupt and the mount's stop ([`InterruptibleRequests`]); then
    /// `then` is handed what came of the download, there.
    fn fill_on_runtime(&self, req: &Request, file: ItemToDownload, then: impl FnOnce(&ItemKernelRequests, Result<(), Errno>) + Send + 'static) {
        let (requests, filled) = (Arc::clone(&self.requests), Arc::clone(&self.requests));
        let download = async move { requests.download_to_write(file).await };
        self.interruptible_requests.start(&self.runtime, req.request_id().0, download, move |downloaded| then(&filled, downloaded));
    }
}

impl Filesystem for KernelRequests {
    fn init(&mut self, _req: &Request, config: &mut KernelConfig) -> io::Result<()> {
        let _span = self.span.enter();
        let _ = config.set_max_readahead(1 << 20);
        // The truncate to nothing comes with the open: a file that is not downloaded and is
        // overwritten whole is never downloaded first. `FUSE_HANDLE_KILLPRIV_V2` is not taken:
        // no mode here has a set-id bit (`item_attributes::to_shown_mode`), so the
        // `kill_suid_gid` of open, create and setattr is always false, and ignored.
        let _ = config.add_capabilities(InitFlags::FUSE_DO_READDIRPLUS | InitFlags::FUSE_READDIRPLUS_AUTO | InitFlags::FUSE_PARALLEL_DIROPS | InitFlags::FUSE_ATOMIC_O_TRUNC);
        // fuser asks for it by itself: the requests of one large direct read or write would
        // come at once and in any order, not one after another.
        config.remove_capabilities(InitFlags::FUSE_ASYNC_DIO);
        Ok(())
    }

    fn lookup(&self, req: &Request, parent: INodeNo, name: &OsStr, reply: ReplyEntry) {
        let _span = self.span.enter();
        match self.requests.answer_lookup(to_local_item_id(parent), name, req.pid()) {
            Ok(answer) => reply.entry(&LookupAnswer::lifetime(&answer), answer.attributes(), Generation(0)),
            Err(errno) => reply.error(errno),
        }
    }

    fn getattr(&self, _req: &Request, ino: INodeNo, fh: Option<FileHandle>, reply: ReplyAttr) {
        let _span = self.span.enter();
        match self.requests.answer_getattr(to_local_item_id(ino), fh.map(to_fh)) {
            Ok(attributes) => reply.attr(&ATTRIBUTE_LIFETIME, &attributes),
            Err(errno) => reply.error(errno),
        }
    }

    fn interrupt(&self, _req: &Request, unique: fuser::RequestId) -> Result<(), Errno> {
        let _span = self.span.enter();
        self.interruptible_requests.interrupt(unique.0)
    }

    fn open(&self, req: &Request, ino: INodeNo, flags: OpenFlags, _kill_suid_gid: bool, reply: ReplyOpen) {
        let _span = self.span.enter();
        let node = to_local_item_id(ino);
        // Opening to write is a change of the folder.
        if flags.0 & libc::O_TRUNC != 0 {
            return self.requests.queue_open_to_overwrite(node, reply_to_open(reply));
        }
        if flags.0 & libc::O_ACCMODE == libc::O_RDONLY {
            return match self.requests.answer_open_to_read(node) {
                Ok(opened) => reply.opened(to_file_handle(opened.fh), to_fopen_flags(&opened)),
                Err(errno) => {
                    if errno.code() == THROTTLE_WAIT_ERRNO {
                        let requests = Arc::clone(&self.requests);
                        crate::task_start::task_on(&self.runtime, async move { requests.tell_throttle_refusal(node).await });
                    }
                    reply.error(errno)
                }
            };
        }
        match self.requests.decide_open_to_write(node) {
            Ok(FileToFill::Nothing) => self.requests.queue_open_to_write(node, reply_to_open(reply)),
            Ok(FileToFill::Download(file)) => {
                let reply = reply_to_open(reply);
                self.fill_on_runtime(req, file, move |requests, filled| requests.open_to_write_once_filled(node, filled, reply));
            }
            Err(errno) => reply.error(errno),
        }
    }

    fn read(&self, req: &Request, _ino: INodeNo, fh: FileHandle, offset: u64, size: u32, _flags: OpenFlags, _lock_owner: Option<LockOwner>, reply: ReplyData) {
        let _span = self.span.enter();
        match self.requests.decide_read(to_fh(fh), offset, size) {
            Ok(ReadAnswer::Bytes(bytes)) => reply.data(&bytes),
            Ok(ReadAnswer::Range(range)) => self.fetch_on_runtime(req, range, RangeFetch::Range, reply),
            Ok(ReadAnswer::WholeDownload(range)) => self.fetch_on_runtime(req, range, RangeFetch::AfterWholeDownload, reply),
            Err(errno) => reply.error(errno),
        }
    }

    fn write(&self, _req: &Request, _ino: INodeNo, fh: FileHandle, offset: u64, data: &[u8], _write_flags: WriteFlags, _flags: OpenFlags, _lock_owner: Option<LockOwner>, reply: ReplyWrite) {
        let _span = self.span.enter();
        match self.requests.answer_write(to_fh(fh), offset, data) {
            Ok(written) => reply.written(written),
            Err(errno) => reply.error(errno),
        }
    }

    fn flush(&self, _req: &Request, _ino: INodeNo, _fh: FileHandle, _lock_owner: LockOwner, reply: ReplyEmpty) {
        let _span = self.span.enter();
        reply.ok();
    }

    fn fsync(&self, _req: &Request, _ino: INodeNo, fh: FileHandle, _datasync: bool, reply: ReplyEmpty) {
        let _span = self.span.enter();
        match self.requests.answer_fsync(to_fh(fh)) {
            Ok(()) => reply.ok(),
            Err(errno) => reply.error(errno),
        }
    }

    fn fsyncdir(&self, _req: &Request, ino: INodeNo, _fh: FileHandle, _datasync: bool, reply: ReplyEmpty) {
        let _span = self.span.enter();
        match self.requests.answer_fsyncdir(to_local_item_id(ino)) {
            Ok(()) => reply.ok(),
            Err(errno) => reply.error(errno),
        }
    }

    /// A file here is no terminal and has no flags of a filesystem: every ioctl is
    /// `ENOTTY`, the answer of one that does not apply to the file (`isatty` asks it to see
    /// whether a file is a terminal). The kernel asks each one: it keeps no answer.
    fn ioctl(&self, _req: &Request, _ino: INodeNo, _fh: FileHandle, _flags: IoctlFlags, _cmd: u32, _in_data: &[u8], _out_size: u32, reply: ReplyIoctl) {
        let _span = self.span.enter();
        reply.error(Errno::ENOTTY);
    }

    /// A file here is always ready: after `ENOSYS` the kernel answers every poll of this
    /// mount so by itself, as it does for a filesystem with no poll of its own.
    fn poll(&self, _req: &Request, _ino: INodeNo, _fh: FileHandle, _ph: PollNotifier, _events: PollEvents, _flags: PollFlags, reply: ReplyPoll) {
        let _span = self.span.enter();
        reply.error(Errno::ENOSYS);
    }

    /// No space is set aside ahead of the writes: after `ENOSYS` the kernel answers every
    /// fallocate of this mount `EOPNOTSUPP` by itself, and `posix_fallocate` then writes
    /// the range through `write` as any other write.
    fn fallocate(&self, _req: &Request, _ino: INodeNo, _fh: FileHandle, _offset: u64, _length: u64, _mode: i32, reply: ReplyEmpty) {
        let _span = self.span.enter();
        reply.error(Errno::ENOSYS);
    }

    fn release(&self, _req: &Request, _ino: INodeNo, fh: FileHandle, _flags: OpenFlags, _lock_owner: Option<LockOwner>, _flush: bool, reply: ReplyEmpty) {
        let _span = self.span.enter();
        self.requests.answer_release(to_fh(fh));
        reply.ok();
    }

    fn opendir(&self, _req: &Request, ino: INodeNo, _flags: OpenFlags, reply: ReplyOpen) {
        let _span = self.span.enter();
        match self.requests.answer_opendir(to_local_item_id(ino)) {
            Ok(fh) => reply.opened(to_file_handle(fh), FopenFlags::empty()),
            Err(errno) => reply.error(errno),
        }
    }

    fn readdir(&self, _req: &Request, ino: INodeNo, fh: FileHandle, offset: u64, mut reply: ReplyDirectory) {
        let _span = self.span.enter();
        let listed = match self.requests.answer_readdir(to_local_item_id(ino), to_fh(fh), offset as usize) {
            Ok(listed) => listed,
            Err(errno) => return reply.error(errno),
        };
        // An offset is a place in the listing, also for an item that is left out.
        for (place, item) in listed.iter().enumerate().skip(offset as usize) {
            let Some(name) = find_listed_name(item) else { continue };
            let kind = match item.kind {
                ItemKind::Directory => FileType::Directory,
                ItemKind::File => FileType::RegularFile,
            };
            if reply.add(to_node_id(item.local_item_id), place as u64 + 1, kind, name) {
                break;
            }
        }
        reply.ok();
    }

    fn readdirplus(&self, _req: &Request, ino: INodeNo, fh: FileHandle, offset: u64, mut reply: ReplyDirectoryPlus) {
        let _span = self.span.enter();
        let listed = match self.requests.answer_readdir(to_local_item_id(ino), to_fh(fh), offset as usize) {
            Ok(listed) => listed,
            Err(errno) => return reply.error(errno),
        };
        for (place, item) in listed.iter().enumerate().skip(offset as usize) {
            let Some(name) = find_listed_name(item) else { continue };
            let Some(entry) = self.requests.describe_listed_item(item.clone()) else { continue };
            if reply.add(place as u64 + 1, name, &ATTRIBUTE_LIFETIME, &entry.attributes, Generation(0)) {
                break;
            }
        }
        reply.ok();
    }

    fn releasedir(&self, _req: &Request, _ino: INodeNo, fh: FileHandle, _flags: OpenFlags, reply: ReplyEmpty) {
        let _span = self.span.enter();
        self.requests.answer_releasedir(to_fh(fh));
        reply.ok();
    }

    fn statfs(&self, _req: &Request, _ino: INodeNo, reply: ReplyStatfs) {
        let _span = self.span.enter();
        match self.backing_directory.measure_space() {
            Ok(space) => reply.statfs(space.f_blocks, space.f_bfree, space.f_bavail, space.f_files, space.f_ffree, space.f_bsize as u32, LONGEST_NAME, space.f_frsize as u32),
            Err(error) => reply.error(to_errno(&error)),
        }
    }

    fn access(&self, _req: &Request, _ino: INodeNo, mask: AccessFlags, reply: ReplyEmpty) {
        let _span = self.span.enter();
        let refused = if mask.contains(AccessFlags::W_OK) { self.access_mode_switch.check_read_write() } else { Ok(()) };
        match refused {
            Ok(()) => reply.ok(),
            Err(read_only) => reply.error(read_only),
        }
    }

    fn getxattr(&self, _req: &Request, ino: INodeNo, name: &OsStr, size: u32, reply: ReplyXattr) {
        let _span = self.span.enter();
        let value = match self.requests.answer_getxattr(to_local_item_id(ino), name) {
            Ok(value) => value,
            Err(errno) => return reply.error(errno),
        };
        match decide_xattr_reply(value.len(), size) {
            Ok(XattrReply::Length(length)) => reply.size(length),
            Ok(XattrReply::Value) => reply.data(&value),
            Err(errno) => reply.error(errno),
        }
    }

    fn listxattr(&self, _req: &Request, ino: INodeNo, size: u32, reply: ReplyXattr) {
        let _span = self.span.enter();
        let names = match self.requests.answer_listxattr(to_local_item_id(ino)) {
            Ok(names) => names,
            Err(errno) => return reply.error(errno),
        };
        // Each name with the zero that ends it.
        let value: Vec<u8> = names.iter().flat_map(|name| name.bytes().chain(std::iter::once(0))).collect();
        match decide_xattr_reply(value.len(), size) {
            Ok(XattrReply::Length(length)) => reply.size(length),
            Ok(XattrReply::Value) => reply.data(&value),
            Err(errno) => reply.error(errno),
        }
    }

    fn setattr(&self, req: &Request, ino: INodeNo, mode: Option<u32>, _uid: Option<u32>, _gid: Option<u32>, size: Option<u64>, _atime: Option<TimeOrNow>, mtime: Option<TimeOrNow>, _ctime: Option<SystemTime>, fh: Option<FileHandle>, _crtime: Option<SystemTime>, _chgtime: Option<SystemTime>, _bkuptime: Option<SystemTime>, _flags: Option<BsdFileFlags>, _kill_suid_gid: bool, reply: ReplyAttr) {
        let _span = self.span.enter();
        let (node, fh) = (to_local_item_id(ino), fh.map(to_fh));
        match (size, mtime, mode) {
            (Some(size), _, _) => match self.requests.decide_truncate(node, size) {
                Ok(FileToFill::Nothing) => self.requests.queue_truncate(node, fh, size, reply_to_attributes(reply)),
                Ok(FileToFill::Download(file)) => {
                    let reply = reply_to_attributes(reply);
                    self.fill_on_runtime(req, file, move |requests, filled| requests.truncate_once_filled(node, fh, size, filled, reply));
                }
                Err(errno) => reply.error(errno),
            },
            (None, Some(mtime), _) => {
                let (mtime, mtime_nsec) = to_unix_time(mtime);
                self.requests.queue_set_modified_time(node, fh, mtime, mtime_nsec, req.pid(), reply_to_attributes(reply))
            }
            // Of a mode the owner's executable bit of a file is kept, and nothing else.
            (None, None, Some(mode)) => self.requests.queue_set_executable_bit(node, fh, has_executable_bit(mode), req.pid(), reply_to_attributes(reply)),
            // Owner and the other times are not kept: answered as getattr.
            (None, None, None) => match self.requests.answer_getattr(node, fh) {
                Ok(attributes) => reply.attr(&ATTRIBUTE_LIFETIME, &attributes),
                Err(errno) => reply.error(errno),
            },
        }
    }

    fn mkdir(&self, req: &Request, parent: INodeNo, name: &OsStr, _mode: u32, _umask: u32, _owner: Owner, _security_contexts: &[SecurityContext<'_>], reply: ReplyEntry) {
        let _span = self.span.enter();
        self.requests.queue_make(to_local_item_id(parent), name, MadeKind::Directory, false, req.pid(), reply_to_made_entry(reply))
    }

    /// Only a regular file is made: nothing else has a place in the cloud.
    fn mknod(&self, req: &Request, parent: INodeNo, name: &OsStr, mode: u32, _umask: u32, _rdev: u32, _owner: Owner, _security_contexts: &[SecurityContext<'_>], reply: ReplyEntry) {
        let _span = self.span.enter();
        if mode & libc::S_IFMT != libc::S_IFREG {
            return reply.error(self.refuse_unsupported(Errno::EPERM));
        }
        self.requests.queue_make(to_local_item_id(parent), name, MadeKind::File, has_executable_bit(mode), req.pid(), reply_to_made_entry(reply))
    }

    fn create(&self, req: &Request, parent: INodeNo, name: &OsStr, mode: u32, _umask: u32, _flags: i32, _kill_suid_gid: bool, _owner: Owner, _security_contexts: &[SecurityContext<'_>], reply: ReplyCreate) {
        let _span = self.span.enter();
        self.requests.queue_make(to_local_item_id(parent), name, MadeKind::FileOpenedForWriting, has_executable_bit(mode), req.pid(), reply_to_created(reply))
    }

    /// A symbolic link has nothing the cloud could hold: none is made.
    fn symlink(&self, _req: &Request, _parent: INodeNo, _name: &OsStr, _target: &Path, _owner: Owner, _security_contexts: &[SecurityContext<'_>], reply: ReplyEntry) {
        let _span = self.span.enter();
        reply.error(self.refuse_unsupported(Errno::EPERM));
    }

    /// The cloud has no second name of a file: `EPERM`, as link(2) answers of a filesystem
    /// that makes no hard links.
    fn link(&self, _req: &Request, _ino: INodeNo, _newparent: INodeNo, _newname: &OsStr, reply: ReplyEntry) {
        let _span = self.span.enter();
        reply.error(self.refuse_unsupported(Errno::EPERM));
    }

    fn unlink(&self, req: &Request, parent: INodeNo, name: &OsStr, reply: ReplyEmpty) {
        let _span = self.span.enter();
        self.requests.queue_remove(to_local_item_id(parent), name, ItemKind::File, req.pid(), reply_to_done(reply))
    }

    fn rmdir(&self, req: &Request, parent: INodeNo, name: &OsStr, reply: ReplyEmpty) {
        let _span = self.span.enter();
        self.requests.queue_remove(to_local_item_id(parent), name, ItemKind::Directory, req.pid(), reply_to_done(reply))
    }

    fn rename(&self, _req: &Request, parent: INodeNo, name: &OsStr, newparent: INodeNo, newname: &OsStr, flags: RenameFlags, _owner: Option<Owner>, reply: ReplyEmpty) {
        let _span = self.span.enter();
        self.requests.queue_rename(to_local_item_id(parent), name, to_local_item_id(newparent), newname, to_rename_mode(flags), reply_to_done(reply))
    }

    /// The attributes are k1drive's own to write; a program that copies a file's along is
    /// told the folder keeps none. Every name is refused here, before anything is asked of
    /// the folder — also the folder's own (`user.k1drive.item-id`, `.state`, …), which a
    /// file copied in with its attributes (`cp -a`) or a `setfattr` would write: none
    /// reaches the backing file, whose marks the check at start reads, by this way. The
    /// marks of a backing file are written by the daemon alone, on the backing directory.
    fn setxattr(&self, _req: &Request, _ino: INodeNo, _name: &OsStr, _value: &[u8], _flags: i32, _position: u32, _kill_sgid: bool, reply: ReplyEmpty) {
        let _span = self.span.enter();
        reply.error(self.refuse_unsupported(Errno::ENOTSUP));
    }

    fn removexattr(&self, _req: &Request, _ino: INodeNo, _name: &OsStr, reply: ReplyEmpty) {
        let _span = self.span.enter();
        reply.error(self.refuse_unsupported(Errno::ENOTSUP));
    }

    /// The kernel copies by reads and writes of its own: every byte of a copy goes through
    /// `read` and `write` here, as any program's, and the copy is uploaded as any written
    /// file. After `ENOSYS` the kernel asks no copy of this mount again.
    fn copy_file_range(&self, _req: &Request, _ino_in: INodeNo, _fh_in: FileHandle, _offset_in: u64, _ino_out: INodeNo, _fh_out: FileHandle, _offset_out: u64, _len: u64, _flags: CopyFileRangeFlags, reply: ReplyCopyFileRange) {
        let _span = self.span.enter();
        reply.error(Errno::ENOSYS);
    }

    /// The kernel seeks by itself: a file here has no holes, so `SEEK_DATA` is where it is
    /// asked from and `SEEK_HOLE` the end, as the kernel's own seek answers them (`cp` asks
    /// it of a file whose blocks are fewer than its size, as a file that is not downloaded).
    /// After `ENOSYS` the kernel asks no seek of this mount again.
    fn lseek(&self, _req: &Request, _ino: INodeNo, _fh: FileHandle, _offset: i64, _whence: i32, reply: ReplyLseek) {
        let _span = self.span.enter();
        reply.error(Errno::ENOSYS);
    }

    /// A file here has no time of its making: after `ENOSYS` the kernel answers every statx of
    /// this mount from getattr by itself, as for a filesystem with no statx of its own, and
    /// says the birth time is not known (`stat` asks it).
    fn statx(&self, _req: &Request, _ino: INodeNo, _fh: Option<FileHandle>, _flags: u32, _mask: StatxMask, reply: ReplyStatx) {
        let _span = self.span.enter();
        reply.error(Errno::ENOSYS);
    }

    /// A file with no name has no place in the cloud: after `ENOSYS` the kernel answers every
    /// open with `O_TMPFILE` of this mount `EOPNOTSUPP` by itself.
    fn tmpfile(&self, _req: &Request, _parent: INodeNo, _mode: u32, _umask: u32, _flags: i32, _kill_suid_gid: bool, _owner: Owner, _security_contexts: &[SecurityContext<'_>], reply: ReplyCreate) {
        let _span = self.span.enter();
        reply.error(Errno::ENOSYS);
    }
}

#[cfg(test)]
mod tests;
