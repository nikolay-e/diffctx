#!/usr/bin/env bash
# One shard of a CPU bisection: build <sha>, count its callgrind instructions per cell against the 1.20.0 binary on
# this runner, write <dest> with the ratios (cpu_json.py). A sha that cannot be built or measured gets
# {"sha", "n", "subject", "error"} instead, so the table still forms; the exit status is 0 either way.
# Usage (in a checkout of the head, full history, tags): bisect_one.sh <n> <sha> <1.20.0-binary> <work-dir> <dest>
set -uo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
N=$1
SHA=$2
OLD=$3
WORK=$4
DEST=$5
mkdir -p "$WORK"
SUBJECT=$(git log -1 --format=%s "$SHA")

fail() {
  echo "::warning::$SHA: $1"
  jq -n --arg sha "$SHA" --argjson n "$N" --arg subject "$SUBJECT" --arg error "$1" \
    '{sha: $sha, n: $n, subject: $subject, error: $error}' >"$DEST"
  exit 0
}

git worktree add --detach "$WORK/src" "$SHA" >/dev/null || fail "checkout failed"
(cd "$WORK/src" && CARGO_TARGET_DIR="$WORK/target" cargo build --release --locked) \
  >"$WORK/build.log" 2>&1 || fail "build failed: $(grep -m1 -E '^error' "$WORK/build.log" || tail -1 "$WORK/build.log")"
# shellcheck source=/dev/null
. "$HERE/cells.sh"
git worktree add --detach "$WORK/fixture" "$FIXTURE_SHA" >/dev/null || fail "fixture checkout failed"
bash "$HERE/perf.sh" "$OLD" "$WORK/target/release/diffctx" "$WORK/fixture" "$WORK/perf" ||
  fail "measuring failed (perf.sh)"
python3 -I "$HERE/cpu_json.py" "$WORK/perf" "$SHA" "$WORK/cpu.json"
[ $? -le 2 ] || fail "cpu_json failed"
jq --argjson n "$N" --arg subject "$SUBJECT" '. + {n: $n, subject: $subject}' "$WORK/cpu.json" >"$DEST"
