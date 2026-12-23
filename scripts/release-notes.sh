#!/bin/bash
# Prints the release notes for a tag: what changed in the app since the previous tag, taken from the
# commit subjects. Commits that only touch the website, README, or CI, and the version bumps, are left out.
#
#   scripts/release-notes.sh v0.1.2
set -euo pipefail

tag=$1
previous=$(git describe --tags --abbrev=0 --match 'v*' "$tag^" 2>/dev/null || true)
range=${previous:+$previous..}$tag

echo "## What's changed"
echo
git log --reverse --no-merges --format='- %s' "$range" -- src assets
if [ -n "$previous" ]; then
  echo
  echo "**Full changelog:** https://github.com/${GITHUB_REPOSITORY:-centira/tablenote}/compare/$previous...$tag"
fi
