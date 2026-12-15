#!/bin/sh
# Installs a build's packages from its package repository where nothing was built, and checks that
# they work there. As root, in a clean container of a release: the release workflow's install and
# upgrade jobs run it in each one (.github/workflows/release.yml), and a podman container runs it
# the same way locally.
#
#     scripts/check-packages.sh SITE VERSION             # konedrived alone, then konedrive and
#                                                        # konedrive-kde
#     scripts/check-packages.sh SITE VERSION --no-kde    # without konedrive-kde: a release without
#                                                        # KDE Frameworks 6 (Debian 12)
#     scripts/check-packages.sh SITE VERSION --upgrade   # the upgrade from the release before,
#                                                        # in a container booted with systemd
#     scripts/check-packages.sh --boot                   # that container's command: systemd
#
# SITE is the package repository scripts/build-package-repository.sh built, and VERSION the
# build's packages' version and release, X.Y.Z-1 for a release and X.Y.Z-0 for any other build
# (docs/releasing.md, "The version"): the repository may hold earlier releases too, and this
# build's packages are the ones installed. The package manager follows /etc/os-release: apt on
# Debian and Ubuntu, zypper on openSUSE, dnf on Fedora. Each step names what it checks, and the
# first failure stops it.
#
# The install, in a container as it comes:
#
#   1. the site is served over HTTP on this machine, and the repository is added as the user guide
#      adds it ("Install"), with that address in place of the published one. The package manager
#      takes the key from the site and checks the signatures: of apt's InRelease, of rpm-md's
#      repomd.xml and of every RPM;
#   2. konedrived alone, as a machine without a desktop has it, with systemd: nothing the window
#      needs comes with it, neither the desktop portal nor a library of the window's (GTK, Mesa,
#      X11, Wayland), and no Qt. What systemd brings is the machine's (on Tumbleweed, kbd's
#      libxkbcommon), and is not counted;
#   3. konedrived and konedrivectl start (`--version`);
#   4. konedrive, the window, which brings in no Qt; it comes up hidden on a display and a bus of
#      its own (Xvfb, dbus-run-session), which needs every library it loads with dlopen; "ready"
#      is its last line of a start (crates/konedrive-window/src/program.rs);
#   5. konedrive-kde, which brings in Dolphin;
#   6. every program and plugin finds its libraries and their symbols (`ldd -r`): a plugin that
#      uses a symbol of a newer Qt or KDE Frameworks than the release's would not;
#   7. the packages are removed again, which runs their removal scripts.
#
# The upgrade, in a container whose first process is systemd (`--boot`), as on a machine where
# the user's daemon runs as the packages are upgraded:
#
#   1. the repository is added, as above;
#   2. konedrive of the newest release before VERSION in the repository, as the user guide installs
#      it; a user whose service manager runs without a login (`loginctl enable-linger`), and that
#      user's daemon started by its unit;
#   3. the upgrade to VERSION, as the user guide's (`apt upgrade`, `dnf upgrade`, `zypper update`):
#      konedrive and konedrived are VERSION;
#   4. every file is where it was, in the package that holds it now;
#   5. the unit still runs, on the new program: the package scripts restarted it.
set -eu

# shellcheck source=/dev/null # the release the container runs
. /etc/os-release
case " $ID ${ID_LIKE-} " in
    *" debian "* | *" ubuntu "*) family=deb ;;
    *" suse "* | *" opensuse "*) family=suse ;;
    *" fedora "*) family=fedora ;;
    *) echo "no package manager known for $ID" >&2; exit 2 ;;
esac

install_packages() {
    case $family in
        deb) DEBIAN_FRONTEND=noninteractive apt-get install -y -q --no-install-recommends "$@" ;;
        suse) zypper -n install --no-recommends "$@" ;;
        fedora) dnf -y install --setopt=install_weak_deps=False "$@" ;;
    esac
}

# The container of the upgrade: systemd as its first process, with what the user's service manager
# needs (a session bus, logind). Run as the container's command, with podman's --systemd=always.
if [ "${1-}" = --boot ]; then
    case $family in
        deb)
            apt-get update -q
            install_packages systemd dbus dbus-user-session libpam-systemd
            ;;
        suse) install_packages systemd dbus-1 shadow ;;
        fedora) install_packages systemd systemd-pam dbus-broker shadow-utils util-linux ;;
    esac
    exec /usr/lib/systemd/systemd
fi

usage="usage: $0 SITE VERSION [--no-kde | --upgrade], or $0 --boot"
site=$(cd "${1:?$usage}" && pwd)
version=${2:?$usage}
kde=yes
upgrade=no
case ${3-} in
    --no-kde) kde=no ;;
    --upgrade) upgrade=yes ;;
    "") ;;
    *) echo "$usage" >&2; exit 2 ;;
esac

step() {
    echo
    echo "== $*"
}

# A package at a version, in the package manager's words: its name, version and release.
at() {
    case $family in
        fedora) echo "$1-$2" ;;
        *) echo "$1=$2" ;;
    esac
}

