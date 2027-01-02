from __future__ import annotations

import argparse
import logging
import math
import os
import sys
from dataclasses import dataclass
from pathlib import Path
from typing import NoReturn

from diffctx._diffctx import BUILD_LABEL as _BUILD_LABEL
from diffctx._diffctx import DEFAULT_ALPHA as _DEFAULT_ALPHA
from diffctx._diffctx import DEFAULT_SCORING as _DEFAULT_SCORING
from diffctx._diffctx import DEFAULT_TAU as _DEFAULT_TAU
from diffctx._diffctx import DEFAULT_TIMEOUT as _DEFAULT_TIMEOUT
from diffctx._diffctx import SCORING_MODES as _ENGINE_SCORING_MODES

logger = logging.getLogger(__name__)

DEFAULT_MAX_FILE_BYTES = 256 * 1024  # 256 KB
# Defaults and --scoring values are read from the engine, not restated: written
# out by hand in the CLI, the MCP server and two eval harnesses they drifted
# (tau shipped as 0.12 while contextbench measured 0.08, #175), and a literal
# mode list went stale the moment the engine gained a mode.
_SCORING_CHOICES: list[str] = list(_ENGINE_SCORING_MODES)
# Agents read the MCP tool's schema and this help interchangeably, so an MCP
# argument name typed as a flag cost a usage error and a second call (fj#184).
# Each is a hidden spelling of the one flag the help names.
_MCP_SPELLINGS = {
    "--include-raw-diff": "--with-raw-diff",
    "--include-overflow": "--overflow",
    "--clipboard": "--copy",
}
# The MCP argument names `diff_ref` and `budget_tokens` stop being CLI flags in 2.0.0.
_REMOVED_SPELLINGS = {"--diff-ref": "--diff", "--budget-tokens": "--budget"}


class _Unset:
    def __repr__(self) -> str:
        return "<unset>"


_UNSET: _Unset = _Unset()
_DIFF_SENTINEL = "__DIFFCTX_DIFF_BARE__"

# Set once at the top of parse_args(); read by _exit_error/_warn so every
# CLI-side validation message is branded like argparse's own native errors
# (`{prog}: error: ...`) instead of a bare, unbranded "Error: ...". Module
# state (rather than threading `prog` through every _validate_* signature)
# keeps this a same-session fix; see #89.
_current_prog: str = "diffctx"


def _exit_error(message: str) -> NoReturn:
    print(f"{_current_prog}: error: {message}", file=sys.stderr)
    sys.exit(1)


def _exit_usage_error(message: str) -> NoReturn:
    print(f"{_current_prog}: error: {message}", file=sys.stderr)
    sys.exit(2)


def _warn(message: str) -> None:
    print(f"{_current_prog}: warning: {message}", file=sys.stderr)


def _validate_max_depth(max_depth: int | None) -> None:
    if max_depth is not None and max_depth < 0:
        _exit_usage_error(f"--max-depth must be non-negative, got {max_depth}")
    if max_depth == 0:
        _warn("--max-depth 0 produces empty tree (root only, no children)")


def _validate_max_file_bytes(max_file_bytes: int, no_file_size_limit: bool) -> int | None:
    if no_file_size_limit:
        return None
    if max_file_bytes < 0:
        _exit_usage_error(f"--max-file-bytes must be non-negative, got {max_file_bytes}")
    if max_file_bytes == 0:
        _exit_usage_error("--max-file-bytes 0 is ambiguous. Use --no-file-size-limit to include all files regardless of size")
    return max_file_bytes


def _validate_budget(budget: int | None) -> None:
    if budget is not None and budget < -1:
        _exit_usage_error(
            f"--budget must be >= -1 (-1 = unlimited, 0 = strict-zero floor; use --full for changed files only), got {budget}"
        )


def _validate_timeout(timeout: int) -> None:
    if timeout < 1:
        _exit_usage_error(f"--timeout must be >= 1 second, got {timeout}")


def _validate_alpha(alpha: float) -> None:
    if not (0 < alpha < 1):
        _exit_usage_error(f"--alpha must be between 0 and 1 (exclusive), got {alpha}")


def _validate_tau(tau: float | None) -> None:
    # `None` means "unspecified", which the engine resolves per scorer — the
    # one thing a caller could not previously express, since naming the
    # default value looked identical to saying nothing.
    if tau is None:
        return
    if not (tau >= 0 and math.isfinite(tau)):
        _exit_usage_error(f"--tau must be a finite value >= 0, got {tau}")


def _resolve_root_dir(directory: str) -> Path:
    try:
        root_dir = Path(directory).resolve(strict=True)
        if not root_dir.is_dir():
            _exit_error(f"'{root_dir}' is not a directory")
        return root_dir
    except FileNotFoundError:
        _exit_error(f"Directory '{directory}' does not exist")
    except OSError as e:
        _exit_error(f"Cannot access '{directory}': {e}")


def _no_match_error(pattern: str) -> NoReturn:
    if pattern == "graph":
        _exit_error("No matches for 'graph'; if you meant the subcommand, it must come first: diffctx graph [options]")
    if "*" in pattern and "**" not in pattern:
        _exit_error(f"No matches for '{pattern}' (globs are not recursive; try '**/{pattern}')")
    _exit_error(f"No matches for '{pattern}'")


