#!/bin/sh
# Builds the AppImage of this machine's architecture (uname -m: x86_64 or aarch64) from a build's
# programs and plugins, as yourself: no root, no compiler (docs/design/packaging.md §7).
#
#     scripts/build-appimage.sh PREBUILT
#
# PREBUILT is what scripts/build-deb.sh leaves in target/deb/prebuilt: bin/ of the k1drive
# package and plugins/ of k1drive-kde, both built for this architecture. The release workflow
# fetches them from its builds. The AppImage lands in target/appimage/K1Drive-<arch>.AppImage.
#
# The AppImage holds packaging/appimage/AppRun, its entry point, the programs and plugins, the
# session's files of packaging/ as they are, the icon, and the license. appimagetool makes it with
# the runtime of type2-runtime. Both come from pinned releases, downloaded into
# target/appimage/tools and checked against their SHA-256 here: appimagetool would otherwise
# download the runtime of the "continuous" release. appimagetool runs without FUSE (APPIMAGE_EXTRACT_AND_RUN), and needs
# file(1) and desktop-file-validate (desktop-file-utils); the downloads need curl.
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
prebuilt=$(cd "${1:?usage: $0 PREBUILT}" && pwd)
out=$root/target/appimage
arch=$(uname -m)

appimagetool_release=https://github.com/AppImage/appimagetool/releases/download/1.9.1
runtime_release=https://github.com/AppImage/type2-runtime/releases/download/20251108
case $arch in
    x86_64)
        appimagetool_sha256=ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0
        runtime_sha256=2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d
        ;;
    aarch64)
        appimagetool_sha256=f0837e7448a0c1e4e650a93bb3e85802546e60654ef287576f46c71c126a9158
        runtime_sha256=00cbdfcf917cc6c0ff6d3347d59e0ca1f7f45a6df1a428a0d6d8a78664d87444
        ;;
    *) echo "no AppImage is built for $arch" >&2; exit 2 ;;
esac

# A tool, downloaded once and checked each time.
fetch() {
    url=$1 sha256=$2 file=$out/tools/${1##*/}
    if [ ! -f "$file" ]; then
        mkdir -p "$out/tools"
        curl -fsSL --retry 3 -o "$file.part" "$url"
        mv "$file.part" "$file"
    fi
    if ! echo "$sha256  $file" | sha256sum -c --quiet; then
        rm -f "$file"
        echo "$url is not the file pinned here" >&2
        exit 1
    fi
    chmod 755 "$file"
}
fetch "$appimagetool_release/appimagetool-$arch.AppImage" "$appimagetool_sha256"
fetch "$runtime_release/runtime-$arch" "$runtime_sha256"

appdir=$out/K1Drive.AppDir
appimage=$out/K1Drive-$arch.AppImage
rm -rf "$appdir" "$appimage"

install -Dm755 "$root/packaging/appimage/AppRun" "$appdir/AppRun"
for program in k1drived k1drivectl k1drive; do
    install -Dm755 "$prebuilt/bin/$program" "$appdir/usr/bin/$program"
done
for plugin in kf6/overlayicon/k1driveoverlay.so kf6/kfileitemaction/k1driveactions.so; do
    install -Dm755 "$prebuilt/plugins/$plugin" "$appdir/usr/lib/plugins/$plugin"
done
install -Dm644 -t "$appdir/usr/share/k1drive" "$root/packaging/systemd/k1drived.service" \
    "$root/packaging/systemd/k1drived-login.service" \
    "$root/packaging/dbus/io.github.kartas39.K1Drive.Daemon.service" \
    "$root/packaging/applications/io.github.kartas39.K1Drive.desktop"
install -Dm644 "$root/packaging/autostart/io.github.kartas39.K1Drive.desktop" \
    "$appdir/usr/share/k1drive/autostart/io.github.kartas39.K1Drive.desktop"
install -Dm644 "$root/packaging/icons/k1drive.svg" "$appdir/usr/share/icons/hicolor/scalable/apps/io.github.kartas39.K1Drive.svg"
for size in 16x16 22x22 24x24; do
    install -Dm644 "$root/packaging/icons/k1drive-small.svg" "$appdir/usr/share/icons/hicolor/$size/apps/io.github.kartas39.K1Drive.svg"
done
install -Dm644 "$root/LICENSE" "$appdir/usr/share/licenses/k1drive/LICENSE"

# The AppImage's own entry and icon, which show the AppImage file: the launcher entry's and the
# icon AppRun installs.
install -Dm644 "$root/packaging/applications/io.github.kartas39.K1Drive.desktop" "$appdir/io.github.kartas39.K1Drive.desktop"
install -Dm644 "$root/packaging/icons/k1drive.svg" "$appdir/io.github.kartas39.K1Drive.svg"

APPIMAGE_EXTRACT_AND_RUN=1 ARCH=$arch "$out/tools/appimagetool-$arch.AppImage" --no-appstream \
    --runtime-file "$out/tools/runtime-$arch" "$appdir" "$appimage"
echo "$appimage"
