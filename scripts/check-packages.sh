#!/bin/sh
# Installs a build's packages where nothing was built, as a person installs them, and checks that
# they work there. As root, in a clean container of a release: the release workflow's install and
# upgrade jobs run it in each one (.github/workflows/release.yml), and a podman container runs it
# the same way locally.
#
#     scripts/check-packages.sh SITE VERSION                    # k1drived alone, then k1drive
#                                                               # and k1drive-kde
#     scripts/check-packages.sh SITE VERSION --no-kde           # without k1drive-kde: a release
#                                                               # without KDE Frameworks 6
#                                                               # (Debian 12)
#     scripts/check-packages.sh SITE VERSION --upgrade          # the upgrade from the release
#                                                               # before, in a container booted
#                                                               # with systemd
#     scripts/check-packages.sh --boot                          # that container's command:
#                                                               # systemd
#
# SITE is the package repository scripts/build-package-repository.sh built, and VERSION the
# build's packages' version and release, X.Y.Z-1 for a release and X.Y.Z-0 for any other build
# (docs/releasing.md, "The version"): the repository holds the earlier releases too, and this
# build's packages are the ones installed. The release before is the newest other version in
# SITE, under KOneDrive's names (konedrive*) or K1Drive's (k1drive*); there is always one, and
# without one the upgrade fails: it is never skipped. The package manager follows
# /etc/os-release: apt on Debian and Ubuntu, zypper on openSUSE, dnf on Fedora. Each step names what it checks, and the first failure
# stops it.
#
# The packages bring the repository's configuration, which names the published site
# (packaging/repository/address). For the check it is pointed at SITE, served over HTTP on this
# machine, and put back as it came before the packages are removed. A release's packages are
# checked with the key they bring; a dry run's site is signed with a key of its own, which then
# takes the place of the packages' (docs/design/packaging.md §6).
#
# The install, in a container as it comes:
#
#   1. the site is served over HTTP;
#   2. k1drived alone, from its file, as from the release page (openSUSE takes the site's key
#      first, as the user guide says), as a machine without a desktop has it: nothing the window
#      needs comes with it, neither the desktop portal nor a library of the window's (GTK, Mesa,
#      X11, Wayland), and no Qt. What systemd brings is the machine's (on Tumbleweed, kbd's
#      libxkbcommon), and is not counted;
#   3. the repository's configuration is k1drived's, names the published site, and brings the key;
#      pointed at SITE, the package manager reads the repository and checks its signature;
#   4. the daemon's start at login is enabled for every user;
#   5. k1drived and k1drivectl start (`--version`);
#   6. k1drive, the window, from the repository, which brings in no Qt, and its start at login and
#      icon; it comes up hidden on a display and a bus of its own (Xvfb, dbus-run-session), which
#      needs every library it loads with dlopen; "ready" is its last line of a start
#      (crates/k1drive-window/src/program.rs); then k1drive-kde from the repository, which brings
#      in Dolphin;
#   7. every program and plugin finds its libraries and their symbols (`ldd -r`): a plugin that
#      uses a symbol of a newer Qt or KDE Frameworks than the release's would not;
#   8. the packages are removed again (apt: purged), which runs their removal scripts: no file of
#      theirs is left, the repository's configuration included, and nothing starts the daemon at
#      login.
#
# The upgrade, in a container whose first process is systemd (`--boot`), as on a machine where
# the user's daemon runs as the packages are upgraded. From KOneDrive (docs/design/packaging.md
# §8):
#
#   1. the site is served over HTTP;
#   2. KOneDrive, from its packages, with its repository added under its names as its user guide
#      had it, pointed at SITE;
#   3. a user whose service manager runs without a login (`loginctl enable-linger`), with what
#      KOneDrive leaves in a home: its settings with an account and the proxy's user, its state,
#      the account's folder with its marks on disk at the modes of a folder with no mount over it,
#      the window's settings with start at login turned off, a Places entry, and the sign-in and
#      the proxy's password in GNOME Keyring on the user's bus; KOneDrive's daemon enabled by hand
#      and running, which has the account. The proxy is on a port where nothing listens, so the
#      daemon makes no request;
#   4. the commands of the release notes, with SITE's files in place of the release page's;
#   5. no package of KOneDrive's is left, K1Drive's are VERSION, and every file is in the package
#      that holds it; the repository's configuration is k1drived's, and the one added by hand is
#      gone; the daemon's start at login is enabled for every user;
#   6. for the user, the move ran, the daemon runs, and nothing of KOneDrive's names is left in the
#      home: neither its directories nor its files, neither the Places entry's tag nor a link that
#      enabled its unit, neither a mark nor a secret; the window's start at login is turned off;
#      and the daemon has the account, signed in, with the secret the move carried over, and its
#      lines are in the journal at more than one priority (its start's at info, the account's
#      trouble with no cloud to reach above it); a start after it, as at the next login, runs no
#      move.
#
# From K1Drive: K1Drive of the release before, from its packages, with its own repository's
# configuration pointed at SITE, and the user's daemon running; the upgrade to VERSION, as the
# user guide's (`apt upgrade`, `dnf upgrade`, `zypper update`); K1Drive's packages are VERSION,
# every file is in the package that holds it, and the daemon runs on the new program: the
# package scripts restarted it.
#
# Then, either way: a user with no settings, whose start at login starts no daemon, while a call
# through D-Bus starts it; its start's line is in the journal at info, as the daemon wrote it
# without its `<6>` and with no time of its own.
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
shift 2
kde=yes
upgrade=no
while [ $# -gt 0 ]; do
    case $1 in
        --no-kde) kde=no ;;
        --upgrade) upgrade=yes ;;
        *) echo "$usage" >&2; exit 2 ;;
    esac
    shift
