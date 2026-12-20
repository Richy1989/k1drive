# The scenarios of reading while something goes wrong or goes on beside it: a download that
# fails, a folder forgotten, a free-up, a slow file, many readers, a full disk. In each, a
# reader gets the file's content or an error, never bytes that are not the file's. Sourced by
# guest.sh; each scenario has a read-only folder of its own (scenario_folder.sh).

# seed_random <id> <parent id> <name> <bytes>: a file of random bytes in OneDrive; what it
# holds stays in $SRC/seed-<id>.
seed_random() {
    head -c "$4" /dev/urandom > "$SRC/seed-$1"
    onedrive file "$1" "$2" "$3" "$SRC/seed-$1" > /dev/null
}

# is_seed <path> <id>: whether a read of the path gives what OneDrive holds of the item.
is_seed() { user "cmp -s '$1' '$SRC/seed-$2'"; }

# check_read_gives_the_file_or_fails <path> <id>: a read gives the file whole or an error, and
# after an error the file is shown as downloaded only if it is whole.
check_read_gives_the_file_or_fails() {
    if user "cat '$1' > '$SRC/got' 2> /dev/null"; then
        check "a read that went through gave the file whole" "$(cmp "$SRC/got" "$SRC/seed-$2" 2>&1 && echo equal)" equal
    else
        echo "    ok    the read was given an error"
        # The download that goes on behind the reads may have ended whole meanwhile, by its own tries: only a
        # file that is not whole must not be shown as downloaded.
        if [ "$(state_of "$1")" = hydrated ]; then
            check "after a read that failed, a file shown as downloaded is whole" "$(is_seed "$1" "$2" && echo equal)" equal
        else
            echo "    ok    after a read that failed, the file is not shown as downloaded"
        fi
    fi
}

download_cut_off_gives_no_wrong_bytes() {
    begin_folder
    seed_random X R big.bin 8388608
    register_folder read-only
    # The next downloads of the whole file end after 1 MiB.
    onedrive cut X 1048576 6 > /dev/null
    check_read_gives_the_file_or_fails big.bin X
    check "its size is still the file's" "$(user "stat -c %s big.bin")" 8388608
    check_holds "a download asked for by name does not end as if it were whole" "$(daemon hydrate "$F/big.bin"; is_seed big.bin X && echo ' equal')" equal
    for _ in 1 2 3 4 5 6; do user "cat big.bin > /dev/null 2>&1" && break; done
    check "a later read gives the file whole" "$(is_seed big.bin X && echo equal)" equal
    check_state big.bin hydrated
}

# A download asked for by name whose every try OneDrive ends after the first half: it fails,
# keeps what it has with the place it is checked up to, and the next asking goes on from
# there. (A file that is read, as `cat` reads it, is not cut by these answers: its reads ask
# for ranges, which the first half answers rightly.)
download_cut_off_keeps_what_it_has_and_goes_on_from_there() {
    begin_folder
    seed_random X R big.bin 41943040
    register_folder read-only
    # As many as the download tries before it gives up.
    onedrive cut X 20971520 3 > /dev/null
    check_holds "the download fails" "$(daemon hydrate "$F/big.bin")" "refused"
    check "the file is not shown as downloaded" "$(state_of big.bin)" online-only
    local left
    left=$(daemon staged)
    check_holds "the first half is kept, unfinished" "$left" "[(20971520, Some("
    check "OneDrive was asked three times" "$(onedrive count GET dl/X)" 3
    check "asked again, the download ends" "$(daemon hydrate "$F/big.bin")" downloaded
    check "with one more request" "$(onedrive count GET dl/X)" 4
    check "nothing is left unfinished" "$(daemon staged)" "[]"
    check "the file is whole" "$(is_seed big.bin X && echo equal)" equal
    check_state big.bin hydrated
}

