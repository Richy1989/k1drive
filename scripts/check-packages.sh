#!/bin/sh
# Installs a build's packages from its package repository where nothing was built, and checks that
# they work there. As root, in a clean container of a release: the release workflow's install job
# runs it in each one (.github/workflows/release.yml), and a podman container runs it the same way
# locally.
#
#     scripts/check-packages.sh SITE VERSION            # konedrive, then konedrive-kde
#     scripts/check-packages.sh SITE VERSION --no-kde   # konedrive alone: a release without KDE
#                                                       # Frameworks 6 (Debian 12)
#
# SITE is the package repository scripts/build-package-repository.sh built, and VERSION the
# build's packages' version and release, X.Y.Z-1 for a release and X.Y.Z-0 for any other build
# (docs/releasing.md, "The version"): the repository may hold earlier releases too, and this
# build's packages are the ones installed. The package manager follows /etc/os-release: apt on
# Debian and Ubuntu, zypper on openSUSE, dnf on Fedora. In order, and the first failure stops it:
#
#   1. the site is served over HTTP on this machine, and the repository is added as the user guide
#      adds it ("Install"), with that address in place of the published one. The package manager
#      takes the key from the site and checks the signatures: of apt's InRelease, of rpm-md's
#      repomd.xml and of every RPM;
#   2. konedrive alone, as a desktop without Dolphin has it: it brings in no Qt;
#   3. konedrived and konedrivectl start (`--version`);
#   4. the window comes up hidden on a display and a bus of its own (Xvfb, dbus-run-session),
#      which needs every library it loads with dlopen; "ready" is its last line of a start
#      (crates/konedrive-window/src/program.rs);
#   5. konedrive-kde, which brings in Dolphin;
#   6. every program and plugin finds its libraries and their symbols (`ldd -r`): a plugin that
#      uses a symbol of a newer Qt or KDE Frameworks than the release's would not;
#   7. both packages are removed again, which runs their removal scripts.
set -eu

site=$(cd "${1:?usage: $0 SITE VERSION [--no-kde]}" && pwd)
version=${2:?usage: $0 SITE VERSION [--no-kde]}
kde=yes
[ "${3-}" = --no-kde ] && kde=no

# shellcheck source=/dev/null # the release the container runs
. /etc/os-release
case " $ID ${ID_LIKE-} " in
    *" debian "* | *" ubuntu "*) family=deb ;;
    *" suse "* | *" opensuse "*) family=suse ;;
    *" fedora "*) family=fedora ;;
    *) echo "no package manager known for $ID" >&2; exit 2 ;;
esac

step() {
    echo
    echo "== $*"
}

install_packages() {
    case $family in
        deb) DEBIAN_FRONTEND=noninteractive apt-get install -y -q --no-install-recommends "$@" ;;
        suse) zypper -n install --no-recommends "$@" ;;
        fedora) dnf -y install --setopt=install_weak_deps=False "$@" ;;
    esac
}

# A package of this build, in the package manager's words: its name, version and release.
built() {
    case $family in
        fedora) echo "$1-$version" ;;
        *) echo "$1=$version" ;;
    esac
}

step "the tools: a session bus, a display and an HTTP server"
case $family in
    deb)
        apt-get update -q
        install_packages dbus-daemon dbus-bin xvfb python3 wget
        ;;
    suse) install_packages dbus-1-daemon dbus-1-tools xorg-x11-server-Xvfb python3 ;;
    fedora) install_packages dbus-daemon xorg-x11-server-Xvfb python3 dnf5-plugins ;;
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

step "2. konedrive alone"
install_packages "$(built konedrive)"
if ldconfig -p | grep -q 'libQt6Core\.so'; then
    echo "the konedrive package brought in Qt" >&2
    exit 1
fi
case $family in
    deb) dpkg-query -W konedrive ;;
    *) rpm -q --qf '%{NAME}-%{VERSION}-%{RELEASE}: %{RSAHEADER:pgpsig}\n' konedrive ;;
esac

step "3. the daemon and the command line start"
konedrived --version
dbus-run-session -- konedrivectl --version

step "4. the window starts"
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
removed="konedrive"
[ "$kde" = yes ] && removed="konedrive-kde konedrive"
# shellcheck disable=SC2086 # $removed is a list of package names
case $family in
    deb) DEBIAN_FRONTEND=noninteractive apt-get remove -y -q $removed ;;
    suse) zypper -n remove $removed ;;
    fedora) dnf -y remove $removed ;;
esac

echo
echo "The packages install from the repository, start and are removed on $PRETTY_NAME."
