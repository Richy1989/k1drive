use std::process::{Command, Stdio};
use std::time::Duration;

/// Whether the sign-in page is opened in the browser here ([`k1drivectl::opens_browser`]).
pub(crate) fn open_browser() -> bool {
    use std::io::IsTerminal;
    k1drivectl::opens_browser(std::env::var_os(k1drivectl::NO_BROWSER_VARIABLE).as_deref(), std::io::stdout().is_terminal())
}

/// Opens `url` with xdg-open, without waiting for it.
pub(crate) fn spawn_browser(url: &str) {
    let _ = Command::new("xdg-open").arg(url).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
}

/// How long a command waits for a sign-in with a device code that works for `expires_in`
/// seconds: until the daemon has said that the code expired, and half a minute more for that
/// to come.
pub(crate) fn device_code_wait(expires_in: u32) -> Duration {
    Duration::from_secs(u64::from(expires_in) + 30)
}
