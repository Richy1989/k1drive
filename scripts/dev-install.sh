#!/bin/sh
# Builds everything and installs it for the current user under ~/.local: a development
# build, with the dev-tools feature — the token export (`konedrivectl dev
# export-access-token`, `org.konedrive.TokenExport`) that the stress tests and the test-account
# harness need. The released package has neither. The daemon needs `fusermount3` (fuse3); the
# window builds against fontconfig and freetype (`fontconfig-devel`, `freetype-devel`).
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
prefix="$HOME/.local"
config_home="${XDG_CONFIG_HOME:-$HOME/.config}"
data_home="${XDG_DATA_HOME:-$HOME/.local/share}"

cargo build --release --manifest-path "$root/Cargo.toml" -p konedrived -p konedrivectl \
    --features dev-tools
install -Dm755 "$root/target/release/konedrived" "$prefix/bin/konedrived"
install -Dm755 "$root/target/release/konedrivectl" "$prefix/bin/konedrivectl"
install -Dm644 "$root/packaging/systemd/konedrived.service" "$config_home/systemd/user/konedrived.service"
install -Dm644 "$root/packaging/dbus/org.konedrive.Daemon.service" "$data_home/dbus-1/services/org.konedrive.Daemon.service"

# The window.
cargo build --release --manifest-path "$root/Cargo.toml" -p konedrive-window
install -Dm755 "$root/target/release/konedrive" "$prefix/bin/konedrive"
launcher="$data_home/applications/org.konedrive.KOneDrive.desktop"
mkdir -p "$(dirname "$launcher")"
sed "s|^Exec=konedrive\$|Exec=$prefix/bin/konedrive|" "$root/packaging/applications/org.konedrive.KOneDrive.desktop" >"$launcher"
grep -qxF "Exec=$prefix/bin/konedrive" "$launcher"

systemctl --user daemon-reload
busctl --user call org.freedesktop.DBus /org/freedesktop/DBus org.freedesktop.DBus ReloadConfig >/dev/null
systemctl --user try-restart konedrived.service

echo "Installed. Open KOneDrive from the application launcher, or run: $prefix/bin/konedrive"
