#!/bin/sh
# Builds a Debian package from the committed tree (HEAD), as yourself: no root.
#
#     scripts/build-deb.sh konedrive                   # the daemon, konedrivectl and the window
#     scripts/build-deb.sh konedrive-kde               # the Dolphin plugins
#     scripts/build-deb.sh konedrive --version X.Y.Z   # a release (the release workflow): X.Y.Z
#                                                      # must be the version in Cargo.toml, and
#                                                      # not X.Y.99
#
# One build of each serves every Debian and Ubuntu release, and the RPMs too
# (docs/design/packaging.md, "One build for every distribution"): konedrive is built on Debian 12,
# the oldest glibc of them, and konedrive-kde on Debian 13, the oldest Qt and KDE Frameworks. The
# package is for the architecture it is built on, dpkg's (amd64, arm64): the release builds each
# on both.
# The package lands in target/deb/, and what it holds of the build in target/deb/prebuilt/: bin/
# (konedrive) and plugins/ (konedrive-kde, under Qt's plugin directory), from which
# `scripts/build-rpm.sh --prebuilt target/deb/prebuilt` makes the RPMs.
#
# Needs dpkg-dev; for konedrive the Rust of RUST_VERSION (.github/workflows/tests.yml), a C and
# C++ compiler, pkg-config, curl, and the fontconfig and freetype headers (Skia's prebuilt library
# is downloaded by the skia-bindings crate); for konedrive-kde cmake, extra-cmake-modules and the
# headers of Qt 6 and of KIO, KCoreAddons and KI18n.
#
# The version: HEAD's Cargo.toml's as it is (scripts/version.sh), such as 0.3.99 between releases,
# with Debian's revision: X.Y.Z-1 for a release (--version), X.Y.Z-0 for any other build, which
# the release's packages of the same version always replace. Uncommitted changes are not packaged.
set -eu
# What the package installs is readable by everyone, whatever the caller's umask; dpkg-deb also
# refuses a DEBIAN directory that is not.
umask 022

root=$(cd "$(dirname "$0")/.." && pwd)
out="$root/target/deb"
. "$root/scripts/version.sh"

package=
version=
while [ $# -gt 0 ]; do
    case $1 in
        konedrive | konedrive-kde) package=$1 ;;
        --version)
            [ $# -ge 2 ] || { echo "--version needs a version, X.Y.Z" >&2; exit 2; }
            version=$2
            shift
            ;;
        *) echo "unknown argument: $1 (see the top of this script)" >&2; exit 2 ;;
    esac
    shift
done
[ -n "$package" ] || { echo "which package: konedrive or konedrive-kde (see the top of this script)" >&2; exit 2; }

local_build=no
if [ -n "$version" ]; then
    if ! echo "$version" | grep -qx '[0-9][0-9]*\.[0-9][0-9]*\.[0-9][0-9]*'; then
        echo "--version takes a release's version, X.Y.Z, not '$version'" >&2
        exit 2
    fi
    konedrive_check_release_version "$root" "$version" || exit 2
    deb_version=$version-1
else
    version=$(konedrive_file_version "$root")
    deb_version=$version-0
    local_build=yes
fi
commit=$(konedrive_commit "$root")

if [ -n "$(git -C "$root" status --porcelain --untracked-files=no)" ]; then
    echo "note: the working tree has uncommitted changes; only what HEAD holds is packaged." >&2
fi

# This package's part of target/deb/ starts from nothing; the other package's stays, since the two
# are built in different containers that share the checkout.
work="$out/work-$package"
staging="$work/root"
case $package in
    konedrive) prebuilt="$out/prebuilt/bin" ;;
    konedrive-kde) prebuilt="$out/prebuilt/plugins" ;;
esac
rm -rf "$work" "$prebuilt" "$out/${package}_"*.deb
mkdir -p "$work/tree" "$staging/DEBIAN" "$prebuilt"

# The committed tree. Its files take this build's time (-m), not the commit's: two builds of one
# version unpack at the same path, and Cargo, whose output a local build keeps, tells a changed
# file only by a time later than its last build.
tree="$work/tree/konedrive-$version"
git -C "$root" archive --format=tar --prefix="konedrive-$version/" HEAD | tar -xmf - -C "$work/tree"

