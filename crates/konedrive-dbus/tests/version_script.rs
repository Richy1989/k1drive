//! `scripts/version.sh`, which `scripts/build-rpm.sh` and the release workflow take the version
//! from (docs/releasing.md), run in a throwaway git repository with its own Cargo.toml.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// `program` in `dir`, with no git configuration but its own.
fn run(dir: &Path, program: &str, args: &[&str]) -> Output {
    Command::new(program)
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.invalid")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.invalid")
        .output()
        .unwrap_or_else(|e| panic!("cannot run {program}: {e}"))
}

fn ok(dir: &Path, program: &str, args: &[&str]) -> String {
    let out = run(dir, program, args);
    assert!(out.status.success(), "{program} {args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

/// The workspace's Cargo.toml at `version`. A `version =` in another table is not the workspace's.
fn cargo_toml(version: &str) -> String {
    format!(
        "[workspace]\nmembers = []\n\n[workspace.package]\n# the next release's\nversion = \"{version}\"\n\
         edition = \"2021\"\n\n[workspace.dependencies]\nversion = \"9.9.9\"\n"
    )
}

/// A repository holding the script and a Cargo.toml at `version`, both in its first commit, with
/// `commits` commits (at least one).
fn repository(version: &str, commits: usize) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("scripts")).unwrap();
    std::fs::copy(repo_root().join("scripts/version.sh"), dir.path().join("scripts/version.sh")).unwrap();
    std::fs::write(dir.path().join("Cargo.toml"), cargo_toml(version)).unwrap();
    ok(dir.path(), "git", &["init", "-q"]);
    ok(dir.path(), "git", &["add", "-A"]);
    for n in 0..commits {
        ok(dir.path(), "git", &["commit", "-q", "--allow-empty", "-m", &format!("commit {n}")]);
    }
    dir
}

#[test]
fn every_build_carries_the_files_version_as_it_is() {
    let repo = repository("0.4.2", 3);
    let dir = repo.path();
    assert_eq!(ok(dir, "sh", &["scripts/version.sh", "build"]), "0.4.2");
    assert_eq!(ok(dir, "sh", &["scripts/version.sh", "release"]), "0.4.2");
    assert_eq!(ok(dir, "sh", &["scripts/version.sh", "commit"]), ok(dir, "git", &["rev-parse", "HEAD"]));

    // Neither commits nor tags play a part in the version; tags only in the release notes'
    // previous tag.
    ok(dir, "git", &["commit", "-q", "--allow-empty", "-m", "one more"]);
    ok(dir, "git", &["tag", "v0.4.1", "HEAD~2"]);
    ok(dir, "git", &["tag", "v0.3.9", "HEAD~3"]);
    assert_eq!(ok(dir, "sh", &["scripts/version.sh", "build"]), "0.4.2");
    assert_eq!(ok(dir, "sh", &["scripts/version.sh", "release"]), "0.4.2");
    assert_eq!(ok(dir, "sh", &["scripts/version.sh", "previous", "0.4.2"]), "v0.4.1");
}

/// A build packages HEAD: a version changed and not committed is not the build's, and a release
/// is not built with it.
#[test]
fn an_uncommitted_version_is_not_taken() {
    let repo = repository("0.3.99", 1);
    let dir = repo.path();
    std::fs::write(dir.join("Cargo.toml"), cargo_toml("0.4.0")).unwrap();
    assert_eq!(ok(dir, "sh", &["scripts/version.sh", "build"]), "0.3.99");
    assert!(!run(dir, "sh", &["scripts/version.sh", "release"]).status.success());
    assert!(!check_release(dir, "0.4.0").status.success());

    ok(dir, "git", &["commit", "-q", "-am", "the release"]);
    assert_eq!(ok(dir, "sh", &["scripts/version.sh", "release"]), "0.4.0");
    assert!(check_release(dir, "0.4.0").status.success());
}

#[test]
fn a_file_without_x_y_z_is_refused() {
    let repo = repository("0.4", 1);
    let out = run(repo.path(), "sh", &["scripts/version.sh", "release"]);
    assert!(!out.status.success(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("no X.Y.Z version"), "{out:?}");
    assert!(!run(repo.path(), "sh", &["scripts/version.sh", "build"]).status.success());
}

/// `--version` of build-rpm.sh and build-deb.sh: `version` checked against the repository's.
fn check_release(repo: &Path, version: &str) -> Output {
    let script = ". scripts/version.sh && konedrive_check_release_version \"$PWD\" \"$1\"";
    run(repo, "sh", &["-c", script, "sh", version])
}

#[test]
fn a_release_carries_only_the_files_version() {
    let repo = repository("0.4.2", 1);
    assert!(check_release(repo.path(), "0.4.2").status.success());
    let refused = check_release(repo.path(), "0.4.3");
    assert!(!refused.status.success(), "{refused:?}");
    assert!(String::from_utf8_lossy(&refused.stderr).contains("not the version in Cargo.toml (0.4.2)"), "{refused:?}");

    // Both build scripts make that check right after their arguments, before they touch anything.
    for (name, clean_up) in [("build-rpm.sh", "rm -rf \"$top\""), ("build-deb.sh", "rm -rf \"$work\"")] {
        let script = std::fs::read_to_string(repo_root().join("scripts").join(name)).unwrap();
        let check_at = script.find("konedrive_check_release_version \"$root\" \"$version\" || exit 2").expect("the check");
        assert!(check_at < script.find(clean_up).expect("the clean-up"), "{name}");
    }
}

/// `main` between releases is X.Y.99: it builds, and is never released, whatever the tag or
/// `--version` says.
#[test]
fn a_development_version_is_never_released() {
    let repo = repository("0.3.99", 1);
    let dir = repo.path();
    assert_eq!(ok(dir, "sh", &["scripts/version.sh", "build"]), "0.3.99");

    let out = run(dir, "sh", &["scripts/version.sh", "release"]);
    assert!(!out.status.success(), "{out:?}");
    assert!(out.stdout.is_empty(), "{out:?}");
    let why = String::from_utf8_lossy(&out.stderr);
    assert!(why.contains("0.3.99, a development version (X.Y.99): it is never released"), "{why}");

    let refused = check_release(dir, "0.3.99");
    assert!(!refused.status.success(), "{refused:?}");
    assert!(String::from_utf8_lossy(&refused.stderr).contains("a development version"), "{refused:?}");

    // Only a patch of 99 is one.
    for version in ["0.3.9", "0.3.199", "0.99.0"] {
        let repo = repository(version, 1);
        assert_eq!(ok(repo.path(), "sh", &["scripts/version.sh", "release"]), version);
    }
}

/// A release's packages are X.Y.Z-1, any other build's X.Y.Z-0 (a local RPM with Fedora's dist tag):
/// main between its releases, and a build of a release's commit below that release.
#[test]
fn rpm_orders_main_between_its_releases() {
    let order = ["0.3.1-1", "0.3.99-0.fc45", "0.4.0-0", "0.4.0-0.fc45", "0.4.0-1", "0.4.99-0.fc45", "0.10.0-1"];
    let pairs: Vec<String> = order.windows(2).map(|w| format!("rpm.vercmp(\"{}\", \"{}\")", w[0], w[1])).collect();
    let lua = format!("%{{lua: print({})}}", pairs.join(" .. \" \" .. "));
    let Ok(out) = Command::new("rpm").args(["--eval", &lua]).output() else {
        eprintln!("rpm is not installed: the ordering is not checked");
        return;
    };
    assert!(out.status.success(), "{out:?}");
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "-1 -1 -1 -1 -1 -1");
}
