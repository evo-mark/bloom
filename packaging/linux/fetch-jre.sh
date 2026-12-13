#!/usr/bin/env sh
# Download Eclipse Temurin's Java 17 runtime for this machine's architecture
# into a folder, for BD-J (Java) disc menus. Bloom's packages ship it as
# lib/bloom/jre beside bin/bloom, where Bloom looks for it: libbluray 1.3
# can't run some menus on Java 21 or newer, and not every distribution
# still packages Java 17.
#
#   packaging/linux/fetch-jre.sh <folder>
#
# The download is checked against the SHA-256 that Adoptium publishes.
set -eu

dest=${1:?usage: fetch-jre.sh <folder>}
case $(uname -m) in
    x86_64) arch=x64 ;;
    aarch64) arch=aarch64 ;;
    *) echo "No Temurin runtime for $(uname -m)" >&2; exit 1 ;;
esac

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

curl -fsSL -o "$tmp/latest.json" \
    "https://api.adoptium.net/v3/assets/latest/17/hotspot?architecture=$arch&image_type=jre&os=linux&vendor=eclipse"
# The package's download link and checksum (the only ones in the answer).
link=$(grep -o '"link": *"[^"]*\.tar\.gz"' "$tmp/latest.json" | head -n1 | sed 's/.*"\(http[^"]*\)"/\1/')
sum=$(grep -o '"checksum": *"[0-9a-f]\{64\}"' "$tmp/latest.json" | head -n1 | sed 's/.*"\([0-9a-f]*\)"/\1/')
if [ -z "$link" ] || [ -z "$sum" ]; then
    echo "Couldn't find the runtime's download in Adoptium's answer" >&2
    exit 1
fi

curl -fsSL -o "$tmp/jre.tar.gz" "$link"
echo "$sum  $tmp/jre.tar.gz" | sha256sum -c - >/dev/null

rm -rf "$dest"
mkdir -p "$dest"
tar -xzf "$tmp/jre.tar.gz" -C "$dest" --strip-components=1
echo "$dest: $(grep '^JAVA_VERSION=' "$dest/release")"
