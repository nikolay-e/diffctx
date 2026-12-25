"""A replay scores the answers a run kept and never asks an engine: its plan, answers and indexes are the run's, and
anything it cannot serve from them is a refusal that names the file."""

import dataclasses
import json
import shutil
import subprocess
from pathlib import Path

import pytest
from test_enclosure import ENV, IDENTITY, SCHEMA

import gitrepo
import measure
from changed import changed_definitions
from corpus import Repo, load_corpus
from scipindex import Index
from truth import Snapshot

ENGINE = f"""#!/usr/bin/env python3
import sys
print("diffctx 9" if "--version" in sys.argv else '{{"schema": "{SCHEMA}", "definitions": []}}')
"""
TRIPWIRE = """#!/usr/bin/env python3
import sys
open({marker!r}, "a").write(" ".join(sys.argv[1:]) + "\\n")
print('{{"schema": "{schema}", "definitions": []}}')
"""


def script(path: Path, text: str) -> Path:
    path.write_text(text)
    path.chmod(0o755)
    return path


def tripwire(tmp_path: Path, name: str) -> tuple[Path, Path]:
    """An engine that records that it was started, and the file it records that in."""
    marker = tmp_path / f"{name}.started"
    return script(tmp_path / name, TRIPWIRE.format(marker=str(marker), schema=SCHEMA)), marker


def git(repo: Path, *args: str) -> str:
    return subprocess.run(["git", *IDENTITY, *args], cwd=repo, env=ENV, check=True, capture_output=True, text=True).stdout.strip()


