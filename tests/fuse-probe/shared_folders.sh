# The scenarios of folders shared with the account and added to its files
# (docs/design/shared-folders.md): the shortcut shown as a directory with the shared folder's
# items, which sync both ways in the owner's drive, pinned and freed up like any other; every
# change made in one that can be edited, offline and through a killed upload too; a folder
# shared to view only, which takes no change while its shortcut is renamed; what the owner
# changes, beside a change made here; a change that waits while its folder is view only, not
# reachable or its owner's drive full; what is removed in one, which waits for the person's answer
# or for the folder itself to go, as it does when it is moved out; a shortcut, and a folder that
# holds one, moved within the account's files alone; a shortcut that comes to a folder inside
# another's, a folder the owner moves from one shared folder into another, and a shortcut that
# comes to the name of a directory made here; and a shortcut removed here
# or on the web, which removes the shortcut and nothing that is shared, and one into a SharePoint
# library, which is not synced.
# Sourced by guest.sh; each scenario has a folder of its own (scenario_folder.sh).
#
# No id a scenario gives what it seeds is `N<n>`: the fake gives those to what is made in it.

# seed_folder_of_ann <access>: Ann's drive `d2`, with her folder `T` that holds `x.txt`, shared
# with the account with <access> (read, write).
seed_folder_of_ann() {
    onedrive drive d2 folder T R Trips > /dev/null
    printf '%s' 'in the shared folder' > "$SRC/seed-X"
    onedrive drive d2 file X T x.txt "$SRC/seed-X" > /dev/null
    onedrive access d2 T "$1" > /dev/null
}

# seed_shared_folder <access>: the same, and the account's shortcut `S` to it, `Trips`, at the top
# of its files.
seed_shared_folder() {
    seed_folder_of_ann "$1"
    onedrive shortcut S R Trips d2 T > /dev/null
}

# shared_of <path in the folder>: what the mount's `user.k1drive.shared` says; `none` for what is
# no folder shared with the account.
shared_of() {
    $U python3 -c "
import os, sys
try:
    print(os.getxattr(sys.argv[1], 'user.k1drive.shared').decode())
except OSError:
    print('none')" "$F/$1"
}

# What a scenario waits for: Ann's drive, and the folder.
shared_drive_holds() { [ "$(onedrive drive d2 compare "$1" "$2")" = equal ]; }
shared_drive_has() { [ "$(onedrive drive d2 id "$1")" != absent ]; }
shared_drive_lacks() { [ "$(onedrive drive d2 id "$1")" = absent ]; }
folder_shows() { [ "$(user "cat '$1'" 2>&1)" = "$2" ]; }
shared_folders_say() { case "$(daemon shared-folders)" in *"$1"*) return 0 ;; esac; return 1; }
upload_queue_says() { case "$(daemon upload-queue)" in *"$1"*) return 0 ;; esac; return 1; }
removals_waiting_are() { [ "$(daemon removals)" = "$1" ]; }
shared_is() { [ "$(shared_of "$1")" = "$2" ]; }
listing_is() { [ "$(listing)" = "$1" ]; }

# refresh_until <seconds> <command…>: a refresh every 3 s until the command succeeds; whether it
# did. What the daemon lists or tries again by itself only minutes later comes by it.
refresh_until() {
    local until=$(($(date +%s) + $1))
    shift
    while [ "$(date +%s)" -lt "$until" ]; do
        daemon refresh > /dev/null
        wait_for 3 "$@" && return 0
    done
    return 1
}

# check_after_refresh <seconds> <what> <command…>: as check_within, the folder refreshed meanwhile.
check_after_refresh() {
    local seconds=$1 what=$2
    shift 2
    if refresh_until "$seconds" "$@"; then
        echo "    ok    $what"
    else
        echo "    FAIL  $what: not within $seconds s, refreshed"
        FAILED_CHECKS=$((FAILED_CHECKS + 1))
    fi
}

folder_shared_with_the_account_is_shown_at_its_shortcut_and_synced_both_ways() {
    begin_folder
    seed_folder D R docs
    seed_file A R a.txt 'mine'
    seed_shared_folder write
    register_folder
    wait_for 20 folder_has Trips/x.txt
    check_folder_holds Trips/x.txt 'in the shared folder'
    check "it says it is shared with the account, which may edit it" "$(shared_of Trips)" write
    check "a folder of the account's own says nothing of it" "$(shared_of docs)" none

    user "printf 'written here' > Trips/new.txt"
    check_within 30 "a file made in it goes to Ann's drive" shared_drive_holds Trips/new.txt "$(expected 'written here')"
    check "and not to the account's" "$(onedrive id Trips/new.txt)" absent
    user "mv Trips/new.txt Trips/renamed.txt"
    check_within 30 "a rename in it is made in Ann's drive" shared_drive_has Trips/renamed.txt
    check "under the item it had" "$(onedrive drive d2 id Trips/new.txt)" absent

    check "a rename out of it is refused as one across filesystems" "$(errno_of "os.rename('Trips/x.txt', 'x.txt')")" EXDEV
    check "and one into it" "$(errno_of "os.rename('a.txt', 'Trips/a.txt')")" EXDEV
    user "mv a.txt Trips/"
    check_within 30 "mv copies the file into it" shared_drive_holds Trips/a.txt "$(expected mine)"
    check_within 30 "and removes it from the account's files" onedrive_lacks a.txt

    printf '%s' 'edited by Ann' > "$SRC/edited"
    onedrive drive d2 edit X "$SRC/edited" > /dev/null
    daemon refresh > /dev/null
    check_within 30 "an edit Ann made arrives on a refresh" folder_shows Trips/x.txt 'edited by Ann'
    check_sent
}

