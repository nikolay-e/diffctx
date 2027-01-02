"""The soak collector counts what the owner decided. Every log line is written by hand, with invented repositories."""

from __future__ import annotations

import json
import subprocess
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

import pytest

from tests.test_gate_evidence import POLICY, SHA, gate, judge, main_with

VERSION = "9.9.9"
HOME = Path("/home/u")
MONDAY = 1796112000
QUILL = f"{HOME}/apps/quill"


def line(
    ts: int, call: str, *, repo: str = QUILL, stop: str = "-", outcome: str = "shown", review: int = 1, ms: int = 120
) -> str:
    return f"{ts} sess-1 PostToolUse commit - {outcome} {ms}ms {repo} call={call} roots=- review={review} stop={stop} {VERSION}"


def log(path: Path, lines: list[str]) -> Path:
    path.write_text("\n".join(lines) + "\n", encoding="utf-8")
    return path


def soaked(tmp_path: Path, lines: list[str]) -> dict[str, Any]:
    return gate.soak(gate.parse_hook_log([log(tmp_path / "hook-runs.log", lines)], VERSION), HOME)


def reviews(count: int, deadlines: int) -> list[str]:
    return [line(MONDAY + i, f"toolu_{i}", stop="deadline" if i < deadlines else "-") for i in range(count)]


def verdict(soak: dict[str, Any], check: str) -> str:
    return next(row.verdict for row in judge.judged_rows("soak", POLICY["soak"], soak, {}) if row.check == check)


def tagged_repository(path: Path, monkeypatch: pytest.MonkeyPatch) -> str:
    monkeypatch.setenv("GIT_CONFIG_GLOBAL", "/dev/null")
    path.mkdir()

    def git(*args: str) -> str:
        identity = ["-c", "user.name=t", "-c", "user.email=t@example.invalid"]
        return subprocess.run(
            ["git", "-C", str(path), *identity, *args], capture_output=True, text=True, check=True
        ).stdout.strip()

    git("init", "-q")
    git("commit", "-q", "--allow-empty", "-m", "c")
    git("tag", f"v{VERSION}")
    return git("rev-parse", "HEAD")


def test_a_sha_that_is_not_the_one_of_the_version_tag_is_refused(tmp_path, monkeypatch, capsys):
    head = tagged_repository(tmp_path / "clone", monkeypatch)
    hooks = log(tmp_path / "hook-runs.log", [line(MONDAY, "toolu_a")])
    args = ["soak", "--log", str(hooks), "--version", VERSION, "--git-dir", str(tmp_path / "clone")]
    with pytest.raises(SystemExit):
        main_with(monkeypatch, tmp_path, *args, "--sha", SHA)()
    assert f"tag v{VERSION} is {head}" in capsys.readouterr().err
    assert not (tmp_path / "evidence").exists()
    for given in ([], ["--sha", head]):
        assert main_with(monkeypatch, tmp_path, *args, *given)() == 0
        assert json.loads((tmp_path / "evidence" / head / "soak.json").read_text("utf-8"))["sha"] == head


def test_a_review_in_two_copies_of_the_log_is_counted_once(tmp_path):
    first = line(MONDAY, "toolu_a")
    shared = line(MONDAY + 1, "toolu_b", stop="deadline", outcome="error:panic")
    nameless = line(MONDAY + 2, "-", outcome="late")
    other_nameless = line(MONDAY + 3, "-", outcome="late")
    older = log(tmp_path / "hook-runs.log.1", [first, shared, nameless])
    current = log(tmp_path / "hook-runs.log", [shared, nameless, other_nameless])
    soak = gate.soak(gate.parse_hook_log([older, current], VERSION), HOME)
    assert (soak["fires"], soak["reviews"]) == (4, 4)
    assert (soak["partial_deadline"], soak["delivery_breaks"]) == (1, 1)


