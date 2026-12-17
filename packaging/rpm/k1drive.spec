# K1Drive's RPMs: three binary packages from one source.
#   k1drived     the daemon and the command line, for any machine, a desktop or none
#   k1drive      the window and the tray
#   k1drive-kde  the Dolphin plugins, for KDE Plasma
# Made by scripts/build-rpm.sh from the committed tree, in one of two ways:
#   - from source, offline from vendored crates: a local build on Fedora;
#   - `--with prebuilt` (build-rpm.sh --prebuilt): from the programs and plugins built once for
#     every distribution on Debian (scripts/build-deb.sh). The release's RPMs are made so, and are
#     the same for Fedora and openSUSE.
# What goes where, and why: docs/design/packaging.md.

# Installed with a glob over the output directory (docs/developing.md, "Building
# the RPM packages"): debuginfo and debugsource packages would match that glob
# too, and the debugsource one would carry every vendored crate.
%global debug_package %{nil}

# `rpmbuild --with dev_tools` (scripts/build-rpm.sh --dev-tools): a local
# development package whose daemon serves the token export.
# A release is never built with it.
%bcond dev_tools 0

# `rpmbuild --with prebuilt` (scripts/build-rpm.sh --prebuilt): the programs and plugins come
# from Source3 instead of being built here.
%bcond prebuilt 0

# The commit the window, the daemon and k1drivectl show beside the version,
# which is Cargo.toml's. A placeholder: scripts/build-rpm.sh writes it.
%global commit unknown

# Qt's plugin directory on Fedora and openSUSE alike (Fedora's %%{_qt6_plugindir}).
%global qt6_plugins %{_libdir}/qt6/plugins

Name:           k1drive
# Placeholders: scripts/build-rpm.sh writes the build's version here (from
# Cargo.toml, the only place it is kept) and its release, 1 for a release and 0
# for any other build, and a changelog entry for it (docs/releasing.md).
Version:        0.0.0
Release:        1%{?dist}
Summary:        OneDrive and Google Drive client with files on demand: the window and the tray

# Only the project's own license. The binaries also link the vendored crates,
# each under its own license (MIT, Apache-2.0 and others). A public build
# would have to name those licenses here and declare the crates with
# bundled(crate(...)); the repository for such a build is issue #13.
License:        GPL-3.0-or-later
URL:            https://github.com/kartas39/k1drive
Source0:        %{name}-%{version}.tar.gz
%if %{with prebuilt}
# The programs (bin/) and the plugins (plugins/, under Qt's plugin directory) that
# scripts/build-deb.sh built.
Source3:        %{name}-%{version}-prebuilt.tar.gz
%else
# The crates of Cargo.lock (cargo vendor), and the .cargo/config.toml that
# points cargo at them.
Source1:        %{name}-%{version}-vendor.tar.gz
# Skia's prebuilt library, which the window draws with: the archive
# skia-bindings' build script would download, fetched beside the crates.
Source2:        %{name}-%{version}-skia.tar.gz
%endif

# The architectures the packages are built for, the Debian ones too (amd64, arm64).
ExclusiveArch:  x86_64 aarch64

# The least KDE Frameworks: KF_MIN_VERSION of dolphin/CMakeLists.txt.
%global kf6_min 6.13

%if %{without prebuilt}
BuildRequires:  cargo
BuildRequires:  rust
BuildRequires:  gcc
BuildRequires:  gcc-c++
BuildRequires:  make
BuildRequires:  cmake
BuildRequires:  extra-cmake-modules >= %{kf6_min}
BuildRequires:  kf6-rpm-macros
BuildRequires:  qt6-qtbase-devel
BuildRequires:  kf6-ki18n-devel >= %{kf6_min}
BuildRequires:  kf6-kcoreaddons-devel >= %{kf6_min}
BuildRequires:  kf6-kio-devel >= %{kf6_min}
# What the window links: Skia's fonts. Wayland, X11 and xkbcommon are loaded
# with dlopen when it runs, so the build needs none of them.
BuildRequires:  fontconfig-devel
BuildRequires:  freetype-devel
%endif
BuildRequires:  desktop-file-utils
BuildRequires:  systemd-rpm-macros