# OneDrive changes the file while its first version is still being downloaded: what the
# folder shows afterwards is the version OneDrive holds now.
file_changed_in_onedrive_during_its_download_is_read_as_it_is_now() {
    begin_folder
    seed_random X R big.bin 4194304
    register_folder read-only
    onedrive delay GET dl/X 3000 1 > /dev/null
    user "cat big.bin > /dev/null 2>&1" &
    local reader=$!
    sleep 1
    cp "$SRC/seed-X" "$SRC/first"
    head -c 4194304 /dev/urandom > "$SRC/seed-X"
    onedrive edit X "$SRC/seed-X" > /dev/null
    daemon refresh > /dev/null
    wait $reader
    sleep 3
    check "a read gives the version OneDrive holds now" "$(is_seed big.bin X && echo equal || { user "cmp -s big.bin '$SRC/first'" && echo "the version before the change"; })" equal
    daemon refresh > /dev/null
    sleep 1
    check "and still does after a cycle" "$(is_seed big.bin X && echo equal || { user "cmp -s big.bin '$SRC/first'" && echo "the version before the change"; })" equal
}

download_in_flight_when_the_folder_is_forgotten_leaves_no_wrong_bytes() {
    begin_folder
    seed_random X R big.bin 4194304
    register_folder read-only
    onedrive delay GET dl/X 3000 1 > /dev/null
    user "cat big.bin > '$SRC/got' 2> /dev/null; echo \$? > '$SRC/got.status'" &
    local reader=$!
    sleep 1
    check "forgotten while the reader waits" "$(daemon forget)" forgotten
    wait $reader
    if [ "$(cat "$SRC/got.status")" = 0 ]; then
        check "the reader that got the file got it whole" "$(cmp -s "$SRC/got" "$SRC/seed-X" && echo equal)" equal
    else
        echo "    ok    the reader was given an error"
    fi
    check "the mount is off the folder" "$(mounted "$F" && echo mounted || echo off)" off
    check "nothing of the file is left in the folder itself" "$(user "ls -A" | tr '\n' ' ')" ""
    daemon register "$F" > /dev/null
    wait_for_folder read-only
    check "registered again, the file is not shown as downloaded" "$(state_of big.bin)" online-only
    check "and is read whole" "$(is_seed big.bin X && echo equal)" equal
}

free_up_while_a_reader_holds_the_file_gives_it_no_wrong_bytes() {
    begin_folder
    seed_random X R big.bin 2097152
    register_folder read-only
    download big.bin
    # A reader that stops in the middle of the file for two seconds.
    $U python3 -c "
import sys, time
with open(sys.argv[1], 'rb') as f:
    start = f.read(65536)
    time.sleep(2)
    rest = f.read()
open(sys.argv[2], 'wb').write(start + rest)" "$F/big.bin" "$SRC/got" &
    local reader=$!
    sleep 0.5
    echo "    note  the free-up while the file is held open: $(daemon dehydrate "$F/big.bin")"
    wait $reader
    check "the reader got the file whole" "$(cmp -s "$SRC/got" "$SRC/seed-X" && echo equal)" equal
    check "a read afterwards gives the file whole" "$(is_seed big.bin X && echo equal)" equal
}

