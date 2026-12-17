#!/bin/sh
# A trial of the daemon of this branch on this machine, with folders served through FUSE, and
# nothing of the installed k1drive changed: the installed daemon is stopped for the trial and
# started again after it, and the trial keeps its own config.toml and state in
# ~/.k1drive-fuse-trial. The window, the tray, the Dolphin plugins and k1drivectl are the
# installed ones: they talk to whichever daemon holds the name on the session bus. This
# branch's k1drivectl is built beside the daemon: an installed one may call the bus as an older
# version did, and adding an account takes the branch's.
#
# Usage: tests/fuse-probe/try-on-host.sh start | restart | stop | status
#
# After `start`: add the account with this branch's k1drivectl (`target/release/k1drivectl
# account add --mode read-only`), then register a NEW EMPTY folder (`k1drivectl sync register
# ~/OneDrive-fuse`). Never the folder of the installed k1drive.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)
trial=$HOME/.k1drive-fuse-trial
pidfile=$trial/daemon.pid
log=$trial/daemon.log

running() { [ -f "$pidfile" ] && kill -0 "$(cat "$pidfile")" 2> /dev/null; }

# The mounts the trial's daemon made.
mounts() { awk '$3 == "fuse.k1drive" { print $2 }' /proc/self/mounts; }

# The trial's daemon, started with its own config and state.
launch() {
    XDG_CONFIG_HOME="$trial/config" XDG_STATE_HOME="$trial/state" XDG_DATA_HOME="$trial/data" \
        nohup "$repo/target/release/k1drived" >> "$log" 2>&1 &
    echo $! > "$pidfile"
    sleep 2
}

# The trial's daemon stopped, and a mount it left taken off: one it had to be killed for.
halt() {
    if running; then
        kill "$(cat "$pidfile")"
        for _ in 1 2 3 4 5 6 7 8 9 10; do
            running || break
            sleep 0.5
        done
        running && kill -KILL "$(cat "$pidfile")"
    fi
    rm -f "$pidfile"
    # The table of mounts writes a space as \040.
    mounts | while read -r at; do fusermount3 -u -z "$(printf '%b' "$at")" 2> /dev/null || true; done
}

case ${1:-} in
    # The trial's daemon built again and started again, its account and folder kept.
    restart)
        cargo build --release --manifest-path "$repo/Cargo.toml" -p k1drived -p k1drivectl
        halt
        launch
        running && echo "the trial's daemon runs again (pid $(cat "$pidfile"))" || { echo "it did not stay up:"; tail -20 "$log"; exit 1; }
        ;;
    start)
        if running; then
            echo "the trial's daemon runs already (pid $(cat "$pidfile"))"
            exit 0
        fi
        cargo build --release --manifest-path "$repo/Cargo.toml" -p k1drived -p k1drivectl
        mkdir -p "$trial/config" "$trial/state" "$trial/data"
        # The installed daemon makes way, and is not started by the bus while the trial runs.
        systemctl --user stop k1drived.service
        systemctl --user mask --runtime k1drived.service
        launch
        if ! running; then
            echo "the trial's daemon did not stay up; its log:"
            tail -20 "$log"
            "$0" stop
            exit 1
        fi
        echo "the trial's daemon runs (pid $(cat "$pidfile")); its log: $log"
        echo "next: $repo/target/release/k1drivectl account add --mode read-only, then k1drivectl sync register <a new empty folder>"
        ;;
    stop)
        halt
        systemctl --user unmask --runtime k1drived.service
        systemctl --user start k1drived.service
        echo "the trial is over; the installed daemon runs again"
        ;;
    status)
        if running; then echo "the trial's daemon runs (pid $(cat "$pidfile"))"; else echo "the trial's daemon does not run"; fi
        echo "installed daemon: $(systemctl --user is-active k1drived.service || true)"
        echo "mounts: $(mounts | tr '\n' ' ')"
        [ -f "$log" ] && tail -15 "$log"
        ;;
    *)
        echo "usage: $0 start | restart | stop | status" >&2
        exit 2
        ;;
esac