folder_shared_to_view_only_takes_no_change_and_its_shortcut_is_renamed() {
    begin_folder
    seed_file A R a.txt 'mine'
    seed_shared_folder read
    register_folder
    wait_for 20 folder_has Trips/x.txt
    check "it says it is shared to view only" "$(shared_of Trips)" read
    check_folder_holds Trips/x.txt 'in the shared folder'
    check "a file made in it is refused" "$(errno_of "open('Trips/new.txt', 'w')")" EROFS
    check "an edit of its file" "$(errno_of "open('Trips/x.txt', 'a')")" EROFS
    check "a removal" "$(errno_of "os.remove('Trips/x.txt')")" EROFS
    check "a rename in it" "$(errno_of "os.rename('Trips/x.txt', 'Trips/y.txt')")" EROFS
    check "a directory made in it" "$(errno_of "os.mkdir('Trips/plans')")" EROFS
    check "its file truncated" "$(errno_of "os.truncate('Trips/x.txt', 0)")" EROFS
    check "its file's mode changed" "$(errno_of "os.chmod('Trips/x.txt', 0o600)")" EROFS
    check "a file of the account's moved into it" "$(errno_of "os.rename('a.txt', 'Trips/a.txt')")" EXDEV
    check "and copied into it, as mv does then" "$(errno_of "open('Trips/a.txt', 'w')")" EROFS
    check "rm -r of it stops at what is in it" "$(user "rm -r Trips 2>&1" | grep -c 'Read-only file system')" 1
    check_folder_holds Trips/x.txt 'in the shared folder'
    check "the shortcut stays in the account's files" "$(onedrive id Trips)" S

    user "mv Trips Plans"
    check_within 30 "the shortcut, the account's own item, is renamed in its drive" onedrive_has Plans
    check "it is the same shortcut" "$(onedrive id Plans)" S
    check_folder_holds Plans/x.txt 'in the shared folder'
    check "what is shared is as it was" "$(onedrive drive d2 compare Trips/x.txt "$SRC/seed-X")" equal
    check "nothing was sent to Ann's drive" \
        "$(onedrive count PATCH drives/d2) $(onedrive count POST drives/d2) $(onedrive count PUT drives/d2) $(onedrive count DELETE drives/d2)" "0 0 0 0"
    check_sent
}

shortcut_removed_in_the_folder_goes_and_what_is_shared_stays() {
    begin_folder
    seed_shared_folder write
    register_folder
    wait_for 20 folder_has Trips/x.txt
    user "rm -r Trips"
    check_within 30 "the shortcut goes from the account's files" onedrive_lacks Trips
    check "to the account's bin" "$(onedrive bin)" S
    check "the shared folder's file stays in Ann's drive" "$(onedrive drive d2 compare Trips/x.txt "$SRC/seed-X")" equal
    check "nothing of hers went to her bin" "$(onedrive drive d2 bin)" ""
    check "nothing was removed in her drive" "$(onedrive count DELETE drives/d2)" 0
    check "the folder shows it no more" "$(listing)" ""
    check_sent
}

# Ann's folder with folders below it: shown below the shortcut, read from her drive, kept on this
# computer by a pin and freed up again, as the account's own.
shared_folder_is_shown_downloaded_pinned_and_freed_up() {
    begin_folder
    seed_shared_folder write
    onedrive drive d2 folder U T sub > /dev/null
    onedrive drive d2 folder V U deep > /dev/null
    printf '%s' 'far below' > "$SRC/seed-Y"
    onedrive drive d2 file Y V y.txt "$SRC/seed-Y" > /dev/null
    register_folder
    wait_for 20 folder_has Trips/sub/deep/y.txt
    check "all that is below it is shown" "$(listing)" "Trips Trips/sub Trips/sub/deep Trips/sub/deep/y.txt Trips/x.txt"
    check "a file not read yet is not on this computer" "$(state_of Trips/x.txt)" online-only
    check_folder_holds Trips/sub/deep/y.txt 'far below'
    check "it is read from Ann's drive" "$([ "$(onedrive count GET drives/d2/dl/Y)" -ge 1 ] && echo yes || echo no)" yes
    check "pinned" "$(daemon pin "$F/Trips")" "1 pinned"
    check_within 30 "the pin downloads what is below it" state_is Trips/x.txt hydrated
    check "unpinned" "$(daemon unpin "$F/Trips")" "1 unpinned"
    check_holds "freed up" "$(daemon free-up "$F/Trips/x.txt")" "files: 1"
    check_state Trips/x.txt online-only
    check_folder_holds Trips/x.txt 'in the shared folder'
    check_sent
}

