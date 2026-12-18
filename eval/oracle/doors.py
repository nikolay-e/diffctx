"""Door parity: one public corpus case asked through every door and every spelling of the repository path.

A door is a way into the engine that a user or an agent really takes, installed the way it ships:

- `wheel`: the console script of the PyPI package (`diffctx`, argparse and the PyO3 module);
- `rust`: the Rust binary of the release assets;
- `mcp`: the wheel's MCP server (`diffctx-mcp`), the `diffctx_context` tool over stdio;
- `hook`: `diffctx hook posttooluse`, fed the event Claude Code sends after a git diff or a search for a name.

A spelling is how the repository is named: `.`, an absolute path, a relative path from the parent, `..` from a
subdirectory, a linked worktree, a path with spaces and non-ASCII letters (absolute and as `.`), a path with non-ASCII letters only (absolute). Every cell of
door x spelling must answer what the reference cell (the Rust binary, `.`) answers; the hook is held to the claims it
makes (its headline and the definitions it names), because its text is capped by design.

    python doors.py sweep --cases tests/cases --shard 0/20 --out out/ --rust BIN --wheel-bin BIN --mcp-bin BIN
    python doors.py merge out-dir...   # joins the counts of the shards
"""

from __future__ import annotations

import argparse
import json
import os
import queue
import re
import shutil
import subprocess
import sys
import tempfile
import threading
from collections import Counter, defaultdict
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass, field
from pathlib import Path

DOORS = ("rust", "wheel", "mcp", "hook")
REFERENCE_SPELLING = "dot"
SPELLINGS = ("dot", "abs", "parent", "subdir-up", "worktree", "spaces-abs", "spaces-dot", "unicode-abs")
CELL_TIMEOUT = 120
PACK_BUDGET = "8000"
FIXED_DATE = "2026-01-01T00:00:00Z"
SPACED = ("with spaces", "ünï cöde")
UNICODE = ("ünïcödé",)
EXAMPLES_PER_KEY = 3
DIFF_LINES = 12


@dataclass
class Case:
    path: str
    name: str
    mode: str  # pack, impact or symbol
    initial: dict[str, str]
    changed: dict[str, str]
    deleted: list[str]
    renamed: dict[str, str]
    untracked: dict[str, str]
    worktree: bool
    message: str
    symbol: str
    args: list[str]
    env: dict[str, str]
    garbage: bool


def load_case(path: Path, root: Path) -> Case:
    import yaml

    doc = yaml.safe_load(path.read_text(encoding="utf-8"))
    repo, query = doc.get("repo") or {}, doc.get("query") or {}
    return Case(
        path=path.relative_to(root).as_posix(),
        name=doc["name"],
        mode=doc.get("mode") or "pack",
        initial=repo.get("initial_files") or {},
        changed=repo.get("changed_files") or {},
        deleted=repo.get("deleted_files") or [],
        renamed=repo.get("renamed_files") or {},
        untracked=repo.get("untracked_files") or {},
        worktree=bool(repo.get("worktree")),
        message=repo.get("commit_message") or "Change",
        symbol=query.get("symbol") or "",
        args=[str(a) for a in query.get("args") or []],
        env={str(k): str(v) for k, v in (query.get("env") or {}).items()},
        garbage=bool((doc.get("fixtures") or {}).get("auto_garbage")),
    )


def load_shard(cases: Path, shard: tuple[int, int], limit: int | None = None) -> list[Case]:
    index, count = shard
    files = sorted(cases.rglob("*.yaml"))[index::count]
    return [load_case(f, cases) for f in files[:limit]]


# ---- the repository ----


def git_env() -> dict[str, str]:
    return {
        "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
        "HOME": "/nonexistent",
        "GIT_CONFIG_GLOBAL": os.devnull,
        "GIT_CONFIG_NOSYSTEM": "1",
        "GIT_TERMINAL_PROMPT": "0",
        "GIT_AUTHOR_NAME": "test",
        "GIT_AUTHOR_EMAIL": "test@example.com",
        "GIT_COMMITTER_NAME": "test",
        "GIT_COMMITTER_EMAIL": "test@example.com",
        "GIT_AUTHOR_DATE": FIXED_DATE,
        "GIT_COMMITTER_DATE": FIXED_DATE,
        "LC_ALL": "C",
    }


