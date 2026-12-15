# Packaging

KOneDrive installs as three packages, `konedrived`, `konedrive` and `konedrive-kde`. They are built
for Debian 12 and 13, Ubuntu 26.04 LTS and 26.10, openSUSE Tumbleweed, Leap 16.0 and 16.1, and
Fedora 44 and 45: the latest release of each and the one before it, on x86_64 and aarch64. A
release has a `.deb` and an `.rpm` of each package for each architecture, on GitHub Releases and in
the package repository on GitHub Pages (§6). Debian 12 has no KDE Frameworks 6, so it gets no
`konedrive-kde`.

How to install, upgrade and remove: [the user guide](../user-guide.md#install). The files, each
with comments that say what it does and why:

| File | What it is |
|---|---|
| `.github/workflows/release.yml` | The release: build, package repository, install and upgrade checks, GitHub Release, Pages |
| `scripts/build-deb.sh` | The `.deb`s: of the programs, `konedrived` and `konedrive`, or of the plugins |
| `scripts/build-rpm.sh`, `packaging/rpm/konedrive.spec` | The three RPMs, from the `.deb`s' binaries or from source |
| `scripts/build-package-repository.sh` | The package repository: both repositories, signed |
| `scripts/check-packages.sh` | Installs the packages from the repository in a clean container and starts the programs; upgrades from the release before |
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
