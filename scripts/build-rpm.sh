#!/bin/sh
# Builds the RPM packages from the committed tree (HEAD), as yourself: no root.
#
#     scripts/build-rpm.sh                   # the three binary packages and the source RPM
#     scripts/build-rpm.sh --sources-only    # only the source tarballs
#     scripts/build-rpm.sh --version X.Y.Z   # a release (the release workflow): X.Y.Z must be
#                                            # the version in Cargo.toml, and not X.Y.99
#     scripts/build-rpm.sh --dev-tools       # a local development package: its daemon
#                                            # serves the token export
#     scripts/build-rpm.sh --prebuilt DIR    # the binary packages from the programs and
#                                            # plugins scripts/build-deb.sh built (its
#                                            # target/deb/prebuilt): the release's RPMs, for
#                                            # Fedora and openSUSE alike
#
# Everything lands under target/rpm/ in this repository (rpmbuild's _topdir);
# the RPMs are listed at the end. Needs rpmbuild (`sudo dnf install rpm-build`)
# and the spec's build dependencies (`sudo dnf builddep packaging/rpm/k1drive.spec`).
# Uncommitted changes are not packaged.
#
# The version: HEAD's Cargo.toml's as it is (scripts/version.sh), such as 0.3.99
# between releases. The package's Release: is 1 for a release (--version) and
# 0 for any other build, such as 0.3.99-0.fc45, which the release's packages of
# the same version always replace. Both are written into the build's copy of
# the spec, with HEAD's hash; the spec in git holds placeholders
# (docs/releasing.md).
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
spec="$root/packaging/rpm/k1drive.spec"
top="$root/target/rpm"
. "$root/scripts/version.sh"

sources_only=no
version=
dev_tools=no
local_build=no
prebuilt=
while [ $# -gt 0 ]; do
    case $1 in
        --sources-only) sources_only=yes ;;
        --dev-tools) dev_tools=yes ;;
        --prebuilt)
            [ $# -ge 2 ] || { echo "--prebuilt needs a directory, scripts/build-deb.sh's target/deb/prebuilt" >&2; exit 2; }
            prebuilt=$(cd "$2" && pwd)
            shift
            ;;
        --version)
            [ $# -ge 2 ] || { echo "--version needs a version, X.Y.Z" >&2; exit 2; }
            version=$2
            shift
            ;;
        *) echo "unknown argument: $1 (see the top of this script)" >&2; exit 2 ;;
    esac
    shift
done

if [ "$sources_only" = no ] && ! command -v rpmbuild >/dev/null 2>&1; then
    echo "rpmbuild is not installed: sudo dnf install rpm-build" >&2
    exit 1
fi

if [ -n "$version" ] && [ "$dev_tools" = yes ]; then
    echo "--dev-tools is for a local build, never a release's (--version)" >&2
    exit 2
fi

if [ -n "$prebuilt" ]; then
    if [ "$dev_tools" = yes ] || [ "$sources_only" = yes ]; then
        echo "--prebuilt packs what scripts/build-deb.sh built: no --dev-tools, no --sources-only" >&2
        exit 2
    fi
    for file in bin/k1drived bin/k1drivectl bin/k1drive \
                plugins/kf6/overlayicon/k1driveoverlay.so plugins/kf6/kfileitemaction/k1driveactions.so; do
        [ -f "$prebuilt/$file" ] || { echo "$prebuilt has no $file: build both Debian packages first" >&2; exit 1; }
    done
fi

if [ -n "$version" ]; then
    if ! echo "$version" | grep -qx '[0-9][0-9]*\.[0-9][0-9]*\.[0-9][0-9]*'; then
        echo "--version takes a release's version, X.Y.Z, not '$version'" >&2
        exit 2
    fi
    k1drive_check_release_version "$root" "$version" || exit 2
    package_release=1
else
    version=$(k1drive_file_version "$root")
    package_release=0
    local_build=yes
fi
commit=$(k1drive_commit "$root")
name=k1drive-$version

if [ -n "$(git -C "$root" status --porcelain --untracked-files=no)" ]; then
    echo "note: the working tree has uncommitted changes; only what HEAD holds is packaged." >&2
