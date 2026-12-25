"""The `ext` evidence writer over synthetic output of the external-corpus harness, judged by the real judge."""

from __future__ import annotations

import json
from pathlib import Path
from typing import Any

import pytest

from tests.test_gate_evidence import POLICY, SHA, judge, main_with

SUITES = POLICY["ext"]["suites"]
REVIEWED = POLICY["ext"]["reviewed"]
CASE = "args/synthetic"
RAW = "main -> main.f"
LISTED = f"pycg {CASE}: {RAW}"


def edge(verdict: str = "found", mode: str = "symbol", case: str = CASE, raw: str = RAW, **fields: Any) -> dict[str, Any]:
    return {"case": case, "raw": raw, "mode": mode, "verdict": verdict, **fields}


def answered(build: str) -> dict[str, Any]:
    return {"case": CASE, "answer": {"provenance": {"engine": {"build": build}}}}


def harness(directory: Path, rows: dict[str, list[dict[str, Any]]] | None = None, builds: dict[str, str] | None = None) -> Path:
    directory.mkdir()
    for suite in SUITES:
        judged = (rows or {}).get(suite, [edge(raw=f"{suite} -> found")])
        answers = [answered((builds or {}).get(suite, SHA)), {"case": CASE, "answer": None}]
        for name, lines in ((f"{suite}.jsonl", answers), (f"{suite}.judged.jsonl", judged)):
            (directory / name).write_text("".join(json.dumps(line) + "\n" for line in lines), encoding="utf-8")
    return directory


def collected(monkeypatch: pytest.MonkeyPatch, tmp_path: Path, out: Path, *argv: str) -> dict[str, Any]:
    assert main_with(monkeypatch, tmp_path, "ext", "--dir", str(out), *argv)() == 0
    return json.loads((tmp_path / "evidence" / SHA / "ext.json").read_text("utf-8"))


def verdicts(data: dict[str, Any]) -> dict[str, str]:
    return {row.check: row.verdict for row in judge.judged_rows("ext", POLICY["ext"], data, {})}


def red(data: dict[str, Any]) -> set[str]:
    return {check for check, verdict in verdicts(data).items() if verdict != judge.GREEN}


