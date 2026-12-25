"""Measure diffctx against the SCIP oracle on sampled commits and sampled definitions.

Per commit: both snapshots are indexed, hunks become changed definitions by AST containment, SCIP gives the
relations that reach each, and diffctx's `--diff C~1..C --mode impact -f json` answer is scored per
(target, relation). Per sampled definition: `--symbol NAME -f json` against the callers at one snapshot.
A snapshot whose index failed or is incomplete excludes the commit and is counted, never scored as empty.
"""

from __future__ import annotations

import argparse
import json
import os
import random
import re
import subprocess
import sys
import tempfile
import time
from dataclasses import dataclass, field, replace
from functools import cache
from pathlib import Path

import gitrepo
from changed import ChangedDefinition, changed_definitions
from compare import (
    CONSTRUCTORS,
    absence_claims,
    compare,
    make_resolver,
    missing_definition,
    moved_payments,
    parse_answer,
    silent_loss,
    unlisted_named,
)
from corpus import Corpus, Repo, load_corpus
from delta import VARIABLE_KINDS, Delta, classify
from enclosure import uncovered
from folding import mark_folding
from indexing import CACHE, index_snapshot, keep_failure_log
from installed import require_installed_package
from model import UNCAPPED_BUDGET, Definition, Relation, without_span
from sampling import sample_commits
from scipindex import read_index
from stale import pairing, renamed_answer, still_named
from truth import Snapshot, relations_to

SCORED_STATUSES = ("modified", "added", "moved", "renamed")
RESULT_FILES = (
    "cells.jsonl",
    "absences.jsonl",
    "relations.jsonl",
    "silent_loss.jsonl",
    "commits.jsonl",
    "indexes.jsonl",
    "unmapped.jsonl",
)
RUN_FILE = "run.json"
ANSWERS = "answers"  # the engine's raw answers, one file per query: a later scoring rule re-scores them with --replay


@dataclass
class Run:
    ok: bool
    data: dict | None
    seconds: float
    error: str = ""


def diffctx_binary() -> Path:
    found = os.environ.get("DIFFCTX_BIN")
    if not found or not Path(found).is_file():
        raise SystemExit("set DIFFCTX_BIN to the diffctx under test (the installed wheel's: eval/installed-wheel.sh local)")
    return require_installed_package(Path(found))


@cache
def supports_unfold(binary: Path) -> bool:
    """Whether the engine can list the rows its folding table folds (`--unfold`): one look at its help per binary."""
    try:
        done = subprocess.run([str(binary), "--help"], capture_output=True, timeout=60, check=False)
    except (OSError, subprocess.TimeoutExpired):
        return False
    return b"--unfold" in done.stdout


def engine_arguments(binary: Path, given: tuple[str, ...], folded: bool) -> tuple[str, ...]:
    """The extra arguments of every query: the ones asked for, and `--unfold` where the engine knows it, so the answers
    hold every row the oracle judges; `folded` measures the answers the engine prints by default instead."""
    if folded or "--unfold" in given or not supports_unfold(binary):
        return given
    return (*given, "--unfold")


def run_diffctx(binary: Path, cwd: Path, args: list[str], timeout: int) -> Run:
    with tempfile.TemporaryDirectory(prefix="oracle-home-", ignore_cleanup_errors=True) as home:
        env = {"PATH": os.environ.get("PATH", "/usr/bin:/bin"), "HOME": home, "LC_ALL": "C", "GIT_CONFIG_GLOBAL": "/dev/null"}
        started = time.perf_counter()
        try:
            done = subprocess.run([str(binary), ".", *args], cwd=cwd, env=env, capture_output=True, timeout=timeout, check=False)
        except subprocess.TimeoutExpired:
            return Run(False, None, time.perf_counter() - started, "timeout")
        seconds = time.perf_counter() - started
    if done.returncode != 0:
        return Run(False, None, seconds, f"exit {done.returncode}: {done.stderr.decode(errors='replace')[-300:]}")
    try:
        return Run(True, json.loads(done.stdout), seconds)
    except json.JSONDecodeError as error:
        return Run(False, None, seconds, f"invalid json: {error}")