@pytest.fixture
def world(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> Path:
    """A one-repository corpus over a local git history, an indexer-less `prepare`, and a run of it by a stub engine."""
    repo = tmp_path / "repo"
    repo.mkdir()
    git(repo, "init", "-q", "-b", "main")
    for n in range(5):
        (repo / "m.py").write_text(f"x = {n}\n")
        git(repo, "add", "-A")
        git(repo, "commit", "-q", "-m", f"c{n}")
    head = git(repo, "rev-parse", "HEAD")
    base = load_corpus()
    corpus = dataclasses.replace(
        base,
        repos=(Repo("t", "", "python", head, "MIT"),),
        sampling=dataclasses.replace(base.sampling, language_commits={**base.sampling.language_commits, "python": 3}),
        spent={},
    )

    def prepare(run: measure.RepoRun, parent: str, sha: str, record: dict) -> measure.Prepared:
        snapshots = []
        for side, commit in (("base", parent), ("head", sha)):
            tree = gitrepo.export_tree(run.git_dir, commit, tmp_path / "trees" / commit)
            snapshots.append(Snapshot(tree, Index(), run.repo.language))
            run.sink.write("indexes.jsonl", [{"repo": run.repo.name, "commit": commit, "side": side, "ok": True, "reason": ""}])
        changes = gitrepo.diff_changes(run.git_dir, parent, sha)
        changed = changed_definitions(
            changes, snapshots[0].definitions, snapshots[1].definitions, snapshots[0].inert_lines, snapshots[1].inert_lines
        )
        return measure.Prepared(snapshots[0], snapshots[1], changes, changed)

    monkeypatch.setattr(measure, "load_corpus", lambda: corpus)
    monkeypatch.setattr(measure, "prepare", prepare)
    monkeypatch.setattr(measure, "CACHE", tmp_path / "cache")
    monkeypatch.setattr(gitrepo, "mirror", lambda url, dest, sha: repo / ".git")
    monkeypatch.setenv("DIFFCTX_BIN", str(script(tmp_path / "engine", ENGINE)))
    assert measure.main(["--out", str(tmp_path / "original")]) == 0
    monkeypatch.delenv("DIFFCTX_BIN")
    return tmp_path / "original"


def without_seconds(rows: list[dict]) -> list[dict]:
    return [{k: v for k, v in row.items() if not k.endswith("_seconds")} for row in rows]


def what_a_run_holds(run: Path) -> dict:
    held = {name: without_seconds(measure.read_rows(run / name)) for name in measure.RESULT_FILES}
    held["answers"] = {f.relative_to(run).as_posix(): f.read_text() for f in sorted((run / measure.ANSWERS).rglob("*.json"))}
    held["manifest"] = {k: v for k, v in json.loads((run / measure.RUN_FILE).read_text()).items() if k != "fresh"}
    return held


def test_the_original_run_kept_one_answer_per_sampled_commit(world: Path):
    commits = [r for r in measure.read_rows(world / "commits.jsonl") if r.get("status") == "measured"]

    assert len(commits) == 3
    assert len(list((world / measure.ANSWERS / "t").glob("*-impact.json"))) == 3


def test_a_good_replay_reproduces_the_original_rows_answers_and_manifest_without_the_fresh_mark(world: Path, tmp_path: Path):
    assert measure.main(["--replay", str(world), "--out", str(tmp_path / "again")]) == 0

    assert what_a_run_holds(tmp_path / "again") == what_a_run_holds(world)
    assert "fresh" not in json.loads((tmp_path / "again" / measure.RUN_FILE).read_text())


def test_one_answer_deleted_is_a_refusal_naming_the_file_and_no_engine_is_started(
    world: Path, tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    copy = tmp_path / "copy"
    shutil.copytree(world, copy)
    gone = sorted((copy / measure.ANSWERS / "t").glob("*-impact.json"))[1]
    gone.unlink()
    engine, marker = tripwire(tmp_path, "tripwire")
    monkeypatch.setenv("DIFFCTX_BIN", str(engine))

    with pytest.raises(SystemExit) as refusal:
        measure.main(["--replay", str(copy), "--out", str(tmp_path / "again")])

    assert str(gone) in str(refusal.value) and "is missing" in str(refusal.value)
    assert not marker.exists()


def test_a_replay_file_in_the_working_directory_and_a_binary_in_the_environment_change_nothing(
    world: Path, tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    elsewhere = tmp_path / "elsewhere"
    elsewhere.mkdir()
    named, named_marker = tripwire(elsewhere, "replay")
    env, env_marker = tripwire(tmp_path, "from-env")
    monkeypatch.chdir(elsewhere)
    monkeypatch.setenv("DIFFCTX_BIN", str(env))
    copy = tmp_path / "copy"
    shutil.copytree(world, copy)
    next((copy / measure.ANSWERS / "t").glob("*-impact.json")).unlink()
    (copy / measure.RUN_FILE).write_text(json.dumps({**json.loads((copy / measure.RUN_FILE).read_text()), "binary": "replay"}))

    with pytest.raises(SystemExit, match="is missing"):
        measure.main(["--replay", str(copy), "--out", str(tmp_path / "refused")])
    assert measure.main(["--replay", str(world), "--out", str(tmp_path / "again")]) == 0

    assert named.is_file() and not named_marker.exists() and not env_marker.exists()
    assert what_a_run_holds(tmp_path / "again") == what_a_run_holds(world)


def test_a_changed_plan_is_refused(world: Path, tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
    corpus = measure.load_corpus()
    first = measure.read_rows(world / "commits.jsonl")[0]["commit"]
    monkeypatch.setattr(measure, "load_corpus", lambda: dataclasses.replace(corpus, spent={"t": frozenset({first})}))

    with pytest.raises(SystemExit, match="the plan draws"):
        measure.main(["--replay", str(world), "--out", str(tmp_path / "again")])


def test_a_commit_the_run_recorded_that_the_plan_no_longer_draws_is_a_changed_plan_too(world: Path, tmp_path: Path):
    copy = tmp_path / "copy"
    shutil.copytree(world, copy)
    rows = measure.read_rows(copy / "commits.jsonl")
    rows[0]["commit"] = "0" * 40
    (copy / "commits.jsonl").write_text("".join(json.dumps(r) + "\n" for r in rows))

    with pytest.raises(SystemExit, match="the plan draws"):
        measure.main(["--replay", str(copy), "--out", str(tmp_path / "again")])


def test_an_answer_the_plan_never_asks_for_is_refused(world: Path, tmp_path: Path):
    copy = tmp_path / "copy"
    shutil.copytree(world, copy)
    (copy / measure.ANSWERS / "t" / "feed-impact.json").write_text("{}")

    with pytest.raises(SystemExit, match="the plan never asks for"):
        measure.main(["--replay", str(copy), "--out", str(tmp_path / "again")])


@pytest.mark.parametrize("name", [measure.RUN_FILE, "commits.jsonl", "indexes.jsonl", measure.ANSWERS])
def test_a_run_without_one_of_its_records_is_refused_by_name(world: Path, tmp_path: Path, name: str):
    copy = tmp_path / "copy"
    shutil.copytree(world, copy)
    shutil.rmtree(copy / name) if (copy / name).is_dir() else (copy / name).unlink()

    with pytest.raises(SystemExit, match=name):
        measure.main(["--replay", str(copy), "--out", str(tmp_path / "again")])
    assert not (tmp_path / "again").exists()


def test_a_replay_is_written_to_a_directory_of_its_own(world: Path, tmp_path: Path):
    taken = tmp_path / "taken"
    taken.mkdir()
    (taken / "cells.jsonl").write_text("{}\n")

    with pytest.raises(SystemExit, match="is not empty"):
        measure.main(["--replay", str(world), "--out", str(taken)])
    assert (taken / "cells.jsonl").read_text() == "{}\n"


@pytest.mark.parametrize(
    "flags", [["--repo", "t"], ["--commits", "1"], ["--fast"], ["--budget", "2000"], ["--engine-arg=--unfold"], ["--append"]]
)
def test_a_replay_takes_no_flag_that_would_change_the_plan_or_the_parameters(world: Path, tmp_path: Path, flags: list[str]):
    with pytest.raises(SystemExit) as refusal:
        measure.main(["--replay", str(world), "--out", str(tmp_path / "again"), *flags])

    assert refusal.value.code == 2
