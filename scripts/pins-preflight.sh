#!/usr/bin/env bash
# The pin and baseline checks that need no cargo build: each reads the tree's text and a
# list or baseline file, so a stale pin fails here, before a push spends a CI cycle on it.
# Run from anywhere; `scripts/epoch-push.sh` runs it before it pushes. A pin that only a
# built binary judges (known_below_threshold.txt and the other lists of the Rust suites)
# stays with CI.
#
#   scripts/pins-preflight.sh [base]    base: the revision the changed cases are read against
#                                       (default origin/main)
set -euo pipefail

root=$(git rev-parse --show-toplevel)
cd "$root"
base=${1:-origin/main}

py=${PINS_PREFLIGHT_PYTHON:-}
if [[ -z "$py" ]]; then
  # A worktree's own venv may lack the dev group; the main checkout's has it.
  main=$(cd "$(git rev-parse --git-common-dir)/.." && pwd)
  for candidate in "$root/.venv/bin/python" "$main/.venv/bin/python"; do
    [[ -x "$candidate" ]] && "$candidate" -c "import pytest" 2>/dev/null && py=$candidate && break
  done
fi
[[ -n "$py" ]] || {
  echo "pins-preflight: no python with the dev dependencies; set PINS_PREFLIGHT_PYTHON" >&2
  exit 1
}

tests=(
  tests/test_err_to_empty.py
  tests/test_product_budget.py
  tests/test_tables_are_data.py
  tests/test_tiers_readme.py
  tests/test_workflows_pin_uv.py
  tests/test_ci_runs_every_suite.py
  tests/test_ci_plan.py::test_every_file_that_branches_on_the_platform_is_in_the_table
)
"$py" -m pytest -q "${tests[@]}"

# The corpus's own lint: the pre-commit hook's yamllint, with that hook's settings.
cases=()
while IFS= read -r path; do cases+=("$path"); done < <(git diff --name-only --diff-filter=d "$base" -- 'tests/cases/*.yaml' 'tests/cases/*.yml')
if ((${#cases[@]})); then
  "$(dirname "$py")/pre-commit" run yamllint --files "${cases[@]}"
fi
