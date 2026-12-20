# The scenarios of Nextcloud's own cases: it has no feed of changes, so what changed there is found
# by comparing the folders' tags; a large file goes in chunks; and a folder may be refused. The
# rest of the suite is the common code, and runs over the fake OneDrive. Sourced by guest.sh; each
# scenario has a folder of its own over a fake Nextcloud (scenario_folder.sh).

# put_there <path> <text>: another client puts a file into Nextcloud, or another content of it.
put_there() {
    printf '%s' "$2" > "$SRC/there"
    nextcloud file "$1" "$SRC/there" > /dev/null
}
refresh() { daemon refresh > /dev/null; }

# What a scenario waits for.
nextcloud_has() { [ "$(nextcloud id "$1")" != absent ]; }
nextcloud_lacks() { [ "$(nextcloud id "$1")" = absent ]; }
nextcloud_holds() { [ "$(nextcloud compare "$1" "$2")" = equal ]; }
folder_shows() { [ "$(user "cat '$1'" 2> /dev/null)" = "$2" ]; }

check_nextcloud_holds() {
    local file
    file=$(expected "$2")
    wait_for 30 nextcloud_holds "$1" "$file"
    check "Nextcloud holds $1 as it is here" "$(nextcloud compare "$1" "$file")" equal
}

what_is_done_here_is_done_in_nextcloud() {
    begin_folder nextcloud
    nextcloud folder docs > /dev/null
    put_there docs/a.txt 'the first version'
    put_there gone.txt 'to be deleted'
    register_folder
    check "the folder shows what is there" "$(listing)" "docs docs/a.txt gone.txt"
    check_folder_holds docs/a.txt 'the first version'
    local id
    id=$(nextcloud id docs/a.txt)
    user "printf 'edited here' > docs/a.txt && mkdir new && printf 'made here' > new/b.txt && touch empty.txt && rm gone.txt"
    check_nextcloud_holds docs/a.txt 'edited here'
    check_nextcloud_holds new/b.txt 'made here'
    check_nextcloud_holds empty.txt ''
    check_within 20 "a file deleted here is gone there" nextcloud_lacks gone.txt
    check "it went through a removal" "$(nextcloud trashed)" gone.txt
    user "mv docs/a.txt new/moved.txt"
    check_within 20 "a file moved here is moved there" nextcloud_has new/moved.txt
    check "it is the same item" "$(nextcloud id new/moved.txt)" "$id"
    check_sent
    check "nothing else is there" "$(nextcloud paths)" "docs empty.txt new new/b.txt new/moved.txt"
}

what_is_done_in_nextcloud_is_shown_here_and_only_what_changed_is_listed() {
    begin_folder nextcloud
    nextcloud folder far > /dev/null
    for n in 1 2 3 4 5 6 7 8 9; do nextcloud folder far/$n > /dev/null; put_there far/$n/f.txt "$n"; done
    nextcloud folder near > /dev/null
    put_there near/a.txt 'the first version'
    put_there near/gone.txt 'to be deleted'
    register_folder
    check_folder_holds near/a.txt 'the first version'
    local before
    before=$(nextcloud listed)
    put_there near/a.txt 'changed there'
    nextcloud remove near/gone.txt > /dev/null
    put_there near/new.txt 'new there'
    refresh
    check_within 20 "a file deleted there is gone here" folder_lacks near/gone.txt
    check_within 20 "a new one is here" folder_shows near/new.txt 'new there'
    check_within 20 "a changed one has its new content" folder_shows near/a.txt 'changed there'
    check "only the folder that changed and the one above it were listed" "$(($(nextcloud listed) - before))" 2
    nextcloud rename near nearer > /dev/null
    refresh
    check_within 20 "a folder renamed there is renamed here" folder_shows nearer/a.txt 'changed there'
    check "and not there twice" "$(user 'ls' | tr '\n' ' ')" "far nearer "
    check "nothing was sent" "$(nextcloud trashed)$(nextcloud count PUT)" 0
}

# The next reading has not seen the item yet when it goes.
an_item_sent_from_here_and_deleted_there_at_once_is_gone_here() {
    begin_folder nextcloud
    register_folder
    user "printf 'made here' > short-lived.txt"
    check_within 20 "Nextcloud has it" nextcloud_has short-lived.txt
    check_sent
    nextcloud remove short-lived.txt > /dev/null
    refresh
    check_within 20 "it is gone here" folder_lacks short-lived.txt
    check_sent
    check "and was not sent again" "$(nextcloud paths)" ""
}