fi

# Start from nothing, so that the output directories hold only this build.
rm -rf "$top"
mkdir -p "$top/SOURCES" "$top/SPECS" "$top/tree" "$top/vendor-stage"

# The committed tree, with the version and the commit written into its copy of
# the spec (Version:, Release:, the commit global its %build hands to Cargo, and a
# changelog entry above the others, dated with HEAD's commit, in the name of
# the spec's newest entry), and packaging/systemd/user-managers.sh in place of each
# line #@USER_MANAGERS@ of its scripts. The build stops if a line it expects is not there.
# Its files take this build's time (-m), not the commit's: two builds of one
# version unpack at the same path, and Cargo, whose output a local build keeps,
# tells a changed file only by a time later than its last build.
tree="$top/tree/$name"
git -C "$root" archive --format=tar --prefix="$name/" HEAD | tar -xmf - -C "$top/tree"

packager=$(sed -n '/^%changelog$/,$s/^\* [A-Z][a-z][a-z] [A-Z][a-z][a-z] [0-9][0-9]* [0-9][0-9]* \(.*\) - .*$/\1/p' "$spec" | head -n 1)
[ -n "$packager" ] || { echo "no changelog entry to take the packager from in $spec" >&2; exit 1; }
date=$(LC_ALL=C TZ=UTC git -C "$root" log -1 --format=%cd --date='format-local:%a %b %d %Y' HEAD)
sha=$(git -C "$root" rev-parse --short=7 HEAD)
awk -v version="$version" -v package_release="$package_release" \
    -v entry="* $date $packager - $version-$package_release" -v sha="$sha" -v commit="$commit" '
    /^Version:/ { sub(/[^ ]+$/, version); print; next }
    /^Release:/ { sub(/[^ ]+$/, package_release "%{?dist}"); print; next }
    /^%global commit / { print "%global commit " commit; next }
    /^%changelog$/ { print; print entry; print "- Built from commit " sha "."; print ""; next }
    $0 == "#@USER_MANAGERS@" { while ((getline line <fragment) > 0) print line; close(fragment); next }
    { print }' fragment="$tree/packaging/systemd/user-managers.sh" "$spec" >"$top/SPECS/k1drive.spec"
grep -qx "Version: *$version" "$top/SPECS/k1drive.spec"
grep -qx "Release: *$package_release%{?dist}" "$top/SPECS/k1drive.spec"
grep -qx "%global commit $commit" "$top/SPECS/k1drive.spec"
[ "$(grep -c '^start_in_user_managers() {$' "$top/SPECS/k1drive.spec")" = 2 ]
cp "$top/SPECS/k1drive.spec" "$tree/packaging/rpm/k1drive.spec"

# Source0: that tree.
tar -czf "$top/SOURCES/$name.tar.gz" -C "$top/tree" "$name"

# With --prebuilt, Source3 is the programs and plugins, and the build stops here: one RPM build for
# Fedora and openSUSE, without Fedora's dist tag, and no source RPM, which would hold binaries.
if [ -n "$prebuilt" ]; then
    tar -czf "$top/SOURCES/$name-prebuilt.tar.gz" -C "$prebuilt" --transform 's|^|prebuilt/|' bin plugins
    rm -rf "$top/tree" "$top/vendor-stage"
    rpmbuild -bb --define "_topdir $top" --define "dist %{nil}" --with prebuilt "$top/SPECS/k1drive.spec"
    echo
    echo "Built ($version-$package_release, from $prebuilt):"
    find "$top/RPMS" -name '*.rpm' | sort
    exit 0
fi

# Source1: the crates of that tree's Cargo.lock, and the configuration that
# `cargo vendor` prints to use them, saved as .cargo/config.toml. --locked
# also stops the build if the lock file does not fit Cargo.toml.
stage="$top/vendor-stage"
mkdir -p "$stage/.cargo"
# The directory is crates-io, not vendor: the tree has a vendor/ of its own (vendor/fuser, a
# path dependency), which a directory source must not hold.
(cd "$stage" && cargo vendor --locked --manifest-path "$tree/Cargo.toml" crates-io) >"$stage/.cargo/config.toml"
tar -czf "$top/SOURCES/$name-vendor.tar.gz" -C "$stage" crates-io .cargo

