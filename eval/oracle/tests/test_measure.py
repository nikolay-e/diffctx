import argparse
import dataclasses
import json
import os
import random
import subprocess
import sys
from pathlib import Path

import pytest
from test_indexshare import commit

import gitrepo
import indexing
import measure
import runners
from corpus import Repo, load_corpus
from model import Relation


def test_a_round_fails_only_when_a_selected_language_measured_no_commit():
    assert measure.unmeasured_languages({"python": 7, "typescript": 3}) == []
    assert measure.unmeasured_languages({"python": 7, "typescript": 0}) == ["typescript"]
    assert measure.unmeasured_languages({"typescript": 0, "python": 0}) == ["python", "typescript"]
    assert measure.unmeasured_languages({}) == []


def test_a_budget_reaches_the_engine_as_a_flag_and_no_budget_adds_none():
    assert measure.impact_args("abc", budget=4000)[-2:] == ["--budget", "4000"]
    assert measure.symbol_args("f", 8000)[-2:] == ["--budget", "8000"]
    assert "--budget" not in measure.impact_args("abc")
    assert "--budget" not in measure.symbol_args("f")


def test_the_budget_option_takes_a_positive_count_or_uncapped():
    assert measure.parse_budget("2000") == 2000
    assert measure.parse_budget("uncapped") == measure.UNCAPPED_BUDGET
    for refused in ("0", "-1"):
        with pytest.raises(argparse.ArgumentTypeError):
            measure.parse_budget(refused)


def test_the_process_the_runner_starts_gets_the_budget(tmp_path: Path):
    engine = tmp_path / "engine"
    engine.write_text('#!/bin/sh\nprintf \'{"argv": "%s"}\' "$*"\n')
    engine.chmod(0o755)

    run = measure.run_diffctx(engine, tmp_path, measure.symbol_args("f", 8000), 30)

    assert run.ok and run.data is not None
    assert run.data["argv"].endswith("--symbol f -f json --budget 8000")


def test_run_meta_names_the_engine_and_budget_and_refuses_an_append_at_another_budget(tmp_path: Path):
    binary = Path(sys.executable)

    measure.write_run_meta(tmp_path, binary, 4000, append=False)
    meta = json.loads((tmp_path / measure.RUN_FILE).read_text())
    assert meta["budget"] == 4000 and meta["engine"].startswith("Python")

    measure.write_run_meta(tmp_path, binary, 4000, append=True)
    with pytest.raises(SystemExit):
        measure.write_run_meta(tmp_path, binary, 8000, append=True)


def test_a_bare_constructor_name_is_never_sampled_for_a_symbol_query():
    from changed import ChangedDefinition
    from model import Definition

    def sampled(name: str, status: str = "modified") -> ChangedDefinition:
        definition = Definition("m.ts", "method", name, ("A",), 1, 3, 0, 2, "()", name, name)
        return ChangedDefinition(status, definition, definition)

    kept = measure.symbol_candidates([sampled("constructor"), sampled("__init__"), sampled("run"), sampled("gone", "removed")])

    assert [c.head.name for c in kept] == ["run"]


def test_a_use_inside_a_changed_definition_is_scored_and_a_use_on_a_changed_module_line_is_not():
    def use(from_key: str, site: int) -> Relation:
        return Relation(from_key, "m.ts::target", "calls", site)

    relations = [use("m.ts::outer", 5), use("m.ts::outer.inner.deep", 9), use("m.ts::other", 20), use("m.ts::<module>", 30)]

    marked = measure.mark_in_diff(relations, {"m.ts::outer"}, {"m.ts": {30}})

    assert [(r.from_key, r.in_diff, r.moved) for r in marked] == [
        ("m.ts::outer", False, ("R14",)),
        ("m.ts::outer.inner.deep", False, ("R14",)),
        ("m.ts::other", False, ()),
        ("m.ts::<module>", True, ()),
    ]