# A reader that waits for OneDrive and is killed is let go at once. `cat` reads through the
# kernel's cache, whose wait the kernel lets a killed program out of by itself; `dd iflag=direct`
# asks the mount for every read, and the kernel's interrupt gives that read up, its fetch with it:
# the file is not downloaded by it. A signal the program handles gives the read up as well, with
# EINTR, and the program reads again: `dd` takes SIGUSR1, which asks it where it is, and goes on.
reader_killed_while_it_waits_for_onedrive_is_let_go_at_once() {
    begin_folder
    seed_file C R cached.txt 'slow to arrive'
    seed_file D R direct.txt 'slow to arrive'
    seed_file E R again.txt 'read again'
    register_folder read-only
    local reader status
    onedrive delay GET dl/C 6000 1 > /dev/null
    $U cat "$F/cached.txt" > /dev/null 2>&1 &
    reader=$!
    sleep 1
    check "cat waits for the file's bytes" "$(alive $reader && echo waits)" waits
    # Not SIGINT: a background command of a script ignores it.
    kill -TERM $reader
    check_within 1 "cat is gone within a second of SIGTERM" gone $reader
    wait $reader 2> /dev/null
    onedrive delay GET dl/D 6000 1 > /dev/null
    $U dd if="$F/direct.txt" of=/dev/null iflag=direct bs=4096 status=none &
    reader=$!
    sleep 1
    check "dd iflag=direct waits for the file's bytes" "$(alive $reader && echo waits)" waits
    kill -TERM $reader
    check_within 1 "dd is gone within a second of SIGTERM" gone $reader
    wait $reader 2> /dev/null
    sleep 6
    check "the read given up downloaded nothing" "$(state_of direct.txt)" online-only
    onedrive delay GET dl/E 3000 1 > /dev/null
    $U dd if="$F/again.txt" of="$SRC/got" iflag=direct bs=4096 status=none 2> "$SRC/dd.err" &
    reader=$!
    sleep 1
    check "dd iflag=direct waits again" "$(alive $reader && echo waits)" waits
    kill -USR1 $reader
    wait $reader
    status=$?
    check "dd, told SIGUSR1 while it waits, ends well" "$status" 0
    check_lacks "and is told no error" "$(cat "$SRC/dd.err")" error
    check "and has read the file whole" "$(cat "$SRC/got")" 'read again'
}

slow_download_does_not_stall_another_file() {
    begin_folder
    seed_random X R slow.bin 1048576
    seed_random Y R other.bin 1048576
    register_folder read-only
    onedrive delay GET dl/X 6000 1 > /dev/null
    user "cat slow.bin > '$SRC/got'" &
    local reader=$! began ended
    sleep 1
    began=$(date +%s%N)
    check "the other file is read whole meanwhile" "$(is_seed other.bin Y && echo equal)" equal
    ended=$(date +%s%N)
    check "within three seconds" "$([ $(((ended - began) / 1000000)) -lt 3000 ] && echo yes || echo "no: $(((ended - began) / 1000000)) ms")" yes
    check "while the slow file still waits" "$(state_of slow.bin)" online-only
    wait $reader
    check "the slow file is read whole in the end" "$(cmp -s "$SRC/got" "$SRC/seed-X" && echo equal)" equal
}

many_files_read_at_once_all_get_their_content() {
    begin_folder
    seed_folder M R many
    for n in $(seq -w 1 200); do seed_file M$n M f$n.txt "the content of file $n, which no other file has"; done
    register_folder read-only
    # The first cycle is over before all it listed is placed.
    all_shown() { [ "$(user 'ls many 2> /dev/null | wc -l')" = 200 ]; }
    wait_for 20 all_shown
    check "all 200 are shown" "$(user 'ls many | wc -l')" 200
    mkdir "$SRC/got"
    chown 1000:1000 "$SRC/got"
    user "ls many | xargs -P 64 -I{} sh -c 'cat many/{} > $SRC/got/{} 2> /dev/null || echo {} >> $SRC/refused'"
    check "every reader was answered with the file" "$(cat "$SRC/refused" 2> /dev/null | wc -l)" 0
    local wrong=0
    for n in $(seq -w 1 200); do cmp -s "$SRC/got/f$n.txt" "$SRC/seed-M$n" || wrong=$((wrong + 1)); done
    check "no reader got bytes that are not the file's" "$wrong" 0
    check "all 200 were read" "$(ls "$SRC/got" | wc -l)" 200
}