# Source2: Skia's prebuilt library, which skia-bindings' build script would download when the
# window is built; the spec hands it the file instead (SKIA_BINARIES_URL), so that the build
# reaches no network. The archive is named by skia-bindings' key: the first 20 digits of the
# commit the crate was made from, the target, and the Skia features the build asks of it, sorted,
# in the key's spelling (its build_support/features.rs). A key this gets wrong names no archive,
# and the download stops the script.
skia=$stage/crates-io/skia-bindings
skia_version=$(sed -n 's/^version = "\(.*\)"$/\1/p' "$skia/Cargo.toml" | head -n 1)
skia_commit=$(sed -n 's/^ *"sha1": "\([0-9a-f]\{20\}\)[0-9a-f]*",*$/\1/p' "$skia/.cargo_vcs_info.json")
target=$(rustc -vV | sed -n 's/^host: //p')
skia_features=$(cargo tree --locked --manifest-path "$tree/Cargo.toml" -p k1drive-window \
        -e features -i skia-bindings --target "$target" --prefix none |
    sed -n 's/^skia-bindings feature "\([^"]*\)".*$/\1/p' | LC_ALL=C sort -u | awk '
        BEGIN {
            n = split("pdf gl egl x11 wayland vulkan metal d3d ganesh graphite textlayout svg skottie", ids, " ")
            for (i = 1; i <= n; i++) key[ids[i]] = ids[i]
            key["webp-encode"] = "webpe"; key["webp-decode"] = "webpd"
            key["embed-freetype"] = "ftembed"; key["freetype-woff2"] = "ftwoff2"
            key["jpeg-encode"] = "jpege"; key["jpeg-decode"] = "jpegd"
        }
        $0 in key { print key[$0] }' | LC_ALL=C sort | paste -sd- -)
for part in "$skia_version" "$skia_commit" "$target" "$skia_features"; do
    [ -n "$part" ] || { echo "could not name Skia's prebuilt archive (skia-bindings $skia_version)" >&2; exit 1; }
done
skia_key=$skia_commit-$target-$skia_features
echo "Skia: skia-binaries-$skia_key ($skia_version)"
curl --fail --location --silent --show-error --output "$top/SOURCES/$name-skia.tar.gz" \
    "https://github.com/rust-skia/skia-binaries/releases/download/$skia_version/skia-binaries-$skia_key.tar.gz"
rm -rf "$stage" "$top/tree"

if [ "$sources_only" = yes ]; then
    echo "Source tarballs ($version-$package_release):"
    ls -1 "$top/SOURCES/$name.tar.gz" "$top/SOURCES/$name-vendor.tar.gz" "$top/SOURCES/$name-skia.tar.gz"
    exit 0
fi

with=
[ "$dev_tools" = yes ] && with="--with dev_tools"
# A release's build compiles everything anew, in its build directory. A local build keeps
# Cargo's output beside target/rpm (which every build removes), so that only what changed is
# compiled again.
cargo_target=target
[ "$local_build" = yes ] && cargo_target="$root/target/rpm-cargo"
# shellcheck disable=SC2086 # $with is empty or two words
rpmbuild -ba --define "_topdir $top" --define "cargo_target $cargo_target" $with "$top/SPECS/k1drive.spec"

echo
echo "Built ($version-$package_release$([ "$dev_tools" = yes ] && echo ", with dev-tools")):"
find "$top/RPMS" "$top/SRPMS" -name '*.rpm' | sort
echo
echo "Install the packages (see docs/user-guide.md, \"Install\"):"
echo "    sudo dnf install $top/RPMS/*/k1drive*-$version-$package_release.*.rpm"
echo "Over an installed build of the same version, such as another build of main:"
echo "    sudo dnf reinstall $top/RPMS/*/k1drive*-$version-$package_release.*.rpm"
