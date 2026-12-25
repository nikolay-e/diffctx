#!/usr/bin/env bash
# The determinism cells (cells.sh), each answered once per RAYON_NUM_THREADS value with a warm cache (a first pass
# at one thread fills it and is not kept) by <bin>, the installed package's diffctx: determinism is a property of
# the answer a user gets. Then the symbol cell under callgrind at the same thread counts, run by <native-bin> (the
# release binary: valgrind follows no Python interpreter). determinism_json.py compares the answers and reads the
# instruction spread.
# A deadline the run cannot reach (`--timeout 86400`) keeps a loaded runner from turning a slow run into a partial
# answer that differs for that reason alone.
# Usage: determinism.sh <bin> <fixture> <out-dir> <native-bin>
set -uo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
# shellcheck source=/dev/null
. "$HERE/cells.sh"
BIN=$1
FIX=$2
OUT=$3
NATIVE=${4:?usage: determinism.sh <bin> <fixture> <out-dir> <native-bin>}
THREADS=(1 2 3 4 8)
mkdir -p "$OUT"
export DIFFCTX_CACHE_DIR="$OUT/cache" DIFFCTX_TOKEN_CACHE_DIR="$OUT/token-cache"
mapfile -t cells < <(bit_cells)
printf '%s\n' "${THREADS[@]}" >"$OUT/threads.txt"

answer() {
  local threads=$1 args=$2 dest=$3
  # shellcheck disable=SC2086
  RAYON_NUM_THREADS=$threads "$BIN" "$FIX" $args --timeout 86400 --format json --quiet >"$dest" 2>"$dest.err" ||
    echo "$?" >"$dest.rc"
}

for cell in "${cells[@]}"; do
  answer 1 "${cell#*|}" "$OUT/warm.json"
done
for t in "${THREADS[@]}"; do
  mkdir -p "$OUT/answers/$t"
  for cell in "${cells[@]}"; do
    answer "$t" "${cell#*|}" "$OUT/answers/$t/${cell%%|*}.json"
  done
  echo "threads $t: ${#cells[@]} cells answered"
done

# The symbol cell under callgrind, one run per CPU at a time.
mkdir -p "$OUT/cg"
run_cg() {
  RAYON_NUM_THREADS=$1 valgrind --tool=callgrind --callgrind-out-file="$OUT/cg/symbol-$1.cg" \
    "$NATIVE" "$FIX" --symbol build_diff_context --timeout 86400 --format json --quiet \
    >"$OUT/cg/symbol-$1.json" 2>"$OUT/cg/symbol-$1.log"
}
slots=$(nproc)
running=0
for t in "${THREADS[@]}"; do
  if [ "$running" -ge "$slots" ]; then
    wait -n
    running=$((running - 1))
  fi
  run_cg "$t" &
  running=$((running + 1))
done
while [ "$running" -gt 0 ]; do
  wait -n
  running=$((running - 1))
done
exit 0
