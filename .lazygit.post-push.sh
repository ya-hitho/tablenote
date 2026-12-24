#!/usr/bin/env bash
# Mirrors main to GitHub after a push to the Gitea origin. GitHub Actions then builds and publishes
# the release for the pushed commit.
set -euo pipefail

branch=$(git symbolic-ref --short HEAD)
if [ "$branch" != main ]; then
  exit 0
fi

git push github main
