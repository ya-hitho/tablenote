#!/bin/bash
# Builds the browser version into dist/web, a static folder to serve over HTTPS.
# Needs wasm-bindgen-cli at the version in Cargo.lock.
set -euo pipefail
cd "$(dirname "$0")/.."
# Rune's build script comes with the pinned source Cargo already fetched.
rune=$(cargo metadata --format-version 1 | jq -r '.packages[] | select(.name == "rune") | .manifest_path')
"$(dirname "$rune")/../../scripts/web-build.sh" tablenote --out dist/web
sed -i.bak 's|<title>Rune</title>|<title>tablenote</title>|' dist/web/index.html
rm dist/web/index.html.bak