done

root=$(cd "$(dirname "$0")/.." && pwd)
address=$(cat "$root/packaging/repository/address")
key=$root/packaging/repository/k1drive.asc
# A release's packages, X.Y.Z-1, are signed with the key they bring.
case $version in
    *-1) release=yes ;;
    *) release=no ;;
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

# A package of this build, from the repository.
built() {
    at "$1" "$version"
}

# A package of this build, as a file in SITE: as the release page has it.
built_file() {
    case $family in
        deb) echo "$site/deb/pool/main/${1}_${version}_$(dpkg --print-architecture).deb" ;;
        *) echo "$site/rpm/$1-$version.$(uname -m).rpm" ;;
    esac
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

# Stops the check when a file is not the package's.
held_by() {
    package=$1
    shift
    for file; do
        [ "$(owner "$file")" = "$package" ] || { echo "$file is not $package's" >&2; exit 1; }
    done
}

# Stops the check when a file is there.
gone() {
    for file; do
        if [ -e "$file" ] || [ -L "$file" ]; then
            echo "$file is left" >&2
            exit 1
        fi
    done
}

# The repository's configuration k1drived brings.
case $family in
    deb) repository_files=/etc/apt/sources.list.d/k1drive.sources ;;
    *) repository_files="/etc/yum.repos.d/k1drive.repo /etc/zypp/repos.d/k1drive.repo /usr/share/k1drive/k1drive.asc" ;;
esac

# The files of k1drived, and of k1drive, at every install.
daemon_files="/usr/bin/k1drived /usr/bin/k1drivectl /usr/lib/systemd/user/k1drived.service
/usr/lib/systemd/user/k1drived-login.service
/usr/share/dbus-1/services/io.github.kartas39.K1Drive.Daemon.service
/usr/lib/k1drive/move-from-konedrive /usr/lib/systemd/user/k1drive-move-from-konedrive.service
/usr/lib/systemd/user/k1drived.service.d/move-from-konedrive.conf
/usr/lib/systemd/user/k1drived-login.service.d/move-from-konedrive.conf"
window_files="/usr/bin/k1drive /usr/share/applications/io.github.kartas39.K1Drive.desktop
/etc/xdg/autostart/io.github.kartas39.K1Drive.desktop
/usr/share/icons/hicolor/scalable/apps/io.github.kartas39.K1Drive.svg
/usr/share/icons/hicolor/16x16/apps/io.github.kartas39.K1Drive.svg
/usr/share/icons/hicolor/22x22/apps/io.github.kartas39.K1Drive.svg
/usr/share/icons/hicolor/24x24/apps/io.github.kartas39.K1Drive.svg"

# The site's key as apt reads it in a deb822 file: each line indented, an empty one as " .".
inline_key() {
    sed -e 's/^$/./' -e 's/^/ /' "$1"
}

