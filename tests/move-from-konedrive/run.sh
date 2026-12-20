#!/bin/bash
# The tests of the move from KOneDrive, packaging/move-from-konedrive/move-from-konedrive
# (docs/design/packaging.md §8): a test for each case of each of its steps, each on a home of its
# own, with the script run by sh as its unit runs it.
#
#     tests/move-from-konedrive/run.sh
#
# Needs attr, libsecret's secret-tool, gnome-keyring, dbus-daemon and python3, and a temporary
# directory whose file system takes user attributes (TMPDIR; tmpfs does from Linux 6.6). The
# Secret Service is GNOME Keyring on a session bus of the test's own, which starts nothing by
# itself. The programs that reach out of the test's home are stand-ins in a directory first on
# PATH: systemctl, pgrep, pkill, findmnt and fusermount3 do what a case says and write down how
# they were called, busctl fails a search of the wallet where a case says so and writes down the
# errors of its calls, and sleep waits a moment, so that the script's waits take no time. Nothing
# of the machine's is touched: the release workflow's runner and a container run it alike.
set -u

here=$(cd "$(dirname "$0")" && pwd)
script=$here/../../packaging/move-from-konedrive/move-from-konedrive
work=$(mktemp -d)
pids=()
cleanup() {
    # A wallet writes its keyrings until it ends.
    [ "${#pids[@]}" = 0 ] || { kill "${pids[@]}"; wait "${pids[@]}"; } 2>/dev/null
    chmod -R u+w "$work"
    rm -rf "$work"
}
trap cleanup EXIT

if ! setfattr -n user.k1drive.test -v 1 "$work" 2>/dev/null; then
    echo "$work takes no user attributes: set TMPDIR to a directory whose file system does" >&2
    exit 2
fi

# The stand-ins. Each case's directory holds what they read: running (a process name a line),
# mounts (a path a line), search-fails, and calls, where they write. A dead mount hides what is
# under it: the folder's entries are at <path>.under-the-mount until fusermount3 takes it off.
bin=$work/bin
mkdir -p "$bin"
cat >"$bin/systemctl" <<'EOF'
#!/bin/sh
echo "systemctl $*" >>"$K1DRIVE_TEST_MOVE_CASE/calls"
EOF
cat >"$bin/pgrep" <<'EOF'
#!/bin/sh
for name; do :; done
grep -qx -- "$name" "$K1DRIVE_TEST_MOVE_CASE/running" 2>/dev/null
EOF
cat >"$bin/pkill" <<'EOF'
#!/bin/sh
echo "pkill $*" >>"$K1DRIVE_TEST_MOVE_CASE/calls"
for name; do :; done
grep -qx -- "$name" "$K1DRIVE_TEST_MOVE_CASE/running" 2>/dev/null || exit 1
grep -vx -- "$name" "$K1DRIVE_TEST_MOVE_CASE/running" >"$K1DRIVE_TEST_MOVE_CASE/running.new"
mv "$K1DRIVE_TEST_MOVE_CASE/running.new" "$K1DRIVE_TEST_MOVE_CASE/running"
EOF
cat >"$bin/findmnt" <<'EOF'
#!/bin/sh
while [ $# -gt 0 ]; do
    [ "$1" = -M ] && path=$2
    shift
done
grep -qxF -- "$path" "$K1DRIVE_TEST_MOVE_CASE/mounts" 2>/dev/null
EOF
cat >"$bin/fusermount3" <<'EOF'
#!/bin/sh
echo "fusermount3 $*" >>"$K1DRIVE_TEST_MOVE_CASE/calls"
for path; do :; done
grep -vxF -- "$path" "$K1DRIVE_TEST_MOVE_CASE/mounts" >"$K1DRIVE_TEST_MOVE_CASE/mounts.new"
mv "$K1DRIVE_TEST_MOVE_CASE/mounts.new" "$K1DRIVE_TEST_MOVE_CASE/mounts"
[ ! -e "$path.under-the-mount" ] || mv -T -- "$path.under-the-mount" "$path"
EOF
cat >"$bin/busctl" <<EOF
#!/bin/sh
case " \$* " in
    *" SearchItems "*) [ ! -e "\${K1DRIVE_TEST_MOVE_CASE:-/nonexistent}/search-fails" ] || exit 1 ;;
