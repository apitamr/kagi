#!/bin/sh
# The Debian/Ubuntu packages a Linux build needs: GPUI's Wayland and X11
# windows, fonts and Vulkan, OpenSSL for PostgreSQL's TLS, and the .desktop
# entry's checker appimagetool runs. Used by the container `make
# linux-check` runs in and by CI.
set -eu
apt-get update
apt-get install -y --no-install-recommends \
    pkg-config clang cmake make libssl-dev libzstd-dev \
    libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libx11-xcb-dev libxcb1-dev \
    libfontconfig-dev libfreetype-dev libvulkan-dev \
    desktop-file-utils