def git(repo: Path, *args: str) -> str:
    done = subprocess.run(["git", *args], cwd=repo, env=git_env(), capture_output=True, text=True, check=False)
    if done.returncode != 0:
        raise RuntimeError(f"git {' '.join(args)}: {done.stderr.strip()}")
    return done.stdout


def write_files(repo: Path, files: dict[str, str]) -> None:
    for rel, content in files.items():
        target = repo / rel
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(content, encoding="utf-8", newline="")


def materialize(case: Case, parent: Path) -> Path:
    """The case's repository at `parent/repo`, the way the corpus runners plant it; the same bytes and dates on
    every call, so two placements of one case carry the same commit ids."""
    repo = parent / "repo"
    repo.mkdir(parents=True)
    git(repo, "init", "-q", "-b", "main")
    git(repo, "config", "commit.gpgsign", "false")
    write_files(repo, case.initial)
    git(repo, "add", "-A")
    git(repo, "commit", "-q", "-m", "Initial commit", "--allow-empty")
    for source, target in case.renamed.items():
        (repo / target).parent.mkdir(parents=True, exist_ok=True)
        (repo / source).rename(repo / target)
    write_files(repo, case.changed)
    for rel in case.deleted:
        (repo / rel).unlink()
    if not case.worktree:
        git(repo, "add", "-A")
        git(repo, "commit", "-q", "-m", case.message, "--allow-empty")
    write_files(repo, case.untracked)
    return repo


def a_subdirectory(repo: Path) -> Path | None:
    """The shallowest directory holding a tracked file, first by name."""
    listed = git(repo, "ls-files", "-z").split("\0")
    dirs = sorted({Path(p).parent for p in listed if p and Path(p).parent != Path(".")}, key=lambda d: (len(d.parts), str(d)))
    return dirs[0] if dirs else None


@dataclass
class Placed:
    """Where one case lives: the plain place, the spaced and non-ASCII place, a linked worktree."""

    plain: Path
    spaced: Path
    unicode: Path
    linked: Path | None
    elsewhere: Path
    subdir: Path | None


def place(case: Case, work: Path) -> Placed:
    plain = materialize(case, work / "plain")
    spaced = materialize(case, work.joinpath("spaced", *SPACED))
    unicode = materialize(case, work.joinpath("unicode", *UNICODE))
    linked = None
    if not case.worktree and not case.untracked:
        linked = work / "linked" / "repo"
        git(plain, "worktree", "add", "-q", "--detach", str(linked), "HEAD")
    elsewhere = work / "elsewhere"
    elsewhere.mkdir()
    return Placed(plain, spaced, unicode, linked, elsewhere, a_subdirectory(plain))


@dataclass
class Spelled:
    cwd: Path
    path: str
    root: Path


def spell(spelling: str, placed: Placed) -> Spelled | None:
    plain, spaced = placed.plain, placed.spaced
    match spelling:
        case "dot":
            return Spelled(plain, ".", plain)
        case "abs":
            return Spelled(placed.elsewhere, str(plain), plain)
        case "parent":
            return Spelled(plain.parent, plain.name, plain)
        case "subdir-up":
            if placed.subdir is None:
                return None
            return Spelled(plain / placed.subdir, "/".join([".."] * len(placed.subdir.parts)), plain)
        case "worktree":
            return Spelled(placed.linked, ".", placed.linked) if placed.linked else None
        case "spaces-abs":
            return Spelled(placed.elsewhere, str(spaced), spaced)
        case "spaces-dot":
            return Spelled(spaced, ".", spaced)
        case "unicode-abs":
            return Spelled(placed.elsewhere, str(placed.unicode), placed.unicode)
    raise ValueError(spelling)


# ---- the question ----


@dataclass
class Question:
    qid: str
    kind: str  # impact, symbol, pack
    fmt: str  # md or json
    diff: str  # the range, or "" for a symbol
    symbol: str
    budget: str
    doors: tuple[str, ...]


def questions(case: Case) -> list[Question]:
    diff = "HEAD" if case.worktree else "HEAD~1..HEAD"
    if case.mode == "symbol":
        return [Question("symbol-md", "symbol", "md", "", case.symbol, "", DOORS)]
    if case.mode == "impact":
        return [Question("impact-md", "impact", "md", diff, "", "", ("rust", "wheel", "mcp"))]
    return [
        Question("pack-json", "pack", "json", diff, "", PACK_BUDGET, ("rust", "wheel")),
        Question("pack-md", "pack", "md", diff, "", PACK_BUDGET, ("wheel", "mcp")),
    ]