def budget_args(budget: int | None) -> list[str]:
    return [] if budget is None else ["--budget", str(budget)]


def answer_path(root: Path, repo: str, sha: str, label: str) -> Path:
    return root / ANSWERS / repo / f"{sha}-{re.sub(r'[^A-Za-z0-9_.-]', '_', label)}.json"


def read_rows(path: Path) -> list[dict]:
    return [json.loads(x) for x in path.read_text(encoding="utf-8").splitlines() if x.strip()] if path.exists() else []


@dataclass
class Replay:
    """A kept run read back: the answers it was given and the commits and indexes they were given for. Nothing here asks
    an engine."""

    root: Path
    commits: list[dict]
    indexes: list[dict]
    asked: set[Path] = field(default_factory=set)

    def recorded(self, repo: str) -> list[dict]:
        return [row for row in self.commits if row["repo"] == repo and "commit" in row]

    def answer(self, repo: str, sha: str, label: str) -> Run:
        """The stored answer to one query. One the run never kept is a refusal, unless the run recorded that the engine
        had none either (a timeout, an exit): that failure is replayed as it was."""
        path = answer_path(self.root, repo, sha, label)
        self.asked.add(path)
        if path.is_file():
            return Run(True, json.loads(path.read_text(encoding="utf-8")), 0.0)
        row = next((r for r in self.recorded(repo) if r["commit"] == sha), {})
        error = row.get("impact_error" if label == "impact" else "symbol_error")
        if error:
            return Run(False, None, 0.0, error)
        raise SystemExit(f"--replay: {path} is missing: the run kept no answer to this query and recorded no failure of it")

    def refuse_other_plan(self, repo: str, planned: list[str]) -> None:
        recorded = [row["commit"] for row in self.recorded(repo)]
        if planned != recorded:
            raise SystemExit(f"--replay: the plan draws {planned} of {repo}, the run measured {recorded}")

    def refuse_other_requests(self, repo: str, indexed: list[dict]) -> None:
        """What the replay asked of the answers and indexed must be exactly what the run recorded."""
        unasked = set((self.root / ANSWERS / repo).rglob("*.json")) - self.asked
        if unasked:
            raise SystemExit(f"--replay: answers of {repo} the plan never asks for: {sorted(str(p) for p in unasked)}")

        def keys(rows: list[dict]) -> list[tuple]:
            return sorted((r["commit"], r["side"], r["ok"]) for r in rows if r["repo"] == repo)

        if keys(indexed) != keys(self.indexes):
            raise SystemExit(f"--replay: the indexes of {repo} are not the ones the run was measured on")


def read_replay(root: Path) -> Replay:
    for name in (RUN_FILE, "commits.jsonl", "indexes.jsonl"):
        if not (root / name).is_file():
            raise SystemExit(
                f"--replay: {root / name} is missing: a replay needs the run's manifest, commits, indexes and answers"
            )
    if not (root / ANSWERS).is_dir():
        raise SystemExit(f"--replay: {root / ANSWERS} is missing: the run kept no answers to score again")
    return Replay(root, read_rows(root / "commits.jsonl"), read_rows(root / "indexes.jsonl"))


def engine_answer(run: RepoRun, sha: str, label: str, work: Path, args: list[str]) -> Run:
    """The engine's answer to one query, or the stored one in a replay (which has no engine); kept beside the results."""
    if run.replay is not None:
        answered = run.replay.answer(run.repo.name, sha, label)
    else:
        assert run.binary is not None
        answered = run_diffctx(run.binary, work, args, run.corpus.diffctx_seconds)
    if answered.ok:
        kept = answer_path(run.sink.out, run.repo.name, sha, label)
        kept.parent.mkdir(parents=True, exist_ok=True)
        kept.write_text(json.dumps(answered.data, sort_keys=True), encoding="utf-8")
    return answered


def impact_args(sha: str, mode: str = "impact", budget: int | None = None, extra: tuple[str, ...] = ()) -> list[str]:
    return ["--diff", f"{sha}~1..{sha}", "--mode", mode, "-f", "json", *budget_args(budget), *extra]


