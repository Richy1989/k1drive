#!/bin/sh
# Checks an AppImage where nothing was built: as root, in a clean container of a release. The
# release workflow's appimage-check job runs it (.github/workflows/release.yml), and a podman
# container runs it the same way locally.
#
#     scripts/check-appimage.sh APPIMAGE
#
# The AppImage runs with --appimage-extract-and-run, since a container has no FUSE, for a user
# whose home is a new folder. A container has no systemd user manager either: a systemctl of this
# check stands for it, as far as AppRun asks it, and runs and stops the installed konedrived as
# the unit does. Dolphin is installed where the release has KDE Frameworks 6, so that the plugins
# are installed and checked; Debian 12 checks the AppImage without it. In order, and the first
# failure stops it:
#
#   1. with /usr/bin/konedrived there, as the package konedrived has it, it installs nothing, and
#      the refusal names that package;
#   2. in a home whose path has characters an Exec= line quotes, the launcher entry starts the
#      installed window all the same;
#   3. it waits while another run holds the lock, then installs the programs, the unit, the D-Bus
#      activation file, the launcher entry, and where Dolphin is the plugins and the env file that
#      shows them to Qt;
#   4. the window it starts comes up, hidden, on a display and a bus of its own (Xvfb,
#      dbus-daemon); the installed konedrived and konedrivectl start (`--version`);
#   5. every program and plugin finds its libraries and their symbols (`ldd -r`);
#   6. run again, it installs nothing, reloads the session's files, and leaves the running service
#      alone;
#   7. a service that runs a program an install replaced is restarted, and not after an install
#      that failed;
#   8. --uninstall refuses while the service has an account;
#   9. --uninstall refuses when the service does not answer;
#  10. --uninstall refuses when the service does not stop, and keeps its activation file;
#  11. with the packages there, --uninstall removes it, account or not;
#  12. --uninstall says which files it could not remove, the activation file among them;
#  13. a run after an --uninstall that left the programs installs the rest again;
#  14. where Dolphin is, a run installs a missing plugin again;
#  15. --uninstall leaves no file of the program: only the window's settings stay.
set -eu

appimage=$(realpath "${1:?usage: $0 APPIMAGE}")

# shellcheck source=/dev/null # the release the container runs
. /etc/os-release
kde=yes
case $ID in
    debian | ubuntu) family=deb ;;
    arch) family=arch ;;
    *) echo "no package manager known for $ID" >&2; exit 2 ;;
esac
[ "$ID" = debian ] && [ "$VERSION_ID" = 12 ] && kde=no

step() {
    echo
    echo "== $*"
}

step "the tools: a session bus, a display, the libraries the window loads, and Dolphin with KDE Frameworks 6"
case $family in
    deb)
        apt-get update -q
        set -- dbus-daemon systemd xvfb procps libxkbcommon0 libxkbcommon-x11-0 libwayland-client0 libx11-6 \
            libx11-xcb1 libxcursor1 libxi6 libfontconfig1 libfreetype6
        [ "$kde" = yes ] && set -- "$@" dolphin
        DEBIAN_FRONTEND=noninteractive apt-get install -y -q --no-install-recommends "$@"
        ;;
    arch)
        set -- dbus xorg-server-xvfb procps-ng libxkbcommon libxkbcommon-x11 wayland libx11 \
            libxcursor libxi fontconfig freetype2
        [ "$kde" = yes ] && set -- "$@" dolphin
        pacman -Syu --noconfirm --needed "$@"
        ;;
esac

home=$(mktemp -d)
runtime=$(mktemp -d)
chmod 700 "$runtime"
export HOME="$home" XDG_RUNTIME_DIR="$runtime" DISPLAY=:99
unset XDG_CONFIG_HOME XDG_DATA_HOME
Xvfb :99 -nolisten tcp >/dev/null 2>&1 &
xvfb=$!
dbus-daemon --session --address="unix:path=$runtime/bus" --nofork >/dev/null 2>&1 &
bus=$!
trap 'pkill -x konedrive || true; pkill -x konedrived || true; kill "$xvfb" "$bus" 2>/dev/null || true' EXIT
export DBUS_SESSION_BUS_ADDRESS="unix:path=$runtime/bus"
for _ in $(seq 50); do
    [ -S /tmp/.X11-unix/X99 ] && [ -S "$runtime/bus" ] && break
    sleep 0.1
