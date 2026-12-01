#!/usr/bin/env bash
# The class-test gate. A pull request that carries a `fix` commit touching
# engine source (crates/*/src, src) must carry the test that would have caught
# the fix's class: an added or changed case under tests/cases/{diff,impact,symbol},
# a case whose row it takes off known_below_threshold.txt or known_false_hedges.txt,
# the metamorphic, fault, hook-property, gap-reasons or absence-bound suite, a row it takes off
# identity_without_account.txt (witnessed by identity_corpus, run with --ignored), or a
# pytest node the PR body names after `Class test:` (a Python fix: src/diffctx).
# That test must FAIL on the
# pull request's base and PASS on its head, or any unrelated test change would
# satisfy the gate. At least one of them must be red on the base; the others
# may be green there (a guard that keeps a right answer, a moved expectation),
# and all must pass on the head. The escape is a reviewed line in the PR body:
#   Class test: none — truth|leak|delivery gh#N
# A pytest witness is named, and only named, in the same field:
#   Class test: tests/test_x.py::test_y [tests/test_z.py::test_w ...]
#
# Both sides run with the baselines ignored (DIFFCTX_YAML_IGNORE_BASELINE), except
# a changed case the head lists in known_below_threshold.txt or
# known_false_hedges.txt: the head judges it with its lists honoured, and it never
# counts as the red-on-base witness. An expectation lands before the engine change
# that meets it (D2) and stays listed until that change lands; the corpus gate
# holds the list in both directions, so a listed case that starts passing is red.
#
# Where each kind of test runs:
#   impact and symbol cases  the head's harness against a diffctx binary built
#                            from the base (DIFFCTX_BIN): the engine is a process
#   selection (diff) cases   in-process, so the base's own harness with only the
#                            pull request's case files laid over it
#   suites                   the base with the pull request's tests laid over it
#   identity rows            the base with the head's identity_without_account.txt laid
#                            over it: a case the fix gives an account is unlisted there
#                            and has none on the base, so identity_corpus fails
#   pytest nodes             the base's Python with the pull request's tests/ laid over
#                            it and the head's built extension copied in (a Python fix
#                            does not move the native layer); red is a failed node, a
#                            collection or setup error or a missing node is a gate error
# A test is red on the base only when its own assertion fails: a compile error,
# a crash, a missing binary or a harness setup error is an error of the gate
# (exit 2), never red. A case's assertion opens its failure with the line the
# harness defines as ASSERTION_FAILED (tests/common/oracle/mod.rs); a suite's is
# a failed test result, a pytest node's is its FAILED line.
#
# Needs BASE_SHA and HEAD_SHA (history of both), PR_BODY, cargo, and a checkout
# of HEAD_SHA as the working directory. BASE_TARGET_DIR is the cargo target
# directory of the base build; CI caches it by BASE_SHA. A pytest witness runs with
# CLASS_TEST_PYTHON (a python with the head installed and the dev extras) or, when unset,
# with the environment `uv sync` builds in the checkout.
set -euo pipefail
: "${BASE_SHA:?}" "${HEAD_SHA:?}"
PR_BODY=${PR_BODY:-}

crate=crates/diffctx-native
engine='^(crates/[^/]+/src/|src/)'
suites='^crates/[^/]+/tests/(metamorphic|git_faults|hook_property|gap_reasons|identity_corpus|absence_bound)\.rs$'
pytest_node='tests/[A-Za-z0-9_./-]+\.py::[^[:space:],;]+'
cases='^tests/cases/(diff|impact|symbol)/.+\.ya?ml$'
suite_overlay='^(crates/[^/]+/tests/|tests/cases/)|^crates/[^/]+/Cargo\.toml$|^Cargo\.lock$'
selection_cases='^tests/cases/diff/'
assertion='diffctx-case: assertion failed'
suite_assertion='test result: FAILED'
exemption='^[[:space:]]*Class test:[[:space:]]*none[[:space:]]*(—|–|--|-)[[:space:]]*(truth|leak|delivery)[[:space:]]+(gh|fj)#[0-9]+'

