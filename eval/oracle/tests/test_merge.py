"""A merged run holds only what was measured together: exactly the planned parts, once each, alike in engine, budget and
arguments. Every refusal comes before anything is written."""

import json
from pathlib import Path

import pytest

import merge

MANIFEST = {"engine": "diffctx 9", "binary": "diffctx", "budget": None, "engine_args": [], "fresh": True}


def part(root: Path, name: str, repo: str, **manifest) -> Path:
    """One matrix job's output: its repository's rows, answers and, unless `manifest` is None, its run record."""
    directory = root / name
    (directory / "answers" / repo).mkdir(parents=True)
    (directory / "answers" / repo / "abc-impact.json").write_text(json.dumps({"from": repo}))
    if manifest.get("manifest", True) is not None:
        record = {**MANIFEST, **{k: v for k, v in manifest.items() if k != "manifest"}}
        (directory / "run.json").write_text(json.dumps(record))
    (directory / "commits.jsonl").write_text(json.dumps({"repo": repo, "commit": "abc"}))  # a part may end without a newline
    (directory / "cells.jsonl").write_text(json.dumps({"repo": repo, "mode": "impact"}) + "\n")
    return directory


def run_merge(root: Path, parts: list[Path], repos: list[str]) -> Path:
    plan = root / "plan.json"
    plan.write_text(json.dumps({"matrix": {"include": [{"repo": repo, "language": "python"} for repo in repos]}}))
    out = root / "merged"
    assert merge.main(["--out", str(out), "--plan", str(plan), *map(str, parts)]) == 0
    return out


def refused(root: Path, parts: list[Path], repos: list[str], reason: str) -> None:
    with pytest.raises(SystemExit, match=reason):
        run_merge(root, parts, repos)
    assert not (root / "merged").exists()  # nothing was written before the refusal


def test_the_planned_parts_merge_with_their_rows_and_answers(tmp_path: Path):
    parts = [part(tmp_path, "a", "one"), part(tmp_path, "b", "two")]

    out = run_merge(tmp_path, parts, ["one", "two"])

    assert [json.loads(line)["repo"] for line in (out / "commits.jsonl").read_text().splitlines()] == ["one", "two"]
    assert [json.loads(line)["repo"] for line in (out / "cells.jsonl").read_text().splitlines()] == ["one", "two"]
    assert json.loads((out / "run.json").read_text()) == MANIFEST
    assert sorted(f.relative_to(out / "answers").as_posix() for f in (out / "answers").rglob("*.json")) == [
        "one/abc-impact.json",
        "two/abc-impact.json",
    ]


def test_a_part_without_its_manifest_is_a_refusal_and_never_a_skip(tmp_path: Path):
    parts = [part(tmp_path, "a", "one"), part(tmp_path, "b", "two", manifest=None)]

    refused(tmp_path, parts, ["one", "two"], r"b has no run\.json")


def test_a_manifest_that_lacks_a_key_is_a_refusal(tmp_path: Path):
    parts = [part(tmp_path, "a", "one"), part(tmp_path, "b", "two")]
    (parts[1] / "run.json").write_text(json.dumps({k: v for k, v in MANIFEST.items() if k != "engine_args"}))

    refused(tmp_path, parts, ["one", "two"], "lacks engine_args")


def test_one_part_measured_with_another_unfold_is_refused(tmp_path: Path):
    parts = [part(tmp_path, "a", "one"), part(tmp_path, "b", "two", engine_args=["--unfold"])]

    refused(tmp_path, parts, ["one", "two"], "not measured alike.*engine_args")


@pytest.mark.parametrize(("key", "value"), [("engine", "diffctx 8"), ("budget", 2000), ("fresh", False)])
def test_parts_that_differ_in_engine_budget_or_the_fresh_mark_are_refused(tmp_path: Path, key: str, value: object):
    parts = [part(tmp_path, "a", "one"), part(tmp_path, "b", "two", **{key: value})]

    refused(tmp_path, parts, ["one", "two"], f"not measured alike.*{key}")


def test_a_part_given_twice_is_refused_by_its_repository(tmp_path: Path):
    a, b = part(tmp_path, "a", "one"), part(tmp_path, "b", "two")

    refused(tmp_path, [a, b, a], ["one", "two"], "in more than one part: one")


def test_a_second_part_of_the_same_repository_is_refused(tmp_path: Path):
    parts = [part(tmp_path, "a", "one"), part(tmp_path, "b", "two"), part(tmp_path, "c", "two")]

    refused(tmp_path, parts, ["one", "two"], "in more than one part: two")


def test_a_substituted_repository_is_refused_as_missing_and_as_not_planned(tmp_path: Path):
    parts = [part(tmp_path, "a", "one"), part(tmp_path, "b", "other")]

    refused(tmp_path, parts, ["one", "two"], "missing: two; not in the plan: other")


def test_an_incomplete_set_is_refused_by_the_repository_it_lacks(tmp_path: Path):
    refused(tmp_path, [part(tmp_path, "a", "one")], ["one", "two"], "missing: two")


def test_a_part_whose_rows_name_another_repository_than_its_answers_is_held_to_both(tmp_path: Path):
    a = part(tmp_path, "a", "one")
    (a / "cells.jsonl").write_text(json.dumps({"repo": "two", "mode": "impact"}) + "\n")

    refused(tmp_path, [a], ["one"], "not in the plan: two")


def test_a_merged_run_is_never_written_into_a_directory_that_holds_one(tmp_path: Path):
    parts = [part(tmp_path, "a", "one")]
    (tmp_path / "merged").mkdir()
    (tmp_path / "merged" / "cells.jsonl").write_text("{}\n")

    with pytest.raises(SystemExit, match="is not empty"):
        run_merge(tmp_path, parts, ["one"])
