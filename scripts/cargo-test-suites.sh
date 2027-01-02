#!/usr/bin/env bash
# Every Rust suite the tree holds, as CI and the pre-commit hook run them: the
# library's inline tests, each integration suite under tests/, then the YAML
# corpus on the release profile the wheel ships with. The suites are read off
# the directory: a list named in each caller left the 1.20.0 gates (unknowns,
# lane_*) running in no job, after the same list had already hidden the
# binary-level suites until 2026-10-11. The two corpus suites (yaml_cases and
# class_completeness_corpus, which runs the class-completeness properties over
# every case) are the exception: they run on the release profile.
# A failing run does not stop the ones after it; the script still exits
# non-zero.
# DIFFCTX_YAML_CASES_LIMIT, when set, samples the corpus.
# An argument runs a part, for a runner that cannot hold them all inside its
# time limit: `corpus` is the two corpus suites alone, `rest` everything else,
# and `corpus:K/N` or `rest:K/N` the K-th of N shards of either. `platform` is
# the suites whose subject is the operating system (snapshots, child reaping,
# git faults, the hook), the ones a macOS runner must run for the others to
# mean the same there. No argument runs it all.
# The shards balance expected seconds, not binary counts: `weights` below,
# heaviest first onto the lightest shard (ties by name), so every caller gets
# the same split for the same N. A suite missing from the table weighs
# `default_weight` and still runs; re-measure the table when a suite grows.
# Every run of the suites appends where its time went to DIFFCTX_PROFILE (a
# temporary file unless set; empty turns it off), summarized when they end.
set -euo pipefail
# The pre-commit hook runs this inside git's environment, and from a linked worktree a suite's
# `git init` that inherited it rewrites the shared .git/config (fj#199). scripts/git-env-gate.sh
# runs the suites without this line to show a spawn that scrubs nothing itself.
# shellcheck source=scripts/repo-locating-env.sh
source "$(dirname "$0")/repo-locating-env.sh"
unset "${REPO_LOCATING_ENV[@]}"
cd "$(dirname "$0")/../crates/diffctx-native"

part=${1:-all}
run_corpus=1
run_rest=1
platform=0
shard=1
shards=1
case "$part" in
all) ;;
platform)
  run_corpus=0
  platform=1
  ;;
corpus | corpus:[1-9]*/[1-9]*) run_rest=0 ;;
rest | rest:[1-9]*/[1-9]*) run_corpus=0 ;;
*)
  echo "usage: $0 [all|corpus|rest|platform|corpus:K/N|rest:K/N]" >&2
  exit 2
  ;;