fix_touches_engine() {
  local sha files
  for sha in $(git rev-list --no-merges "${BASE_SHA}..${HEAD_SHA}"); do
    [[ "$(git log -1 --format=%s "$sha")" =~ ^fix(\([^\)]*\))?!?: ]] || continue
    files=$(git diff-tree --no-commit-id --name-only -r "$sha")
    if grep -Eq "$engine" <<<"$files"; then return 0; fi
  done
  return 1
}

if ! fix_touches_engine; then
  echo "class-test: no fix commit touches engine source; nothing to gate."
  exit 0
fi

if grep -Eq "$exemption" <<<"$PR_BODY"; then
  echo "class-test: the PR body carries a reviewed 'Class test: none' line; the orchestrator reads it."
  exit 0
fi

changes=$(git diff --name-status --no-renames "${BASE_SHA}...${HEAD_SHA}")
class_cases=$(awk -F'\t' '$1 != "D" {print $2}' <<<"$changes" | grep -E "$cases" || true)
class_suites=$(awk -F'\t' '$1 != "D" {print $2}' <<<"$changes" | grep -E "$suites" || true)
# A case the range takes off a list keeps its file, yet it is the fix's witness:
# wrong or falsely hedged on the base, right on the head.
list_rows() { # rev: the case names its two lists hold
  local list
  for list in known_below_threshold.txt known_false_hedges.txt; do
    git show "${1}:${crate}/tests/${list}" 2>/dev/null || true
  done | sed -e 's/#.*//' -e 's/^[[:space:]]*//' -e 's/[[:space:]]*$//' | { grep -v '^$' || true; } | sort -u
}
for row in $(comm -23 <(list_rows "$BASE_SHA") <(list_rows "$HEAD_SHA")); do
  for path in "tests/cases/${row}.yaml" "tests/cases/${row}.yml" "tests/cases/diff/${row}.yaml" "tests/cases/diff/${row}.yml"; do
    if git cat-file -e "${HEAD_SHA}:${path}" 2>/dev/null; then
      class_cases+=$'\n'"$path"
      break
    fi
  done
done
class_cases=$(sed '/^$/d' <<<"$class_cases" | sort -u)
# A row the range takes off identity_without_account.txt means its case gained an
# account: identity_corpus is the suite that fails on the base without the row.
identity_rows() { # rev: the cases the identity list holds
  { git show "${1}:${crate}/tests/identity_without_account.txt" 2>/dev/null || true; } |
    sed -e 's/#.*//' | awk 'NF {print $1}' | sort -u
}
for row in $(comm -23 <(identity_rows "$BASE_SHA") <(identity_rows "$HEAD_SHA")); do
  for path in "tests/cases/${row}.yaml" "tests/cases/${row}.yml"; do
    if git cat-file -e "${HEAD_SHA}:${path}" 2>/dev/null; then
      class_suites+=$'\n'"${crate}/tests/identity_corpus.rs"
      break
    fi
  done
done
class_suites=$(sed '/^$/d' <<<"$class_suites" | sort -u)
pytest_nodes=$(grep -E '^[[:space:]]*Class test:' <<<"$PR_BODY" | grep -oE "$pytest_node" | sort -u || true)
for node in $pytest_nodes; do
  if ! git cat-file -e "${HEAD_SHA}:${node%%::*}" 2>/dev/null; then
    echo "::error::${node}: the PR body names a test file the head does not have"
    exit 1
  fi
done
if [[ -z "$class_cases$class_suites$pytest_nodes" ]]; then
  echo "::error::a fix commit touches engine source and no class test was added or changed" \
    "(tests/cases/{diff,impact,symbol}/, a row taken off known_below_threshold.txt, known_false_hedges.txt" \
    "or identity_without_account.txt, metamorphic.rs, git_faults.rs, hook_property.rs, gap_reasons.rs, absence_bound.rs," \
    "or a pytest node named after 'Class test:' in the PR body)." \
    "Add one, or write 'Class test: none — truth|leak|delivery gh#N' in the PR body."
  exit 1