def _resolve_glob_pattern(pattern: str) -> list[str]:
    import glob as globmod

    matches = sorted(globmod.glob(pattern, recursive=True))
    if matches:
        return matches
    try:
        p = Path(pattern).resolve(strict=True)
    except FileNotFoundError:
        _no_match_error(pattern)
    except OSError as e:
        _exit_error(f"Cannot access '{pattern}': {e}")
    return [str(p)]


def _classify_resolved(resolved: Path, dirs: list[Path], files: list[Path]) -> None:
    if resolved.is_dir():
        dirs.append(resolved)
    elif resolved.is_file():
        files.append(resolved)


def _common_parent(files: list[Path]) -> Path:
    if not files:
        return Path(".").resolve()
    return Path(os.path.commonpath([str(f.parent) for f in files]))


def _drop_nested_dirs(dirs: list[Path]) -> list[Path]:
    # `diffctx . src` rendered every file under src twice, once per root;
    # a directory inside another requested directory is already covered.
    nested = [d for d in dirs if any(other != d and d.is_relative_to(other) for other in dirs)]
    if nested:
        _warn(f"{len(nested)} path(s) already inside another requested directory, skipped: {', '.join(str(d) for d in nested)}")
    return [d for d in dirs if d not in nested]


def _expand_paths(raw_paths: list[str]) -> tuple[list[Path], list[Path]]:
    from diffctx._diffctx import is_secret_path

    from .tree import printable

    dirs: list[Path] = []
    files: list[Path] = []
    seen: set[Path] = set()
    withheld = 0
    for pattern in raw_paths:
        for m in _resolve_glob_pattern(pattern):
            try:
                resolved = Path(m).resolve()
            except OSError as e:
                _exit_error(f"Cannot access '{m}': {e}")
            if resolved in seen:
                continue
            seen.add(resolved)
            # An explicit file or a `**` glob bypassed the tree walk, and with
            # it the secret-path floor the walk applies to every entry — so
            # `diffctx id_rsa` printed what `diffctx .` refuses. Same policy,
            # same unconditional application.
            if resolved.is_file() and is_secret_path(printable(str(resolved))):
                withheld += 1
                continue
            _classify_resolved(resolved, dirs, files)
    if withheld:
        print(f"{withheld} path(s) withheld by the secret-path policy", file=sys.stderr)
    return dirs, files


_FORMAT_BY_EXTENSION = {
    ".yaml": "yaml",
    ".yml": "yaml",
    ".json": "json",
    ".md": "md",
    ".markdown": "md",
    ".txt": "txt",
}

_GRAPH_FORMAT_BY_EXTENSION = {
    ".json": "json",
    ".graphml": "graphml",
    ".mmd": "mermaid",
    ".mermaid": "mermaid",
}


def _infer_format_from_output_file(output_file_arg: str | None, table: dict[str, str] = _FORMAT_BY_EXTENSION) -> str | None:
    if not output_file_arg or output_file_arg == "-":
        return None
    return table.get(Path(output_file_arg).suffix.lower())


def _resolve_format(
    format_arg: str | _Unset,
    output_file_arg: str | None,
    table: dict[str, str] = _FORMAT_BY_EXTENSION,
    default: str = "md",
) -> str:
    inferred = _infer_format_from_output_file(output_file_arg, table)
    if isinstance(format_arg, str):
        if inferred and inferred != format_arg:
            _warn(f"-f {format_arg} does not match the '{output_file_arg}' extension; writing {format_arg}")
        return format_arg
    return inferred or default


def _resolve_output_file(output_file_arg: str | None, save: bool, output_format: str) -> tuple[Path | None, bool]:
    if save and output_file_arg is not None:
        _exit_usage_error("--save and -o/--output-file are mutually exclusive")

    if save:
        ext = "yaml" if output_format == "yaml" else output_format
        return Path(f"tree.{ext}").resolve(), False

    if output_file_arg is None:
        return None, False
    if output_file_arg == "-":
        return None, True

    output_file = Path(output_file_arg).resolve()
    if output_file.is_dir():
        _exit_usage_error(f"'{output_file_arg}' is a directory, not a file")
    return output_file, False


def _find_in_diffctx_dir(arg: str, root_dir: Path, extra_exts: tuple[str, ...]) -> Path | None:
    if Path(arg).parent != Path("."):
        return None
    stem = Path(arg).stem if Path(arg).suffix else arg
    base = root_dir / ".diffctx"
    for name in (arg, *(f"{stem}{ext}" for ext in extra_exts if f"{stem}{ext}" != arg)):
        candidate = base / name
        try:
            if candidate.is_file():
                return candidate
        except OSError:
            return None
    return None


def _resolve_config_file(file_arg: str | None, root_dir: Path, extensions: tuple[str, ...], label: str) -> Path | None:
    if not file_arg:
        return None
    found = _find_in_diffctx_dir(file_arg, root_dir, extensions)
    if found:
        return found
    resolved = Path(file_arg).resolve()
    if not resolved.is_file():
        _exit_error(f"{label} file '{file_arg}' does not exist")
    return resolved