class TestWhatIsCounted:
    def test_a_found_edge_counts_nothing_and_every_row_of_the_gate_is_green(self, tmp_path, monkeypatch):
        data = collected(monkeypatch, tmp_path, harness(tmp_path / "out"))
        assert (data["judged"], data["strict"]) == (len(SUITES), 0)
        assert data["unresolved_false_absences"] == data["unanswered"] == data["missing_suites"] == []
        assert red(data) == set()

    @pytest.mark.parametrize(
        "row",
        [
            edge("FALSE-ABSENCE", hedges=[]),
            edge("gap", hedges=["bound-model"]),
            edge("gap", hedges=["bound-model", "callers-inexact"]),
        ],
    )
    def test_an_unlisted_edge_with_no_hedge_beyond_the_soft_ones_is_a_false_absence(self, tmp_path, monkeypatch, row):
        data = collected(monkeypatch, tmp_path, harness(tmp_path / "out", {"pycg": [row]}))
        assert data["strict"] == 1
        assert data["unresolved_false_absences"] == [LISTED]
        assert red(data) == {"unresolved_false_absences"}

    @pytest.mark.parametrize(
        "row",
        [
            edge("gap", hedges=["spelled"]),
            edge("gap", hedges=["bound-model", "named"]),
            edge("FALSE-ABSENCE", hedges=[], prohibited=True),
        ],
    )
    def test_an_edge_hedged_otherwise_or_prohibited_is_not_one(self, tmp_path, monkeypatch, row):
        data = collected(monkeypatch, tmp_path, harness(tmp_path / "out", {"pycg": [row]}))
        assert (data["strict"], data["unresolved_false_absences"]) == (0, [])

    def test_one_edge_judged_in_two_modes_counts_once(self, tmp_path, monkeypatch):
        rows = [edge("FALSE-ABSENCE", mode, hedges=[]) for mode in ("symbol", "impact")]
        data = collected(monkeypatch, tmp_path, harness(tmp_path / "out", {"pycg": rows}))
        assert data["judged"] == len(SUITES) + 1
        assert (data["strict"], data["unresolved_false_absences"]) == (1, [LISTED])

    def test_an_edge_the_harness_got_no_answer_for_is_unanswered_once_and_is_not_green(self, tmp_path, monkeypatch):
        rows = [edge("no-answer", mode, err="timeout") for mode in ("symbol", "impact")]
        data = collected(monkeypatch, tmp_path, harness(tmp_path / "out", {"pycg": rows}))
        assert (data["strict"], data["unanswered"]) == (0, [LISTED])
        assert red(data) == {"unanswered"}

    def test_a_reviewed_edge_is_strict_and_no_false_absence(self, tmp_path, monkeypatch):
        known = REVIEWED[0]
        rows = {known["suite"]: [edge("FALSE-ABSENCE", case=known["case"], raw=known["raw"], hedges=[])]}
        data = collected(monkeypatch, tmp_path, harness(tmp_path / "out", rows))
        assert (data["strict"], data["unresolved_false_absences"]) == (1, [])
        assert red(data) == set()

    def test_a_reviewed_edge_that_no_longer_appears_is_named_and_fails_nothing(self, tmp_path, monkeypatch, capsys):
        data = collected(monkeypatch, tmp_path, harness(tmp_path / "out"))
        gone = sorted(f"{row['suite']} {row['case']}: {row['raw']}" for row in REVIEWED)
        assert sorted(data["gone"]) == gone
        said = capsys.readouterr().err
        assert all(f"ext: reviewed row no longer appears: {row}" in said for row in gone)
        assert red(data) == set()

    @pytest.mark.parametrize("lost", [".jsonl", ".judged.jsonl", "rows"])
    def test_a_suite_with_no_judged_row_is_missing_and_its_reviewed_edges_are_not_gone(self, tmp_path, monkeypatch, lost):
        out = harness(tmp_path / "out", {"jcg-java": []} if lost == "rows" else None)
        if lost != "rows":
            (out / f"jcg-java{lost}").unlink()
        data = collected(monkeypatch, tmp_path, out)
        assert data["missing_suites"] == ["jcg-java"]
        assert not [row for row in data["gone"] if row.startswith("jcg-java ")]
        assert red(data) == {"missing_suites"}

    def test_the_judge_says_not_measured_for_each_field_it_reads_once_it_is_removed(self, tmp_path, monkeypatch):
        data = collected(monkeypatch, tmp_path, harness(tmp_path / "out"))
        for field in verdicts(data):
            removed = {key: value for key, value in data.items() if key != field}
            assert verdicts(removed)[field] == judge.UNMEASURED, field


class TestWhatIsRefused:
    def test_answers_of_two_builds_are_refused(self, tmp_path, monkeypatch):
        out = harness(tmp_path / "out", builds={"jcg-js": "d" * 40})
        with pytest.raises(SystemExit, match="one commit's build"):
            collected(monkeypatch, tmp_path, out)

    def test_a_build_that_is_no_full_commit_is_refused(self, tmp_path, monkeypatch):
        out = harness(tmp_path / "out", builds=dict.fromkeys(SUITES, "c" * 9))
        with pytest.raises(SystemExit, match="one commit's build"):
            collected(monkeypatch, tmp_path, out)

    def test_a_sha_other_than_the_build_of_the_answers_is_refused(self, tmp_path, monkeypatch):
        out = harness(tmp_path / "out")
        with pytest.raises(SystemExit, match="were built from"):
            collected(monkeypatch, tmp_path, out, "--sha", "d" * 40)
        assert collected(monkeypatch, tmp_path, out, "--sha", SHA)["judged"] == len(SUITES)

    def test_ext_without_the_directory_is_refused(self, tmp_path, monkeypatch, capsys):
        with pytest.raises(SystemExit) as refused:
            main_with(monkeypatch, tmp_path, "ext")()
        assert refused.value.code == 2
        assert "ext needs --dir" in capsys.readouterr().err