a_change_on_both_sides_keeps_both() {
    begin_folder nextcloud
    put_there a.txt 'the first version'
    register_folder
    check_folder_holds a.txt 'the first version'
    daemon pause > /dev/null
    user "printf 'this computer' > a.txt"
    put_there a.txt 'another client'
    daemon resume > /dev/null
    refresh
    check_within 30 "the folder shows Nextcloud's version" folder_shows a.txt 'another client'
    local copy
    wait_for 20 user "ls | grep -q '^a-'"
    copy=$(user "ls | grep '^a-' | head -1")
    check_holds "this computer's is beside it" "$copy" "a-"
    check_folder_holds "$copy" 'this computer'
    check_nextcloud_holds "$copy" 'this computer'
    check_nextcloud_holds a.txt 'another client'
    check_sent
}

# The answer is lost, not the upload: the file is there, and is taken for the one sent.
a_file_whose_answer_is_lost_is_there_once() {
    begin_folder nextcloud
    register_folder
    nextcloud lose PUT 1 > /dev/null
    user "printf 'made here' > a.txt"
    check_nextcloud_holds a.txt 'made here'
    check_sent 60
    check "it is there once" "$(nextcloud paths)" a.txt
    check "there is no conflict" "$(daemon conflicts)" ""
    check_folder_holds a.txt 'made here'
    # The copy here goes only because Nextcloud has the content: it comes back from there.
    kill_service
    restart_service
    check "the copy here is freed" "$(daemon dehydrate "$F/a.txt")" freed
    check_folder_holds a.txt 'made here'
    check "and nothing was sent again" "$(nextcloud count PUT)" 1
}

a_large_upload_cut_by_a_kill_goes_on_where_it_stood() {
    begin_folder nextcloud
    register_folder
    head -c 36700160 /dev/urandom > "$SRC/big"
    chown 1000:1000 "$SRC/big"
    # Four chunks; the answers of the later ones take their time.
    nextcloud delay PUT 1500 4 > /dev/null
    user "cp '$SRC/big' big.bin"
    two_chunks_went() { [ "$(nextcloud count PUT uploads)" -ge 2 ]; }
    check_within 60 "the upload is under way" two_chunks_went
    kill_service
    check "Nextcloud shows nothing of it" "$(nextcloud paths)" ""
    restart_service
    wait_for 60 nextcloud_holds big.bin "$SRC/big"
    check "Nextcloud holds the file whole" "$(nextcloud compare big.bin "$SRC/big")" equal
    check_sent 30
    check "one upload was opened, not two" "$(nextcloud count MKCOL uploads)" 1
    check "the folder shows the file whole" "$(user "cmp -s big.bin '$SRC/big'" && echo equal)" equal
}

what_changed_in_nextcloud_while_the_daemon_was_dead_is_shown_once_it_is_back() {
    begin_folder nextcloud
    nextcloud folder docs > /dev/null
    nextcloud folder docs/deep > /dev/null
    put_there docs/deep/edited.txt 'the first version'
    put_there docs/deep/gone.txt 'to be deleted'
    put_there docs/moved.txt 'to be moved'
    register_folder
    download docs/deep/gone.txt
    download docs/deep/edited.txt
    kill_service
    put_there docs/deep/edited.txt 'changed there'
    nextcloud remove docs/deep/gone.txt > /dev/null
    nextcloud rename docs/moved.txt moved.txt > /dev/null
    restart_service
    check_within 30 "a file deleted meanwhile is gone" folder_lacks docs/deep/gone.txt
    check_within 30 "a changed one has its new content" folder_shows docs/deep/edited.txt 'changed there'
    check_within 30 "a moved one is at its new place" folder_shows moved.txt 'to be moved'
    check "the folder" "$(listing)" "docs docs/deep docs/deep/edited.txt moved.txt"
    check "nothing was sent" "$(nextcloud trashed)$(nextcloud count PUT)" 0
}

# What a folder holds that Nextcloud does not list is not known to be gone.
a_folder_nextcloud_refuses_to_list_keeps_what_is_in_it() {
    begin_folder nextcloud
    nextcloud folder closed > /dev/null
    put_there closed/kept.txt 'kept'
    register_folder
    download closed/kept.txt
    nextcloud refuse closed > /dev/null
    put_there closed/unseen.txt 'not seen'
    put_there marker-1 ''
    refresh
    check_within 20 "the rest goes on" folder_has marker-1
    check_folder_holds closed/kept.txt 'kept'
    kill_service
    put_there marker-2 ''
    restart_service
    check_within 30 "also after a restart" folder_has marker-2
    check_folder_holds closed/kept.txt 'kept'
    nextcloud remove closed/kept.txt > /dev/null
    nextcloud refuse none > /dev/null
    refresh
    check_within 30 "once it can be listed, what is new is here" folder_has closed/unseen.txt
    check_within 30 "and what is gone is gone" folder_lacks closed/kept.txt
}