def _resolve_ignore_file(ignore_file_arg: str | None, root_dir: Path) -> Path | None:
    return _resolve_config_file(ignore_file_arg, root_dir, (".ignore", ".txt"), "Ignore")


def _resolve_whitelist_file(whitelist_file_arg: str | None, root_dir: Path) -> Path | None:
    return _resolve_config_file(whitelist_file_arg, root_dir, (".whitelist", ".txt"), "Whitelist")


@dataclass
class GraphArgs:
    format: str = "mermaid"
    summary: bool = False
    level: str = "directory"
    # JSON, GraphML and the summary's counts stay per fragment unless a level
    # is asked for: their consumers parse fragment ids.
    export_level: str = "fragment"


@dataclass
class ParsedArgs:
    root_dir: Path
    ignore_file: Path | None
    whitelist_file: Path | None
    output_file: Path | None
    no_default_ignores: bool
    verbosity: int | str
    output_format: str
    max_depth: int | None
    no_content: bool
    max_file_bytes: int | None
    copy: bool
    force_stdout: bool
    quiet: bool = False
    no_ignores: bool = False
    diff_range: str | None = None
    symbol: str | None = None
    budget: int | None = None
    unfold: bool = False
    overflow: bool = False
    alpha: float = _DEFAULT_ALPHA
    tau: float | None = None
    scoring: str = _DEFAULT_SCORING
    timeout: int = _DEFAULT_TIMEOUT
    full_diff: bool = False
    with_raw_diff: bool = False
    mode: str = "pack"
    command: str | None = None
    graph: GraphArgs | None = None
    extra_dirs: list[Path] | None = None
    extra_files: list[Path] | None = None
    no_explicit_paths: bool = False


def main() -> None:
    """Run the user-facing CLI.

    Argument parsing lives in this module; orchestration remains an internal
    application service so importing ``diffctx.cli`` stays lightweight.
    """
    if sys.argv[1:2] == ["mcp"]:
        _run_mcp_server()
        return
    if sys.argv[1:2] == ["hook"]:
        _run_hook(sys.argv[2:])

    from ._app import run

    run()


_HOOK_USAGE = "usage: diffctx hook {pretooluse [--gate] | posttooluse | posttoolusefailure} < event.json"


def _run_hook(argv: list[str]) -> NoReturn:
    # Claude Code's contract, as in the native binary: exit 0 with the JSON
    # answer or nothing. A non-zero exit blocks the agent's tool call, so
    # everything past argument parsing is silence on failure.
    event, flags = (argv[0], argv[1:]) if argv else ("", [])
    if event not in ("pretooluse", "posttooluse", "posttoolusefailure") or any(f != "--gate" for f in flags):
        _exit_usage_error(_HOOK_USAGE)
    if flags and event != "pretooluse":
        _exit_usage_error(_HOOK_USAGE)
    try:
        from ._diffctx import hook_respond

        payload = sys.stdin.buffer.read().decode("utf-8", "replace")
        answer = hook_respond(event, payload, bool(flags))
        if answer:
            # Claude Code reads UTF-8; Windows' default stdout is cp1252, which
            # mangles the answer's dashes and cannot encode some of it at all.
            sys.stdout.buffer.write((answer + "\n").encode("utf-8"))
            sys.stdout.buffer.flush()
    except Exception:  # noqa: S110 -- a hook never fails the command it follows
        pass
    raise SystemExit(0)


def _run_mcp_server() -> None:
    # MCP clients that resolve the executable from the published package name
    # land on this entry point rather than diffctx-mcp; without this branch they
    # would start a tree-mapping run and flood the transport with the whole
    # working directory instead of speaking the protocol.
    # The hint is for someone at a terminal; an MCP client pipes stdin, and
    # the warning landed in its server log as an error on every start in a
    # repository with an mcp/ directory.
    if Path("mcp").is_dir() and sys.stdin.isatty():
        _warn("'mcp' is the subcommand; to map the directory ./mcp, run: diffctx ./mcp")

    from .mcp.launch import main as mcp_main

    sys.argv = [f"{_current_prog} mcp", *sys.argv[2:]]
    mcp_main(prog=f"{_current_prog} mcp")


