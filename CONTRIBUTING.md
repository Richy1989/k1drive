# Contributing

Thanks for looking at K1Drive. It is a beta, so expect things to move.

## Before you start

Look at the issue first. If someone is assigned to it, or has said there that they are on it,
pick something else or ask them. Otherwise, say in the issue that you are taking it. If there is
no issue, open one and say so there. A comment is enough: only maintainers can assign an issue.

## Quick start

Install the [build dependencies](docs/developing.md#build-dependencies), then:

```
cargo build --workspace
scripts/dev-install.sh      # a development copy in ~/.local; never beside the packages
cargo test --workspace
```

`scripts/dev-uninstall.sh` removes the development copy. The Dolphin plugins, the packages, the
daemon's log and the other test suites are in [docs/developing.md](docs/developing.md). How it
works: [docs/design/](docs/design/README.md).

## Before you push

1. `cargo test --workspace`
2. `scripts/check-structure.sh`
3. `RUSTDOCFLAGS="-D warnings" cargo doc --locked --workspace --no-deps --document-private-items`
4. If `dolphin/` changed: its tests, with `ctest` ([how](docs/developing.md#the-dolphin-plugins)).
5. If a sentence in `crates/k1drive-text` changed, write the generated C++ again and commit
   it: `K1DRIVE_UPDATE_GENERATED=1 cargo test -p k1drive-text`
   ([why](docs/developing.md#a-new-reason-or-refusal)).
6. If the mount, the steps, the listing or a folder's sync tasks changed: the VM suite,
   `tests/fuse-probe/run.sh` ([how](docs/developing.md#the-vm-suite)).

CI checks all of this but the VM suite: [what CI runs](docs/developing.md#tests).

## Pull requests

- Open a pull request into `main` from a branch of your own. `main` is the one branch; a release
  is a tag on it.
- Leave "Allow edits by maintainers" ticked. It is on by default, and `gh pr create` keeps it on.
  When `main` moves on, we merge it into your branch so that the checks run on current code.
- Once the checks pass, the pull request is squashed into one commit and merged.

## Commit style

Read `git log` first. The first line is one plain sentence that says what is true once the change
is in, in the present tense and with no prefix: "A work or school account signs in as a personal
one does". The body says what was wrong, what is so now, and why. The pull request's title is
written the same way: it becomes the squashed commit's first line.

## The structure of the code

Put a new file in the crate or directory whose area it belongs to, and open it with a `//!`
comment that says what it holds. These rules hold for every change:

1. **Size is advice:** a source file of at most 1,000 lines, a test file of 1,500, a Markdown
   file of 1,200. Split a file when it holds two subjects.
2. **No tests in a source file.** The unit tests of `x.rs` go in `x/tests.rs`, or in `x/tests/`
   by topic. Integration tests go in `crates/*/tests/`.
3. **Layers.** In `crates/k1drived/src`, a directory uses only the directories before it in
   this order: `config`, `account`, `folder`, `conditions`, `status`, `content_source`, `local`,
   `sync_parts`, `mount`, `folder_steps`, `cloud_steps`, `listing`, `desktop`, `upload_queue`,
   `sync_plan_task`, `sync_tasks`, `account_folder`, `daemon`, `sentences`, `dbus`. `listing`
   does not use `cloud_steps`. A lower directory reaches a higher one through a trait.
4. **One D-Bus interface, one file** in `crates/k1drived/src/dbus/`, named like its XML in
   `dbus/`.
5. **`SyncService` and its parts are in `account_folder/`.** The directories before it do not
   know `SyncService` or any of its parts.
6. **The guard**, `scripts/check-structure.sh`, checks rules 1–3 and 7–9 on every pull request.
7. **Locks.** Take a `std::sync` lock through `crate::panic::lock`, `read` or `write` in
   `k1drived`, or `crate::lock` in `k1drive-cloud`, `k1drive-oauth`, `k1drive-onedrive`
   and `k1drive-proxy`, never with `.lock().unwrap()`. These go on after a holder of the lock
   panicked, so what runs under a lock must not leave data half-changed.
8. **A module names its tests.** Below its module doc, a module lists the tests that check it
   alone, one `// test: <name>` line each, or says it has none.
9. **The account's work in the account's span.** In `k1drived`, a task or a thread is started
   through `task_start` alone, which hands on the span of whoever starts it: never with
   `tokio::spawn`, `spawn_blocking`, `thread::spawn` or another `.spawn(…)`. Every method of
   `AccountService`, `SyncService` and the parts of an account's folder (`FolderLifecycle`,
   `SyncSettings`, `FileCalls`, `UnsyncedItems`, `FolderActivity`) but the private ones carries
   `#[tracing::instrument(parent = &self.span, …)]`, and every method of `KernelRequests`'
   `Filesystem` opens with `let _span = self.span.enter();`. So each line of an account's work
   names the account ([docs/design/README.md](docs/design/README.md), "The log").

Test code is exempt from rules 3, 7 and 9. `k1drive-cloud`, `k1drive-oauth`, `k1drive-onedrive` and
`k1drive-tree` know nothing of the daemon; the compiler keeps that order. A technical limit you
cannot remove gets an entry in [docs/limitations/](docs/limitations/README.md); what a change in the
code could remove is an issue.

## Licensing

By contributing, you agree that your changes are licensed under GPL-3.0-or-later, like the rest
of the project (see [LICENSE](LICENSE)).
