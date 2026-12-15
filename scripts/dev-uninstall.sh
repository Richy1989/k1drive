#!/bin/sh
# Removes what scripts/dev-install.sh installed for the current user, as
# yourself: no root. Run it before installing the RPM packages, whose files
# the ones under ~/.local and ~/.config would otherwise override
# (docs/developing.md, "Switching from the developer install to the packages").
#
# It stops the daemon, removes exactly the files dev-install.sh puts in place,
# and reloads the user's systemd and D-Bus. It never touches your settings
# (~/.config/konedrive/config.toml), the tree store and activity log
# (~/.local/state/konedrive), the refresh token in KWallet, or the sync folder:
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

# Disabled first, while its unit file is there to say what to disable (in case
# it was enabled by hand; dev-install.sh does not). No call starts it again once
# the bus has forgotten its activation file; then it is stopped while its
# program is there, which the unit's ExecStopPost runs, and only then are the
# other files removed.
systemctl --user disable konedrived.service 2>/dev/null || true
remove "$data_home/dbus-1/services/org.konedrive.Daemon.service"
busctl --user call org.freedesktop.DBus /org/freedesktop/DBus org.freedesktop.DBus ReloadConfig >/dev/null || true
systemctl --user stop konedrived.service 2>/dev/null || true

remove "$prefix/bin/konedrived"
remove "$prefix/bin/konedrivectl"
remove "$prefix/bin/konedrive"
remove "$config_home/systemd/user/konedrived.service"
remove "$data_home/applications/org.konedrive.KOneDrive.desktop"

systemctl --user daemon-reload || true

# Not dev-install.sh's, so only pointed out: the Dolphin plugins installed for
# this user by hand (docs/developing.md, "The Dolphin plugins"), which would be loaded
# instead of the konedrive-kde package's.
for plugin in "$prefix/lib64/plugins/kf6/overlayicon/konedriveoverlay.so" \
        "$prefix/lib64/plugins/kf6/kfileitemaction/konedriveactions.so" \
        "$config_home/plasma-workspace/env/konedrive-dolphin.sh"; do
    if [ -e "$plugin" ]; then
        echo "note: $plugin is from the per-user Dolphin install; remove it by hand if the"
        echo "konedrive-kde package is to provide the plugins."
    fi
done

if pgrep -u "$(id -u)" -x konedrive >/dev/null 2>&1; then
    echo "note: the KOneDrive window is still running from the removed program: quit it from"
    echo "its tray icon, and start it again from the launcher once the package is installed."
fi

echo "The developer install is removed. Your settings, the tree store and the sync folder are"
echo "as they were."
