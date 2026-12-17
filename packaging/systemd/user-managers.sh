# The k1drived package's work in each running user manager, which its RPM's and its .deb's scripts
# share: scripts/build-rpm.sh and scripts/build-deb.sh put this file in place of their line
# "#@USER_MANAGERS@" (docs/design/packaging.md §4). A command that fails in one user manager stops
# nothing: that user's next login does what it could not.

# The user id of each running user manager; none where systemd does not run.
user_managers() {
    [ -d /run/systemd/system ] || return 0
    systemctl list-units 'user@*' --legend=no | sed -n -r 's/.*user@([0-9]+)\.service.*/\1/p'
}

# systemctl --user in the user manager of the user id $1.
in_user_manager() {
    user=$1
    shift
    SYSTEMD_BUS_TIMEOUT=15s systemctl --user -M "$user@" "$@" || true
}

# After an install or an upgrade. KOneDrive's daemon is stopped, should a client have started it
# again after its package's scripts stopped it; a K1Drive daemon that runs goes on with the new
# program; and where the user has an account the daemon starts, with the move from KOneDrive
# before it. The start at login is waited for: systemd's file triggers, right after the RPM's
# scripts, re-execute each user manager, and the start at login's own call that queues the
# daemon's start fails while its user manager re-executes. It ends once that start is queued,
# which outlives the re-execution, not when the move or the daemon is done
# (docs/design/packaging.md §4).
start_in_user_managers() {
    for user in $(user_managers); do
        in_user_manager "$user" stop konedrived.service 2>/dev/null
        in_user_manager "$user" daemon-reload
        in_user_manager "$user" try-restart k1drived.service
        in_user_manager "$user" start k1drived-login.service
    done
}

# Before the removal: the daemon stops, taking its folders off, and nothing starts it at login.
stop_in_user_managers() {
    for user in $(user_managers); do
        in_user_manager "$user" disable --now k1drived.service
        in_user_manager "$user" stop k1drived-login.service k1drive-move-from-konedrive.service
    done
    systemctl --global disable k1drived-login.service >/dev/null 2>&1 || true
}