DEFAULT_IGNORES_HELP = """
Built-in ignored patterns (disable with --no-default-ignores; project .gitignore
and .diffctx/ignore always apply unless --no-ignores is given):
  .git/, .svn/, .hg/    Version control directories
  __pycache__/, *.py[cod], *.so, venv/, .venv/, .tox/, .nox/  Python
  node_modules/, .npm/  JavaScript/Node
  package-lock.json, yarn.lock, pnpm-lock.yaml  JS lock files
  Pipfile.lock, poetry.lock, Cargo.lock, Gemfile.lock  Other lock files
  target/, .gradle/     Java/Maven/Gradle
  bin/, obj/            .NET
  vendor/               Go/PHP
  dist/, build/, out/   Generic build output
  .*_cache/             All cache dirs (.pytest_cache, .mypy_cache, etc.)
  .idea/, .vscode/      IDE configurations
  .DS_Store, Thumbs.db  OS-specific files
  tree.{yaml,json,md,txt}  Default output files (auto-ignored in tree mode only;
                        --diff reports a saved tree.md like any other change)

Ignore files (hierarchical, like git):
  .gitignore            Standard git ignore patterns
  .diffctx/ignore       diffctx-specific patterns

Whitelist files (auto-discovered):
  .diffctx/whitelist    Include-only filter

Examples:
  diffctx .                    Map current directory to Markdown
  diffctx /path/to/project     Map a specific directory
  diffctx . -f json            Output as JSON
  diffctx . --save             Save as tree.md
  diffctx . --diff             Context for uncommitted changes
  diffctx . --diff HEAD~1      Context for the last commit
  diffctx . --diff 24h         Context for everything changed in the last 24 hours
  diffctx . --diff 8d          Same, over the last 8 days (also 90s, 10min, 1h30m, 2w)
  diffctx . --diff HEAD~1 --with-raw-diff   Raw patch + selected context in one file
  diffctx . -c                 Copy output to clipboard
  diffctx . --no-content       Structure only, no file contents
  diffctx graph .              Build the project dependency graph (see: diffctx graph --help)
  diffctx graph . --summary    Print graph stats (cycles, hotspots, coupling)

Output routing:
  Default:      stdout
  -o FILE:      write to FILE (format inferred from extension unless -f is given)
  -o -:         force stdout
  --save:       write to tree.{ext} (tree.md by default; extension follows -f)
  -c:           copy to clipboard, suppress stdout
  -c -o FILE:   copy to clipboard AND write to FILE

Token counting (--budget, and the summary line on stderr):
  Every count comes from tiktoken's o200k_base encoder (the GPT-4o/GPT-4.1
  family). It is exact for those models only. Claude, Gemini, Llama and other
  families use different tokenizers, so their counts differ from the number
  printed here — usually by single-digit to low-double-digit percent, in either
  direction. Treat --budget as an upper bound in o200k tokens and leave
  headroom (e.g. --budget 28000 for a 32k target) when the consumer is not an
  OpenAI model. The budget covers the whole artifact, not only the fragments:
  the change summary (commit message, changed/deleted/renamed/lockfile/ignored
  lists) is charged against it first and the selection spends the remainder.
  A budget smaller than that summary therefore yields the summary alone —
  a changed path is never dropped to fit, because a reader who cannot see what
  changed is worse off than one who is over budget. (--mode impact is the one
  exception: when its cap binds it names the first 24 changed files and counts
  the rest, so a long file list never costs a caller its place in the answer.)
  There is no --tokenizer flag; o200k_base is pinned so results stay
  reproducible against the published evaluation.
  --with-raw-diff output is NOT charged to --budget, but IS included in the
  stderr token summary, which always reports the real size of what was written.

Exit codes:
  0  success, including a partial artifact stopped at --timeout and a
     deletion/rename/lockfile-only diff
  1  runtime error (missing or unreadable path, write failure)
  2  usage error (unknown flag, invalid value, a malformed duration such as
     1.5h, a malformed range or unknown revision, or a tree-mode flag given
     with --diff or graph)
  3  environment error (git missing, not a repository, bare or shallow clone
     missing the revision, no commits yet)
  4  --diff produced no semantic context (clean tree, everything filtered;
     pack also: binary-only); the output is still written
  124  --diff ran 30 s past --timeout without stopping cooperatively
  130  interrupted (Ctrl-C)
  141  broken pipe (e.g. piping into head)
"""


def _build_shared_parser() -> argparse.ArgumentParser:
    shared = argparse.ArgumentParser(add_help=False)
    shared.add_argument(
        "-o", "--output-file", default=None, metavar="FILE", help="Write output to FILE instead of stdout ('-' forces stdout)"
    )
    shared.add_argument(
        "-i",
        "--ignore",
        default=None,
        metavar="FILE",
        help="Tree mode only: custom ignore file (bare names also resolve inside .diffctx/); refused with --diff and graph",
    )
    shared.add_argument(
        "-w",
        "--whitelist",
        default=None,
        metavar="FILE",
        help="Tree mode only: whitelist file, only matching files are included (bare names also resolve inside .diffctx/); refused with --diff and graph",
    )
    shared.add_argument(
        "--no-default-ignores",
        action="store_true",
        help="Tree mode only: disable built-in ignore patterns; project .gitignore and .diffctx/ignore still apply (see --no-ignores); refused with --diff and graph",
    )
    shared.add_argument(
        "-c",
        "--copy",
        action="store_true",
        help="Copy to clipboard instead of printing to stdout (combine with -o to also write a file)",
    )
    shared.add_argument(
        "-q",
        "--quiet",
        action="store_true",
        help="Suppress status messages (token summary, save/copy confirmations); overrides --log-level",
    )
    shared.add_argument(
        "--log-level",
        choices=["error", "warning", "info", "debug"],
        default="error",
        help="Log level (default: error)",
    )
    return shared


