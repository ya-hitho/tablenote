#!/bin/bash
# Prints the release notes for a tag: what changed in the app since the previous tag, taken from the
# commit subjects. Commits that only touch the website, README, or CI, and the version bumps, are left out.
#
#   scripts/release-notes.sh v0.1.2 [target-commit]
#
# The target commit defaults to the tag itself, for releases built from an existing tag.
set -euo pipefail

tag=$1
target=${2:-$1}
previous=$(git describe --tags --abbrev=0 --match 'v*' "$target^" 2>/dev/null || true)
range=${previous:+$previous..}$target

echo "## What's changed"
echo
git log --reverse --no-merges --format='- %s' "$range" -- src assets
if [ -n "$previous" ]; then
  echo
  echo "**Full changelog:** https://github.com/${GITHUB_REPOSITORY:-centira/tablenote}/compare/$previous...$tag"
fi