def symbol_args(name: str, budget: int | None = None, extra: tuple[str, ...] = ()) -> list[str]:
    return ["--symbol", name, "-f", "json", *budget_args(budget), *extra]


def parse_budget(text: str) -> int:
    """`N` tokens, or `uncapped`: the budget the engine is asked to answer within."""
    if text == "uncapped":
        return UNCAPPED_BUDGET
    budget = int(text)
    if budget <= 0:
        raise argparse.ArgumentTypeError(f"a budget is a positive token count, not {text}")
    return budget


def engine_version(binary: Path) -> str:
    try:
        done = subprocess.run([str(binary), "--version"], capture_output=True, timeout=60, check=False)
    except subprocess.TimeoutExpired:
        return "unknown"
    return done.stdout.decode(errors="replace").strip() or "unknown"


def write_run_meta(out: Path, binary: Path, budget: int | None, append: bool, engine_args: tuple[str, ...] = ()) -> None:
    """Which engine and budget made these results: the report's curve and comparisons read it back."""
    meta = {
        "engine": engine_version(binary),
        "binary": binary.name,
        "budget": budget,
        "engine_args": list(engine_args),
        "fresh": True,
    }
    path = out / RUN_FILE
    if append and path.exists():
        before = json.loads(path.read_text(encoding="utf-8"))
        if (before["engine"], before["budget"], before.get("engine_args", [])) != (meta["engine"], budget, meta["engine_args"]):
            raise SystemExit(f"--append: {path} holds {before['engine']} at budget {before['budget']}, not this run")
        return
    path.write_text(json.dumps(meta, sort_keys=True) + "\n", encoding="utf-8")


def copy_unfresh(source: Path, out: Path) -> None:
    """A replay's run record: the replayed run's, without the `fresh` mark only an engine's own answers earn."""
    meta = {k: v for k, v in json.loads((source / RUN_FILE).read_text(encoding="utf-8")).items() if k != "fresh"}
    (out / RUN_FILE).write_text(json.dumps(meta, sort_keys=True) + "\n", encoding="utf-8")


def _hunk_lines(changes: list[gitrepo.FileChange], side: str) -> dict[str, set[int]]:
    lines: dict[str, set[int]] = {}
    for change in changes:
        path = change.new_path if side == "head" else change.old_path
        if path:
            for hunk in change.hunks:
                lines.setdefault(path, set()).update(hunk.new_lines if side == "head" else hunk.old_lines)
    return lines


def enclosing_keys(key: str) -> list[str]:
    """`p::A.b.c` and the definitions around it: `p::A.b`, `p::A`."""
    path, _, qualname = key.rpartition("::")
    parts = qualname.split(".")
    return [key] + [f"{path}::{'.'.join(parts[:n])}" for n in range(len(parts) - 1, 0, -1)]


def mark_in_diff(
    relations: list[Relation], changed_keys: set[str], hunk_lines: dict[str, set[int]], added: bool = False, removed: bool = False
) -> list[Relation]:
    """A use inside a definition the range changes is `also_changed` and scored, unless the target is added:
    nothing outside the diff can depend on what the diff introduces, and its users are in the diff (R14'). A use on a
    changed line of no definition (module code), or of a removed target on a line the range rewrites, lies inside the
    diff and is not scored."""
    marked = []
    for r in relations:
        path = r.from_key.rsplit("::", 1)[0]
        if r.from_key in enclosing_keys(r.to_key)[1:]:
            # The definition that holds the target uses it in its own body (a test's local helper, a nested function):
            # the use is part of the target's change, not a caller the engine could be asked for.
            marked.append(replace(r, in_diff=any(key in changed_keys for key in enclosing_keys(r.from_key))))
        elif any(key in changed_keys for key in enclosing_keys(r.from_key)):
            rewritten = removed and r.site in hunk_lines.get(path, ())
            marked.append(replace(r, in_diff=True) if added or rewritten else replace(r, moved=(*r.moved, "R14")))
        else:
            marked.append(replace(r, in_diff=r.site in hunk_lines.get(path, ())))
    return marked


