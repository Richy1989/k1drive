# The scenarios of Google Drive's own cases (docs/design/google-drive.md §9.3): two items of one
# name, a Google document as a link to its page, new items made with the ids asked for, a
# download checked by its MD5, and a change in Drive during an upload. The rest of the suite is
# the common code, and runs over the fake OneDrive. Sourced by guest.sh; each scenario has a
# folder of its own over a fake Google Drive (scenario_folder.sh).

# seed_google_file <id> <parent id> <name> <text>, seed_google_random <id> <parent id> <name>
# <bytes>: a file in Google Drive; what it holds stays in $SRC/seed-<id>.
seed_google_file() {
    printf '%s' "$4" > "$SRC/seed-$1"
    google file "$1" "$2" "$3" "$SRC/seed-$1" > /dev/null
}
seed_google_random() {
    head -c "$4" /dev/urandom > "$SRC/seed-$1"
    google file "$1" "$2" "$3" "$SRC/seed-$1" > /dev/null
}

# What a scenario waits for.
google_has() { [ "$(google id "$1")" != absent ]; }
google_lacks() { [ "$(google id "$1")" = absent ]; }
google_holds() { [ "$(google compare "$1" "$2")" = equal ]; }
google_trashed() { google trashed | grep -qw "$1"; }
upload_part_was_sent() { [ "$(google count PUT upload_id)" -ge 1 ]; }

# check_google_holds <path> <text>: Google Drive comes to hold the text at the path.
check_google_holds() {
    local file
    file=$(expected "$2")
    wait_for 30 google_holds "$1" "$file"
    check "Google Drive holds $1 as it is here" "$(google compare "$1" "$file")" equal
}

# Google Drive holds two files of one name in a folder: the folder shows the second under a
# number, which stays while its name in Drive stays, also when the other goes.
two_items_of_one_name_are_shown_under_two_names() {
    begin_folder google-drive
    seed_google_file A R Report.txt 'the first'
    seed_google_file B R Report.txt 'the second'
    register_folder
    check "the folder shows both" "$(listing)" "Report (2).txt Report.txt"
    check "each shows its own file" "$(user "cat Report.txt; echo; cat 'Report (2).txt'" | sort | tr '\n' ' ')" "the first the second "
    local plain numbered
    if [ "$(user "cat Report.txt")" = 'the first' ]; then plain=A numbered=B; else plain=B numbered=A; fi
    google trash $plain > /dev/null
    daemon refresh > /dev/null
    check_within 20 "the one Drive trashed is gone" folder_lacks Report.txt
    check "the other keeps its number" "$(listing)" "Report (2).txt"
    google rename $numbered R Other.txt > /dev/null
    daemon refresh > /dev/null
    check_within 20 "a rename in Drive names it again" folder_has Other.txt
    check "the folder" "$(listing)" "Other.txt"
    # A rename here is sent as typed.
    user "mv Other.txt Final.txt"
    check_within 20 "Google Drive has the name typed" google_has Final.txt
    check_sent
}

# A Google Sheet has no bytes: it is a read-only file that opens its page, and a rename, a move
# and a removal of it go to Google Drive. (Names with no space: the fake's commands are words.)
a_google_document_is_a_read_only_link_to_its_page() {
    begin_folder google-drive
    google document S R budget spreadsheet > /dev/null
    seed_google_file A R a.txt 'a file'
    register_folder
    check "the folder shows the sheet as a link" "$(listing)" "a.txt budget.gsheet.html"
    check "the link is read-only" "$($U stat -c %a "$F/budget.gsheet.html")" 444
    check_holds "it opens the sheet's page" "$(user "cat budget.gsheet.html")" "https://docs.google.com/spreadsheets/d/S/edit"
    check "a write to it is refused" "$(errno_of "open('budget.gsheet.html', 'w')")" EACCES
    check "a truncation of it is refused" "$(errno_of "os.truncate('budget.gsheet.html', 0)")" EACCES
    check "a rename onto it is refused" "$(errno_of "os.rename('a.txt', 'budget.gsheet.html')")" EPERM
    check_folder_holds a.txt 'a file'
    user "mkdir money && mv budget.gsheet.html money/budget-2026.gsheet.html"
    check_within 20 "Google Drive renames and moves the sheet, its name without the extension" google_has money/budget-2026
    check "the sheet is the same item" "$(google id money/budget-2026)" S
    user "rm money/budget-2026.gsheet.html"
    check_within 20 "the sheet goes to Google Drive's trash" google_trashed S
    check_sent
    check "the folder" "$(listing)" "a.txt money"
}