a_server_in_maintenance_takes_nothing_away() {
    begin_folder nextcloud
    nextcloud folder docs > /dev/null
    put_there docs/a.txt 'kept'
    register_folder
    download docs/a.txt
    nextcloud maintenance on > /dev/null
    refresh
    user "printf 'made meanwhile' > docs/b.txt"
    sleep 3
    check "the folder" "$(listing)" "docs docs/a.txt docs/b.txt"
    kill_service
    restart_service
    check "the folder after a restart" "$(listing)" "docs docs/a.txt docs/b.txt"
    check_folder_holds docs/a.txt 'kept'
    nextcloud maintenance off > /dev/null
    refresh
    wait_for 60 nextcloud_has docs/b.txt
    check_nextcloud_holds docs/b.txt 'made meanwhile'
    check "nothing was removed" "$(nextcloud trashed)" ""
}

a_daemon_started_again_lists_only_what_changed() {
    begin_folder nextcloud
    for n in $(seq 40); do nextcloud folder d$n > /dev/null; put_there d$n/f.txt "$n"; done
    register_folder
    check "every folder was listed at first" "$([ "$(nextcloud listed)" -ge 41 ] && echo yes)" yes
    kill_service
    local before
    before=$(nextcloud listed)
    put_there d7/new.txt 'new there'
    restart_service
    check_within 30 "what changed meanwhile is here" folder_has d7/new.txt
    check "the folder that changed and the one above it were listed" "$(($(nextcloud listed) - before))" 2
}

# The way on after it: the folder is forgotten, which leaves what is on disk as plain files; a new,
# empty one is registered; and what it lacks is copied into it, over nothing that is there.
a_server_restored_from_a_backup_takes_nothing_away_and_a_new_folder_goes_on() {
    begin_folder nextcloud
    nextcloud folder docs > /dev/null
    put_there same.txt 'as it was'
    put_there docs/lost.txt 'made after the backup'
    put_there docs/changed.txt 'changed after the backup'
    put_there docs/only-there.txt 'never downloaded'
    register_folder
    download same.txt; download docs/lost.txt; download docs/changed.txt
    daemon pause > /dev/null
    user "printf 'never sent' > unsent.txt"
    nextcloud remove docs/lost.txt > /dev/null
    nextcloud remove docs/only-there.txt > /dev/null
    put_there docs/changed.txt 'as in the backup'
    put_there deleted-since.txt 'is back'
    nextcloud restored after-the-backup > /dev/null
    daemon resume > /dev/null
    refresh
    says_so() { daemon status | grep -q 'restored from a backup'; }
    check_within 20 "the folder says what happened" says_so
    check "nothing is taken away" "$(listing)" "docs docs/changed.txt docs/lost.txt docs/only-there.txt same.txt unsent.txt"
    check_folder_holds docs/changed.txt 'changed after the backup'
    daemon dehydrate "$F/docs/lost.txt" > /dev/null
    check "a copy that may be the only one is not freed" "$(state_of docs/lost.txt)" hydrated
    kill_service
    start_service
    wait_for 20 mounted "$F"
    check_within 20 "it says so after a restart" says_so
    check_folder_holds docs/lost.txt 'made after the backup'

    check "the folder is forgotten" "$(daemon forget)" forgotten
    check "what was on disk is plain files" "$(listing)" "docs docs/changed.txt docs/lost.txt same.txt unsent.txt"
    check_folder_holds docs/lost.txt 'made after the backup'
    check_folder_holds unsent.txt 'never sent'
    local old=$F
    F=$WORLD/New
    $U mkdir "$F"
    daemon register "$F" > /dev/null
    wait_for_folder
    check "the new folder has what the server has" "$(listing)" "deleted-since.txt docs docs/changed.txt same.txt"
    check "what differs is found" "$($U diff -rq "$old" "$F" | grep -c '^Files .*docs/changed.txt')" 1
    # As the user guide says it.
    user "cp -r --preserve=timestamps --update=none '$old/.' ."
    check "what was copied keeps its time" "$(user "stat -c %Y docs/lost.txt")" "$($U stat -c %Y "$old/docs/lost.txt")"
    check_nextcloud_holds docs/lost.txt 'made after the backup'
    check_nextcloud_holds unsent.txt 'never sent'
    check_sent
    check_nextcloud_holds docs/changed.txt 'as in the backup'
    check "the newer one is in the old folder still" "$($U cat "$old/docs/changed.txt")" 'changed after the backup'
    check "there is no conflict" "$(daemon conflicts)" ""
    check "nothing was removed there" "$(nextcloud trashed)" ""
    refresh
    sleep 2
    check "the folder goes on" "$(listing)" "deleted-since.txt docs docs/changed.txt docs/lost.txt same.txt unsent.txt"
}