class Sink:
    def __init__(self, out: Path, fresh: bool = True) -> None:
        out.mkdir(parents=True, exist_ok=True)
        self.out = out
        if fresh:
            for name in RESULT_FILES:
                (out / name).unlink(missing_ok=True)

    def write(self, name: str, rows: list[dict]) -> None:
        if rows:
            with (self.out / name).open("a", encoding="utf-8") as handle:
                handle.writelines(json.dumps(row, sort_keys=True) + "\n" for row in rows)


@dataclass
class Prepared:
    base: Snapshot
    head: Snapshot
    changes: list[gitrepo.FileChange]
    changed: list[ChangedDefinition]


@dataclass
class RepoRun:
    corpus: Corpus
    repo: Repo
    git_dir: Path
    sink: Sink
    binary: Path | None  # None in a replay: it asks no engine
    install: bool
    retry_failed: bool
    symbols_left: int
    budget: int | None = None
    replay: Replay | None = None
    engine_args: tuple[str, ...] = ()
    stopped: str = ""


def require_sources(tree: Path, paths: list[str | None]) -> None:
    """An exported tree holds the files the commit changed. One that holds none of them was emptied after its export:
    read as is, it has no definitions and no cells, and the run would report no loss on it."""
    wanted = [path for path in paths if path]
    if wanted and not any(os.path.lexists(tree / path) for path in wanted):
        raise RuntimeError(f"{tree} holds none of the {len(wanted)} files the commit changes: an emptied tree is not measured")


def prepare(run: RepoRun, base: str, sha: str, record: dict) -> Prepared | None:
    """Both snapshots indexed and the changed definitions found; None, with the reason, when an index is unusable."""
    changes = gitrepo.diff_changes(run.git_dir, base, sha)
    indexed = {}
    for side, commit in (("base", base), ("head", sha)):
        tree = gitrepo.export_tree(run.git_dir, commit, CACHE / "trees" / run.repo.name / commit)
        require_sources(tree, [c.old_path if side == "base" else c.new_path for c in changes])
        result = index_snapshot(run.corpus, run.repo, commit, tree, install=run.install, retry_failed=run.retry_failed)
        indexed[side] = (tree, result)
        keep_failure_log(result, run.repo, commit, side, run.sink.out / "stderr")
        run.sink.write("indexes.jsonl", [{"repo": run.repo.name, "commit": commit, "side": side, **result.summary()}])
        if result.repeats:
            run.stopped = result.reason
            break
    failed = [f"{side}: {indexed[side][1].reason}" for side in indexed if not indexed[side][1].ok]
    if failed:
        record["reason"] = "; ".join(failed)
        return None
    snapshots = {}
    for side, (tree, result) in indexed.items():
        assert result.path is not None
        snapshots[side] = Snapshot(tree, read_index(result.path), run.repo.language)
    changed = changed_definitions(
        changes,
        snapshots["base"].definitions,
        snapshots["head"].definitions,
        snapshots["base"].inert_lines,
        snapshots["head"].inert_lines,
    )
    return Prepared(snapshots["base"], snapshots["head"], changes, changed)


def symbol_candidates(changed: list[ChangedDefinition]) -> list[ChangedDefinition]:
    """Definitions a `--symbol NAME` query can name: not a bare `constructor` or `__init__`, every class has one."""
    return [c for c in changed if c.head is not None and c.status in SCORED_STATUSES and c.head.name not in CONSTRUCTORS]


