#!/usr/bin/env sh
# Install the packages needed to build Bloom on Debian, Ubuntu and their
# derivatives. Used by CI on the runners and in distro containers. (libaacs0,
# libbdplus0 and libdvdnav4 are for the AppImage and tarball, which ship them.)
set -eu

sudo=
[ "$(id -u)" -eq 0 ] || sudo=sudo

$sudo apt-get update
DEBIAN_FRONTEND=noninteractive $sudo apt-get install -y --no-install-recommends \
    build-essential pkg-config clang libclang-dev \
    ca-certificates curl git file bzip2 \
    libbluray-dev libbluray-bdj \
    libavcodec-dev libavformat-dev libavutil-dev libavfilter-dev libavdevice-dev \
    libswscale-dev libswresample-dev \
    libasound2-dev libpipewire-0.3-dev \
    libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libxcb1-dev \
    libfontconfig-dev libfreetype-dev libvulkan-dev \
    desktop-file-utils \
    libaacs0 libbdplus0 libdvdnav4