# Each kind of change a person makes in a folder shared to edit: it is made in Ann's drive, under
# the item it was, and nowhere in the account's; a removal goes to her bin once it is answered so,
# and an upload whose last answer is lost is not sent twice.
every_change_in_a_shared_folder_goes_to_its_owners_drive() {
    begin_folder
    seed_file A R a.txt 'mine'
    seed_shared_folder write
    register_folder
    wait_for 20 folder_has Trips/x.txt

    user "mkdir Trips/plans && printf 'one' > Trips/plans/one.txt && printf 'two' > Trips/plans/two.txt"
    check_within 30 "a folder made in it and its files go to Ann's drive" shared_drive_holds Trips/plans/two.txt "$(expected two)"
    check_within 30 "both of them" shared_drive_holds Trips/plans/one.txt "$(expected one)"
    check "and not to the account's" "$(onedrive paths)" "Trips a.txt"
    user "printf ' and more' >> Trips/x.txt"
    check_within 30 "an edit goes to Ann's drive" shared_drive_holds Trips/x.txt "$(expected 'in the shared folder and more')"
    check "under the item it was" "$(onedrive drive d2 id Trips/x.txt)" X
    local one
    one=$(onedrive drive d2 id Trips/plans/one.txt)
    user "mv Trips/plans/one.txt Trips/one.txt"
    check_within 30 "a move in it is made in Ann's drive" shared_drive_has Trips/one.txt
    check "the same item" "$(onedrive drive d2 id Trips/one.txt)" "$one"

    onedrive lose PUT drives/d2/upload 1 > /dev/null
    head -c 1048576 /dev/urandom > "$SRC/large"
    chown 1000:1000 "$SRC/large"
    user "cp '$SRC/large' Trips/large.bin"
    check_within 60 "a file whose last answer is lost is in Ann's drive" shared_drive_holds Trips/large.bin "$SRC/large"
    check_sent 60
    check "sent in one upload" "$(onedrive count POST large.bin)" 1

    user "mv Trips/one.txt one.txt"
    check_onedrive_holds one.txt one
    user "rm Trips/x.txt"
    user "rm -r Trips/plans"
    check_within 30 "what was removed and moved out waits for an answer" removals_waiting_are "$F/Trips 4"
    check "and Ann's drive holds it" "$(onedrive drive d2 bin)" ""
    check "answered to delete" "$(daemon delete-removed "$F/Trips")" "4 deleted"
    check_within 30 "the file moved out leaves Ann's drive" shared_drive_lacks Trips/one.txt
    check_holds "to her bin" "$(onedrive drive d2 bin)" "$one"
    check_within 30 "the file removed leaves it" shared_drive_lacks Trips/x.txt
    check_within 30 "and the folder with what is in it" shared_drive_lacks Trips/plans
    check_holds "to her bin too" "$(onedrive drive d2 bin)" X
    check "nothing waits for an answer any more" "$(daemon removals)" ""
    check "the shortcut stays" "$(onedrive id Trips)" S
    check_sent
    check "Ann's drive holds what the folder holds" "$(onedrive drive d2 paths)" "Trips Trips/large.bin"
    check "and the folder the same" "$(listing)" "Trips Trips/large.bin a.txt one.txt"
}

# What Ann does to her folder comes here: a file and a folder made, a file renamed, moved and
# removed. A file changed here and by her is kept both ways, the copy beside it in her folder.
changes_the_owner_makes_arrive_and_one_made_on_both_sides_keeps_both() {
    begin_folder
    seed_shared_folder write
    for n in 1 2 3; do
        printf 'file %s' "$n" > "$SRC/seed-F$n"
        onedrive drive d2 file F$n T n$n.txt "$SRC/seed-F$n" > /dev/null
    done
    register_folder
    wait_for 20 folder_has Trips/n3.txt

    printf 'new of Ann' > "$SRC/new"
    onedrive drive d2 file M T new.txt "$SRC/new" > /dev/null
    onedrive drive d2 folder G T gear > /dev/null
    onedrive drive d2 rename F1 T renamed.txt > /dev/null
    onedrive drive d2 rename F2 G n2.txt > /dev/null
    onedrive drive d2 trash F3 > /dev/null
    check_after_refresh 30 "a file Ann made arrives" folder_shows Trips/new.txt 'new of Ann'
    check_within 20 "with all she did" listing_is "Trips Trips/gear Trips/gear/n2.txt Trips/new.txt Trips/renamed.txt Trips/x.txt"

    user "cat Trips/x.txt > /dev/null"
    onedrive outage on > /dev/null
    user "printf 'of this computer' > Trips/x.txt"
    wait_for 10 upload_queue_has_rows
    printf 'of Ann' > "$SRC/theirs"
    onedrive drive d2 edit X "$SRC/theirs" > /dev/null
    daemon refresh > /dev/null
    sleep 2
    onedrive outage off > /dev/null
    check_within 60 "this computer's version is kept beside it" user "ls Trips | grep -q '^x-.*\.txt\$'"
    local copy
    copy=$(user "ls Trips | grep '^x-.*\.txt\$'" | head -1)
    check_folder_holds "Trips/$copy" 'of this computer'
    check_within 60 "in Ann's folder too" shared_drive_holds "Trips/$copy" "$(expected 'of this computer')"
    check "beside her version" "$(onedrive drive d2 compare Trips/x.txt "$SRC/theirs")" equal
    check_within 10 "which the folder shows" folder_shows Trips/x.txt 'of Ann'
    check_sent 60
}

