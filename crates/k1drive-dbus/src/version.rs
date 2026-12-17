//! The version and the commit this build shows, the same in `k1drived` (its `--version` and the
//! `Version` and `Commit` properties of `io.github.kartas39.K1Drive.Accounts`) and in `k1drivectl --version`.
//! The commit is worked out at build time by `build.rs`: see there, and docs/releasing.md.

/// `X.Y.Z`, Cargo.toml's as it is, which every crate of the workspace takes: a release's, or
/// `X.Y.99`, `main` between releases.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The full hash of the commit built, or `unknown`.
pub const COMMIT: &str = env!("K1DRIVE_SHOWN_COMMIT");

/// A commit as people read it: its first 7 characters.
pub fn short(commit: &str) -> &str {
    commit.get(..7).unwrap_or(commit)
}

/// `<program> <version> (commit <sha7>)`: what `--version` prints.
pub fn line(program: &str, version: &str, commit: &str) -> String {
    format!("{program} {version} (commit {})", short(commit))
}

#[cfg(test)]
mod tests;
