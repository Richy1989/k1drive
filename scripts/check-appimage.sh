#!/bin/sh
# Checks an AppImage where nothing was built: as root, in a clean container of a release. The
# release workflow's appimage-check job runs it (.github/workflows/release.yml), and a podman
# container runs it the same way locally.
#
#     scripts/check-appimage.sh APPIMAGE
#
# The AppImage runs with --appimage-extract-and-run, since a container has no FUSE, for a user
# whose home is a new folder. A container has no systemd user manager either: a systemctl of this
# check stands for it, as far as AppRun asks it, and runs and stops the installed k1drived as
# the unit does. Dolphin is installed where the release has KDE Frameworks 6, so that the plugins
# are installed and checked; Debian 12 checks the AppImage without it. In order, and the first
# failure stops it:
#
#   1. with /usr/bin/k1drived there, as the package k1drived has it, it installs nothing, and
#      the refusal names that package;
#   2. in a home whose path has characters an Exec= line quotes, the launcher entry starts the
#      installed window all the same;
#   3. it waits while another run holds the lock, then installs the programs, the units (the
#      daemon's start at login in the data folder's), the D-Bus activation file, the launcher
#      entry, the window's start at login with the installed program, the icon, and where Dolphin
#      is the plugins and the env file that shows them to Qt; and it enables the daemon's start at
#      login;
#   4. the window it starts comes up, hidden, on a display and a bus of its own (Xvfb,
#      dbus-daemon); the installed k1drived and k1drivectl start (`--version`);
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
#  15. the window's start at login, turned off by Hidden=true or by GNOME's key, stays off when a
#      run writes its entry again;
#  16. the daemon's start at login, masked as the user guide says, stays masked when a run installs
#      again;
#  17. --uninstall leaves no file of the program, and disables the daemon's start at login: only
#      the window's settings stay.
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
trap 'pkill -x k1drive || true; pkill -x k1drived || true; kill "$xvfb" "$bus" 2>/dev/null || true' EXIT
export DBUS_SESSION_BUS_ADDRESS="unix:path=$runtime/bus"
for _ in $(seq 50); do
    [ -S /tmp/.X11-unix/X99 ] && [ -S "$runtime/bus" ] && break
    sleep 0.1
done

# The user manager, as AppRun asks it for k1drived.service: show -p MainPID, stop, try-restart,
# and start for this check; is-enabled says masked for a unit `systemctl mask` would have masked,
# a link to /dev/null in the config folder's units; enable and disable change nothing here. A daemon that ended may stay a zombie: AppRun has exited, and a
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
    ps -o pid=,stat= -C k1drived | while read -r pid stat; do
        case $stat in Z*) ;; *) echo "$pid" ;; esac
    done
}
owned() {
    [ "$(busctl --user call org.freedesktop.DBus /org/freedesktop/DBus org.freedesktop.DBus \
        NameHasOwner s io.github.kartas39.K1Drive.Daemon)" = "b true" ]
}
start() {
    setsid "$HOME/.local/bin/k1drived" >>"$XDG_RUNTIME_DIR/k1drived.log" 2>&1 &
    for _ in $(seq 100); do owned && return 0; sleep 0.1; done
    echo "k1drived did not start" >&2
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
    is-enabled)
        if [ "$(readlink "$HOME/.config/systemd/user/$3")" = /dev/null ]; then echo masked; else echo disabled; fi
        ;;
esac
EOF
chmod +x "$fake/systemctl" "$fake/busctl"
export PATH="$fake:$PATH"
service_pid() {
    systemctl --user show -p MainPID --value k1drived.service
}

programs="$home/.local/bin/k1drived $home/.local/bin/k1drivectl $home/.local/bin/k1drive"
autostart=$home/.config/autostart/io.github.kartas39.K1Drive.desktop
session_files="$home/.config/systemd/user/k1drived.service
$home/.local/share/systemd/user/k1drived-login.service
$home/.local/share/dbus-1/services/io.github.kartas39.K1Drive.Daemon.service
$home/.local/share/applications/io.github.kartas39.K1Drive.desktop
$autostart
$home/.local/share/icons/hicolor/scalable/apps/io.github.kartas39.K1Drive.svg
$home/.local/share/icons/hicolor/16x16/apps/io.github.kartas39.K1Drive.svg
$home/.local/share/icons/hicolor/22x22/apps/io.github.kartas39.K1Drive.svg
$home/.local/share/icons/hicolor/24x24/apps/io.github.kartas39.K1Drive.svg"
plugins="$home/.local/lib64/plugins/kf6/overlayicon/k1driveoverlay.so
$home/.local/lib64/plugins/kf6/kfileitemaction/k1driveactions.so"
plugin_env=$home/.config/plasma-workspace/env/k1drive-dolphin.sh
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
    pkill -x k1drive || true
    # Until no window runs. One that ended may stay a zombie: AppRun has exited, and a container's
    # first process may reap nothing.
    # shellcheck disable=SC2009 # pgrep finds a zombie too
    while ps -o stat= -C k1drive | grep -qv '^Z'; do sleep 0.1; done
    cat "$log"
    if ! grep -q 'ready, window hidden' "$log"; then
        echo "the window did not come up" >&2
        exit 1
    fi
}

