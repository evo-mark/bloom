#!/usr/bin/env sh
# Install Bloom for the current user: the binary in ~/.local/bin, plus a
# desktop entry and icon so it appears in the app launcher.
#
#   packaging/linux/install.sh [path/to/bloom]    install
#   packaging/linux/install.sh --uninstall        remove again
#
# Without a path, target/release/bloom is used (build it first with
# `cargo build --release`), or ./bloom when run from an unpacked release
# tarball.
set -eu

repo=$(cd "$(dirname "$0")/../.." && pwd)
data=${XDG_DATA_HOME:-$HOME/.local/share}
bindir=$HOME/.local/bin
apps="$data/applications"
icons="$data/icons/hicolor/scalable/apps"

refresh() {
    command -v update-desktop-database >/dev/null && update-desktop-database -q "$apps" || true
    command -v gtk-update-icon-cache >/dev/null && gtk-update-icon-cache -q -t "$data/icons/hicolor" || true
}

if [ "${1:-}" = "--uninstall" ]; then
    rm -f "$bindir/bloom" "$apps/bloom.desktop" "$icons/bloom.svg" "$icons/bloom-symbolic.svg"
    refresh
    echo "Removed Bloom (settings, keys and history in ~/.config, ~/.local/share and ~/.local/state are kept)."
    exit 0
fi

if [ -n "${1:-}" ]; then
    src=$1
elif [ -x "$repo/target/release/bloom" ]; then
    src=$repo/target/release/bloom
else
    src=$repo/bloom
fi
if [ ! -x "$src" ]; then
    echo "No Bloom binary at $src; run 'cargo build --release' or pass its path." >&2
    exit 1
fi

mkdir -p "$bindir" "$apps" "$icons"
# Copy to a temporary name and rename, so a running Bloom isn't disturbed.
install -m 755 "$src" "$bindir/.bloom.new"
mv -f "$bindir/.bloom.new" "$bindir/bloom"
install -m 644 "$repo/logo.svg" "$icons/bloom.svg"
# The logo in one colour, for Settings → Interface → "Monochrome tray icon"
# (panels recolour symbolic icons to suit themselves).
sed 's/#0f9b8e/#2e3436/' "$repo/logo.svg" > "$icons/bloom-symbolic.svg"
chmod 644 "$icons/bloom-symbolic.svg"
sed "s|^Exec=bloom|Exec=\"$bindir/bloom\"|" "$repo/packaging/linux/bloom.desktop" > "$apps/bloom.desktop"
chmod 644 "$apps/bloom.desktop"
refresh

echo "Installed:"
echo "  $bindir/bloom"
echo "  $apps/bloom.desktop"
echo "  $icons/bloom.svg"
echo "  $icons/bloom-symbolic.svg"