def measure_commit(run: RepoRun, sha: str, rng: random.Random) -> dict:
    repo = run.repo
    base = gitrepo.parent_of(run.git_dir, sha)
    record: dict = {"repo": repo.name, "language": repo.language, "commit": sha, "base": base, "status": "excluded"}
    if base is None:
        record["reason"] = "no single parent"
        return record
    prepared = prepare(run, base, sha, record)
    if prepared is None:
        return record
    work = gitrepo.checkout(CACHE / "work" / repo.name, run.git_dir, sha) if run.replay is None else Path()
    resolver = make_resolver(prepared.head.definitions, prepared.base.definitions)
    context = {"repo": repo.name, "language": repo.language, "commit": sha}
    counts = {"changed": len(prepared.changed), "layout_only": 0, "unmapped": 0, "scored": 0}
    impact = engine_answer(run, sha, "impact", work, impact_args(sha, budget=run.budget, extra=run.engine_args))
    record.update(status="measured", impact_seconds=round(impact.seconds, 3), impact_error=impact.error)
    if impact.ok and impact.data is not None:
        record["impact_schema"] = impact.data.get("schema", "diffctx.impact.v1")
    if impact.ok and impact.data is not None:
        answer = parse_answer(impact.data, resolver)
        changed_keys = {c.target.key for c in prepared.changed}
        filed = unlisted_named(impact.data, resolver)
        paid = moved_payments(prepared.changed, answer)
        scored = [
            (item, _score_changed(run, prepared, item, changed_keys, answer, filed, paid, {**context, "mode": "impact"}, counts))
            for item in prepared.changed
        ]
        missing = uncovered(scored, answer, filed, prepared)
        write_silent_loss(run.sink, {**context, "mode": "impact"}, missing, answer)
    candidates = symbol_candidates(prepared.changed)
    if candidates and run.symbols_left > 0:
        run.symbols_left -= 1
        _score_symbol(run, prepared, rng.choice(candidates), work, resolver, {**context, "mode": "symbol"}, record)
    record.update(counts)
    record["filtered"] = dict(prepared.head.filters.dropped + prepared.base.filters.dropped)
    return record


def _delta(prepared: Prepared, item: ChangedDefinition, counts: dict) -> Delta:
    """The oracle's classification of the change; one it cannot read is `other`, which folds nothing."""
    try:
        return classify(item, prepared.base, prepared.head)
    except Exception:  # a definition the trees cannot place must not exclude its commit
        counts["delta_errors"] = counts.get("delta_errors", 0) + 1
        return Delta("other", "other")


def only_the_range_reads(item: ChangedDefinition, relations: list[Relation]) -> bool:
    """Python data the range adds, no reader of which lies outside the range: by contract the answer says nothing of it
    (gh#647, gh#672, fj#129), so leaving it out loses nothing. The index says who reads it, never the answer."""
    target = item.target
    added_data = item.status == "added" and target.kind in VARIABLE_KINDS and target.path.endswith(".py")
    return added_data and all(r.in_diff for r in relations)


def _score_changed(
    run: RepoRun, prepared: Prepared, item: ChangedDefinition, changed_keys, answer, filed, paid, context: dict, counts: dict
) -> dict | None:
    """Scores one changed definition; returns its record when the answer lost it without a word (a silent loss)."""
    if item.status == "layout":
        counts["layout_only"] += 1
        return None
    snapshot = prepared.head if item.snapshot == "head" else prepared.base
    target = item.target
    if not snapshot.symbols_of(target):
        counts["unmapped"] += 1
        run.sink.write("unmapped.jsonl", [{**context, "target": target.key, "status": item.status}])
        return None
    changed = _hunk_lines(prepared.changes, item.snapshot)
    relations = mark_in_diff(
        relations_to(snapshot, target), changed_keys, changed, item.status == "added", item.status == "removed"
    )
    if item.status == "removed":
        removals = [c.base for c in prepared.changed if c.status == "removed" and c.base is not None]
        paired = pairing(prepared.head, prepared.base, target, list(answer.targets), removals)
        if paired is not None:
            answer = renamed_answer(answer, paired[1], paired[0])
        names = {target.name, *({without_span(paired[0]).rpartition("::")[2].split(".")[-1]} if paired else set())}
        relations = still_named(relations, prepared.head, prepared.changed, names)
    relations = mark_folding(relations, _delta(prepared, item, counts), snapshot)
    counts["scored"] += 1
    _write_scored(run.sink, {**context, "status": item.status, "snapshot": item.snapshot}, target, relations, answer, changed)
    return None if only_the_range_reads(item, relations) else missing_definition(target, answer, filed, paid)


def write_silent_loss(sink: Sink, context: dict, missing: list[dict], answer) -> None:
    """One row per scored impact answer, losses or none: a zero is then a witnessed zero, not an absent file."""
    sink.write("silent_loss.jsonl", [{**context, **silent_loss(missing, answer)}])