# The answers of a new folder's and an empty file's requests are lost: each is made once, with
# the id asked for first, which the step reads to know it went through.
new_items_are_made_once_with_the_ids_asked_for_when_their_answers_are_lost() {
    begin_folder google-drive
    register_folder
    google lose POST drive/v3/files 2 > /dev/null
    user "mkdir New && touch New/empty.txt"
    check_within 30 "Google Drive has the folder" google_has New
    check_within 30 "and the empty file in it" google_has New/empty.txt
    check_sent
    check "each is made once" "$(google paths)" "New New/empty.txt"
    check_holds "the folder has the id asked for" "$(google id New)" g
    check_holds "the file has the id asked for" "$(google id New/empty.txt)" g
}

# A download whose bytes are not the file's is never shown as the file: its MD5 is checked.
a_download_whose_md5_is_wrong_is_not_the_file() {
    begin_folder google-drive
    seed_google_random X R photo.bin 1048576
    register_folder read-only
    google corrupt X 3 > /dev/null
    check_holds "a download of wrong bytes is refused" "$(daemon hydrate "$F/photo.bin")" refused
    check "the file is not shown as downloaded" "$(state_of photo.bin)" online-only
    for _ in 1 2 3 4; do [ "$(daemon hydrate "$F/photo.bin")" = downloaded ] && break; done
    check "a later download gives the file whole" "$(user "cmp -s photo.bin '$SRC/seed-X'" && echo equal)" equal
    check_state photo.bin hydrated
}

# Drive's change comes while the first part of an upload is under way: the item is read again
# before the last part, and both versions are kept.
a_change_in_drive_during_an_upload_keeps_both() {
    begin_folder google-drive
    seed_google_file X R a.bin 'the first version'
    register_folder
    head -c 12582912 /dev/urandom > "$SRC/ours"
    chown 1000:1000 "$SRC/ours"
    # The first part's answer comes after 6 s: Drive's change is made meanwhile.
    google delay PUT upload_id 6000 1 > /dev/null
    user "cp '$SRC/ours' a.bin"
    wait_for 30 upload_part_was_sent
    printf 'the version of Google Drive' > "$SRC/theirs"
    google edit X "$SRC/theirs" > /dev/null
    local copy
    wait_for 60 user "ls | grep -q '^a-.*\.bin\$'"
    copy=$(user "ls | grep '^a-.*\.bin\$'" | head -1)
    check_holds "this computer's version is kept beside the file, under a conflict copy's name" "$copy" "a-"
    check "the copy holds this computer's version" "$(user "cmp -s '$copy' '$SRC/ours'" && echo equal)" equal
    wait_for 60 google_holds "$copy" "$SRC/ours"
    check "Google Drive holds the copy" "$(google compare "$copy" "$SRC/ours")" equal
    check_google_holds a.bin 'the version of Google Drive'
    wait_for 10 user "grep -qx 'the version of Google Drive' a.bin"
    check_folder_holds a.bin 'the version of Google Drive'
    check_sent 60
    check_holds "the conflict is listed" "$(daemon conflicts)" "$copy"
}

google_drive() {
    echo "==== Google Drive's own cases ===="
    ip link set lo up
    for name in \
        two_items_of_one_name_are_shown_under_two_names \
        a_google_document_is_a_read_only_link_to_its_page \
        new_items_are_made_once_with_the_ids_asked_for_when_their_answers_are_lost \
        a_download_whose_md5_is_wrong_is_not_the_file \
        a_change_in_drive_during_an_upload_keeps_both; do
        folder_scenario $name
    done
}
