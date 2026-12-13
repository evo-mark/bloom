#!/usr/bin/env sh
# Pack the AppImage's folder (an AppDir made by linuxdeploy, with Bloom's
# libraries and Java runtime) into bloom-<version>-<arch>-linux.tar.gz, laid
# out so that packaging/linux/install.sh installs it from the unpacked
# folder.
#
#   packaging/linux/build-tarball.sh <version> <AppDir>
#
# The tarball lands in target/dist/ (or $CARGO_TARGET_DIR/dist/).
set -eu

repo=$(cd "$(dirname "$0")/../.." && pwd)
cd "$repo"
target=${CARGO_TARGET_DIR:-$repo/target}

version=${1:?usage: build-tarball.sh <version> <AppDir>}
appdir=${2:?usage: build-tarball.sh <version> <AppDir>}
[ -x "$appdir/AppRun" ] || { echo "$appdir has no AppRun" >&2; exit 1; }
arch=$(uname -m)
name=bloom-$version-$arch-linux
stage=$target/dist/$name

rm -rf "$stage"
mkdir -p "$stage/packaging/linux"
cp -a "$appdir" "$stage/app"
install -m 644 logo.svg README.md LICENSE TRADEMARKS.md "$stage/"
install -m 755 packaging/linux/install.sh "$stage/packaging/linux/"
install -m 644 packaging/linux/uk.co.evomark.bloom.desktop \
    packaging/linux/uk.co.evomark.bloom.metainfo.xml "$stage/packaging/linux/"

tar -C "$target/dist" -czf "$target/dist/$name.tar.gz" "$name"
rm -rf "$stage"
echo "$target/dist/$name.tar.gz"
