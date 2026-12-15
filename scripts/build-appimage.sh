#!/bin/sh
# Builds the AppImage of this machine's architecture (uname -m: x86_64 or aarch64) from a build's
# programs and plugins, as yourself: no root, no compiler (docs/design/packaging.md §7).
#
#     scripts/build-appimage.sh PREBUILT
#
# PREBUILT is what scripts/build-deb.sh leaves in target/deb/prebuilt: bin/ of the konedrive
# package and plugins/ of konedrive-kde, both built for this architecture. The release workflow
# fetches them from its builds. The AppImage lands in target/appimage/KOneDrive-<arch>.AppImage.
#
# The AppImage holds packaging/appimage/AppRun, its entry point, the programs and plugins, the
# session's files of packaging/ as they are, and the license. appimagetool makes it with the
# runtime of type2-runtime. Both come from pinned releases, downloaded into target/appimage/tools
# and checked against their SHA-256 here: appimagetool would otherwise download the runtime of the
# "continuous" release. appimagetool runs without FUSE (APPIMAGE_EXTRACT_AND_RUN), and needs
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

appdir=$out/KOneDrive.AppDir
appimage=$out/KOneDrive-$arch.AppImage
rm -rf "$appdir" "$appimage"

install -Dm755 "$root/packaging/appimage/AppRun" "$appdir/AppRun"
for program in konedrived konedrivectl konedrive; do
    install -Dm755 "$prebuilt/bin/$program" "$appdir/usr/bin/$program"
done
for plugin in kf6/overlayicon/konedriveoverlay.so kf6/kfileitemaction/konedriveactions.so; do
    install -Dm755 "$prebuilt/plugins/$plugin" "$appdir/usr/lib/plugins/$plugin"
done
install -Dm644 -t "$appdir/usr/share/konedrive" "$root/packaging/systemd/konedrived.service" \
    "$root/packaging/dbus/org.konedrive.Daemon.service" \
    "$root/packaging/applications/org.konedrive.KOneDrive.desktop"
install -Dm644 "$root/LICENSE" "$appdir/usr/share/licenses/konedrive/LICENSE"

# The AppImage's own entry and icon, which show the AppImage file. The launcher entry AppRun
# installs keeps the theme's folder-cloud.
sed 's|^Icon=folder-cloud$|Icon=org.konedrive.KOneDrive|' \
    "$root/packaging/applications/org.konedrive.KOneDrive.desktop" >"$appdir/org.konedrive.KOneDrive.desktop"
grep -qx 'Icon=org.konedrive.KOneDrive' "$appdir/org.konedrive.KOneDrive.desktop"
install -Dm644 "$root/packaging/appimage/org.konedrive.KOneDrive.svg" "$appdir/org.konedrive.KOneDrive.svg"

APPIMAGE_EXTRACT_AND_RUN=1 ARCH=$arch "$out/tools/appimagetool-$arch.AppImage" --no-appstream \
    --runtime-file "$out/tools/runtime-$arch" "$appdir" "$appimage"
echo "$appimage"
