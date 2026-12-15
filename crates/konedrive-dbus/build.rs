//! The commit this build shows beside its version (`konedrive_dbus::version`), for the daemon,
//! konedrivectl and the window alike (docs/releasing.md): `KONEDRIVE_COMMIT` when a package build
//! sets it, else `git rev-parse HEAD`, else `unknown`. The version is Cargo.toml's as it is.

use std::path::PathBuf;
use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
    let output = Command::new("git")
        .args(args)
        .current_dir(env("CARGO_MANIFEST_DIR")?)
        .output()
        .ok()?;
    let text = String::from_utf8(output.stdout).ok()?.trim().to_owned();
    (output.status.success() && !text.is_empty()).then_some(text)
}

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|value| !value.is_empty())
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=KONEDRIVE_COMMIT");

    let commit = env("KONEDRIVE_COMMIT").unwrap_or_else(|| {
        let Some(head) = git(&["rev-parse", "HEAD"]).filter(|h| h.bytes().all(|b| b.is_ascii_hexdigit())) else {
            return "unknown".to_owned();
        };
        // A new commit builds again: HEAD moves, or the branch it names does (a loose ref, or
        // packed-refs once git packs it). The worktree's reflog, `logs/HEAD`, catches every
        // commit, checkout and reset even when the branch's ref is packed and packed-refs is not
        // rewritten.
        let branch = git(&["symbolic-ref", "-q", "HEAD"]);
        for reference in ["HEAD", "logs/HEAD", "packed-refs"].into_iter().chain(branch.as_deref()) {
            if let Some(path) = git(&["rev-parse", "--path-format=absolute", "--git-path", reference]) {
                if PathBuf::from(&path).exists() {
                    println!("cargo:rerun-if-changed={path}");
                }
            }
        }
        head
    });

    println!("cargo:rustc-env=KONEDRIVE_SHOWN_COMMIT={commit}");
}