# Whether the files $1 and $2 are the same, byte for byte, with what every release has (cmp is
# not in Fedora's container).
same() {
    [ "$(sha256sum <"$1")" = "$(sha256sum <"$2")" ]
}

# The repository's configuration k1drived brought is k1drived's, names the published site and
# brings the key of packaging/repository/k1drive.asc.
check_repository_files() {
    # shellcheck disable=SC2086 # a list of paths
    held_by k1drived $repository_files
    case $family in
        deb)
            grep -qx "URIs: $address/deb" /etc/apt/sources.list.d/k1drive.sources
            inline_key "$key" >"$saved/key"
            sed '1,/^Signed-By:$/d' /etc/apt/sources.list.d/k1drive.sources >"$saved/source-key"
            same "$saved/source-key" "$saved/key" || { echo "the source's key is not $key" >&2; exit 1; }
            ;;
        *)
            grep -qx "baseurl=$address/rpm/" /etc/yum.repos.d/k1drive.repo
            grep -qx "baseurl=$address/rpm/" /etc/zypp/repos.d/k1drive.repo
            same /usr/share/k1drive/k1drive.asc "$key" || { echo "the package's key is not $key" >&2; exit 1; }
            ;;
    esac
    echo "the repository's configuration is k1drived's, for $address"
}

# Points the repository's configuration at SITE, and reads the repository: its signature is
# checked with the packages' key, or for a dry run with the site's. put_back undoes it.
point_at_site() {
    for file in $repository_files; do
        cp -p "$file" "$saved/$(echo "$file" | tr / _)"
    done
    case $family in
        deb)
            sources=/etc/apt/sources.list.d/k1drive.sources
            sed -i "s|^URIs: $address/deb\$|URIs: $local_url/deb|" "$sources"
            if [ "$release" = no ]; then
                sed -i '/^Signed-By:$/,$d' "$sources"
                { echo "Signed-By:"; inline_key "$site/k1drive.asc"; } >>"$sources"
            fi
            # An InRelease without a good signature is an error, which stops the check here.
            apt-get update -q
            ;;
        *)
            sed -i "s|^baseurl=$address/rpm/\$|baseurl=$local_url/rpm/|" /etc/yum.repos.d/k1drive.repo \
                /etc/zypp/repos.d/k1drive.repo
            if [ "$release" = no ]; then
                sed -i "s|^gpgkey=.*|gpgkey=$local_url/k1drive.asc|" /etc/yum.repos.d/k1drive.repo \
                    /etc/zypp/repos.d/k1drive.repo
            fi
            case $family in
                fedora) dnf -y makecache --repo k1drive ;;
                # The person answers "trust always" once, where this check takes the key as it is.
                suse) zypper -n --gpg-auto-import-keys refresh k1drive ;;
            esac
            ;;
    esac
    [ "$release" = yes ] || echo "a dry run: the site's key took the place of the packages'"
}
put_back() {
    for file in $repository_files; do
        cp -p "$saved/$(echo "$file" | tr / _)" "$file"
    done
}

# The daemon's start at login is enabled for every user.
login_enabled() {
    [ "$(systemctl --global is-enabled k1drived-login.service)" = enabled ] ||
        { echo "k1drived-login.service is not enabled for every user" >&2; exit 1; }
    echo "the daemon's start at login is enabled for every user"
}

if [ "$upgrade" = yes ]; then
    # The container's boot is done: --boot installed systemd and became it, and systemd ran the
    # boot's jobs to their end, `running` or `degraded`. Nothing is written before it, since the
    # boot empties /tmp. systemctl waits for the end only once it reaches systemd: before, while
    # --boot installs it or systemd starts, it answers at once (nothing, or `offline`), and is
    # asked again.
    state=
    for _ in $(seq 300); do
        state=$(systemctl is-system-running --wait 2>/dev/null || true)
        case $state in running | degraded) break ;; esac
        sleep 1
    done
    case $state in
        running | degraded) echo "systemd: $state" ;;
        *) echo "the container's boot did not end: systemd answers '$state'" >&2; exit 1 ;;
    esac
fi

saved=$(mktemp -d)

step "the tools: systemd, a session bus and an HTTP server"
case $family in
    deb)
        apt-get update -q
        install_packages systemd dbus-daemon dbus-bin python3
        ;;
    suse) install_packages systemd dbus-1-daemon dbus-1-tools python3 ;;
    fedora) install_packages systemd dbus-daemon python3 ;;
