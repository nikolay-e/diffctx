---
description: "Answers to recurring questions about diffctx: heuristic or oracle, monorepos, secrets and ignored files, determinism, the token cache, and why the raw diff is opt-in."
---

# Frequently asked questions

The questions that come back in reviews, issues and first-visit probes,
answered once. Where an answer has a number, the number is in
[BENCHMARKS.md](https://github.com/nikolay-e/diffctx/blob/main/BENCHMARKS.md).

## Is the selection an oracle, or a heuristic?

A heuristic, and the paper says so. Relevance is a hand-constructed estimator
over a typed dependency graph: call, import, type and symbol edges from
tree-sitter parses plus intra-scope name matching, not data-flow analysis.
It degrades with metaprogramming and dynamic dispatch, more in dynamic
languages than in annotated static ones. What is guaranteed is the selection
step: lazy-greedy budgeted maximisation of a monotone submodular objective
under a partition matroid, so given the scores, the packing is near-optimal.
The scores themselves are measured, not proven — in the paper's evaluation,
pooled file recall 0.919 at 8000 tokens over 1500 instances, with the decomposition that shows where the
headline number comes from.

## Do I need the `tree-sitter` extra?

No. There is no such extra any more. Every grammar diffctx uses is compiled
into the Rust engine that ships inside the wheel; the Python package imports
no tree-sitter module. `pip install diffctx` is the whole install.

## Whose tokens does `--budget` count?

tiktoken's `o200k_base` (the GPT-4o / GPT-4.1 encoder), exactly, on the whole
rendered document. Claude, Gemini and Llama tokenize differently, typically
within single-to-low-double-digit percent. Leave headroom, or set
`DIFFCTX_TOKEN_SAFETY_FACTOR` to inflate every count by a factor you measured
against your model. Details, including why there is no `--tokenizer` flag, in
[Token counting](token-budget.md).

## Is this just a prompt builder?

It is a context *selector* with three interfaces. The CLI writes a document;
the Python API returns the same artifact as a dict; the MCP server exposes it
as one tool (`diffctx_context`) that an agent calls with a repository path and
a diff range and gets the selected fragments back — `mode=locate` for a ranked
list without bodies, `fragment_ids` to fetch specific ones. The artifact is
schema-versioned (`diffctx.context.v2`, JSON Schema in `schemas/`) and carries
provenance (engine version, effective-configuration hash, tokenizer), so a
consumer can tell two runs apart without diffing their text.

## What happens on a monorepo?

The run is bounded and says what bounded it. `--timeout` (default 300 s) is a
cooperative wall-clock deadline; byte, candidate-file, edge-contribution and
need caps bound memory. A run that hits any of them still produces a valid
artifact, marked `coverage.status: partial` with the limit reasons named. One
impact run also searches the callers of at most 2,000 edited or added definitions and
counts the rest as not searched. The three instances that used to take 40–100 s
and 5–11 GB (home-assistant, polars, kubernetes) run in 4–60 s and under 3.5 GB
after the graph builders were bounded; the remaining cost on the largest is
parsing 145 MB of generated Go, not selection.

## Why is the raw diff not in the output by default?

Because the point is what the diff does *not* show: the callers, types and
configuration the changed lines depend on. `--with-raw-diff` bundles git's own
patch ahead of the selected context when the consumer wants both; it is not
charged to `--budget` (the stderr summary reports the real size) and secret-
like, ignored and lock-file sections stay out of it.

## Can it leak secrets?

It reads the repository, so it can emit what the repository contains. Two
floors apply everywhere: secret-by-name files (`id_rsa`, `*.pem`, `.env`-style
paths your ignore rules cover) are withheld from every read surface, and a
last pass replaces credential-shaped strings (cloud and API keys, tokens,
JWTs, PEM blocks) with `[REDACTED:<category>]`, reporting the count in the
artifact. Neither is a guarantee;
[SECURITY.md](https://github.com/nikolay-e/diffctx/blob/main/SECURITY.md)
states exactly what is and is not caught.

## Which files does it never read?

Everything `.gitignore` and `.diffctx/ignore` exclude, at every directory
level with full gitignore semantics, plus secret-like paths (`id_rsa`,
`*.pem`, `*.key`, ...) even without an entry. An excluded path appears in no
role: in diff mode it leaves both the changed files and the candidate
universe, so it cannot come back as context (also under `--full`). Impact
counts the changed files withheld this way in its header and names none of
them.
`-w`/`.diffctx/whitelist`, `-i` and `--no-default-ignores`/`--no-ignores`
are tree-mode only and refused with `--diff` and `graph`.

## Where is the token cache?

Diff mode caches per-blob tokenization in the OS cache directory (e.g.
`~/Library/Caches/diffctx/token-cache`): a pure speedup, safe to delete.
`DIFFCTX_TOKEN_CACHE_DIR` moves it; `DIFFCTX_TOKEN_CACHE_MAX_BYTES` caps it
(default 512 MB, `0` disables eviction).

Parsed files are kept too, in `~/.cache/diffctx/facts` (`%LOCALAPPDATA%` on
Windows, `$XDG_CACHE_HOME` when set), up to 1 GiB. It is safe to delete, and
`DIFFCTX_CACHE_DIR` moves it.

## Is the output deterministic?

Yes. Same repository state, same range, same configuration, same artifact.
No model is called and no network is used. The two caches above persist between
runs; they save work and are safe to delete. The `provenance` block carries the
effective-configuration hash so an unexpected difference can be traced to a
parameter rather than guessed at.