# Every Requires: below that is not one of ours names a library or a package that Fedora and
# openSUSE both have, since the release's RPMs serve both (docs/design/packaging.md).
# The window is a client of the daemon's own build: the D-Bus interfaces carry
# no version (docs/design/desktop.md §2). Nothing of KDE or Qt: that is all
# k1drive-kde's.
Requires:       k1drived%{?_isa} = %{version}-%{release}
# The window picks the folder through the desktop portal's file chooser, and a
# backend of it draws the dialog. Where the desktop has its own (Plasma's -kde,
# -kde6 on openSUSE; GNOME's -gnome) no other comes; elsewhere the GTK one,
# which brings no Qt and nothing of GNOME. The solver picks among the "or" by
# what is suggested: without the Suggests it takes -gnome on a bare openSUSE.
Requires:       xdg-desktop-portal
Requires:       (xdg-desktop-portal-gtk or xdg-desktop-portal-kde or xdg-desktop-portal-kde6 or xdg-desktop-portal-gnome)
Suggests:       xdg-desktop-portal-gtk
# What the window loads with dlopen, which no library dependency names: it
# stops at its start without them (docs/design/packaging.md).
Requires:       libxkbcommon.so.0()(64bit)
Requires:       libxkbcommon-x11.so.0()(64bit)
Requires:       libwayland-client.so.0()(64bit)
Requires:       libX11.so.6()(64bit)
Requires:       libX11-xcb.so.1()(64bit)
Requires:       libXcursor.so.1()(64bit)
Requires:       libXi.so.6()(64bit)
# Without EGL the window is drawn by the processor instead of the graphics card.
Recommends:     libEGL.so.1()(64bit)
# The icon's directories.
Requires:       hicolor-icon-theme
# KOneDrive's window, which this package replaces (docs/design/packaging.md §8).
Obsoletes:      konedrive < 0.4.0

%description
K1Drive shows your OneDrive or Google Drive as a folder of files at their
real sizes; a file takes no space until something reads it, and reading it
downloads it. This package is its window, with its tray icon and
notifications, where OneDrive and Google Drive accounts are added and each
one's folder, space, transfers and history are shown. The daemon and the
k1drivectl command line are k1drived, and the Dolphin plugins for KDE
Plasma are k1drive-kde. Each account is added read-only or for two-way
sync, as you choose, and can be switched later.

%package -n     k1drived
Summary:        OneDrive and Google Drive client with files on demand: daemon and command line
# The daemon mounts each account's folder with fusermount3.
Requires:       fuse3
# The daemon checks the server's certificate against the system's roots.
Requires:       ca-certificates
# The user unit is Type=dbus, on the user's session bus, which a minimal system may lack:
# Fedora's systemd does not require one. Fedora's dbus brings dbus-broker; openSUSE has no
# dbus, and its daemons provide dbus-service.
Requires:       (dbus or dbus-service)
# The scripts that start the daemon in each user manager.
Requires:       /usr/bin/systemctl
# What the move from KOneDrive runs (docs/design/packaging.md §8), which goes with it: the
# wallet's secret-tool and busctl, the folders' marks, and the old programs ended.
Requires:       /usr/bin/secret-tool
Requires:       /usr/bin/busctl
Requires:       /usr/bin/getfattr
Requires:       /usr/bin/setfattr
Requires:       /usr/bin/xargs
Requires:       /usr/bin/pkill
# KOneDrive's daemon, which this package replaces; and 0.3.1's konedrive, which held it
# (docs/design/packaging.md §8).
Obsoletes:      konedrived < 0.4.0
Obsoletes:      konedrive < 0.3.99

%description -n k1drived
K1Drive shows your OneDrive or Google Drive as a folder of files at their
real sizes; a file takes no space until something reads it, and reading it
downloads it. This package is its daemon, which runs as your user and serves
the folder as a FUSE mount, and the k1drivectl command line, which does all
the window does. It needs no desktop: a server, or a machine reached over
SSH, takes it alone. The window is k1drive, and the Dolphin plugins for KDE
Plasma are k1drive-kde.

