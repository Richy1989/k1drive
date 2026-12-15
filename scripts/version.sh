#!/bin/sh
# The version a build carries. It lives in one place: `version` in
# [workspace.package] of the root Cargo.toml, X.Y.Z, as HEAD has it: a build
# packages HEAD, never uncommitted changes. Between releases it is
# X.Y.99, the development version of main; a release's pull request sets the
# release's version. Every build carries it as it is, with no suffix. Used by
# scripts/build-rpm.sh, scripts/build-deb.sh and by the release workflow
# (.github/workflows/release.yml), so that all choose it the same way
# (docs/releasing.md, "The version").
#
#     scripts/version.sh build     # X.Y.Z: the file's version, any build's
#     scripts/version.sh release   # the same, refused when it is X.Y.99
#     scripts/version.sh commit    # HEAD's full hash
#     scripts/version.sh previous X.Y.Z   # the tag before vX.Y.Z, if any
#
# Or sourced (`. scripts/version.sh`), for the functions alone. Each takes the
# repository's root as its first argument.

# The version in [workspace.package] of HEAD's Cargo.toml; fails unless it is X.Y.Z.
konedrive_file_version() {
    kv_file=$(git -C "$1" show HEAD:Cargo.toml | sed -n '/^\[workspace\.package\]$/,/^\[/s/^version = "\(.*\)"$/\1/p' | head -n 1)
    if ! echo "$kv_file" | grep -qx '[0-9][0-9]*\.[0-9][0-9]*\.[0-9][0-9]*'; then
        echo "no X.Y.Z version in [workspace.package] of HEAD's Cargo.toml in $1 (found '$kv_file')" >&2
        return 1
    fi
    echo "$kv_file"
}

# A release's version: the file's. Fails, saying why, when it is X.Y.99: that is main between
# releases, and a development version is never released.
konedrive_release_version() {
    kv_release=$(konedrive_file_version "$1") || return 1
    case $kv_release in
        *.99)
            echo "Cargo.toml holds $kv_release, a development version (X.Y.99): it is never released; the release's pull request sets the release's version first (docs/releasing.md)" >&2
            return 1
            ;;
    esac
    echo "$kv_release"
}

# HEAD's full hash.
konedrive_commit() {
    git -C "$1" rev-parse HEAD
}

# Fails, saying why, unless $2 is the file's version and that is a release's: a release is built
# only with the version the repository holds.
konedrive_check_release_version() {
    kv_want=$(konedrive_release_version "$1") || return 1
    if [ "$2" != "$kv_want" ]; then
        echo "--version $2 is not the version in Cargo.toml ($kv_want); a release carries the file's version (docs/releasing.md)" >&2
        return 1
    fi
}

# Every tag vX.Y.Z of the repository as X.Y.Z, lowest first.
konedrive_tagged_versions() {
    git -C "$1" tag --list 'v[0-9]*' |
        sed -n 's/^v\([0-9][0-9]*\.[0-9][0-9]*\.[0-9][0-9]*\)$/\1/p' |
        sort -t. -k1,1n -k2,2n -k3,3n
}

# The highest tag below version $2, as vX.Y.Z; nothing if there is none. Only
# tags the checkout has are seen (the release workflow fetches them all).
konedrive_previous_tag() {
    konedrive_tagged_versions "$1" | awk -F. -v want="$2" '
        BEGIN { split(want, w, ".") }
        ($1 < w[1]) || ($1 == w[1] && $2 < w[2]) || ($1 == w[1] && $2 == w[2] && $3 < w[3]) { last = $0 }
        END { if (last != "") print "v" last }'
}

# Run as a program rather than sourced.
case $0 in
    */version.sh | version.sh)
        set -eu
        kv_root=$(cd "$(dirname "$0")/.." && pwd)
        case ${1-} in
            build) konedrive_file_version "$kv_root" ;;
            release) konedrive_release_version "$kv_root" ;;
            commit) konedrive_commit "$kv_root" ;;
            previous) konedrive_previous_tag "$kv_root" "${2:?previous needs a version}" ;;
            *) echo "usage: $0 build | release | commit | previous X.Y.Z" >&2; exit 2 ;;
        esac
        ;;
esac
