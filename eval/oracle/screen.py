"""Screen candidate repositories by indexability before any set is drawn from them.

A candidate is `complete` when the indexer finishes, inside the corpus's own timeout, on its pinned head and on the
four sampled commits of its seeded sample, with no more failing than a set's exclusion rule tolerates
(`indexshare.THRESHOLD` of the snapshots screened: a repository's age must not decide it on one coin toss); `timeout` when
the indexer hit that timeout, which repeats on every later snapshot, so the run stops there; `error` for a
repository over the tolerance otherwise (an exit, a rate limit, an index that holds too few files). Per repository
`{result, seconds, sha, snapshots, failed}` is kept: `failed` lists each failed snapshot's sha and reason, no row.
`seeds.py draw` admits only `complete` repositories.

Screening is a proxy: it indexes the head and a few commits of the repository's sampled history (drawn with corpus.toml's
seed, not the set's own), so a repository whose build breaks on more of its sampled commits passes it only by luck and is
replaced later by the rule's `replaced` clause when the set's index round finds out.

  python run.py screen run --full-name O/N --name O--N --url URL --language L --sha SHA --job DIR --out part.json
  python run.py screen merge --parts DIR [--earlier seeds/screening.json] --out seeds/screening.json
"""

from __future__ import annotations

import argparse
import datetime
import json
import os
import shutil
import sys
import time
from pathlib import Path

import gitrepo
import lane
from corpus import CACHE, Corpus, Repo, load_corpus
from indexing import TIMED_OUT, index_snapshot, setup_tools
from indexshare import THRESHOLD
from runners import INSTALL_FAILURE
from sampling import sample_commits

COMPLETE = "complete"
TIMEOUT = "timeout"
ERROR = "error"
SAMPLED = 4  # commits drawn beside the head; a set's tolerance of one failure in five needs at least this many


def over_tolerance(failures: int, snapshots: int) -> bool:
    return failures / snapshots > THRESHOLD


def reason_of(result, tree: Path) -> str:
    """Why a snapshot failed; a TypeScript snapshot whose `npm install` failed says so beside the indexer's own reason."""
    failure = tree / INSTALL_FAILURE
    note = f" ({failure.read_text(encoding='utf-8')})" if failure.is_file() else ""
    return result.reason + note


def snapshots_of(corpus: Corpus, repo: Repo, git_dir: Path) -> list[str]:
    """The pinned head, then SAMPLED sampled commits other than it (one more is drawn in case the head is among them)."""
    drawn = [sha for sha in sample_commits(corpus, repo, git_dir, SAMPLED + 1) if sha != repo.sha]
    return [repo.sha, *drawn[:SAMPLED]]


def screen_repo(corpus: Corpus, repo: Repo, git_dir: Path) -> dict:
    started = time.monotonic()
    snapshots = snapshots_of(corpus, repo, git_dir)
    failed: list[dict] = []
    timed_out = False
    for snapshot in snapshots:
        tree = gitrepo.export_tree(git_dir, snapshot, CACHE / "trees" / repo.name / snapshot)
        result = index_snapshot(corpus, repo, snapshot, tree, retry_failed=True)
        if not result.ok:
            failed.append({"sha": snapshot, "reason": reason_of(result, tree)})
            timed_out = timed_out or result.reason == TIMED_OUT
        shutil.rmtree(tree, ignore_errors=True)
        if timed_out or over_tolerance(len(failed), len(snapshots)):
            break  # a timeout repeats, and the failures already past the tolerance cannot be undone by what is left
    outcome = COMPLETE
    if timed_out:
        outcome = TIMEOUT
    elif over_tolerance(len(failed), len(snapshots)):
        outcome = ERROR
    return {
        "result": outcome,
        "seconds": round(time.monotonic() - started, 1),
        "sha": repo.sha,
        "snapshots": len(snapshots),
        "failed": failed,
    }


def run(options: argparse.Namespace) -> int:
    corpus = load_corpus()
    setup_tools(corpus, {options.language})
    os.environ.update(lane.prepare_environment(options.language, options.job, None))
    repo = Repo(options.name, options.url, options.language, options.sha, "")
    try:
        git_dir = gitrepo.mirror(repo.url, CACHE / "mirrors" / f"{repo.name}.git", repo.sha)
        found = screen_repo(corpus, repo, git_dir)
    except RuntimeError as refused:  # a clone or an export that git refused: the repository cannot be indexed from here
        found = {
            "result": ERROR,
            "seconds": 0.0,
            "sha": repo.sha,
            "snapshots": 0,
            "failed": [{"sha": repo.sha, "reason": str(refused)}],
        }
    screened = {"full_name": options.full_name, **found}
    options.out.write_text(json.dumps(screened, sort_keys=True), encoding="utf-8")
    print(
        f"{repo.name}: {screened['result']} in {screened['seconds']}s, {len(screened['failed'])} of {screened['snapshots']} failed",
        flush=True,
    )
    return 0


def merge_parts(parts: Path, screened_on: str, earlier: Path | None = None) -> dict:
    """The verdicts of `parts` joined with those of `earlier`, which win for the same name: a result is final for its sha."""
    repos = {}
    for path in sorted(parts.rglob("*.json")):
        part = json.loads(path.read_text(encoding="utf-8"))
        repos[part.pop("full_name")] = part
    if earlier is not None and earlier.exists():
        repos |= json.loads(earlier.read_text(encoding="utf-8"))["repos"]
    return {"screened": screened_on, "repos": repos}


def merge(options: argparse.Namespace) -> int:
    merged = merge_parts(options.parts, datetime.date.today().isoformat(), options.earlier)
    options.out.write_text(json.dumps(merged, indent=1, sort_keys=True) + "\n", encoding="utf-8")
    counts = {key: sum(r["result"] == key for r in merged["repos"].values()) for key in (COMPLETE, TIMEOUT, ERROR)}
    print(f"{len(merged['repos'])} screened: {counts}", file=sys.stderr)
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(prog="screen", description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest="command", required=True)
    one = commands.add_parser("run")
    for flag in ("full-name", "name", "url", "language", "sha"):
        one.add_argument(f"--{flag}", required=True)
    one.add_argument("--job", type=Path, required=True)
    one.add_argument("--out", type=Path, required=True)
    one.set_defaults(handler=run)
    joined = commands.add_parser("merge")
    joined.add_argument("--parts", type=Path, required=True)
    joined.add_argument("--earlier", type=Path, help="an earlier screening.json whose results are kept")
    joined.add_argument("--out", type=Path, required=True)
    joined.set_defaults(handler=merge)
    options = parser.parse_args(argv)
    return options.handler(options)


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
