#!/bin/sh
# Builds K1Drive's package repository: the site the release publishes on GitHub Pages
# (.github/workflows/release.yml, docs/design/packaging.md §6). It holds an rpm-md repository for
# Fedora and openSUSE and an apt repository for Debian and Ubuntu, each of both architectures,
# signed with the one secret key of the GnuPG keyring ($GNUPGHOME).
#
#     scripts/build-package-repository.sh SITE VERSION NEW [EARLIER...]
#
# The site is published at the address in packaging/repository/address, where the packages'
# configuration of the repository points (scripts/install-package-files.sh), and where k1drived
# asks for the latest release. SITE is made anew. VERSION is this build's, X.Y.Z, which latest.json
# names. NEW holds this build's packages, whose RPMs are signed here. Each EARLIER holds packages of
# earlier releases as their release pages have them, signed already. The .rpm and .deb files are
# taken from anywhere below each directory. What SITE holds:
#
#   index.html                 what the site is, with links to the install and the release
#   latest.json                this build's release, its tag_name and html_url as GitHub names
#                              them, which k1drived reads (docs/design/accounts.md §13)
#   k1drive.asc                the public key
#   rpm/*.rpm, rpm/repodata/   createrepo_c's metadata; repomd.xml.asc is its signature
#   deb/pool/main/*.deb
#   deb/dists/stable/          Release, signed as InRelease and Release.gpg, and the Packages
#                              index of main for amd64 and arm64, under by-hash/ too
#
# No file to add the repository by hand: k1drived brings its own (docs/design/packaging.md §6).
#
# GitHub Pages lets a cache keep a file for 10 minutes, so for those minutes after a deploy a client
# may read either site's index: apt's InRelease, or the repomd.xml of dnf and zypper.
#
#   - The new index names its files by their hashes: apt's indexes are kept under by-hash/
#     (Acquire-By-Hash), and createrepo_c puts the hash in each metadata file's name. So no older
#     copy under an unchanged name is read.
#   - The published index names the files it was made with, which this site keeps beside its own:
#     they are fetched from URL, each checked against its hash. Without them (the first publish,
#     the site out of reach) the site is built all the same, and the log says so.
#
# Every index the new Release names is checked to be there by its hash, and the build stops if one
# is not.
#
# Needs gpg, rpmsign (rpm), createrepo_c, apt-ftparchive (apt-utils) and curl: the release workflow
# runs it on Debian 13.
set -eu

site=${1:?usage: $0 SITE VERSION NEW [EARLIER...]}
version=${2:?usage: $0 SITE VERSION NEW [EARLIER...]}
new=${3:?usage: $0 SITE VERSION NEW [EARLIER...]}
shift 3
url=$(cat "$(dirname "$0")/../packaging/repository/address")

# The key: the keyring's one secret key.
keys=$(gpg --batch --with-colons --list-secret-keys | grep -c '^sec:' || true)
if [ "$keys" != 1 ]; then
    echo "the keyring has $keys secret keys; the repository is signed with exactly one" >&2
    exit 1
fi
key=$(gpg --batch --with-colons --list-secret-keys | awk -F: '/^fpr:/ { print $10; exit }')
sign() {
    gpg --batch --yes --local-user "$key" "$@"
}

file_hash() {
    case $1 in
        SHA256 | sha256) sha256sum <"$2" | cut -d ' ' -f 1 ;;
        SHA512 | sha512) sha512sum <"$2" | cut -d ' ' -f 1 ;;
    esac
}

# The files an index names, as "TYPE HASH FILE" lines. rpm_metadata reads a repomd.xml: FILE is a
# metadata file below rpm/. apt_indexes reads a Release or an InRelease: FILE is where by-hash keeps
# a Packages index of main, below dists/stable/.
rpm_metadata() {
    awk '/<checksum type="/ { split($0, part, "\""); type = part[2]; hash = $0
            sub(/.*">/, "", hash); sub(/<.*/, "", hash) }
        /<location href="/ { split($0, part, "\""); print type, hash, part[2] }' "$1" |
        grep -E '^sha(256|512) [0-9a-f]+ repodata/[0-9a-f]+-[a-z_]+\.(xml|sqlite)(\.(gz|bz2|xz|zst))?$' || true
}
apt_indexes() {
    awk '/^[^ ]/ { type = ""; if ($1 == "SHA256:" || $1 == "SHA512:") type = substr($1, 1, length($1) - 1); next }
        type != "" && $1 ~ /^[0-9a-f]+$/ && $3 ~ /^main\/binary-[a-z0-9]+\/Packages(\.gz)?$/ {
            dir = $3; sub(/\/[^\/]*$/, "", dir); print type, $1, dir "/by-hash/" type "/" $1 }' "$1"
}