def _build_graph_parser(prog: str = "diffctx graph") -> argparse.ArgumentParser:
    graph_parser = argparse.ArgumentParser(
        prog=prog,
        description="Build and analyze the project dependency graph",
        formatter_class=argparse.RawDescriptionHelpFormatter,
        parents=[_build_shared_parser()],
    )
    graph_parser.add_argument("directory", nargs="?", default=".", help="The directory to analyze")
    graph_parser.add_argument(
        "-f",
        "--format",
        choices=["mermaid", "json", "graphml"],
        default=_UNSET,
        help="Graph output format (default: mermaid)",
    )
    graph_parser.add_argument(
        "--summary",
        action="store_true",
        help="Print graph statistics instead of the graph (cycles, hotspots, coupling); -f is ignored",
    )
    graph_parser.add_argument(
        "--level",
        choices=["fragment", "file", "directory"],
        default=_UNSET,
        help="Node granularity: directory, file, or fragment = function/class-level block (default: directory for mermaid, fragment for -f json/graphml and the --summary counts)",
    )
    return graph_parser


def _build_main_parser(prog: str = "diffctx", version: str = _BUILD_LABEL) -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog=prog,
        description=(
            "Generate a structured representation of a directory tree (Markdown, YAML, JSON, or text). "
            "Supports diff context mode (--diff) for intelligent code change analysis.\n\n"
            "Subcommands:\n"
            "  graph    Build and analyze the project dependency graph\n"
            "  mcp      Run the MCP server over stdio (same as diffctx-mcp; needs the [mcp] extra)"
        ),
        epilog=DEFAULT_IGNORES_HELP,
        formatter_class=argparse.RawDescriptionHelpFormatter,
        parents=[_build_shared_parser()],
    )

    parser.add_argument("-v", "--version", action="version", version=f"%(prog)s {version}")
    parser.add_argument(
        "paths",
        nargs="*",
        default=[],
        help="Directories, files, or glob patterns to analyze; with --diff, those inside the first limit the review",
    )
    parser.add_argument(
        "-f",
        "--format",
        choices=["yaml", "json", "txt", "md"],
        default=_UNSET,
        help="Output format (default: md; inferred from the -o FILE extension when omitted)",
    )
    parser.add_argument(
        "--save",
        action="store_true",
        help="Save output to tree.{ext} in the current directory (tree.md by default; extension follows -f)",
    )
    parser.add_argument(
        "--no-ignores",
        action="store_true",
        help="Tree mode only: disable all ignore rules: built-in patterns, project .gitignore, and .diffctx/ignore (a custom -i file still applies); refused with --diff and --symbol",
    )
    parser.add_argument(
        "--max-depth", type=int, default=None, metavar="N", help="Tree mode only: maximum traversal depth (default: unlimited)"
    )
    parser.add_argument("--no-content", action="store_true", help="Skip file contents (structure only)")
    parser.add_argument(
        "--max-file-bytes",
        type=int,
        default=_UNSET,
        metavar="N",
        help=f"Tree mode only: omit content of files larger than N bytes (default: {DEFAULT_MAX_FILE_BYTES // 1024} KB). Use --no-file-size-limit to include all.",
    )
    parser.add_argument(
        "--no-file-size-limit",
        action="store_true",
        help="Tree mode only: include all files regardless of size",
    )

    diff_group = parser.add_argument_group("diff context mode")
    diff_group.add_argument(
        "--diff",
        dest="diff_range",
        nargs="?",
        const=_DIFF_SENTINEL,
        default=None,
        metavar="RANGE",
        help=(
            "Git diff range (e.g., HEAD~1..HEAD, main..feature; A..B is what B changed since it "
            "forked from A) or a duration window ending now "
            "(24h, 8d, 90min, 1h30m, 2w — units s/m/h/d/w), which covers the commits inside the "
            "window plus the uncommitted work on top. 'staged' (or --diff=--cached) analyses the "
            "index alone, captured once. Bare --diff shows uncommitted changes (working tree vs HEAD)."
        ),
    )
    diff_group.add_argument("--staged", "--cached", dest="staged", action="store_true", help=argparse.SUPPRESS)
    diff_group.add_argument(
        "--budget",
        type=int,
        default=_UNSET,
        metavar="TOKENS",
        help=(
            "Token budget in o200k_base tokens (tiktoken, GPT-4o family — other model families "
            "tokenize differently, so leave headroom; see 'Token counting' below): "
            "omit = auto (default: 3x the change's core, clamped to 8000-48000, so a wide diff sits at the "
            "ceiling), N = cap on the whole artifact (change summary charged first), -1 = unlimited, "
            "0 = strict-zero floor (empty selection; use --full for changed files only). With --mode impact, N caps the answer, which never goes below the least it can truthfully say (a caller may remain at 0) and names the budget that shows more"
        ),
    )
    diff_group.add_argument(
        "--unfold",
        action="store_true",
        default=False,
        help=(
            "Impact mode: list every row of a changed definition, each marked with the rule of the "
            "folding table that would fold it, instead of counting the rows the change cannot have "
            "affected in one line each"
        ),
    )
    diff_group.add_argument(
        "--overflow",
        action="store_true",
        default=False,
        help=(
            "Locate mode: list the ranked candidates the budget left out (up to 50, without bodies, "
            "charged to the budget); their count is always stated"
        ),
    )
    diff_group.add_argument(
        "--alpha",
        type=float,
        default=_UNSET,
        metavar="FLOAT",
        help=(
            "With --scoring ppr: how far from the change context is gathered, 0-1 exclusive "
            f"(default: {_DEFAULT_ALPHA:.2f}); higher reaches further, lower stays closer"
        ),
    )
    diff_group.add_argument(
        "--tau",
        type=float,
        default=_UNSET,
        metavar="FLOAT",
        help=(
            f"How relevant a piece of code must be to be shown in full, >= 0 (default: {_DEFAULT_TAU:g}); "
            "a less relevant one is cut to its signature or dropped. "
            "Higher = leaner output, lower = more surrounding code"
        ),
    )
    diff_group.add_argument(
        "--scoring",
        choices=_SCORING_CHOICES,
        default=_UNSET,
        help=(
            "How related code is ranked: ego = structural neighbors of the change (default); "
            "ppr = graph-wide relevance, for far-reaching changes; "
            "bm25 = lexical similarity, for sparse cross-file structure; "
            "rrf = ego and bm25 merged by rank; "
            "pit = the same merged by score"
        ),
    )
    diff_group.add_argument(
        "--symbol",
        default=None,
        metavar="NAME",
        help=(
            "Impact without a diff: where NAME (or PATH:NAME) is defined, who calls it, "
            "and the tests that reach each caller. Implies --mode impact"
        ),
    )
    diff_group.add_argument(
        "--mode",
        choices=["pack", "locate", "impact"],
        default=_UNSET,
        help=(
            "Output mode: pack = context with source bodies (default); "
            "locate = ranked navigation list with provenance reasons, JSON only "
            "(diffctx.locate.v2; -f is ignored); "
            "impact = callers outside the diff, the tests guarding them and "
            "cross-commit overlap, under 2k tokens (text by default, diffctx.impact.v2 JSON with -f json)"
        ),
    )
    diff_group.add_argument(
        "--timeout",
        type=int,
        default=_UNSET,
        metavar="SECONDS",
        help=(
            f"Wall-clock deadline for --diff analysis (default: {_DEFAULT_TIMEOUT}); "
            "on expiry the run stops cooperatively and emits a partial artifact whose "
            "coverage block names the limit (exit 0); 124 is the watchdog 30 s later, "
            "for a phase that could not stop"
        ),
    )
    diff_group.add_argument(
        "--full",
        action="store_true",
        default=False,
        help="Include every fragment of the changed files and nothing else — no related-code context (ignores --budget/--tau/--alpha/--scoring)",
    )
    diff_group.add_argument(
        "--with-raw-diff",
        action="store_true",
        default=False,
        help=(
            "Also embed the raw unified diff (git's own +/- text) ahead of the selected fragments. "
            "Additive only: selection is unchanged, and the diff does NOT count against --budget "
            "(the stderr token summary counts it, reporting the real output size). "
            "Lock-file, ignored, and secret-like sections stay omitted. Pack mode only"
        ),
    )
    return parser


