//! A secret read from the terminal without showing it, or from standard input.

use std::io::{BufRead, IsTerminal, Write};

use anyhow::{bail, Context};

/// A secret — a proxy's password, an app registration's client secret — typed in the terminal
/// after `prompt`, which is not shown as it is typed; or, when stdin is not a terminal, its
/// first line. Never an argument, which other users' `ps` would read. `what` names it in an
/// error.
pub(crate) fn read_hidden_line(prompt: &str, what: &str) -> anyhow::Result<String> {
    let stdin = std::io::stdin();
    let mut line = String::new();
    if stdin.is_terminal() {
        eprint!("{prompt}");
        std::io::stderr().flush().with_context(|| format!("cannot ask for {what}"))?;
        let fd = libc::STDIN_FILENO;
        // SAFETY: `termios` is plain data, filled by `tcgetattr` before it is read.
        let mut shown: libc::termios = unsafe { std::mem::zeroed() };
        // SAFETY: `fd` is open, and `shown` is a `termios` to fill.
        if unsafe { libc::tcgetattr(fd, &mut shown) } != 0 {
            bail!("cannot ask for {what}: {}", std::io::Error::last_os_error());
        }
        let mut hidden = shown;
        // Not shown as typed; the newline that ends it still is.
        hidden.c_lflag &= !libc::ECHO;
        hidden.c_lflag |= libc::ECHONL;
        // SAFETY: as above; `hidden` is `shown` with two flags changed.
        if unsafe { libc::tcsetattr(fd, libc::TCSANOW, &hidden) } != 0 {
            bail!("cannot ask for {what}: {}", std::io::Error::last_os_error());
        }
        let read = stdin.lock().read_line(&mut line);
        // SAFETY: as above: the terminal as it was.
        unsafe { libc::tcsetattr(fd, libc::TCSANOW, &shown) };
        read.with_context(|| format!("cannot read {what}"))?;
    } else {
        stdin.lock().read_line(&mut line).with_context(|| format!("cannot read {what}"))?;
    }
    Ok(line.trim_end_matches(['\n', '\r']).to_owned())
}