# The network goes: every change made in a shared folder meanwhile waits here, and goes once
# when the network is back, beside what Ann did meanwhile.
changes_made_in_a_shared_folder_offline_go_once_the_network_is_back() {
    begin_folder
    seed_shared_folder write
    for n in 1 2; do
        printf 'file %s' "$n" > "$SRC/seed-F$n"
        onedrive drive d2 file F$n T n$n.txt "$SRC/seed-F$n" > /dev/null
    done
    register_folder
    wait_for 20 folder_has Trips/n2.txt
    user "cat Trips/x.txt Trips/n1.txt Trips/n2.txt > /dev/null"

    ip link set lo down
    user "printf 'made offline' > Trips/made.txt"
    user "printf ' edited offline' >> Trips/x.txt"
    user "mv Trips/n1.txt Trips/moved.txt"
    user "rm Trips/n2.txt"
    check_within 20 "the changes wait" upload_queue_has_rows
    check_within 10 "the removal for an answer" removals_waiting_are "$F/Trips 1"
    check "which is given offline too" "$(daemon delete-removed "$F/Trips")" "1 deleted"
    check "and are shown here" "$(listing)" "Trips Trips/made.txt Trips/moved.txt Trips/x.txt"
    printf 'of Ann offline' > "$SRC/ann"
    onedrive drive d2 file M T ann.txt "$SRC/ann" > /dev/null
    sleep 5
    check "nothing reached Ann's drive" "$(onedrive drive d2 paths)" "Trips Trips/ann.txt Trips/n1.txt Trips/n2.txt Trips/x.txt"
    ip link set lo up

    check_after_refresh 120 "a file made offline is in Ann's drive" shared_drive_holds Trips/made.txt "$(expected 'made offline')"
    check_within 60 "an edit" shared_drive_holds Trips/x.txt "$(expected 'in the shared folder edited offline')"
    check_within 60 "a rename" shared_drive_has Trips/moved.txt
    check "of the item it was" "$(onedrive drive d2 id Trips/moved.txt)" F1
    check_within 60 "and a removal" shared_drive_lacks Trips/n2.txt
    check_after_refresh 30 "what Ann made meanwhile arrives" folder_shows Trips/ann.txt 'of Ann offline'
    check_sent 60
    check "each was sent once" "$(onedrive count POST made.txt) $(onedrive count DELETE drives/d2/items/F2)" "1 1"
}

# A change made in a shared folder waits while the folder takes none: its owner made it view
# only, stopped sharing it, or has no space left; and goes once it takes changes again.
change_waits_while_its_shared_folder_is_view_only_unreachable_or_full() {
    begin_folder
    seed_shared_folder write
    register_folder
    wait_for 20 folder_has Trips/x.txt
    user "cat Trips/x.txt > /dev/null"

    onedrive outage on > /dev/null
    user "printf ' made view only' >> Trips/x.txt"
    wait_for 10 upload_queue_has_rows
    onedrive access d2 T read > /dev/null
    onedrive outage off > /dev/null
    check_after_refresh 60 "the change waits for the folder to take it" upload_queue_says shared-read-only
    check_within 10 "the folder is said to be view only" shared_is Trips read
    check "and takes no more" "$(errno_of "open('Trips/more.txt', 'w')")" EROFS
    check "Ann's drive keeps her version" "$(onedrive drive d2 compare Trips/x.txt "$SRC/seed-X")" equal
    onedrive access d2 T write > /dev/null
    check_after_refresh 60 "the change goes once Ann lets it" shared_drive_holds Trips/x.txt "$(expected 'in the shared folder made view only')"
    check_sent 30

    onedrive access d2 T none > /dev/null
    check_after_refresh 60 "a folder Ann stopped sharing is said to be unreachable" shared_folders_say unreachable
    user "printf 'made unreachable' > Trips/late.txt"
    sleep 5
    check "its files stay here, and what is made in it waits" "$(listing)" "Trips Trips/late.txt Trips/x.txt"
    check "nothing of it reaches Ann's drive" "$(onedrive drive d2 id Trips/late.txt)" absent
    onedrive access d2 T write > /dev/null
    check_after_refresh 60 "it goes once she shares it again" shared_drive_holds Trips/late.txt "$(expected 'made unreachable')"
    check_after_refresh 30 "and the folder syncs" shared_folders_say syncing

    onedrive drive d2 free 0 > /dev/null
    user "printf 'no space at Ann' > Trips/full.txt"
    check_within 30 "a file with no space in Ann's drive waits for it" upload_queue_says owner-full
    user "printf 'mine' > own.txt"
    check_onedrive_holds own.txt mine
    onedrive drive d2 free unlimited > /dev/null
    check_after_refresh 120 "it goes once there is room" shared_drive_holds Trips/full.txt "$(expected 'no space at Ann')"
    check_sent 60
}

