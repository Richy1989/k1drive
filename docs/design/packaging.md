# Packaging

KOneDrive installs as three packages, `konedrived`, `konedrive` and `konedrive-kde`. They are built
for Debian 12 and 13, Ubuntu 26.04 LTS and 26.10, openSUSE Tumbleweed, Leap 16.0 and 16.1, and
Fedora 44 and 45: the latest release of each and the one before it, on x86_64 and aarch64. A
release has a `.deb` and an `.rpm` of each package for each architecture, on GitHub Releases and in
the package repository on GitHub Pages (§6). Debian 12 has no KDE Frameworks 6, so it gets no
`konedrive-kde`. Where the packages are not built, an AppImage of the same programs installs
KOneDrive for the user (§7).

How to install, upgrade and remove: [the user guide](../user-guide.md#install). The files, each
with comments that say what it does and why:

| File | What it is |
|---|---|
| `.github/workflows/release.yml` | The release: build, package repository, install and upgrade checks, GitHub Release, Pages |
| `scripts/build-deb.sh` | The `.deb`s: of the programs, `konedrived` and `konedrive`, or of the plugins |
| `scripts/build-rpm.sh`, `packaging/rpm/konedrive.spec` | The three RPMs, from the `.deb`s' binaries or from source |
| `scripts/build-package-repository.sh` | The package repository: both repositories, signed |
| `scripts/check-packages.sh` | Installs the packages from the repository in a clean container and starts the programs; upgrades from the release before |
| `scripts/build-appimage.sh`, `packaging/appimage/` | The AppImage, its `AppRun` and its icon |
| `scripts/check-appimage.sh` | Runs the AppImage in a clean container: it installs, starts and is removed |
| `scripts/version.sh` | The version of a build ([releasing.md](../releasing.md#the-version)) |
| `scripts/install-session-files.sh` | The unit, D-Bus and launcher files, with `/usr/bin` paths |
| `packaging/debian/` | The control files and the maintainer scripts |
| `packaging/systemd/`, `packaging/dbus/`, `packaging/applications/` | The session's files |

## 1. The three packages

**`konedrived`** holds the daemon, `konedrivectl`, the user unit and the D-Bus activation file. It
needs no desktop: `fuse3`, whose `fusermount3` mounts the folders, the system's certificates, and a
session bus, which a minimal system may lack (`default-dbus-session-bus` on Debian and Ubuntu,
`dbus` on Fedora, `dbus-service` on openSUSE). A machine without a desktop, such as a server or
one reached over SSH, installs it alone, and so does one where another program drives the daemon
over D-Bus. Where no Secret Service runs, the user switches the daemon's
secrets to files before the first sign-in ([accounts.md](accounts.md) §9).

**`konedrive`** holds the window, with its tray, and the launcher entry. It needs nothing of KDE or
Qt. Two of its dependencies are easy to miss: the libraries the window loads with `dlopen`, which no
library dependency names, and the desktop portal with a backend, whose file chooser picks the
folder.

**`konedrive-kde`** holds the Dolphin plugins. They link KIO and Qt, so a desktop without Dolphin
installs `konedrive` alone. They open no window, so they need the daemon and not the window.

**Each needs `konedrived` of its own version**, since the D-Bus interfaces carry no version
([desktop.md](desktop.md) §2.1). Where Dolphin is, `dnf` and `zypper` install `konedrive-kde` along
with `konedrived` (`Supplements:`). Nothing installs the window by itself: a desktop names
`konedrive`, which brings `konedrived`, and an upgrade keeps it, as the package keeps its name.

**Nothing runs as root.** The daemon is a user service, and `fusermount3` of `fuse3` is the only
privileged program involved.

**A package carries only the license.** The documentation is the repository's, on GitHub. The
launcher entry and the notifications use the theme's `folder-cloud`, and the window's own icons are
built into the program ([desktop.md](desktop.md) §5).

## 2. One build for every distribution

Each package is built once per architecture, on the oldest release it serves, on GitHub's runner of
that architecture. Nothing is cross-compiled, and the same binaries go into the `.deb` and the
`.rpm`:

- **The programs**, `konedrived` and `konedrive`, are built on Debian 12, which has the oldest
  glibc (2.36).
- **The plugins**, `konedrive-kde`, are built on Debian 13, which has the oldest Qt (6.8) and KDE Frameworks
  (6.13). Qt loads a plugin built with an older Qt 6 and refuses one built with a newer one, so a
  plugin built on the oldest loads everywhere. Below KDE Frameworks 6.21, "Move to Trash" in the
  folder downloads the file into the home trash first (K34): Debian 13 and Leap 16.0 have that.

The RPMs are made from those binaries with no compiler. They serve Fedora and openSUSE both, so
each of their dependencies names a library, or a package both distributions have. A release's
`konedrived` must not serve the token export: the RPM's `%check` stops the build if it does
([desktop.md](desktop.md) §2.5). The release then installs each architecture's packages from the
package repository it built (§6) in a clean container of every release, where the programs must
start.

## 3. The daemon's unit

`konedrived.service` is a user unit, which D-Bus starts at the first call. The packages enable
nothing. When the daemon exits with a failure, systemd starts it again after 5 seconds. After its
end, however it ended, `konedrived --tidy` takes off a mount it left ([mount.md](mount.md) §8).

## 4. Install, upgrade and removal

Only `konedrived`, which holds the unit, has scripts: the RPM's systemd user-unit macros, and the
same by hand in the `.deb`'s `postinst` and `prerm`, since Debian 12's debhelper cannot restart user
units. They reach every logged-in user's manager, and do nothing where systemd does not run. A
first install starts nothing, an upgrade restarts a daemon that runs, and a removal stops it.
Removing `konedrive` or `konedrive-kde` leaves the daemon running.

**From a release before 0.3.99**, whose `konedrive` held the daemon, an upgrade of `konedrive`
brings `konedrived` along, and the daemon's files move into it in the same transaction:

- **dnf and zypper** take a file from the package that leaves it, so nothing is renamed and nothing
  needs `Obsoletes` or `Provides`. The old `konedrive`'s own scripts restart the daemon, as it is
  upgraded. `konedrived` conflicts with a `konedrive` before 0.3.99, so that installing it alone
  upgrades that one too.
- **apt**: `konedrived` has `Breaks` and `Replaces` on a `konedrive` before 0.3.99, which lets it
  take the files and upgrades the two together. The old `konedrive`'s scripts restart nothing then,
  so `konedrived`'s `postinst` restarts a running daemon at every install, not only at its upgrade:
  `try-restart` starts none that is not running. `apt upgrade` installs the new package;
  `apt-get upgrade` keeps `konedrive` back until `apt-get install konedrive`.

The release checks this upgrade for each package manager, from the newest release in the
repository, while a user's daemon runs (`scripts/check-packages.sh --upgrade`).

**An upgrade** takes the folder away while the daemon restarts (F296). Until the new daemon has
mounted it again, the folder shows only what is on disk and takes no change, and a program that
held a file of it open gets an error. A running window restarts itself as the new program
([desktop.md](desktop.md) §4). The package manager cannot warn first, so the user guide says to
close such programs before upgrading.

**A removal** leaves each user's settings, stores, refresh tokens and folders. Each folder is left
read-only, showing its downloaded files, and `konedrivectl`, which could give the write bits back,
is gone. So the user guide says to disconnect every account first; the package cannot refuse
(R3).

## 5. The developer install and the packages

`scripts/dev-install.sh` installs for the user alone, and each of its files takes precedence over
the package's:

| Developer install | Takes precedence over |
|---|---|
| `~/.config/systemd/user/konedrived.service` | `/usr/lib/systemd/user/konedrived.service` |
| `~/.local/share/dbus-1/services/org.konedrive.Daemon.service` | `/usr/share/dbus-1/services/…` |
| `~/.local/bin/konedrive*`, ahead on the usual `PATH` | `/usr/bin/konedrive*` |
| `~/.local/share/applications/org.konedrive.KOneDrive.desktop` | the package's in `/usr/share` |
| Dolphin plugins installed by hand, with `QT_PLUGIN_PATH` | the `konedrive-kde` plugins |

So the two must not be used together. `scripts/dev-uninstall.sh` removes the developer install and
keeps the settings, the stores, the refresh tokens and the folders, so the packaged daemon starts
where the other stopped
([developing.md](../developing.md#switching-from-the-developer-install-to-the-packages)).

## 6. The package repository

One site on GitHub Pages, `https://kartas39.github.io/konedrive/`, holds two repositories: an
rpm-md one for Fedora and openSUSE, and an apt one for Debian and Ubuntu, each with both
architectures. A person adds it once, as [the user guide](../user-guide.md#install) says, and the
system's updates bring every release after that.

| Path | What it is |
|---|---|
| `konedrive.asc` | The public key |
| `rpm/konedrive.repo` | What `dnf config-manager addrepo` and `zypper addrepo` add |
| `rpm/*.rpm`, `rpm/repodata/` | The RPMs, and createrepo_c's metadata with `repomd.xml.asc` |
| `deb/konedrive.sources` | The apt source (deb822), with `Signed-By` |
| `deb/pool/main/`, `deb/dists/stable/` | The `.deb` files; `Release`, `InRelease`, `Release.gpg` and the `Packages` of `main` for `amd64` and `arm64` |

**Made by the release, of its own packages**: nothing is built twice. The release's `repository`
job runs `scripts/build-package-repository.sh` on this run's packages and on those of the two
releases before it, from 0.3.0 on, which it downloads from their release pages: about 260 MB of
the 1 GB a Pages site may hold, and a version or two to go back to. The site is built anew each
time and deployed from an artifact (`actions/deploy-pages`), so no branch keeps the packages'
history.

**One suite for every release.** The `.deb` files serve Debian 12 and 13 and both Ubuntu releases
alike, so apt has one suite, `stable`, with one component, `main`. On Debian 12 `konedrive-kde` is
in the index but cannot be installed, since KDE Frameworks 6 are not there; nothing pulls it in. The
RPMs serve Fedora and openSUSE alike (§2), so one rpm-md repository holds both architectures, and
each machine takes its own.

**Signed with a key made for KOneDrive's packages alone**: RSA 4096, for signing only, with no
expiry. An expiry would make every user import the key again, which no package manager does by
itself; a key that leaks is revoked instead. Where the key is kept:
[releasing.md](../releasing.md#the-signing-key).

- Every RPM carries a signature (`rpmsign`), and the RPMs on the release page are the same files.
- `repomd.xml` has a detached signature, `repomd.xml.asc`. `konedrive.repo` makes dnf and zypper
  check it and every package.
- apt's `Release` is signed as `InRelease` and `Release.gpg`. A `.deb` carries no signature: apt
  checks it against its hash in the signed `Release`, as Debian's own repositories have it.

**Caches.** GitHub Pages lets a cache keep a file for 10 minutes, so for those minutes after a
deploy a client may read either the new site's files or the old one's.

- apt reads each index by its hash (`Acquire-By-Hash`), and createrepo_c puts the hash in each
  metadata file's name. So a new `InRelease` or `repomd.xml` never meets an older file.
- An old `InRelease` or `repomd.xml` still finds its files: the build fetches those the published
  one names from the live site, checks each against its hash, and keeps them beside the new ones.
  When it cannot (the first publish, the site out of reach), it builds the site without them and
  says so in the log; the release goes on.
- The build stops if an index the new `Release` names is not there by its hash.
- Only a `repomd.xml` and its signature from different sites can disagree for those minutes, and
  dnf or zypper then reports a bad signature until its next refresh.

**Checked before it is published.** The release installs each architecture's packages from the
site in a clean container of every release (`scripts/check-packages.sh`). The site is served over
HTTP there, and the repository is added as the user guide adds it, so the package manager checks
every signature. A dry run builds and checks the same site, signed with a key made for the run
alone: the release key is read only by a tag's run.

## 7. The AppImage

For the distributions the packages do not serve: Arch Linux and those built on it, the immutable
ones (Fedora Silverblue and Kinoite, Bazzite, SteamOS), and others with glibc 2.36 or newer. A
release has `KOneDrive-x86_64.AppImage` and `KOneDrive-aarch64.AppImage`. The AppImage is an
installer: it puts KOneDrive under `~/.local` for the user who runs it, and no program runs from
it. The programs know nothing of it.

**What it holds** (`scripts/build-appimage.sh`): the release's programs and plugins, the same files
as in the packages (§2), with nothing built again; the session's files of `packaging/` as they are,
which name `~/.local/bin`; `packaging/appimage/AppRun`; the license; and the icon that shows the
AppImage file, `cloud_checkmark` of Fluent UI System Icons (MIT) in the tray's blue. The launcher
entry it installs keeps the theme's `folder-cloud`. appimagetool and the runtime are pinned by
release and SHA-256: appimagetool would otherwise download the runtime of the "continuous" release.

**`AppRun`, at each run:**

1. It takes `$XDG_RUNTIME_DIR/konedrive-appimage.lock` (`flock`), so that two runs at once take
   turns: the second finds the version installed, and only starts the window. It refuses when the
   packages are installed, whose files its own would take precedence over (§5). It looks for
   `/usr/bin/konedrived`, of the package `konedrived`, which the others need, and the refusal names
   that package, whose removal takes the others with it.
2. When the installed `konedrived --version` differs from its own, version or commit, or a file
   of the session is missing, as an `--uninstall` that could not remove the programs leaves it, or
   where Dolphin is a plugin, as a repair that failed may leave it, it installs the files of the
   developer install (§5), the launcher entry with an absolute `Exec=`, quoted and escaped as the
   window writes the start-at-login entry. `install(1)` writes a new inode, so a program that runs
   is not hurt. Where `dolphin` is, the plugins go to `~/.local/lib64/plugins/kf6/`, and
   `~/.config/plasma-workspace/env/konedrive-dolphin.sh`, which Plasma runs at login, adds that
   folder to `QT_PLUGIN_PATH`. `konedrived` goes last, so an install cut short is done again at the
   next run. The same version, installed whole, installs nothing: a run then only opens the window,
   and does not take the folder away.
3. At every run, `systemctl --user daemon-reload` and the session bus's `ReloadConfig`: both are
   cheap and change nothing that is current, and a reload an earlier run could not do is done.
   Then, when the running daemon's program (`/proc/<MainPID>/exe`) is not the installed
   `konedrived`, as after an install, this run's or one whose restart failed,
   `systemctl --user try-restart konedrived.service`; not after an install that failed, whose
   `konedrived` may not start.
4. It releases the lock, and starts `~/.local/bin/konedrive` without the files it holds open, and
   in a session of its own.
   The runtime keeps the AppImage mounted while a process holds one of them, and a terminal closed
   after the run leaves the window running.

What goes wrong is told as a desktop notification as well (`org.freedesktop.Notifications`): an
AppImage started from a file manager has no terminal. The window still starts, and says that the
service is not running. A glibc older than the programs' is told before anything is installed.

**An upgrade** is a newer AppImage, run the same way. `try-restart` brings up the new daemon, which
migrates its store, and a running window restarts itself as the new program
([desktop.md](desktop.md) §4). The folder is away while the daemon restarts (F296), as with a
package. The settings, the stores, the refresh tokens and the start-at-login entry are not in the
AppImage, so an upgrade keeps them, and so does a move between the AppImage and the packages. To
the packages: they are installed, and then `--uninstall` removes the AppImage's files, and the
packages' daemon takes the accounts over. From the packages: they are removed without a
Disconnect, `konedrived` included, and the AppImage's install restarts the daemon, which still runs
the removed program.
The start-at-login entry starts the program that wrote it; at start, the window points an entry that
names another program at itself, and keeps the rest of it as the desktop may have changed it.

**`--uninstall`** removes what `AppRun` installs, and keeps what a package's removal keeps (§4).
Unlike a package, it refuses while an account is connected, whose folder would stay read-only (R3).
It asks the daemon (`konedrivectl account list`), which reads `config.toml` as it does at its
start, and refuses too when the daemon does not answer or cannot read the file. It does not ask
where the packages are, whose daemon takes the accounts over, nor once an earlier `--uninstall` got
past the daemon's stop: the activation file is gone then. The bus forgets the activation file
first, so that no call starts the daemon again; the daemon is then stopped while its program is
there for the unit's `ExecStopPost`. While the bus name still has an owner, the activation file
comes back and nothing else is removed. `konedrived` goes first of the other files, and a run
installs again when a file is missing. A file it cannot remove, the activation file included, is
told, and the exit status is 1.

**Checked by the release**, where nothing was built (`scripts/check-appimage.sh`): in a clean
container of Debian 12 (the oldest glibc, without Dolphin), of Debian 13 (the oldest KDE Frameworks,
with Dolphin) and of Arch Linux (x86_64), it runs with `--appimage-extract-and-run`. Over the
packages it refuses, and names `konedrived`. It installs, also into a home whose path the `Exec=`
line has to quote, and after a run that holds the lock; the programs start; a second run installs
nothing and reloads the session's files; a daemon that runs a replaced program is restarted, but not
after a failed install; `--uninstall` refuses with an account, with a daemon that does not answer or
does not stop, and says what it could not remove; with the packages there it removes all the same; a
run after an `--uninstall` that left the programs installs the rest again, and one after a lost
plugin the plugin; and it leaves no file of the program. The job's container has no systemd user
manager: a `systemctl` of the check stands for it, and runs and stops the installed `konedrived` as
the unit does. The user manager itself and the AppImage's own FUSE mount are not checked there.

**What the host needs:** `fuse3`, whose `fusermount3` is setuid and cannot be in the AppImage, and
which the AppImage's runtime needs too; a systemd user session; a Secret Service, or the daemon's
secrets in files ([accounts.md](accounts.md) §9); glibc 2.36 or newer; for the plugins, Plasma with
Qt 6.8 and KDE Frameworks 6.13 or newer. The desktop portal is optional: without it, the window
takes a typed path. Not served: glibc below 2.36 (Ubuntu 22.04, Mint 21, RHEL 9), hosts without
systemd, and NixOS.
