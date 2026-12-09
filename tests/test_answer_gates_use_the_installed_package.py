"""No answer gate drives the release binary: the oracle, the hedge, the determinism answers and the doors measure
what a user installs (`eval/installed-wheel.sh`). The release binary stays for callgrind and strace cells, and as
the doors' reference cell, which is a downloaded release asset."""

from __future__ import annotations

from pathlib import Path

import pytest
import yaml

PROJECT_ROOT = Path(__file__).resolve().parent.parent
WORKFLOWS = PROJECT_ROOT / ".github" / "workflows"
NATIVE = "target/release/diffctx"
BINS = "bins/"

# workflow -> jobs that read answers (None: every job)
ANSWER_JOBS: dict[str, set[str] | None] = {
    "oracle.yml": None,
    "doors.yml": None,
    "scoreboard.yml": {"hedge", "determinism"},
}


def _runs(workflow: str, job: str) -> list[str]:
    doc = yaml.safe_load((WORKFLOWS / workflow).read_text(encoding="utf-8"))
    return [str(step.get("run", "")) for step in doc["jobs"][job].get("steps", [])]


def _answer_jobs() -> list[tuple[str, str]]:
    found = []
    for workflow, jobs in ANSWER_JOBS.items():
        doc = yaml.safe_load((WORKFLOWS / workflow).read_text(encoding="utf-8"))
        found += [(workflow, job) for job in doc["jobs"] if jobs is None or job in jobs]
    return found


@pytest.mark.parametrize(("workflow", "job"), _answer_jobs())
def test_an_answer_job_never_names_the_release_binary(workflow, job):
    for run in _runs(workflow, job):
        assert NATIVE not in run, (workflow, job)


def test_the_hedge_reads_only_the_installed_wheel():
    assert not any(BINS in run for run in _runs("scoreboard.yml", "hedge"))


def test_the_determinism_answers_come_from_the_installed_wheel_and_only_callgrind_from_the_binary():
    calls = [line for run in _runs("scoreboard.yml", "determinism") for line in run.splitlines() if "determinism.sh" in line]
    assert len(calls) == 1
    assert calls[0].split()[2] == '"$HEAD_BIN"', calls[0]


def test_the_oracle_scripts_name_no_native_build():
    scripts = [*sorted((PROJECT_ROOT / "eval" / "oracle").glob("*.py")), PROJECT_ROOT / "eval" / "oracle" / "run.sh"]
    for script in scripts:
        code = [line for line in script.read_text(encoding="utf-8").splitlines() if not line.lstrip().startswith("#")]
        assert not any(NATIVE in line for line in code), script.name
