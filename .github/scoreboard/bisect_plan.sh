#!/usr/bin/env bash
# The shas a CPU bisection measures, oldest first, as a matrix: `matrix={"include":[{"n":0,"sha":"<40 hex>"},...]}`.
# Asked-for refs are taken as given; with none, every first-parent commit since v1.20.0 that touches the Rust build
# (a commit that changes nothing there describes its parent's binary).
# Usage (in a full-history checkout with tags): bisect_plan.sh "<space- or comma-separated refs>"
set -euo pipefail
asked=${1//,/ }
if [ -n "${asked// /}" ]; then
  # shellcheck disable=SC2086
  list=$(for ref in $asked; do git rev-parse --verify "$ref^{commit}"; done)
else
  list=$(git log --first-parent --reverse --format=%H v1.20.0..HEAD -- crates Cargo.toml Cargo.lock)
fi
[ -n "$list" ] || {
  echo "no sha to measure" >&2
  exit 1
}
echo "$list" | awk '!seen[$0]++' |
  jq -Rnc '[inputs | select(length > 0)] | to_entries | map({n: .key, sha: .value}) | "matrix=" + ({include: .} | tojson)' -r