# The shortcut removed on the web, beside a change here not sent yet: the folder goes, and the
# changed file stays, sent as new into the account's own files; nothing of Ann's is touched.
shortcut_removed_on_the_web_takes_the_folder_and_keeps_an_unsent_change() {
    begin_folder
    seed_shared_folder write
    printf '%s' 'of Ann alone' > "$SRC/seed-Y"
    onedrive drive d2 file Y T y.txt "$SRC/seed-Y" > /dev/null
    register_folder
    wait_for 20 folder_has Trips/y.txt
    user "cat Trips/x.txt Trips/y.txt > /dev/null"
    onedrive outage on > /dev/null
    user "printf ' and unsent' >> Trips/x.txt"
    wait_for 10 upload_queue_has_rows
    onedrive trash S > /dev/null
    check_after_refresh 30 "what was not changed here goes" folder_lacks Trips/y.txt
    onedrive outage off > /dev/null
    check_within 90 "what was changed here is in the account's own files" onedrive_holds Trips/x.txt "$(expected 'in the shared folder and unsent')"
    check_folder_holds Trips/x.txt 'in the shared folder and unsent'
    check "Ann's drive is as it was" "$(onedrive drive d2 compare Trips/x.txt "$SRC/seed-X") $(onedrive drive d2 compare Trips/y.txt "$SRC/seed-Y")" "equal equal"
    check "nothing was sent to Ann's drive" "$(onedrive count PATCH drives/d2) $(onedrive count POST drives/d2) $(onedrive count PUT drives/d2) $(onedrive count DELETE drives/d2)" "0 0 0 0"
    check_sent 60
}

# The daemon killed while a large file goes into a shared folder: started again, it goes on in the
# same upload, and the folder is not listed or downloaded from the start.
upload_into_a_shared_folder_cut_by_a_kill_goes_on_where_it_stood() {
    begin_folder
    seed_shared_folder write
    register_folder
    wait_for 20 folder_has Trips/x.txt
    user "cat Trips/x.txt > /dev/null"
    onedrive throttle PUT drives/d2/upload 1 5 2 > /dev/null
    head -c 26214400 /dev/urandom > "$SRC/big"
    chown 1000:1000 "$SRC/big"
    user "cp '$SRC/big' Trips/big.bin"
    fragments_sent() { [ "$(onedrive count PUT drives/d2/upload)" -ge 3 ]; }
    check_within 60 "the session is half sent" fragments_sent
    local downloads
    downloads=$(onedrive count GET drives/d2/dl/X)
    kill_service
    check_lacks "Ann's drive does not hold the file whole yet" "$(onedrive drive d2 compare Trips/big.bin "$SRC/big")" equal
    restart_service
    check_within 90 "Ann's drive comes to hold the file whole" shared_drive_holds Trips/big.bin "$SRC/big"
    check_sent 30
    check "one upload session was opened, not two" "$(onedrive count POST big.bin)" 1
    check "a file downloaded before is not downloaded again" "$(onedrive count GET drives/d2/dl/X)" "$downloads"
    check_state Trips/x.txt hydrated
}

# Ann's folder with a folder in it, all read once: five items below the shortcut, which a move out
# takes one after another.
seed_folder_to_move_out() {
    seed_shared_folder write
    onedrive drive d2 folder U T sub > /dev/null
    for n in 1 2 3; do
        printf 'file %s' "$n" > "$SRC/seed-F$n"
        onedrive drive d2 file F$n U n$n.txt "$SRC/seed-F$n" > /dev/null
    done
    $U mkdir "$SRC/out"
}

# check_moved_out: the folder is gone from here, whole in `out`, its shortcut from the account's
# files, and nothing of it from Ann's drive.
check_moved_out() {
    check_within 30 "the shortcut goes from the account's files" onedrive_lacks Trips
    check "all of it is where it was moved" "$(cd "$SRC/out/Trips" && find . -type f | sort | xargs cat)" 'file 1file 2file 3in the shared folder'
    check "the folder shows it no more" "$(listing)" ""
    check_within 10 "nothing waits for an answer" removals_waiting_are ""
    check_sent
    check "Ann's drive holds all of it" "$(onedrive drive d2 paths)" "Trips Trips/sub Trips/sub/n1.txt Trips/sub/n2.txt Trips/sub/n3.txt Trips/x.txt"
    check "nothing was removed in it" "$(onedrive count DELETE drives/d2) $(onedrive drive d2 bin)" "0 "
}

# `mv` of a shared folder out of the account's: it copies all of it, then removes all of it and
# the shortcut's directory last.
shared_folder_moved_out_by_mv_is_copied_and_stays_in_its_owners_drive() {
    begin_folder
    seed_folder_to_move_out
    register_folder
    wait_for 20 folder_has Trips/sub/n3.txt
    user "mv Trips '$SRC/out/'"
    check_moved_out
}

# The same by a file manager: each file copied and removed before the next, the directories last;
# and slowly, so that each removal stands for seconds before the shortcut's comes.
shared_folder_moved_out_file_by_file_is_copied_and_stays_in_its_owners_drive() {
    begin_folder
    seed_folder_to_move_out
    register_folder
    wait_for 20 folder_has Trips/sub/n3.txt
    user "mkdir -p '$SRC/out/Trips/sub'"
    for file in x.txt sub/n1.txt sub/n2.txt sub/n3.txt; do
        user "cp 'Trips/$file' '$SRC/out/Trips/$file' && rm 'Trips/$file'"
        sleep 4
    done
    check "what was removed so far waits for an answer" "$(daemon removals)" "$F/Trips 4"
    check_holds "each file says why" "$(daemon upload-queue)" "Trips/sub/n1.txt blocked removal-not-confirmed"
    check "nothing of it was removed in Ann's drive" "$(onedrive count DELETE drives/d2)" 0
    user "rmdir Trips/sub"
    sleep 4
    user "rmdir Trips"
    check_moved_out
}