@dataclass
class Cell:
    code: int  # 0 answered, EMPTY_STATUS the empty answer, otherwise a refusal or failure
    out: str
    err: str = ""


def cli_arguments(q: Question, spelled: Spelled, extra: list[str]) -> list[str]:
    args = [spelled.path]
    args += ["--symbol", q.symbol] if q.kind == "symbol" else ["--diff", q.diff]
    if q.kind == "impact":
        args += ["--mode", "impact"]
    if q.budget:
        args += ["--budget", q.budget]
    return [*args, "-f", q.fmt, "-q", *extra]


def run_cli(binary: str, q: Question, spelled: Spelled, case: Case, cache: Path) -> Cell:
    env = {**os.environ, **case.env, "DIFFCTX_CACHE_DIR": str(cache), "NO_COLOR": "1"}
    env.pop("DIFFCTX_HOOK_BIN", None)
    try:
        done = subprocess.run(
            [binary, *cli_arguments(q, spelled, case.args)],
            cwd=spelled.cwd,
            env=env,
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=CELL_TIMEOUT,
            check=False,
        )
    except subprocess.TimeoutExpired:
        return Cell(124, "", "timeout")
    return Cell(done.returncode, done.stdout, done.stderr)


class McpSession:
    """The server over stdio, driven with plain JSON-RPC lines: no client library, so the harness runs anywhere."""

    def __init__(self, binary: str, cwd: Path, env: dict[str, str]):
        self.proc = subprocess.Popen(
            [binary],
            cwd=cwd,
            env=env,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            text=True,
            encoding="utf-8",
        )
        self.lines: queue.Queue[str | None] = queue.Queue()
        threading.Thread(target=self._pump, daemon=True).start()
        self.sent = 0

    def _pump(self) -> None:
        assert self.proc.stdout is not None
        for line in self.proc.stdout:
            self.lines.put(line)
        self.lines.put(None)

    def send(self, message: dict) -> None:
        assert self.proc.stdin is not None
        self.proc.stdin.write(json.dumps(message) + "\n")
        self.proc.stdin.flush()

    def call(self, method: str, params: dict) -> dict:
        self.sent += 1
        self.send({"jsonrpc": "2.0", "id": self.sent, "method": method, "params": params})
        while True:
            line = self.lines.get(timeout=CELL_TIMEOUT)
            if line is None:
                raise RuntimeError("the server closed its output")
            message = json.loads(line)
            if message.get("id") == self.sent:
                return message

    def close(self) -> None:
        self.proc.kill()
        self.proc.wait()


def run_mcp(binary: str, q: Question, spelled: Spelled, case: Case, cache: Path) -> Cell:
    env = {**os.environ, **case.env, "DIFFCTX_CACHE_DIR": str(cache)}
    env.pop("DIFFCTX_HOOK_BIN", None)
    arguments: dict = {"repo_path": spelled.path}
    if q.kind == "symbol":
        arguments["symbol"] = q.symbol
    else:
        arguments |= {"diff_ref": q.diff, "mode": q.kind}
    if q.budget:
        arguments["budget_tokens"] = int(q.budget)
    session = McpSession(binary, spelled.cwd, env)
    try:
        session.call(
            "initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "doors", "version": "1"}}
        )
        session.send({"jsonrpc": "2.0", "method": "notifications/initialized"})
        reply = session.call("tools/call", {"name": "diffctx_context", "arguments": arguments})
    except (queue.Empty, RuntimeError, ValueError) as failure:
        return Cell(124, "", f"mcp: {failure}")
    finally:
        session.close()
    if "error" in reply:
        return Cell(1, "", reply["error"].get("message", ""))
    result = reply["result"]
    text = "".join(part.get("text", "") for part in result.get("content", []))
    return Cell(1 if result.get("isError") else 0, "" if result.get("isError") else text, text if result.get("isError") else "")


# ---- what an answer says ----

LATENCY = re.compile(r"(\d+(\.\d+)?)\s*(ms|s)\b")
FRAGMENT = re.compile(r"^## (`+) ?(.+?) ?\1(.*)$")
EMPTY_STATUS = 4  # docs/product/cli.md "Exit codes": the diff produced no semantic context
EMPTY_WARNING = r"(diff produced no semantic context|the range changes nothing)"