# what_differs: how many paths the folder and Nextcloud do not both have.
what_differs() {
    user "find . -mindepth 1 | sed 's|^\./||'" | LC_ALL=C sort > "$SRC/here"
    nextcloud paths | tr ' ' '\n' | LC_ALL=C sort > "$SRC/there-now"
    LC_ALL=C comm -3 "$SRC/here" "$SRC/there-now" | wc -l
}
is_as_nextcloud() { [ "$(what_differs)" = 0 ]; }

# Kills the service, which ends, and the helper of its mount with it. One with a thread in a system
# call in its own mount waits for itself and never ends: it counts in $NEVER_ENDED, and its
# connection is cut, as `umount -f` does, for the scenario to go on.
kill_for_good() {
    local connection
    connection=$(awk -v at="$F" '$5 == at { split($3, number, ":"); print number[2] }' /proc/self/mountinfo | tail -1)
    kill -KILL "$SERVICE_PID"
    is_gone() { ! grep -q '^State:.*[^Z] (' "/proc/$SERVICE_PID/status" 2> /dev/null && [ "$(ls "/proc/$SERVICE_PID/task" 2> /dev/null | wc -l)" -le 1 ]; }
    if ! wait_for 3 is_gone 2> /dev/null; then
        NEVER_ENDED=$((NEVER_ENDED + 1))
        mountpoint -q /sys/fs/fuse/connections || mount -t fusectl none /sys/fs/fuse/connections
        echo 1 > "/sys/fs/fuse/connections/$connection/abort"
    fi
    wait "$SERVICE_PID" 2> /dev/null
    exec 8>&-
    no_helper() { ! pgrep -f -- --announce-through-the-mount > /dev/null; }
    wait_for 3 no_helper || HELPERS_LEFT=$((HELPERS_LEFT + 1))
}

# kill_often <name> <seconds…>: the service started and killed after each of the times, a file made
# here in each life; what happens in Nextcloud between two lives is <name>_<number>, if there is one.
# How many lives ended before their reading did is in $CUT_SHORT.
kill_often() {
    local name=$1 number=0 seconds
    shift
    CUT_SHORT=0
    for seconds in "$@"; do
        number=$((number + 1))
        start_service
        wait_for 20 mounted "$F"
        user "printf '$name $number' > $name-$number.txt" 2> /dev/null && MADE_HERE="$MADE_HERE $name-$number.txt"
        sleep "$seconds"
        first_cycle_is_over || CUT_SHORT=$((CUT_SHORT + 1))
        kill_for_good
        ! declare -F "${name}_$number" > /dev/null || "${name}_$number"
    done
}

# A drive of 3,060 folders and 30,000 files, and a service killed over and over: in the first
# reading, and while a thousand folders that changed are read. What is there is here, what is made
# here is there, and nothing else went on either side.
a_large_drive_is_whole_after_a_service_killed_over_and_over() {
    begin_folder nextcloud
    nextcloud fill 60 50 10 > /dev/null
    MADE_HERE= NEVER_ENDED=0 HELPERS_LEFT=0
    start_service --read-write
    daemon register "$F" > /dev/null
    sleep 0.5
    kill_for_good
    first_2() { nextcloud remove a1/b1 > /dev/null; nextcloud rename a2/b2 a50/moved > /dev/null; }
    first_4() { nextcloud rename a51 a0/moved > /dev/null; nextcloud remove a3/b3/f3.txt > /dev/null; }
    kill_often first 0.2 0.4 0.3 0.6 0.2 0.5
    local listed
    listed=$(nextcloud listed)
    echo "    $CUT_SHORT of 6 lives were cut short, after $listed listings"
    check "lives were cut short in the first reading" "$([ "$CUT_SHORT" -ge 3 ] && echo yes)" yes
    restart_service
    check_within 90 "the folder has what Nextcloud has" is_as_nextcloud
    check_sent 60
    check "nothing was removed there" "$(nextcloud trashed)" ""
    echo "    $(($(nextcloud listed) - listed)) listings more for the rest of 3,060 folders"

    kill_for_good
    local n
    for n in $(seq 0 19); do nextcloud rename a$((n + 10))/b7 a$((n + 30))/from-$n > /dev/null; done
    nextcloud fill 20 50 12 > /dev/null
    later_1() { nextcloud remove a5 > /dev/null; }
    later_3() { nextcloud remove a6/b6/f6.txt > /dev/null; nextcloud rename a7/b7 a8/b8/deep > /dev/null; }
    kill_often later 0.2 0.3 0.2 0.4
    listed=$(nextcloud listed)
    restart_service
    check_within 90 "the folder has what Nextcloud has again" is_as_nextcloud
    echo "    $(($(nextcloud listed) - listed)) listings after the last of 4 lives"
    check "every service that was killed ended" "$NEVER_ENDED" 0
    check "and the helper of its mount with it" "$HELPERS_LEFT" 0
    check "the one that runs has its helper" "$(pgrep -fc -- --announce-through-the-mount)" 1
    check_sent 60
    check "nothing was removed there" "$(nextcloud trashed)" ""
    local file lost=
    for file in $MADE_HERE; do
        nextcloud_holds "$file" "$(expected "$(echo "${file%.txt}" | tr - ' ')")" || lost="$lost $file"
    done
    echo "    made here:$MADE_HERE"
    check "every file made here is there" "$lost" ""
    check "and nothing else was sent" "$(nextcloud count PUT)" "$(echo $MADE_HERE | wc -w)"
    check "there is no conflict" "$(daemon conflicts)" ""
    check_folder_holds a4/b4/f4.txt '4 4 4'
}