def _flags_given(args: argparse.Namespace, *dests: str) -> list[str]:
    # Identity, not equality: `--budget 0` and `--alpha 0.0` are given.
    return [
        f"--{dest.replace('_', '-')}"
        for dest in dests
        if all(getattr(args, dest) is not unset for unset in (_UNSET, None, False))
    ]


def _refuse_diff_only_flags(args: argparse.Namespace) -> None:
    # Ignoring one of these does not trim the answer, it swaps it: the run maps
    # the whole tree (hundreds of thousands of lines) for a caller who asked
    # for a change's context (gh#908).
    if args.diff_range or args.symbol:
        return
    used = _flags_given(args, "budget", "alpha", "tau", "full", "with_raw_diff", "scoring", "mode", "timeout")
    if used:
        _exit_usage_error(
            f"{', '.join(used)} {'applies' if len(used) == 1 else 'apply'} only with --diff [RANGE] or --symbol NAME; "
            "without either this run would map the whole tree. Add --diff (bare --diff reviews the uncommitted work)"
        )


def _refuse_tree_only_flags(args: argparse.Namespace, flag: str) -> None:
    used = _flags_given(args, "max_depth", "max_file_bytes", "no_file_size_limit")
    if used:
        _exit_usage_error(f"{', '.join(used)} {'is' if len(used) == 1 else 'are'} tree-mode only and not supported with {flag}")


def _refuse_path_spec_flags(args: argparse.Namespace, mode: str) -> None:
    # Neither --diff nor graph applies a custom path-spec layer; accepting the
    # flag would let `-i secrets.ignore` pass while the exclusion never took
    # effect (project .gitignore and .diffctx/ignore rules do still apply).
    for flag, given in (
        ("-i/--ignore", args.ignore is not None),
        ("-w/--whitelist", args.whitelist is not None),
        ("--no-default-ignores", args.no_default_ignores),
    ):
        if given:
            _exit_usage_error(
                f"{flag} is not supported with {mode} (project .gitignore and .diffctx/ignore still apply); "
                "rerun without it, or without --diff to use it in tree-mapping mode"
            )