step "1. over the packages, it installs nothing"
touch /usr/bin/k1drived
if run --background; then
    cat "$log"
    echo "it ran with /usr/bin/k1drived there" >&2
    exit 1
fi
rm /usr/bin/k1drived
cat "$log"
if ! grep -q 'remove the package k1drived' "$log"; then
    echo "the refusal does not name the package k1drived" >&2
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
grep -xF 'Exec="'"$odd"'/a \\"b\\" \\$c \\\\d %%e & f|g/.local/bin/k1drive"' \
    "$odd/a \"b\" \$c \\d %e & f|g/.local/share/applications/io.github.kartas39.K1Drive.desktop"
rm -r "$odd"

step "3. it waits while another run holds the lock, then installs"
exec 9>>"$runtime/k1drive-appimage.lock"
flock 9
run --background 9>&- &
installing=$!
sleep 1
if [ -e "$home/.local/bin/k1drivectl" ]; then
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
grep -qx "Exec=$home/.local/bin/k1drive" "$home/.local/share/applications/io.github.kartas39.K1Drive.desktop"
grep -qx "Exec=$home/.local/bin/k1drive --background" "$autostart"
if grep -qx 'Hidden=true' "$autostart"; then
    echo "the window's start at login is turned off at the first install" >&2
    exit 1
fi
grep -qx 'systemctl --user enable k1drived-login.service' "$runtime/calls" ||
    { cat "$runtime/calls"; echo "the daemon's start at login is not enabled" >&2; exit 1; }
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
"$home/.local/bin/k1drived" --version
"$home/.local/bin/k1drivectl" --version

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
systemctl --user start k1drived.service
service=$(service_pid)
installed=$(stat -c %i "$home/.local/bin/k1drived")
rm -f "$runtime/calls"
run --background
window_comes_up
[ "$(stat -c %i "$home/.local/bin/k1drived")" = "$installed" ] || { echo "it installed again" >&2; exit 1; }
[ "$(service_pid)" = "$service" ] || { echo "it restarted the service" >&2; exit 1; }
if ! grep -qx 'systemctl --user daemon-reload' "$runtime/calls" ||
    ! grep -q 'ReloadConfig' "$runtime/calls"; then
    cat "$runtime/calls"
    echo "it did not reload the session's files" >&2
    exit 1
fi

step "7. a service that runs a program an install replaced is restarted, not after a failed install"
# As after an install whose restart failed: a new file of the same version.
cp -p "$home/.local/bin/k1drived" "$home/.local/bin/k1drived.new"
mv "$home/.local/bin/k1drived.new" "$home/.local/bin/k1drived"
# An install that fails, with a file where the launcher's folder goes: the service is left running.
applications=$home/.local/share/applications
mv "$applications/io.github.kartas39.K1Drive.desktop" "$runtime/launcher"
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
mv "$runtime/launcher" "$applications/io.github.kartas39.K1Drive.desktop"
run --background
window_comes_up
new=$(service_pid)
if [ "$new" = 0 ] || [ "$new" = "$service" ] ||
    [ "$(readlink "/proc/$new/exe")" != "$home/.local/bin/k1drived" ]; then
    echo "the service was not restarted with the installed program" >&2
    exit 1
fi

# --uninstall with these arguments fails, and leaves k1drived.
refuses() {
    if run --uninstall; then
        cat "$log"
        echo "--uninstall removed it $1" >&2
        exit 1
    fi
    cat "$log"
    [ -f "$home/.local/bin/k1drived" ] || { echo "--uninstall refused, and removed k1drived" >&2; exit 1; }
}

step "8. --uninstall refuses while the service has an account"
mkdir -p "$home/.config/k1drive"
printf '[[accounts]]\nid = "3f9a1c0e5b7d"\nlabel = "Personal"\nmode = "read-only"\nservice = "onedrive"\n' \
    >"$home/.config/k1drive/config.toml"
systemctl --user try-restart k1drived.service
refuses "with an account connected"
grep -q 'An account is still connected' "$log"

step "9. --uninstall refuses when the service does not answer"
systemctl --user stop k1drived.service
refuses "with the service not answering"
grep -q 'did not say whether an account is still connected' "$log"

step "10. --uninstall refuses when the service does not stop"
rm -r "$home/.config/k1drive"
systemctl --user start k1drived.service
touch "$runtime/stop-fails"
refuses "with the service running"
rm "$runtime/stop-fails"
grep -q 'Its service did not stop' "$log"
[ -f "$home/.local/share/dbus-1/services/io.github.kartas39.K1Drive.Daemon.service" ] ||
    { echo "--uninstall refused, and removed the activation file" >&2; exit 1; }

