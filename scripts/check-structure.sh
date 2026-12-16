#!/bin/sh
# The guard of the structure rules (CONTRIBUTING.md, "The structure of the code"):
#
#   1. size, as advice: a source file of more than 1,000 lines, a test file of
#      more than 1,500 and a Markdown document of more than 1,200 are listed,
#      and nothing more;
#   2. no Rust source file holds tests;
#   3. in konedrived, a directory uses only the directories before it in the
#      layer order, and listing/ does not use cloud_steps/. Test code is exempt.
#   7. a lock of std::sync is taken through the one function that goes on
#      after a panic (konedrived: panic::lock, read, write), never with
#      `.lock().unwrap()` or a recovery written out. Test code is exempt.
#   8. a `// test: <name>` line of a module's doc names a test function
#      (`#[test]`, `#[tokio::test]`) that is in the checkout.
#
# It reads the .rs, .cpp, .h, .sh, .py and .md files git tracks, except the vendored crates
# (vendor/), prints one line for each thing against a rule and exits with 1 if there is any. A
# file over the advised size is printed too, and does not change the exit status. Run from
# anywhere in the checkout:
#
#   scripts/check-structure.sh
#
# What it takes for test code: a file under a `tests` directory, a Rust file
# named `tests.rs`, and a Rust module declared under `#[cfg(test)]` (with
# every file below it). Such a module is test code for the layer order and
# the advised size; a test (`#[test]`) is allowed only in `tests.rs` and under
# `tests/`.
#
# A file under a `generated` directory is written by a generator
# (crates/konedrive-text): the size advice leaves it out.
#
# It reads lines, not Rust. What it does not see:
#
#   - rule 3: only a path written as `crate::<directory>` counts, and `super::<directory>` in a
#     directory's own mod.rs. A higher layer's item reached through a re-export, a `use … as`
#     name or a path a macro builds passes;
#   - test code behind another condition (`#[cfg(any(test, feature = "…"))]`) is taken for
#     source, and a single `#[cfg(test)]` function or constant in a source file is held to the
#     layer order;
#   - rule 2: a test attribute a macro writes;
#   - rule 7: a lock result kept in a variable and looked at later, `match` or
#     `if let Ok(…) = ….lock()`, `try_lock`, a `Condvar`'s wait, a result handed to a function or
#     returned with `?`, a lock taken through another name, and a chain whose next call is two or
#     more code lines away. Any other `.read()` or `.write()` that takes nothing and whose result
#     is unwrapped is taken for a lock (none in the code today). konedrivectl, konedrive-dbus and
#     konedrive-fs take no lock of std::sync today: the first one there needs a function of its
#     own and its file in locks_checked below;
#   - rule 8: only that each name is a test function, not that the test checks the module that
#     names it, nor that the list is whole;
#   - rules 4 and 5 of CONTRIBUTING.md.
set -eu

cd "$(dirname "$0")/.."

git ls-files -- '*.rs' '*.cpp' '*.h' '*.sh' '*.py' '*.md' ':!vendor' | LC_ALL=C awk '
BEGIN {
    SOURCE_MAX = 1000
    TEST_MAX = 1500
    MARKDOWN_MAX = 1200

    # The daemon: its directories in layer order.
    DAEMON = "crates/konedrived/src/"
    count = split("config account folder conditions status content_source local sync_parts mount folder_steps cloud_steps listing desktop upload_queue sync_plan_task sync_tasks account_folder daemon sentences dbus", order, " ")
    for (i = 1; i <= count; i++)
        layer[order[i]] = i
}

# A file under a `tests` directory, or a Rust file named for tests.
function test_by_path(file) {
    return file ~ /(^|\/)tests\// || file ~ /(^|\/)tests\.rs$/
}

