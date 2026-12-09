#!/usr/bin/env bash
# Callgrind instructions per cell, 1.20.0 against the head: one run each is exact, where wall time on a shared runner
# is not. diffctx only (git children are not traced), RAYON_NUM_THREADS=1, token cache warmed first.
# Callgrind slows a run some fiftyfold, past the default 300 s deadline: a deadline partial would count the
# instructions of a different, shorter run, so each run gets a deadline it cannot reach.
# The old binary runs twice ("control"): a cell whose two runs differ by more than 1% makes the reading invalid
# (cpu_json.py), since the same binary once did a quarter more work on the symbol cell.
# Usage: perf.sh <old-bin> <new-bin> <repo> <out-dir>   Writes <out-dir>/<cell>-{old,control,new}.cg.
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
# shellcheck source=/dev/null
. "$HERE/cells.sh"
OLD=$1
NEW=$2
FIX=$3
OUT=$4
mkdir -p "$OUT"
one() {
  local name=$1 bin=$2 tag=$3 args=$4 fix=$5
  # shellcheck disable=SC2086
  DIFFCTX_TOKEN_CACHE_DIR="$OUT/cache-$tag" RAYON_NUM_THREADS=1 "$bin" "$fix" $args --format json --quiet >/dev/null
  # shellcheck disable=SC2086
  DIFFCTX_TOKEN_CACHE_DIR="$OUT/cache-$tag" RAYON_NUM_THREADS=1 valgrind --tool=callgrind \
    --callgrind-out-file="$OUT/$name-$tag.cg" "$bin" "$fix" $args --timeout 86400 --format json --quiet \
    >/dev/null 2>"$OUT/$name-$tag.log"
}
# At most one run per CPU: oversubscribed runs wait on their git children for longer, and the waiting is counted
# (12 runs on 4 CPUs moved one binary against itself by 1.5%; 4 on 4 by 0.004%).
slots=$(nproc)
# Each cell reads a checkout of its own analysed revision, made here before any run starts: a rule file only the
# working tree carries would give the two binaries different candidate universes.
for cell in "${CPU_CELLS[@]}"; do
  cell_fixture "$FIX" "$OUT" "${cell#*|}" >/dev/null || {
    echo "cell ${cell%%|*}: the fixture is not one universe" >&2
    exit 1
  }
done
failed=0
running=0
for cell in "${CPU_CELLS[@]}"; do
  name=${cell%%|*}
  args=${cell#*|}
  fix=$(cell_fixture "$FIX" "$OUT" "$args")
  for run in "old $OLD" "control $OLD" "new $NEW"; do
    if [ "$running" -ge "$slots" ]; then
      wait -n || failed=1
      running=$((running - 1))
    fi
    one "$name" "${run#* }" "${run%% *}" "$args" "$fix" &
    running=$((running + 1))
  done
done
while [ "$running" -gt 0 ]; do
  wait -n || failed=1
  running=$((running - 1))
done
if [ "$failed" = 1 ]; then
  for l in "$OUT"/*.log; do
    echo "--- $l"
    tail -5 "$l"
  done
  echo "a cell failed: no instruction count" >&2
  exit 1
fi