done

# The user manager, as AppRun asks it for konedrived.service: show -p MainPID, stop, try-restart,
# and start for this check. A daemon that ended may stay a zombie: AppRun has exited, and a
# container's first process may reap nothing. With $XDG_RUNTIME_DIR/stop-fails, a stop fails.
# Its calls, and busctl's, are listed in $XDG_RUNTIME_DIR/calls.
fake=$(mktemp -d)
# shellcheck disable=SC2016 # expanded when the stand-in runs
printf '#!/bin/sh\necho "busctl $*" >>"$XDG_RUNTIME_DIR/calls"\nexec %s "$@"\n' "$(command -v busctl)" \
    >"$fake/busctl"
cat >"$fake/systemctl" <<'EOF'
#!/bin/sh
echo "systemctl $*" >>"$XDG_RUNTIME_DIR/calls"
running() {
    ps -o pid=,stat= -C konedrived | while read -r pid stat; do
        case $stat in Z*) ;; *) echo "$pid" ;; esac
    done
}
owned() {
    [ "$(busctl --user call org.freedesktop.DBus /org/freedesktop/DBus org.freedesktop.DBus \
        NameHasOwner s org.konedrive.Daemon)" = "b true" ]
}
start() {
    setsid "$HOME/.local/bin/konedrived" >>"$XDG_RUNTIME_DIR/konedrived.log" 2>&1 &
    for _ in $(seq 100); do owned && return 0; sleep 0.1; done
    echo "konedrived did not start" >&2
    return 1
}
stop() {
    [ ! -e "$XDG_RUNTIME_DIR/stop-fails" ] || return 1
    pids=$(running)
    [ -n "$pids" ] || return 0
    # shellcheck disable=SC2086 # a list of process ids
    kill $pids
    while [ -n "$(running)" ]; do sleep 0.1; done
}
case $2 in
    show) pid=$(running); echo "${pid:-0}" ;;
    start) [ -n "$(running)" ] || start ;;
    stop) stop ;;
    try-restart) [ -z "$(running)" ] || { stop && start; } ;;
esac
EOF
chmod +x "$fake/systemctl" "$fake/busctl"
export PATH="$fake:$PATH"
service_pid() {
    systemctl --user show -p MainPID --value konedrived.service
}

programs="$home/.local/bin/konedrived $home/.local/bin/konedrivectl $home/.local/bin/konedrive"
session_files="$home/.config/systemd/user/konedrived.service
$home/.local/share/dbus-1/services/org.konedrive.Daemon.service
$home/.local/share/applications/org.konedrive.KOneDrive.desktop"
plugins="$home/.local/lib64/plugins/kf6/overlayicon/konedriveoverlay.so
$home/.local/lib64/plugins/kf6/kfileitemaction/konedriveactions.so"
plugin_env=$home/.config/plasma-workspace/env/konedrive-dolphin.sh
log=$home/appimage.log

# The AppImage with these arguments, its output and the window's in the log.
run() {
    "$appimage" --appimage-extract-and-run "$@" >"$log" 2>&1
}

# The window the AppImage started comes up, and is quit again.
window_comes_up() {
    for _ in $(seq 300); do
        grep -q 'ready, window hidden' "$log" && break
        sleep 0.1
    done
    pkill -x konedrive || true
    # Until no window runs. One that ended may stay a zombie: AppRun has exited, and a container's
    # first process may reap nothing.
    # shellcheck disable=SC2009 # pgrep finds a zombie too
    while ps -o stat= -C konedrive | grep -qv '^Z'; do sleep 0.1; done
    cat "$log"
    if ! grep -q 'ready, window hidden' "$log"; then
        echo "the window did not come up" >&2
        exit 1
    fi
}

step "1. over the packages, it installs nothing"
touch /usr/bin/konedrived
if run --background; then
    cat "$log"
    echo "it ran with /usr/bin/konedrived there" >&2
    exit 1
fi
rm /usr/bin/konedrived
cat "$log"
if ! grep -q 'remove the package konedrived' "$log"; then
    echo "the refusal does not name the package konedrived" >&2
    exit 1
fi
left=$(find "$home" -mindepth 1 ! -path "$log")
[ -z "$left" ] || { echo "it left files in $home: $left" >&2; exit 1; }

