# shellcheck shell=bash disable=SC2034
# Sourced by the measuring scripts. The cells are fixed commits of this repository, not relative refs, so that a cell
# means the same thing on every sha; each is anchored by a pushed tag `bitcheck/<sha>`.
FIXTURE_SHA=99ff4abc
SCOREBOARD_DIR=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)

# Instructions and git processes: <name>|<arguments after the repository>.
CPU_CELLS=(
  "impact-narrow|--diff 384c4b86..3562b922 --mode impact"
  "pack-ego-wide|--diff 0d75e73a..99ff4abc --scoring ego --mode pack --budget 8000"
  "locate-ppr-narrow|--diff 384c4b86..3562b922 --scoring ppr --mode locate --budget 8000"
  "symbol|--symbol build_diff_context"
)

# Determinism: a wide multi-language range, a narrow one and one that carries deletions and renames, in every scoring
# mode of pack and locate, plus one impact cell per range and one cell per symbol (a Rust function with one
# definition, a Python function, and a trait method too common to resolve by name): 3x4x2 + 3 + 3 = 30.
RANGES=("0d75e73a..99ff4abc" "384c4b86..3562b922" "d58814c9..0d75e73a")
MODES=(ego ppr bm25 rrf)
KINDS=(pack locate)
SYMBOLS=(run_git_z build_diff_context discover_related_files)
BUDGET=8000

# Prints `<name>|<arguments>` for each determinism cell.
bit_cells() {
  local range mode kind symbol
  for range in "${RANGES[@]}"; do
    for mode in "${MODES[@]}"; do
      for kind in "${KINDS[@]}"; do
        printf '%s__%s__%s|--diff %s --scoring %s --mode %s --budget %s\n' \
          "${range//[^a-zA-Z0-9]/_}" "$mode" "$kind" "$range" "$mode" "$kind" "$BUDGET"
      done
    done
    printf '%s__any__impact|--diff %s --mode impact\n' "${range//[^a-zA-Z0-9]/_}" "$range"
  done
  for symbol in "${SYMBOLS[@]}"; do
    printf 'symbol__%s|--symbol %s\n' "$symbol" "$symbol"
  done
}

# The revision a cell analyses: the end of its --diff range, else the fixture commit.
analysed_rev() {
  local pattern='--diff [^ ]*\.\.\.?([0-9a-f]+)'
  if [[ $1 =~ $pattern ]]; then
    printf '%s\n' "${BASH_REMATCH[1]}"
  else
    printf '%s\n' "$FIXTURE_SHA"
  fi
}

# cell_fixture <repo> <out-dir> <cell arguments>: prints a checkout of the cell's analysed revision. Both binaries read
# it, so the working tree and the analysed tree are one universe; same_universe.py fails the cell when they are not.
# A new checkout is settled first (index refresh, untracked cache): the first reader of a fresh one pays git's index
# write, which would count against whichever binary runs first.
cell_fixture() {
  local rev dir
  rev=$(analysed_rev "$3")
  dir=$2/fixture-$rev
  if [ ! -d "$dir" ]; then
    git -C "$1" worktree add --detach "$dir" "$rev" >&2
    git -C "$dir" update-index -q --refresh >&2
    git -C "$dir" status --porcelain >/dev/null
  fi
  python3 -I "$SCOREBOARD_DIR/same_universe.py" "$dir" "$rev" >&2 || return 1
  printf '%s\n' "$dir"
}