def _score_symbol(
    run: RepoRun, prepared: Prepared, item: ChangedDefinition, work: Path, resolver, context: dict, record: dict
) -> None:
    target = item.target
    answer_run = engine_answer(
        run, context["commit"], f"symbol-{target.name}", work, symbol_args(target.name, run.budget, run.engine_args)
    )
    record.update(symbol_seconds=round(answer_run.seconds, 3), symbol_error=answer_run.error)
    if not answer_run.ok or answer_run.data is None or not prepared.head.symbols_of(target):
        return
    answer = parse_answer(answer_run.data, resolver)
    folded = mark_folding(relations_to(prepared.head, target), _delta(prepared, item, {}), prepared.head)
    changed = _hunk_lines(prepared.changes, "head")
    _write_scored(run.sink, {**context, "status": "sampled", "snapshot": "head"}, target, folded, answer, changed)


def _write_scored(sink: Sink, context: dict, target: Definition, relations: list[Relation], answer, changed) -> None:
    cells, details = compare(target, relations, answer, changed)
    for row in (*cells, *details):
        row.update(context)
    sink.write("cells.jsonl", cells)
    sink.write("relations.jsonl", details)
    claim = absence_claims(target, cells, answer)
    if claim:
        sink.write("absences.jsonl", [{**claim, **context}])


def drop_trees(git_dir: Path, repo: str, sha: str) -> None:
    """Remove the exported snapshots of one commit: a TypeScript tree holds its installed dependencies (hono: about 1 GB
    each), and a few dozen of them filled a runner's disk; a snapshot whose index is cached is exported again on demand."""
    for commit in (sha, gitrepo.parent_of(git_dir, sha)):
        if commit:
            for leftover in (commit, f"{commit}.partial"):
                gitrepo.remove_tree(CACHE / "trees" / repo / leftover)


def measure_repo(run: RepoRun, count: int) -> tuple[int, int]:
    """Measure the sampled commits of one repository; returns how many ended `measured`, and how many were tried."""
    commits = sample_commits(run.corpus, run.repo, run.git_dir, count)
    if run.replay is not None:
        run.replay.refuse_other_plan(run.repo.name, commits)
    rng = random.Random(f"{run.corpus.sampling.seed}:{run.repo.name}:symbols")
    measured = 0
    for number, sha in enumerate(commits, 1):
        try:
            record = measure_commit(run, sha, rng)
        except Exception as error:  # one broken commit is counted and reported; the round goes on
            record = {"repo": run.repo.name, "commit": sha, "status": "error", "reason": f"{type(error).__name__}: {error}"}
        drop_trees(run.git_dir, run.repo.name, sha)
        measured += record["status"] == "measured"
        run.sink.write("commits.jsonl", [record])
        print(f"[{run.repo.name} {number}/{len(commits)}] {sha[:10]} {record['status']} {record.get('reason', '')}", flush=True)
        if run.stopped:
            print(
                f"[{run.repo.name}] not indexed: {run.stopped}; the other {len(commits) - number} commits are not tried",
                flush=True,
            )
            break
    if run.replay is not None:
        run.replay.refuse_other_requests(run.repo.name, read_rows(run.sink.out / "indexes.jsonl"))
    return measured, len(commits)


def replayed_repositories(run: Path) -> list[str]:
    """The repositories a run tried: a replay draws the plan of each again, however many the corpus holds now."""
    return sorted({r["repo"] for r in read_rows(run / "commits.jsonl") if "commit" in r})


