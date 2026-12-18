# The scenarios of folders shared with the account and added to its files
# (docs/design/shared-folders.md): the shortcut shown as a directory with the shared folder's
# items, which sync both ways in the owner's drive; a folder shared to view only, which takes no
# change while its shortcut is renamed; and a shortcut removed in the folder, which removes the
# shortcut and nothing that is shared.
# Sourced by guest.sh; each scenario has a folder of its own (scenario_folder.sh).

# seed_shared_folder <access>: Ann's drive `d2`, with her folder `T` that holds `x.txt`, shared
# with the account with <access> (read, write); and the account's shortcut `S` to it, `Trips`,
# at the top of its files.
seed_shared_folder() {
    onedrive drive d2 folder T R Trips > /dev/null
    printf '%s' 'in the shared folder' > "$SRC/seed-X"
    onedrive drive d2 file X T x.txt "$SRC/seed-X" > /dev/null
    onedrive access d2 T "$1" > /dev/null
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
    seed_shared_folder read
    register_folder
    wait_for 20 folder_has Trips/x.txt
    check "it says it is shared to view only" "$(shared_of Trips)" read
    check_folder_holds Trips/x.txt 'in the shared folder'
    check "a file made in it is refused" "$(errno_of "open('Trips/new.txt', 'w')")" EROFS
    check "an edit of its file" "$(errno_of "open('Trips/x.txt', 'a')")" EROFS
    check "a removal" "$(errno_of "os.remove('Trips/x.txt')")" EROFS
    check "a rename in it" "$(errno_of "os.rename('Trips/x.txt', 'Trips/y.txt')")" EROFS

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

shared_folders() {
    echo "==== folders shared with the account ===="
    ip link set lo up
    for name in \
        folder_shared_with_the_account_is_shown_at_its_shortcut_and_synced_both_ways \
        folder_shared_to_view_only_takes_no_change_and_its_shortcut_is_renamed \
        shortcut_removed_in_the_folder_goes_and_what_is_shared_stays; do
        folder_scenario $name
    done
}