esac
if [ "$upgrade" = yes ]; then
    # A home of KOneDrive's: its marks, and its secrets in GNOME Keyring.
    case $family in
        deb) install_packages attr libsecret-tools gnome-keyring ;;
        suse) install_packages attr secret-tool gnome-keyring ;;
        fedora) install_packages attr libsecret gnome-keyring ;;
    esac
fi

step "1. the site is served ($PRETTY_NAME)"
python3 -m http.server --bind 127.0.0.1 --directory "$site" 8080 >/dev/null 2>&1 &
server=$!
trap 'kill "$server" 2>/dev/null || true' EXIT
local_url=http://127.0.0.1:8080
for _ in $(seq 50); do
    python3 -c "import urllib.request; urllib.request.urlopen('$local_url/k1drive.asc')" 2>/dev/null && break
    sleep 0.1
done

# A user whose service manager runs without a login, and what runs as that user: as_user
# asks the user's service manager, in_session runs a program in the user's session.
add_user() {
    user=$1
    useradd --create-home "$user"
    loginctl enable-linger "$user"
    for _ in $(seq 100); do
        systemctl is-active --quiet "user@$(id -u "$user").service" && break
        sleep 0.1
    done
}
as_user() {
    SYSTEMD_BUS_TIMEOUT=30s systemctl --user -M "$user@" "$@"
}
in_session() {
    uid=$(id -u "$user")
    runuser -u "$user" -- env HOME="/home/$user" XDG_RUNTIME_DIR="/run/user/$uid" \
        DBUS_SESSION_BUS_ADDRESS="unix:path=/run/user/$uid/bus" "$@"
}

# Waits until the account is signed in, as the command line $1 lists it, and stops the check when
# it is not: the daemon read its sign-in from the wallet. $2 names the daemon.
signed_in() {
    for _ in $(seq 300); do
        listed=$(in_session "$1" account list 2>&1 || true)
        line=$(echo "$listed" | grep "^$account " || true)
        case $line in *" signed-in "*) break ;; esac
        sleep 0.1
    done
    echo "$listed"
    case $line in
        *" signed-in "*) ;;
        "") echo "$2 does not have the account" >&2; exit 1 ;;
        *) echo "$2 does not have the account's sign-in" >&2; exit 1 ;;
    esac
}

# Waits until a unit of the user's is active, and stops the check when it failed or never came.
wait_active() {
    for _ in $(seq 600); do
        case $(as_user is-active "$1" || true) in
            active) echo "$1 is active"; return 0 ;;
            failed) break ;;
        esac
        sleep 0.1
    done
    as_user status --no-pager "$1" || true
    journalctl --no-pager _UID="$(id -u "$user")" | tail -n 50
    echo "$1 is not active" >&2
    exit 1
}

# The daemon's lines in the journal (docs/design/README.md, "The log"): each line starts with its
# priority, `<N>`, which journald reads and takes off. logged_at waits until the user's
# k1drived.service has an entry at priority $1 whose message is $2; at_priorities until its
# entries are at more than one priority. Each stops the check when that never comes.
logged_at() {
    for _ in $(seq 300); do
        if journalctl --no-pager _UID="$(id -u "$user")" _SYSTEMD_USER_UNIT=k1drived.service PRIORITY="$1" -o cat |
            grep -qxF -- "$2"; then
            echo "k1drived logged at priority $1: $2"
            return 0
        fi
        sleep 0.1
    done
    journalctl --no-pager _UID="$(id -u "$user")" _SYSTEMD_USER_UNIT=k1drived.service | tail -n 50
    echo "k1drived did not log at priority $1: $2" >&2
    exit 1
}
at_priorities() {
    for _ in $(seq 300); do
        priorities=$(journalctl --no-pager _UID="$(id -u "$user")" _SYSTEMD_USER_UNIT=k1drived.service -o json |
            grep -o '"PRIORITY":"[0-7]"' | sort -u | tr -dc '0-7')
        if [ "${#priorities}" -gt 1 ]; then
            echo "k1drived logged at the priorities $priorities"
            return 0
        fi
        sleep 0.1
    done
    journalctl --no-pager _UID="$(id -u "$user")" _SYSTEMD_USER_UNIT=k1drived.service | tail -n 50
    echo "every line of k1drived is at one priority" >&2
    exit 1
}