fi

work=${CLASS_TEST_WORK:-$(mktemp -d)}
mkdir -p "$work"
work=$(cd "$work" && pwd)
base_target=${BASE_TARGET_DIR:-${work}/base-target}
base_bin="${base_target}/release/diffctx"

trees=()
add_tree() { # name pattern: the base, with the pull request's files matching pattern laid over it
  local dir="${work}/$1" status path
  git worktree add --quiet --detach "$dir" "$BASE_SHA"
  trees+=("$dir")
  while IFS=$'\t' read -r status path; do
    [[ "$path" =~ $2 ]] || continue
    if [[ "$status" == D ]]; then
      rm -f "${dir}/${path}"
    else
      mkdir -p "$(dirname "${dir}/${path}")"
      git show "${HEAD_SHA}:${path}" >"${dir}/${path}"
    fi
  done <<<"$changes"
}
cleanup() {
  local dir
  for dir in ${trees[@]+"${trees[@]}"}; do git worktree remove --force "$dir" >/dev/null 2>&1 || true; done
}
trap cleanup EXIT

export DIFFCTX_YAML_IGNORE_BASELINE=1
# The tree's own cargo target stays the head's; the base keeps one of its own.
head_cargo() { (cd "$crate" && cargo test --release --locked "$@"); }
head_with_lists() { (unset DIFFCTX_YAML_IGNORE_BASELINE && head_cargo "$@"); }
base_cargo() {
  local dir="${work}/$1"
  shift
  (cd "${dir}/${crate}" && CARGO_TARGET_DIR="$base_target" cargo test --release --locked "$@")
}
head_against_base_binary() { (cd "$crate" && DIFFCTX_BIN="$base_bin" cargo test --release --locked "$@"); }

selection_cases_changed=$(grep -E "$selection_cases" <<<"$class_cases" || true)
process_cases_changed=$(grep -Ev "$selection_cases" <<<"$class_cases" || true)

gate_errors=0
gate_error() {
  echo "::error::$*"
  gate_errors=$((gate_errors + 1))
}

suite_args=()
for path in $class_suites; do
  suite_args+=(--test "$(basename "$path" .rs)")
done
case_args=()
if [[ -n "$class_cases" ]]; then case_args+=(--test yaml_cases); fi

if [[ -n "$class_suites" ]]; then
  add_tree base-suites "$suite_overlay"
  if ! base_cargo base-suites --no-run "${suite_args[@]}"; then
    echo "::error::the class test does not compile against the base; it may use only what the base already has"
    exit 1
  fi
fi
if [[ -n "$selection_cases_changed" || -n "$process_cases_changed" ]]; then
  add_tree base "$selection_cases"
fi
if [[ -n "$selection_cases_changed" ]] && ! base_cargo base --no-run --test yaml_cases; then
  echo "::error::the base's own harness does not build"
  exit 2
fi
if [[ -n "$process_cases_changed" ]]; then
  if ! (cd "${work}/base/${crate}" && CARGO_TARGET_DIR="$base_target" cargo build --release --locked --bin diffctx); then
    echo "::error::the base does not build its binary"
    exit 2
  fi
  if [[ ! -x "$base_bin" ]]; then
    echo "::error::the base build left no binary at ${base_bin}"
    exit 2
  fi
fi
if [[ -n "$class_suites$class_cases" ]]; then
  head_cargo --no-run ${suite_args[@]+"${suite_args[@]}"} ${case_args[@]+"${case_args[@]}"}
fi

failures=0
base_red=0
expect() { # side expected-verdict label assertion-marker command...
  local side=$1 want=$2 label=$3 marker=$4 got=0 output verdict
  shift 4
  output=$("$@" 2>&1) || got=$?
  if [[ "$got" -eq 0 ]]; then
    verdict=green
  elif grep -qF "$marker" <<<"$output"; then
    verdict=red
  else
    printf '%s\n' "$output" | tail -n 40
    gate_error "${label}: exit ${got} on the ${side} without a failed assertion: a crash, a missing binary or a setup error, not a red test"
    return 0
  fi
  if [[ "$side" == base ]]; then
    if [[ "$want" == red && "$verdict" == red ]]; then base_red=$((base_red + 1)); fi
    echo "class-test: ${label} is ${verdict} on the base"
  elif [[ "$verdict" != "$want" ]]; then
    printf '%s\n' "$output" | tail -n 40
    echo "::error::${label}: expected ${want} on the ${side}, exit ${got}"
    failures=$((failures + 1))
  else
    echo "class-test: ${label} is ${want} on the ${side}"
  fi
}