%package        kde
Summary:        K1Drive for KDE Plasma: the Dolphin plugins
# The plugins speak the D-Bus interfaces of the daemon's own build, which
# carry no version (docs/design/desktop.md §2). They open no window.
Requires:       k1drived%{?_isa} = %{version}-%{release}
Requires:       dolphin
# The emblems are SVG: Qt's SVG library, whose package holds its icon engine
# on Fedora and openSUSE.
Requires:       libQt6Svg.so.6()(64bit)
# Installed with the daemon where Dolphin is, from a repository.
Supplements:    (k1drived and dolphin)
# KOneDrive's plugins, which this package replaces (docs/design/packaging.md §8).
Obsoletes:      konedrive-kde < 0.4.0

%description    kde
Two Dolphin plugins for the K1Drive folder: an emblem on each file that
shows whether it is online-only, downloading, downloaded or kept on this
device, or has a change waiting to be uploaded, and "Always Keep on This
Device", "Free Up Space" and "Open in OneDrive" or "Open in Google Drive" in
its context menu. Neither plugin opens a file in the folder.

# Where Cargo writes: the build directory, unless the build names another directory
# (scripts/build-rpm.sh does for a local build, to keep the compiled crates between builds).
%{!?cargo_target: %global cargo_target target}

%prep
%if %{with prebuilt}
%autosetup -a 3
%else
%autosetup -a 1
%endif

%build
%if %{without prebuilt}
# The Rust workspace, offline. The vendored .cargo/config.toml replaces
# crates.io with crates-io/. Cargo's home and output stay in the build directory.
# RUSTFLAGS come from Fedora's build flags. fault-injection is the tests'
# alone and never packaged; dev-tools (the token export)
# only with `--with dev_tools`, a local development package.
export CARGO_HOME="$PWD/.cargo-home"
export CARGO_TARGET_DIR="%{cargo_target}"
# The commit the binaries show; the tree has no .git to ask.
export K1DRIVE_COMMIT="%{commit}"
# The feature is named plainly: both packages have it. `k1drived/dev-tools` would be
# read as a feature of k1drived's dependency on itself, which only its tests have.
cargo build --release --offline --locked \
    -p k1drived -p k1drivectl \
    %{?with_dev_tools:--features dev-tools}

# The window, offline too: skia-bindings takes Skia from Source2 instead of
# downloading it.
SKIA_BINARIES_URL="file://%{SOURCE2}" \
cargo build --release --offline --locked -p k1drive-window

# The Dolphin plugins, with Fedora's KF6 settings: installed under /usr, tests off.
pushd dolphin
%cmake_kf6 -DBUILD_TESTING=OFF
%cmake_build
popd
%endif

%install
%if %{with prebuilt}
install -Dpm 0755 -t %{buildroot}%{_bindir} \
    prebuilt/bin/k1drived prebuilt/bin/k1drivectl prebuilt/bin/k1drive
install -Dpm 0755 prebuilt/plugins/kf6/overlayicon/k1driveoverlay.so \
    %{buildroot}%{qt6_plugins}/kf6/overlayicon/k1driveoverlay.so
install -Dpm 0755 prebuilt/plugins/kf6/kfileitemaction/k1driveactions.so \
    %{buildroot}%{qt6_plugins}/kf6/kfileitemaction/k1driveactions.so
%else
install -Dpm 0755 %{cargo_target}/release/k1drived %{buildroot}%{_bindir}/k1drived
install -Dpm 0755 %{cargo_target}/release/k1drivectl %{buildroot}%{_bindir}/k1drivectl
install -Dpm 0755 %{cargo_target}/release/k1drive %{buildroot}%{_bindir}/k1drive

pushd dolphin
%cmake_install
popd
%endif

# The units, the D-Bus activation file, the launcher entry, the window's start at login and the
# icon, with the programs at %{_bindir}; the move from KOneDrive and the repository's
# configuration.
sh scripts/install-session-files.sh %{buildroot}
sh scripts/install-package-files.sh %{buildroot} rpm

%check
desktop-file-validate %{buildroot}%{_datadir}/applications/io.github.kartas39.K1Drive.desktop
desktop-file-validate %{buildroot}%{_sysconfdir}/xdg/autostart/io.github.kartas39.K1Drive.desktop
# A released daemon hands out no access token: only a development build
# (dev-tools) serves io.github.kartas39.K1Drive.TokenExport.
%if %{without dev_tools}
if grep -aq io.github.kartas39.K1Drive.TokenExport %{buildroot}%{_bindir}/k1drived; then
    echo "k1drived was built with the dev-tools feature" >&2
    exit 1
