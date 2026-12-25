#!/usr/bin/env bash
# The sha a reading is recorded under. The checked-out head is it, unless the head commit touches only `.github/`
# (this workflow's own files, a CI tweak): then the product tree is the parent's and the reading is the parent's.
# `MEASURED_SHA` names one explicitly; its tree outside `.github/` must be the head's.
# Usage (in a checkout of the head, full history): measured-sha.sh   Prints `head=<sha>` and `sha=<sha>`.
set -euo pipefail
head=$(git rev-parse HEAD)
sha=$head
if [ -n "${MEASURED_SHA:-}" ]; then
  sha=$(git rev-parse --verify "$MEASURED_SHA^{commit}")
  git diff --quiet "$sha" "$head" -- . ':(exclude).github' || {
    echo "$sha and $head differ outside .github/: that reading would not describe the head" >&2
    exit 1
  }
elif [ "$(git rev-list --parents -n1 "$head" | wc -w)" -eq 2 ]; then
  outside=$(git diff --name-only "$head^" "$head" -- . ':(exclude).github')
  if [ -z "$outside" ]; then sha=$(git rev-parse "$head^"); fi
fi
echo "head=$head"
echo "sha=$sha"