# A user with no settings: the start at login starts no daemon, and a call through D-Bus does.
no_settings() {
    step "$1. a user with no settings: no daemon at login, one at a client's call"
    add_user k1drive-fresh
    for _ in $(seq 300); do
        [ -n "$(as_user show -p ConditionTimestamp --value k1drived-login.service)" ] && break
        sleep 0.1
    done
    [ "$(as_user show -p ConditionResult --value k1drived-login.service)" = no ] ||
        { echo "k1drived-login.service ran with no settings" >&2; exit 1; }
    if as_user is-active --quiet k1drived.service; then
        echo "the daemon started at login with no settings" >&2
        exit 1
    fi
    echo "at login, nothing started the daemon"
    in_session busctl --user get-property io.github.kartas39.K1Drive.Daemon \
        /io/github/kartas39/K1Drive/Accounts io.github.kartas39.K1Drive.Accounts Version
    wait_active k1drived.service
    logged_at 6 'INFO k1drived: k1drived ready'
}

if [ "$upgrade" = yes ]; then
    # The release before: the newest version in the site's pool other than this build's, of
    # KOneDrive's package or of K1Drive's two, without the plugins.
    case $family in
        deb) pool=$site/deb/pool/main pattern="s/^\(konedrive\|k1drive\|k1drived\)_\(.*\)_$(dpkg --print-architecture)\.deb\$/\2/p" ;;
        *) pool=$site/rpm pattern="s/^\(konedrive\|k1drive\|k1drived\)-\([0-9].*\)\.$(uname -m)\.rpm\$/\2/p" ;;
    esac
    previous=$(find "$pool" -maxdepth 1 -type f -printf '%f\n' | sed -n "$pattern" | grep -vxF "$version" | sort -uV | tail -n 1 || true)
    [ -n "$previous" ] || { echo "$site holds no release before $version for this system; the upgrade is never skipped" >&2; exit 1; }
    old=$(find "$pool" -maxdepth 1 -type f -printf '%p\n' | while read -r file; do
        if [ "$(basename "$file" | sed -n "$pattern")" = "$previous" ]; then echo "$file"; fi
    done | sort)
    case $old in
        */konedrive[_-]*) before=KOneDrive ;;
        *) before=K1Drive ;;
    esac
    echo "the release before: $before $previous"
    # The earlier releases' RPMs are signed with the key the packages bring, which a dry run's
    # site, signed with a key of its own, does not give.
    [ "$family" = deb ] || rpm --import "$key"
fi

if [ "$upgrade" = yes ] && [ "$before" = KOneDrive ]; then
    step "2. KOneDrive, from its packages, with its repository added by hand"
    case $family in
        deb)
            install -D -m 644 "$site/k1drive.asc" /etc/apt/keyrings/konedrive.asc
            printf 'Types: deb\nURIs: %s/deb\nSuites: stable\nComponents: main\nSigned-By: /etc/apt/keyrings/konedrive.asc\n' \
                "$local_url" >/etc/apt/sources.list.d/konedrive.sources
            apt-get update -q
            ;;
        *)
            printf '[konedrive]\nname=KOneDrive\nbaseurl=%s/rpm/\nenabled=1\ngpgcheck=1\nrepo_gpgcheck=1\ngpgkey=%s/k1drive.asc\n' \
                "$local_url" "$local_url" >"$saved/konedrive.repo"
            case $family in
                fedora) cp "$saved/konedrive.repo" /etc/yum.repos.d/konedrive.repo ;;
                suse)
                    zypper -n addrepo --refresh "$saved/konedrive.repo"
                    zypper -n --gpg-auto-import-keys refresh konedrive
                    ;;
            esac
            ;;
    esac
    # shellcheck disable=SC2086 # a list of paths, without spaces
    install_packages $old
    echo "$old"

    step "3. a user's home as KOneDrive leaves it, and KOneDrive's daemon running"
    add_user k1drive-check
    home=/home/$user
    account=3f9a1c0e5b7d
    folder=$home/OneDrive
    proxy=http://127.0.0.1:9
    # GNOME Keyring, unlocked, as a login unlocks it, behind the relay of the move's tests, which
    # keeps it from losing a caller's first call.
    # shellcheck disable=SC2016 # expanded in the user's session
    systemd-run --user -M "$user@" --unit=check-keyring \
        sh -c 'printf check | exec "$0" "unix:path=$XDG_RUNTIME_DIR/bus" gnome-keyring-daemon --foreground --unlock --components=secrets' \
        "$root/tests/move-from-konedrive/wallet_relay.py"
    for _ in $(seq 100); do
        [ "$(in_session busctl --user call org.freedesktop.DBus /org/freedesktop/DBus \
            org.freedesktop.DBus NameHasOwner s org.freedesktop.secrets)" = "b true" ] && break
        sleep 0.1
    done
    in_session sh -s "$account" "$folder" "$proxy" <<'EOF'
