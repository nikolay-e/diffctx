"""Screen candidate repositories by indexability before any set is drawn from them.

A candidate is `complete` when the indexer finishes, inside the corpus's own timeout, on its pinned head and on the first
commit of its seeded sample (the head alone would miss a build that breaks in older history); `timeout` when an indexer
run hit that timeout; `error` for every other refusal (an exit, a rate limit, an index that holds too few files). Only
`{result, seconds, sha}` is kept per repository: no row, no reason. `seeds.py draw` admits only `complete` repositories.

Screening is a proxy: it indexes the head and one commit of the repository's sampled history (drawn with corpus.toml's
seed, not the set's own), so a repository whose build breaks on another sampled commit passes it and is replaced later by
the rule's `replaced` clause when the set's index round finds out.

  python run.py screen run --full-name O/N --name O--N --url URL --language L --sha SHA --job DIR --out part.json
  python run.py screen merge --parts DIR --out seeds/screening.json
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
from sampling import sample_commits

COMPLETE = "complete"
TIMEOUT = "timeout"
ERROR = "error"


def screen_repo(corpus: Corpus, repo: Repo, git_dir: Path) -> dict:
    started = time.monotonic()
    outcome = COMPLETE
    for snapshot in (repo.sha, *sample_commits(corpus, repo, git_dir, 1)):
        tree = gitrepo.export_tree(git_dir, snapshot, CACHE / "trees" / repo.name / snapshot)
        result = index_snapshot(corpus, repo, snapshot, tree, retry_failed=True)
        shutil.rmtree(tree, ignore_errors=True)
        if not result.ok:
            outcome = TIMEOUT if result.reason == TIMED_OUT else ERROR
            break
    return {"result": outcome, "seconds": round(time.monotonic() - started, 1), "sha": repo.sha}


def run(options: argparse.Namespace) -> int:
    corpus = load_corpus()
    setup_tools(corpus, {options.language})
    os.environ.update(lane.prepare_environment(options.language, options.job, None))
    repo = Repo(options.name, options.url, options.language, options.sha, "")
    try:
        git_dir = gitrepo.mirror(repo.url, CACHE / "mirrors" / f"{repo.name}.git", repo.sha)
        found = screen_repo(corpus, repo, git_dir)
    except RuntimeError:  # a clone or an export that git refused: the repository cannot be indexed from here
        found = {"result": ERROR, "seconds": 0.0, "sha": repo.sha}
    screened = {"full_name": options.full_name, **found}
    options.out.write_text(json.dumps(screened, sort_keys=True), encoding="utf-8")
    print(f"{repo.name}: {screened['result']} in {screened['seconds']}s", flush=True)
    return 0


def merge_parts(parts: Path, screened_on: str) -> dict:
    repos = {}
    for path in sorted(parts.rglob("*.json")):
        part = json.loads(path.read_text(encoding="utf-8"))
        repos[part.pop("full_name")] = part
    return {"screened": screened_on, "repos": repos}


def merge(options: argparse.Namespace) -> int:
    merged = merge_parts(options.parts, datetime.date.today().isoformat())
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
    joined.add_argument("--out", type=Path, required=True)
    joined.set_defaults(handler=merge)
    options = parser.parse_args(argv)
    return options.handler(options)


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
