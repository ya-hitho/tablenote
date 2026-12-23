#!/bin/bash
# Builds the Linux release into dist/linux, a folder that can be installed or packaged.
set -euo pipefail
cd "$(dirname "$0")/.."

cargo build --release --locked
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)

out=dist/linux
rm -rf "$out"
mkdir -p "$out/bin" "$out/share/applications" "$out/share/icons/hicolor/256x256/apps"
install -m755 target/release/tablenote "$out/bin/tablenote"
install -m644 assets/icon-256.png "$out/share/icons/hicolor/256x256/apps/tablenote.png"

cat > "$out/share/applications/tablenote.desktop" <<'DESKTOP'
[Desktop Entry]
Type=Application
Name=tablenote
Comment=Minimal spreadsheet
Exec=tablenote
Icon=tablenote
Terminal=false
Categories=Office;Spreadsheet;
StartupNotify=true
StartupWMClass=tablenote
DESKTOP

printf '%s\n' "$version" > "$out/VERSION"
echo "Built dist/linux/tablenote $version"
