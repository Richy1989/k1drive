#!/bin/sh
# Builds Debian packages from the committed tree (HEAD), as yourself: no root.
#
#     scripts/build-deb.sh k1drive                   # the programs: k1drived (the daemon and
#                                                      # k1drivectl) and k1drive (the window)
#     scripts/build-deb.sh k1drive-kde               # the Dolphin plugins: k1drive-kde
#     scripts/build-deb.sh k1drive --version X.Y.Z   # a release (the release workflow): X.Y.Z
#                                                      # must be the version in Cargo.toml, and
#                                                      # not X.Y.99
#
# One build of each serves every Debian and Ubuntu release, and the RPMs too
# (docs/design/packaging.md, "One build for every distribution"): the programs are built on Debian
# 12, the oldest glibc of them, and the plugins on Debian 13, the oldest Qt and KDE Frameworks. The
# packages are for the architecture they are built on, dpkg's (amd64, arm64): the release builds
# each on both.
# The packages land in target/deb/, and what they hold of the build in target/deb/prebuilt/: bin/
# (the programs) and plugins/ (under Qt's plugin directory), from which
# `scripts/build-rpm.sh --prebuilt target/deb/prebuilt` makes the RPMs.
#
# Needs dpkg-dev; for the programs the Rust of RUST_VERSION (.github/workflows/tests.yml), a C and
# C++ compiler, pkg-config, curl, and the fontconfig and freetype headers (Skia's prebuilt library
# is downloaded by the skia-bindings crate); for the plugins cmake, extra-cmake-modules and the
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

build=
version=
while [ $# -gt 0 ]; do
    case $1 in
        k1drive | k1drive-kde) build=$1 ;;
        --version)
            [ $# -ge 2 ] || { echo "--version needs a version, X.Y.Z" >&2; exit 2; }
            version=$2
            shift
            ;;
        *) echo "unknown argument: $1 (see the top of this script)" >&2; exit 2 ;;
    esac
    shift
done
[ -n "$build" ] || { echo "which build: k1drive or k1drive-kde (see the top of this script)" >&2; exit 2; }

local_build=no
if [ -n "$version" ]; then
    if ! echo "$version" | grep -qx '[0-9][0-9]*\.[0-9][0-9]*\.[0-9][0-9]*'; then
        echo "--version takes a release's version, X.Y.Z, not '$version'" >&2
        exit 2
    fi
    k1drive_check_release_version "$root" "$version" || exit 2
    deb_version=$version-1
else
    version=$(k1drive_file_version "$root")
    deb_version=$version-0
    local_build=yes
fi
commit=$(k1drive_commit "$root")

if [ -n "$(git -C "$root" status --porcelain --untracked-files=no)" ]; then
    echo "note: the working tree has uncommitted changes; only what HEAD holds is packaged." >&2
fi

# This build's part of target/deb/ starts from nothing; the other build's stays, since the two are
# made in different containers that share the checkout. Each package is staged in a tree of its
# own, $work/<package>.
work="$out/work-$build"
case $build in
    k1drive) packages="k1drived k1drive" prebuilt="$out/prebuilt/bin" ;;
    k1drive-kde) packages="k1drive-kde" prebuilt="$out/prebuilt/plugins" ;;
esac
rm -rf "$work" "$prebuilt"
for package in $packages; do
    rm -f "$out/${package}_"*.deb
    mkdir -p "$work/$package/DEBIAN"
done
mkdir -p "$work/tree" "$prebuilt"

# The committed tree. Its files take this build's time (-m), not the commit's: two builds of one
# version unpack at the same path, and Cargo, whose output a local build keeps, tells a changed
# file only by a time later than its last build.
tree="$work/tree/k1drive-$version"
git -C "$root" archive --format=tar --prefix="k1drive-$version/" HEAD | tar -xmf - -C "$work/tree"