# Keeps beside this site's own files those the published site's index names (above). DIR is a
# directory of the site, and of URL alike; INDEX is below it, and LIST reads it. Never fails.
published=$(mktemp -d)
trap 'rm -rf "$published"' EXIT
keep_published() {
    dir=$1 index=$2 list=$3 what=$4
    if ! curl -fsS --max-time 60 -o "$published/index" "$url/$dir/$index" 2>"$published/error"; then
        echo "Kept no $what of the published site: its $index could not be read ($(cat "$published/error"))."
        return 0
    fi
    "$list" "$published/index" >"$published/list"
    kept=0
    lost=0
    while read -r type hash file; do
        [ ! -f "$site/$dir/$file" ] || continue
        if curl -fsS --max-time 60 -o "$published/file" "$url/$dir/$file" 2>/dev/null &&
            [ "$(file_hash "$type" "$published/file")" = "$hash" ]; then
            mkdir -p "$(dirname "$site/$dir/$file")"
            mv "$published/file" "$site/$dir/$file"
            kept=$((kept + 1))
        else
            lost=$((lost + 1))
        fi
    done <"$published/list"
    echo "Kept $kept $what of the published site beside the new ones; $lost could not be fetched."
}

rm -rf "$site"
mkdir -p "$site/rpm" "$site/deb/pool/main"
gpg --batch --armor --export "$key" >"$site/k1drive.asc"

# This build's RPMs, signed, then the earlier releases' beside them, as they are. Each name holds
# its version, so none replaces another.
find "$new" -name '*.rpm' -exec cp -t "$site/rpm" {} +
signed=$(find "$site/rpm" -name '*.rpm')
[ -n "$signed" ] || { echo "no RPM in $new" >&2; exit 1; }
# shellcheck disable=SC2086 # $signed is a list of paths this script made, without spaces
rpmsign --addsign --define "_gpg_name $key" $signed
for earlier in "$@"; do
    find "$earlier" -name '*.rpm' -exec cp -t "$site/rpm" {} +
done
createrepo_c --quiet "$site/rpm"
sign --armor --detach-sign --output "$site/rpm/repodata/repomd.xml.asc" "$site/rpm/repodata/repomd.xml"
keep_published rpm repodata/repomd.xml rpm_metadata "metadata files"

for dir in "$new" "$@"; do
    find "$dir" -name '*.deb' -exec cp -t "$site/deb/pool/main" {} +
done
[ -n "$(find "$site/deb/pool/main" -name '*.deb')" ] || { echo "no .deb in $new" >&2; exit 1; }
dists=$site/deb/dists/stable
for arch in amd64 arm64; do
    index=$dists/main/binary-$arch
    mkdir -p "$index"
    (cd "$site/deb" && apt-ftparchive --arch "$arch" packages pool/main) >"$index/Packages"
    gzip -9n --keep "$index/Packages"
done
# Written beside dists/stable first, so that the Release being written is not listed in itself.
apt-ftparchive \
    -o APT::FTPArchive::DoByHash=true \
    -o APT::FTPArchive::Release::Origin=K1Drive \
    -o APT::FTPArchive::Release::Label=K1Drive \
    -o APT::FTPArchive::Release::Suite=stable \
    -o APT::FTPArchive::Release::Codename=stable \
    -o "APT::FTPArchive::Release::Architectures=amd64 arm64" \
    -o APT::FTPArchive::Release::Components=main \
    -o "APT::FTPArchive::Release::Description=K1Drive, the OneDrive client with files on demand" \
    release "$dists" >"$site/deb/Release"
mv "$site/deb/Release" "$dists/Release"
sign --clearsign --output "$dists/InRelease" "$dists/Release"
sign --armor --detach-sign --output "$dists/Release.gpg" "$dists/Release"

keep_published deb/dists/stable InRelease apt_indexes indexes

# Every index the new Release names is there by its hash.
named=$(apt_indexes "$dists/Release")
[ -n "$named" ] || { echo "$dists/Release names no index" >&2; exit 1; }
echo "$named" | while read -r type hash file; do
    if [ ! -f "$dists/$file" ]; then
        echo "$dists/$file is not there, though the Release names it" >&2
        exit 1
    fi
done

# The page at the site's root, which GitHub's About links to: static, no script.
fingerprint=$(echo "$key" | sed 's/..../& /g; s/ $//')
repository=https://github.com/kartas39/k1drive
cat >"$site/index.html" <<EOF
<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>K1Drive packages</title>
</head>
<body>
<h1>K1Drive packages</h1>
<p>K1Drive shows your OneDrive or Google Drive as a folder of files at their real sizes, on Linux:
a file takes no space until something reads it.</p>
<ul>
<li><a href="$repository">K1Drive on GitHub</a></li>
<li><a href="$repository/blob/main/docs/user-guide.md#install">How to install it</a></li>
<li><a href="$repository/releases/latest">The latest release</a></li>
</ul>
<p>This site is the package repository that K1Drive's packages add and update from:
<code>rpm/</code> for Fedora and openSUSE, <code>deb/</code> for Debian and Ubuntu. It is signed
with the key <a href="k1drive.asc"><code>k1drive.asc</code></a>, whose fingerprint is
<code>$fingerprint</code>.</p>
</body>
</html>
EOF

# The release the site is of, for k1drived's check for a new version: its page exists once the
# release is published, which comes before the site is deployed.
printf '{"tag_name": "v%s", "html_url": "%s/releases/tag/v%s"}\n' "$version" "$repository" "$version" \
    >"$site/latest.json"

echo "Built the package repository for $url in $site, signed with $key:"
find "$site" -type f \( -name '*.rpm' -o -name '*.deb' \) -printf '%P\n' | sort
