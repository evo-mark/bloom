#!/usr/bin/env sh
# Pack an existing release build into bloom-<version>-<arch>-linux.tar.gz,
# laid out so that packaging/linux/install.sh works from the unpacked folder.
#
#   packaging/linux/build-tarball.sh <version>
#
# The tarball lands in target/dist/ (or $CARGO_TARGET_DIR/dist/).
set -eu

repo=$(cd "$(dirname "$0")/../.." && pwd)
cd "$repo"
target=${CARGO_TARGET_DIR:-$repo/target}

version=${1:?usage: build-tarball.sh <version>}
arch=$(uname -m)
name=bloom-$version-$arch-linux
stage=$target/dist/$name

rm -rf "$stage"
mkdir -p "$stage/packaging/linux"
install -m 755 "$target/release/bloom" "$stage/bloom"
strip "$stage/bloom"
install -m 644 logo.svg README.md "$stage/"
install -m 755 packaging/linux/install.sh "$stage/packaging/linux/"
install -m 644 packaging/linux/bloom.desktop "$stage/packaging/linux/"

tar -C "$target/dist" -czf "$target/dist/$name.tar.gz" "$name"
rm -rf "$stage"
echo "$target/dist/$name.tar.gz"