# A package of this build.
built() {
    at "$1" "$version"
}

# The version of an installed package.
installed() {
    case $family in
        deb) dpkg-query -W -f '${Version}' "$1" ;;
        *) rpm -q --qf '%{VERSION}-%{RELEASE}' "$1" ;;
    esac
}

# The package that holds an installed file.
owner() {
    case $family in
        deb) dpkg-query -S "$1" | cut -d : -f 1 ;;
        *) rpm -qf --qf '%{NAME}' "$1" ;;
    esac
}

if [ "$upgrade" = yes ]; then
    # The container's systemd is up: the step after --boot.
    for _ in $(seq 300); do
        [ "$(cat /proc/1/comm)" = systemd ] && break
        sleep 1
    done
    state=$(systemctl is-system-running --wait || true)
    echo "systemd: $state"
fi

step "the tools: systemd, a session bus and an HTTP server"
case $family in
    deb)
        apt-get update -q
        install_packages systemd dbus-daemon dbus-bin python3 wget
        ;;
    suse) install_packages systemd dbus-1-daemon dbus-1-tools python3 ;;
    fedora) install_packages systemd dbus-daemon python3 dnf5-plugins ;;
esac

step "1. the repository is added ($PRETTY_NAME)"
python3 -m http.server --bind 127.0.0.1 --directory "$site" 8080 >/dev/null 2>&1 &
server=$!
trap 'kill "$server" 2>/dev/null || true' EXIT
local_url=http://127.0.0.1:8080
for _ in $(seq 50); do
    python3 -c "import urllib.request; urllib.request.urlopen('$local_url/konedrive.asc')" 2>/dev/null && break
    sleep 0.1
done
# The files that add the repository name the published address, which this check replaces.
published=$(sed -n 's|^baseurl=\(.*\)/rpm/$|\1|p' "$site/rpm/konedrive.repo")
[ -n "$published" ] || { echo "no baseurl in $site/rpm/konedrive.repo" >&2; exit 1; }
case $family in
    deb)
        wget -qO /etc/apt/keyrings/konedrive.asc "$local_url/konedrive.asc"
        sed "s|$published|$local_url|" "$site/deb/konedrive.sources" >/etc/apt/sources.list.d/konedrive.sources
        # An InRelease without a good signature is an error, which stops the check here.
        apt-get update -q
        ;;
    fedora | suse)
        repo_file=$(mktemp -d)/konedrive.repo
        sed "s|$published|$local_url|" "$site/rpm/konedrive.repo" >"$repo_file"
        case $family in
            fedora) dnf config-manager addrepo --from-repofile="$repo_file" ;;
            # The person answers "trust always" once, where this check takes the key as it is.
            suse)
                zypper -n addrepo --refresh "$repo_file"
                zypper -n --gpg-auto-import-keys refresh konedrive
                ;;
        esac
        ;;
esac

if [ "$upgrade" = yes ]; then
    # The releases' versions the repository holds, from its .deb files: the RPMs have the same.
    previous=$(find "$site/deb/pool/main" -name 'konedrive_*.deb' |
        sed -n 's|.*/konedrive_\([^_]*\)_.*|\1|p' | sort -u -V |
        awk -v version="$version" '$0 == version { exit } { previous = $0 } END { print previous }')
    if [ -z "$previous" ]; then
        echo
        echo "The repository has no release before $version: there is nothing to upgrade from."
        exit 0
    fi

    step "2. konedrive $previous, and a user's daemon running"
    # The earlier releases' RPMs are signed with the published key, which a dry run's repository,
    # signed with a key of its own, does not give.
    [ "$family" = deb ] || rpm --import "$published/konedrive.asc"
    old="$(at konedrive "$previous")"
    # A release from 0.3.99 on has konedrived, which apt takes at the same version only if named.
    if [ "$family" = deb ] && [ -n "$(find "$site/deb/pool/main" -name "konedrived_${previous}_*.deb")" ]; then
        old="$old $(at konedrived "$previous")"
    fi
    # shellcheck disable=SC2086 # $old is a list of packages
    install_packages $old
    user=konedrive-check
    useradd --create-home "$user"
    loginctl enable-linger "$user"
    for _ in $(seq 100); do
        systemctl is-active --quiet "user@$(id -u "$user").service" && break
        sleep 0.1
    done
    as_user() {
        SYSTEMD_BUS_TIMEOUT=30s systemctl --user -M "$user@" "$@"
    }
    as_user start konedrived.service
    before=$(as_user show --property MainPID --value konedrived.service)
    echo "konedrived $previous runs as $before"

    step "3. the upgrade to $version"
    case $family in
        deb) DEBIAN_FRONTEND=noninteractive apt-get install -y -q --only-upgrade konedrive ;;
        suse) zypper -n update konedrive ;;
        fedora) dnf -y upgrade konedrive ;;
    esac
    for package in konedrive konedrived; do
        now=$(installed "$package")
        echo "$package $now"
        [ "$now" = "$version" ] || { echo "$package is $now, not $version" >&2; exit 1; }
    done

    step "4. the files"
    for file in /usr/bin/konedrived /usr/bin/konedrivectl /usr/lib/systemd/user/konedrived.service \
        /usr/share/dbus-1/services/org.konedrive.Daemon.service; do
        [ "$(owner "$file")" = konedrived ] || { echo "$file is not konedrived's" >&2; exit 1; }
    done
    for file in /usr/bin/konedrive /usr/share/applications/org.konedrive.KOneDrive.desktop; do
        [ "$(owner "$file")" = konedrive ] || { echo "$file is not konedrive's" >&2; exit 1; }
    done
    echo "each file is in place, in its package"

    step "5. the daemon runs, on the new program"
    as_user is-active konedrived.service
    after=$(as_user show --property MainPID --value konedrived.service)
    # The version the running daemon has (`Accounts.Version`), which is the package's without
    # its release.
    running=$(SYSTEMD_BUS_TIMEOUT=30s busctl --user -M "$user@" get-property \
        org.konedrive.Daemon /org/konedrive/Accounts org.konedrive.Accounts Version)
    echo "konedrived runs as $after: $running"
    if [ "$after" = "$before" ] || [ "$running" != "s \"${version%-*}\"" ]; then
        echo "the upgrade did not restart the daemon on the new program" >&2
        exit 1
    fi

    echo
    echo "The upgrade from $previous to $version keeps the daemon running, on the new program, on $PRETTY_NAME."
    exit 0
