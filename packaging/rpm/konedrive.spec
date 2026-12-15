# KOneDrive's RPMs: three binary packages from one source.
#   konedrived     the daemon and the command line, for any machine, a desktop or none
#   konedrive      the window and the tray
#   konedrive-kde  the Dolphin plugins, for KDE Plasma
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

# The commit the window, the daemon and konedrivectl show beside the version,
# which is Cargo.toml's. A placeholder: scripts/build-rpm.sh writes it.
%global commit unknown

# Qt's plugin directory on Fedora and openSUSE alike (Fedora's %%{_qt6_plugindir}).
%global qt6_plugins %{_libdir}/qt6/plugins

Name:           konedrive
# Placeholders: scripts/build-rpm.sh writes the build's version here (from
# Cargo.toml, the only place it is kept) and its release, 1 for a release and 0
# for any other build, and a changelog entry for it (docs/releasing.md).
Version:        0.0.0
Release:        1%{?dist}
Summary:        OneDrive client with files on demand: the window and the tray

# Only the project's own license. The binaries also link the vendored crates,
# each under its own license (MIT, Apache-2.0 and others). A public build
# would have to name those licenses here and declare the crates with
# bundled(crate(...)); the repository for such a build is issue #13.
License:        GPL-3.0-or-later
URL:            https://github.com/kartas39/konedrive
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
# konedrive-kde's.
Requires:       konedrived%{?_isa} = %{version}-%{release}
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
# An older konedrive-kde has the window (/usr/bin/konedrive and its launcher
# entry), which is this package's now; and one before 0.2.1 requires no
# konedrive. Both are upgraded together.
Conflicts:      %{name}-kde < %{version}-%{release}

%description
KOneDrive shows your OneDrive as a folder of files at their real sizes; a file
takes no space until something reads it, and reading it downloads it. This
package is its window, with its tray icon and notifications, where OneDrive
accounts are added and each one's folder, space, transfers and history are
shown. The daemon and the konedrivectl command line are konedrived, and the
Dolphin plugins for KDE Plasma are konedrive-kde. Each OneDrive is added
read-only or for two-way sync, as you choose, and can be switched later.

%package -n     konedrived
Summary:        OneDrive client with files on demand: the daemon and the command line
# The daemon mounts each OneDrive folder with fusermount3.
Requires:       fuse3
# The daemon checks the server's certificate against the system's roots.
Requires:       ca-certificates
# The user unit is Type=dbus, on the user's session bus, which a minimal system may lack:
# Fedora's systemd does not require one. Fedora's dbus brings dbus-broker; openSUSE has no
# dbus, and its daemons provide dbus-service.
Requires:       (dbus or dbus-service)
# A konedrive before 0.3.99 holds the daemon, konedrivectl, the unit and the
# D-Bus activation file, which are this package's now: the two are upgraded
# together, as apt's Breaks has it (docs/design/packaging.md §4).
Conflicts:      %{name} < 0.3.99

%description -n konedrived
KOneDrive shows your OneDrive as a folder of files at their real sizes; a file
takes no space until something reads it, and reading it downloads it. This
package is its daemon, which runs as your user and serves the folder as a
FUSE mount, and the konedrivectl command line, which does all the window
does. It needs no desktop: a server, or a machine reached over SSH, takes it
alone. The window is konedrive, and the Dolphin plugins for KDE Plasma are
konedrive-kde.

%package        kde
Summary:        KOneDrive for KDE Plasma: the Dolphin plugins
# The plugins speak the D-Bus interfaces of the daemon's own build, which
# carry no version (docs/design/desktop.md §2). They open no window.
Requires:       konedrived%{?_isa} = %{version}-%{release}
Requires:       dolphin
# The emblems are SVG: Qt's SVG library, whose package holds its icon engine
# on Fedora and openSUSE.
Requires:       libQt6Svg.so.6()(64bit)
# Installed with the daemon where Dolphin is, from a repository.
Supplements:    (konedrived and dolphin)

