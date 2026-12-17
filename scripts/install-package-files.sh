#!/bin/sh
# Installs what only the packages hold, under the directory DESTDIR (a package's root), for the
# package format FORMAT, rpm or deb:
#
#     scripts/install-package-files.sh DESTDIR FORMAT
#
#   - the move from KOneDrive (docs/design/packaging.md §8): its script
#     /usr/lib/k1drive/move-from-konedrive, its unit k1drive-move-from-konedrive.service, and the
#     drop-ins move-from-konedrive.conf of k1drived.service and k1drived-login.service;
#   - the package repository's configuration (docs/design/packaging.md §6), at the address in
#     packaging/repository/address and with the key packaging/repository/k1drive.asc:
#       rpm: /etc/yum.repos.d/k1drive.repo (dnf), /etc/zypp/repos.d/k1drive.repo (zypper) and the
#            key, /usr/share/k1drive/k1drive.asc;
#       deb: /etc/apt/sources.list.d/k1drive.sources, the key inside.
#
# The RPM's %install (packaging/rpm/k1drive.spec) and scripts/build-deb.sh both use it, for the
# package k1drived. The AppImage and the developer install have none of these.
set -eu

usage="usage: $0 DESTDIR rpm|deb"
destdir=${1:?$usage}
format=${2:?$usage}
source=$(cd "$(dirname "$0")/.." && pwd)/packaging

move=$source/move-from-konedrive
units=$destdir/usr/lib/systemd/user
install -Dm 0755 "$move/move-from-konedrive" "$destdir/usr/lib/k1drive/move-from-konedrive"
install -Dm 0644 -t "$units" "$move/k1drive-move-from-konedrive.service"
install -Dm 0644 -t "$units/k1drived.service.d" "$move/k1drived.service.d/move-from-konedrive.conf"
install -Dm 0644 -t "$units/k1drived-login.service.d" "$move/k1drived-login.service.d/move-from-konedrive.conf"

address=$(cat "$source/repository/address")
case $address in
    https://*[!/]) ;;
    *) echo "$source/repository/address is not an https address without a slash at its end" >&2; exit 1 ;;
esac
key=$source/repository/k1drive.asc
grep -qx -- '-----BEGIN PGP PUBLIC KEY BLOCK-----' "$key"

case $format in
    rpm)
        install -Dm 0644 "$key" "$destdir/usr/share/k1drive/k1drive.asc"
        # dnf: a site out of reach is skipped with a warning, and the metadata is looked at again
        # after 6 hours, as Fedora's updates are. dnf reads pkg_gpgcheck, and zypper both: the
        # packages are checked even though the metadata is signed too.
        mkdir -p "$destdir/etc/yum.repos.d" "$destdir/etc/zypp/repos.d"
        cat >"$destdir/etc/yum.repos.d/k1drive.repo" <<END
[k1drive]
name=K1Drive
baseurl=$address/rpm/
enabled=1
gpgcheck=1
pkg_gpgcheck=1
repo_gpgcheck=1
gpgkey=file:///usr/share/k1drive/k1drive.asc
metadata_expire=6h
skip_if_unavailable=1
END
        cat >"$destdir/etc/zypp/repos.d/k1drive.repo" <<END
[k1drive]
name=K1Drive
type=rpm-md
baseurl=$address/rpm/
enabled=1
autorefresh=1
gpgcheck=1
pkg_gpgcheck=1
repo_gpgcheck=1
gpgkey=file:///usr/share/k1drive/k1drive.asc
END
        chmod 0644 "$destdir/etc/yum.repos.d/k1drive.repo" "$destdir/etc/zypp/repos.d/k1drive.repo"
        ;;
    deb)
        # deb822, with the key in Signed-By: each of its lines indented, an empty one as " .".
        sources=$destdir/etc/apt/sources.list.d/k1drive.sources
        mkdir -p "$(dirname "$sources")"
        {
            printf 'Types: deb\nURIs: %s/deb\nSuites: stable\nComponents: main\nSigned-By:\n' "$address"
            sed -e 's/^$/./' -e 's/^/ /' "$key"
        } >"$sources"
        chmod 0644 "$sources"
        ;;
    *) echo "$usage" >&2; exit 2 ;;
esac
