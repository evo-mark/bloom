#!/usr/bin/env sh
# Build libdvdcss (VideoLAN, GPL-2.0-or-later) from source into a folder,
# for encrypted (CSS) DVDs. Bloom's packages ship it as
# lib/bloom/libdvdcss.so.2 beside bin/bloom, where Bloom looks for it:
# most distributions don't package it. An installed system copy is used
# instead when there is one.
#
#   packaging/linux/build-dvdcss.sh <folder>
#
# The source is checked against the SHA-256 below (VideoLAN publishes it
# beside the download). Needs a C compiler and make.
set -eu

version=1.4.3
sha256=233cc92f5dc01c5d3a96f5b3582be7d5cee5a35a52d3a08158745d3d86070079

dest=${1:?usage: build-dvdcss.sh <folder>}
# Absolute, as the build happens elsewhere.
mkdir -p "$dest"
dest=$(cd "$dest" && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

curl -fsSL -o "$tmp/src.tar.bz2" \
    "https://download.videolan.org/pub/videolan/libdvdcss/$version/libdvdcss-$version.tar.bz2"
echo "$sha256  $tmp/src.tar.bz2" | sha256sum -c - >/dev/null
tar -xjf "$tmp/src.tar.bz2" -C "$tmp"

cd "$tmp/libdvdcss-$version"
./configure --disable-doc --disable-static --prefix="$tmp/out" >/dev/null
make -j"$(nproc)" >/dev/null
make install >/dev/null

mkdir -p "$dest"
# The library itself, by its soname (what libdvdread asks for).
cp -L "$tmp/out/lib/libdvdcss.so.2" "$dest/libdvdcss.so.2"
cp COPYING "$dest/libdvdcss.COPYING"
echo "$dest/libdvdcss.so.2: libdvdcss $version"