step "2. in a home with characters an Exec= line quotes, the launcher entry starts the window"
odd=$(mktemp -d)
mkdir "$odd/a \"b\" \$c \\d %e & f|g"
(HOME="$odd/a \"b\" \$c \\d %e & f|g" && run --background)
window_comes_up
# Quoted, with ", `, $ and \ escaped and % doubled, as the Desktop Entry spec says.
# shellcheck disable=SC2016 # the line as written, $ included
grep -xF 'Exec="'"$odd"'/a \\"b\\" \\$c \\\\d %%e & f|g/.local/bin/konedrive"' \
    "$odd/a \"b\" \$c \\d %e & f|g/.local/share/applications/org.konedrive.KOneDrive.desktop"
rm -r "$odd"

step "3. it waits while another run holds the lock, then installs"
exec 9>>"$runtime/konedrive-appimage.lock"
flock 9
run --background 9>&- &
installing=$!
sleep 1
if [ -e "$home/.local/bin/konedrivectl" ]; then
    echo "it installed while another run held the lock" >&2
    exit 1
fi
flock -u 9
exec 9>&-
wait "$installing"
# shellcheck disable=SC2086 # lists of paths
for file in $programs $session_files; do
    [ -f "$file" ] || { cat "$log"; echo "$file is not installed" >&2; exit 1; }
done
grep -qx "Exec=$home/.local/bin/konedrive" "$home/.local/share/applications/org.konedrive.KOneDrive.desktop"
for file in $plugins "$plugin_env"; do
    if [ "$kde" = yes ] && [ ! -f "$file" ]; then
        echo "$file is not installed, with Dolphin here" >&2
        exit 1
    elif [ "$kde" = no ] && [ -e "$file" ]; then
        echo "$file is installed, with no Dolphin here" >&2
        exit 1
    fi
done
find "$home/.local" "$home/.config" -type f | sort

step "4. the window comes up, and the programs start"
window_comes_up
"$home/.local/bin/konedrived" --version
"$home/.local/bin/konedrivectl" --version

step "5. the programs and plugins find their libraries"
objects=$programs
[ "$kde" = yes ] && objects="$objects $plugins"
missing=0
for object in $objects; do
    echo "-- $object"
    if ldd -r "$object" 2>&1 | grep -e 'not found' -e 'undefined symbol'; then
        missing=1
    fi
done
[ "$missing" = 0 ] || { echo "a library or a symbol is missing" >&2; exit 1; }

step "6. run again, it installs nothing, reloads the session's files, and leaves the service alone"
systemctl --user start konedrived.service
service=$(service_pid)
installed=$(stat -c %i "$home/.local/bin/konedrived")
rm -f "$runtime/calls"
run --background
window_comes_up
[ "$(stat -c %i "$home/.local/bin/konedrived")" = "$installed" ] || { echo "it installed again" >&2; exit 1; }
[ "$(service_pid)" = "$service" ] || { echo "it restarted the service" >&2; exit 1; }
if ! grep -qx 'systemctl --user daemon-reload' "$runtime/calls" ||
    ! grep -q 'ReloadConfig' "$runtime/calls"; then
    cat "$runtime/calls"
    echo "it did not reload the session's files" >&2
    exit 1
fi

step "7. a service that runs a program an install replaced is restarted, not after a failed install"
# As after an install whose restart failed: a new file of the same version.
cp -p "$home/.local/bin/konedrived" "$home/.local/bin/konedrived.new"
mv "$home/.local/bin/konedrived.new" "$home/.local/bin/konedrived"
# An install that fails, with a file where the launcher's folder goes: the service is left running.
applications=$home/.local/share/applications
mv "$applications/org.konedrive.KOneDrive.desktop" "$runtime/launcher"
rmdir "$applications"
touch "$applications"
if run --background; then
    cat "$log"
    echo "the install did not fail" >&2
    exit 1
fi
window_comes_up
[ "$(service_pid)" = "$service" ] || { echo "it restarted the service after a failed install" >&2; exit 1; }
rm "$applications"
mkdir "$applications"
mv "$runtime/launcher" "$applications/org.konedrive.KOneDrive.desktop"
run --background
window_comes_up
new=$(service_pid)
if [ "$new" = 0 ] || [ "$new" = "$service" ] ||
    [ "$(readlink "/proc/$new/exe")" != "$home/.local/bin/konedrived" ]; then
    echo "the service was not restarted with the installed program" >&2
    exit 1
fi