def _warn_quiet_log_level_conflict(args: argparse.Namespace) -> None:
    if args.quiet and args.log_level != "error":
        _warn(f"--log-level {args.log_level} ignored with -q")


def _build_graph_parsed_args(args: argparse.Namespace) -> ParsedArgs:
    root_dir = _resolve_root_dir(args.directory)
    _refuse_path_spec_flags(args, "graph")
    graph_format = _resolve_format(args.format, args.output_file, _GRAPH_FORMAT_BY_EXTENSION, "mermaid")
    graph_level = "directory" if args.level is _UNSET else args.level
    if args.summary and args.format is not _UNSET:
        _warn(f"-f {graph_format} ignored with --summary")
    _warn_quiet_log_level_conflict(args)
    output_file_path, force_stdout = _resolve_output_file(args.output_file, False, graph_format)
    verbosity = "error" if args.quiet else args.log_level

    return ParsedArgs(
        root_dir=root_dir,
        ignore_file=None,
        whitelist_file=None,
        output_file=output_file_path,
        no_default_ignores=args.no_default_ignores,
        verbosity=verbosity,
        output_format="yaml",
        max_depth=None,
        no_content=False,
        max_file_bytes=None,
        copy=args.copy,
        force_stdout=force_stdout,
        quiet=args.quiet,
        command="graph",
        graph=GraphArgs(
            format=graph_format,
            summary=args.summary,
            level=graph_level,
            export_level="fragment" if args.level is _UNSET else args.level,
        ),
    )


def _warn_full_selection_conflict(args: argparse.Namespace) -> None:
    if not (args.diff_range and args.full):
        return
    ignored = [
        name
        for name, value in (("--budget", args.budget), ("--alpha", args.alpha), ("--tau", args.tau), ("--scoring", args.scoring))
        if value is not _UNSET
    ]
    if ignored:
        _warn(f"selection flags ignored with --full: {', '.join(ignored)}")


def _resolve_max_file_bytes(args: argparse.Namespace) -> int | None:
    explicit = args.max_file_bytes is not _UNSET
    value = DEFAULT_MAX_FILE_BYTES if not explicit else args.max_file_bytes
    if explicit and args.no_file_size_limit:
        _warn("--max-file-bytes ignored with --no-file-size-limit")
    if explicit and args.no_content:
        _warn("--max-file-bytes has no effect with --no-content")
    return _validate_max_file_bytes(value, args.no_file_size_limit)


def _resolve_anchor(args: argparse.Namespace) -> tuple[str | None, str]:
    mode = "pack" if args.mode is _UNSET else args.mode
    if args.staged:
        if args.diff_range not in (None, _DIFF_SENTINEL, "staged", "--cached"):
            _exit_usage_error(f"--staged reads the index alone; it cannot be combined with --diff {args.diff_range}")
        args.diff_range = "staged"
    diff_range = "HEAD" if args.diff_range == _DIFF_SENTINEL else args.diff_range
    if diff_range is not None and not diff_range.strip():
        _exit_usage_error("--diff requires a non-empty range")
    if args.symbol is None:
        return diff_range, mode
    if diff_range is not None:
        _exit_usage_error("--symbol and --diff are exclusive: --symbol needs no change to anchor on")
    if args.mode is not _UNSET and mode != "impact":
        _exit_usage_error("--symbol answers in --mode impact")
    return None, "impact"


def _refuse_tree_flags_for(args: argparse.Namespace, flag: str) -> None:
    if args.no_ignores:
        _exit_usage_error(f"--no-ignores is not supported with {flag} (git's own ignore rules always apply in diff mode)")
    _refuse_path_spec_flags(args, flag)
    _refuse_tree_only_flags(args, flag)


def _resolve_diff_params(args: argparse.Namespace) -> tuple[str | None, int | None, float, float | None, str, int, str]:
    budget = None if args.budget is _UNSET else args.budget
    alpha = _DEFAULT_ALPHA if args.alpha is _UNSET else args.alpha
    tau = None if args.tau is _UNSET else args.tau
    scoring = _DEFAULT_SCORING if args.scoring is _UNSET else args.scoring
    timeout = _DEFAULT_TIMEOUT if args.timeout is _UNSET else args.timeout
    diff_range, mode = _resolve_anchor(args)
    _validate_budget(budget)
    _validate_alpha(alpha)
    _validate_tau(tau)
    _validate_timeout(timeout)
    _refuse_diff_only_flags(args)
    _warn_full_selection_conflict(args)
    if diff_range and not args.full and args.alpha is not _UNSET and scoring != "ppr":
        _warn(f"--alpha only affects --scoring ppr (current scoring: {scoring}); value ignored")
    if diff_range:
        _refuse_tree_flags_for(args, "--diff")
    elif args.symbol is not None:
        _refuse_tree_flags_for(args, "--symbol")
    _validate_locate_mode(args, mode)
    return diff_range, budget, alpha, tau, scoring, timeout, mode