%description    kde
Two Dolphin plugins for the KOneDrive folder: an emblem on each file that
shows whether it is online-only, downloading, downloaded or kept on this
device, or has a change waiting to be uploaded, and "Always Keep on This
Device", "Free Up Space" and "Open in OneDrive" in its context menu. Neither
plugin opens a file in the folder.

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
export KONEDRIVE_COMMIT="%{commit}"
# The feature is named plainly: both packages have it. `konedrived/dev-tools` would be
# read as a feature of konedrived's dependency on itself, which only its tests have.
cargo build --release --offline --locked \
    -p konedrived -p konedrivectl \
    %{?with_dev_tools:--features dev-tools}

# The window, offline too: skia-bindings takes Skia from Source2 instead of
# downloading it. "Start at login" starts the program installed here.
SKIA_BINARIES_URL="file://%{SOURCE2}" \
KONEDRIVE_INSTALLED_PROGRAM="%{_bindir}/konedrive" \
cargo build --release --offline --locked -p konedrive-window

# The Dolphin plugins, with Fedora's KF6 settings: installed under /usr, tests off.
pushd dolphin
%cmake_kf6 -DBUILD_TESTING=OFF
%cmake_build
popd
%endif

%install
%if %{with prebuilt}
install -Dpm 0755 -t %{buildroot}%{_bindir} \
    prebuilt/bin/konedrived prebuilt/bin/konedrivectl prebuilt/bin/konedrive
install -Dpm 0755 prebuilt/plugins/kf6/overlayicon/konedriveoverlay.so \
    %{buildroot}%{qt6_plugins}/kf6/overlayicon/konedriveoverlay.so
install -Dpm 0755 prebuilt/plugins/kf6/kfileitemaction/konedriveactions.so \
    %{buildroot}%{qt6_plugins}/kf6/kfileitemaction/konedriveactions.so
%else
install -Dpm 0755 %{cargo_target}/release/konedrived %{buildroot}%{_bindir}/konedrived
install -Dpm 0755 %{cargo_target}/release/konedrivectl %{buildroot}%{_bindir}/konedrivectl
install -Dpm 0755 %{cargo_target}/release/konedrive %{buildroot}%{_bindir}/konedrive

pushd dolphin
%cmake_install
popd
%endif

# The user unit, the D-Bus activation file and the launcher entry, with the
# programs at %{_bindir}.
sh scripts/install-session-files.sh %{buildroot}

%check
desktop-file-validate %{buildroot}%{_datadir}/applications/org.konedrive.KOneDrive.desktop
# A released daemon hands out no access token: only a development build
# (dev-tools) serves org.konedrive.TokenExport.
%if %{without dev_tools}
if grep -aq org.konedrive.TokenExport %{buildroot}%{_bindir}/konedrived; then
    echo "konedrived was built with the dev-tools feature" >&2
    exit 1
fi
%else
if ! grep -aq org.konedrive.TokenExport %{buildroot}%{_bindir}/konedrived; then
    echo "konedrived was built without the dev-tools feature" >&2
    exit 1
fi
%endif

# The unit's scripts are the package's that holds the unit. An upgrade from a
# konedrive before 0.3.99, which held it, has that package's own scripts
# restart the daemon as it goes (docs/design/packaging.md §4).
%post -n konedrived
%systemd_user_post konedrived.service

%preun -n konedrived
# Removal only: every running daemon is stopped and disabled.
%systemd_user_preun konedrived.service

%postun -n konedrived
# Upgrade only: the daemon of every logged-in user restarts once the
# transaction ends.
%systemd_user_postun_with_restart konedrived.service

# The license is the one document a package carries: the documentation is the
# repository's, on GitHub (docs/design/packaging.md).
%files
%license LICENSE
%{_bindir}/konedrive
%{_datadir}/applications/org.konedrive.KOneDrive.desktop

%files -n konedrived
%license LICENSE
%{_bindir}/konedrived
%{_bindir}/konedrivectl
%{_userunitdir}/konedrived.service
%{_datadir}/dbus-1/services/org.konedrive.Daemon.service

%files kde
%license LICENSE
%dir %{qt6_plugins}/kf6/overlayicon
%dir %{qt6_plugins}/kf6/kfileitemaction
%{qt6_plugins}/kf6/overlayicon/konedriveoverlay.so
%{qt6_plugins}/kf6/kfileitemaction/konedriveactions.so

%changelog
* Fri Sep 25 2026 kartas <kartas39@gmail.com> - 0.1.0-1
- First package: konedrive (daemon, command line, window, root helper) and
  konedrive-kde (the Dolphin plugins), built locally from vendored crates.
