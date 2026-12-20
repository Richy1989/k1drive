#!/bin/bash
# The daemon's secret store against GNOME Keyring itself, with the keyring's rare fault on a
# program's first call (late_registration.c) made to happen every time:
# crates/k1drived/src/account/secret/tests/gnome_keyring.rs.
#
#     tests/gnome-keyring/run.sh [the test binary of k1drived's library]
#
# Without an argument it builds the test binary as the workspace's tests are built. Needs
# gnome-keyring, dbus-daemon, a C compiler, pkg-config and GLib's headers. Nothing of the
# machine's is touched: the session bus is the test's own and starts no program, and the keyring's
# files are in a temporary directory. The tests' workflow runs it on its runner; on a machine of
# one's own, a container of Ubuntu 26.04 has the same versions.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
test=account::secret::tests::gnome_keyring::every_operation_passes_a_gnome_keyring_that_registers_its_clients_late
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# shellcheck disable=SC2046 # pkg-config's flags are words.
cc -shared -fPIC -O2 -Wall -Werror -o "$work/late_registration.so" "$here/late_registration.c" $(pkg-config --cflags --libs glib-2.0) -ldl

# A session bus that starts no program: the session bus's settings without its service
# directories.
cat >"$work/bus.conf" <<'BUS'
<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:tmpdir=/tmp</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
BUS

if [ $# -gt 0 ]; then
    run=("$1")
else
    cd "$here/../.."
    run=(cargo test --locked --workspace --all-features --exclude k1drive-window --lib --)
fi
dbus-run-session --config-file="$work/bus.conf" -- \
    env K1DRIVE_TEST_LATE_REGISTRATION="$work/late_registration.so" "${run[@]}" --ignored --exact "$test" | tee "$work/said"
# A name that matches no test passes too.
grep -q '^test result: ok. 1 passed' "$work/said"