def scrub(text: str, roots: list[Path]) -> str:
    for root in roots:
        for form in {str(root), str(root.resolve())}:
            text = text.replace(form, "<ROOT>")
    return "\n".join(line.rstrip() for line in text.strip().splitlines())


def says_empty(cell: Cell) -> bool:
    """The documented empty status in each door's own words: the CLI exits `EMPTY_STATUS` with the warning on stderr;
    the MCP reply has no status, so the same warning leads it (`mcp/server.py`)."""
    if cell.code == EMPTY_STATUS:
        return re.search(EMPTY_WARNING, cell.err) is not None
    return cell.code == 0 and re.match(rf"diffctx: {EMPTY_WARNING}", cell.out) is not None


def claims(q: Question, cell: Cell, roots: list[Path]) -> tuple[str, ...]:
    """The lines an answer is held to: a refusal as one word, the empty answer as one word, a pack as its fragments,
    anything else as its text."""
    if says_empty(cell):
        return ("empty",)
    if cell.code != 0:
        return ("refused",)
    if q.fmt == "json":
        try:
            fragments = json.loads(cell.out).get("fragments", [])
        except ValueError:
            return ("not-json",)
        return tuple(sorted(f"{scrub(str(f.get('path')), roots)}:{f.get('lines')}" for f in fragments))
    lines = scrub(cell.out, roots).splitlines()
    if q.kind == "pack":
        return tuple(sorted(m.group(2) for line in lines if (m := FRAGMENT.match(line))))
    return tuple(lines)


# ---- the hook ----

HEADLINE = re.compile(r"^diffctx impact for symbol .+?: (.*)$|^diffctx impact: (.*)$")
DEFINITION = re.compile(r"^- (\S+?)::(\S+) \((\d+)-(\d+)\)")


def run_hook(binary: str, q: Question, spelled: Spelled, case: Case, cache: Path) -> Cell:
    """`diffctx hook posttooluse` after a search for the symbol under the spelled root: the one event shape that answers on a clean tree."""
    tool, tool_input = "Grep", {"pattern": q.symbol, "path": str(spelled.root)}
    event = {
        "session_id": "doors",
        "cwd": str(spelled.cwd),
        "hook_event_name": "PostToolUse",
        "tool_name": tool,
        "tool_input": tool_input,
        "tool_response": {"stdout": "", "stderr": "", "interrupted": False},
        "tool_use_id": "doors-1",
    }
    env = {**os.environ, "DIFFCTX_CACHE_DIR": str(cache)}
    env.pop("DIFFCTX_HOOK_BIN", None)
    try:
        done = subprocess.run(
            [binary, "hook", "posttooluse"],
            input=json.dumps(event),
            cwd=spelled.cwd,
            env=env,
            capture_output=True,
            text=True,
            encoding="utf-8",
            timeout=CELL_TIMEOUT,
            check=False,
        )
    except subprocess.TimeoutExpired:
        return Cell(124, "", "timeout")
    try:
        text = json.loads(done.stdout)["hookSpecificOutput"]["additionalContext"] if done.stdout.strip() else ""
    except (ValueError, KeyError, TypeError):
        text = ""
    return Cell(0 if text else 3, text, done.stderr)


def hook_claims(cell: Cell, roots: list[Path]) -> tuple[str, ...]:
    """The headline's counts and the definitions the hook names: what a capped text must still get right."""
    if cell.code != 0:
        return ("silent",)
    found = []
    for line in scrub(cell.out, roots).splitlines():
        if match := HEADLINE.match(line):
            found.append(
                "headline: " + re.sub(r", \d+ caller\(s\) without a static test link", "", match.group(1) or match.group(2))
            )
        elif match := DEFINITION.match(line):
            found.append(f"definition: {match.group(1)}::{match.group(2)}")
    return tuple(found)


# ---- one case ----


@dataclass
class Divergence:
    case: str
    mode: str
    question: str
    door: str
    spelling: str
    kind: str
    diff: list[str] = field(default_factory=list)


def classify(reference: tuple[str, ...], got: tuple[str, ...]) -> tuple[str, list[str]]:
    if reference == ("refused",) or got == ("refused",):
        return "exit", [f"reference {reference[:1]}", f"cell {got[:1]}"]
    lost = [line for line in reference if line not in got]
    extra = [line for line in got if line not in reference]
    kind = "lost" if lost and not extra else "extra" if extra and not lost else "changed"
    return kind, [*(f"- {line}" for line in lost[:DIFF_LINES]), *(f"+ {line}" for line in extra[:DIFF_LINES])]