fi

step "2. konedrived alone"
# What a machine without a desktop must not get from it: the window's libraries, Qt, the desktop
# portal. Those the machine had before are not konedrived's.
window_parts() {
    ldconfig -p | grep -o -E 'lib(gtk-3|EGL|X11|wayland-client|xkbcommon|Qt6Core)\.so' | sort -u
    [ ! -e /usr/share/dbus-1/services/org.freedesktop.portal.Desktop.service ] || echo "the desktop portal"
}
had=$(window_parts)
install_packages "$(built konedrived)"
window=$(window_parts | grep -v -x -F -e "$had" -e '' | tr '\n' ' ')
if [ -n "$window" ]; then
    echo "konedrived brought in what only the window needs: $window" >&2
    exit 1
fi
case $family in
    deb) dpkg-query -W konedrived ;;
    *) rpm -q --qf '%{NAME}-%{VERSION}-%{RELEASE}: %{RSAHEADER:pgpsig}\n' konedrived ;;
esac

step "3. the daemon and the command line start"
konedrived --version
dbus-run-session -- konedrivectl --version

step "4. the window starts"
install_packages "$(built konedrive)"
if ldconfig -p | grep -q 'libQt6Core\.so'; then
    echo "the konedrive package brought in Qt" >&2
    exit 1
fi
case $family in
    deb) install_packages xvfb ;;
    suse) install_packages xorg-x11-server-Xvfb ;;
    fedora) install_packages xorg-x11-server-Xvfb ;;
esac
home=$(mktemp -d)
runtime=$(mktemp -d)
chmod 700 "$runtime"
Xvfb :99 -nolisten tcp >/dev/null 2>&1 &
xvfb=$!
for _ in $(seq 50); do
    [ -S /tmp/.X11-unix/X99 ] && break
    sleep 0.1
done
set +e
HOME=$home XDG_RUNTIME_DIR=$runtime DISPLAY=:99 \
    dbus-run-session -- timeout 30 konedrive --background >"$home/window.log" 2>&1
rc=$?
set -e
kill "$xvfb"
cat "$home/window.log"
if ! grep -q 'ready, window hidden' "$home/window.log"; then
    echo "the window did not come up (exit $rc)" >&2
    exit 1
fi

objects="/usr/bin/konedrived /usr/bin/konedrivectl /usr/bin/konedrive"
if [ "$kde" = yes ]; then
    step "5. konedrive-kde"
    install_packages "$(built konedrive-kde)"
    case $family in
        deb) plugins=$(dpkg -L konedrive-kde | grep '\.so$') ;;
        *) plugins=$(rpm -ql konedrive-kde | grep '\.so$') ;;
    esac
    objects="$objects $plugins"
fi

step "6. the programs and plugins find their libraries"
missing=0
for object in $objects; do
    echo "-- $object"
    if ldd -r "$object" 2>&1 | grep -e 'not found' -e 'undefined symbol'; then
        missing=1
    fi
done
[ "$missing" = 0 ] || { echo "a library or a symbol is missing" >&2; exit 1; }

step "7. the packages are removed"
removed="konedrive konedrived"
[ "$kde" = yes ] && removed="konedrive-kde $removed"
# shellcheck disable=SC2086 # $removed is a list of package names
case $family in
    deb) DEBIAN_FRONTEND=noninteractive apt-get remove -y -q $removed ;;
    suse) zypper -n remove $removed ;;
    fedora) dnf -y remove $removed ;;
esac

echo
echo "The packages install from the repository, start and are removed on $PRETTY_NAME."
