# diffctx for Claude Code

diffctx selects the minimum code a model needs to understand a git diff.
Instead of pasting whole files, it walks the dependency graph outward from
the changed lines — callers, callees, types, tests — and stops once more
context stops paying for itself, under a hard token budget.

## What it adds

- `/diffctx:diffctx [range]` — explains a change using the fragments diffctx
  selects (default range `HEAD~1..HEAD`; `HEAD` alone means uncommitted
  changes).
- `/diffctx:impact [range]` — the blast radius of a change: impacted
  callers, tests and contracts (default `HEAD`, uncommitted changes).
- The `diffctx` MCP server with the `diffctx_context` tool, which Claude can
  call on its own during a review. `mode="impact"` answers in under 2k tokens
  what a change reaches outside its own diff.
- `/diffctx:commit [message]` — the impact first, then the commit.
- Hooks that hand Claude a change's impact — callers outside the diff,
  whether a test guards each, symbols several commits touched — once a
  `git commit`, `merge`, `cherry-pick`, `revert` or `push` has run (what git
  recorded, read off its reflog), before `gh pr create`, and after a
  `git diff` or `git status` Claude ran itself. Once per change (a manual
  `--mode impact` run counts; a commit of a change already shown gets a
  one-line pointer), one line when nothing outside the diff depends on it,
  never blocking. `impact_hook` turns them off; `impact_gate` (off by
  default) denies a plain `git commit` until the impact of the index it
  records was shown once, so the retry passes, and asks a commit line that
  stages for itself to stage first.

## What it runs

[uv](https://docs.astral.sh/uv/) and Python 3.11 or newer must be installed.
The MCP server is `uv run --frozen` of `run.py`, three lines that start the
diffctx command line in your project. The package comes from `uv.lock`: the
release and the dependency set it was tested with, each with its PyPI hash. On
first start uv downloads those wheels from PyPI into an environment of their
own; after that nothing is fetched.

The git hooks run that same locked package, `diffctx hook <event>`, from uv's
cache and never touch the network: a session start fills the cache in the
background. They only add text to the conversation. No hook approves a tool
call: the one decision one can make is to deny a `git commit`, and only with
`impact_gate` on. A hash of each reviewed change is
kept in your user cache so the same change is not reviewed twice; no content
is stored.

The server runs locally over stdio. It reads the git repository you point it
at (via `git diff` and `git show`), honours `.gitignore` and
`.diffctx/ignore`, and never sends repository content anywhere: no network
calls, no telemetry, no API keys, no model calls. When asked to, it can copy
its output to the local clipboard. [Privacy](https://diffctx.com/product/privacy.html).

Source, benchmarks and the paper: <https://github.com/nikolay-e/diffctx> ·
<https://diffctx.com>. Licensed under the [PolyForm Shield License 1.0.0][license].

[license]: https://github.com/nikolay-e/diffctx/blob/main/LICENSE.md
