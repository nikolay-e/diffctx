#!/usr/bin/env bash
# Where a CPU step went: the bisect cells of <sha-b> counted against a build of <sha-a> (bisect_one.sh, with <sha-a>
# standing in for 1.20.0), then each profiled cell's callgrind output annotated per sha and diffed by function
# (bisect_table.py profile). The builds keep their symbols (`strip = true` would leave callgrind nothing to name);
# that moves no instruction.
# Usage (in a checkout of the head, full history, tags): profile.sh <sha-a> <sha-b> <work-dir> <out-dir>
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
A=$(git rev-parse --verify "$1^{commit}")
B=$(git rev-parse --verify "$2^{commit}")
WORK=$3
OUT=$4
mkdir -p "$WORK" "$OUT"
export CARGO_PROFILE_RELEASE_STRIP=none
git worktree add --detach "$WORK/a" "$A" >/dev/null
(cd "$WORK/a" && CARGO_TARGET_DIR="$WORK/target-a" cargo build --release --locked)
bash "$HERE/bisect_one.sh" 0 "$B" "$WORK/target-a/release/diffctx" "$WORK/b" "$OUT/b.json"
jq -e 'has("error") | not' "$OUT/b.json" >/dev/null || {
  echo "profiling $B failed: $(jq -r .error "$OUT/b.json")" >&2
  exit 1
}
for cell in locate-ppr-narrow impact-narrow; do
  for tag in old new; do
    callgrind_annotate --inclusive=yes "$WORK/b/perf/$cell-$tag.cg" >"$OUT/$cell-$tag.txt"
  done
  python3 -I "$HERE/bisect_table.py" profile "$cell" "$A" "$B" "$OUT/$cell-old.txt" "$OUT/$cell-new.txt" | tee "$OUT/$cell.md"
done
