# diffctx — what a git change reaches, and the code to review it

[![CI](https://github.com/nikolay-e/diffctx/actions/workflows/ci.yml/badge.svg)](https://github.com/nikolay-e/diffctx/actions/workflows/ci.yml)
[![PyPI](https://img.shields.io/pypi/v/diffctx)](https://pypi.org/project/diffctx/)
[![crates.io](https://img.shields.io/crates/v/diffctx)](https://crates.io/crates/diffctx)
[![npm](https://img.shields.io/npm/v/diffctx)](https://www.npmjs.com/package/diffctx)
[![MCP Registry](https://img.shields.io/badge/MCP_Registry-io.github.nikolay--e%2Fdiffctx-blue)](https://registry.modelcontextprotocol.io/v0/servers?search=io.github.nikolay-e/diffctx)
[![License: PolyForm Shield 1.0.0][license-badge]][license]

**diffctx tells an agent or a reviewer what a change reaches outside its
diff** — the callers, the tests that reach them, the contracts it crosses —
**and selects the code needed to understand it** under a token budget. Local,
deterministic, no index, no model calls. Caller resolution is static and per
language; where it cannot resolve, the answer says so instead of printing a
zero.

> Formerly published as `treemapper`.

## Breaking in 2.0

- The JSON of every mode is a new v2 schema, and v1 is gone.
- The licence is PolyForm Shield 1.0.0; 1.20.0 and earlier keep the licence
  they were released under.
- Python 3.11 or newer, and zsh files are no longer read.

What to change, field by field and flag by flag:
[migration guide][migration].

## Install

diffctx is a command-line tool; the MCP server, the agent plugins and the
GitHub Action run the same engine.

### CLI

```bash
uvx diffctx . --diff HEAD~1             # zero-install, run once via uv
pipx install diffctx                    # isolated CLI
pip install diffctx                     # into an active environment
cargo install diffctx                   # native binary from crates.io, no Python
npx diffctx . --diff HEAD~1             # npm wrapper over the native binary
docker run --rm -v "$PWD:/repo" ghcr.io/nikolay-e/diffctx . --diff HEAD~1
```

```powershell
scoop bucket add diffctx https://github.com/nikolay-e/diffctx   # Windows
scoop install diffctx/diffctx
```

The native binary — cargo, npm, Docker, Scoop and the
[release archives](https://github.com/nikolay-e/diffctx/releases/latest) for
Linux, macOS and Windows on x64 and ARM — answers `--diff` and `--symbol` in
every mode; whole-tree export, Markdown packs, `diffctx graph` and the MCP
server need the Python package. The Linux archives, which the npm wrapper
downloads too, need glibc 2.35 or newer (Ubuntu 22.04, Debian 12 and later);
the PyPI wheels need glibc 2.28.

### Any MCP client

Registered as `io.github.nikolay-e/diffctx`.

```bash
claude mcp add diffctx -- uvx --from 'diffctx[mcp]' diffctx-mcp
agy mcp add --env UV_ISOLATED=1 diffctx -- uvx --from 'diffctx[mcp]' diffctx-mcp
codex mcp add diffctx -- uvx --from 'diffctx[mcp]' diffctx-mcp
gemini mcp add diffctx uvx -- --from 'diffctx[mcp]' diffctx-mcp
```

Antigravity, Cursor, VS Code, Claude Desktop, Windsurf, Zed, Continue and the
Python API: [integrations][integrations].

### Agent plugins

The MCP server plus impact/review skills, standing rules, and lifecycle hooks
that inject a change's impact on commits, pushes, diffs and symbol searches.

```bash
# Claude Code
claude plugin marketplace add nikolay-e/plugins
claude plugin install diffctx@nikolay-e

# Antigravity (App, CLI, IDE)
agy plugin install https://github.com/nikolay-e/diffctx/tree/main/plugins/diffctx

# Codex
codex plugin marketplace add nikolay-e/diffctx
codex plugin add diffctx@diffctx

# Gemini CLI
gemini extensions install https://github.com/nikolay-e/diffctx
```

### CI

The [GitHub Action][action] hands a pull request's diff
context to any review step.

## Usage

```bash
diffctx . --diff --mode impact          # uncommitted work: callers outside the diff, their tests, contracts
diffctx . --symbol parse_config         # the same for a name, no change needed
diffctx . --diff main...feature         # the code to review a branch, packed under the auto budget
diffctx . --diff HEAD~1 --budget 12000  # the last commit, capped at 12k o200k tokens
diffctx . --diff 24h --mode locate      # today's work as ranked JSON, no source bodies
diffctx .                               # whole-tree export, Markdown
```

`--diff` takes a git range, `staged`, or a duration window ending now (`24h`,
`90min`, `2w`). Every flag, default and exit code:
[command-line reference][cli].

One impact run searches the callers of at most 2,000 edited or added definitions
and says how many it left out. Parsed files are kept in
`~/.cache/diffctx/facts`, up to 1 GiB; it is safe to delete, and
`DIFFCTX_CACHE_DIR` moves it.

![diffctx demo](https://raw.githubusercontent.com/nikolay-e/diffctx/main/docs/demo/demo.gif)

## Language tiers

What an answer promises depends on the file's language. Where diffctx cannot
resolve a reference it says so; it never prints a zero for a language it does
not model. For a language it does model, a zero is the model's finding until
that language's cell is precise: the answer says "(heuristic model)" and JSON
carries `summary.bound` (`model`, or `precise`). "Shell" means `sh` and bash:
zsh files are not read, so a call in one is listed as not followed rather than
counted.

| Tier | Languages | What an answer promises |
| --- | --- | --- |
| 1 | Python, TypeScript/JavaScript, Rust, Kotlin | Definitions, callers and the tests that reach them, resolved: the languages the engine is being made exact for; an absence is the model's finding until a cell is precise |
| 2 | Go, Java, PHP, C, C++, Swift, SQL, shell, YAML/k8s/Helm/Argo, Terraform, Dockerfile, HTML/Astro | Candidates, each marked with its evidence; exact answers follow Tier 1; an absence is the model's finding, never a fact |
| 3 | Every other language | Not modelled: the answer says so, names the files that mention the name, and never claims that nothing calls or reaches it |

## How it compares

Whole-repo packers export everything; code-graph servers answer queries
against a maintained index. diffctx is **diff-seeded**: the input is a change,
the output is what it touches and what explains it. Measured results, and when
the other two fit better: [COMPARISON.md][comparison].

## More

- [Documentation site](https://diffctx.com/) — the pipeline end to end
- [Command-line reference][cli] — rendered from `diffctx --help`
- [Integrations][integrations] — install, MCP clients, Python API
- [FAQ][faq] — heuristic or oracle, ignore rules, monorepos, secrets
- [Token counting][tokens] — `--budget` for non-GPT models
- [Benchmarks][benchmarks] and the [paper](https://doi.org/10.5281/zenodo.18824579)
- [Changelog][changelog] · [Security][security]
- [Parameter strategy][parameters]

[PolyForm Shield 1.0.0][license] — free to use, modify, and redistribute for
any non-competing purpose; selling clones, offering competing products or
services, and removing attribution are prohibited. No trademark rights in
`diffctx` or `treemapper` are granted.

[migration]: https://github.com/nikolay-e/diffctx/blob/main/MIGRATION.md
[integrations]: https://github.com/nikolay-e/diffctx/blob/main/docs/product/integrations.md
[action]: https://github.com/nikolay-e/diffctx/blob/main/docs/product/github-action.md
[cli]: https://github.com/nikolay-e/diffctx/blob/main/docs/product/cli.md
[comparison]: https://github.com/nikolay-e/diffctx/blob/main/COMPARISON.md
[faq]: https://github.com/nikolay-e/diffctx/blob/main/docs/product/faq.md
[tokens]: https://github.com/nikolay-e/diffctx/blob/main/docs/product/token-budget.md
[benchmarks]: https://github.com/nikolay-e/diffctx/blob/main/BENCHMARKS.md
[changelog]: https://github.com/nikolay-e/diffctx/blob/main/CHANGELOG.md
[security]: https://github.com/nikolay-e/diffctx/blob/main/SECURITY.md
[parameters]: https://github.com/nikolay-e/diffctx/blob/main/docs/engineering/parameter-strategy.md
[license]: https://github.com/nikolay-e/diffctx/blob/main/LICENSE.md
[license-badge]: https://img.shields.io/badge/license-PolyForm_Shield_1.0.0-blue

<!-- mcp-name: io.github.nikolay-e/diffctx -->
<!-- Ownership marker read from the PyPI description by the MCP registry. -->
<!-- Must survive edits verbatim: one space after the colon, case-sensitive. -->