esac
if [[ "$part" = *:* ]]; then
  shard=${part#*:}
  shards=${shard#*/}
  shard=${shard%/*}
  ((shard <= shards)) || {
    echo "shard $shard of $shards" >&2
    exit 2
  }
fi

if [[ -z "${DIFFCTX_PROFILE+set}" ]]; then
  DIFFCTX_PROFILE=$(mktemp "${TMPDIR:-/tmp}/diffctx-profile-XXXXXX")
  owned_profile=$DIFFCTX_PROFILE
  export DIFFCTX_PROFILE
fi
# shellcheck disable=SC2329  # run by the EXIT trap
report() {
  local python
  python=$(command -v python3 || command -v python || true)
  if [[ -n "${DIFFCTX_PROFILE:-}" ]] && [[ -n "$python" ]]; then
    "$python" ../../tests/framework/profile_report.py "$DIFFCTX_PROFILE" || true
  fi
  [[ -z "${owned_profile:-}" ]] || rm -f "$owned_profile"
}
trap report EXIT

# Seconds per suite, one column per OS (linux, macos, windows), from the runs of
# 2026-11-24, Windows re-measured on 2026-12-15 and Linux on 2027-01-01 (a suite new
# that day carries its Linux seconds in every column; `lib` is the library's inline tests; the class corpus is also split
# by case, DIFFCTX_CLASS_SHARD). Suites under five seconds on every OS are not
# listed: they weigh `default_weight`. The shards balance the seconds of the OS
# that runs them: a suite is slow on one OS and cheap on another (loss_sweep,
# unknowns on Windows, git_faults on macOS), and one table for all three left a
# macOS shard at twice the length of its sibling.
default_weight=3
case "${RUNNER_OS:-$(uname -s)}" in
macOS | Darwin) column=3 ;;
Windows | MINGW* | MSYS* | CYGWIN*) column=4 ;;
*) column=2 ;;
esac
weights="
impact 1229 1527 1676
class_completeness_corpus 1222 2064 5968
deadline_answer 585 48 710
drop_sweep 457 700 709
loss_sweep 455 525 635
unknowns 433 454 530
metamorphic 369 436 581
yaml_cases 266 957 1304
class_completeness 263 319 425
git_faults 230 481 0
grep_waves 158 158 158
hook_property 141 171 0
lane_f 128 97 122
hook 104 184 121
occurrence_classes 90 170 153
budget_contract 51 82 89
impact_redaction 51 51 51
definition_account 44 30 60
gap_reasons 35 4 28
definition_cap 34 34 34
native_cli 32 30 36
facts_cache 21 19 215
resolve_python 21 52 86
fragment_invariants 20 13 24
lane_ts 17 17 15
claim_isolation 14 14 14
occurrence_debug 13 5 14
untraced_setup 12 60 60
lane_py 12 15 12
bindings 11 24 30
lane_e1 11 14 12
test_claim 11 9 12
kotlin 10 12 14
staged 10 12 14
resolve_typescript 9 19 65
absence_bound 7 6 7
lane_rs 6 10 9
tests_same_file 6 13 13
untracked_budget 6 23 59
orphan_children 6 340 0
edge_precision 5 5 11
data_file_added 4 6 6
lane_sh 4 6 6
lane_swift 4 5 7
resolve_java 4 11 25
resolve_rust 4 7 22
module_graph 4 4 3
resolve_kotlin 4 10 23
lib 3 9 3
occurrence_outcome 2 6 16
git_processes 2 3 4
resolve_go 2 6 16
resolve_php 2 5 10
resolve_c 2 3 8
resolve_cpp 1 3 5
resolve_terraform 1 2 5
facts_changes 1 5 5
block_scalar 1 1 5
"

# The names on stdin that fall to shard $1 of $2, one per line.
shard_of() {
  {
    echo "$weights"
    cat
  } | awk -v fallback="$default_weight" -v column="$column" '
    NF == 4 { seconds[$1] = $column; next }
    NF == 1 { print (($1 in seconds) ? seconds[$1] : fallback), $1 }' |
    LC_ALL=C sort -k1,1nr -k2,2 |
    awk -v shard="$1" -v shards="$2" '
      BEGIN { for (i = 1; i <= shards; i++) load[i] = 0 }
      {
        lightest = 1
        for (i = 2; i <= shards; i++) if (load[i] < load[lightest]) lightest = i
        load[lightest] += $1
        if (lightest == shard) print $2
      }'
}

corpus=(class_completeness_corpus yaml_cases)

status=0
run() { "$@" || status=1; }

if ((run_rest)); then
  # --features python, or analytics/, graph_export/ and project_graph/ are not
  # compiled at all: they are cfg-gated on it and ship inside the wheel.
  names=$(
    {
      ((platform)) || echo lib
      for file in tests/*.rs; do basename "$file" .rs; done | grep -vxF -e "${corpus[0]}" -e "${corpus[1]}" |
        { if ((platform)); then grep -E '^(snapshot_|hook|orphan_children(_windows)?$|reaping$|git_faults$)'; else cat; fi; }
    } | shard_of "$shard" "$shards"
  )
  suites=()
  for name in $names; do
    if [[ "$name" = lib ]]; then
      run cargo test --locked --lib --features python
      for crate in \
        diffctx-base \
        diffctx-config \
        diffctx-snapshot \
        diffctx-facts \
        diffctx-resolve \
        diffctx-occurrence \
        diffctx-graph \
        diffctx-select \
        diffctx-answer; do
        run cargo test --locked --package "$crate"
      done
    else
      suites+=(--test "$name")
    fi
  done
  # One failing suite must not hide the others.
  if ((${#suites[@]})); then
    run cargo test --locked --no-fail-fast "${suites[@]}"
  fi
fi

if ((run_corpus)); then
  # What only a release build does: the clamp of an inverted span (fj#422).
  ((shard != 1)) || run cargo test --release --locked --package diffctx-base
  suites=()
  for name in $(printf '%s\n' "${corpus[@]}" | shard_of "$shard" "$shards"); do
    suites+=(--test "$name")
  done
  if ((${#suites[@]})); then
    run cargo test --release --locked --no-fail-fast "${suites[@]}"
  fi
fi
exit "$status"