def unmeasured_languages(measured: dict[str, int]) -> list[str]:
    """Languages of the selected repositories none of whose commits was measured: the only reason the round fails."""
    return sorted(language for language, count in measured.items() if count == 0)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(prog="measure", description=__doc__)
    parser.add_argument("--repo", action="append", help="repository name from corpus.toml (repeatable); default all")
    parser.add_argument("--commits", type=int, help="sampled commits per repository (overrides the corpus value)")
    parser.add_argument(
        "--fast", action="store_true", help="the `oracle` label subset: one repository per language, fast_commits each"
    )
    parser.add_argument(
        "--budget",
        type=parse_budget,
        help="tokens the engine answers within (`--budget N`; `uncapped` = the cap never bites); default: the engine's own",
    )
    parser.add_argument(
        "--engine-arg",
        action="append",
        default=[],
        metavar="ARG",
        help="an extra argument for the engine (repeatable), such as the switch that lists the rows it folds; kept in run.json",
    )
    parser.add_argument(
        "--folded",
        action="store_true",
        help="do not pass --unfold: score the answers the engine prints by default, folded lines instead of rows",
    )
    parser.add_argument(
        "--replay",
        type=Path,
        metavar="RUN",
        help="score the answers a measure run kept (RUN/answers) again: no engine is asked, the plan, budget and arguments are the run's",
    )
    parser.add_argument("--out", type=Path, default=Path("out/latest"))
    parser.add_argument("--append", action="store_true", help="keep the results already in --out")
    parser.add_argument("--no-install", dest="install", action="store_false", help="do not install TypeScript dependencies")
    parser.add_argument("--retry-failed", action="store_true", help="index again snapshots whose cached index failed")
    options = parser.parse_args(argv)
    corpus = load_corpus()
    replay = None
    if options.replay is not None:
        replay = read_replay(options.replay)
        given = [
            flag
            for flag, value in (
                ("--repo", options.repo),
                ("--commits", options.commits),
                ("--fast", options.fast),
                ("--budget", options.budget),
                ("--engine-arg", options.engine_arg),
                ("--folded", options.folded),
                ("--append", options.append),
            )
            if value
        ]
        if given:
            parser.error(f"--replay takes the run's own plan and parameters: {', '.join(given)} would change them")
        if options.out.exists() and any(options.out.iterdir()):
            raise SystemExit(f"--replay: {options.out} is not empty: a replay is written to a directory of its own")
    sink = Sink(options.out, fresh=not options.append)
    if replay is None:
        binary, budget = diffctx_binary(), options.budget
        engine_args = engine_arguments(binary, tuple(options.engine_arg), options.folded)
        write_run_meta(options.out, binary, budget, options.append, engine_args)
    else:
        stored = json.loads((replay.root / RUN_FILE).read_text(encoding="utf-8"))
        binary, budget, engine_args = None, stored["budget"], tuple(stored.get("engine_args", []))
        copy_unfresh(replay.root, options.out)
    measured: dict[str, int] = {}
    tried: dict[str, int] = {}
    selected = options.repo or (replayed_repositories(replay.root) if replay else None)
    for repo in corpus.select(selected, options.fast):
        count = (
            len(replay.recorded(repo.name))
            if replay
            else options.commits or (corpus.sampling.fast_commits if options.fast else corpus.sampling.commits)
        )
        measured.setdefault(repo.language, 0)
        tried.setdefault(repo.language, 0)
        try:  # one repository that cannot be fetched or indexed is counted in the output files; the round goes on
            git_dir = gitrepo.mirror(repo.url, CACHE / "mirrors" / f"{repo.name}.git", repo.sha)
            run = RepoRun(
                corpus,
                repo,
                git_dir,
                sink,
                binary,
                options.install,
                options.retry_failed,
                corpus.sampling.definitions_per_repo,
                budget,
                replay,
                engine_args,
            )
            done, attempted = measure_repo(run, count)
            measured[repo.language] += done
            tried[repo.language] += attempted
        except Exception as error:
            reason = f"{type(error).__name__}: {error}"
            sink.write("commits.jsonl", [{"repo": repo.name, "language": repo.language, "status": "error", "reason": reason}])
            print(f"[{repo.name}] failed: {reason}", flush=True)
    print(
        "measured commits per language: " + ", ".join(f"{lang} {n}/{tried[lang]}" for lang, n in sorted(measured.items())),
        flush=True,
    )
    missing = unmeasured_languages(measured)
    if missing:
        print(f"FAILED: no {' and no '.join(missing)} commit was measured", file=sys.stderr)
    return 1 if missing else 0


if __name__ == "__main__":
    raise SystemExit(main())
