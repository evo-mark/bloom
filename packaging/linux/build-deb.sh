#!/usr/bin/env sh
# Build a .deb of Bloom with cargo-deb (cargo install cargo-deb).
#
#   packaging/linux/build-deb.sh            build Bloom, then package it
#   packaging/linux/build-deb.sh --no-build package an existing release build
#
# Any further arguments go to cargo deb, e.g. --deb-revision 1~debian13.
#
# The package lands in target/debian/. Its library dependencies come from the
# system it is built on, so build on the oldest release you want to support.
set -eu

repo=$(cd "$(dirname "$0")/../.." && pwd)
cd "$repo"
target=${CARGO_TARGET_DIR:-$repo/target}

if [ "${1:-}" = "--no-build" ]; then
    shift
else
    cargo build --release -p bloom
fi

# The logo in one colour, for Settings → Interface → "Monochrome tray icon"
# (same as install.sh).
sed 's/#0f9b8e/#2e3436/' logo.svg > "$target/release/uk.co.evomark.bloom-symbolic.svg"

# The Java 17 runtime for BD-J menus, shipped as /usr/lib/bloom/jre.
[ -f "$target/release/jre/release" ] || packaging/linux/fetch-jre.sh "$target/release/jre"

# libdvdcss for encrypted DVDs, shipped as /usr/lib/bloom/libdvdcss.so.2.
[ -f "$target/release/libdvdcss.so.2" ] || packaging/linux/build-dvdcss.sh "$target/release"

cargo deb -p bloom --no-build "$@"