# A move out that stops half-way, across a restart of the service: what it removed waits still.
# Answered to delete, it goes to Ann's bin, and the rest stays; what is removed after that waits
# for an answer of its own, and answered to restore it is here again, under the item it is.
removals_in_a_shared_folder_wait_across_a_restart_for_their_answer() {
    begin_folder
    seed_folder_to_move_out
    register_folder
    wait_for 20 folder_has Trips/sub/n3.txt
    user "mkdir -p '$SRC/out/Trips/sub'"
    for file in x.txt sub/n1.txt; do
        user "cp 'Trips/$file' '$SRC/out/Trips/$file' && rm 'Trips/$file'"
    done
    check_within 10 "what was removed waits for an answer" removals_waiting_are "$F/Trips 2"
    kill_service
    restart_service
    check_within 20 "started again, it waits still" removals_waiting_are "$F/Trips 2"
    check "an answer for a folder of no such kind is refused" "$(daemon delete-removed "$F/Trips/sub" | cut -d: -f1)" refused
    daemon refresh > /dev/null
    sleep 3
    check "a refresh neither sends it nor brings it back" "$(onedrive count DELETE drives/d2) $(listing)" "0 Trips Trips/sub Trips/sub/n2.txt Trips/sub/n3.txt"

    check "answered to delete" "$(daemon delete-removed "$F/Trips")" "2 deleted"
    check_within 30 "the first file goes from Ann's drive" shared_drive_lacks Trips/x.txt
    check_within 30 "and the second" shared_drive_lacks Trips/sub/n1.txt
    check "nothing else of hers does" "$(onedrive drive d2 paths)" "Trips Trips/sub Trips/sub/n2.txt Trips/sub/n3.txt"
    check_sent

    user "rm -r Trips/sub"
    check_within 10 "a folder removed later waits with its files" removals_waiting_are "$F/Trips 3"
    sleep 3
    check "it is in Ann's drive" "$(onedrive drive d2 id Trips/sub/n2.txt)" F2
    check "answered to restore" "$(daemon restore-removed "$F/Trips")" "3 restored"
    check_within 20 "all of it is here again" listing_is "Trips Trips/sub Trips/sub/n2.txt Trips/sub/n3.txt"
    check_state Trips/sub/n2.txt online-only
    check_folder_holds Trips/sub/n2.txt 'file 2'
    check_within 10 "nothing waits for an answer" removals_waiting_are ""
    check_sent
    check "nothing more was removed in Ann's drive" "$(onedrive count DELETE drives/d2)" 2
    check "the shortcut stays" "$(onedrive id Trips)" S
}

# A file put in the place of another removes that one with no question asked: the person replaced
# it. The shortcut moves within the account's own files, and into another shared folder not at
# all: `mv` says so and copies nothing. So does a folder of the account's that holds the shortcut.
file_replaced_in_a_shared_folder_goes_unasked_and_a_shortcut_stays_in_the_accounts_files() {
    begin_folder
    seed_folder D R docs
    seed_shared_folder write
    printf 'second' > "$SRC/seed-Y"
    onedrive drive d2 file Y T y.txt "$SRC/seed-Y" > /dev/null
    onedrive drive d2 folder P R Plans > /dev/null
    onedrive access d2 P write > /dev/null
    onedrive shortcut S2 R Plans d2 P > /dev/null
    register_folder
    wait_for 20 folder_has Trips/y.txt
    wait_for 20 folder_has Plans
    user "mv Trips/x.txt Trips/y.txt"
    check_within 30 "Ann's drive holds the file at its new name" shared_drive_holds Trips/y.txt "$SRC/seed-X"
    check_within 30 "and not at the old" shared_drive_lacks Trips/x.txt
    check_sent
    check "nothing waits for an answer" "$(daemon removals)" ""

    check "a shortcut moved into another shared folder is refused" "$(errno_of "os.rename('Trips', 'Plans/Trips')")" EPERM
    check "mv says so" "$(user "mv Trips Plans/ 2>&1" | grep -c 'Operation not permitted')" 1
    check "and copies nothing" "$(listing)" "Plans Trips Trips/y.txt docs"
    user "mv Trips docs/"
    check_within 30 "into a folder of the account's own it moves" onedrive_has docs/Trips
    check "the same shortcut" "$(onedrive id docs/Trips)" S
    check_folder_holds docs/Trips/y.txt 'in the shared folder'
    check_sent

    # The account's folder that holds the shortcut now: it goes into no other shared folder either.
    local before
    before=$(listing)
    check "a folder with a shortcut in it moved into another shared folder is refused" "$(errno_of "os.rename('docs', 'Plans/docs')")" EPERM
    check "mv says so" "$(user "mv docs Plans/ 2>&1" | grep -c 'Operation not permitted')" 1
    check "and copies nothing" "$(listing)" "$before"
    user "mkdir projects && mv docs projects/"
    check_within 30 "into a folder of the account's own it moves" onedrive_has projects/docs/Trips
    check "the same shortcut" "$(onedrive id projects/docs/Trips)" S
    check_folder_holds projects/docs/Trips/y.txt 'in the shared folder'
    check_sent
    check "nothing waits for an answer" "$(daemon removals)" ""
}