# No file of the program is left.
removed() {
    # shellcheck disable=SC2086 # lists of paths
    for file in $programs $session_files $plugins "$plugin_env" "$home/.local/lib64"; do
        [ ! -e "$file" ] || { echo "$file is left" >&2; exit 1; }
    done
}

step "11. with the packages there, --uninstall removes it, account or not"
mkdir -p "$home/.config/k1drive"
printf '[[accounts]]\nid = "3f9a1c0e5b7d"\nlabel = "Personal"\nmode = "read-only"\nservice = "onedrive"\n' \
    >"$home/.config/k1drive/config.toml"
systemctl --user try-restart k1drived.service
"$home/.local/bin/k1drivectl" account list | grep -q 3f9a1c0e5b7d ||
    { echo "the service does not have the account" >&2; exit 1; }
touch /usr/bin/k1drived
run --uninstall || { cat "$log"; echo "--uninstall refused with the packages there" >&2; exit 1; }
rm /usr/bin/k1drived
cat "$log"
removed
rm -r "$home/.config/k1drive"
run --background
window_comes_up

step "12. --uninstall says which files it could not remove, the activation file among them"
systemctl --user start k1drived.service
launcher=$home/.local/share/applications/io.github.kartas39.K1Drive.desktop
activation=$home/.local/share/dbus-1/services/io.github.kartas39.K1Drive.Daemon.service
rm "$launcher" "$activation"
mkdir -p "$launcher/in-the-way" "$activation/in-the-way"
if run --uninstall; then
    cat "$log"
    echo "--uninstall said it removed everything" >&2
    exit 1
fi
cat "$log"
grep -q "not removed completely.*$activation.*$launcher" "$log"
[ ! -e "$home/.local/bin/k1drived" ] || { echo "--uninstall left k1drived" >&2; exit 1; }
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
    overlay=$home/.local/lib64/plugins/kf6/overlayicon/k1driveoverlay.so
    rm "$overlay"
    run --background
    window_comes_up
    [ -f "$overlay" ] || { echo "$overlay is not installed again" >&2; exit 1; }
else
    echo "No Dolphin here."
fi

step "15. the window's start at login, turned off, stays off when a run writes its entry again"
# As the window's switch turns it off.
sed -i '/^\[Desktop Entry\]$/a Hidden=true' "$autostart"
rm "$home/.local/share/applications/io.github.kartas39.K1Drive.desktop"
run --background
window_comes_up
[ -f "$home/.local/share/applications/io.github.kartas39.K1Drive.desktop" ] ||
    { echo "the run did not install again" >&2; exit 1; }
cat "$autostart"
grep -qx 'Hidden=true' "$autostart" || { echo "the window's start at login is on again" >&2; exit 1; }
grep -qx "Exec=$home/.local/bin/k1drive --background" "$autostart"
# As GNOME's own settings may turn it off.
printf '[Desktop Entry]\nX-GNOME-Autostart-enabled=false\n' >"$autostart"
rm "$home/.local/share/applications/io.github.kartas39.K1Drive.desktop"
run --background
window_comes_up
grep -qx 'Hidden=true' "$autostart" ||
    { cat "$autostart"; echo "the window's start at login, turned off by GNOME's key, is on again" >&2; exit 1; }

step "16. the daemon's start at login, masked, stays masked when a run installs again"
# As `systemctl --user mask k1drived-login.service` masks it.
mask=$home/.config/systemd/user/k1drived-login.service
ln -s /dev/null "$mask"
rm "$home/.local/share/applications/io.github.kartas39.K1Drive.desktop"
rm -f "$runtime/calls"
run --background
window_comes_up
[ -f "$home/.local/share/applications/io.github.kartas39.K1Drive.desktop" ] ||
    { echo "the run did not install again" >&2; exit 1; }
if grep -q '^systemctl --user enable' "$runtime/calls"; then
    cat "$runtime/calls"
    echo "a masked start at login was enabled again" >&2
    exit 1
fi
[ "$(readlink "$mask")" = /dev/null ] || { echo "the mask is gone" >&2; exit 1; }
# As `systemctl --user unmask` takes it off.
rm "$mask"

step "17. --uninstall leaves no file of the program"
systemctl --user start k1drived.service
rm -f "$runtime/calls"
run --uninstall || { cat "$log"; echo "--uninstall refused" >&2; exit 1; }
cat "$log"
removed
grep -q '^systemctl --user disable .*k1drived-login.service' "$runtime/calls" ||
    { cat "$runtime/calls"; echo "the daemon's start at login is not disabled" >&2; exit 1; }
echo "Left in the home folder besides caches, the window's settings:"
find "$home" -type f ! -path "$log" ! -path "$home/.cache/*" | sort

echo
echo "The AppImage installs, starts and is removed on $PRETTY_NAME."