set -eu
account=$1 folder=$2 proxy=$3
mkdir -p "$HOME/.config/konedrive" "$HOME/.local/state/konedrive/accounts/$account" "$HOME/.local/share"
cat >"$HOME/.config/konedrive/config.toml" <<END
config_version = 2
proxy = "manual"
proxy_address = "$proxy"
proxy_user_name = "check"

[[accounts]]
id = "$account"
label = "Personal"
mode = "read-only"
drive_id = "D1"

[accounts.root]
path = "$folder"
id = "R1"
source = "onedrive"
baloo_excluded = false
END
printf 'path = "%s"\nid = "R1"\nsource = "onedrive"\nbaloo_excluded = false\n' "$folder" >"$HOME/.local/state/konedrive/accounts/$account/folder.toml"
printf '{"display_name":"Check","email":"check@example.com","quota_used":0,"quota_total":0,"quota_remaining":0,"quota_state":"","quota_read_at":0,"fetched_at":0,"granted_scopes":"","drive_id":""}\n' \
    >"$HOME/.local/state/konedrive/accounts/$account/account.json"
printf '[General]\nStartAtLogin=false\n' >"$HOME/.config/konedriverc"
cat >"$HOME/.local/share/user-places.xbel" <<END
<?xml version="1.0" encoding="UTF-8"?>
<xbel>
 <bookmark href="file://$folder">
  <title>Personal</title>
  <info><metadata owner="http://freedesktop.org"><konedrive-account>$account</konedrive-account></metadata></info>
 </bookmark>
</xbel>
END
mkdir -p "$folder/Documents"
echo text >"$folder/Documents/notes.txt"
setfattr -n user.konedrive.root -v R1 "$folder"
setfattr -n user.konedrive.drive -v D1 "$folder"
setfattr -n user.konedrive.item-id -v I1 "$folder/Documents"
setfattr -n user.konedrive.item-id -v I2 "$folder/Documents/notes.txt"
setfattr -n user.konedrive.state -v 0x01 "$folder/Documents/notes.txt"
chmod -R a-w "$folder"
printf 'M.C5_check-token' | secret-tool store --label="KOneDrive: check@example.com" \
    application konedrive kind account-refresh-token account "$account"
printf 'proxy-password' | secret-tool store --label="KOneDrive: the proxy's password" \
    application konedrive kind proxy-password proxy "$proxy" user check
