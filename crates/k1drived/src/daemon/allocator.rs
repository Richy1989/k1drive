//! How the daemon's memory goes back to the system after a burst of transfers (#404,
//! `docs/design/README.md`).
//!
//! **State owned:** none: one setting of glibc's allocator, made as the program starts.
//!
//! **Answers for:** an allocation of [`MAPPED_FROM`] bytes or more being mapped of its own, and
//! so given back to the system as soon as it is freed. glibc's own threshold moves up after such
//! allocations are freed, to 32 MiB at most, and from then on keeps them in its arenas, one per
//! thread that allocated, which it does not give back: after 32 uploads at once the daemon held
//! 60 MiB in idle with it, 29 MiB without. A fixed threshold also turns that moving one off.
//! Measured against jemalloc too, which held more at the peak and in idle.
//!
//! **Tested without the rest:**
// test: glibc_takes_the_threshold_of_mapped_allocations

/// The size from which an allocation is mapped of its own: under the 256 KiB a part of an upload
/// is read in (`k1drive_cloud::UploadPart::READ`), so that each read is one.
pub const MAPPED_FROM: usize = 128 * 1024;

/// Sets glibc's threshold of mapped allocations to [`MAPPED_FROM`]: whether glibc took it.
/// Called first by `main`, before the runtime and its threads start.
pub fn map_large_allocations() -> bool {
    // SAFETY: `mallopt` sets one parameter of glibc's allocator, under its own lock; it takes no pointer.
    unsafe { libc::mallopt(libc::M_MMAP_THRESHOLD, MAPPED_FROM as libc::c_int) == 1 }
}

#[cfg(test)]
mod tests;