def test_two_lines_of_one_call_are_one_review_and_keep_its_stop(tmp_path):
    twice = [line(MONDAY, "toolu_a"), line(MONDAY, "toolu_a", stop="deadline", ms=20000)]
    soak = soaked(tmp_path, [*twice, line(MONDAY + 1, "toolu_a", outcome="recorded", review=0), line(MONDAY + 2, "toolu_b")])
    assert (soak["reviews"], soak["partial_deadline"], soak["partial_limit"]) == (2, 1, 0)


@pytest.mark.parametrize(("count", "expected"), [(400, judge.GREEN), (399, judge.RED)])
def test_the_deadline_share_is_compared_unrounded(tmp_path, count, expected):
    assert verdict(soaked(tmp_path, reviews(count, 4)), "partial_deadline_share") == expected


def test_25_december_and_1_january_are_no_working_days(tmp_path):
    days = [(2026, 12, 24), (2026, 12, 25), (2026, 12, 28), (2026, 12, 31), (2027, 1, 1)]
    lines = [line(int(datetime(*day, 12, tzinfo=UTC).timestamp()), f"toolu_{i}") for i, day in enumerate(days)]
    soak = soaked(tmp_path, lines)
    assert (soak["working_days"], soak["days_with_reviews"], soak["reviews"]) == (3, 5, 5)


def test_a_review_in_a_worktree_inside_the_apps_checkout_is_not_one_of_the_checkout(tmp_path):
    places = [f"{HOME}/apps", f"{HOME}/apps/.claude/worktrees/probe", f"{HOME}/.worktrees/apps/quill-fix"]
    soak = soaked(tmp_path, [line(MONDAY + i, f"toolu_{i}", repo=repo) for i, repo in enumerate(places)])
    assert (soak["apps_reviews"], soak["apps_worktree_reviews"]) == (1, 2)
    assert {k: v["reviews"] for k, v in soak["per_checkout"].items()} == {"main": 1, "worktree": 2}


def test_stops_are_reported_by_checkout_and_repository_and_a_limit_is_no_deadline(tmp_path):
    linked = f"{HOME}/.worktrees/apps/quill-fix"
    nested = "/srv/lantern/.claude/worktrees/probe"
    soak = soaked(
        tmp_path,
        [
            line(MONDAY, "toolu_a", stop="deadline", outcome="partial"),
            line(MONDAY + 1, "toolu_b", repo=linked, stop="limit", outcome="too-wide"),
            line(MONDAY + 2, "toolu_c", repo=linked),
            line(MONDAY + 3, "toolu_d", repo=nested, stop="deadline", outcome="timeout"),
        ],
    )
    assert (soak["partial_deadline"], soak["partial_limit"], soak["outcomes"]["too-wide"]) == (2, 1, 1)
    assert soak["per_checkout"] == {
        "main": {"reviews": 1, "partial_deadline": 1, "partial_limit": 0},
        "worktree": {"reviews": 3, "partial_deadline": 1, "partial_limit": 1},
    }
    assert {row["repo"]: (row["partial_deadline"], row["partial_limit"]) for row in soak["per_repo"]} == {
        QUILL: (1, 0),
        linked: (0, 1),
        nested: (1, 0),
    }


@pytest.mark.parametrize(("stops", "warned"), [(4, True), (3, False)])
def test_a_mark_of_early_stops_warns_and_judges_nothing(tmp_path, monkeypatch, capsys, stops, warned):
    hooks = log(tmp_path / "hook-runs.log", reviews(500, stops))
    args = ["soak", "--log", str(hooks), "--version", VERSION, "--sha", SHA, "--git-dir", str(tmp_path)]
    assert main_with(monkeypatch, tmp_path, *args)() == 0
    soak = json.loads((tmp_path / "evidence" / SHA / "soak.json").read_text("utf-8"))
    assert verdict(soak, "partial_deadline_share") == judge.GREEN
    expected = f"{stops} deadline stops in the first 100 reviews (mark: 4 at 100)"
    assert (expected in capsys.readouterr().err) is warned
    assert soak["looks"] == ([expected] if warned else [])