case $package in
    konedrive)
        # The Rust workspace, with crates.io and Skia's archive from the network. A release's build
        # compiles everything anew, in the tree; a local build keeps Cargo's output beside
        # target/deb, so that only what changed is compiled again. fault-injection and dev-tools are
        # never in a Debian package.
        cargo_target="$tree/target"
        [ "$local_build" = yes ] && cargo_target="$root/target/deb-cargo"
        export CARGO_TARGET_DIR="$cargo_target"
        # The commit the programs show; the tree has no .git to ask.
        export KONEDRIVE_COMMIT="$commit"
        cargo build --release --locked --manifest-path "$tree/Cargo.toml" -p konedrived -p konedrivectl
        # "Start at login" starts the program installed here.
        KONEDRIVE_INSTALLED_PROGRAM=/usr/bin/konedrive \
            cargo build --release --locked --manifest-path "$tree/Cargo.toml" -p konedrive-window
        if grep -aq org.konedrive.TokenExport "$cargo_target/release/konedrived"; then
            echo "konedrived was built with the dev-tools feature" >&2
            exit 1
        fi
        for program in konedrived konedrivectl konedrive; do
            install -Dm 0755 "$cargo_target/release/$program" "$prebuilt/$program"
            strip "$prebuilt/$program"
            install -Dm 0755 "$prebuilt/$program" "$staging/usr/bin/$program"
        done
        (cd "$tree" && sh scripts/install-session-files.sh "$staging")
        install -m 0755 "$tree/packaging/debian/konedrive.postinst" "$staging/DEBIAN/postinst"
        install -m 0755 "$tree/packaging/debian/konedrive.prerm" "$staging/DEBIAN/prerm"
        objects=$(cd "$staging" && find usr/bin -type f)
        ;;
    konedrive-kde)
        # The plugins with KDE's install directories under /usr: on Debian and Ubuntu, Qt's plugin
        # directory is /usr/lib/<triplet>/qt6/plugins.
        cmake -S "$tree/dolphin" -B "$work/build" -DCMAKE_BUILD_TYPE=Release \
            -DCMAKE_INSTALL_PREFIX=/usr -DBUILD_TESTING=OFF >/dev/null
        cmake --build "$work/build" --parallel
        DESTDIR="$staging" cmake --install "$work/build" >/dev/null
        plugins=$(cd "$staging" && find usr/lib -type d -path '*/qt6/plugins' | head -n 1)
        [ -n "$plugins" ] || { echo "no Qt plugin directory under $staging/usr/lib" >&2; exit 1; }
        objects=$(cd "$staging" && find "$plugins" -type f -name '*.so')
        for object in $objects; do
            strip --strip-unneeded "$staging/$object"
            install -Dm 0644 "$staging/$object" "$prebuilt/${object#"$plugins"/}"
        done
        [ -f "$prebuilt/kf6/overlayicon/konedriveoverlay.so" ]
        [ -f "$prebuilt/kf6/kfileitemaction/konedriveactions.so" ]
        ;;
esac
# The license, as Debian's copyright file, is the one document a package carries: the
# documentation is the repository's, on GitHub (docs/design/packaging.md).
install -Dm 0644 "$tree/LICENSE" "$staging/usr/share/doc/$package/copyright"

# The libraries the programs or plugins link, as dpkg-shlibdeps names their packages; it reads
# a debian/control beside the package's tree, which only has to exist. $objects are the package's
# own paths, relative to its tree, so none has a space, wherever the checkout is.
mkdir -p "$work/debian"
echo "Source: konedrive" >"$work/debian/control"
set --
for object in $objects; do
    set -- "$@" "root/$object"
done
shlibs=$(cd "$work" && dpkg-shlibdeps -O "$@" | sed -n 's/^shlibs:Depends=//p')
[ -n "$shlibs" ] || { echo "dpkg-shlibdeps found no library" >&2; exit 1; }

size=$(du -sk "$staging/usr" | cut -f1)
arch=$(dpkg --print-architecture)
sed -e "s|@VERSION@|$deb_version|g" -e "s|@ARCH@|$arch|" -e "s|@SHLIBS@|$shlibs|" \
    -e "s|@INSTALLED_SIZE@|$size|" "$tree/packaging/debian/$package.control" >"$staging/DEBIAN/control"
if grep -q '@[A-Z_]*@' "$staging/DEBIAN/control"; then
    echo "a placeholder is left in $package's control file" >&2
    exit 1
fi

# xz, which every release's dpkg reads (Debian 12's reads no zstd).
file="$out/${package}_${deb_version}_${arch}.deb"
dpkg-deb --root-owner-group -Zxz --build "$staging" "$file" >/dev/null
rm -rf "$work"

echo
echo "Built ($deb_version): $file"
echo "Depends: $(dpkg-deb -f "$file" Depends)"