for path in $class_suites; do
  name=$(basename "$path" .rs)
  extra=()
  if [[ "$name" == identity_corpus ]]; then extra=(-- --ignored); fi # the corpus run is #[ignore]d
  expect base red "suite ${name}" "$suite_assertion" base_cargo base-suites --test "$name" ${extra[@]+"${extra[@]}"}
  expect head green "suite ${name}" "$suite_assertion" head_cargo --test "$name" ${extra[@]+"${extra[@]}"}
done

if [[ -n "$pytest_nodes" ]]; then
  py=${CLASS_TEST_PYTHON:-}
  if [[ -z "$py" ]]; then
    uv sync --locked --extra dev --extra mcp --extra full || {
      echo "::error::uv sync failed: no Python to run the pytest witness"
      exit 2
    }
    py="$PWD/.venv/bin/python"
  fi
  if ! compgen -G "src/diffctx/_diffctx*" >/dev/null; then
    echo "::error::the head has no built extension under src/diffctx: a pytest witness needs the installed package"
    exit 2
  fi
  add_tree base-pytest '^tests/'
  cp src/diffctx/_diffctx* "${work}/base-pytest/src/diffctx/"
  pytest_args=(-p no:cacheprovider -n0 --no-header --tb=no -q -rf)
  head_pytest() { "$py" -m pytest "${pytest_args[@]}" "$@"; }
  base_pytest() { (cd "${work}/base-pytest" && "$py" -m pytest "${pytest_args[@]}" "$@"); }
  for node in $pytest_nodes; do
    expect base red "pytest ${node}" "FAILED ${node}" base_pytest "$node"
    expect head green "pytest ${node}" "FAILED ${node}" head_pytest "$node"
  done
fi

if [[ -n "$class_cases" ]]; then
  listing=$(head_cargo --test yaml_cases -- --list 2>/dev/null)
  listed=$(cat "${crate}/tests/known_below_threshold.txt" "${crate}/tests/known_false_hedges.txt" 2>/dev/null |
    sed -e 's/#.*//' -e 's/^[[:space:]]*//' -e 's/[[:space:]]*$//' || true)
  for path in $class_cases; do
    rel=${path#tests/cases/}
    rel=${rel%.*}
    trial=
    for candidate in "$rel" "${rel#*/}"; do
      if grep -qxF "[yaml] ${candidate}: test" <<<"$listing"; then
        trial=$candidate
        break
      fi
    done
    if [[ -z "$trial" ]]; then
      echo "::error::${path}: the harness lists no trial for it"
      failures=$((failures + 1))
      continue
    fi
    label="case ${trial}" witness=red head_run=head_cargo
    if grep -qxF "$trial" <<<"$listed"; then
      label="case ${trial} (listed on the head)" witness=listed head_run=head_with_lists
    fi
    if [[ "$path" =~ $selection_cases ]]; then
      expect base "$witness" "$label" "$assertion" base_cargo base --test yaml_cases -- --exact "$trial"
    else
      expect base "$witness" "$label" "$assertion" head_against_base_binary --test yaml_cases -- --exact "$trial"
    fi
    expect head green "$label" "$assertion" "$head_run" --test yaml_cases -- --exact "$trial"
  done
fi

[[ "$gate_errors" -eq 0 ]] || exit 2
if [[ "$base_red" -eq 0 ]]; then
  echo "::error::no class test is red on the base: none of them would have caught the fix's class"
  failures=$((failures + 1))
fi
[[ "$failures" -eq 0 ]]
