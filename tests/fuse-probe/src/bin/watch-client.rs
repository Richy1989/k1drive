//! What a file manager does: an inotify watch on a directory, every event printed.
//! `watch-client <dir> <seconds> [attributes]`. `watching` is printed first, once the
//! watch is set: a scenario waits for it before it changes the directory.
//!
//! With `attributes`, an event that names an entry is printed with what the entry's
//! `user.k1drive.state`, `user.k1drive.sync` and `user.k1drive.pin` say, read by
//! lgetxattr(2) as soon as the event is read: what the Dolphin plugin reads to draw the
//! entry's emblem anew (`dolphin/src/overlayengine.cpp`).

use std::ffi::CString;

fn now_ms() -> u64 {
    let mut ts = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts) };
    ts.tv_sec as u64 * 1000 + ts.tv_nsec as u64 / 1_000_000
}

/// What the attribute `name` of `path` says, or `none`.
fn read_attribute(path: &CString, name: &str) -> String {
    let name = CString::new(name).unwrap();
    let mut value = [0u8; 64];
    let size = unsafe { libc::lgetxattr(path.as_ptr(), name.as_ptr(), value.as_mut_ptr().cast(), value.len()) };
    if size < 0 {
        return "none".into();
    }
    String::from_utf8_lossy(&value[..size as usize]).into_owned()
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    assert!(a.len() == 3 || (a.len() == 4 && a[3] == "attributes"), "watch-client <dir> <seconds> [attributes]");
    let (dir, secs, reads_attributes): (&str, u64, bool) = (&a[1], a[2].parse().unwrap(), a.len() == 4);
    unsafe {
        let fd = libc::inotify_init1(0);
        let mask = libc::IN_CREATE | libc::IN_DELETE | libc::IN_ATTRIB | libc::IN_MODIFY | libc::IN_MOVED_FROM | libc::IN_MOVED_TO;
        assert!(libc::inotify_add_watch(fd, CString::new(dir).unwrap().as_ptr(), mask) >= 0);
        println!("watching");
        let end = now_ms() + secs * 1000;
        let mut buf = [0u8; 4096];
        while now_ms() < end {
            let mut p = libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
            if libc::poll(&mut p, 1, 200) <= 0 {
                continue;
            }
            let n = libc::read(fd, buf.as_mut_ptr().cast(), buf.len());
            let mut off = 0;
            while off < n as usize {
                let ev = &*(buf.as_ptr().add(off) as *const libc::inotify_event);
                let name = std::ffi::CStr::from_ptr(buf.as_ptr().add(off + 16).cast()).to_string_lossy();
                let kind = [(libc::IN_CREATE, "CREATE"), (libc::IN_DELETE, "DELETE"), (libc::IN_ATTRIB, "ATTRIB"), (libc::IN_MODIFY, "MODIFY")]
                    .iter()
                    .filter(|(m, _)| ev.mask & m != 0)
                    .map(|(_, n)| *n)
                    .collect::<Vec<_>>()
                    .join("|");
                if reads_attributes && !name.is_empty() {
                    let path = CString::new(format!("{dir}/{name}")).unwrap();
                    let [state, sync, pin] = ["state", "sync", "pin"].map(|attribute| read_attribute(&path, &format!("user.k1drive.{attribute}")));
                    println!("inotify: {kind} {name} state={state} sync={sync} pin={pin}");
                } else {
                    println!("inotify: {kind} {name}");
                }
                off += 16 + ev.len as usize;
            }
        }
    }
}