def test_an_answer_kept_by_one_run_is_found_again_under_the_same_query_and_a_missing_one_is_refused_by_name(tmp_path: Path):
    from corpus import load_corpus

    corpus = load_corpus()
    old = tmp_path / "old"
    kept = measure.answer_path(old, corpus.repos[0].name, "abc", "symbol-#clone")
    kept.parent.mkdir(parents=True)
    kept.write_text('{"changed": []}')
    replay = measure.Replay(old, [], [])
    run = measure.RepoRun(corpus, corpus.repos[0], tmp_path, measure.Sink(tmp_path / "out"), None, False, False, 0, None, replay)

    again = measure.engine_answer(run, "abc", "symbol-#clone", tmp_path, [])
    with pytest.raises(SystemExit, match=r"impact\.json is missing"):
        measure.engine_answer(run, "abc", "impact", tmp_path, [])

    assert (again.ok, again.data) == (True, {"changed": []})
    assert kept.name == "abc-symbol-_clone.json"


def test_a_use_by_the_definition_that_holds_a_changed_target_is_not_asked_of_the_engine():
    inner = Relation("m.py::test.run", "m.py::test.run.cmd", "passes_as_value", 6)
    outer = Relation("m.py::test", "m.py::test.run.cmd", "passes_as_value", 7)
    sibling = Relation("m.py::other", "m.py::test.run.cmd", "calls", 9)

    marked = measure.mark_in_diff([inner, outer, sibling], {"m.py::test", "m.py::test.run"}, {})

    assert [(r.from_key, r.in_diff) for r in marked] == [("m.py::test.run", True), ("m.py::test", True), ("m.py::other", False)]


def test_extra_engine_arguments_reach_the_engine_and_the_run_record(tmp_path: Path):
    assert measure.impact_args("abc", extra=("--expand-folded",))[-1] == "--expand-folded"
    assert measure.symbol_args("f", 2000, ("--expand-folded",))[-3:] == ["--budget", "2000", "--expand-folded"]

    measure.write_run_meta(tmp_path, Path(sys.executable), 2000, append=False, engine_args=("--expand-folded",))

    assert json.loads((tmp_path / measure.RUN_FILE).read_text())["engine_args"] == ["--expand-folded"]
    with pytest.raises(SystemExit):
        measure.write_run_meta(tmp_path, Path(sys.executable), 2000, append=True, engine_args=())


def test_a_replay_draws_the_plan_of_every_repository_the_run_tried(tmp_path: Path):
    rows = [
        {"repo": "click", "commit": "a", "status": "measured"},
        {"repo": "hono", "commit": "b", "status": "measured"},
        {"repo": "fd", "commit": "c", "status": "excluded"},
        {"repo": "click", "commit": "d", "status": "measured"},
    ]
    (tmp_path / "commits.jsonl").write_text("".join(json.dumps(r) + "\n" for r in rows))

    assert measure.replayed_repositories(tmp_path) == ["click", "fd", "hono"]


def test_the_users_of_an_added_definition_inside_the_range_are_not_scored_and_those_of_an_edited_one_are():
    users = [Relation("m.py::caller", "m.py::target", "calls", 5), Relation("m.py::outside", "m.py::target", "calls", 9)]

    edited = measure.mark_in_diff(users, {"m.py::caller"}, {})
    added = measure.mark_in_diff(users, {"m.py::caller"}, {}, added=True)

    assert [(r.from_key, r.in_diff, r.moved) for r in edited] == [("m.py::caller", False, ("R14",)), ("m.py::outside", False, ())]
    assert [(r.from_key, r.in_diff) for r in added] == [("m.py::caller", True), ("m.py::outside", False)]


def test_a_replay_serves_stored_answers_and_replays_a_recorded_failure_but_never_asks_an_engine(tmp_path: Path):
    from corpus import load_corpus

    corpus = load_corpus()
    old = tmp_path / "old"
    kept = measure.answer_path(old, corpus.repos[0].name, "abc", "impact")
    kept.parent.mkdir(parents=True)
    kept.write_text('{"asked": false}')
    failed = {"repo": corpus.repos[0].name, "commit": "abc", "symbol_error": "timeout"}
    replay = measure.Replay(old, [failed], [])
    run = measure.RepoRun(corpus, corpus.repos[0], tmp_path, measure.Sink(tmp_path / "out"), None, False, False, 0, None, replay)

    stored = measure.engine_answer(run, "abc", "impact", tmp_path, [])
    lost = measure.engine_answer(run, "abc", "symbol-f", tmp_path, ["--symbol", "f"])

    assert stored.data == {"asked": False}
    assert (lost.ok, lost.error) == (False, "timeout")
    assert measure.answer_path(tmp_path / "out", corpus.repos[0].name, "abc", "impact").exists()  # the new run is whole


