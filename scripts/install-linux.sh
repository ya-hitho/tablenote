#!/bin/bash
# Builds tablenote and installs it for the current user under ~/.local.
set -euo pipefail
cd "$(dirname "$0")/.."

scripts/linux-app.sh

prefix="${PREFIX:-$HOME/.local}"
data="${XDG_DATA_HOME:-$prefix/share}"
bin="$prefix/bin/tablenote"

install -Dm755 dist/linux/bin/tablenote "$bin"
install -Dm644 dist/linux/share/icons/hicolor/256x256/apps/tablenote.png \
  "$data/icons/hicolor/256x256/apps/tablenote.png"
mkdir -p "$data/applications"
sed "s|^Exec=tablenote$|Exec=$bin|" dist/linux/share/applications/tablenote.desktop \
  > "$data/applications/tablenote.desktop"

if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database -q "$data/applications" || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -q -t -f "$data/icons/hicolor" || true
fi

echo "Installed $bin"
echo "Installed $data/applications/tablenote.desktop"