def doors_for(q: Question, binaries: dict[str, str]) -> list[str]:
    return [door for door in q.doors if door in binaries]


def runner(door: str):
    return {"rust": run_cli, "wheel": run_cli, "mcp": run_mcp, "hook": run_hook}[door]


def sweep_case(case: Case, binaries: dict[str, str], scratch: Path) -> tuple[list[Divergence], Counter]:
    """Every door x spelling of one case against the reference cell; the counts of what ran and what was left out."""
    tally: Counter = Counter()
    found: list[Divergence] = []
    work = Path(tempfile.mkdtemp(prefix="case-", dir=scratch))
    try:
        placed = place(case, work)
        roots = [placed.plain, placed.spaced, placed.unicode, *([placed.linked] if placed.linked else [])]
        caches = iter(range(10**6))

        def ask(door: str, q: Question, spelled: Spelled) -> Cell:
            cache = work / f"cache-{next(caches)}"
            cache.mkdir()
            cell = runner(door)(binaries[door], q, spelled, case, cache)
            shutil.rmtree(cache, ignore_errors=True)
            return cell

        for q in questions(case):
            reference_door = q.doors[0]
            ref_cell = ask(reference_door, q, spell(REFERENCE_SPELLING, placed))
            if ref_cell.code == 124:
                tally["reference_timeout"] += 1
                continue
            reference = claims(q, ref_cell, roots)
            hook_reference = (
                hook_claims(ask("hook", q, spell(REFERENCE_SPELLING, placed)), roots)
                if "hook" in binaries and "hook" in q.doors
                else None
            )
            for spelling in SPELLINGS:
                spelled = spell(spelling, placed)
                if spelled is None:
                    tally[f"skipped_spelling:{spelling}"] += 1
                    continue
                for door in doors_for(q, binaries):
                    if door == "mcp" and case.args:
                        tally["skipped_mcp_options"] += 1
                        continue
                    if (door, spelling) == (reference_door, REFERENCE_SPELLING):
                        continue
                    cell = ask(door, q, spelled)
                    tally[f"cells:{door}:{spelling}"] += 1
                    if door == "hook":
                        got, want = hook_claims(cell, roots), hook_reference
                    elif cell.code == 124:
                        found.append(Divergence(case.path, case.mode, q.qid, door, spelling, "timeout", [cell.err]))
                        continue
                    else:
                        got, want = claims(q, cell, roots), reference
                    if got == want:
                        continue
                    kind, diff = classify(want or (), got)
                    found.append(Divergence(case.path, case.mode, q.qid, door, spelling, kind, diff))
        tally["cases_run"] += 1
    except RuntimeError as failure:
        tally["case_error"] += 1
        found.append(Divergence(case.path, case.mode, "-", "-", "-", "setup", [str(failure)[:300]]))
    finally:
        subprocess.run(["git", "worktree", "prune"], cwd=work / "plain" / "repo", env=git_env(), capture_output=True, check=False)
        shutil.rmtree(work, ignore_errors=True)
    return found, tally


def summarize(divergences: list[Divergence], tally: Counter) -> dict:
    by_key: dict[str, Counter] = defaultdict(Counter)
    for d in divergences:
        by_key[f"{d.door}:{d.spelling}"][d.kind] += 1
    cells = {key[len("cells:") :]: n for key, n in tally.items() if key.startswith("cells:")}
    return {
        "cases_run": tally["cases_run"],
        "cells": cells,
        "cells_total": sum(cells.values()),
        "divergent_cells": len(divergences),
        "divergences_by_door_spelling": {key: dict(counter) for key, counter in sorted(by_key.items())},
        "divergences_by_class": dict(Counter(d.kind for d in divergences)),
        "divergent_cases": len({d.case for d in divergences}),
        "left_out": {k: n for k, n in sorted(tally.items()) if not k.startswith("cells:") and k != "cases_run"},
    }