def test_unfold_is_passed_to_an_engine_that_knows_it_and_only_once(tmp_path: Path):
    knows = tmp_path / "knows"
    knows.write_text('#!/bin/sh\necho "      --unfold   list every row"\n')
    knows.chmod(0o755)
    older = tmp_path / "older"
    older.write_text('#!/bin/sh\necho "      --budget N"\n')
    older.chmod(0o755)

    assert measure.engine_arguments(knows, (), folded=False) == ("--unfold",)
    assert measure.engine_arguments(knows, ("--unfold",), folded=False) == ("--unfold",)
    assert measure.engine_arguments(knows, ("--x",), folded=False) == ("--x", "--unfold")
    assert measure.engine_arguments(knows, (), folded=True) == ()
    assert measure.engine_arguments(older, (), folded=False) == ()
    assert measure.engine_arguments(tmp_path / "missing", (), folded=False) == ()


def test_a_scored_impact_answer_writes_one_silent_loss_row_with_every_missing_definition(tmp_path: Path):
    from answer import Answer
    from compare import missing_definition
    from model import Definition

    assert "silent_loss.jsonl" in measure.RESULT_FILES
    lost = Definition("m.py", "function", "lost", (), 1, 3, 0, 2, "()", "h", "s")
    other = Definition("m.py", "function", "other", (), 5, 7, 4, 2, "()", "h", "s")
    answer = Answer({}, [], set(), False, unnamed_omitted=1)
    sink = measure.Sink(tmp_path)

    measure.write_silent_loss(
        sink, {"repo": "r", "commit": "c1", "mode": "impact"}, [missing_definition(d, answer) for d in (lost, other)], answer
    )
    measure.write_silent_loss(sink, {"repo": "r", "commit": "c2", "mode": "impact"}, [], answer)

    first, second = (json.loads(line) for line in (tmp_path / "silent_loss.jsonl").read_text().splitlines())
    assert (first["commit"], first["missing"], first["unnamed_omitted"], first["silent"]) == ("c1", 2, 1, 1)
    assert [d["target"] for d in first["definitions"]] == [lost.key, other.key]
    assert (second["missing"], second["silent"], second["definitions"]) == (0, 0, [])  # a witnessed zero


def test_a_measure_run_that_excludes_a_commit_keeps_the_failed_build_log_under_its_out(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
):
    repo_dir = tmp_path / "repo"
    repo_dir.mkdir()
    subprocess.run(["git", "init", "-q", "-b", "main"], cwd=repo_dir, env=gitrepo.git_env(), check=True)
    for n in range(2):
        commit(repo_dir, {"go.mod": "module t\n", "a.go": f"package a // {n}\n"}, f"c{n}")
    head = gitrepo.git("rev-parse", "HEAD", cwd=repo_dir).strip()
    base = gitrepo.parent_of(repo_dir / ".git", head)
    monkeypatch.setattr(indexing, "CACHE", tmp_path / "cache")
    monkeypatch.setattr(measure, "CACHE", tmp_path / "cache")
    script = "echo What went wrong >&2; i=0; while [ $i -lt 100 ]; do echo padding-$i; i=$((i+1)); done; exit 1"
    monkeypatch.setitem(runners.PLANNERS, "go", lambda ctx: runners.Plan(["sh", "-c", script], {"PATH": os.environ["PATH"]}))
    out = tmp_path / "out"
    run = measure.RepoRun(
        load_corpus(), Repo("t", "", "go", head, "MIT"), repo_dir / ".git", measure.Sink(out), Path("engine"), False, False, 0
    )
    record: dict = {}

    assert measure.prepare(run, base, head, record) is None

    assert record["reason"].startswith("base: indexer exited 1") and "; head: indexer exited 1" in record["reason"]
    said = capsys.readouterr().err
    for side, sha in (("base", base), ("head", head)):
        kept = out / "stderr" / f"t-{sha[:12]}-{side}.log"
        assert "What went wrong" in kept.read_text() and "padding-99" in kept.read_text()
        assert f"the index build's log is kept at {kept}" in said