fi
%else
if ! grep -aq io.github.kartas39.K1Drive.TokenExport %{buildroot}%{_bindir}/k1drived; then
    echo "k1drived was built without the dev-tools feature" >&2
    exit 1
fi
%endif

# The units' scripts are the package's that holds them (docs/design/packaging.md §4). The work in
# each running user manager is packaging/systemd/user-managers.sh, which scripts/build-rpm.sh puts
# in place of each line #@USER_MANAGERS@, as scripts/build-deb.sh does in the .deb's scripts.
%post -n k1drived
# The first install, the move from KOneDrive's packages included: the start at login, for every
# user.
if [ "$1" -eq 1 ]; then
    systemctl --global enable k1drived-login.service >/dev/null 2>&1 || :
fi

%preun -n k1drived
#@USER_MANAGERS@
# Removal only: the daemon of every running user manager stops, and nothing starts it at login.
if [ "$1" -eq 0 ]; then
    stop_in_user_managers
fi

%posttrans -n k1drived
#@USER_MANAGERS@
# Once the transaction ends, KOneDrive's packages removed: in each running user manager, a daemon
# that runs goes on with the new program, and where the user has an account the daemon starts.
start_in_user_managers

# The license is the one document a package carries: the documentation is the
# repository's, on GitHub (docs/design/packaging.md).
%files
%license LICENSE
%{_bindir}/k1drive
%{_datadir}/applications/io.github.kartas39.K1Drive.desktop
%config(noreplace) %{_sysconfdir}/xdg/autostart/io.github.kartas39.K1Drive.desktop
%{_datadir}/icons/hicolor/scalable/apps/io.github.kartas39.K1Drive.svg
%{_datadir}/icons/hicolor/16x16/apps/io.github.kartas39.K1Drive.svg
%{_datadir}/icons/hicolor/22x22/apps/io.github.kartas39.K1Drive.svg
%{_datadir}/icons/hicolor/24x24/apps/io.github.kartas39.K1Drive.svg

%files -n k1drived
%license LICENSE
%{_bindir}/k1drived
%{_bindir}/k1drivectl
%{_userunitdir}/k1drived.service
%{_userunitdir}/k1drived-login.service
%{_datadir}/dbus-1/services/io.github.kartas39.K1Drive.Daemon.service
# The move from KOneDrive.
%dir %{_prefix}/lib/k1drive
%{_prefix}/lib/k1drive/move-from-konedrive
%{_userunitdir}/k1drive-move-from-konedrive.service
%dir %{_userunitdir}/k1drived.service.d
%{_userunitdir}/k1drived.service.d/move-from-konedrive.conf
%dir %{_userunitdir}/k1drived-login.service.d
%{_userunitdir}/k1drived-login.service.d/move-from-konedrive.conf
# The package repository: dnf's and zypper's files on Fedora and openSUSE alike, each package
# manager reading its own directory, which the package owns where nothing else does.
%dir %{_sysconfdir}/yum.repos.d
%config(noreplace) %{_sysconfdir}/yum.repos.d/k1drive.repo
%dir %{_sysconfdir}/zypp
%dir %{_sysconfdir}/zypp/repos.d
%config(noreplace) %{_sysconfdir}/zypp/repos.d/k1drive.repo
%dir %{_datadir}/k1drive
%{_datadir}/k1drive/k1drive.asc

%files kde
%license LICENSE
%dir %{qt6_plugins}/kf6/overlayicon
%dir %{qt6_plugins}/kf6/kfileitemaction
%{qt6_plugins}/kf6/overlayicon/k1driveoverlay.so
%{qt6_plugins}/kf6/kfileitemaction/k1driveactions.so

%changelog
* Fri Sep 25 2026 kartas <kartas39@gmail.com> - 0.1.0-1
- First package: k1drive (daemon, command line, window, root helper) and
  k1drive-kde (the Dolphin plugins), built locally from vendored crates.