# send_and_kill <path> <text>: the content is sent and its answer lost, and the service killed before
# it asks; a listing is what the next one begins with.
send_and_kill() {
    local before
    before=$(nextcloud count PUT)
    nextcloud lose PUT 1 > /dev/null
    user "printf '$2' > '$1'"
    wait_for 30 sent_since "$before"
    kill_service
    restart_service
    refresh
}
sent_since() { [ "$(nextcloud count PUT)" -gt "$1" ]; }
no_copies() { [ "$(user ls | tr '\n' ' ')" = "a.txt " ]; }

# The listing tells no hash of what arrived: the step that sent it asks, and no copy is made.
a_file_sent_as_the_service_was_killed_is_taken_for_the_one_sent() {
    begin_folder nextcloud
    register_folder
    send_and_kill a.txt 'made here'
    check_sent 60
    check "the new file is there once" "$(nextcloud paths)" a.txt
    check "there is no conflict" "$(daemon conflicts)" ""
    send_and_kill a.txt 'edited here'
    check_sent 60
    check_nextcloud_holds a.txt 'edited here'
    check "the edited file is there once" "$(nextcloud paths)" a.txt
    check "there is no conflict after it" "$(daemon conflicts)" ""
    check_within 20 "and once here" no_copies
    check "the copy here is freed" "$(daemon dehydrate "$F/a.txt")" freed
    check_folder_holds a.txt 'edited here'
}

# What arrived damaged is never taken for the content here, whoever asks first.
a_content_damaged_as_the_service_was_killed_is_not_lost_here() {
    begin_folder nextcloud
    register_folder
    nextcloud damage > /dev/null
    send_and_kill a.txt 'the only copy'
    sleep 5
    daemon dehydrate "$F/a.txt" > /dev/null 2>&1
    refresh
    sleep 5
    echo "    note  Nextcloud has: $(nextcloud paths); the folder: $(user ls | tr '\n' ' '); conflicts: $(daemon conflicts)"
    check "a file here has the content" "$(user "cat * | grep -c 'the only copy'")" 1
}

nextcloud_drive() {
    echo "==== Nextcloud's own cases ===="
    ip link set lo up
    for name in \
        what_is_done_here_is_done_in_nextcloud \
        what_is_done_in_nextcloud_is_shown_here_and_only_what_changed_is_listed \
        an_item_sent_from_here_and_deleted_there_at_once_is_gone_here \
        a_change_on_both_sides_keeps_both \
        a_file_whose_answer_is_lost_is_there_once \
        a_file_sent_as_the_service_was_killed_is_taken_for_the_one_sent \
        a_content_damaged_as_the_service_was_killed_is_not_lost_here \
        a_large_upload_cut_by_a_kill_goes_on_where_it_stood \
        what_changed_in_nextcloud_while_the_daemon_was_dead_is_shown_once_it_is_back \
        a_folder_nextcloud_refuses_to_list_keeps_what_is_in_it \
        a_server_in_maintenance_takes_nothing_away \
        a_daemon_started_again_lists_only_what_changed \
        a_server_restored_from_a_backup_takes_nothing_away_and_a_new_folder_goes_on \
        a_large_drive_is_whole_after_a_service_killed_over_and_over; do
        folder_scenario $name
    done
}