case $build in
    k1drive)
        # The Rust workspace, with crates.io and Skia's archive from the network. A release's build
        # compiles everything anew, in the tree; a local build keeps Cargo's output beside
        # target/deb, so that only what changed is compiled again. fault-injection and dev-tools are
        # never in a Debian package.
        cargo_target="$tree/target"
        [ "$local_build" = yes ] && cargo_target="$root/target/deb-cargo"
        export CARGO_TARGET_DIR="$cargo_target"
        # The commit the programs show; the tree has no .git to ask.
        export K1DRIVE_COMMIT="$commit"
        cargo build --release --locked --manifest-path "$tree/Cargo.toml" -p k1drived -p k1drivectl
        cargo build --release --locked --manifest-path "$tree/Cargo.toml" -p k1drive-window
        if grep -aq io.github.kartas39.K1Drive.TokenExport "$cargo_target/release/k1drived"; then
            echo "k1drived was built with the dev-tools feature" >&2
            exit 1
        fi
        for program in k1drived k1drivectl k1drive; do
            install -Dm 0755 "$cargo_target/release/$program" "$prebuilt/$program"
            strip "$prebuilt/$program"
        done
        install -Dm 0755 -t "$work/k1drived/usr/bin" "$prebuilt/k1drived" "$prebuilt/k1drivectl"
        install -Dm 0755 -t "$work/k1drive/usr/bin" "$prebuilt/k1drive"
        # The units, the D-Bus activation file, the move from KOneDrive and the repository's
        # configuration are the daemon's package's; the launcher entry, the window's start at
        # login and the icon are the window's.
        (cd "$tree" && sh scripts/install-session-files.sh "$work/k1drived" &&
            sh scripts/install-package-files.sh "$work/k1drived" deb)
        for part in usr/share/applications usr/share/icons etc/xdg; do
            mkdir -p "$(dirname "$work/k1drive/$part")"
            mv "$work/k1drived/$part" "$work/k1drive/$part"
        done
        # The scripts, with the work in the user managers that the RPM's scripts share.
        for script in postinst prerm; do
            awk -v fragment="$tree/packaging/systemd/user-managers.sh" '
                $0 == "#@USER_MANAGERS@" { while ((getline line <fragment) > 0) print line; found = 1; next }
                { print }
                END { if (!found) exit 1 }' \
                "$tree/packaging/debian/k1drived.$script" >"$work/k1drived/DEBIAN/$script"
            chmod 0755 "$work/k1drived/DEBIAN/$script"
        done
        ;;
    k1drive-kde)
        # The plugins with KDE's install directories under /usr: on Debian and Ubuntu, Qt's plugin
        # directory is /usr/lib/<triplet>/qt6/plugins.
        staging="$work/k1drive-kde"
        cmake -S "$tree/dolphin" -B "$work/build" -DCMAKE_BUILD_TYPE=Release \
            -DCMAKE_INSTALL_PREFIX=/usr -DBUILD_TESTING=OFF >/dev/null
        cmake --build "$work/build" --parallel
        DESTDIR="$staging" cmake --install "$work/build" >/dev/null
        plugins=$(cd "$staging" && find usr/lib -type d -path '*/qt6/plugins' | head -n 1)
        [ -n "$plugins" ] || { echo "no Qt plugin directory under $staging/usr/lib" >&2; exit 1; }
        for object in $(cd "$staging" && find "$plugins" -type f -name '*.so'); do
            strip --strip-unneeded "$staging/$object"
            install -Dm 0644 "$staging/$object" "$prebuilt/${object#"$plugins"/}"
        done
        [ -f "$prebuilt/kf6/overlayicon/k1driveoverlay.so" ]
        [ -f "$prebuilt/kf6/kfileitemaction/k1driveactions.so" ]
        ;;
esac

# dpkg-shlibdeps reads a debian/control beside the packages' trees, which only has to exist.
mkdir -p "$work/debian"
echo "Source: k1drive" >"$work/debian/control"
arch=$(dpkg --print-architecture)
built=
for package in $packages; do
    staging="$work/$package"
    # The license, as Debian's copyright file, is the one document a package carries: the
    # documentation is the repository's, on GitHub (docs/design/packaging.md).
    install -Dm 0644 "$tree/LICENSE" "$staging/usr/share/doc/$package/copyright"

    # The libraries the package's programs or plugins link, as dpkg-shlibdeps names their
    # packages. The objects are the package's own paths, relative to its tree, so none has a
    # space, wherever the checkout is.
    set --
    for object in $(cd "$staging" && find usr -type f \( -path 'usr/bin/*' -o -name '*.so' \)); do
        set -- "$@" "$package/$object"
    done
    shlibs=$(cd "$work" && dpkg-shlibdeps -O "$@" | sed -n 's/^shlibs:Depends=//p')
    [ -n "$shlibs" ] || { echo "dpkg-shlibdeps found no library for $package" >&2; exit 1; }

    # Every file under /etc is a conffile: a person's change to it survives an upgrade, and the
    # purge removes it (docs/design/packaging.md §6).
    if [ -d "$staging/etc" ]; then
        (cd "$staging" && find etc -type f | sort | sed 's|^|/|') >"$staging/DEBIAN/conffiles"
    fi

    size=$(du -sk "$staging" --exclude=DEBIAN | cut -f1)
    sed -e "s|@VERSION@|$deb_version|g" -e "s|@ARCH@|$arch|" -e "s|@SHLIBS@|$shlibs|" \
        -e "s|@INSTALLED_SIZE@|$size|" "$tree/packaging/debian/$package.control" >"$staging/DEBIAN/control"
    if grep -q '@[A-Z_]*@' "$staging/DEBIAN/control"; then
        echo "a placeholder is left in $package's control file" >&2
        exit 1
    fi

    # xz, which every release's dpkg reads (Debian 12's reads no zstd).
    file="$out/${package}_${deb_version}_${arch}.deb"
    dpkg-deb --root-owner-group -Zxz --build "$staging" "$file" >/dev/null
    built="$built $file"
done
rm -rf "$work"

echo
for file in $built; do
    echo "Built ($deb_version): $file"
    echo "Depends: $(dpkg-deb -f "$file" Depends)"
done