# Where the modules a Rust file declares are: the file`s directory for
# mod.rs, lib.rs and main.rs, the directory named like the file otherwise.
function children(file,    dir, name) {
    dir = file
    sub(/[^\/]*$/, "", dir)
    name = file
    sub(/^.*\//, "", name)
    sub(/\.rs$/, "", name)
    if (name == "mod" || name == "lib" || name == "main")
        return dir
    return dir name "/"
}

# The daemon`s directory a file is in, or "" (the files at the top, and
# everything outside the daemon).
function area(file,    rest) {
    if (index(file, DAEMON) != 1)
        return ""
    rest = substr(file, length(DAEMON) + 1)
    if (rest !~ /\//)
        return ""
    sub(/\/.*$/, "", rest)
    return rest
}

# Every `crate::name` (and, in an area`s mod.rs, `super::name`) of a line
# that goes against the layer order is kept for the report.
function uses(file, number, line, own, top,    text, name) {
    text = line
    sub(/\/\/.*$/, "", text)
    while (match(text, /(crate|super)::[a-z_][a-z_0-9]*/)) {
        name = substr(text, RSTART, RLENGTH)
        text = substr(text, RSTART + RLENGTH)
        if (name ~ /^super/ && !top)
            continue
        sub(/^(crate|super)::/, "", name)
        if (!(name in layer))
            continue
        if (layer[name] > layer[own] || (own == "listing" && name == "cloud_steps")) {
            found++
            found_file[found] = file
            found_text[found] = file ":" number ": " own "/ uses " name "/ (rule 3: the layer order)"
        }
    }
}

# Whether rule 7 is asked of a file: not of the files that hold the one
# function and not of test doubles (`testing.rs`, `testing/`):
# CONTRIBUTING.md, rule 7.
function locks_checked(file) {
    if (file == DAEMON "panic.rs" || file == "crates/konedrive-cloud/src/lib.rs" || file == "crates/konedrive-google-drive/src/lib.rs" || file == "crates/konedrive-oauth/src/lib.rs" || file == "crates/konedrive-onedrive/src/lib.rs" || file == "crates/konedrive-proxy/src/lib.rs")
        return 0
    return file !~ /(^|\/)testing(\.rs$|\/)/
}

# A lock, a read or a write taken with nothing passed (or as `Mutex::lock(…)`),
# and then its result unwrapped, dropped or recovered from by hand: on one
# line, or on the next one that is not empty or a comment.
function poison(file, number, line, chained,    text, taken) {
    text = line
    sub(/\/\/.*$/, "", text)
    if (chained && text ~ /^[ \t]*$/)
        return 1
    taken = "(unwrap[a-z_]*|expect|ok|map_err|is_ok|is_err)\\("
    if (text ~ ("(\\.(lock|read|write)\\(\\)|(Mutex|RwLock)::(lock|read|write)\\([^()]*\\))[ \t]*\\." taken) || (chained && text ~ ("^[ \t]*\\." taken))) {
        found++
        found_file[found] = file
        found_text[found] = file ":" number ": a lock taken without panic::lock, read or write (rule 7)"
    }
    return text ~ /(\.(lock|read|write)\(\)|(Mutex|RwLock)::(lock|read|write)\([^()]*\))[ \t]*$/
}

# Rule 8: the name of every test function (a `fn` right below `#[test]` or
# `#[tokio::test]`, past other attributes and comments), and every name a
# `// test:` line gives, kept for the report. Whether the next line is still
# below a test attribute is returned.
function tests_named(file, number, line, attributed,    name) {
    if (match(line, /^[ \t]*\/\/[ \t]*test:[ \t]*[a-z_][a-z_0-9]*/)) {
        name = substr(line, RSTART, RLENGTH)
        sub(/^.*test:[ \t]*/, "", name)
        named++
        named_name[named] = name
        named_text[named] = file ":" number ": " name " is no test function (rule 8)"
    }
    if (line ~ /^[ \t]*#\[(tokio::)?test[]( ]/)
        return 1
    if (!attributed)
        return 0
    if (match(line, /^[ \t]*(pub(\([a-z]+\))? )?(async )?fn [a-z_][a-z_0-9]*/)) {
        name = substr(line, RSTART, RLENGTH)
        sub(/^.*fn /, "", name)
        test_name[name] = 1
        return 0
    }
    return line ~ /^[ \t]*(#\[|\/\/)/
}

function read_rust(file,    line, number, pending, own, top, name, by_path, locks, chained, attributed) {
    by_path = test_by_path(file)
    locks = locks_checked(file)
    chained = 0
    own = area(file)
    top = (file == DAEMON own "/mod.rs")
    if (own != "" && !(own in layer) && !by_path) {
        found++
        found_file[found] = file
        found_text[found] = file ": " own "/ is not in the layer order (rule 3)"
        own = ""
    }
    number = 0
    pending = 0
    attributed = 0
    while ((getline line < file) > 0) {
        number++
        attributed = tests_named(file, number, line, attributed)
        if (by_path)
            continue
        if (own != "")
            uses(file, number, line, own, top)
        if (locks)
            chained = poison(file, number, line, chained)
        if (line ~ /^[ \t]*#\[(tokio::)?test[]( ]/) {
            found++
            found_file[found] = file
            found_rule[found] = 2
            found_text[found] = file ":" number ": a test outside tests.rs and tests/ (rule 2)"
        }
        if (line ~ /^[ \t]*#\[cfg\(test\)\][ \t]*$/) {
            pending = 1
            continue
        }
        if (!pending)
            continue
        # Other attributes and comments may stand between the two.
        if (line ~ /^[ \t]*(#\[|\/\/)/)
            continue
        pending = 0
        if (line !~ /^[ \t]*(pub(\([a-z]+\))? )?mod [a-z_][a-z_0-9]*[ \t]*[;{]/)
            continue
        if (line ~ /\{/) {
            found++
            found_file[found] = file
            found_rule[found] = 2
            found_text[found] = file ":" number ": a test module in a source file (rule 2)"
            continue
        }
        name = line
        sub(/^.*mod /, "", name)
        sub(/[ \t]*;.*$/, "", name)
        tests++
        test_file[tests] = children(file) name ".rs"
        test_dir[tests] = children(file) name "/"
    }
    close(file)
    return number
}

function read_other(file,    line, number) {
    number = 0
    while ((getline line < file) > 0)
        number++
    close(file)
    return number
}

# Declared under `#[cfg(test)]`, or below such a module.
function test_by_declaration(file,    i) {
    for (i = 1; i <= tests; i++)
        if (file == test_file[i] || index(file, test_dir[i]) == 1)
            return 1
    return 0
}

{
    files++
    name[files] = $0
    lines[files] = ($0 ~ /\.rs$/) ? read_rust($0) : read_other($0)
}

END {
    bad = 0
    for (i = 1; i <= files; i++) {
        file = name[i]
        is_test[file] = test_by_path(file) || (file ~ /\.rs$/ && test_by_declaration(file))
        if (file ~ /\.md$/) {
            max = MARKDOWN_MAX
            kind = "a Markdown document"
        } else if (is_test[file]) {
            max = TEST_MAX
            kind = "a test file"
        } else {
            max = SOURCE_MAX
            kind = "a source file"
        }
        # A generated file (dolphin/src/generated/) is as long as its source makes it.
        if (lines[i] > max && file !~ /(^|\/)generated\//) {
            print file ": " lines[i] " lines, " kind " is advised to be at most " max " (rule 1, advice)"
            long++
        }
    }
    # Rules 3 and 7 are for source files: what was found in test code is dropped.
    # Rule 2 has no such exemption: a test is in tests.rs or under tests/,
    # which were not read for it at all.
    for (i = 1; i <= found; i++) {
        if (found_rule[i] != 2 && is_test[found_file[i]])
            continue
        print found_text[i]
        bad++
    }
    # Rule 8 holds everywhere: a name is looked for among the tests of every file.
    for (i = 1; i <= named; i++) {
        if (named_name[i] in test_name)
            continue
        print named_text[i]
        bad++
    }
    if (bad) {
        print "check-structure: " bad " against the rules (CONTRIBUTING.md, \"The structure of the code\")"
        exit 1
    }
    print "check-structure: " files " files, nothing against the rules" (long ? "; " long " over the advised size" : "")
}
'