EOF
    as_user enable --now konedrived.service
    wait_active konedrived.service
    signed_in konedrivectl "KOneDrive's daemon"

    step "4. the release notes' commands"
    set -- "$(built_file k1drived)" "$(built_file k1drive)"
    case $family in
        deb)
            rm /etc/apt/sources.list.d/konedrive.sources /etc/apt/keyrings/konedrive.asc
            DEBIAN_FRONTEND=noninteractive apt-get install -y -q "$@"
            ;;
        fedora)
            rm /etc/yum.repos.d/konedrive.repo
            dnf -y install "$@"
            ;;
        suse)
            zypper -n removerepo konedrive
            zypper -n install "$@"
            ;;
    esac

    step "5. the packages"
    case $family in
        deb) left=$(dpkg-query -W -f '${Package} ${db:Status-Abbrev}\n' 'konedrive*' 2>/dev/null | grep ' ii' || true) ;;
        *) left=$(rpm -qa 'konedrive*') ;;
    esac
    [ -z "$left" ] || { echo "KOneDrive's packages are left: $left" >&2; exit 1; }
    for package in k1drived k1drive; do
        now=$(installed "$package")
        echo "$package $now"
        [ "$now" = "$version" ] || { echo "$package is $now, not $version" >&2; exit 1; }
    done
    # shellcheck disable=SC2086 # lists of paths
    held_by k1drived $daemon_files
    # shellcheck disable=SC2086 # lists of paths
    held_by k1drive $window_files
    check_repository_files
    gone /etc/yum.repos.d/konedrive.repo /etc/zypp/repos.d/konedrive.repo \
        /etc/apt/sources.list.d/konedrive.sources /etc/apt/keyrings/konedrive.asc \
        /usr/bin/konedrived /usr/bin/konedrive /usr/lib/systemd/user/konedrived.service \
        /usr/share/dbus-1/services/org.konedrive.Daemon.service /etc/systemd/user/default.target.wants/konedrived.service
    login_enabled

    step "6. the user's home moved to K1Drive"
    wait_active k1drive-move-from-konedrive.service
    wait_active k1drived.service
    journalctl --no-pager _UID="$(id -u "$user")" _SYSTEMD_USER_UNIT=k1drive-move-from-konedrive.service
    gone "$home/.config/konedrive" "$home/.local/state/konedrive" "$home/.config/konedriverc" \
        "$home/.config/autostart/org.konedrive.KOneDrive.desktop" \
        "$home/.config/systemd/user/default.target.wants/konedrived.service"
    for file in "$home/.config/k1drive/config.toml" "$home/.local/state/k1drive/accounts/$account/folder.toml" \
        "$home/.config/k1driverc"; do
        [ -f "$file" ] || { echo "$file is not there" >&2; exit 1; }
    done
    if grep -q konedrive "$home/.local/share/user-places.xbel"; then
        echo "the Places entry keeps KOneDrive's tag" >&2
        exit 1
    fi
    marks=$(getfattr -R -h --absolute-names -d -m '^user\.konedrive\.' "$folder" 2>/dev/null)
    [ -z "$marks" ] || { echo "KOneDrive's marks are left: $marks" >&2; exit 1; }
    [ "$(getfattr -h --only-values -n user.k1drive.root "$folder")" = R1 ] ||
        { echo "the folder has no mark of K1Drive's" >&2; exit 1; }
    if in_session secret-tool search --all application konedrive 2>&1 | grep -q .; then
        echo "a secret of KOneDrive's is left" >&2
        exit 1
    fi
    grep -qx 'Hidden=true' "$home/.config/autostart/io.github.kartas39.K1Drive.desktop" ||
        { echo "the window's start at login is not turned off" >&2; exit 1; }
    signed_in k1drivectl "K1Drive's daemon"
    echo "nothing of KOneDrive's names is left in $home, and the account is signed in"
    at_priorities
    # A later start, as at the next login: the move is done, so its unit runs nothing.
    as_user stop k1drived.service k1drive-move-from-konedrive.service
    as_user start k1drived.service
    [ "$(as_user show -p ConditionResult --value k1drive-move-from-konedrive.service)" = no ] ||
        { echo "the move ran again at a start after it was done" >&2; exit 1; }
    wait_active k1drived.service
    echo "a start after the move runs no move"

    no_settings 7
    echo
    echo "The upgrade from KOneDrive to K1Drive $version moves the user's home, and the daemon runs, on $PRETTY_NAME."
    exit 0
fi

if [ "$upgrade" = yes ]; then
    step "2. K1Drive, from its packages, and a user's daemon running"
    # shellcheck disable=SC2086 # a list of paths, without spaces
    install_packages $old
    echo "$old"
    point_at_site
    add_user k1drive-check
    as_user start k1drived.service
    pid_before=$(as_user show --property MainPID --value k1drived.service)
    echo "k1drived $(installed k1drived) runs as $pid_before"

    step "3. the upgrade to $version"
    case $family in
        deb) DEBIAN_FRONTEND=noninteractive apt-get install -y -q --only-upgrade k1drive k1drived ;;
        suse) zypper -n update k1drive k1drived ;;
        fedora) dnf -y upgrade k1drive k1drived ;;
    esac
    for package in k1drive k1drived; do
        now=$(installed "$package")
        echo "$package $now"
        [ "$now" = "$version" ] || { echo "$package is $now, not $version" >&2; exit 1; }
    done
    # shellcheck disable=SC2086 # lists of paths
    held_by k1drived $daemon_files
    # shellcheck disable=SC2086 # lists of paths
    held_by k1drive $window_files

    step "4. the daemon runs, on the new program"
    as_user is-active k1drived.service
    after=$(as_user show --property MainPID --value k1drived.service)
    # The version the running daemon has (`Accounts.Version`), which is the package's without
    # its release.
    running=$(in_session busctl --user get-property io.github.kartas39.K1Drive.Daemon \
        /io/github/kartas39/K1Drive/Accounts io.github.kartas39.K1Drive.Accounts Version)
    echo "k1drived runs as $after: $running"
    if [ "$after" = "$pid_before" ] || [ "$running" != "s \"${version%-*}\"" ]; then
        echo "the upgrade did not restart the daemon on the new program" >&2
        exit 1
    fi

    no_settings 5
    echo
    echo "The upgrade to $version keeps the daemon running, on the new program, on $PRETTY_NAME."
    exit 0
