# Packaging

K1Drive installs as three packages, `k1drived`, `k1drive` and `k1drive-kde`. They are built
for Debian 12 and 13, Ubuntu 26.04 LTS and 26.10, openSUSE Tumbleweed, Leap 16.0 and 16.1, and
Fedora 44 and 45: the latest release of each and the one before it, on x86_64 and aarch64. A
release has a `.deb` and an `.rpm` of each package for each architecture, on GitHub Releases and in
the package repository on GitHub Pages (§6). Debian 12 has no KDE Frameworks 6, so it gets no
`k1drive-kde`. Where the packages are not built, an AppImage of the same programs installs
K1Drive for the user (§7).

How to install, upgrade and remove: [the user guide](../user-guide.md#install). The files, each
with comments that say what it does and why:

| File | What it is |
|---|---|
| `.github/workflows/release.yml` | The release: build, package repository, install and upgrade checks, GitHub Release, Pages |
| `scripts/build-deb.sh` | The `.deb`s: of the programs, `k1drived` and `k1drive`, or of the plugins |
| `scripts/build-rpm.sh`, `packaging/rpm/k1drive.spec` | The three RPMs, from the `.deb`s' binaries or from source |
| `scripts/build-package-repository.sh` | The package repository: both repositories, signed |
| `scripts/check-packages.sh` | Installs the packages as from the release page and from the repository in a clean container, and starts the programs; upgrades from the release before |
| `scripts/build-appimage.sh`, `packaging/appimage/` | The AppImage and its `AppRun` |
| `scripts/check-appimage.sh` | Runs the AppImage in a clean container: it installs, starts and is removed |
| `scripts/version.sh` | The version of a build ([releasing.md](../releasing.md#the-version)) |
| `scripts/install-session-files.sh` | The units, the D-Bus, launcher and start-at-login files and the icon, with `/usr/bin` paths |
| `scripts/install-package-files.sh` | What only the packages hold: the move from KOneDrive, and the repository's configuration |
| `packaging/debian/` | The control files and the maintainer scripts |
| `packaging/systemd/user-managers.sh` | The work in each running user manager, which the RPM's and the `.deb`'s scripts share |
| `packaging/systemd/`, `packaging/dbus/`, `packaging/applications/`, `packaging/autostart/` | The session's files |
| `packaging/icons/` | K1Drive's icon |
| `packaging/repository/` | The site's address, and the key that signs it (§6) |
| `packaging/move-from-konedrive/`, `tests/move-from-konedrive/` | The move from KOneDrive, and its tests (§8) |

## 1. The three packages

**`k1drived`** holds the daemon, `k1drivectl`, the user units, the D-Bus activation file, the move
from KOneDrive (§8) and the package repository's configuration (§6). It needs no desktop: `fuse3`,
whose `fusermount3` mounts the folders, the system's certificates, a session bus, which a minimal
system may lack (`default-dbus-session-bus` on Debian and Ubuntu, `dbus` on Fedora, `dbus-service`
on openSUSE), systemd, and what the move runs (§8.3). A machine without a desktop, such as a server
or one reached over SSH, installs it alone, and so does one where another program drives the daemon
over D-Bus. Where no Secret Service runs, the user switches the daemon's secrets to files before the
first sign-in ([accounts.md](accounts.md) §9).

**`k1drive`** holds the window, with its tray, the launcher entry, the window's start at login (§3)
and the icon. It needs nothing of KDE or Qt. Two of its dependencies are easy to miss: the libraries
the window loads with `dlopen`, which no library dependency names, and the desktop portal with a
backend, whose file chooser picks the folder.

**`k1drive-kde`** holds the Dolphin plugins. They link KIO and Qt, so a desktop without Dolphin
installs `k1drive` alone. They open no window, so they need the daemon and not the window.

**Each needs `k1drived` of its own version**, since the D-Bus interfaces carry no version
([desktop.md](desktop.md) §2.1). Where Dolphin is, `dnf` and `zypper` install `k1drive-kde` along
with `k1drived` (`Supplements:`). Nothing installs the window by itself: a desktop names
`k1drive`, which brings `k1drived`, and an upgrade keeps it, as the package keeps its name.

**Nothing runs as root.** The daemon is a user service, and `fusermount3` of `fuse3` is the only
privileged program involved.

**A package carries only the license.** The documentation is the repository's, on GitHub.

**The icon** is K1Drive's, `io.github.kartas39.K1Drive` in hicolor: `packaging/icons/k1drive.svg`,
scalable, and `k1drive-small.svg` for 16, 22 and 24 pixels. The launcher entry, the window's start
at login and the notifications name it, and the window has it built in, with its other icons
([desktop.md](desktop.md) §5).

## 2. One build for every distribution

Each package is built once per architecture, on the oldest release it serves, on GitHub's runner of
that architecture. Nothing is cross-compiled, and the same binaries go into the `.deb` and the
`.rpm`:

- **The programs**, `k1drived` and `k1drive`, are built on Debian 12, which has the oldest
  glibc (2.36).
- **The plugins**, `k1drive-kde`, are built on Debian 13, which has the oldest Qt (6.8) and KDE Frameworks
  (6.13). Qt loads a plugin built with an older Qt 6 and refuses one built with a newer one, so a
  plugin built on the oldest loads everywhere. Below KDE Frameworks 6.21, "Move to Trash" in the
  folder downloads the file into the home trash first (K34): Debian 13 and Leap 16.0 have that.

The RPMs are made from those binaries with no compiler. They serve Fedora and openSUSE both, so
each of their dependencies names a library, or a package both distributions have. A release's
`k1drived` must not serve the token export: the RPM's `%check` stops the build if it does
([desktop.md](desktop.md) §2.5). The release then installs each architecture's packages from the
package repository it built (§6) in a clean container of every release, where the programs must
start.

## 3. The daemon's units, and the window at login

`k1drived.service` is a user unit with no `[Install]`, and two things start it:

| Way | How |
|---|---|
| At login | `k1drived-login.service`, a one-shot unit that the packages enable for every user (`systemctl --global enable`). It runs only where the user has settings, `ConditionPathExists=\|%E/k1drive/config.toml` (and KOneDrive's, §8.1), and starts the daemon with `systemctl --user start --no-block k1drived.service`. |
| By a client | D-Bus activation, `SystemdService=k1drived.service`, at a client's first call. The unit has no condition, so a person with no settings adds a first account. |

The package's scripts start the daemon as at login after an install or an upgrade (§4).

**Its log** goes to the journal: the unit sets no `StandardOutput=` or `StandardError=`, and the
daemon writes each line with its priority ([README.md](README.md), "The log").

**A stop stays stopped.** Nothing starts a stopped daemon by itself: no path unit, no `Restart=`
but on a failure. Only a client's call, the next login and the package's next install or upgrade
do. When the daemon exits with a failure, systemd starts it again after 5 seconds, and the start
takes off the mount it left ([mount.md](mount.md) §8).

**Turned off for one user:** `systemctl --user mask k1drived-login.service`, which the user guide
gives. `systemctl --user disable` cannot undo a global enable, whose link is in
`/etc/systemd/user`: systemd says so, and the unit still runs. A mask leaves D-Bus activation as
it is. The mask is a link of that name in `~/.config/systemd/user`, so the developer install and
the AppImage put the unit in `~/.local/share/systemd/user`, and never enable a masked one again.

**The window at login.** The `k1drive` package installs
`/etc/xdg/autostart/io.github.kartas39.K1Drive.desktop`, `Exec=k1drive --background`. The window's
switch "Start at login" turns it off with a user entry of the same name,
`$XDG_CONFIG_HOME/autostart/io.github.kartas39.K1Drive.desktop`, holding `Hidden=true`, as the
desktop's own settings do; on takes `Hidden=true` out, and the file with it when nothing else is in
it. The window writes no other entry. The AppImage has no system entry: `AppRun` writes the user
entry with its program (§7).

## 4. Install, upgrade and removal

Only `k1drived`, which holds the units, has scripts, written by hand for both formats: Debian 12's
debhelper cannot start user units, and the RPM's macros enable none for every user. What they do in
each running user manager is one shell fragment, `packaging/systemd/user-managers.sh`, which
`scripts/build-rpm.sh` and `scripts/build-deb.sh` put into the scripts. They do nothing where
systemd does not run, and a command that fails in one user manager stops nothing.

| When | RPM | `.deb` | What |
|---|---|---|---|
| The first install, a move from KOneDrive's packages included | `%post`, `$1` = 1 | `postinst configure` with no version before | `systemctl --global enable k1drived-login.service` |
| Every install and upgrade | `%posttrans`, once the old packages' scripts ran | `postinst configure` | in each running user manager: stop KOneDrive's daemon, should a client have started it again; `daemon-reload`; `try-restart k1drived.service`, so that a daemon that runs goes on with the new program; `start k1drived-login.service`, waited for, so that where the user has an account the daemon starts, the move first |
| The removal, not an upgrade | `%preun`, `$1` = 0 | `prerm remove` | in each running user manager: `disable --now k1drived.service`, stop the start at login and the move; then `systemctl --global disable k1drived-login.service` |

**The start at login is waited for.** On Fedora and openSUSE, systemd's own file triggers run
right after `%posttrans` in every transaction that installs or removes a user unit, `k1drived`'s
included, and re-execute each running user manager (`systemctl reload "user@*.service"`;
`user@.service` re-executes on a reload). A call to a user manager fails while it re-executes. The
start at login makes such a call to queue the daemon's start: were it not waited for, that call
could come in that moment, and the daemon and the move would wait for the next login (#408). The
wait ends once the daemon's start is queued, which outlives the re-execution, not when the move or
the daemon is done, so the transaction never waits for the wallet. On Debian and Ubuntu only an
upgrade of systemd or glibc re-executes the user managers; one in the same run may still make a
call of the scripts fail, which the user's next login makes good.

Removing `k1drive` or `k1drive-kde` leaves the daemon running. The release checks the upgrade from
the release before, the newest other version in the site under either name, for each package
manager, while a user's daemon runs; it is never skipped, and fails when the site holds none
(`scripts/check-packages.sh --upgrade`). From KOneDrive's 0.3.x it is the move of §8.

**An upgrade** takes the folder away while the daemon restarts (F296). Until the new daemon has
mounted it again, the folder shows only what is on disk and takes no change, and a program that
held a file of it open gets an error. A running window restarts itself as the new program
([desktop.md](desktop.md) §4). The package manager cannot warn first, so the user guide says to
close such programs before upgrading.

**A removal** leaves each user's settings, stores, refresh tokens and folders. Each folder is left
read-only, showing its downloaded files, and `k1drivectl`, which could give the write bits back,
is gone. So the user guide says to disconnect every account first; the package cannot refuse
(R3). The repository's configuration goes with `k1drived` (§6).

## 5. The developer install and the packages

`scripts/dev-install.sh` installs for the user alone, and each of its files takes precedence over
the package's:

| Developer install | Takes precedence over |
|---|---|
| `~/.config/systemd/user/k1drived.service`, `~/.local/share/systemd/user/k1drived-login.service` | `/usr/lib/systemd/user/…` |
| `~/.local/share/dbus-1/services/io.github.kartas39.K1Drive.Daemon.service` | `/usr/share/dbus-1/services/…` |
| `~/.local/bin/k1drive*`, ahead on the usual `PATH` | `/usr/bin/k1drive*` |
| `~/.local/share/applications/io.github.kartas39.K1Drive.desktop` | the package's in `/usr/share` |
| `~/.config/autostart/io.github.kartas39.K1Drive.desktop` | `/etc/xdg/autostart/…` |
| `~/.local/share/icons/hicolor/*/apps/io.github.kartas39.K1Drive.svg` | the package's in `/usr/share/icons` |
| Dolphin plugins installed by hand, with `QT_PLUGIN_PATH` | the `k1drive-kde` plugins |

It enables the daemon's start at login for the user, and writes the window's start at login with
its program, turned off (`Hidden=true`) where the window, or GNOME's
`X-GNOME-Autostart-enabled=false`, had turned it off. So the two must not be used together. `scripts/dev-uninstall.sh` removes the developer install and
keeps the settings, the stores, the refresh tokens and the folders, so the packaged daemon starts
where the other stopped
([developing.md](../developing.md#switching-from-the-developer-install-to-the-packages)).

## 6. The package repository

One site on GitHub Pages, at the address in `packaging/repository/address`,
`https://packages.k1drive.app`, holds two repositories: an rpm-md one for Fedora and
openSUSE, and an apt one for Debian and Ubuntu, each with both architectures. `k1drived` brings
the repository's configuration, so a person installs the packages once, from the release page, as
[the user guide](../user-guide.md#install) says, and the system's updates bring every release
after that.

The address is K1Drive's own domain: the Pages site's custom domain, a `CNAME` to
`kartas39.github.io` at the domain's DNS, with HTTPS enforced, and
`https://kartas39.github.io/k1drive` redirects there. So a rename of the repository does not
move the site, and a move of the files to another host is one DNS record: the address the packages
bring stays as it is.

| Path | What it is |
|---|---|
| `index.html` | What K1Drive is, with links to the repository on GitHub, the user guide's Install and the latest release; the key's fingerprint; static, with no script. GitHub's About links to it |
| `latest.json` | The site's release, `{"tag_name": "vX.Y.Z", "html_url": "<its release page>"}`, as GitHub names a release's: where `k1drived` asks for a new version ([accounts.md](accounts.md) §13) |
| `k1drive.asc` | The public key |
| `rpm/*.rpm`, `rpm/repodata/` | The RPMs, and createrepo_c's metadata with `repomd.xml.asc` |
| `deb/pool/main/`, `deb/dists/stable/` | The `.deb` files; `Release`, `InRelease`, `Release.gpg` and the `Packages` of `main` for `amd64` and `arm64` |

The site holds no file to add the repository by hand.

**The configuration `k1drived` brings** (`scripts/install-package-files.sh`), made at build time
from `packaging/repository/address` and `packaging/repository/k1drive.asc`:

| Format | Files |
|---|---|
| RPM, on Fedora and openSUSE alike, each package manager reading its own directory | `/etc/yum.repos.d/k1drive.repo` for dnf, with `skip_if_unavailable=1` and `metadata_expire=6h`; `/etc/zypp/repos.d/k1drive.repo` for zypper, `autorefresh=1`; both with `gpgcheck`, `pkg_gpgcheck`, `repo_gpgcheck` and `gpgkey=file:///usr/share/k1drive/k1drive.asc`. The package owns the directories it puts them in |
| `.deb` | `/etc/apt/sources.list.d/k1drive.sources`, deb822, with the key inside its `Signed-By` |

- **A person's change survives an upgrade.** The RPM's files are `%config(noreplace)`: a person's
  `enabled=0` stays, and a changed file of ours arrives beside it as `.rpmnew`. The `.deb`'s is a
  conffile (`build-deb.sh` lists every file under `/etc`): dpkg keeps the person's change, and asks
  only when ours changed too. So a later change of address reaches everyone who did not touch the
  file.
- **The site down never breaks a system's updates.** dnf skips it with a warning, and apt warns and
  goes on. zypper has no such setting: it reports the repository, and asks in a terminal, as for
  any repository; `zypper -n` goes on with the others.
- **Turned off** with `enabled=0` (dnf, zypper) or `Enabled: no` (apt) in the file, which
  survives upgrades.
- **The removal** takes the files with `k1drived`; a file the person changed stays as `.rpmsave`,
  which no package manager reads. `apt remove` keeps the source, which still works, and
  `apt purge` removes it. rpm's keyring keeps the key it imported.
- **The first install** is from the release page. dnf installs local files without asking for a
  key, and asks to import `/usr/share/k1drive/k1drive.asc` at the first update from the repository,
  showing its fingerprint. openSUSE takes the key from the site (`rpm --import`) first. apt asks
  nothing: the key comes in the package, which the person chose to install.

**Made by the release, of its own packages**: nothing is built twice. The release's `repository`
job runs `scripts/build-package-repository.sh` on this run's packages and on those of the two
releases before it, from 0.3.0 on, which it downloads from their release pages: about 260 MB of
the 1 GB a Pages site may hold, and a version or two to go back to. It writes `latest.json` of
this run's version; the release page it names is published before the site is deployed, and a
dry run's, which names a version with no page, is never deployed. The site is built anew each
time and deployed from an artifact (`actions/deploy-pages`), so no branch keeps the packages'
history.

**One suite for every release.** The `.deb` files serve Debian 12 and 13 and both Ubuntu releases
alike, so apt has one suite, `stable`, with one component, `main`. On Debian 12 `k1drive-kde` is
in the index but cannot be installed, since KDE Frameworks 6 are not there; nothing pulls it in. The
RPMs serve Fedora and openSUSE alike (§2), so one rpm-md repository holds both architectures, and
each machine takes its own.

**Signed with a key made for K1Drive's packages alone**: RSA 4096, for signing only, with no
expiry. An expiry would make every user import the key again, which no package manager does by
itself; a key that leaks is revoked instead. Where the key is kept:
[releasing.md](../releasing.md#the-signing-key).

- Every RPM carries a signature (`rpmsign`), and the RPMs on the release page are the same files.
- `repomd.xml` has a detached signature, `repomd.xml.asc`. The package's `k1drive.repo` makes dnf
  and zypper check it and every package.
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

**Checked before it is published.** A release stops before anything is built when
`packaging/repository/address` is not where GitHub Pages serves the site, as the Pages API's
`html_url` names it (the custom domain, or `https://<owner>.github.io/<repository>` without one),
or when GitHub gives no answer; and before the site is built when the signing key is not the one
the packages bring. A dry run says the first as a warning, and signs with a key of its own. The
release then installs each architecture's packages in a clean container of every release
(`scripts/check-packages.sh`): `k1drived` from its file, as from the release page, and the others
from the site, served over HTTP there, with the package's configuration pointed at it, so the
package manager checks every signature with the key the package brought. A dry run builds and
checks the same site, signed with a key made for the run alone, which takes the place of the
packages' key there: the release key is read only by a tag's run.

## 7. The AppImage

For the distributions the packages do not serve: Arch Linux and those built on it, the immutable
ones (Fedora Silverblue and Kinoite, Bazzite, SteamOS), and others with glibc 2.36 or newer. A
release has `K1Drive-x86_64.AppImage` and `K1Drive-aarch64.AppImage`. The AppImage is an
installer: it puts K1Drive under `~/.local` for the user who runs it, and no program runs from
it. The programs know nothing of it.

**What it holds** (`scripts/build-appimage.sh`): the release's programs and plugins, the same files
as in the packages (§2), with nothing built again; the session's files of `packaging/` as they are,
which name `~/.local/bin`; `packaging/appimage/AppRun`; the license; and K1Drive's icon, which
also shows the AppImage file. It holds nothing of the move from KOneDrive (§8). appimagetool and
the runtime are pinned by release and SHA-256: appimagetool would otherwise download the runtime of
the "continuous" release.

**`AppRun`, at each run:**

1. It takes `$XDG_RUNTIME_DIR/k1drive-appimage.lock` (`flock`), so that two runs at once take
   turns: the second finds the version installed, and only starts the window. It refuses when the
   packages are installed, whose files its own would take precedence over (§5). It looks for
   `/usr/bin/k1drived`, of the package `k1drived`, which the others need, and the refusal names
   that package, whose removal takes the others with it.
2. When the installed `k1drived --version` differs from its own, version or commit, or a file
   of the session is missing, as an `--uninstall` that could not remove the programs leaves it, or
   where Dolphin is a plugin, as a repair that failed may leave it, it installs the files of the
   developer install (§5): the launcher entry and the window's start at login with an absolute
   `Exec=`, quoted and escaped as the Desktop Entry specification says, the start at login kept
   off (`Hidden=true`) where it was turned off, by the window or by GNOME's own key; the icon
   under `~/.local/share/icons`;
   and the daemon's start at login, enabled for the user (`systemctl --user enable
   k1drived-login.service`) unless the user masked it (§3). `install(1)` writes a new inode, so a
   program that runs is not hurt. Where `dolphin` is, the plugins go to
   `~/.local/lib64/plugins/kf6/`, and `~/.config/plasma-workspace/env/k1drive-dolphin.sh`, which
   Plasma runs at login, adds that folder to `QT_PLUGIN_PATH`. `k1drived` goes last, so an install
   cut short is done again at the next run. The same version, installed whole, installs nothing: a
   run then only opens the window, and does not take the folder away.
3. At every run, `systemctl --user daemon-reload` and the session bus's `ReloadConfig`: both are
   cheap and change nothing that is current, and a reload an earlier run could not do is done.
   Then, when the running daemon's program (`/proc/<MainPID>/exe`) is not the installed
   `k1drived`, as after an install, this run's or one whose restart failed,
   `systemctl --user try-restart k1drived.service`; not after an install that failed, whose
   `k1drived` may not start.
4. It releases the lock, and starts `~/.local/bin/k1drive` without the files it holds open, and
   in a session of its own.
   The runtime keeps the AppImage mounted while a process holds one of them, and a terminal closed
   after the run leaves the window running.

What goes wrong is told as a desktop notification as well (`org.freedesktop.Notifications`): an
AppImage started from a file manager has no terminal. The window still starts, and says that the
service is not running. A glibc older than the programs' is told before anything is installed.

**An upgrade** is a newer AppImage, run the same way. `try-restart` brings up the new daemon, which
migrates its store, and a running window restarts itself as the new program
([desktop.md](desktop.md) §4). The folder is away while the daemon restarts (F296), as with a
package. The settings, the stores and the refresh tokens are not in the AppImage, so an upgrade
keeps them, and so does a move between the AppImage and the packages. To the packages: they are
installed, and then `--uninstall` removes the AppImage's files, its start at login among them, and
the packages' daemon takes the accounts over, and their entry starts the window. From the packages:
they are removed without a Disconnect, `k1drived` included, and the AppImage's install restarts
the daemon, which still runs the removed program.

**`--uninstall`** removes what `AppRun` installs, disables the daemon's start at login, and keeps
what a package's removal keeps (§4).
Unlike a package, it refuses while an account is connected, whose folder would stay read-only (R3).
It asks the daemon (`k1drivectl account list`), which reads `config.toml` as it does at its
start, and refuses too when the daemon does not answer or cannot read the file. It does not ask
where the packages are, whose daemon takes the accounts over, nor once an earlier `--uninstall` got
past the daemon's stop: the activation file is gone then. The bus forgets the activation file
first, so that no call starts the daemon again; the daemon is then stopped. While the bus name still has an owner, the activation file
comes back and nothing else is removed. `k1drived` goes first of the other files, and a run
installs again when a file is missing. A file it cannot remove, the activation file included, is
told, and the exit status is 1.

**Checked by the release**, where nothing was built (`scripts/check-appimage.sh`): in a clean
container of Debian 12 (the oldest glibc, without Dolphin), of Debian 13 (the oldest KDE Frameworks,
with Dolphin) and of Arch Linux (x86_64), it runs with `--appimage-extract-and-run`. Over the
packages it refuses, and names `k1drived`. It installs, also into a home whose path the `Exec=` line
has to quote, and after a run that holds the lock; the programs start; a second run installs nothing
and reloads the session's files; a daemon that runs a replaced program is restarted, but not after a
failed install; `--uninstall` refuses with an account, with a daemon that does not answer or does
not stop, and says what it could not remove; with the packages there it removes all the same; a run
after an `--uninstall` that left the programs installs the rest again, and one after a lost plugin
the plugin; the window's start at login, turned off, stays off when a run writes it again, and the
daemon's, masked, stays masked; and `--uninstall` leaves no file of the program and disables the
daemon's start at login. The job's container has no systemd user manager: a `systemctl` of the
check stands for it, and runs and stops the installed `k1drived` as the unit does. The user
manager itself and the AppImage's own FUSE mount are not checked there.

**What the host needs:** `fuse3`, whose `fusermount3` is setuid and cannot be in the AppImage, and
which the AppImage's runtime needs too; a systemd user session; a Secret Service, or the daemon's
secrets in files ([accounts.md](accounts.md) §9); glibc 2.36 or newer; for the plugins, Plasma with
Qt 6.8 and KDE Frameworks 6.13 or newer. The desktop portal is optional: without it, the window
takes a typed path. Not served: glibc below 2.36 (Ubuntu 22.04, Mint 21, RHEL 9), hosts without
systemd, and NixOS.

## 8. The move from KOneDrive

K1Drive was KOneDrive up to 0.3.x (#400). Its packages replace KOneDrive's, and a script moves
what KOneDrive left for each user to K1Drive's names before K1Drive's daemon starts. The programs
know only the new names: no code of theirs moves anything.

### 8.1 The parts

All in `k1drived`, and none in the AppImage, whose installs of KOneDrive were builds of `main`
only:

| File | What it is |
|---|---|
| `/usr/lib/k1drive/move-from-konedrive` | The script, POSIX `sh` (§8.4) |
| `k1drive-move-from-konedrive.service` | One-shot, runs the script as the user, only while there is something to move (§8.7); `RemainAfterExit=yes`, so it runs once in each life of the user's manager, and a run that failed runs again at the daemon's next start; `TimeoutStartSec=infinity`, since it may wait for the wallet (§8.6) |
| `k1drived.service.d/move-from-konedrive.conf` | `Requires=` and `After=` the move: every way the daemon starts (§3) moves first |
| `k1drived-login.service.d/move-from-konedrive.conf` | `ConditionPathExists=\|%E/konedrive/config.toml`: KOneDrive's settings, not moved yet, start the daemon at login too |

`k1drived.service` and `k1drived-login.service` themselves have no part of the move, so it goes
out with nothing else changed (§8.10).

### 8.2 The packages

**RPM.** `k1drived` obsoletes `konedrived` < 0.4.0 and `konedrive` < 0.3.99, which held the
daemon in 0.3.1; `k1drive` obsoletes `konedrive` < 0.4.0, and `k1drive-kde` `konedrive-kde` < 0.4.0.
dnf and zypper run `k1drived`'s `%post`, then the old packages' removal scripts, which stop
KOneDrive's daemon in every running user manager, taking its folders off cleanly, and disable its
unit; then `k1drived`'s `%posttrans` (§4).

**`.deb`.** `k1drived` has `Conflicts:` and `Replaces:` on `konedrived` and on `konedrive` (<<
0.3.99), `k1drive` on `konedrive`, and `k1drive-kde` on `konedrive-kde`. apt removes KOneDrive's
packages first, whose `prerm` stops and disables the old daemon for every user, then configures
`k1drived` (§4).

After either, the scripts start the daemon in each running user manager where the user has
settings, the old ones included, and the move runs first. Left after the transaction: no file of an
old package, no old enablement for every user; the links that enabled KOneDrive's daemon for a
user whose manager did not run, which the script removes; and the repository files the user guide
had people add by hand, under KOneDrive's names, until the person runs the 0.4.0 release notes'
commands.

### 8.3 What the script needs

`k1drived`'s dependencies, by file path on RPM, which one RPM resolves on Fedora and openSUSE
alike: `secret-tool` (libsecret, on a server with GLib), `busctl` and `systemctl` (systemd),
`getfattr` and `setfattr` (attr), `pkill` (procps), `xargs` (findutils), and `fusermount3`
(fuse3, a dependency already).

### 8.4 The steps

Each step reads what is there, takes it as one of the cases of the old name, the new, both or
neither, and can run again after a cut:

1. **No daemon of KOneDrive's.** It stops `konedrived.service`, for a unit an old install left.
   If a `konedrived` of the user still runs, one started by hand, the move fails and says why: the
   daemon does not start.
2. **KOneDrive's window is ended** (`pkill -x konedrive`), before its settings move, so that it
   writes nothing after them. The window comes back at the next login, or when K1Drive is opened.
3. **The two directories,** `$XDG_CONFIG_HOME/konedrive` and `$XDG_STATE_HOME/konedrive`, each
   take the name `k1drive` by one rename within its parent, never a copy. `config.toml` and its
   lock move with the first; the stores, `account.json`, `folder.toml`, the secrets kept in files
   and the proxy's passwords with the second. Where both names are there, which only a downgrade
   or a copy by hand makes, neither is touched, and a warning names the old one. Before its
   rename, the configuration gets the mark of a move begun, `move-from-konedrive`, which moves
   with it (§8.7).
4. **`konedriverc`** becomes `k1driverc`; where both are there, the old one goes.
5. **Start at login** keeps the person's choice (§8.5).
6. **Places.** In `$XDG_DATA_HOME/user-places.xbel` the tag `konedrive-account` becomes
   `k1drive-account`, written to a temporary file renamed over the old one. GTK's bookmarks carry
   no name.
7. **KOneDrive's unit enabled by hand:** its links under `$XDG_CONFIG_HOME/systemd/user/*.wants/`
   go. Its unit is gone, and the start at login of §3 starts the daemon instead.
8. **Each folder's marks** (`user.konedrive.*`, [mount.md](mount.md) §3.5) take the new names,
   `user.k1drive.*`, with their values. The folders are the `path` of each
   `accounts/<id>/folder.toml` in the state directory. A mount of KOneDrive's left over a folder, a
   dead daemon's since step 1 allows no live one, answers nothing: it is taken off first
   (`fusermount3 -u -z`). A folder is done once its root carries no `user.konedrive.root`. For one
   not done: the owner's write bits are given to every entry, since without a mount over the
   folder each is read-only and even the owner writes no attribute without them; over the folder's
   own file system, following no link, `getfattr` dumps the old marks, `sed` renames them and
   `setfattr --restore` writes them; the old ones are removed, the root's `root` last; a mark of
   the old names left fails the move; and the write bits are taken again. In a Fedora 44
   container, 100 000 files in 1000 directories took 11.3 s, once.
9. **The secrets** in the Secret Service, last, since they may wait (§8.6); then the mark of the
   move goes.

What it writes goes to its unit's journal. A line that says why the move stopped begins with `<3>`,
a warning with `<4>` (journald's `SyslogLevelPrefix=`), so that `journalctl --user -u
k1drive-move-from-konedrive -p err` says why the daemon did not start.

### 8.5 Start at login

The person's choice is read from KOneDrive's own entry,
`$XDG_CONFIG_HOME/autostart/org.konedrive.KOneDrive.desktop`, and from `StartAtLogin` in
`k1driverc`, which KOneDrive's window kept:

| Found | The choice |
|---|---|
| the old entry with `Hidden=true` or `X-GNOME-Autostart-enabled=false` | off |
| no old entry, and `StartAtLogin`: the window kept a choice, and its entry is gone | off |
| the old entry without either key | on |
| neither: the window never ran | on |

Off writes K1Drive's user entry with `Hidden=true`, over the system's (§3); on writes nothing.
Then the key goes, and last the old entry, so a run cut off reads the same choice again.

### 8.6 The secrets, and a wallet not open yet

The daemon reads its secrets from the default collection, by the attributes it names, and an
account with no item under the new names is signed out at the daemon's start. So a sign-in not
moved before the daemon starts is lost, and the daemon must not start while one waits. The step
runs only in a move begun, with the mark of step 3; the mark goes once no secret is left for a
later run, so that no start after the move asks anything of the wallet.

**What is expected there** is read from files: the store in `config.toml` is the Secret Service
(`secret_store` absent or `secret-service`), and an account has `accounts/<id>/account.json`, which
the daemon keeps only while its token is in the store, or the manual proxy has a user.

**The items** are this configuration's, named, never searched for: each account's token
(`kind=account-refresh-token`) and its app registration's secret (`kind=account-client-secret`),
`account=<id>`; the manual proxy's password (`kind=proxy-password`, `proxy`, `user`). Each, found
in the default collection under `application=konedrive`:

1. its label is read, and `KOneDrive` at its start becomes `K1Drive`;
2. `secret-tool lookup` pipes the secret into `secret-tool store` under `application=k1drive`, the
   other attributes the same: byte for byte, never through an argument, a variable or a file;
3. the old item is deleted.

An item found also under `application=k1drive`, stored by a run before whose deletion was cut or
failed, or by K1Drive since, is never replaced by the old one: only the old item is deleted.

**A wallet that is not there or not open:**

- No Secret Service (neither an owner of `org.freedesktop.secrets` nor an activatable one): with
  nothing expected the step is done; with something expected the script waits for the name, with no
  bound, checking every 2 s. On Plasma the wallet comes with the session.
- The collection locked: with something expected the script waits up to 60 s, with no prompt, for
  the login to open it; then the first lookup shows the wallet's own prompt, as the daemon's first
  token refresh did. With nothing expected, the items stay for a later run, with a warning.
- A search for the items that fails, a lookup that fails, the prompt dismissed or no display: for
  an expected item the move fails and the daemon does not start; its next start tries again. An
  item not expected stays, with a warning, and so does the mark.

### 8.7 Cut off, and run again

The move's unit runs only while there is something to move: `ConditionPathExists=|` on
KOneDrive's configuration directory (`%E/konedrive`), its window's settings (`%E/konedriverc`),
its entry of start at login (`%E/autostart/org.konedrive.KOneDrive.desktop`), and the mark of a
move begun, `%E/k1drive/move-from-konedrive`. Step 3 writes the mark into the old configuration
directory before renaming it, so a cut after the rename still finds it; the end of step 9 removes
it. Any other start of the daemon runs nothing: no script, no wait for the wallet. A folder whose
file system is not there during the move keeps its old marks, and the daemon refuses it until
`/usr/lib/k1drive/move-from-konedrive` is run by hand.

| Cut off during | The next run |
|---|---|
| the package transaction | the package manager's own; each command of the scripts does nothing when done |
| a directory's rename | finds one of the two names |
| start at login | finds the key or the old entry, and the same choice |
| Places | finds the old file whole, or the new one |
| a folder's marks | finds the root's old `root` mark, and walks the folder again |
| a secret's store and deletion | finds both items: stores the same again, deletes the old |
| the script, anywhere | the move unit failed, and the old configuration or the mark is there: the daemon's next start runs it again |

### 8.8 What a person sees

- **An upgrade while logged in:** the folders go down while KOneDrive's daemon stops, and come up
  with K1Drive's; KOneDrive's window is ended, and K1Drive's comes at the next login or when it is
  opened; a running Dolphin keeps the old plugins until it starts again, which the release notes
  say.
- **An update at boot:** at the next login the daemon starts from the old `config.toml`, the move
  first; then the folders come up, and the window starts from the system entry. KOneDrive's own
  entry names a program that is gone, so the desktop skips it, and the move removes it.
- **A locked wallet:** the same prompt as before, once.
- **Nothing asks to sign in again.**

### 8.9 The checks

- **The script's tests,** `tests/move-from-konedrive/run.sh`: a test for each case of each step,
  each on a home of its own, with GNOME Keyring on a session bus of the tests' own; the programs
  that would reach out of the home are stand-ins. `wallet_relay.py` there, which the upgrade
  check below uses too, keeps GNOME Keyring from losing a caller's first call, a bug of its own.
  `tests.yml` runs them on the runner, whose `/bin/sh` is dash.
- **`scripts/check-packages.sh --upgrade`,** in the release for apt, dnf and zypper (§4):
  KOneDrive 0.3.x from its release page, a user whose home is as KOneDrive leaves it, with its
  daemon running, the 0.4.0 release notes' commands, and then nothing of KOneDrive's names left in
  the system or the home, and the daemon running with the account signed in.

### 8.10 How long it stays

"After a couple of releases" these go together: the script and its tests, its unit and the two
drop-ins, the dependencies only the script needs (`secret-tool`, `busctl`, `attr`, `procps`,
`findutils`), the packages' `Obsoletes`, `Conflicts` and `Replaces`, and
`scripts/check-packages.sh`'s upgrade from KOneDrive.
