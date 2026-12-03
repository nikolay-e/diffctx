#!/usr/bin/env bash
# git processes each binary starts per cell (perf.sh's cells), counted from execve under strace: the shipped binary's
# whole-run count, which callgrind cannot see because git children are not traced there. The gate's own numbers come
# from the `git_processes` test; this is the same question asked of 1.20.0 and the head side by side.
# Usage: gitcount.sh <old-bin> <new-bin> <fixture> <out-dir>   Prints a table; never fails.
set -uo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
# shellcheck source=/dev/null
. "$HERE/cells.sh"
OLD=$1
NEW=$2
FIX=$3
OUT=$4
mkdir -p "$OUT"
count() {
  local bin=$1 tag=$2 name=$3 args=$4
  # shellcheck disable=SC2086
  DIFFCTX_TOKEN_CACHE_DIR="$OUT/cache-$tag" "$bin" "$FIX" $args --timeout 86400 --format json --quiet >/dev/null 2>&1
  # shellcheck disable=SC2086
  DIFFCTX_TOKEN_CACHE_DIR="$OUT/cache-$tag" strace -f -qq -e trace=execve -e signal=none -o "$OUT/$name-$tag.st" \
    "$bin" "$FIX" $args --timeout 86400 --format json --quiet >/dev/null 2>&1
  grep -cE 'execve\("[^"]*/git", .*= 0$' "$OUT/$name-$tag.st"
}
echo "| cell | 1.20.0 git processes | head git processes |"
echo "|---|---:|---:|"
for cell in "${CPU_CELLS[@]}"; do
  name=${cell%%|*}
  args=${cell#*|}
  echo "| $name | $(count "$OLD" old "$name" "$args") | $(count "$NEW" new "$name" "$args") |"
done
