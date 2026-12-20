#!/bin/bash
# The daemon's secret store against KWallet itself, the program of it that serves the Secret
# Service in Plasma: crates/k1drived/src/account/secret/tests/kwallet.rs.
#
#     tests/kwallet/run.sh [--vm] [the test binary of k1drived's library]
#
# Without a binary it builds the test binary as the workspace's tests are built. Needs dbus-daemon
# and KWallet: ksecretd, which serves the Secret Service since KDE Frameworks 6.14, or kwalletd6 or
# kwalletd5, which did before. The session bus is the test's own and starts no program, no system
# bus is reached, and the wallet, its configuration and the home are in a temporary directory.
#
# On a machine of one's own, run it with --vm: in a virtme-ng guest, which has the machine's
# programs but can write to none of its files, and reaches no bus and no wallet of it.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
tests=account::secret::tests::kwallet::
vm=
if [ "${1:-}" = --vm ]; then
    vm=yes
    shift
fi
if [ $# -gt 0 ]; then
    binary=$(realpath "$1")
else
    binary=$(cd "$here/../.." && cargo test --locked --workspace --all-features --exclude k1drive-window --lib --no-run --message-format=json \
        | sed -n 's/.*"executable":"\([^"]*\/k1drived-[^"]*\)".*/\1/p' | tail -1)
fi
[ -x "$binary" ] || { echo "there is no test binary of k1drived's library: '$binary'"; exit 1; }

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

if [ -n "$vm" ]; then
    vng --run --user "$(id -un)" --memory 4G --exec "'$here/run.sh' '$binary'" < /dev/null 2>&1 | tr -d '\r' | tee "$work/said"
    grep -q '^test result: ok. [1-9][0-9]* passed' "$work/said"
    exit
fi

# A session bus that starts no program: the session bus's settings without its service
# directories.
cat > "$work/bus.conf" <<'BUS'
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

# What KWallet says goes to the output, not to the machine's journal.
mkdir -m 700 "$work/home" "$work/run"
# Where there is ksecretd, kwalletd6 is its client only.
kwallet=$(command -v ksecretd || command -v kwalletd6 || command -v kwalletd5) || { echo "there is no KWallet here"; exit 1; }
env -u DISPLAY -u WAYLAND_DISPLAY \
    HOME="$work/home" XDG_RUNTIME_DIR="$work/run" XDG_DATA_HOME="$work/home/data" \
    XDG_CONFIG_HOME="$work/home/config" XDG_CACHE_HOME="$work/home/cache" XDG_STATE_HOME="$work/home/state" \
    DBUS_SYSTEM_BUS_ADDRESS="unix:path=$work/no-system-bus" QT_QPA_PLATFORM=offscreen QT_FORCE_STDERR_LOGGING=1 K1DRIVE_TEST_KWALLET="$kwallet" \
    dbus-run-session --config-file="$work/bus.conf" -- "$binary" --ignored --test-threads=1 "$tests" | tee "$work/said"
# A name that matches no test passes too.
grep -q '^test result: ok. [1-9][0-9]* passed' "$work/said"
