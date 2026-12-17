#!/bin/sh
# Builds everything and installs it for the current user under ~/.local: a development
# build, with the dev-tools feature — the token export (`k1drivectl dev
# export-access-token`, `io.github.kartas39.K1Drive.TokenExport`) that the stress tests and the test-account
# harness need. The released package has neither. The daemon needs `fusermount3` (fuse3); the
# window builds against fontconfig and freetype (`fontconfig-devel`, `freetype-devel`).
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
prefix="$HOME/.local"
config_home="${XDG_CONFIG_HOME:-$HOME/.config}"
data_home="${XDG_DATA_HOME:-$HOME/.local/share}"

cargo build --release --manifest-path "$root/Cargo.toml" -p k1drived -p k1drivectl \
    --features dev-tools
install -Dm755 "$root/target/release/k1drived" "$prefix/bin/k1drived"
install -Dm755 "$root/target/release/k1drivectl" "$prefix/bin/k1drivectl"
install -Dm644 "$root/packaging/systemd/k1drived.service" "$config_home/systemd/user/k1drived.service"
# The daemon's start at login, which starts it where there is an account, in the data folder's
# units, so that `systemctl --user mask` can turn it off; a mask stays.
install -Dm644 "$root/packaging/systemd/k1drived-login.service" "$data_home/systemd/user/k1drived-login.service"
case $(systemctl --user is-enabled k1drived-login.service 2>/dev/null) in
    masked*) ;;
    *) systemctl --user enable k1drived-login.service ;;
esac
install -Dm644 "$root/packaging/dbus/io.github.kartas39.K1Drive.Daemon.service" "$data_home/dbus-1/services/io.github.kartas39.K1Drive.Daemon.service"

# The window.
cargo build --release --manifest-path "$root/Cargo.toml" -p k1drive-window
install -Dm755 "$root/target/release/k1drive" "$prefix/bin/k1drive"
launcher="$data_home/applications/io.github.kartas39.K1Drive.desktop"
mkdir -p "$(dirname "$launcher")"
sed "s|^Exec=k1drive\$|Exec=$prefix/bin/k1drive|" "$root/packaging/applications/io.github.kartas39.K1Drive.desktop" >"$launcher"
grep -qxF "Exec=$prefix/bin/k1drive" "$launcher"
# The window's start at login, turned off (Hidden=true) where it was turned off: Hidden=true, as
# the window writes it, or GNOME's X-GNOME-Autostart-enabled=false.
autostart="$config_home/autostart/io.github.kartas39.K1Drive.desktop"
hidden=
grep -qx -e 'Hidden=true' -e 'X-GNOME-Autostart-enabled=false' "$autostart" 2>/dev/null &&
    hidden='/^\[Desktop Entry\]$/a Hidden=true'
mkdir -p "$(dirname "$autostart")"
sed -e "s|^Exec=k1drive --background\$|Exec=$prefix/bin/k1drive --background|" -e "$hidden" \
    "$root/packaging/autostart/io.github.kartas39.K1Drive.desktop" >"$autostart.new"
grep -qxF "Exec=$prefix/bin/k1drive --background" "$autostart.new"
mv -f "$autostart.new" "$autostart"
# The icon of the launcher, the window's start at login and the notifications.
icons="$data_home/icons/hicolor"
install -Dm644 "$root/packaging/icons/k1drive.svg" "$icons/scalable/apps/io.github.kartas39.K1Drive.svg"
for size in 16x16 22x22 24x24; do
    install -Dm644 "$root/packaging/icons/k1drive-small.svg" "$icons/$size/apps/io.github.kartas39.K1Drive.svg"
done

systemctl --user daemon-reload
busctl --user call org.freedesktop.DBus /org/freedesktop/DBus org.freedesktop.DBus ReloadConfig >/dev/null
systemctl --user try-restart k1drived.service

echo "Installed. Open K1Drive from the application launcher, or run: $prefix/bin/k1drive"