def _validate_locate_mode(args: argparse.Namespace, mode: str) -> None:
    if args.overflow and mode != "locate":
        _exit_usage_error("--overflow applies to --mode locate only")
    if mode == "impact":
        if args.full:
            _exit_usage_error("--mode impact is incompatible with --full (impact walks the graph; --full bypasses it)")
        if args.with_raw_diff:
            _exit_usage_error("--mode impact emits no source; --with-raw-diff applies to pack mode only")
        resolved = _resolve_format(args.format, args.output_file)
        if resolved not in ("json", "md", "txt"):
            _exit_usage_error(f"-f {resolved} is not available with --mode impact (json or md)")
        return
    if mode != "locate":
        return
    if args.full:
        _exit_usage_error("--mode locate is incompatible with --full (locate ranks the selection; --full bypasses it)")
    if args.with_raw_diff:
        _exit_usage_error("--mode locate emits no source; --with-raw-diff applies to pack mode only")
    if args.format is not _UNSET:
        _warn(f"-f {args.format} ignored with --mode locate (locate emits diffctx.locate.v2 JSON)")
    inferred = _infer_format_from_output_file(args.output_file)
    if inferred and inferred != "json":
        _warn(f"the '{args.output_file}' extension says {inferred}, but --mode locate writes diffctx.locate.v2 JSON")


def _build_tree_parsed_args(args: argparse.Namespace) -> ParsedArgs:
    _validate_max_depth(args.max_depth)
    max_file_bytes = _resolve_max_file_bytes(args)
    diff_range, budget, alpha, tau, scoring, timeout, mode = _resolve_diff_params(args)
    _warn_quiet_log_level_conflict(args)

    dirs, files = _expand_paths(args.paths)
    # `diffctx . --diff -- pkg`: the first path names the repository, and what
    # lies inside it limits the review, as in `git diff -- pkg`.
    inside = [*dirs[1:], *files]
    is_review = diff_range is not None or args.symbol is not None
    limited = is_review and bool(dirs) and bool(inside) and all(p.is_relative_to(dirs[0]) for p in inside)
    repository, limits = (dirs[:1], dirs[1:]) if limited else ([], dirs)
    dirs = _drop_nested_dirs(limits)
    # Only files named: the root is where THEY live. Defaulting to the cwd
    # resolved ignore/whitelist files and relative paths against a directory
    # the caller never mentioned.
    root_dir = (repository or dirs)[0] if repository or dirs else _common_parent(files)
    extra_dirs = dirs or None
    extra_files = files or None

    output_format = _resolve_format(args.format, args.output_file)
    # Impact's text is its md (fj#289): `-o out.txt` writes it rather than exiting 2.
    if mode == "impact" and output_format == "txt":
        output_format = "md"
    output_file, force_stdout = _resolve_output_file(args.output_file, args.save, output_format)
    ignore_file = _resolve_ignore_file(args.ignore, root_dir)
    whitelist_file = _resolve_whitelist_file(args.whitelist, root_dir)
    verbosity = "error" if args.quiet else args.log_level

    return ParsedArgs(
        root_dir=root_dir,
        ignore_file=ignore_file,
        whitelist_file=whitelist_file,
        output_file=output_file,
        no_default_ignores=args.no_default_ignores,
        verbosity=verbosity,
        output_format=output_format,
        max_depth=args.max_depth,
        no_content=args.no_content,
        max_file_bytes=max_file_bytes,
        copy=args.copy,
        force_stdout=force_stdout,
        quiet=args.quiet,
        no_ignores=args.no_ignores,
        diff_range=diff_range,
        symbol=args.symbol,
        budget=budget,
        unfold=args.unfold,
        overflow=args.overflow,
        alpha=alpha,
        tau=tau,
        scoring=scoring,
        timeout=timeout,
        full_diff=args.full,
        with_raw_diff=args.with_raw_diff,
        mode=mode,
        extra_dirs=extra_dirs,
        extra_files=extra_files,
        no_explicit_paths=not args.paths,
    )


def _canonical_spellings(argv: list[str]) -> list[str]:
    spelled: list[str] = []
    for index, token in enumerate(argv):
        if token == "--":  # noqa: S105
            return [*spelled, *argv[index:]]
        name, equals, value = token.partition("=")
        if name in _REMOVED_SPELLINGS:
            _exit_usage_error(f"{name} was removed in 2.0.0; use {_REMOVED_SPELLINGS[name]} (MIGRATION.md)")
        spelled.append(f"{_MCP_SPELLINGS[name]}{equals}{value}" if name in _MCP_SPELLINGS else token)
    return spelled


def parse_args(argv: list[str] | None = None, *, prog: str = "diffctx", version: str = _BUILD_LABEL) -> ParsedArgs:
    global _current_prog
    _current_prog = prog
    raw_args = sys.argv[1:] if argv is None else argv

    if raw_args and raw_args[0] == "graph":
        if Path("graph").is_dir():
            _warn("'graph' is the subcommand; to map the directory ./graph, run: diffctx ./graph")
        args = _build_graph_parser(prog=f"{prog} graph").parse_args(raw_args[1:])
        return _build_graph_parsed_args(args)

    args = _build_main_parser(prog=prog, version=version).parse_intermixed_args(_canonical_spellings(raw_args))
    return _build_tree_parsed_args(args)