# A shortcut that comes to a folder inside another shared folder, which the folder shows already:
# that folder is shown at its own shortcut from then on and nowhere else, with what was downloaded
# of it; the directory it is in looks empty and cannot be removed; what is made there goes into it;
# and removed here, it is the shortcut that goes, and the folder is where its owner has it again. So
# too when the shortcut is removed on the web, and then with what was downloaded of it.
shortcut_to_a_folder_inside_a_shared_one_takes_it_over_and_removes_nothing() {
    begin_folder
    seed_shared_folder write
    onedrive drive d2 folder P T plans > /dev/null
    onedrive drive d2 folder B P sub > /dev/null
    printf 'in the inner folder' > "$SRC/seed-C"
    onedrive drive d2 file C B c.txt "$SRC/seed-C" > /dev/null
    register_folder
    wait_for 20 folder_has Trips/plans/sub/c.txt
    check_folder_holds Trips/plans/sub/c.txt 'in the inner folder'
    check_state Trips/plans/sub/c.txt hydrated
    local downloads
    downloads=$(onedrive count GET drives/d2/dl/C)
    # The outer folder's next listing is one of changes.
    onedrive drive d2 file Y T y.txt "$SRC/seed-X" > /dev/null
    check_after_refresh 30 "what Ann adds arrives" folder_has Trips/y.txt

    onedrive shortcut S2 R Inner d2 B > /dev/null
    check_after_refresh 30 "the inner folder is shown at its own shortcut" folder_has Inner/c.txt
    check_after_refresh 30 "and not in the other any more" folder_lacks Trips/plans/sub
    check_folder_holds Inner/c.txt 'in the inner folder'
    check "what was downloaded of it is not downloaded again" "$(onedrive count GET drives/d2/dl/C)" "$downloads"
    check "nothing waits for an answer" "$(daemon removals)" ""

    user "printf 'made here' > Inner/new.txt"
    check_within 30 "a file made there goes into the folder it is" shared_drive_holds Trips/plans/sub/new.txt "$(expected 'made here')"
    check_sent
    daemon refresh > /dev/null
    check "and stays where it was made" "$(listing)" "Inner Inner/c.txt Inner/new.txt Trips Trips/plans Trips/x.txt Trips/y.txt"

    check "the directory that holds the inner folder is not removed" "$(errno_of "os.rmdir('Trips/plans')")" ENOTEMPTY
    check "nor with rm -r" "$(user "rm -r Trips/plans 2>&1" | grep -c 'Directory not empty')" 1
    check "the user is told at which shortcut what it holds is shown" "$(daemon activity | grep -o "shown-at-shortcut: $F/Inner" | wc -l)" 1
    check "nothing waits for an answer" "$(daemon removals)" ""
    check_sent

    user "rm -r Inner"
    check_within 30 "removed here, the shortcut goes" onedrive_lacks Inner
    check_after_refresh 30 "and the folder is in the other again" folder_has Trips/plans/sub/new.txt
    check_folder_holds Trips/plans/sub/c.txt 'in the inner folder'
    check "all of it, and once" "$(listing)" "Trips Trips/plans Trips/plans/sub Trips/plans/sub/c.txt Trips/plans/sub/new.txt Trips/x.txt Trips/y.txt"
    check_sent
    check "nothing waits for an answer" "$(daemon removals)" ""
    check "Ann's drive holds all of it" "$(onedrive drive d2 paths)" "Trips Trips/plans Trips/plans/sub Trips/plans/sub/c.txt Trips/plans/sub/new.txt Trips/x.txt Trips/y.txt"
    check "nothing was removed in it" "$(onedrive count DELETE drives/d2)" 0

    downloads=$(onedrive count GET drives/d2/dl/C)
    onedrive shortcut S3 R Again d2 B > /dev/null
    check_after_refresh 30 "with a shortcut again, the folder is shown at it" folder_has Again/c.txt
    onedrive trash S3 > /dev/null
    check_after_refresh 30 "that removed on the web, it is in the other again" folder_has Trips/plans/sub/c.txt
    check_state Trips/plans/sub/c.txt hydrated
    check_folder_holds Trips/plans/sub/c.txt 'in the inner folder'
    check "with what was downloaded of it" "$(onedrive count GET drives/d2/dl/C)" "$downloads"
    check "and nothing else" "$(listing)" "Trips Trips/plans Trips/plans/sub Trips/plans/sub/c.txt Trips/plans/sub/new.txt Trips/x.txt Trips/y.txt"
}