def test_the_exported_trees_of_a_commit_are_dropped_with_its_partial_leftovers_and_a_neighbours_stay(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    repo_dir = tmp_path / "repo"
    repo_dir.mkdir()
    subprocess.run(["git", "init", "-q", "-b", "main"], cwd=repo_dir, env=gitrepo.git_env(), check=True)
    shas = []
    for number in range(3):
        commit(repo_dir, {"m.py": f"a = {number}\n"}, f"c{number}")
        shas.append(subprocess.run(["git", "rev-parse", "HEAD"], cwd=repo_dir, capture_output=True, text=True).stdout.strip())
    monkeypatch.setattr(measure, "CACHE", tmp_path / "cache")
    trees = tmp_path / "cache" / "trees" / "t"
    for sha in shas:
        gitrepo.export_tree(repo_dir / ".git", sha, trees / sha)
    (trees / f"{shas[1]}.partial").mkdir()
    (trees / shas[1] / "node_modules").mkdir()

    measure.drop_trees(repo_dir / ".git", "t", shas[1])

    assert sorted(path.name for path in trees.iterdir()) == [shas[2]]


def test_a_repository_whose_indexer_times_out_is_not_measured_any_further(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
):
    repo_dir = tmp_path / "repo"
    repo_dir.mkdir()
    subprocess.run(["git", "init", "-q", "-b", "main"], cwd=repo_dir, env=gitrepo.git_env(), check=True)
    for n in range(4):
        commit(repo_dir, {"go.mod": "module t\n", "a.go": f"package a // {n}\n"}, f"c{n}")
    head = gitrepo.git("rev-parse", "HEAD", cwd=repo_dir).strip()
    for module in (indexing, measure):
        monkeypatch.setattr(module, "CACHE", tmp_path / "cache")
    runs = tmp_path / "runs"
    plan = runners.Plan(["sh", "-c", f'echo run >> "{runs}"; exec sleep 60'], {"PATH": os.environ["PATH"]})
    monkeypatch.setitem(runners.PLANNERS, "go", lambda ctx: plan)
    corpus = dataclasses.replace(load_corpus(), index_seconds=1)
    run = measure.RepoRun(
        corpus, Repo("t", "", "go", head, "MIT"), repo_dir / ".git", measure.Sink(tmp_path / "out"), Path("none"), False, False, 0
    )

    measured, tried = measure.measure_repo(run, 3)

    rows = [json.loads(line) for line in (tmp_path / "out" / "commits.jsonl").read_text().splitlines()]
    assert (measured, tried) == (0, 3) and runs.read_text().count("run") == 1
    assert [(row["status"], row["reason"]) for row in rows] == [("excluded", "base: timeout")]
    assert run.stopped == "timeout"
    assert "[t] not indexed: timeout; the other 2 commits are not tried" in capsys.readouterr().out


def test_a_use_of_a_removed_definition_on_a_line_the_range_rewrites_is_not_scored_and_one_on_an_untouched_line_is():
    users = [Relation("m.go::reader", "m.go::field", "reads", 5), Relation("m.go::reader", "m.go::field", "reads", 9)]

    marked = measure.mark_in_diff(users, {"m.go::reader"}, {"m.go": {5}}, removed=True)
    edited = measure.mark_in_diff(users, {"m.go::reader"}, {"m.go": {5}})

    assert [(r.site, r.in_diff, r.moved) for r in marked] == [(5, True, ()), (9, False, ("R14",))]
    assert [(r.site, r.in_diff) for r in edited] == [(5, False), (9, False)]


def test_a_definition_the_answer_states_moved_is_paid_by_identity_in_a_measured_commit(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    """`run` left a.py; two `run` arrived with other bodies, so no pairing of the changes takes it. The answer states one
    arrival `origin: moved`: that pays the removal, and the other arrival is still lost."""
    from test_enclosure import SCHEMA, a_range

    from truth import Snapshot

    def body(n: int) -> str:
        return f"def run():\n    return {n}\n"

    prepared = a_range(
        tmp_path, {"a.py": body(1), "keep.py": "x = 1\n"}, {"a.py": None, "b.py": body(2), "c.py": body(3)}, "python"
    )
    moved = {"path": "b.py", "symbol": "run", "lines": "1-2", "kind": "function", "change": {"kind": "edited", "origin": "moved"}}
    answer = measure.Run(True, {"schema": SCHEMA, "definitions": [moved], "empty": False, "summary": {"shed": 0}}, 0.0)
    corpus = load_corpus()
    run = measure.RepoRun(
        corpus, Repo("t", "", "python", "h", "MIT"), tmp_path, measure.Sink(tmp_path / "out"), None, False, False, 0
    )
    run.replay = measure.Replay(tmp_path, [], [])
    monkeypatch.setattr(measure, "prepare", lambda *_: prepared)
    monkeypatch.setattr(measure, "engine_answer", lambda *_: answer)
    monkeypatch.setattr(measure, "relations_to", lambda *_: [])
    monkeypatch.setattr(gitrepo, "parent_of", lambda *_: "base")
    monkeypatch.setattr(Snapshot, "symbols_of", lambda *_: {"s"})

    measure.measure_commit(run, "head", random.Random(0))

    [row] = measure.read_rows(tmp_path / "out" / "silent_loss.jsonl")
    lost = [d["target"] for d in row["definitions"]]
    assert "a.py::run" not in lost
    assert "c.py::run" in lost


@pytest.mark.skipif(os.geteuid() == 0, reason="root can delete what it likes")
def test_a_snapshot_the_run_cannot_delete_stops_the_run_and_is_not_read_as_the_next_budgets_tree(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    repo_dir = tmp_path / "repo"
    repo_dir.mkdir()
    subprocess.run(["git", "init", "-q", "-b", "main"], cwd=repo_dir, env=gitrepo.git_env(), check=True)
    shas = []
    for number in range(2):
        commit(repo_dir, {"A.java": f"class A {{ int f() {{ return {number}; }} }}\n"}, f"c{number}")
        shas.append(subprocess.run(["git", "rev-parse", "HEAD"], cwd=repo_dir, capture_output=True, text=True).stdout.strip())
    monkeypatch.setattr(measure, "CACHE", tmp_path / "cache")
    trees = tmp_path / "cache" / "trees" / "t"
    head = gitrepo.export_tree(repo_dir / ".git", shas[1], trees / shas[1])
    gitrepo.export_tree(repo_dir / ".git", shas[0], trees / shas[0])
    locked = head / "build" / "classes"
    locked.mkdir(parents=True)
    (locked / "A.class").write_bytes(b"\xca\xfe")
    locked.chmod(0o555)
    try:
        with pytest.raises(OSError):
            measure.drop_trees(repo_dir / ".git", "t", shas[1])

        again = gitrepo.export_tree(repo_dir / ".git", shas[1], trees / shas[1])

        assert (again / "A.java").is_file()
    finally:
        for husk in trees.glob("*.removing/build/classes"):
            husk.chmod(0o755)


def test_a_tree_that_holds_none_of_the_changed_files_is_refused_and_one_that_holds_some_is_not(tmp_path: Path):
    (tmp_path / "src").mkdir()
    (tmp_path / "src" / "A.java").write_text("class A {}\n")

    measure.require_sources(tmp_path, ["src/A.java", "src/Gone.java"])
    measure.require_sources(tmp_path, [None])
    measure.require_sources(tmp_path, [])
    with pytest.raises(RuntimeError, match="holds none of the 2 files"):
        measure.require_sources(tmp_path / "emptied", ["src/A.java", "src/B.java"])
