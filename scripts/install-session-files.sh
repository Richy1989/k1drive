#!/bin/sh
# Installs the files the user's session starts the programs by, for a package whose programs are
# in /usr/bin, under the directory DESTDIR (a package's root):
#
#     scripts/install-session-files.sh DESTDIR
#
#   - the user unit:             /usr/lib/systemd/user/k1drived.service
#   - the start at login:        /usr/lib/systemd/user/k1drived-login.service
#   - the D-Bus activation file: /usr/share/dbus-1/services/io.github.kartas39.K1Drive.Daemon.service
#   - the launcher entry:        /usr/share/applications/io.github.kartas39.K1Drive.desktop
#   - the window's start at login: /etc/xdg/autostart/io.github.kartas39.K1Drive.desktop
#   - the icon:                  /usr/share/icons/hicolor/{scalable,16x16,22x22,24x24}/apps/io.github.kartas39.K1Drive.svg
#
# The RPM's %install (packaging/rpm/k1drive.spec) and scripts/build-deb.sh both use it, so that
# every package holds the same files. Those in packaging/ are the developer install's, which runs
# the programs from ~/.local/bin: each path is rewritten to /usr/bin, and the script stops if a line
# it expects has changed, so the two installs keep one set of files and cannot drift apart silently.
set -eu

destdir=${1:?usage: $0 DESTDIR}
source=$(cd "$(dirname "$0")/.." && pwd)/packaging

units=$destdir/usr/lib/systemd/user
unit=$units/k1drived.service
activation=$destdir/usr/share/dbus-1/services/io.github.kartas39.K1Drive.Daemon.service
launcher=$destdir/usr/share/applications/io.github.kartas39.K1Drive.desktop
autostart=$destdir/etc/xdg/autostart/io.github.kartas39.K1Drive.desktop
icons=$destdir/usr/share/icons/hicolor
mkdir -p "$units" "$(dirname "$activation")" "$(dirname "$launcher")" "$(dirname "$autostart")"

sed 's|^ExecStart=%h/\.local/bin/k1drived$|ExecStart=/usr/bin/k1drived|' \
    "$source/systemd/k1drived.service" >"$unit"
grep -qx 'ExecStart=/usr/bin/k1drived' "$unit"
install -m 0644 "$source/systemd/k1drived-login.service" "$units/k1drived-login.service"

sed 's|^Exec=/bin/false$|Exec=/usr/bin/k1drived|' \
    "$source/dbus/io.github.kartas39.K1Drive.Daemon.service" >"$activation"
grep -qx 'Exec=/usr/bin/k1drived' "$activation"

sed 's|^Exec=k1drive$|Exec=/usr/bin/k1drive|' \
    "$source/applications/io.github.kartas39.K1Drive.desktop" >"$launcher"
grep -qx 'Exec=/usr/bin/k1drive' "$launcher"

sed 's|^Exec=k1drive --background$|Exec=/usr/bin/k1drive --background|' \
    "$source/autostart/io.github.kartas39.K1Drive.desktop" >"$autostart"
grep -qx 'Exec=/usr/bin/k1drive --background' "$autostart"

chmod 0644 "$unit" "$activation" "$launcher" "$autostart"

install -Dm 0644 "$source/icons/k1drive.svg" "$icons/scalable/apps/io.github.kartas39.K1Drive.svg"
for size in 16x16 22x22 24x24; do
    install -Dm 0644 "$source/icons/k1drive-small.svg" "$icons/$size/apps/io.github.kartas39.K1Drive.svg"
done
