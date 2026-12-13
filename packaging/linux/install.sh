#!/usr/bin/env sh
# Install Bloom for the current user: the program in ~/.local/bin, plus a
# desktop entry and icon so it appears in the app launcher.
#
#   packaging/linux/install.sh [path/to/bloom]    install
#   packaging/linux/install.sh --uninstall        remove again
#
# Without a path, target/release/bloom is used (build it first with
# `cargo build --release`). From an unpacked release tarball, its app folder
# (Bloom with its libraries and Java runtime) is installed in
# ~/.local/lib/uk.co.evomark.bloom, with a launcher in ~/.local/bin.
set -eu

repo=$(cd "$(dirname "$0")/../.." && pwd)
data=${XDG_DATA_HOME:-$HOME/.local/share}
bindir=$HOME/.local/bin
apps="$data/applications"
icons="$data/icons/hicolor/scalable/apps"
metainfo="$data/metainfo"
id=uk.co.evomark.bloom
# A release tarball's app folder, once installed.
libdir=$HOME/.local/lib/$id
# A plain build's shipped libraries (libdvdcss): lib/bloom beside bin/bloom,
# where Bloom looks for them.
shipped=$HOME/.local/lib/bloom

# Before Bloom had an application ID, these were named "bloom".
remove_old_names() {
    rm -f "$apps/bloom.desktop" "$icons/bloom.svg" "$icons/bloom-symbolic.svg"
}

refresh() {
    command -v update-desktop-database >/dev/null && update-desktop-database -q "$apps" || true
    command -v gtk-update-icon-cache >/dev/null && gtk-update-icon-cache -q -t "$data/icons/hicolor" || true
}

if [ "${1:-}" = "--uninstall" ]; then
    rm -rf "$libdir" "$shipped"
    rm -f "$bindir/bloom" "$apps/$id.desktop" "$icons/$id.svg" "$icons/$id-symbolic.svg" \
        "$metainfo/$id.metainfo.xml"
    remove_old_names
    refresh
    echo "Removed Bloom (settings, keys and history in ~/.config, ~/.local/share and ~/.local/state are kept)."
    exit 0
fi

bundle=
if [ -n "${1:-}" ]; then
    src=$1
elif [ -x "$repo/target/release/bloom" ]; then
    src=$repo/target/release/bloom
elif [ -x "$repo/app/AppRun" ]; then
    bundle=$repo/app
else
    src=$repo/target/release/bloom
fi
if [ -z "$bundle" ] && [ ! -x "$src" ]; then
    echo "No Bloom binary at $src; run 'cargo build --release' or pass its path." >&2
    exit 1
fi

mkdir -p "$bindir" "$apps" "$icons" "$metainfo"
remove_old_names
# Copy to temporary names and rename, so a running Bloom isn't disturbed.
if [ -n "$bundle" ]; then
    rm -rf "$libdir.new"
    mkdir -p "$(dirname "$libdir")"
    cp -a "$bundle" "$libdir.new"
    rm -rf "$libdir"
    mv "$libdir.new" "$libdir"
    printf '#!/bin/sh\nAPPDIR="%s"\nexport APPDIR\nexec "$APPDIR/AppRun" "$@"\n' "$libdir" > "$bindir/.bloom.new"
    chmod 755 "$bindir/.bloom.new"
else
    # A plain build uses the system's libraries: drop an installed tarball's.
    rm -rf "$libdir"
    install -m 755 "$src" "$bindir/.bloom.new"
    # libdvdcss for encrypted DVDs, if it's been built beside the binary
    # (packaging/linux/build-dvdcss.sh).
    css=$(dirname "$src")/libdvdcss.so.2
    if [ -f "$css" ]; then
        mkdir -p "$shipped"
        install -m 644 "$css" "$shipped/libdvdcss.so.2"
    fi
fi
mv -f "$bindir/.bloom.new" "$bindir/bloom"
install -m 644 "$repo/logo.svg" "$icons/$id.svg"
# The logo in one colour, for Settings → Interface → "Monochrome tray icon"
# (panels recolour symbolic icons to suit themselves).
sed 's/#0f9b8e/#2e3436/' "$repo/logo.svg" > "$icons/$id-symbolic.svg"
chmod 644 "$icons/$id-symbolic.svg"
sed "s|^Exec=bloom|Exec=\"$bindir/bloom\"|" "$repo/packaging/linux/$id.desktop" > "$apps/$id.desktop"
chmod 644 "$apps/$id.desktop"
install -m 644 "$repo/packaging/linux/$id.metainfo.xml" "$metainfo/"
refresh

echo "Installed:"
[ -z "$bundle" ] || echo "  $libdir"
if [ -z "$bundle" ] && [ -f "$shipped/libdvdcss.so.2" ]; then
    echo "  $shipped/libdvdcss.so.2"
fi
echo "  $bindir/bloom"
echo "  $apps/$id.desktop"
echo "  $icons/$id.svg"
echo "  $icons/$id-symbolic.svg"
echo "  $metainfo/$id.metainfo.xml"