fi

step "2. k1drived alone, from its file"
# What a machine without a desktop must not get from it: the window's libraries, Qt, the desktop
# portal. Those the machine had before are not k1drived's.
window_parts() {
    ldconfig -p | grep -o -E 'lib(gtk-3|EGL|X11|wayland-client|xkbcommon|Qt6Core)\.so' | sort -u
    [ ! -e /usr/share/dbus-1/services/org.freedesktop.portal.Desktop.service ] || echo "the desktop portal"
}
had=$(window_parts)
# openSUSE installs a file only with its key, which the user guide has the person take from the
# site.
[ "$family" != suse ] || rpm --import "$site/k1drive.asc"
install_packages "$(built_file k1drived)"
window=$(window_parts | grep -v -x -F -e "$had" -e '' | tr '\n' ' ')
if [ -n "$window" ]; then
    echo "k1drived brought in what only the window needs: $window" >&2
    exit 1
fi
case $family in
    deb) dpkg-query -W k1drived ;;
    *) rpm -q --qf '%{NAME}-%{VERSION}-%{RELEASE}: %{RSAHEADER:pgpsig}\n' k1drived ;;
esac

step "3. the repository's configuration"
check_repository_files
point_at_site

step "4. the daemon's start at login"
login_enabled

step "5. the daemon and the command line start"
k1drived --version
dbus-run-session -- k1drivectl --version

step "6. k1drive and k1drive-kde, from the repository; the window starts"
install_packages "$(built k1drive)"
if ldconfig -p | grep -q 'libQt6Core\.so'; then
    echo "the k1drive package brought in Qt" >&2
    exit 1
fi
# shellcheck disable=SC2086 # lists of paths
held_by k1drive $window_files
grep -qx 'Exec=/usr/bin/k1drive --background' /etc/xdg/autostart/io.github.kartas39.K1Drive.desktop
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
    dbus-run-session -- timeout 30 k1drive --background >"$home/window.log" 2>&1
rc=$?
set -e
kill "$xvfb"
cat "$home/window.log"
if ! grep -q 'ready, window hidden' "$home/window.log"; then
    echo "the window did not come up (exit $rc)" >&2
    exit 1
fi
objects="/usr/bin/k1drived /usr/bin/k1drivectl /usr/bin/k1drive"
if [ "$kde" = yes ]; then
    install_packages "$(built k1drive-kde)"
    case $family in
        deb) plugins=$(dpkg -L k1drive-kde | grep '\.so$') ;;
        *) plugins=$(rpm -ql k1drive-kde | grep '\.so$') ;;
    esac
    objects="$objects $plugins"
fi

step "7. the programs and plugins find their libraries"
missing=0
for object in $objects; do
    echo "-- $object"
    if ldd -r "$object" 2>&1 | grep -e 'not found' -e 'undefined symbol'; then
        missing=1
    fi
done
[ "$missing" = 0 ] || { echo "a library or a symbol is missing" >&2; exit 1; }

step "8. the packages are removed"
put_back
removed="k1drive k1drived"
[ "$kde" = yes ] && removed="k1drive-kde $removed"
# shellcheck disable=SC2086 # $removed is a list of package names
case $family in
    deb) DEBIAN_FRONTEND=noninteractive apt-get purge -y -q $removed ;;
    suse) zypper -n remove $removed ;;
    fedora) dnf -y remove $removed ;;
esac
# shellcheck disable=SC2086 # lists of paths
gone $daemon_files $window_files $repository_files /usr/share/k1drive /usr/lib/k1drive \
    /etc/systemd/user/default.target.wants/k1drived-login.service

echo
echo "The packages install as from the release page and from the repository, start and are removed on $PRETTY_NAME."