# --uninstall with these arguments fails, and leaves konedrived.
refuses() {
    if run --uninstall; then
        cat "$log"
        echo "--uninstall removed it $1" >&2
        exit 1
    fi
    cat "$log"
    [ -f "$home/.local/bin/konedrived" ] || { echo "--uninstall refused, and removed konedrived" >&2; exit 1; }
}

step "8. --uninstall refuses while the service has an account"
mkdir -p "$home/.config/konedrive"
printf 'config_version = 2\n\n[[accounts]]\nid = "3f9a1c0e5b7d"\nlabel = "Personal"\n' \
    >"$home/.config/konedrive/config.toml"
systemctl --user try-restart konedrived.service
refuses "with an account connected"
grep -q 'An account is still connected' "$log"

step "9. --uninstall refuses when the service does not answer"
systemctl --user stop konedrived.service
refuses "with the service not answering"
grep -q 'did not say whether an account is still connected' "$log"

step "10. --uninstall refuses when the service does not stop"
rm -r "$home/.config/konedrive"
systemctl --user start konedrived.service
touch "$runtime/stop-fails"
refuses "with the service running"
rm "$runtime/stop-fails"
grep -q 'Its service did not stop' "$log"
[ -f "$home/.local/share/dbus-1/services/org.konedrive.Daemon.service" ] ||
    { echo "--uninstall refused, and removed the activation file" >&2; exit 1; }

# No file of the program is left.
removed() {
    # shellcheck disable=SC2086 # lists of paths
    for file in $programs $session_files $plugins "$plugin_env" "$home/.local/lib64"; do
        [ ! -e "$file" ] || { echo "$file is left" >&2; exit 1; }
    done
}

step "11. with the packages there, --uninstall removes it, account or not"
mkdir -p "$home/.config/konedrive"
printf 'config_version = 2\n\n[[accounts]]\nid = "3f9a1c0e5b7d"\nlabel = "Personal"\n' \
    >"$home/.config/konedrive/config.toml"
systemctl --user try-restart konedrived.service
"$home/.local/bin/konedrivectl" account list | grep -q 3f9a1c0e5b7d ||
    { echo "the service does not have the account" >&2; exit 1; }
touch /usr/bin/konedrived
run --uninstall || { cat "$log"; echo "--uninstall refused with the packages there" >&2; exit 1; }
rm /usr/bin/konedrived
cat "$log"
removed
rm -r "$home/.config/konedrive"
run --background
window_comes_up

step "12. --uninstall says which files it could not remove, the activation file among them"
systemctl --user start konedrived.service
launcher=$home/.local/share/applications/org.konedrive.KOneDrive.desktop
activation=$home/.local/share/dbus-1/services/org.konedrive.Daemon.service
rm "$launcher" "$activation"
mkdir -p "$launcher/in-the-way" "$activation/in-the-way"
if run --uninstall; then
    cat "$log"
    echo "--uninstall said it removed everything" >&2
    exit 1
fi
cat "$log"
grep -q "not removed completely.*$activation.*$launcher" "$log"
[ ! -e "$home/.local/bin/konedrived" ] || { echo "--uninstall left konedrived" >&2; exit 1; }
rm -r "$launcher" "$activation"

step "13. a run after an --uninstall that left the programs installs the rest again"
run --background
window_comes_up
# shellcheck disable=SC2086 # a list of paths
rm $session_files
run --background
window_comes_up
# shellcheck disable=SC2086 # lists of paths
for file in $programs $session_files; do
    [ -f "$file" ] || { echo "$file is not installed again" >&2; exit 1; }
done

step "14. where Dolphin is, a run installs a missing plugin again"
if [ "$kde" = yes ]; then
    overlay=$home/.local/lib64/plugins/kf6/overlayicon/konedriveoverlay.so
    rm "$overlay"
    run --background
    window_comes_up
    [ -f "$overlay" ] || { echo "$overlay is not installed again" >&2; exit 1; }
else
    echo "No Dolphin here."
fi

step "15. --uninstall leaves no file of the program"
systemctl --user start konedrived.service
run --uninstall || { cat "$log"; echo "--uninstall refused" >&2; exit 1; }
cat "$log"
removed
echo "Left in the home folder besides caches, the window's settings:"
find "$home" -type f ! -path "$log" ! -path "$home/.cache/*" | sort

echo
echo "The AppImage installs, starts and is removed on $PRETTY_NAME."
