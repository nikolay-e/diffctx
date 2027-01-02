# diffctx

## Ultimate Goal

**Maximize the speed and depth of understanding textual information — for any
reader, in any scenario.**

Whether the consumer is an LLM filling a context window or a human reviewing a
change, the job is to extract the maximum signal from a codebase in the densest
clear form. The single lens for every trade-off is **comprehension-per-token**:
understanding gained per unit of attention spent. That is why Markdown is the
default output — ~7% cheaper than YAML on real diffs (#104).

The theory behind diff-context selection is the paper
([source in `paper/v2/`, snapshot at tag `paper-v2`](https://doi.org/10.5281/zenodo.18824579)).
Setup, suite shape and the per-case YAML corpus gate
(`crates/diffctx-native/tests/known_below_threshold.txt`, bidirectional: a
listed case that starts passing also fails) are in `CONTRIBUTING.md`.

## Fixes enter by root, behind a gate

- A new issue is tied to its root first; the root is fixed, not the instance.
- An instance fix is allowed for a false "all clear", a leak or a broken
  delivery, or when it ships with a class test.
- A class test is a case under `tests/cases/{diff,impact,symbol}/` or a
  metamorphic, fault-sweep or hook-property test, red on the PR's base and green
  on its head (`.github/scripts/class-test.sh`). The PR body states it in the
  `Class test:` field, or as `Class test: none — truth|leak|delivery gh#N`.
- No new language, framework or mode until every Tier-1 cell has a declared,
  verified state.
- One root is merged and measured at a time; agents work only inside a cell that
  already has a gate.
- A fix on the integration branch labels its issue `fixed-unreleased` and
  comments `Fixed on main in <sha>; gate: <case path or test name>`. A part left
  open gets its own issue before the label is set.
- Commits reference issues as `gh#N` or `fj#N` on a `Refs` line, never a bare
  `#N` and never a closing keyword; nothing closes an issue but a release. A
  `gh#N` up to 1277 is a number of the public tracker that ended on 2 January
  2027, not of today's: our tracker holds the ticket, its first line the number.
- A release closes every issue carrying the label, after the published artifacts
  pass the smoke (`scripts/release/close-released.py`).
- The tree carries the next development version; every user pin (plugin, Action,
  docs, `server.json`, npm, Scoop, `CITATION.cff`) stays on the last release
  until a release moves it.
- `qa/` is what an outside check of the published release reads at its tag: a
  change of documented behaviour changes it in the same commit.
- Language tiers are the table in the README and in
  `crates/diffctx-resolve/src/vocabulary.rs`; Tier 3 is "not modelled" and never
  claims an absence.

## Product size is a ratchet

- **R-budget.** Product lines live in `budget.toml` and grow only by the
  owner's word, recorded as a `Budget-raise:` commit trailer quoting it (a
  `[debt.*]` row of `budget.toml`, covering only the paths it names and repaid
  at the switch it names, grows the same way); every stream names `+X/−Y` up front.
- **R-layer.** A fix for one reason that touches more than one language
  family's resolver or extractor is in the wrong layer: move it to shared code,
  language differences as data, a table row never a function or closure
  (`tests/test_tables_are_data.py`).
- **R-delete.** After each landing, a deletion-only pass: tests green, fewer
  lines, nothing added.

## History reads as epochs

`main` is a sequence of epochs — one commit per coherent chunk of the
maintainers' work — and the contributors' commits between them, never a pile of
agent commits. The maintainers' work reaches `main` one epoch at a time; until
then it is a single commit on `next` above `main`. `scripts/epoch-push.sh` folds
local commits into it and pushes `next` (the open epoch PR runs CI and the
review context); `scripts/epoch-push.sh land` fast-forwards `main` once the
epoch is done. A remote whose `main` shares no history with ours gets the epoch
as a commit on its own `main`, without the `Refs` lines, so a `next` or `main`
of ours is never pushed to it by hand. Maintainer commits that reached `main`
one by one are squashed into one epoch there: a bundle backup first, a
force-push with a lease to both remotes. The squash stops at the last release
tag and at any commit that carries someone else's work, as its author or a
`Co-authored-by` trailer: it lands on `main` as itself — never folded, amended
or restamped, keeping its author and dates — and release tags name what the
published wheels were built from. Dependency bumps land on `main`; the next fold
takes them in first (`git fetch origin main:main`, then `git mux land main`).

## One checkout, no worktrees

The maintainers' sessions share one checkout of `next`, enrolled in
git-mux (in-house, not published): commit with
`git mux commit -m MSG -- PATH...`; never a worktree, a clone or a branch of
your own for maintainer work, so no session's work is stranded where another
cannot see it. Another session's uncommitted file is theirs: git-mux leases it,
and the epoch fold never touches the working tree or the index.

## The plugin directory moves only on the owner's word

Anthropic's directory reviews the `plugin-release` branch, and every push to it
requeues that review. Nothing moves it without the owner's explicit word in the
session: `cd.yml`'s `move_plugin_release` defaults to false and the agent
deny-list refuses a push to it. Our own marketplace (`.claude-plugin/` on
`main`) carries every release as soon as it lands.

## Output-changing changes are judged by correctness

A change either keeps selection output identical (E-class) or moves it
(Q-class). Neither is frozen: the algorithm is meant to improve, and the
project is not bound to the paper's numbers. The question for an
output-changing fix is whether the new output is right — shown on a fixture
whose right answer is known, and by reading each corpus case that flips,
never by its byte distance from the old output.

- **The full corpus** (`cargo test --release --test yaml_cases`) is the only
  net over the per-language edge and parser tables; a fix that flips cases
  reads them and edits the bidirectional baseline in the same commit.
- **Per release, optionally:** `python -m eval equivalence --a <old> --b
  <new>` on the stratified 40-instance sample (needs two full eval outputs and
  a local `results/` tree, so no CI job runs it).

## Reading test and oracle results

- **A test never times the run, and nothing a gate drives decides on a clock.**
  A wall-clock bound is green on a laptop and red on a loaded CI runner (a 2.5 s
  gate measured 2.8 s on Linux and 5.5 s on Windows; a hook that answered a
  further searched name only under 2 s passed in release and failed in the debug
  build pre-commit runs). Stop a run with `DIFFCTX_TEST_DEADLINE_EXPIRED=1` or
  `DIFFCTX_TEST_DEADLINE_AFTER_POLLS=n` and assert what it read or named.
- **A test that clones a bare remote names the branch** (`clone -b main`):
  CI's git defaults to `master`, so the clone comes up empty and the push is
  rejected, while a laptop's `init.defaultBranch=main` hides it. Prove such a
  test under `GIT_CONFIG_GLOBAL=/dev/null`.

- **Garbage injection is opt-in.** Only the few YAML cases that set
  `fixtures.auto_garbage` get unrelated `GARBAGE_*` files and the leak assertion
  in `yaml_cases.rs`. The relevance filter is actually guarded by the Python
  corpus in `tests/garbage_data.py`, injected by `test_mcp.py` and
  `test_e2e_cli_scenarios.py`. Turning the flag on broadly is an unpulled lever,
  not existing coverage.
- `changed_files` in a case YAML is the **final state of every file**, not the
  diff; a path listed there is not evidence the tool must emit it.
- `forbidden_rate` saturates: one wrong file trips its path entry plus several
  anchor-only entries and drives `score = recall * (1 - forbidden_rate)` to
  zero. 100% means "at least one wrong file" (median: one extra file), not
  "emitted all the garbage".
- The harness passes `DEFAULT_PPR_ALPHA` and an unspecified tau (`None`) so the
  gate measures the shipped configuration — it once passed `tau=0.0`, which hid
  119 cases in both directions (#175). Never replace either with a literal or
  with the tau constant: an unspecified tau resolves per scorer (the ungated
  ones ship at a raised threshold), so naming the constant pins them wrong.