# A folder the owner moves from one shared folder into another, which OneDrive says by refusing the
# cursors of both: it is in the other with what was downloaded of it and with a change not sent yet,
# which goes to it there.
folder_the_owner_moves_into_another_shared_folder_goes_there_with_its_downloads() {
    begin_folder
    seed_shared_folder write
    onedrive drive d2 folder P R Plans > /dev/null
    onedrive access d2 P write > /dev/null
    onedrive shortcut S2 R Plans d2 P > /dev/null
    onedrive drive d2 folder B T sub > /dev/null
    printf 'read before' > "$SRC/seed-C"
    printf 'changed here' > "$SRC/seed-E"
    onedrive drive d2 file C B c.txt "$SRC/seed-C" > /dev/null
    onedrive drive d2 file E B e.txt "$SRC/seed-E" > /dev/null
    register_folder
    wait_for 20 folder_has Trips/sub/e.txt
    wait_for 20 folder_has Plans
    download Trips/sub/c.txt
    download Trips/sub/e.txt
    local downloads
    downloads=$(onedrive count GET drives/d2/dl/C)
    onedrive outage on > /dev/null
    user "printf ' and unsent' >> Trips/sub/e.txt"
    wait_for 10 upload_queue_has_rows
    onedrive drive d2 rename B P sub > /dev/null
    onedrive outage off > /dev/null
    check_after_refresh 60 "the folder is in the other shared folder" folder_has Plans/sub/c.txt
    check_within 20 "and not where it was" listing_is "Plans Plans/sub Plans/sub/c.txt Plans/sub/e.txt Trips Trips/x.txt"
    check_state Plans/sub/c.txt hydrated
    check_folder_holds Plans/sub/c.txt 'read before'
    check "what was downloaded of it is not downloaded again" "$(onedrive count GET drives/d2/dl/C)" "$downloads"
    check_folder_holds Plans/sub/e.txt 'changed here and unsent'
    check_within 90 "the change goes to the file where it is now" shared_drive_holds Plans/sub/e.txt "$(expected 'changed here and unsent')"
    check_sent 60
    check "nothing waits for an answer" "$(daemon removals)" ""
    check "Ann's drive holds each once" "$(onedrive drive d2 paths)" "Plans Plans/sub Plans/sub/c.txt Plans/sub/e.txt Trips Trips/x.txt"
    check "nothing was removed in it" "$(onedrive count DELETE drives/d2)" 0
}

# A shortcut that comes to the name of a directory made here and not sent yet: the directory stays
# the account's own, under a conflict copy's name, and nothing in it goes into Ann's folder.
directory_made_here_at_the_name_of_a_shortcut_that_comes_stays_the_accounts() {
    begin_folder
    seed_folder_of_ann write
    register_folder
    onedrive outage on > /dev/null
    user "mkdir Trips && printf 'made here' > Trips/mine.txt"
    wait_for 10 upload_queue_has_rows
    onedrive shortcut S R Trips d2 T > /dev/null
    check_after_refresh 30 "Ann's folder is shown at its name" folder_shows Trips/x.txt 'in the shared folder'
    local copy
    copy=$(user "ls -d Trips-*")
    check_holds "the directory made here is beside it, under a conflict copy's name" "$copy" Trips-
    check_folder_holds "$copy/mine.txt" 'made here'
    check "and nothing of it is in Ann's" "$(user "ls Trips")" x.txt
    onedrive outage off > /dev/null
    check_within 90 "it is in the account's own files" onedrive_holds "$copy/mine.txt" "$(expected 'made here')"
    check_sent 60
    check "Ann's drive is as it was" "$(onedrive drive d2 paths)" "Trips Trips/x.txt"
    check "nothing was sent to it" "$(onedrive count PATCH drives/d2) $(onedrive count POST drives/d2) $(onedrive count PUT drives/d2) $(onedrive count DELETE drives/d2)" "0 0 0 0"
    check_holds "the two are listed as both kept" "$(daemon conflicts)" "$copy"
}

# A shortcut into a SharePoint library: the folder shows nothing of it, and nothing is asked of
# the library's drive.
shortcut_into_a_library_is_not_synced() {
    begin_folder
    seed_file A R a.txt 'mine'
    onedrive drive d3 folder Q R Documents > /dev/null
    onedrive shortcut L R Library d3 Q library > /dev/null
    register_folder
    wait_for 20 folder_has a.txt
    daemon refresh > /dev/null
    check "the library is not in the folder" "$(listing)" a.txt
    check "nothing was asked of its drive" "$(onedrive count GET drives/d3) $(onedrive count POST drives/d3)" "0 0"
    check "it is no folder shared with the account" "$(daemon shared-folders)" ""
    check_sent
}

shared_folders() {
    echo "==== folders shared with the account ===="
    ip link set lo up
    for name in \
        folder_shared_with_the_account_is_shown_at_its_shortcut_and_synced_both_ways \
        shared_folder_is_shown_downloaded_pinned_and_freed_up \
        every_change_in_a_shared_folder_goes_to_its_owners_drive \
        folder_shared_to_view_only_takes_no_change_and_its_shortcut_is_renamed \
        changes_the_owner_makes_arrive_and_one_made_on_both_sides_keeps_both \
        changes_made_in_a_shared_folder_offline_go_once_the_network_is_back \
        change_waits_while_its_shared_folder_is_view_only_unreachable_or_full \
        shared_folder_moved_out_by_mv_is_copied_and_stays_in_its_owners_drive \
        shared_folder_moved_out_file_by_file_is_copied_and_stays_in_its_owners_drive \
        removals_in_a_shared_folder_wait_across_a_restart_for_their_answer \
        file_replaced_in_a_shared_folder_goes_unasked_and_a_shortcut_stays_in_the_accounts_files \
        shortcut_to_a_folder_inside_a_shared_one_takes_it_over_and_removes_nothing \
        folder_the_owner_moves_into_another_shared_folder_goes_there_with_its_downloads \
        directory_made_here_at_the_name_of_a_shortcut_that_comes_stays_the_accounts \
        shortcut_removed_in_the_folder_goes_and_what_is_shared_stays \
        shortcut_removed_on_the_web_takes_the_folder_and_keeps_an_unsent_change \
        upload_into_a_shared_folder_cut_by_a_kill_goes_on_where_it_stood \
        shortcut_into_a_library_is_not_synced; do
        folder_scenario $name
    done
}
