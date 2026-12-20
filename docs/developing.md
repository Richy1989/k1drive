# Developing K1Drive

How to build K1Drive, install a development copy and run the tests. The checklist before you
push is in [CONTRIBUTING.md](../CONTRIBUTING.md). How it works: [design/](design/README.md).

## Build dependencies

```
# Fedora
sudo dnf install rust cargo gcc-c++ fontconfig-devel freetype-devel dbus-daemon desktop-file-utils \
  cmake extra-cmake-modules qt6-qtbase-devel kf6-ki18n-devel kf6-kcoreaddons-devel kf6-kio-devel
# Debian 13 and Ubuntu
sudo apt install build-essential pkg-config curl git libfontconfig-dev libfreetype-dev dbus-daemon \
  cmake extra-cmake-modules gettext qt6-base-dev libkf6kio-dev libkf6coreaddons-dev libkf6i18n-dev
# openSUSE
sudo zypper install gcc-c++ pkg-config curl git fontconfig-devel freetype2-devel dbus-1-daemon \
  cmake kf6-extra-cmake-modules qt6-base-devel kf6-kio-devel kf6-kcoreaddons-devel kf6-ki18n-devel
```

- **Rust:** CI uses Rust 1.98.1 (`RUST_VERSION` in each workflow under `.github/workflows/`; one
  pull request moves all three). On Debian, Ubuntu and openSUSE, install Rust with
  [rustup](https://rustup.rs), as the release workflow does. `rustup toolchain install 1.98.1`
  gives you CI's version.
- **The Dolphin plugins:** the second line of each command. They need CMake 3.24, Qt 6.8 and KDE
  Frameworks 6.13 or later, so not Debian 12. Their tests also need Qt's SVG icon engine and the
  Breeze icons, which a Plasma desktop has (on Debian, `qt6-svg-plugins` and `breeze-icon-theme`).
- **The window:** its first build downloads Skia's prebuilt library from GitHub.

## Build and install for your user

```
cargo build --workspace
scripts/dev-install.sh
```

`scripts/dev-install.sh` builds with the `dev-tools` feature ([below](#exporting-an-access-token))
and installs for your user: `k1drived`, `k1drivectl` and the window `k1drive` in
`~/.local/bin`, the systemd user units, the D-Bus activation file, the launcher entry, the
window's start at login and the icon. It enables the daemon's start at login. The daemon starts at
login where you have settings, and when something asks for it, and needs `fusermount3` (the
`fuse3` package) to mount a folder. `scripts/dev-uninstall.sh` removes it all and keeps your
settings, tokens and folders. Never use it together with the packages:
[switching](#switching-from-the-developer-install-to-the-packages). A developer install of
KOneDrive, made before the rename, is removed by that tree's own `scripts/dev-uninstall.sh`
first; its settings stay under the old names, which only the packages move.

To try this tree's daemon without installing it: `tests/fuse-probe/try-on-host.sh start`. It
stops the installed daemon and runs this tree's, with its own configuration and state in
`~/.k1drive-fuse-trial`. Add an account with `target/release/k1drivectl`, and register a new,
empty folder. `stop` starts the installed daemon again.

## Watching the daemon's log

```
journalctl --user -u k1drived -f
journalctl --user -u k1drived -p warning               # its warnings and errors alone
journalctl --user -u k1drived --grep '\[Personal\]'    # the account labelled Personal
```

Each line names its level, the account whose work it is by its label, and the module it comes
from, and the journal keeps it at that priority ([design/README.md](design/README.md), "The
log"). For debug detail, run
`systemctl --user edit k1drived`, add these lines, and run `systemctl --user restart k1drived`.
Delete the lines the same way when you are done.

```
[Service]
Environment=RUST_LOG=warn,k1drive=debug,fuser=info
```

The window's log is in the journal of its unit:
`journalctl --user -u 'app-io.github.kartas39.K1Drive@*' -f`. Started in a terminal, it writes
there instead. The trial daemon of `try-on-host.sh` logs to `~/.k1drive-fuse-trial/daemon.log`.

## The Dolphin plugins

Build and test the two plugins of `dolphin/`:

```
cmake -S dolphin -B build/dolphin -DBUILD_TESTING=ON
cmake --build build/dolphin
ctest --test-dir build/dolphin --output-on-failure
```

To install them for your user, with no root, install them into `~/.local` and tell Plasma to look
there. Then log out and back in. The install prints where the plugins went; if it is not
`lib64/plugins`, change the path to match.

```
cmake -S dolphin -B build/dolphin-user -DCMAKE_INSTALL_PREFIX="$HOME/.local" \
  -DCMAKE_BUILD_TYPE=RelWithDebInfo -DBUILD_TESTING=OFF
cmake --build build/dolphin-user && cmake --install build/dolphin-user
mkdir -p ~/.config/plasma-workspace/env
echo 'export QT_PLUGIN_PATH="$HOME/.local/lib64/plugins${QT_PLUGIN_PATH:+:$QT_PLUGIN_PATH}"' \
  > ~/.config/plasma-workspace/env/k1drive-dolphin.sh
```

To remove them, delete the files listed in `build/dolphin-user/install_manifest.txt` and
`k1drive-dolphin.sh`. To install them for the whole system instead, use
`-DCMAKE_INSTALL_PREFIX=/usr` and `sudo cmake --install`; Qt finds them there by itself.

## Building the RPM packages

On Fedora, as yourself, never as root:

```
sudo dnf install rpm-build
sudo dnf builddep packaging/rpm/k1drive.spec
scripts/build-rpm.sh
sudo dnf install ./target/rpm/RPMS/$(uname -m)/k1drive*.rpm
```

The script packages the committed tree; uncommitted changes are left out. `--dev-tools` adds the
token export. The version is `Cargo.toml`'s as it is, `0.3.99` between releases, and the packages'
release is `0`, as in `0.3.99-0.fc45`: the release's packages of the same version, `-1`, replace
them ([releasing.md](releasing.md#the-version)). Two builds of `main` have the same version, and
`dnf install` leaves the first in place. Put the second over it with:

```
sudo dnf reinstall ./target/rpm/RPMS/$(uname -m)/k1drive*.rpm
```

## Building the Debian packages

On Debian or Ubuntu, with `dpkg-dev` installed, as yourself:

```
scripts/build-deb.sh k1drive         # k1drived and k1drive
scripts/build-deb.sh k1drive-kde
sudo apt install ./target/deb/k1drived_*.deb ./target/deb/k1drive_*.deb ./target/deb/k1drive-kde_*.deb
```

The packages are `X.Y.Z-0`, below the release's `X.Y.Z-1`, as with the RPMs. Two builds of `main`
have the same version: put the second over the first with:

```
sudo apt install --reinstall ./target/deb/k1drived_*.deb ./target/deb/k1drive_*.deb ./target/deb/k1drive-kde_*.deb
```

Debian 12 has no KDE Frameworks 6: build and install `k1drived` and `k1drive` alone there
(`scripts/build-deb.sh k1drive`, then the same `apt install` without `k1drive-kde`).

To build as the release does, run these in podman containers of `debian:12` and `debian:13`, then
`scripts/build-rpm.sh --prebuilt target/deb/prebuilt` in one of `fedora:44`.
`scripts/build-package-repository.sh SITE VERSION NEW [EARLIER...]`, in a container of `debian:13`
with a GnuPG keyring of one secret key, makes the package repository of the packages in `NEW`, of
the version `VERSION` such as `0.3.99`, and of the earlier releases' in `EARLIER`, for the address
in `packaging/repository/address`. As root in a
clean container of a release, `scripts/check-packages.sh SITE VERSION` installs the packages of
`VERSION`, their version and release such as `0.3.99-0`, from it and checks that they start
(`--no-kde` on Debian 12). `--upgrade` upgrades to them from the release before, the newest other
version in `SITE`, while a user's daemon runs, in a container whose first process is systemd: start
it with `podman run -d --systemd=always … scripts/check-packages.sh --boot`, then run the check with
`podman exec`, as the release's `upgrade` job does. `scripts/build-appimage.sh target/deb/prebuilt`,
in a container of `debian:13`, makes the AppImage of those programs and plugins, and
`scripts/check-appimage.sh APPIMAGE`, as root in a clean container of `debian:12`, `debian:13` or
`archlinux`, checks it. Try an AppImage you built in a container too: on your own machine it
installs into your `~/.local` and restarts your service. Why:
[design/packaging.md](design/packaging.md) §2, §6 and §7.

## Switching from the developer install to the packages

The development install's files take precedence over the packages'
([design/packaging.md](design/packaging.md) §5). Remove it first:

```
scripts/dev-uninstall.sh
sudo dnf install ./target/rpm/RPMS/$(uname -m)/k1drive*.rpm
```

The packaged daemon carries on where this one stopped. Remove the Dolphin plugins you installed
for your user, as [above](#the-dolphin-plugins). If the window was running, quit it from its tray
icon and start it again from the launcher.

## Tests

| Suite | What it tests | How to run it | CI |
|---|---|---|---|
| Every crate | Unit and integration tests; nothing mounted | `cargo test --workspace` | Yes |
| Development build | The token export, `k1drivectl dev` | Below | Yes |
| The window | Its state, pages and connections | `cargo test -p k1drive-window` | Yes |
| The words | The catalogue, the generated C++ | `cargo test -p k1drive-text` | Yes |
| Dolphin plugins | Emblems and the context menu | `ctest`, [above](#the-dolphin-plugins) | Yes |
| Structure | The rules of CONTRIBUTING.md | `scripts/check-structure.sh` | Yes |
| Doc comments | rustdoc's warnings and broken links | Below | Yes |
| Dead code | What nothing in `k1drived` calls | `scripts/check-dead-code.sh` | Yes |
| GNOME Keyring | The secret store against a keyring of the test's own | `tests/gnome-keyring/run.sh`, in a container | Yes |
| KWallet | The secret store against a wallet of the test's own | `tests/kwallet/run.sh --vm`, in a VM | Yes |
| Secret store | Your real KWallet or GNOME Keyring | Below | No |
| VM suite | A mounted folder | [Below](#the-vm-suite) | No |
| Upload harness | OneDrive itself, on a test account | [Below](#the-guarded-upload-harness) | No |
| Stress run | Many uploads, on a test account | [tests/stress](../tests/stress/README.md) | No |

```
cargo test -p k1drived -p k1drivectl --features k1drived/dev-tools,k1drivectl/dev-tools
RUSTDOCFLAGS="-D warnings" cargo doc --locked --workspace --no-deps --document-private-items
cargo test -p k1drived secret_service_round_trip -- --ignored
```

While you work on one part, narrow the run: `cargo test -p k1drived --lib`, or one test binary
with `cargo test -p k1drivectl --test sync_cli`.

CI runs on every pull request: every test of the workspace with all features, unit and
integration alike (`cargo test --workspace --all-features`, the window in a job of its own), the
dead-code check, the Dolphin plugins' `ctest` and the structure checks. The tests that need a
mounted folder are ignored there and run in the VM suite. A release runs no tests.

A test that runs a program it makes, a stand-in for `balooctl6` or `xdg-open`, has a child process
write it (`write_program` in the tests that have one), never its own process. The tests of a
binary run as threads of one process, and a child process another test starts meanwhile holds
that process's descriptors until its own exec: while one of them is open for writing on the
stand-in, the stand-in's exec fails with `ETXTBSY` ("Text file busy").

### The VM suite

A sync folder is a FUSE mount, and nothing is mounted on the host. So the tests of a mounted
folder run in a `virtme-ng` VM, over the fake OneDrive. The host needs `vng` (virtme-ng), QEMU and
`/dev/kvm` (your user in the group `kvm`), and no `sudo`.

```
tests/fuse-probe/run.sh                                # every default group
tests/fuse-probe/run.sh file_reads                     # one group, or several
ONLY="<scenario>" tests/fuse-probe/run.sh file_writes  # one scenario of a group
tests/fuse-probe/run.sh kio_trash                      # by name only; needs Qt and KF 6 headers
```

- **Groups:** `service`, `mounted_folder`, `file_writes`, `file_reads`, `daemon_restarts`,
  `shared_folders`, `google_drive`, `nextcloud_drive` and `cli`. `shared_folders` runs a folder shared
  with the account from a second drive of the fake OneDrive. `service` prints the daemon's answers for a person and checks nothing.
  `google_drive` runs Google Drive's own cases over a fake Google Drive (`fake-google-drive`),
  and `nextcloud_drive` Nextcloud's over a fake Nextcloud (`fake-nextcloud`); the
  other groups run over the fake OneDrive. `cli` runs `k1drivectl`'s tests of a mounted folder.
- **A failure:** the run fails when a scenario fails that `tests/fuse-probe/expected-to-fail.txt`
  does not name. `SERVICE_LOG=warn,k1drive=debug,fuser=info` sets the filter of the daemon's log
  (its own default otherwise), and `EVIDENCE_LOG_LINES=400` how much of it a failed scenario
  prints.
- **Space:** the guest's disk, `tests/fuse-probe/target/disk.img`, takes 24 GiB. `VM_MEMORY` sets
  the guest's memory, 8G by default.

## A new reason or refusal

The daemon sends codes. What a code means to a person is written once, in
`crates/k1drive-text` ([design/desktop.md](design/desktop.md) §2.6). For a new code:

1. **The code:** a variant with its key in `crates/k1drive-reason/src/lib.rs` (`Reason`,
   `WaitsFor`), or a name in `crates/k1drive-dbus/src/refusal.rs` (`Refusal`).
2. **Its words:** an entry in `src/reasons.rs`, `src/waits.rs`, `src/skipped.rs`, `src/files.rs`
   or `src/menu.rs` of `k1drive-text`: one sentence, as the window or the plugin shows it. The
   crate's tests fail until the code has an entry; an entry may say that the code has no sentence.
3. **The generated C++**, when `src/files.rs`, `src/menu.rs` or `src/service.rs` changed: write it
   again and commit it. Never edit `dolphin/src/generated/` by hand. CI fails when it differs from
   the catalogue.

A refusal whose sentence needs more than its name (the path it is about, why) gets it as a value
(`RefusalValues`, [design/desktop.md](design/desktop.md) §2.4): the daemon puts it there in
`crates/k1drived/src/dbus/fault.rs`, and no client reads it out of the message.

```
K1DRIVE_UPDATE_GENERATED=1 cargo test -p k1drive-text
```

## Exporting an access token

A development build can write an account's access token to a file, for test runs. Only the
`dev-tools` feature has this; `scripts/dev-install.sh` and `scripts/build-rpm.sh --dev-tools` turn
it on. A released package has neither the daemon's `io.github.kartas39.K1Drive.TokenExport` interface nor
`k1drivectl dev`, and its build fails if `k1drived` names that interface.

```
k1drivectl --account <account> dev export-access-token --out <file>
k1drivectl --account <account> dev export-access-token --read-write --out <file>
```

- The token lasts about an hour, and is never the refresh token. Only you can read the file.
  Delete it when the test is done.
- Without `--read-write`, the token can only read, whatever the account's mode.
- With `--read-write`, the token can change files. The daemon hands it out only when the account
  is read-write, its drive is listed in `write_test_drive_ids`, and the token reaches that drive.
  That is all the list decides: whether an account uploads is its user's choice.
- `write_test_drive_ids` is empty by default, and nothing in K1Drive writes it. Add the test
  account's `drive_id` by hand, at the top of `~/.config/k1drive/config.toml`, before the first
  `[[accounts]]`: `write_test_drive_ids = ["<drive id>"]`.

## The guarded upload harness

`k1drive-write-test` (`tests/write-account/`) checks, against OneDrive itself, what the uploads
assume of it ([design/writes.md](design/writes.md)). It writes, so it runs only against a separate
test account, never your own. It refuses to start unless every guard holds:

1. `--graph-test-drive` is the drive both tokens reach, and `write_test_drive_ids` in the
   `config.toml` given with `--daemon-config` lists it.
2. The drive has less than 1 GiB in use and fewer than 1000 items, unless `--large-test-drive`.
3. Every write stays in `/k1drive-write-test/<run id>/`, which goes to the recycle bin at the
   end. A proxy on `127.0.0.1` refuses any other request before it leaves the machine.
4. At most 64 MiB per file, 200 MiB of content and 500 requests per run.

A run, within the hour a token lasts; `Test` is the test account:

```
k1drivectl --account Test account mode read-write
k1drivectl --account Test dev export-access-token --read-write --out /tmp/kd-rw.token
k1drivectl --account Test account mode read-only
k1drivectl --account Test dev export-access-token --out /tmp/kd-ro.token
cargo run -p k1drive-write-test -- --graph-test-drive <id> \
    --graph-token /tmp/kd-rw.token --graph-read-only-token /tmp/kd-ro.token \
    --daemon-config ~/.config/k1drive/config.toml
rm /tmp/kd-rw.token /tmp/kd-ro.token
```

`--only placeholders` (what holds an upload session's empty file), `--only notifications`
(what a write sends on the notification socket) and `--only revisions` (the restore of a file's
earlier revision) need the read-write token only. Each check prints
`PASS`, `FAIL` or `LOOK` (check it by hand). The exit status is 0 when nothing failed, 1 when a
check failed, and 2 when a guard refused: `REFUSED` before anything was written, `STOPPED` mid-run.

### Google Drive's test account

`--service google-drive` checks what is assumed of Google Drive
([design/google-drive.md](design/google-drive.md) §10) by the same guards in Google's terms:

1. `--google-test-drive` is the id of the test account's My Drive root, which the token reaches,
   and `write_test_drive_ids` lists it. The root is read first, before anything is written: a
   refused run names the id the token reaches, which is how the first run learns it.
2. The drive has less than 1 GiB in use and fewer than 1000 items, unless `--large-test-drive`.
3. Every write stays in the folder `<run id>` the run makes in `k1drive-write-test` in My
   Drive's root. No request names a path: the proxy checks each by id, and the run deletes its
   folder for good at the end, so nothing stays in the trash.
4. The same caps.

The run signs in by itself, with the test account's own OAuth client, made as
[google-app-registration.md](google-app-registration.md) says, signed in to Google Cloud as the
test account: Personal mode, which makes its own project and a client of type "Desktop app", and
the Google Drive API enabled in that project; no consent screen and no publishing. `--google-client` is the client's JSON, which the console
offers to download when the client is made, the only time it shows the secret; keep it private
(`chmod 600`). The first run prints an address to open in a browser on this machine, where you
sign in as the test account; the refresh token is kept in the `0600` file `--google-token` names,
and the next runs use it. Delete it when the measurements are done.

```
cargo run -p k1drive-write-test -- --service google-drive --google-test-drive <root id> \
    --google-client ~/kd-google-client.json --google-token ~/kd-google.token \
    --daemon-config ~/.config/k1drive/config.toml
rm ~/kd-google.token
```

Most of its checks are measurements, printed as `LOOK` lines for the design. Whether a second
sign-in of the account gives a refresh token again is seen by a run with a new `--google-token`
file: the sign-in says so, or refuses for want of one.
