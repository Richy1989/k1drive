#!/bin/sh
# Removes what scripts/dev-install.sh installed for the current user, as
# yourself: no root. Run it before installing the RPM packages, whose files
# the ones under ~/.local and ~/.config would otherwise override
# (docs/developing.md, "Switching from the developer install to the packages").
#
# It stops the daemon, removes exactly the files dev-install.sh puts in place,
# and reloads the user's systemd and D-Bus. It never touches your settings
# (~/.config/k1drive/config.toml), the tree store and activity log
# (~/.local/state/k1drive), the refresh token in KWallet, or the sync folder:
# the packaged daemon picks them up where this one left them.
set -eu

# The same locations as dev-install.sh.
prefix="$HOME/.local"
config_home="${XDG_CONFIG_HOME:-$HOME/.config}"
data_home="${XDG_DATA_HOME:-$HOME/.local/share}"

remove() {
    if [ -e "$1" ] || [ -L "$1" ]; then
        rm -f "$1"
        echo "removed $1"
    fi
}

# Disabled first, while their unit files are there to say what to disable (the
# daemon in case it was enabled by hand; dev-install.sh enables its start at
# login). No call starts it again once the bus has forgotten its activation file;
# then it is stopped, and only then are the other files removed.
systemctl --user disable k1drived.service k1drived-login.service 2>/dev/null || true
remove "$data_home/dbus-1/services/io.github.kartas39.K1Drive.Daemon.service"
busctl --user call org.freedesktop.DBus /org/freedesktop/DBus org.freedesktop.DBus ReloadConfig >/dev/null || true
systemctl --user stop k1drived.service 2>/dev/null || true

remove "$prefix/bin/k1drived"
remove "$prefix/bin/k1drivectl"
remove "$prefix/bin/k1drive"
remove "$config_home/systemd/user/k1drived.service"
remove "$data_home/systemd/user/k1drived-login.service"
remove "$data_home/applications/io.github.kartas39.K1Drive.desktop"
remove "$config_home/autostart/io.github.kartas39.K1Drive.desktop"
for size in scalable 16x16 22x22 24x24; do
    remove "$data_home/icons/hicolor/$size/apps/io.github.kartas39.K1Drive.svg"
done

systemctl --user daemon-reload || true

# Not dev-install.sh's, so only pointed out: the Dolphin plugins installed for
# this user by hand (docs/developing.md, "The Dolphin plugins"), which would be loaded
# instead of the k1drive-kde package's.
for plugin in "$prefix/lib64/plugins/kf6/overlayicon/k1driveoverlay.so" \
        "$prefix/lib64/plugins/kf6/kfileitemaction/k1driveactions.so" \
        "$config_home/plasma-workspace/env/k1drive-dolphin.sh"; do
    if [ -e "$plugin" ]; then
        echo "note: $plugin is from the per-user Dolphin install; remove it by hand if the"
        echo "k1drive-kde package is to provide the plugins."
    fi
done

if pgrep -u "$(id -u)" -x k1drive >/dev/null 2>&1; then
    echo "note: the K1Drive window is still running from the removed program: quit it from"
    echo "its tray icon, and start it again from the launcher once the package is installed."
fi

echo "The developer install is removed. Your settings, the tree store and the sync folder are"
echo "as they were."