esac
exec 3>&1
error=\$($(command -v busctl) "\$@" 2>&1 >&3 3>&-)
status=\$?
if [ -n "\$error" ]; then
    printf 'busctl %s: %s\n' "\$*" "\$error" >>"\$K1DRIVE_TEST_MOVE_CASE/busctl-errors"
    printf '%s\n' "\$error" >&2
fi
exit "\$status"
EOF
cat >"$bin/sleep" <<'EOF'
#!/bin/sh
exec /bin/sleep 0.05
EOF
chmod 755 "$bin"/*

# A session bus that starts no program: the session bus's settings without its service
# directories.
cat >"$work/bus.conf" <<'EOF'
<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:dir=/tmp</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
EOF

# A bus of its own, its address in $bus.
start_bus() {
    local fifo=$work/bus-$RANDOM
    mkfifo "$fifo"
    dbus-daemon --config-file="$work/bus.conf" --nofork --print-address=1 >"$fifo" &
    pids+=("$!")
    read -r bus <"$fifo"
    rm -f "$fifo"
}

# Shows what the wallets of the test wrote, for a test that failed.
show_wallet_log() {
    echo "What GNOME Keyring wrote:"
    sed 's/^/    | /' "$work/wallet-log"
}

# GNOME Keyring on the bus $1, unlocked, its keyrings in a directory of its own, whatever the
# test that starts it has set. It is behind wallet_relay.py, which keeps it from losing a caller's
# first call, and with that the caller's answer or the wallet itself.
start_wallet() {
    local home=$work/wallet-$RANDOM
    mkdir -p "$home/run"
    chmod 700 "$home/run"
    printf test | env HOME="$home" XDG_RUNTIME_DIR="$home/run" XDG_DATA_HOME="$home/data" \
        "$here/wallet_relay.py" "$1" gnome-keyring-daemon --foreground --unlock --components=secrets >>"$work/wallet-log" 2>&1 &
    pids+=("$!")
    for _ in $(seq 100); do
        [ "$(DBUS_SESSION_BUS_ADDRESS=$1 busctl --user call org.freedesktop.DBus /org/freedesktop/DBus \
            org.freedesktop.DBus NameHasOwner s org.freedesktop.secrets 2>/dev/null)" = "b true" ] && return 0
        /bin/sleep 0.1
    done
    echo "GNOME Keyring did not come up" >&2
    show_wallet_log >&2
    exit 2
}

start_bus
wallet=$bus
start_wallet "$wallet"
export PATH="$bin:$PATH"

failed=0
passed=0
case_name=
# The homes of the test that runs: one, or a few, each a case of a step.
names=

# A test: its name, and a home of its own on the wallet's bus, with nothing of K1Drive's nor
# KOneDrive's in it. The wallet keeps neither's secrets.
begin() {
    case_name=$1
    names="${names:+$names, }$1"
    c=$work/case-$1
    mkdir -p "$c/config" "$c/state" "$c/data"
    : >"$c/calls"
    export K1DRIVE_TEST_MOVE_CASE=$c XDG_CONFIG_HOME=$c/config XDG_STATE_HOME=$c/state XDG_DATA_HOME=$c/data \
        HOME=$c DBUS_SESSION_BUS_ADDRESS=$wallet
    secret-tool clear application konedrive 2>/dev/null
    secret-tool clear application k1drive 2>/dev/null
}

# Runs the move: its output in $c/out, its exit status in $status.
move() {
    sh "$script" >"$c/out" 2>&1
    status=$?
}

# A check of the current test: says what is wrong when the command fails.
check() {
    local what=$1
    shift
    if ! "$@"; then
        echo "not ok - $case_name: $what"
        sed 's/^/    | /' "$c/out" 2>/dev/null
        sed 's/^/    | /' "$c/busctl-errors" 2>/dev/null
        failed=$((failed + 1))
        return 1
    fi
}

end() {
    [ "$failed" = "$failed_before" ] && echo "ok - $names" && passed=$((passed + 1))
    names=
}

is() {
    [ "$1" = "$2" ] || { echo "    '$1' is not '$2'"; return 1; }
}

said() {
    grep -qF -- "$1" "$c/out"
}

called() {
    grep -qxF -- "$1" "$c/calls"
}

# The attributes of $1, and of the entries below it, as getfattr dumps them: values in hex, paths
# relative to it, the marks of $2 (konedrive or k1drive) alone.
marks() {
    (cd "$1" && find . -print0 | xargs -0 getfattr -h -d -m "^user\\.$2\\." -e hex 2>/dev/null)
}

# The modes of $1 and the entries below it.
modes() {
    (cd "$1" && find . ! -type l -printf '%m %p\n' | sort)
}

# The secret with the attributes "$@", as the wallet gives it, byte for byte.
secret() {
    secret-tool lookup "$@" | od -An -c
}

# The labels of the items with the attributes "$@".
labels() {
    local items item
    items=$(busctl --user call org.freedesktop.secrets /org/freedesktop/secrets org.freedesktop.Secret.Service \
        SearchItems 'a{ss}' $(($# / 2)) "$@" | grep -o '"/[^"]*"' | tr -d '"')
    for item in $items; do
        busctl --user --json=short get-property org.freedesktop.secrets "$item" org.freedesktop.Secret.Item Label
    done
}

ACCOUNT=3f9a1c0e5b7d

# The test's own relay, before the wallet's answers are relied on.
failed_before=$failed
begin the_wallets_relay_works
check "its tests pass" python3 -B "$here/wallet_relay_test.py"
end

# 1. An old daemon started by hand stops the move before anything moves; its unit is stopped.
failed_before=$failed
begin an_old_daemon_started_by_hand_stops_the_move
echo konedrived >"$c/running"
mkdir "$c/config/konedrive"
move
check "it fails" is "$status" 1
check "it says why, as a failure" said "<3>The move from KOneDrive stopped: KOneDrive's daemon, konedrived, still runs"
check "the unit is stopped" called "systemctl --user stop konedrived.service"
check "nothing moved" test -d "$c/config/konedrive" -a ! -e "$c/config/k1drive"
end

# 2. The old window is ended; with none, nothing is said.
failed_before=$failed
begin the_old_window_is_ended
echo konedrive >"$c/running"
move
check "it succeeds" is "$status" 0
check "the window is ended" said "Ended KOneDrive's window."
begin no_old_window_is_nothing_to_end
move
check "it succeeds" is "$status" 0
check "nothing is said" is "$(cat "$c/out")" ""
end

# 3. The configuration and the state take the new names, with what they hold. Where both names
# are there, neither is touched, and a warning names the old one.
failed_before=$failed
begin the_directories_take_the_new_names
mkdir -p "$c/config/konedrive" "$c/state/konedrive/accounts/$ACCOUNT"
echo 'secret_store = "files"' >"$c/config/konedrive/config.toml"
: >"$c/config/konedrive/config.toml.lock"
echo store >"$c/state/konedrive/accounts/$ACCOUNT/fuse.sqlite"
move
check "it succeeds" is "$status" 0
check "the configuration moved" test -f "$c/config/k1drive/config.toml" -a -f "$c/config/k1drive/config.toml.lock"
check "the state moved" is "$(cat "$c/state/k1drive/accounts/$ACCOUNT/fuse.sqlite")" store
check "no old name is left" test ! -e "$c/config/konedrive" -a ! -e "$c/state/konedrive"
check "the mark of the move is gone at its end" test ! -e "$c/config/k1drive/move-from-konedrive"
end

failed_before=$failed
begin both_directories_leave_the_old_one_as_it_is
mkdir -p "$c/config/konedrive" "$c/config/k1drive"
echo old >"$c/config/konedrive/config.toml"
echo new >"$c/config/k1drive/config.toml"
move
check "it succeeds" is "$status" 0
check "it warns, naming the old one" said "<4>$c/config/konedrive is left as it is"
check "both stay as they were" is "$(cat "$c/config/konedrive/config.toml") $(cat "$c/config/k1drive/config.toml")" "old new"
check "no move is marked begun" test ! -e "$c/config/k1drive/move-from-konedrive" -a ! -e "$c/config/konedrive/move-from-konedrive"
end

# 4. The window's settings move; an old copy beside new ones goes.
failed_before=$failed
begin the_window_settings_move
printf '[General]\nCurrentAccount=x\n' >"$c/config/konedriverc"
move
check "they moved" is "$(cat "$c/config/k1driverc")" "$(printf '[General]\nCurrentAccount=x')"
check "the old name is gone" test ! -e "$c/config/konedriverc"
begin an_old_copy_of_the_window_settings_goes
echo old >"$c/config/konedriverc"
echo new >"$c/config/k1driverc"
move
check "the new ones stay" is "$(cat "$c/config/k1driverc")" new
check "the old ones go" test ! -e "$c/config/konedriverc"
end

# 5. Start at login keeps the person's choice: off where the old entry was turned off, either way,
# or where the window kept a choice and the entry is gone; on otherwise, which writes nothing.
failed_before=$failed
old_entry=autostart/org.konedrive.KOneDrive.desktop
new_entry=autostart/io.github.kartas39.K1Drive.desktop
for row in "hidden:Hidden=true:off" "gnome:X-GNOME-Autostart-enabled=false:off" "plain::on"; do
    IFS=: read -r name key choice <<<"$row"
    begin "start_at_login_with_an_old_entry_$name"
    mkdir -p "$c/config/autostart"
    printf '[Desktop Entry]\nExec=/usr/bin/konedrive --background\n%s\n' "$key" >"$c/config/$old_entry"
    move
    check "the choice is $choice" said "Kept the choice of start at login: $choice."
    if [ "$choice" = off ]; then
        check "K1Drive's entry is turned off" is "$(cat "$c/config/$new_entry")" "$(printf '[Desktop Entry]\nHidden=true')"
    else
        check "no entry is written" test ! -e "$c/config/$new_entry"
    fi
    check "the old entry goes" test ! -e "$c/config/$old_entry"
done
begin start_at_login_chosen_in_the_window_with_its_entry_gone
printf '[General]\nStartAtLogin=true\nCurrentAccount=x\n' >"$c/config/konedriverc"
move
check "the choice is off" is "$(cat "$c/config/$new_entry")" "$(printf '[Desktop Entry]\nHidden=true')"
check "the key goes, the rest stays" is "$(cat "$c/config/k1driverc")" "$(printf '[General]\nCurrentAccount=x')"
begin start_at_login_never_chosen
move
check "nothing is written" test ! -e "$c/config/autostart"
end

# 6. The Places entries take the new tag; nothing else in the file changes.
failed_before=$failed
begin the_places_entries_take_the_new_tag
cat >"$c/data/user-places.xbel" <<'EOF'
<bookmark href="file:///home/u/OneDrive"><info><metadata owner="http://freedesktop.org"><konedrive-account>3f9a1c0e5b7d</konedrive-account></metadata></info></bookmark>
<bookmark href="file:///home/u/Music"><title>Music</title></bookmark>
EOF
move
check "the tag is the new one" is "$(cat "$c/data/user-places.xbel")" "$(cat <<'EOF'
<bookmark href="file:///home/u/OneDrive"><info><metadata owner="http://freedesktop.org"><k1drive-account>3f9a1c0e5b7d</k1drive-account></metadata></info></bookmark>
<bookmark href="file:///home/u/Music"><title>Music</title></bookmark>
EOF
)"
end

# 7. The links that enabled the old unit by hand go; another unit's stay.
failed_before=$failed
begin the_old_units_links_go
mkdir -p "$c/config/systemd/user/default.target.wants"
ln -s /usr/lib/systemd/user/konedrived.service "$c/config/systemd/user/default.target.wants/konedrived.service"
ln -s /usr/lib/systemd/user/other.service "$c/config/systemd/user/default.target.wants/other.service"
move
check "the old link goes" test ! -L "$c/config/systemd/user/default.target.wants/konedrived.service"
check "another stays" test -L "$c/config/systemd/user/default.target.wants/other.service"
end

# 8. Each folder's marks take the new names, with their values, on every entry, the folder's
# own too; none of the old is left, and the modes are as they were. A folder done is not walked
# again. A dead mount of KOneDrive's over the folder, which hides it, is taken off first.
failed_before=$failed
begin the_marks_take_the_new_names
folder="$c/One Drive"
mkdir -p "$folder/Documents" "$c/state/k1drive/accounts/$ACCOUNT"
printf 'path = "%s"\nid = "ROOT"\nsource = "onedrive"\n' "$folder" >"$c/state/k1drive/accounts/$ACCOUNT/folder.toml"
echo text >"$folder/Documents/a b.txt"
echo more >"$folder/notes.md"
ln -s notes.md "$folder/link"
setfattr -n user.konedrive.root -v ROOT "$folder"
setfattr -n user.konedrive.drive -v DRIVE "$folder"
setfattr -n user.konedrive.item-id -v ID1 "$folder/Documents"
for mark in item-id:ID2 state:0x01 ctag:CTAG; do
    setfattr -n "user.konedrive.${mark%%:*}" -v "${mark#*:}" "$folder/Documents/a b.txt"
done
setfattr -n user.konedrive.progress -v 0x10 "$folder/notes.md"
find "$folder" -type f -exec chmod 0444 {} +
find "$folder" -type d -exec chmod 0555 {} +
expected_marks=$(marks "$folder" konedrive | sed 's/^user\.konedrive\./user.k1drive./')
expected_modes=$(modes "$folder")
mv -T "$folder" "$folder.under-the-mount"
echo "$folder" >"$c/mounts"
move
check "it succeeds" is "$status" 0
check "the dead mount is taken off" called "fusermount3 -u -z $folder"
check "every mark has its new name and value" is "$(marks "$folder" k1drive)" "$expected_marks"
check "no old mark is left" is "$(marks "$folder" konedrive)" ""
check "the modes are as they were" is "$(modes "$folder")" "$expected_modes"
move
check "a folder done is not walked again" is "$(cat "$c/out")" ""
end

# A folder's path in each form the toml crate writes on one line: literal for one with a double
# quote or a backslash, multi-line basic for one with both quotes, multi-line literal for one with
# a single quote and a backslash.
failed_before=$failed
for row in "literal|it's here|'|'" 'multi_line_basic|say "hi", it'"'"'s|"""|"""' \
    "multi_line_literal|it's a\\b|'''|'''"; do
    IFS='|' read -r form name open close <<<"$row"
    begin "a_folder_path_in_a_${form}_string_is_read"
    folder="$c/$name"
    mkdir -p "$folder" "$c/state/k1drive/accounts/$ACCOUNT"
    printf 'path = %s%s%s\n' "$open" "$folder" "$close" >"$c/state/k1drive/accounts/$ACCOUNT/folder.toml"
    setfattr -n user.konedrive.root -v ROOT "$folder"
    move
    check "its mark moved" is "$(getfattr -h --only-values -n user.k1drive.root "$folder" 2>/dev/null)" ROOT
done
end

# 9. The secrets. Expected ones, the store being the Secret Service and the account having its
# profile: the token, the app registration's secret and the proxy's password take the new
# application, byte for byte, under labels that say K1Drive; the old items go.
failed_before=$failed
begin the_secrets_take_the_new_application
mkdir -p "$c/config/konedrive" "$c/state/konedrive/accounts/$ACCOUNT"
printf 'proxy = "manual"\nproxy_address = "http://proxy.example:3128"\nproxy_user_name = "ann b"\n' >"$c/config/konedrive/config.toml"
echo '{}' >"$c/state/konedrive/accounts/$ACCOUNT/account.json"
token=(kind account-refresh-token account "$ACCOUNT")
client=(kind account-client-secret account "$ACCOUNT")
proxy=(kind proxy-password proxy http://proxy.example:3128 user "ann b")
# shellcheck disable=SC2016 # a token with a dollar sign in it
printf 'M.C5_B$y\\0"x y' | secret-tool store --label="KOneDrive: ann@example.com" application konedrive "${token[@]}"
printf 'GOCSPX-secret' | secret-tool store --label="KOneDrive: ann@example.com (app registration's secret)" application konedrive "${client[@]}"
printf 'pass word' | secret-tool store --label="KOneDrive: the proxy's password" application konedrive "${proxy[@]}"
expected_token=$(secret application konedrive "${token[@]}")
move
check "it succeeds" is "$status" 0
check "the token is the same, byte for byte" is "$(secret application k1drive "${token[@]}")" "$expected_token"
check "the app registration's secret moved" is "$(secret-tool lookup application k1drive "${client[@]}")" GOCSPX-secret
check "the proxy's password moved" is "$(secret-tool lookup application k1drive "${proxy[@]}")" "pass word"
check "the labels say K1Drive" is "$(labels application k1drive | sort)" "$(printf '{"type":"s","data":"%s"}\n' \
    "K1Drive: ann@example.com" "K1Drive: ann@example.com (app registration's secret)" "K1Drive: the proxy's password" | sort)"
check "no old item is left" is "$(labels application konedrive)" ""
check "the mark of the move is gone" test ! -e "$c/config/k1drive/move-from-konedrive"
move
check "a second run moves nothing" is "$(cat "$c/out")" ""
end

# A move done: a start asks nothing of the wallet, even with none on the bus and a sign-in that
# the store keeps; nor stores an old secret left in it over the one K1Drive keeps.
failed_before=$failed
begin a_move_done_asks_nothing_of_the_wallet
start_bus
export DBUS_SESSION_BUS_ADDRESS=$bus
mkdir -p "$c/config/k1drive" "$c/state/k1drive/accounts/$ACCOUNT"
echo '{}' >"$c/state/k1drive/accounts/$ACCOUNT/account.json"
move
check "it ends at once" is "$status" 0
check "it waits for no wallet" is "$(cat "$c/out")" ""
begin a_move_done_leaves_the_secret_k1drive_keeps
mkdir -p "$c/config/k1drive" "$c/state/k1drive/accounts/$ACCOUNT"
echo '{}' >"$c/state/k1drive/accounts/$ACCOUNT/account.json"
printf old | secret-tool store --label="KOneDrive: ann@example.com" application konedrive "${token[@]}"
printf new | secret-tool store --label="K1Drive: ann@example.com" application k1drive "${token[@]}"
move
check "it succeeds" is "$status" 0
check "K1Drive's secret stays" is "$(secret-tool lookup application k1drive "${token[@]}")" new
end

# In a move begun, a secret K1Drive has already, stored by a run before whose old copy stayed or
# by K1Drive since, is not replaced by the old one: the old copy only goes.
failed_before=$failed
begin a_secret_k1drive_has_is_not_replaced_by_the_old_one
mkdir -p "$c/config/k1drive" "$c/state/k1drive/accounts/$ACCOUNT"
: >"$c/config/k1drive/move-from-konedrive"
echo '{}' >"$c/state/k1drive/accounts/$ACCOUNT/account.json"
printf old | secret-tool store --label="KOneDrive: ann@example.com" application konedrive "${token[@]}"
printf new | secret-tool store --label="K1Drive: ann@example.com" application k1drive "${token[@]}"
move
check "it succeeds" is "$status" 0
check "K1Drive's secret stays" is "$(secret-tool lookup application k1drive "${token[@]}")" new
check "the old copy goes" is "$(labels application konedrive)" ""
check "the move is done" test ! -e "$c/config/k1drive/move-from-konedrive"
end

# A wallet that does not say which items it holds: with a sign-in expected the move stops and
# tries again at the next start; with nothing expected it warns, and the move stays begun.
failed_before=$failed
for row in "a_sign_in_expected:1" "nothing_expected:0"; do
    IFS=: read -r name expected_status <<<"$row"
    begin "a_failed_search_with_${name}"
    mkdir -p "$c/config/k1drive" "$c/state/k1drive/accounts/$ACCOUNT"
    : >"$c/config/k1drive/move-from-konedrive"
    if [ "$expected_status" = 1 ]; then
        echo '{}' >"$c/state/k1drive/accounts/$ACCOUNT/account.json"
    else
        echo 'secret_store = "files"' >"$c/config/k1drive/config.toml"
    fi
    printf token | secret-tool store --label="KOneDrive: ann@example.com" application konedrive "${token[@]}"
    : >"$c/search-fails"
    move
    rm "$c/search-fails"
    check "its status is $expected_status" is "$status" "$expected_status"
    if [ "$expected_status" = 1 ]; then
        check "it says why, as a failure" said "<3>The move from KOneDrive stopped: the wallet did not say whether it holds a sign-in"
    else
        check "it warns" said "<4>A secret of KOneDrive's, if the wallet holds one, stays there until the next login"
    fi
    check "the old item stays" is "$(labels application konedrive)" '{"type":"s","data":"KOneDrive: ann@example.com"}'
    check "the move stays begun" test -e "$c/config/k1drive/move-from-konedrive"
done
end


# A Secret Service that is not there: with nothing expected the move ends; with a sign-in
# expected it waits, with no bound, and goes on when the wallet comes.
failed_before=$failed
begin no_wallet_and_nothing_expected
start_bus
export DBUS_SESSION_BUS_ADDRESS=$bus
mkdir -p "$c/config/k1drive" "$c/state/k1drive/accounts/$ACCOUNT"
: >"$c/config/k1drive/move-from-konedrive"
move
check "it ends at once" is "$status" 0
check "the move stays begun" test -e "$c/config/k1drive/move-from-konedrive"
begin a_wallet_that_is_not_there_yet_is_waited_for
start_bus
export DBUS_SESSION_BUS_ADDRESS=$bus
mkdir -p "$c/config/k1drive" "$c/state/k1drive/accounts/$ACCOUNT"
: >"$c/config/k1drive/move-from-konedrive"
echo '{}' >"$c/state/k1drive/accounts/$ACCOUNT/account.json"
sh "$script" >"$c/out" 2>&1 &
waiting=$!
/bin/sleep 1
check "it waits" kill -0 "$waiting"
check "it says so" said "Waiting for the wallet"
start_wallet "$bus"
for _ in $(seq 100); do
    kill -0 "$waiting" 2>/dev/null || break
    /bin/sleep 0.1
done
wait "$waiting"
check "it goes on when the wallet comes" is "$?" 0
end

# A locked wallet: with a sign-in expected, the lookup that gets no unlock stops the move, and the
# old item stays for the next try; with nothing expected the item stays for the next login.
failed_before=$failed
begin a_locked_wallet_with_a_sign_in_expected_stops_the_move
start_bus
start_wallet "$bus"
export DBUS_SESSION_BUS_ADDRESS=$bus
mkdir -p "$c/config/k1drive" "$c/state/k1drive/accounts/$ACCOUNT"
: >"$c/config/k1drive/move-from-konedrive"
echo '{}' >"$c/state/k1drive/accounts/$ACCOUNT/account.json"
printf token | secret-tool store --label="KOneDrive: ann@example.com" application konedrive "${token[@]}"
busctl --user call org.freedesktop.secrets /org/freedesktop/secrets org.freedesktop.Secret.Service \
    Lock ao 1 /org/freedesktop/secrets/collection/login >/dev/null
move
check "it fails" is "$status" 1
check "it says why, as a failure" said "<3>The move from KOneDrive stopped: the wallet did not give a sign-in of KOneDrive's"
check "the old item stays" is "$(labels application konedrive)" '{"type":"s","data":"KOneDrive: ann@example.com"}'
check "no new item is left" is "$(labels application k1drive)" ""
check "the move stays begun" test -e "$c/config/k1drive/move-from-konedrive"
end

failed_before=$failed
begin a_locked_wallet_with_nothing_expected_keeps_the_secret_for_later
# The wallet of the test before, locked, with its item.
export DBUS_SESSION_BUS_ADDRESS=$bus
mkdir -p "$c/config/k1drive" "$c/state/k1drive/accounts/$ACCOUNT"
: >"$c/config/k1drive/move-from-konedrive"
echo 'secret_store = "files"' >"$c/config/k1drive/config.toml"
move
check "it succeeds" is "$status" 0
check "it warns" said "<4>A secret of KOneDrive's stays in the locked wallet until the next login"
check "the old item stays" is "$(labels application konedrive)" '{"type":"s","data":"KOneDrive: ann@example.com"}'
check "the move stays begun" test -e "$c/config/k1drive/move-from-konedrive"
end

echo
[ "$failed" = 0 ] || show_wallet_log
echo "$passed passed, $failed failed"
[ "$failed" = 0 ]