def sweep(options: argparse.Namespace) -> int:
    cases_dir = Path(options.cases).resolve()
    index, count = (int(part) for part in options.shard.split("/"))
    binaries = {
        door: path
        for door, path in (
            ("rust", options.rust),
            ("wheel", options.wheel_bin),
            ("mcp", options.mcp_bin),
            ("hook", options.hook_bin),
        )
        if path
    }
    if "rust" not in binaries:
        raise SystemExit("--rust names the reference door and is required")
    out = Path(options.out)
    out.mkdir(parents=True, exist_ok=True)
    scratch = Path(tempfile.mkdtemp(prefix="doors-"))
    cases = load_shard(cases_dir, (index, count), options.limit)
    tally: Counter = Counter()
    tally["cases_total"] = len(cases)
    found: list[Divergence] = []
    with ThreadPoolExecutor(options.jobs) as pool:
        futures = []
        for case in cases:
            if case.garbage:
                tally["skipped_garbage_fixture"] += 1
            else:
                futures.append(pool.submit(sweep_case, case, binaries, scratch))
        for future in futures:
            divergences, counts = future.result()
            found += divergences
            tally.update(counts)
    shutil.rmtree(scratch, ignore_errors=True)
    summary = {"shard": options.shard, "doors": sorted(binaries), "spellings": list(SPELLINGS), **summarize(found, tally)}
    summary["cases_total"] = tally["cases_total"]
    (out / f"counts-{index}.json").write_text(json.dumps(summary, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    with (out / f"divergences-{index}.jsonl").open("w", encoding="utf-8") as sink:
        for d in found:
            sink.write(json.dumps(d.__dict__, ensure_ascii=False) + "\n")
    print(json.dumps({k: summary[k] for k in ("cases_run", "cells_total", "divergent_cells", "divergences_by_class")}))
    return 0


def merge(options: argparse.Namespace) -> int:
    total: Counter = Counter()
    cells: Counter = Counter()
    by_key: dict[str, Counter] = defaultdict(Counter)
    by_class: Counter = Counter()
    left_out: Counter = Counter()
    examples: dict[str, list[dict]] = defaultdict(list)
    cases_with_divergence: set[str] = set()
    for directory in options.dirs:
        for counts_file in sorted(Path(directory).glob("counts-*.json")):
            data = json.loads(counts_file.read_text(encoding="utf-8"))
            total.update({k: data[k] for k in ("cases_total", "cases_run", "cells_total", "divergent_cells")})
            cells.update(data["cells"])
            by_class.update(data["divergences_by_class"])
            left_out.update(data["left_out"])
            for key, counter in data["divergences_by_door_spelling"].items():
                by_key[key].update(counter)
        for rows in sorted(Path(directory).glob("divergences-*.jsonl")):
            for line in rows.read_text(encoding="utf-8").splitlines():
                d = json.loads(line)
                cases_with_divergence.add(d["case"])
                key = f"{d['door']}:{d['spelling']}:{d['kind']}"
                if len(examples[key]) < EXAMPLES_PER_KEY:
                    examples[key].append(d)
    merged = {
        **total,
        "divergent_cases": len(cases_with_divergence),
        "cells": dict(sorted(cells.items())),
        "divergences_by_class": dict(by_class),
        "divergences_by_door_spelling": {k: dict(v) for k, v in sorted(by_key.items())},
        "left_out": dict(sorted(left_out.items())),
        "examples": examples,
    }
    sys.stdout.write(json.dumps(merged, indent=2, sort_keys=True, ensure_ascii=False) + "\n")
    return 0


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(prog="doors")
    commands = parser.add_subparsers(dest="command", required=True)
    run = commands.add_parser("sweep")
    run.add_argument("--cases", default="tests/cases")
    run.add_argument("--shard", default="0/1", help="INDEX/COUNT over the sorted case files")
    run.add_argument("--limit", type=int, help="the first N cases of the shard")
    run.add_argument("--jobs", type=int, default=2)
    run.add_argument("--out", required=True)
    run.add_argument("--rust", help="the release Rust binary: the reference door")
    run.add_argument("--wheel-bin", help="`diffctx` of the installed wheel")
    run.add_argument("--mcp-bin", help="`diffctx-mcp` of the installed wheel")
    run.add_argument("--hook-bin", help="the binary that answers `hook posttooluse` (the wheel's console script)")
    joined = commands.add_parser("merge")
    joined.add_argument("dirs", nargs="+")
    options = parser.parse_args(argv)
    return sweep(options) if options.command == "sweep" else merge(options)


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