download_onto_a_full_disk_fails_and_works_once_there_is_room() {
    begin_folder small-disk
    seed_random X R big.bin 8388608
    register_folder read-only
    # The disk filled to its last byte, and then 2 MiB given back: a download begins and
    # cannot end.
    user "dd if=/dev/zero of=../ballast bs=1M 2> /dev/null; dd if=/dev/zero of=../ballast bs=1 oflag=append conv=notrunc 2> /dev/null; sync; truncate -s -2M ../ballast; sync"
    check_read_gives_the_file_or_fails big.bin X
    check_holds "a download asked for by name is refused" "$(daemon hydrate "$F/big.bin")" "refused"
    check "the file is not shown as downloaded" "$(state_of big.bin)" online-only
    check "the folder still answers" "$(user "ls")" big.bin
    user "rm ../ballast; sync"
    check "with room again, the download goes through" "$(daemon hydrate "$F/big.bin")" downloaded
    check "and the file is read whole" "$(is_seed big.bin X && echo equal)" equal
    check_state big.bin hydrated
}

# OneDrive asks the account to wait (a throttle with a Retry-After): a file that is not on
# this computer is refused at once, with "Resource temporarily unavailable", and not kept for
# the wait; what is on this computer and what the store answers goes on; after the wait the
# same read gives the file. The wait is started by a refused write (a new directory): the
# service of this suite waits out a refused read for 20 ms at most (`fuse-service.rs`,
# `RetryPolicy`), and a refused write tells the pool the whole Retry-After.
read_while_onedrive_asks_to_wait_fails_at_once_and_works_after() {
    begin_folder
    seed_random X R away.bin 1048576
    seed_random Y R here.bin 1048576
    register_folder
    check_holds "a file is downloaded before the wait" "$(daemon hydrate "$F/here.bin")" downloaded
    onedrive throttle POST children 0 8 1 > /dev/null
    user "mkdir made"
    asked_to_wait() { [ "$(onedrive count POST children)" -ge 1 ]; }
    check_within 30 "OneDrive asked to wait" asked_to_wait
    sleep 0.5
    local began ended
    began=$(date +%s%N)
    check_holds "a read of a file that is not on this computer says so" "$(user "cat away.bin 2>&1 > /dev/null")" "Resource temporarily unavailable"
    ended=$(date +%s%N)
    check "within two seconds, not after the wait" "$([ $(((ended - began) / 1000000)) -lt 2000 ] && echo yes || echo "no: $(((ended - began) / 1000000)) ms")" yes
    check "the errno is EAGAIN" "$(errno_of "open('away.bin', 'rb').read(1)")" EAGAIN
    check_holds "a download asked for by name is refused" "$(daemon hydrate "$F/away.bin")" "refused"
    check "the file is still not on this computer" "$(state_of away.bin)" online-only
    check "a file that is on this computer is read whole" "$(is_seed here.bin Y && echo equal)" equal
    check "its attributes are answered" "$(user "stat -c %s away.bin")" 1048576
    check_holds "the folder is listed" "$(user "ls")" away.bin
    sleep 9
    check "after the wait the file is read whole" "$(is_seed away.bin X && echo equal)" equal
}

# The group: every scenario of reading beside a fault.
file_reads() {
    echo "==== reading beside a fault ===="
    ip link set lo up
    for name in \
        download_cut_off_gives_no_wrong_bytes \
        download_cut_off_keeps_what_it_has_and_goes_on_from_there \
        file_changed_in_onedrive_during_its_download_is_read_as_it_is_now \
        download_in_flight_when_the_folder_is_forgotten_leaves_no_wrong_bytes \
        free_up_while_a_reader_holds_the_file_gives_it_no_wrong_bytes \
        reader_killed_while_it_waits_for_onedrive_is_let_go_at_once \
        slow_download_does_not_stall_another_file \
        many_files_read_at_once_all_get_their_content \
        read_while_onedrive_asks_to_wait_fails_at_once_and_works_after \
        download_onto_a_full_disk_fails_and_works_once_there_is_room; do
        folder_scenario $name
    done
}
