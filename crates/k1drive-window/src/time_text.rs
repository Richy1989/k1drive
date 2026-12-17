//! A moment as the window writes it, in this machine's time zone (`TZ` as the C library reads
//! it): the time of day when it is the same day as now, else the date and the time.

/// The local date and time of `at` (unix seconds): year, month, day, hour, minute.
fn local(at: i64) -> Option<(i32, i32, i32, i32, i32)> {
    let seconds = at as libc::time_t;
    // SAFETY: `tm` is plain data that `localtime_r` fills in; both pointers are to live locals
    // for the length of the call.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    if unsafe { libc::localtime_r(&seconds, &mut tm) }.is_null() {
        return None;
    }
    Some((tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min))
}

/// `at` against `now` (both unix seconds): "14:05" on the same day, else "2026-12-07 14:05".
pub fn text(at: i64, now: i64) -> String {
    let (Some(when), Some(today)) = (local(at), local(now)) else { return at.to_string() };
    let (year, month, day, hour, minute) = when;
    if (year, month, day) == (today.0, today.1, today.2) {
        format!("{hour:02}:{minute:02}")
    } else {
        format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}")
    }
}

/// Unix seconds now.
pub fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|elapsed| elapsed.as_secs() as i64).unwrap_or(0)
}

/// How long ago `at` was, against `now`: "just now" under 10 s, "20 s ago", "5 min ago",
/// "3 h ago", "1 day ago", "2 days ago".
pub fn ago(at: i64, now: i64) -> String {
    let seconds = (now - at).max(0);
    match seconds {
        0..=9 => "just now".to_owned(),
        10..=59 => format!("{seconds} s ago"),
        60..=3_599 => format!("{} min ago", seconds / 60),
        3_600..=86_399 => format!("{} h ago", seconds / 3_600),
        _ if seconds / 86_400 == 1 => "1 day ago".to_owned(),
        _ => format!("{} days ago", seconds / 86_400),
    }
}

#[cfg(test)]
mod tests;
