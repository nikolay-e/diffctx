"""The evidence writers of the release gates, over recorded runs.

`gh` is the one thing outside our control: `FakeGithub` answers with the shapes of a finished full CI run (job list and the
log excerpts under `fixtures/gate_evidence/`, taken from the run for rc.2), a mutants verdict artifact and a blind round's
counters, through the seams of `Github` (runs, job logs, artifacts listed and downloaded by id, files at a commit). Everything
else, the log parsing, the checks of a round, the hashes and the files written, is the real code.
"""

from __future__ import annotations

import argparse
import hashlib
import importlib.util
import io
import json
import stat
import subprocess
import sys
import tomllib
import zipfile
from collections.abc import Callable
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

import pytest

ROOT = Path(__file__).parent.parent
FIXTURES = Path(__file__).parent / "fixtures" / "gate_evidence"
SHA = "c" * 40
RC3 = "651264008f055a57721ec0fb5d0022bbcf5afbe6"  # pragma: allowlist secret
BEFORE_RC3 = "7359ab1a95bf9a23a7f17e8e7bc84ab63ded8368"  # pragma: allowlist secret
MACOS = "Rust diffctx tests (macos-latest, platform)"
SHARD = "Rust diffctx tests (ubuntu-latest, {}/3)"
PYTEST = "test (ubuntu-latest, 3.12)"
STARTED = "2026-12-03T14:00:00Z"
ARTIFACT_AT = "2026-12-03T14:30:00Z"
DRAW_PATH = "eval/oracle/seeds/draw.toml"
DRAW = "[[set]]\nnumber = 2\nholdout = false\n\n[[set]]\nnumber = 3\nholdout = true\n"


def _load():
    spec = importlib.util.spec_from_file_location("gate_evidence", ROOT / "scripts" / "gate_evidence.py")
    module = importlib.util.module_from_spec(spec)
    sys.modules["gate_evidence"] = module
    spec.loader.exec_module(module)
    return module


gate = _load()


def _load_judge():
    spec = importlib.util.spec_from_file_location("release_gate", ROOT / "scripts" / "release_gate.py")
    module = importlib.util.module_from_spec(spec)
    sys.modules["release_gate"] = module
    spec.loader.exec_module(module)
    return module


judge = _load_judge()
POLICY = tomllib.loads((ROOT / "eval" / "oracle" / "release.toml").read_text(encoding="utf-8"))


def ci_run() -> dict[str, Any]:
    return json.loads((FIXTURES / "ci_run.json").read_text(encoding="utf-8"))


CI_LOGS = {
    MACOS: "rust_macos_platform.log",
    SHARD.format(1): "rust_ubuntu_shard.log",
    SHARD.format(2): "rust_ubuntu_shard_without_it.log",
    SHARD.format(3): "rust_ubuntu_shard_without_it.log",
    PYTEST: "pytest_ubuntu.log",
    "Identity corpus": "identity_corpus.log",
}


REQUIRED = ["Identity corpus", "Rust diffctx tests (macos-latest, platform)", "plan / Plan"]


def digest_of(files: dict[str, Any]) -> str:
    return hashlib.sha256(json.dumps(files, sort_keys=True).encode()).hexdigest()


class FakeGithub:
    """`gh` answering from recorded material: job logs by job name, artifacts as {name: {file: content}} per run, files per commit."""

    def __init__(
        self,
        run: dict[str, Any],
        logs: dict[str, str] | None = None,
        artifacts=None,
        earlier=(),
        files: dict[str, dict[str, str]] | None = None,
        required: list[str] | None = None,
    ) -> None:
        self.required = REQUIRED if required is None else required
        self.runs_by_id = {run.get("databaseId", 1): run}
        self.run_json = run
        self.logs = logs if logs is not None else {name: (FIXTURES / file).read_text("utf-8") for name, file in CI_LOGS.items()}
        self.earlier = list(earlier)
        self.logs_by_job: dict[int, str] = {}
        self.files = files or {}
        self.rows: dict[int, list[dict[str, Any]]] = {}
        self.contents: dict[int, dict[str, Any]] = {}
        self.names: dict[int, str] = {}
        self.next_id = 100
        self.read: list[dict[str, Any]] = []
        self.downloaded: list[str] = []
        for name, content in (artifacts or {}).items():
            self.add_artifact(run.get("databaseId", 1), name, content)

    def add_artifact(
        self, run_id: int, name: str, files: dict[str, Any], created_at: str = ARTIFACT_AT, digest: str | None = None
    ) -> int:
        self.next_id += 1
        self.rows.setdefault(run_id, []).append(
            {"id": self.next_id, "name": name, "created_at": created_at, "digest": digest or f"sha256:{digest_of(files)}"}
        )
        self.contents[self.next_id] = files
        self.names[self.next_id] = name
        return self.next_id

    def run(self, run_id: int) -> dict[str, Any]:
        return self.runs_by_id[run_id] if run_id in self.runs_by_id else self.run_json

    def job_log(self, job_id: int) -> str:
        if job_id in self.logs_by_job:
            return self.logs_by_job[job_id]
        job = next(j for r in [self.run_json, *self.runs_by_id.values()] for j in r["jobs"] if j["databaseId"] == job_id)
        return self.logs[job["name"]]

    def artifacts(self, run_id: int) -> list[dict[str, Any]]:
        return list(self.rows.get(run_id, []))

    def download_artifact(self, artifact_id: int, dest: Path) -> str:
        dest.mkdir(parents=True, exist_ok=False)
        self.downloaded.append(self.names[artifact_id])
        for relative, content in self.contents[artifact_id].items():
            target = dest / relative
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text(content if isinstance(content, str) else json.dumps(content), encoding="utf-8")
        return digest_of(self.contents[artifact_id])

    def file_at(self, sha: str, path: str) -> str | None:
        return self.files.get(sha, {}).get(path)

    def has_file(self, sha: str, path: str) -> bool | None:
        return None if sha not in self.files else path in self.files[sha]

    def required_checks(self) -> list[str] | None:
        return self.required

    def runs(self, workflow: str) -> list[dict[str, Any]]:
        return [{k: v for k, v in r.items() if k != "jobs"} for r in self.earlier]


def job(run: dict[str, Any], name: str) -> dict[str, Any]:
    return next(j for j in run["jobs"] if j["name"] == name)


def written(tmp_path: Path, gate_name: str, github: FakeGithub, run_id: int = 1, **asked: Any) -> dict[str, Any]:
    sha, files = gate.produce(gate_name, run_id, github, **asked)
    paths = gate.written(tmp_path, sha, files)
    return {p.relative_to(tmp_path).as_posix(): p.read_text("utf-8") for p in paths}


def as_json(files: dict[str, str], name: str) -> dict[str, Any]:
    return json.loads(files[name])


def without_reads(evidence: dict[str, Any]) -> dict[str, Any]:
    return {key: value for key, value in evidence.items() if key != "reads"}


class TestCi:
    def test_a_green_full_run_counts_its_jobs_and_stamps_the_head_sha(self, tmp_path):
        evidence = without_reads(as_json(written(tmp_path, "ci", FakeGithub(ci_run())), "ci.json"))
        assert evidence == {
            "sha": SHA,
            "run": 1,
            "run_conclusion": "success",
            "workflow": "diffctx CI",
            "jobs": 9,
            "failed": 0,
            "unfinished": 0,
            "skipped": 1,
            "skipped_names": ["Class test"],
            "required": REQUIRED,
            "required_unpassed": [],
        }

    def test_a_failed_job_and_an_unfinished_one_are_counted_and_a_skipped_one_is_neither(self, tmp_path):
        run = ci_run()
        job(run, "Identity corpus")["conclusion"] = "failure"
        job(run, MACOS).update(conclusion="", status="in_progress")
        evidence = as_json(written(tmp_path, "ci", FakeGithub(run)), "ci.json")
        assert (evidence["failed"], evidence["unfinished"], evidence["skipped"]) == (1, 1, 1)

    def test_a_cancelled_job_is_a_failure(self, tmp_path):
        run = ci_run()
        job(run, "Identity corpus")["conclusion"] = "cancelled"
        assert as_json(written(tmp_path, "ci", FakeGithub(run)), "ci.json")["failed"] == 1

    def judged(self, evidence: dict[str, Any]) -> dict[str, Any]:
        return {row.check: row.verdict for row in judge.judged_rows("ci", POLICY["ci"], evidence, {})}

    def test_a_required_check_that_was_skipped_is_unpassed_and_red_while_another_skipped_job_is_only_named(self, tmp_path):
        run = ci_run()
        job(run, "Identity corpus")["conclusion"] = "skipped"
        evidence = as_json(written(tmp_path, "ci", FakeGithub(run)), "ci.json")
        assert evidence["required_unpassed"] == ["Identity corpus"]
        assert evidence["skipped_names"] == ["Class test", "Identity corpus"]
        assert self.judged(evidence)["required_unpassed"] == judge.RED

    def test_all_required_checks_succeeded_and_a_skipped_job_outside_them_is_green(self, tmp_path):
        evidence = as_json(written(tmp_path, "ci", FakeGithub(ci_run())), "ci.json")
        assert evidence["skipped"] == 1
        assert set(self.judged(evidence).values()) == {judge.GREEN}

    def test_a_required_check_with_no_job_in_the_run_is_unpassed(self, tmp_path):
        evidence = as_json(written(tmp_path, "ci", FakeGithub(ci_run(), required=[*REQUIRED, "Lint & Type Check"])), "ci.json")
        assert evidence["required_unpassed"] == ["Lint & Type Check"]

    def test_protection_that_cannot_be_read_leaves_the_required_fields_out_and_the_judge_says_not_measured(self, tmp_path):
        github = FakeGithub(ci_run())
        github.required = None
        evidence = as_json(written(tmp_path, "ci", github), "ci.json")
        assert "required" not in evidence and "required_unpassed" not in evidence
        assert self.judged(evidence)["required_unpassed"] == judge.UNMEASURED

    def test_a_pull_request_run_of_the_sha_is_read_and_names_its_event(self, tmp_path):
        run = {**ci_run(), "event": "pull_request"}
        files = written(tmp_path, "ci", FakeGithub(run), sha=SHA)
        evidence = as_json(files, "ci.json")
        assert (evidence["event"], evidence["sha"], evidence["required_unpassed"]) == ("pull_request", SHA, [])

    def test_a_run_of_another_commit_than_the_one_asked_for_is_refused(self, tmp_path):
        with pytest.raises(SystemExit, match="was made on"):
            written(tmp_path, "ci", FakeGithub(ci_run()), sha="d" * 40)


def account(matches: int, use: int = 0, declaration: int = 0, not_ours: int = 0, gap: int = 0) -> str:
    row = {"identity": "account", "case": "c", "matches": matches, "use": use, "declaration": declaration}
    row |= {"not_ours": not_ours, "gap": gap, "remainder": matches - use - declaration - not_ours - gap}
    return json.dumps(row) + "\n"


def violation() -> str:
    return json.dumps({"identity": "violation", "case": "c", "kind": "k"}) + "\n"


def identity_evidence(tmp_path: Path, artifacts: dict[str, Any]) -> dict[str, Any]:
    return as_json(written(tmp_path, "identity-b", FakeGithub(ci_run(), artifacts=artifacts)), "identity_b.json")


def judged_remainder(evidence: dict[str, Any]) -> Any:
    return next(row for row in judge.judged_rows("identity_b", POLICY["identity_b"], evidence, {}) if row.check == "remainder")


class TestIdentityB:
    def test_the_identity_job_gives_its_result_line_and_the_sum_of_its_languages(self, tmp_path):
        evidence = as_json(written(tmp_path, "identity-b", FakeGithub(ci_run())), "identity_b.json")
        assert (evidence["rc"], evidence["passed"], evidence["failed"], evidence["violations"]) == (0, 17, 0, 0)
        assert evidence["cases"] == 1139 and evidence["without_account"] == 87
        assert "remainder" not in evidence, "a run without its identity report has no reading: the gate must not read it as 0"

    def test_a_failed_job_has_rc_one(self, tmp_path):
        run = ci_run()
        job(run, "Identity corpus")["conclusion"] = "failure"
        assert as_json(written(tmp_path, "identity-b", FakeGithub(run)), "identity_b.json")["rc"] == 1

    def test_a_log_without_the_result_or_the_tallies_leaves_those_fields_out(self, tmp_path):
        logs = {"Identity corpus": "Identity corpus\tUNKNOWN STEP\t2026-12-03T00:00:00.0000000Z nothing printed\n"}
        evidence = as_json(written(tmp_path, "identity-b", FakeGithub(ci_run(), logs)), "identity_b.json")
        assert set(evidence) == {"sha", "run", "rc", "reads"}

    def test_a_violation_is_summed(self, tmp_path):
        log = (
            (FIXTURES / "identity_corpus.log")
            .read_text("utf-8")
            .replace(
                "identity/cpp: 19 case(s) checked, 0 without an account, 0",
                "identity/cpp: 19 case(s) checked, 0 without an account, 2",
            )
        )
        evidence = as_json(written(tmp_path, "identity-b", FakeGithub(ci_run(), {"Identity corpus": log})), "identity_b.json")
        assert evidence["violations"] == 2

    def test_the_remainder_is_what_the_matches_leave_unrecorded_summed_over_the_accounts(self, tmp_path):
        report = account(matches=5, use=3, declaration=1) + account(matches=4, use=2, gap=1, not_ours=1) + violation()
        evidence = identity_evidence(tmp_path, {"identity-report": {"identity-report.jsonl": report}})
        assert evidence["remainder"] == 1

    def test_a_report_that_accounts_for_every_match_has_remainder_zero_and_the_judge_passes_it(self, tmp_path):
        report = account(matches=5, use=3, declaration=1, gap=1) + account(matches=2, not_ours=2)
        evidence = identity_evidence(tmp_path, {"identity-report": {"identity-report.jsonl": report}})
        assert evidence["remainder"] == 0
        assert judged_remainder(evidence).verdict == judge.GREEN

    def test_a_remainder_the_accounts_leave_is_red(self, tmp_path):
        report = account(matches=5, use=3) + account(matches=2)
        evidence = identity_evidence(tmp_path, {"identity-report": {"identity-report.jsonl": report}})
        assert evidence["remainder"] == 4
        assert judged_remainder(evidence).verdict == judge.RED

    def test_a_run_without_the_report_artifact_is_not_measured_not_zero(self, tmp_path):
        evidence = identity_evidence(tmp_path, {})
        assert "remainder" not in evidence
        assert judged_remainder(evidence).verdict == judge.UNMEASURED

    @pytest.mark.parametrize(
        "report",
        [
            account(matches=5, use=5)[:-40],
            account(matches=5, use=5) + '{"identity": "acc',
            account(matches=5, use=5) + "\n",
            "",
            violation(),
            json.dumps({"identity": "account", "matches": 5}) + "\n",
        ],
        ids=["truncated", "truncated-last", "blank-line", "empty", "no-account", "missing-counts"],
    )
    def test_a_report_that_cannot_be_read_whole_is_not_measured_not_zero(self, tmp_path, report):
        evidence = identity_evidence(tmp_path, {"identity-report": {"identity-report.jsonl": report}})
        assert "remainder" not in evidence


class TestDoors:
    def test_both_hook_property_jobs_and_the_parity_suite_of_a_green_run(self, tmp_path):
        evidence = as_json(written(tmp_path, "doors", FakeGithub(ci_run())), "doors.json")
        assert evidence["hook_property_bash3"] is True
        assert evidence["hook_property_bash5"] is True
        assert evidence["door_parity_mismatches"] == 0
        assert evidence["sources"]["hook_property_bash5"] == {"job": SHARD.format(1), "tests": 52}

    def test_a_failed_hook_property_job_is_false_not_missing(self, tmp_path):
        run = ci_run()
        job(run, MACOS)["conclusion"] = "failure"
        evidence = as_json(written(tmp_path, "doors", FakeGithub(run)), "doors.json")
        assert evidence["hook_property_bash3"] is False and evidence["hook_property_bash5"] is True

    def test_a_failing_result_line_in_a_green_job_is_false(self, tmp_path):
        logs = dict(FakeGithub(ci_run()).logs)
        logs[MACOS] = logs[MACOS].replace("test result: ok. 52 passed; 0 failed", "test result: FAILED. 51 passed; 1 failed")
        assert as_json(written(tmp_path, "doors", FakeGithub(ci_run(), logs)), "doors.json")["hook_property_bash3"] is False

    def test_a_run_whose_platform_shard_did_not_run_leaves_bash3_out(self, tmp_path):
        run = ci_run()
        run["jobs"] = [j for j in run["jobs"] if j["name"] != MACOS]
        evidence = as_json(written(tmp_path, "doors", FakeGithub(run)), "doors.json")
        assert "hook_property_bash3" not in evidence and evidence["hook_property_bash5"] is True

    def test_a_parity_suite_that_skipped_is_not_measured(self, tmp_path):
        logs = dict(FakeGithub(ci_run()).logs)
        logs[PYTEST] += "[gw0] [ 50%] SKIPPED tests/test_door_parity.py::test_impact_text_is_one_text[committed-2000]\n"
        assert "door_parity_mismatches" not in as_json(written(tmp_path, "doors", FakeGithub(ci_run(), logs)), "doors.json")

    def test_failed_parity_cases_are_the_mismatches(self, tmp_path):
        logs = dict(FakeGithub(ci_run()).logs)
        logs[PYTEST] += "[gw1] [ 60%] FAILED tests/test_door_parity.py::test_impact_text_is_one_text[staged-150] \n"
        logs[PYTEST] += "[gw1] [ 61%] ERROR tests/test_door_parity.py::test_impact_text_is_one_text[staged-2000] \n"
        assert as_json(written(tmp_path, "doors", FakeGithub(ci_run(), logs)), "doors.json")["door_parity_mismatches"] == 2

    def test_unequal_binary_and_result_counts_are_never_paired_by_adjacency(self):
        lines = gate.texts((FIXTURES / "rust_ubuntu_shard_without_it.log").read_text("utf-8"))
        assert gate.cargo_results(lines) == []


VERDICT = {"verdict": {"verdict.md": (FIXTURES / "mutants_verdict.txt").read_text("utf-8")}}


class TestMutations:
    def run(self, conclusion: str = "success") -> dict[str, Any]:
        return {"headSha": SHA, "jobs": [{"databaseId": 7, "name": "verdict", "conclusion": conclusion, "status": "completed"}]}

    def test_the_verdict_table_gives_kills_and_survivors_per_package(self, tmp_path):
        evidence = as_json(written(tmp_path, "mutations", FakeGithub(self.run(), artifacts=VERDICT)), "mutations.json")
        assert evidence["rc"] == 0
        assert evidence["killed"] == 601 + 119
        assert evidence["decide_survivors"] == 122 and evidence["occurrence_survivors"] == 81
        assert evidence["survived"] == 203 and evidence["unjudged"] == 0 and evidence["timeouts"] == 13

    def test_an_unjudged_mutant_is_a_survivor(self, tmp_path):
        table = VERDICT["verdict"]["verdict.md"].replace("| 122 | 5 | 0 | 0 |", "| 122 | 5 | 0 | 3 |")
        evidence = as_json(
            written(tmp_path, "mutations", FakeGithub(self.run(), artifacts={"verdict": {"verdict.md": table}})), "mutations.json"
        )
        assert evidence["decide_survivors"] == 125 and evidence["unjudged"] == 3

    def test_a_failed_verdict_job_with_no_artifact_has_only_its_rc(self, tmp_path):
        evidence = as_json(written(tmp_path, "mutations", FakeGithub(self.run("failure"))), "mutations.json")
        assert set(evidence) == {"sha", "run", "rc", "reads"} and evidence["rc"] == 1

    def test_a_run_with_no_verdict_job_writes_a_file_with_the_sha_only(self, tmp_path):
        evidence = as_json(written(tmp_path, "mutations", FakeGithub({"headSha": SHA, "jobs": []})), "mutations.json")
        assert set(evidence) == {"sha", "run", "reads"}


class TestChannelParity:
    def run(self) -> dict[str, Any]:
        return {
            "headSha": SHA,
            "jobs": [
                {
                    "databaseId": 9,
                    "name": "Every channel serves the released version",
                    "conclusion": "success",
                    "status": "completed",
                }
            ],
        }

    def logs(self, text: str) -> dict[str, str]:
        return {"Every channel serves the released version": text}

    def test_every_probe_line_is_a_channel_and_the_version_is_the_expected_one(self, tmp_path):
        log = (FIXTURES / "channel_parity.log").read_text("utf-8")
        evidence = as_json(written(tmp_path, "channel-parity", FakeGithub(self.run(), self.logs(log))), "channel_parity.json")
        assert evidence["version"] == "1.20.0" and evidence["mismatched"] == 0 and evidence["channels"] >= 20

    def test_a_failing_probe_is_a_mismatch(self, tmp_path):
        log = (FIXTURES / "channel_parity.log").read_text("utf-8").replace("Z ok   npm latest", "Z FAIL npm latest")
        evidence = as_json(written(tmp_path, "channel-parity", FakeGithub(self.run(), self.logs(log))), "channel_parity.json")
        assert evidence["mismatched"] == 1

    def test_a_log_without_probes_leaves_channels_and_mismatches_out(self, tmp_path):
        log = "Every channel serves the released version\tResolve the expected version\t2026-12-03T12:44:08.3180473Z expecting 2.0.0-rc.2 everywhere\n"
        evidence = as_json(written(tmp_path, "channel-parity", FakeGithub(self.run(), self.logs(log))), "channel_parity.json")
        assert evidence["version"] == "2.0.0-rc.2" and "mismatched" not in evidence and "channels" not in evidence


def plan_log(corpus: str = "corpus.toml", index_only: str = "", labels: str = "null") -> dict[str, str]:
    step = "Plan\tOne matrix entry per corpus repository\t2026-12-03T13:00:00.0000000Z"
    return {
        "Plan": "\n".join(
            [
                f'{step} corpora=("${{REQUESTED_CORPUS:-corpus.toml}}")',
                f'{step} [ "${{REQUESTED_INDEX_ONLY:-}}" = true ]',
                f"{step} labelled() {{ jq -e 'index($1)' <<< \"${{LABELS:-[]}}\"; }}",
                f"{step}   REQUESTED_CORPUS: {corpus}",
                f"{step}   REQUESTED_INDEX_ONLY: {index_only}",
                f"{step}   LABELS: {labels}",
            ]
        )
    }


def oracle_run(created: str = STARTED, run_id: int = 1, **fields: Any) -> dict[str, Any]:
    """A finished run of the oracle workflow with every required job and one measuring job green."""
    jobs = ["Plan", "Build diffctx", "Measure repo", "Report and gate"]
    return {
        "databaseId": run_id,
        "headSha": SHA,
        "headBranch": "main",
        "event": "workflow_dispatch",
        "workflowName": "oracle",
        "path": ".github/workflows/oracle.yml",
        "status": "completed",
        "conclusion": "success",
        "attempt": 1,
        "createdAt": created,
        "startedAt": created,
        "jobs": [
            {"databaseId": run_id * 10 + n, "name": name, "conclusion": "success", "status": "completed"}
            for n, name in enumerate(jobs)
        ],
    } | fields


def with_job(run: dict[str, Any], name: str, conclusion: str) -> dict[str, Any]:
    job(run, name)["conclusion"] = conclusion
    return run


def verdict(status: str = "pass") -> list[dict[str, Any]]:
    return [{"gate": "safety.false_fold", "status": status, "source": "go", "value": 0, "limit": "== 0", "detail": ""}]


def report(answers: int = 3) -> dict[str, Any]:
    return {"verdict": verdict(), "silent_loss": {"answers": answers}}


MEASURED = {"oracle-report-full": {f"{label}/report.json": report() for label in ("default", "uncapped")}}
BLIND_REPORT = {
    "oracle-report-full": {
        "blind/blind.json": {
            "schema": "diffctx.oracle-blind.v1",
            "budgets": {
                label: {"engine": "diffctx 2.0.0-rc.2", "groups": [], "repos": [], "verdict": verdict()}
                for label in ("default", "uncapped")
            },
        }
    }
}


class TestOracle:
    def test_both_budgets_get_their_report_and_the_sha_file_the_gate_reads(self, tmp_path):
        github = FakeGithub(oracle_run(), plan_log(), MEASURED)
        files = written(tmp_path, "oracle", github)
        assert sorted(files) == [
            "oracle-default/report.json",
            "oracle-default/sha",
            "oracle-uncapped/report.json",
            "oracle-uncapped/sha",
            "oracle.json",
        ]
        assert files["oracle-default/sha"] == SHA + "\n"
        assert as_json(files, "oracle-uncapped/report.json")["verdict"] == verdict()

    def test_the_round_says_which_run_attempt_workflow_and_ref_it_read(self, tmp_path):
        github = FakeGithub(oracle_run(attempt=2), plan_log(), MEASURED)
        evidence = as_json(written(tmp_path, "oracle", github, sha=SHA, ref="main"), "oracle.json")
        assert without_reads(evidence) == {
            "sha": SHA,
            "run": 1,
            "attempt": 2,
            "scope": "full",
            "set": "corpus",
            "workflow": ".github/workflows/oracle.yml",
            "ref": "main",
            "event": "workflow_dispatch",
        }

    def test_the_artifact_read_is_named_by_id_digest_run_and_attempt(self, tmp_path):
        github = FakeGithub(oracle_run(attempt=2), plan_log(), MEASURED)
        evidence = as_json(written(tmp_path, "oracle", github), "oracle.json")
        (taken,) = evidence["reads"]["artifacts"]
        assert taken == {
            "id": 101,
            "name": "oracle-report-full",
            "digest": f"sha256:{digest_of(MEASURED['oracle-report-full'])}",
            "run": 1,
            "attempt": 2,
        }
        assert evidence["reads"]["run"] == {"id": 1, "attempt": 2, "head_sha": SHA}

    def test_a_digest_that_is_not_the_one_listed_refuses_the_artifact(self, tmp_path):
        github = FakeGithub(oracle_run(), plan_log())
        github.add_artifact(1, "oracle-report-full", MEASURED["oracle-report-full"], digest="sha256:" + "0" * 64)
        with pytest.raises(SystemExit, match="GitHub lists"):
            written(tmp_path, "oracle", github)

    def test_of_two_artifacts_of_one_name_the_newest_is_read_by_id(self, tmp_path):
        github = FakeGithub(oracle_run(attempt=2), plan_log())
        github.add_artifact(1, "oracle-report-full", {"default/report.json": report(1), "uncapped/report.json": report(1)})
        github.add_artifact(
            1,
            "oracle-report-full",
            {"default/report.json": report(2), "uncapped/report.json": report(2)},
            created_at="2026-12-03T14:50:00Z",
        )
        files = written(tmp_path, "oracle", github)
        assert as_json(files, "oracle-default/report.json")["silent_loss"] == {"answers": 2}
        assert github.downloaded == ["oracle-report-full"]

    def test_an_artifact_older_than_the_last_attempt_is_not_its_reading(self, tmp_path, capsys):
        github = FakeGithub(oracle_run(attempt=2, startedAt="2026-12-03T15:00:00Z"), plan_log())
        github.add_artifact(1, "oracle-report-full", MEASURED["oracle-report-full"], created_at="2026-12-03T14:30:00Z")
        assert written(tmp_path, "oracle", github) == {}
        assert github.downloaded == []
        assert "before the last attempt began" in capsys.readouterr().err

    def test_only_the_joined_full_report_is_read(self, tmp_path):
        github = FakeGithub(oracle_run(), plan_log(), MEASURED)
        github.add_artifact(1, "oracle-report-default", {"default/report.json": report(9), "uncapped/report.json": report(9)})
        files = written(tmp_path, "oracle", github)
        assert github.downloaded == ["oracle-report-full"]
        assert as_json(files, "oracle-default/report.json")["silent_loss"] == {"answers": 3}

    def test_a_blind_round_is_not_an_oracle_reading(self, tmp_path):
        with pytest.raises(SystemExit, match="blind"):
            written(tmp_path, "oracle", FakeGithub(oracle_run(), plan_log("seeds/seed-3.toml"), BLIND_REPORT))

    def test_an_index_only_round_measured_nothing(self, tmp_path):
        with pytest.raises(SystemExit, match="measured nothing"):
            written(tmp_path, "oracle", FakeGithub(oracle_run(), plan_log(index_only="true"), MEASURED))

    def test_a_run_with_no_report_artifact_writes_nothing(self, tmp_path):
        assert written(tmp_path, "oracle", FakeGithub(oracle_run(), plan_log())) == {}


class TestRoundChecks:
    """A run is read only when it is a finished run of the oracle workflow, on the commit and branch asked for."""

    def read(self, tmp_path, run: dict[str, Any], **asked: Any) -> dict[str, str]:
        return written(tmp_path, "oracle", FakeGithub(run, plan_log(), MEASURED), **asked)

    def test_a_run_of_the_commit_before_the_release_is_not_the_release_reading(self, tmp_path):
        run = oracle_run(headSha=BEFORE_RC3)
        with pytest.raises(SystemExit, match=f"made on {BEFORE_RC3}, not on {RC3}"):
            self.read(tmp_path, run, sha=RC3)

    def test_the_commit_asked_for_is_read_when_the_run_was_made_on_it(self, tmp_path):
        assert "oracle.json" in self.read(tmp_path, oracle_run(headSha=RC3), sha=RC3, ref="main")

    def test_a_head_sha_that_is_not_a_full_commit_is_refused(self, tmp_path):
        with pytest.raises(SystemExit, match="made on"):
            self.read(tmp_path, oracle_run(headSha=RC3[:9]))

    def test_another_branch_is_refused(self, tmp_path):
        with pytest.raises(SystemExit, match="branch main, not on next"):
            self.read(tmp_path, oracle_run(), ref="next")

    @pytest.mark.parametrize(
        "other",
        [
            pytest.param({"workflowName": "diffctx CI"}, id="name"),
            pytest.param({"path": ".github/workflows/ci.yml@refs/heads/main"}, id="path"),
        ],
    )
    def test_another_workflow_is_refused(self, tmp_path, other):
        with pytest.raises(SystemExit, match=r"not of \.github/workflows/oracle\.yml"):
            self.read(tmp_path, oracle_run(**other))

    def test_the_path_is_read_without_its_ref_suffix(self, tmp_path):
        assert "oracle.json" in self.read(tmp_path, oracle_run(path=".github/workflows/oracle.yml@refs/heads/main"))

    def test_a_run_still_in_progress_has_no_reading(self, tmp_path):
        with pytest.raises(SystemExit, match="in_progress"):
            self.read(tmp_path, oracle_run(status="in_progress"))

    @pytest.mark.parametrize("name", ["Plan", "Build diffctx", "Report and gate"])
    def test_a_required_job_that_failed_leaves_the_run_incomplete_and_no_part_is_read(self, tmp_path, capsys, name):
        github = FakeGithub(with_job(oracle_run(), name, "failure"), plan_log(), MEASURED)
        assert written(tmp_path, "oracle", github) == {}
        assert github.downloaded == []
        assert f"job {name!r} concluded failure" in capsys.readouterr().err

    def test_a_required_job_that_is_missing_leaves_the_run_incomplete(self, tmp_path, capsys):
        run = oracle_run()
        run["jobs"] = [j for j in run["jobs"] if j["name"] != "Report and gate"]
        github = FakeGithub(run, plan_log(), MEASURED)
        assert written(tmp_path, "oracle", github) == {}
        assert "required job 'Report and gate' is missing" in capsys.readouterr().err

    def test_a_measuring_job_that_was_skipped_leaves_the_run_incomplete(self, tmp_path, capsys):
        github = FakeGithub(with_job(oracle_run(), "Measure repo", "skipped"), plan_log(), MEASURED)
        assert written(tmp_path, "oracle", github) == {}
        assert github.downloaded == []
        assert "was skipped" in capsys.readouterr().err

    def test_a_run_with_no_measuring_job_at_all_is_incomplete(self, tmp_path, capsys):
        run = oracle_run()
        run["jobs"] = [j for j in run["jobs"] if not j["name"].startswith("Measure ")]
        assert written(tmp_path, "oracle", FakeGithub(run, plan_log(), MEASURED)) == {}
        assert "no Measure job" in capsys.readouterr().err

    def test_a_run_that_lacks_one_budget_never_borrows_it_from_another_run_of_the_commit(self, tmp_path, capsys):
        github = FakeGithub(oracle_run(), plan_log(), {"oracle-report-full": {"default/report.json": report()}})
        github.runs_by_id[2] = oracle_run(run_id=2)
        github.add_artifact(2, "oracle-report-full", {"uncapped/report.json": report()})
        assert written(tmp_path, "oracle", github) == {}
        assert [artifact["run"] for artifact in github.read] == [1]
        assert "not every budget" in capsys.readouterr().err

    def test_a_blind_report_that_lacks_one_budget_reads_no_report_either(self, tmp_path):
        counters = BLIND_REPORT["oracle-report-full"]["blind/blind.json"]
        only_default = {
            "oracle-report-full": {"blind/blind.json": {**counters, "budgets": {"default": counters["budgets"]["default"]}}}
        }
        files = written(tmp_path, "holdout", FakeGithub(oracle_run(), plan_log("seeds/seed-3.toml"), only_default))
        assert sorted(files) == ["holdout.json"]


class TestHoldout:
    def earlier(
        self,
        run_id: int,
        created: str,
        corpus: str,
        conclusion: str = "success",
        index_only: str = "",
        artifact: bool = True,
        sha: str = SHA,
    ) -> dict[str, Any]:
        run = oracle_run(created, run_id, conclusion=conclusion, headSha=sha)
        run["plan"] = plan_log(corpus, index_only)["Plan"]
        run["has_artifact"] = artifact
        return run

    def github(self, earlier=(), run: dict[str, Any] | None = None, **kwargs: Any) -> FakeGithub:
        github = FakeGithub(
            run or oracle_run(),
            plan_log("seeds/seed-3.toml"),
            kwargs.pop("artifacts", BLIND_REPORT),
            earlier=earlier,
            files=kwargs.pop("files", {SHA: {DRAW_PATH: DRAW}}),
        )
        for each in earlier:
            github.runs_by_id[each["databaseId"]] = each
            github.logs_by_job[each["jobs"][0]["databaseId"]] = each["plan"]
            if each["has_artifact"]:
                github.add_artifact(each["databaseId"], "oracle-blind-repo", {"counters.json": {"groups": []}})
        return github

    def test_a_blind_round_gives_the_counters_verdict_per_budget_and_the_set(self, tmp_path):
        files = written(tmp_path, "holdout", self.github())
        assert as_json(files, "holdout-default/report.json")["verdict"] == verdict()
        assert files["holdout-uncapped/sha"] == SHA + "\n"
        assert without_reads(as_json(files, "holdout.json")) == {
            "sha": SHA,
            "run": 1,
            "attempt": 1,
            "scope": "full",
            "set": "seed-3",
            "workflow": ".github/workflows/oracle.yml",
            "ref": "main",
            "event": "workflow_dispatch",
            "first_run": True,
            "held_out": True,
        }

    def test_a_blind_round_downloads_the_joined_report_only(self, tmp_path):
        github = self.github()
        written(tmp_path, "holdout", github)
        assert github.downloaded == ["oracle-report-full"]

    def test_a_round_with_no_report_artifact_still_says_what_it_is(self, tmp_path):
        evidence = as_json(written(tmp_path, "holdout", self.github(artifacts={})), "holdout.json")
        assert evidence["set"] == "seed-3" and evidence["run"] == 1 and evidence["first_run"] is True
        assert "scope" not in evidence

    def test_an_incomplete_run_writes_holdout_json_and_no_report(self, tmp_path):
        files = written(tmp_path, "holdout", self.github(run=with_job(oracle_run(), "Report and gate", "failure")))
        assert sorted(files) == ["holdout.json"]
        assert "scope" not in as_json(files, "holdout.json")

    def test_a_round_of_the_corpus_is_no_holdout_round(self, tmp_path):
        github = FakeGithub(oracle_run(), plan_log("corpus.toml"), MEASURED)
        with pytest.raises(SystemExit, match="not a seed set"):
            written(tmp_path, "holdout", github)

    def test_an_earlier_use_of_the_same_set_makes_it_not_the_first_run(self, tmp_path):
        files = written(tmp_path, "holdout", self.github([self.earlier(2, "2026-12-03T13:00:00Z", "seeds/seed-3.toml")]))
        assert as_json(files, "holdout.json")["first_run"] is False

    def test_a_use_that_failed_after_it_measured_still_spent_the_set(self, tmp_path):
        files = written(
            tmp_path, "holdout", self.github([self.earlier(2, "2026-12-03T13:00:00Z", "seeds/seed-3.toml", "failure")])
        )
        assert as_json(files, "holdout.json")["first_run"] is False

    @pytest.mark.parametrize(
        "earlier",
        [
            pytest.param(("2026-12-03T13:00:00Z", "seeds/seed-4.toml", "success", "", True), id="another-corpus"),
            pytest.param(("2026-12-03T13:00:00Z", "seeds/seed-3.toml", "failure", "", False), id="left-no-artifact"),
            pytest.param(("2026-12-03T13:00:00Z", "seeds/seed-3.toml", "success", "true", True), id="indexes-only"),
            pytest.param(("2026-12-03T15:00:00Z", "seeds/seed-3.toml", "success", "", True), id="later"),
        ],
    )
    def test_only_an_earlier_measuring_use_of_this_set_spends_it(self, tmp_path, earlier):
        files = written(tmp_path, "holdout", self.github([self.earlier(2, *earlier)]))
        assert as_json(files, "holdout.json")["first_run"] is True

    def test_another_attempt_of_the_same_run_is_the_same_use(self, tmp_path):
        github = self.github([self.earlier(1, "2026-12-03T13:00:00Z", "seeds/seed-3.toml")])
        assert as_json(written(tmp_path, "holdout", github), "holdout.json")["first_run"] is True

    def test_a_use_whose_inputs_cannot_be_read_spent_the_set_when_the_set_was_in_its_commit(self, tmp_path):
        old = "d" * 40
        earlier = self.earlier(2, "2026-12-03T13:00:00Z", "seeds/seed-3.toml", sha=old)
        files = {SHA: {DRAW_PATH: DRAW}, old: {"eval/oracle/seeds/seed-3.toml": ""}}
        github = self.github([earlier], files=files)
        github.logs_by_job[earlier["jobs"][0]["databaseId"]] = "Plan\tstep\t2026-12-03T13:00:00Z nothing printed"
        assert as_json(written(tmp_path, "holdout", github), "holdout.json")["first_run"] is False
        files[old] = {}
        assert as_json(written(tmp_path / "again", "holdout", github), "holdout.json")["first_run"] is True

    def test_a_use_that_cannot_be_told_leaves_first_run_out(self, tmp_path):
        earlier = self.earlier(2, "2026-12-03T13:00:00Z", "seeds/seed-3.toml", sha="d" * 40)
        github = self.github([earlier])
        github.logs_by_job[earlier["jobs"][0]["databaseId"]] = "Plan\tstep\t2026-12-03T13:00:00Z nothing printed"
        assert "first_run" not in as_json(written(tmp_path, "holdout", github), "holdout.json")

    def test_a_list_cut_at_the_limit_leaves_first_run_out(self, tmp_path):
        crowd = [
            {"databaseId": 1000 + n, "createdAt": "2026-12-01T00:00:00Z", "headSha": "d" * 40} for n in range(gate.RUN_LIMIT)
        ]
        github = self.github()
        github.earlier = crowd
        assert "first_run" not in as_json(written(tmp_path, "holdout", github), "holdout.json")

    def test_a_set_the_draw_does_not_hold_out_is_said_so_and_an_unreadable_draw_says_nothing(self, tmp_path):
        files = written(
            tmp_path, "holdout", self.github(files={SHA: {DRAW_PATH: DRAW.replace("holdout = true", "holdout = false")}})
        )
        assert as_json(files, "holdout.json")["held_out"] is False
        files = written(tmp_path / "unread", "holdout", self.github(files={SHA: {}}))
        assert "held_out" not in as_json(files, "holdout.json")

    def test_the_corpus_is_never_a_holdout(self):
        assert gate.held_out(FakeGithub(oracle_run()), SHA, "corpus") is False

    def test_a_seed_label_names_the_set_of_a_pull_request_round(self, tmp_path):
        github = FakeGithub(oracle_run(), plan_log("", labels='["oracle:seed-4"]'), BLIND_REPORT)
        assert as_json(written(tmp_path, "holdout", github), "holdout.json")["set"] == "seed-4"

    def test_a_measured_seed_round_keeps_its_full_report(self, tmp_path):
        files = written(tmp_path, "holdout", FakeGithub(oracle_run(), plan_log("seeds/seed-2.toml"), MEASURED))
        assert as_json(files, "holdout-default/report.json")["silent_loss"] == {"answers": 3}


COUNTERS = {
    "oracle-blind-repo-a": {
        "counters.json": {"groups": [{"language": "go", "mode": "impact", "cells": 4, "answers": 10, "missing": 1, "silent": 0}]}
    },
    "oracle-blind-repo-b": {
        "counters.json": {"groups": [{"language": "go", "mode": "impact", "cells": 2, "answers": 5, "missing": 0, "silent": 0}]}
    },
}


class TestPrecise:
    def test_it_reads_the_blind_counters_and_claims_no_cell_they_cannot_carry(self, tmp_path):
        github = FakeGithub(oracle_run(), plan_log("seeds/seed-5.toml"), COUNTERS)
        evidence = as_json(written(tmp_path, "precise", github), "precise.json")
        assert evidence["cells"] == [] and evidence["data"] == ["seed-5"]
        assert evidence["counters"] == {"go": {"cells": 6, "answers": 15, "missing": 1, "silent": 0}}
        assert github.downloaded == ["oracle-blind-repo-a", "oracle-blind-repo-b"]

    def test_a_round_with_no_counters_artifact_still_says_no_cells(self, tmp_path):
        evidence = as_json(written(tmp_path, "precise", FakeGithub(oracle_run(), plan_log("seeds/seed-5.toml"))), "precise.json")
        assert evidence["cells"] == [] and "counters" not in evidence

    def test_an_incomplete_round_is_not_read(self, tmp_path):
        github = FakeGithub(with_job(oracle_run(), "Report and gate", "failure"), plan_log("seeds/seed-5.toml"), COUNTERS)
        with pytest.raises(SystemExit, match="incomplete"):
            written(tmp_path, "precise", github)
        assert github.downloaded == []

    def test_a_round_of_another_commit_than_the_judged_one_is_refused(self, tmp_path):
        github = FakeGithub(oracle_run(headSha=BEFORE_RC3), plan_log("seeds/seed-5.toml"), COUNTERS)
        with pytest.raises(SystemExit, match="made on"):
            written(tmp_path, "precise", github, reading={"tier_table_sha": RC3})
        with pytest.raises(SystemExit, match="made on"):
            written(tmp_path, "precise", github, sha=RC3)


def relation_row(relation: str, absences: int, false_absences: int, truth: int = 0, tp: int = 0) -> dict[str, Any]:
    return {
        "language": "python",
        "relation": relation,
        "absences": absences,
        "false_absences": false_absences,
        "truth": truth,
        "tp": tp,
    }


SHADOW = {
    "oracle-blind-python": {
        "uncapped-python.json": {
            "groups": [],
            "relations": [
                relation_row("calls", 160, 0, truth=10, tp=9),
                relation_row("reads", 400, 0),
                relation_row("writes", 100, 0),
            ],
        },
        "default-python.json": {"groups": [], "relations": [relation_row("calls", 40, 0), relation_row("reads", 90, 1)]},
    }
}


class TestPreciseShadow:
    """The two blind sets of one commit, each round bringing the same counters: 160 + 160 absence answers of `calls`."""

    def github(self, second_sha: str = SHA) -> FakeGithub:
        github = FakeGithub(oracle_run(), plan_log("seeds/seed-7.toml"), SHADOW)
        second = oracle_run(run_id=2, headSha=second_sha)
        github.runs_by_id[2] = second
        github.logs_by_job[20] = plan_log("seeds/seed-8.toml")["Plan"]
        github.add_artifact(2, "oracle-blind-python", SHADOW["oracle-blind-python"])
        return github

    def evidence(self, tmp_path, github: FakeGithub) -> dict[str, Any]:
        sha, files = gate.produce("precise", 1, github, (2,))
        written_files = {p.relative_to(tmp_path).as_posix(): p.read_text("utf-8") for p in gate.written(tmp_path, sha, files)}
        return as_json(written_files, "precise.json")

    def test_a_cell_with_no_false_absence_at_300_answers_enters_with_its_bound_and_both_sets(self, tmp_path):
        evidence = self.evidence(tmp_path, self.github())

        assert evidence["data"] == ["seed-7", "seed-8"] and evidence["runs"] == [1, 2]
        assert evidence["cells"] == [
            {
                "language": "python",
                "relation": "calls",
                "n": 320,
                "false": 0,
                "upper_bound": 3 / 320,
                "data": ["seed-7", "seed-8"],
                "recall": 0.9,
            }
        ]

    def test_a_false_absence_at_any_budget_or_too_few_answers_keep_a_cell_out_but_in_the_shadow(self, tmp_path):
        shadow = self.evidence(tmp_path, self.github())["shadow"]

        assert {(c["relation"], c["n"], c["false"]) for c in shadow} == {("calls", 320, 0), ("reads", 800, 2), ("writes", 200, 0)}

    def test_the_entry_threshold_and_the_bound_come_from_the_policy_not_from_the_code(self, tmp_path, monkeypatch):
        policy = tmp_path / "tree" / "eval" / "oracle"
        policy.mkdir(parents=True)
        (policy / "release.toml").write_text("[precise.cells]\nn_min = 10\nupper_bound_numerator = 5\n", encoding="utf-8")
        (policy / "gates.toml").write_text("", encoding="utf-8")
        monkeypatch.setattr(gate, "ROOT", tmp_path / "tree")
        evidence = self.evidence(tmp_path / "out", self.github())

        assert {(c["relation"], c["n"], c["upper_bound"]) for c in evidence["cells"]} == {
            ("calls", 320, 5 / 320),
            ("writes", 200, 5 / 200),
        }

    def test_rounds_of_two_commits_are_not_joined(self, tmp_path):
        with pytest.raises(SystemExit, match="more than one commit"):
            self.evidence(tmp_path, self.github(second_sha="f" * 40))


README = "| Tier | Languages | Promise |\n|---|---|---|\n| 1 | Python | callers found |\n| 2 | YAML | callers found (heuristic model) |\n"
VOCABULARY = (
    "const TIERS: &[(Tier, &str, &[&str])] = &[\n"
    '    (Tier::One, "Python", &["python"]),\n'
    '    (Tier::Two, "YAML", &["yaml"]),\n'
    "];\n"
    "const PRECISE: &[(&str, RelationKind)] = &[];\n"
)
ISOLATED = {
    "PATH": "/usr/bin:/bin:/usr/local/bin:/opt/homebrew/bin",
    "GIT_CONFIG_GLOBAL": "/dev/null",
    "GIT_CONFIG_SYSTEM": "/dev/null",
}


def tier_repo(root: Path, readme: str = README, vocabulary: str = VOCABULARY) -> str:
    """A repository whose one commit holds the README and `vocabulary.rs`; its sha."""
    (root / gate.VOCABULARY).parent.mkdir(parents=True)
    (root / "README.md").write_text(readme, encoding="utf-8")
    (root / gate.VOCABULARY).write_text(vocabulary, encoding="utf-8")
    git = ["git", "-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false", "-C", str(root)]
    subprocess.run(["git", "init", "-q", "-b", "main", str(root)], check=True, capture_output=True, env=ISOLATED)
    subprocess.run([*git, "add", "."], check=True, capture_output=True, env=ISOLATED)
    subprocess.run([*git, "commit", "-q", "-m", "tiers"], check=True, capture_output=True, env=ISOLATED)
    return subprocess.run([*git, "rev-parse", "HEAD"], check=True, capture_output=True, text=True, env=ISOLATED).stdout.strip()


def fake_binary(path: Path, build: str, honest: bool = True) -> Path:
    """A `diffctx` that answers every question with no callers: with the model qualifier and bound, or without.

    The answers live in a Python script, run through `sys.executable` by a launcher the platform can start: a shell
    script on POSIX, a `.cmd` on Windows (CreateProcess runs neither a shebang nor an extensionless file). The launcher is returned.
    """
    md = "no callers found (heuristic model)" if honest else "no callers found"
    bound = "model" if honest else "none"
    answers = {
        "json": json.dumps({"provenance": {"engine": {"build": build}}, "summary": {"callers": {"n": 0}, "bound": bound}}),
        "md": md + "\n",
    }
    script = path.with_name(path.name + ".py")
    script.write_text(
        f'import sys\nANSWERS = {answers!r}\nsys.stdout.write(ANSWERS["json" if sys.argv[-1] == "json" else "md"])\n',
        encoding="utf-8",
    )
    if sys.platform == "win32":
        launcher = path.with_suffix(".cmd")
        launcher.write_bytes(f'@"{sys.executable}" -I "{script}" %*\r\n'.encode())
        return launcher
    path.write_text(f'#!/bin/sh\nexec "{sys.executable}" -I "{script}" "$@"\n', encoding="utf-8")
    path.chmod(path.stat().st_mode | stat.S_IXUSR)
    return path


class TestPreciseTiers:
    """`precise` from a commit and, when given, a binary: the tier table reading and the phrasing of the answers."""

    def produced(self, tmp_path: Path, sha: str, binary: Path | None) -> dict[str, Any]:
        reading, reads = gate.tier_reading(sha, tmp_path / "repo", binary)
        judged, files = gate.produce("precise", None, FakeGithub(oracle_run()), (), reading, reads, sha)
        assert judged == sha
        out = tmp_path / "out"
        return as_json(
            {p.relative_to(out).as_posix(): p.read_text("utf-8") for p in gate.written(out, judged, files)}, "precise.json"
        )

    def test_from_a_sha_alone_it_writes_the_tier_table_reading_and_no_cells(self, tmp_path):
        sha = tier_repo(tmp_path / "repo")
        evidence = self.produced(tmp_path, sha, None)
        assert without_reads(evidence) == {"sha": sha, "tier_table_sha": sha, "readme_mismatch": 0, "cells": []}
        assert "binary" not in evidence["reads"] and "run" not in evidence["reads"]

    def test_a_binary_of_the_commit_writes_the_phrasing_fields_and_is_named_by_hash_and_build(self, tmp_path):
        sha = tier_repo(tmp_path / "repo")
        binary = fake_binary(tmp_path / "diffctx", sha)
        evidence = self.produced(tmp_path, sha, binary)
        assert (evidence["phrasing_checks"], evidence["unconditional_absences"]) == (4, 0)
        assert evidence["reads"]["binary"] == {"sha256": hashlib.sha256(binary.read_bytes()).hexdigest(), "build": sha}

    def test_an_answer_with_no_qualifier_and_no_bound_is_an_unconditional_absence_in_each_format(self, tmp_path):
        sha = tier_repo(tmp_path / "repo")
        evidence = self.produced(tmp_path, sha, fake_binary(tmp_path / "diffctx", sha, honest=False))
        assert (evidence["phrasing_checks"], evidence["unconditional_absences"]) == (4, 4)

    def test_a_binary_built_from_another_commit_makes_no_claim_about_the_phrasing(self, tmp_path, capsys):
        sha = tier_repo(tmp_path / "repo")
        evidence = self.produced(tmp_path, sha, fake_binary(tmp_path / "diffctx", BEFORE_RC3))
        assert "phrasing_checks" not in evidence and "unconditional_absences" not in evidence
        assert evidence["reads"]["binary"]["build"] == BEFORE_RC3
        assert f"built from {BEFORE_RC3}" in capsys.readouterr().err

    def test_a_commit_whose_readme_cannot_be_read_leaves_the_tier_fields_out(self, tmp_path, capsys):
        (tmp_path / "repo").mkdir()
        subprocess.run(["git", "init", "-q", "-b", "main", str(tmp_path / "repo")], check=True, capture_output=True, env=ISOLATED)
        assert gate.tier_reading(RC3, tmp_path / "repo", None) == ({}, {})
        assert "cannot be read" in capsys.readouterr().err

    def test_the_readme_stating_another_tier_or_a_precise_promise_nothing_declares_is_a_mismatch(self):
        wrong_tier = README.replace("| 1 | Python |", "| 2 | Python |")
        promise = README.replace("callers found |", "precise callers |", 1)
        assert gate.readme_mismatch(README, VOCABULARY) == 0
        assert gate.readme_mismatch(wrong_tier, VOCABULARY) >= 1
        assert gate.readme_mismatch(promise, VOCABULARY) == 1

    def test_a_precise_cell_of_a_language_no_tier_names_is_a_mismatch(self):
        vocabulary = VOCABULARY.replace("&[];", '&[("ruby", RelationKind::Calls)];')
        assert gate.readme_mismatch(README, vocabulary) == 1


HOME = Path("/home/u")


NOT_REVIEWS = {"no-trigger", "recorded", "seen", "reminder", "no-landing", "error:launch-127"}


def hook_line(ts: int, outcome: str, repo: str, version: str = "2.0.0-rc.2", verb: str = "commit") -> str:
    """One log line as the hook writes it: the review flag and the stop reason are decided with the outcome."""
    review = "0" if outcome in NOT_REVIEWS else "1"
    stop = "deadline" if outcome in {"partial", "timeout"} else "-"
    return (
        f"{ts} sess-1 PostToolUse {verb} - {outcome} 120ms {repo} call=toolu_{ts} roots=- review={review} stop={stop} {version}"
    )


class TestSoak:
    def fires(self, lines: list[str], tmp_path: Path, version: str = "2.0.0-rc.2") -> list[dict[str, Any]]:
        log = tmp_path / "hook-runs.log"
        log.write_text("\n".join(lines) + "\n", encoding="utf-8")
        return gate.parse_hook_log([log], version)

    def test_reviews_not_fires_are_the_denominator(self, tmp_path):
        monday = 1796112000  # 2026-12-01 08:00 UTC
        lines = [hook_line(monday + i, "shown", f"{HOME}/apps/web") for i in range(8)]
        lines += [hook_line(monday + 9, "partial", f"{HOME}/apps/web"), hook_line(monday + 10, "timeout", "/srv/other")]
        lines += [
            hook_line(monday + 11, o, f"{HOME}/apps/web") for o in ("no-trigger", "recorded", "seen", "reminder", "no-landing")
        ]
        soak = gate.soak(self.fires(lines, tmp_path), HOME)
        assert (soak["fires"], soak["reviews"], soak["apps_reviews"]) == (15, 10, 9)
        assert (soak["partial_deadline"], soak["partial_deadline_share"]) == (2, 0.2)
        assert soak["delivery_breaks"] == 0 and soak["working_days"] >= 1
        assert soak["window"] == {"from": monday, "to": monday + 11}
        assert soak["per_repo"][0] == {"repo": f"{HOME}/apps/web", "reviews": 9, "partial_deadline": 1, "partial_limit": 0}

    def test_only_the_exact_version_is_read_and_a_source_build_of_it_is_another_artifact(self, tmp_path):
        lines = [hook_line(1796112000, "shown", "/r"), hook_line(1796112001, "shown", "/r", "2.0.0-rc.1+source")]
        lines += [hook_line(1796112002, "shown", "/r", "2.0.0-rc.20"), hook_line(1796112003, "shown", "/r", "2.0.0-rc.2+source")]
        assert [f["ts"] for f in self.fires(lines, tmp_path)] == [1796112000]

    def test_an_error_outcome_is_a_delivery_break_and_a_launch_failure_is_no_review(self, tmp_path):
        lines = [
            hook_line(1796112000, "error:panic", "/r"),
            hook_line(1796112001, "error:launch-127", "/r"),
            hook_line(1796112002, "shown", "/r"),
        ]
        soak = gate.soak(self.fires(lines, tmp_path), HOME)
        assert (soak["delivery_breaks"], soak["reviews"]) == (2, 2)

    def test_working_days_are_distinct_weekdays_with_a_review(self, tmp_path):
        saturday = 1796428800  # 2026-12-05 00:00 UTC
        base = 1796112000  # a Tuesday
        lines = [hook_line(base + n * 86400, "shown", "/r") for n in range(4)]
        lines += [hook_line(saturday + 43200, "shown", "/r"), hook_line(base + 5, "shown", "/r")]
        soak = gate.soak(self.fires(lines, tmp_path), HOME)
        assert soak["days_with_reviews"] == 5 and soak["working_days"] == 4

    def test_apps_worktrees_are_counted_apart_and_a_prefix_name_is_not_apps(self, tmp_path):
        lines = [hook_line(1796112000, "shown", f"{HOME}/apps2/x"), hook_line(1796112001, "shown", f"{HOME}/.worktrees/apps/x")]
        soak = gate.soak(self.fires(lines, tmp_path), HOME)
        assert (soak["apps_reviews"], soak["apps_worktree_reviews"]) == (0, 1)

    def test_a_review_that_stopped_at_the_limit_is_partial_at_the_limit_and_not_at_the_deadline(self, tmp_path):
        base = 1796112000
        limited = [f"{base} s PostToolUse commit - shown 5ms /r call={c} roots=- review=1 stop=limit 2.0.0-rc.2" for c in "ab"]
        shown = f"{base + 1} s PostToolUse commit - shown 5ms /r call=c roots=- review=1 stop=- 2.0.0-rc.2"
        soak = gate.soak(self.fires([*limited, shown], tmp_path), HOME)
        assert (soak["reviews"], soak["partial_limit"], soak["partial_deadline"]) == (3, 2, 0)

    def test_a_log_with_no_review_has_no_share(self, tmp_path):
        soak = gate.soak(self.fires([hook_line(1796112000, "no-trigger", "-")], tmp_path), HOME)
        assert soak["reviews"] == 0 and "partial_deadline_share" not in soak and soak["per_repo"] == []

    def test_the_flags_decide_not_the_outcome_name(self, tmp_path):
        base = 1796112000
        flagged = f"{base} s PostToolUse commit - empty 5ms /r call=a roots=- review=1 stop=limit 2.0.0-rc.2"
        withheld = f"{base} s PostToolUse commit - shown 5ms /r call=b roots=- review=1 stop=withheld 2.0.0-rc.2"
        deadline = f"{base} s PostToolUse commit - a-new-outcome 5ms /r call=c roots=- review=1 stop=deadline 2.0.0-rc.2"
        unflagged = f"{base} s PostToolUse commit - shown 5ms /r call=c roots=- 2.0.0-rc.2"
        soak = gate.soak(self.fires([flagged, withheld, deadline, unflagged], tmp_path), HOME)
        assert (soak["fires"], soak["reviews"], soak["partial_deadline"]) == (4, 3, 1)

    def test_garbage_and_short_lines_are_skipped(self, tmp_path):
        assert self.fires(["not a hook line", "1796112000 only five fields here", ""], tmp_path) == []


def main_with(monkeypatch: pytest.MonkeyPatch, tmp_path: Path, *argv: str) -> Callable[[], int]:
    monkeypatch.setattr(gate, "EVIDENCE_ROOT", tmp_path / "evidence")
    return lambda: gate.main(list(argv))


class TestCommandLine:
    def test_soak_writes_into_the_evidence_folder_of_its_sha(self, tmp_path, monkeypatch, capsys):
        log = tmp_path / "hook-runs.log"
        log.write_text(hook_line(1796112000, "shown", "/r") + "\n", encoding="utf-8")
        assert (
            main_with(
                monkeypatch,
                tmp_path,
                "soak",
                "--log",
                str(log),
                "--version",
                "2.0.0-rc.2",
                "--sha",
                SHA,
                "--git-dir",
                str(tmp_path),
            )()
            == 0
        )
        written_path = tmp_path / "evidence" / SHA / "soak.json"
        assert capsys.readouterr().out.strip() == str(written_path)
        data = json.loads(written_path.read_text("utf-8"))
        assert data["sha"] == SHA and data["version"] == "2.0.0-rc.2" and data["reviews"] == 1

    def test_soak_without_a_sha_or_a_tag_is_refused(self, tmp_path, monkeypatch):
        log = tmp_path / "hook-runs.log"
        log.write_text("", encoding="utf-8")
        with pytest.raises(SystemExit):
            main_with(monkeypatch, tmp_path, "soak", "--log", str(log), "--version", "9.9.9", "--git-dir", str(tmp_path))()

    def test_a_run_gate_without_a_run_is_refused(self, tmp_path, monkeypatch):
        with pytest.raises(SystemExit):
            main_with(monkeypatch, tmp_path, "ci")()

    def test_underscored_gate_names_are_the_same_gates(self, tmp_path, monkeypatch, capsys):
        with pytest.raises(SystemExit) as refused:
            main_with(monkeypatch, tmp_path, "identity_b")()
        assert refused.value.code == 2
        assert "identity-b needs --run" in capsys.readouterr().err

    def test_the_files_are_the_ones_the_gates_read(self):
        assert sorted(gate.RUN_FILES.values()) == [
            "channel_parity.json",
            "ci.json",
            "doors.json",
            "identity_b.json",
            "mutations.json",
        ]


T0 = 1796112000
V = "2.0.0-rc.2"
WINDOW = {"from": T0, "to": T0 + 100}
CALL = "Calling MCP tool: diffctx_context"
DONE = "Tool 'diffctx_context' completed successfully in 1.2s"
FAILED = "Tool 'diffctx_context' failed after 3s: Not connected"


def mcp_row(at: int, message: str, session: str = "s1", key: str = "debug") -> str:
    stamp = datetime.fromtimestamp(at, UTC).strftime("%Y-%m-%dT%H:%M:%S.000Z")
    return json.dumps({key: message, "timestamp": stamp, "sessionId": session})


def connected(version: str = V, name: str = "diffctx") -> str:
    return "Connection established with capabilities: " + json.dumps(
        {"tools": {}, "serverVersion": {"name": name, "version": version}}
    )


def mcp_log(directory: Path, name: str, *rows: str) -> Path:
    directory.mkdir(parents=True, exist_ok=True)
    path = directory / f"{name}.jsonl"
    path.write_text("\n".join(rows) + "\n", encoding="utf-8")
    return path


class TestMcp:
    def tally(self, tmp_path: Path, *rows: str, version: str = V, window: dict[str, int] = WINDOW):
        return gate.mcp_measure([mcp_log(tmp_path, "one", *rows)], version, window)

    def test_calls_failures_and_sessions_of_the_version_inside_the_window(self, tmp_path):
        tally = self.tally(
            tmp_path,
            mcp_row(T0 + 1, connected()),
            mcp_row(T0 + 2, CALL),
            mcp_row(T0 + 3, DONE),
            mcp_row(T0 + 4, CALL),
            mcp_row(T0 + 5, DONE),
            mcp_row(T0 + 6, CALL),
            mcp_row(T0 + 7, FAILED),
        )
        assert tally.counts() == {"mcp_calls": 3, "mcp_failures": 1, "mcp_sessions": 1}

    def test_a_connection_of_another_version_or_server_counts_nothing(self, tmp_path):
        for other, name in (("2.0.0-rc.3", "diffctx"), (V, "another")):
            tally = self.tally(tmp_path, mcp_row(T0 + 1, connected(other, name)), mcp_row(T0 + 2, CALL), mcp_row(T0 + 3, DONE))
            assert tally.counts() == {}
            assert tally.skipped["connection of another server or version"] == 1

    def test_a_call_before_any_version_line_is_of_no_version(self, tmp_path):
        assert self.tally(tmp_path, mcp_row(T0 + 1, CALL), mcp_row(T0 + 2, DONE), mcp_row(T0 + 3, connected())).counts() == {}

    def test_a_call_outside_the_window_is_not_counted(self, tmp_path):
        tally = self.tally(tmp_path, mcp_row(T0 + 1, connected()), mcp_row(T0 + 500, CALL), mcp_row(T0 + 501, DONE))
        assert tally.counts() == {} and tally.skipped["call outside the window"] == 1

    def test_a_connection_error_after_the_version_line_is_a_failure_and_one_before_it_is_skipped(self, tmp_path):
        tally = self.tally(
            tmp_path,
            mcp_row(T0, "Connection failed after 5s: refused"),
            mcp_row(T0 + 1, connected()),
            mcp_row(T0 + 2, CALL),
            mcp_row(T0 + 3, DONE),
            mcp_row(T0 + 4, "Connection error: broken pipe", key="error"),
        )
        assert tally.counts() == {"mcp_calls": 1, "mcp_failures": 1, "mcp_sessions": 1}
        assert tally.skipped["connection failure before any version line"] == 1

    def test_a_call_still_open_when_its_connection_ends_is_a_failure_and_one_open_at_the_end_of_the_log_is_neither(
        self, tmp_path
    ):
        ended = self.tally(
            tmp_path, mcp_row(T0 + 1, connected()), mcp_row(T0 + 2, CALL), mcp_row(T0 + 3, "Starting connection to x")
        )
        assert ended.counts() == {"mcp_calls": 1, "mcp_failures": 1, "mcp_sessions": 1}
        live = self.tally(tmp_path, mcp_row(T0 + 1, connected()), mcp_row(T0 + 2, CALL))
        assert live.counts() == {} and live.skipped["call open at the end of a live log"] == 1

    def test_sessions_are_the_distinct_ones_with_a_counted_call(self, tmp_path):
        first = mcp_log(
            tmp_path, "a", mcp_row(T0 + 1, connected(), "s1"), mcp_row(T0 + 2, CALL, "s1"), mcp_row(T0 + 3, DONE, "s1")
        )
        second = mcp_log(
            tmp_path, "b", mcp_row(T0 + 1, connected(), "s2"), mcp_row(T0 + 2, CALL, "s2"), mcp_row(T0 + 3, DONE, "s2")
        )
        idle = mcp_log(tmp_path, "c", mcp_row(T0 + 1, connected(), "s3"))
        tally = gate.mcp_measure(gate.mcp_files([tmp_path]), V, WINDOW)
        assert tally.counts() == {"mcp_calls": 2, "mcp_failures": 0, "mcp_sessions": 2}
        assert tally.used == {first, second, idle}


class TestSoakFiles:
    """The soak file of the command line: the hook logs give the window, the MCP client's logs are read over it."""

    def run(self, tmp_path, monkeypatch, mcp_rows: dict[str, list[str]], capsys) -> dict[str, Any]:
        hooks = tmp_path / "hook-runs.log"
        hooks.write_text("\n".join([hook_line(T0, "shown", "/r"), hook_line(T0 + 100, "shown", "/r")]) + "\n", encoding="utf-8")
        logs = tmp_path / "mcp"
        for name, rows in mcp_rows.items():
            mcp_log(logs, name, *rows)
        args = ["soak", "--log", str(hooks), "--version", V, "--sha", SHA, "--git-dir", str(tmp_path), "--mcp-logs", str(logs)]
        assert main_with(monkeypatch, tmp_path, *args)() == 0
        capsys.readouterr()
        return json.loads((tmp_path / "evidence" / SHA / "soak.json").read_text("utf-8")) | {"hooks": hooks, "logs": logs}

    def test_the_mcp_fields_and_the_window_are_written_and_the_logs_that_counted_are_named_by_hash(
        self, tmp_path, monkeypatch, capsys
    ):
        counted = [mcp_row(T0 + 1, connected()), mcp_row(T0 + 2, CALL), mcp_row(T0 + 3, FAILED)]
        other = [mcp_row(T0 + 1, connected("2.0.0-rc.3")), mcp_row(T0 + 2, CALL), mcp_row(T0 + 3, DONE)]
        data = self.run(tmp_path, monkeypatch, {"counted": counted, "other": other}, capsys)
        assert (data["mcp_calls"], data["mcp_failures"], data["mcp_sessions"]) == (1, 1, 1)
        assert data["window"] == {"from": T0, "to": T0 + 100}
        reads = data["reads"]
        assert reads["hook_logs"] == [{"sha256": hashlib.sha256(data["hooks"].read_bytes()).hexdigest()}]
        assert reads["mcp_logs"] == [{"sha256": hashlib.sha256((data["logs"] / "counted.jsonl").read_bytes()).hexdigest()}]
        assert reads["mcp_skipped"]["connection of another server or version"] == 1
        assert reads["policy"] == gate.policy_reads()

    def test_a_version_with_no_counted_call_leaves_the_mcp_fields_out_and_says_why(self, tmp_path, monkeypatch, capsys):
        hooks = tmp_path / "hook-runs.log"
        hooks.write_text(hook_line(T0, "shown", "/r") + "\n", encoding="utf-8")
        mcp_log(tmp_path / "mcp", "idle", mcp_row(T0 + 1, connected()))
        args = ["soak", "--log", str(hooks), "--version", V, "--sha", SHA, "--git-dir", str(tmp_path)]
        args += ["--mcp-logs", str(tmp_path / "mcp")]
        assert main_with(monkeypatch, tmp_path, *args)() == 0
        data = json.loads((tmp_path / "evidence" / SHA / "soak.json").read_text("utf-8"))
        assert not {"mcp_calls", "mcp_failures", "mcp_sessions"} & set(data)
        assert f"no call of {V} inside the window" in capsys.readouterr().err

    def test_without_mcp_logs_there_are_no_mcp_fields_and_no_mcp_reads(self, tmp_path, monkeypatch):
        hooks = tmp_path / "hook-runs.log"
        hooks.write_text(hook_line(T0, "shown", "/r") + "\n", encoding="utf-8")
        args = ["soak", "--log", str(hooks), "--version", V, "--sha", SHA, "--git-dir", str(tmp_path)]
        assert main_with(monkeypatch, tmp_path, *args)() == 0
        data = json.loads((tmp_path / "evidence" / SHA / "soak.json").read_text("utf-8"))
        assert "mcp_calls" not in data and "mcp_logs" not in data["reads"]


def zipped(files: dict[str, str]) -> bytes:
    buffer = io.BytesIO()
    with zipfile.ZipFile(buffer, "w") as archive:
        for name, content in files.items():
            archive.writestr(name, content)
    return buffer.getvalue()


class TestFreshDirectories:
    """Nothing is read from a directory an earlier attempt left: every archive goes into a new one."""

    def test_an_archive_is_unpacked_into_a_new_directory_and_never_into_a_used_one(self, tmp_path):
        data = zipped({"default/report.json": "{}"})
        gate.unpack_zip(data, tmp_path / "attempt")
        assert (tmp_path / "attempt" / "default" / "report.json").read_text("utf-8") == "{}"
        with pytest.raises(FileExistsError):
            gate.unpack_zip(data, tmp_path / "attempt")

    def test_a_member_that_would_land_outside_refuses_the_archive_and_writes_nothing(self, tmp_path):
        with pytest.raises(SystemExit, match="escapes"):
            gate.unpack_zip(zipped({"ok.json": "{}", "../evil.json": "{}"}), tmp_path / "dest")
        assert not (tmp_path / "evil.json").exists() and not (tmp_path / "dest" / "ok.json").exists()

    def test_each_artifact_name_has_its_own_directory_and_a_scratch_is_never_reused(self, tmp_path):
        github = FakeGithub(oracle_run(), plan_log(), COUNTERS)
        assert gate.artifact_dir(github, github.run(1), r"oracle-blind-.*", tmp_path) == [
            "oracle-blind-repo-a",
            "oracle-blind-repo-b",
        ]
        assert (tmp_path / "oracle-blind-repo-a" / "counters.json").exists() and (tmp_path / "oracle-blind-repo-b").is_dir()
        with pytest.raises(FileExistsError):
            gate.artifact_dir(github, github.run(1), r"oracle-blind-.*", tmp_path)


class TestGithubSeams:
    """The `gh` calls themselves, with `_gh` answering from a recorded shape."""

    def answering(self, monkeypatch: pytest.MonkeyPatch, answer: Callable[[tuple[str, ...]], Any]) -> list[tuple[str, ...]]:
        asked: list[tuple[str, ...]] = []

        def fake(self, *args: str, binary: bool = False) -> Any:
            asked.append(args)
            return answer(args)

        monkeypatch.setattr(gate.Github, "_gh", fake)
        return asked

    def test_an_artifact_is_downloaded_by_id_and_the_archive_hash_is_given(self, tmp_path, monkeypatch):
        data = zipped({"a.json": "{}"})
        asked = self.answering(monkeypatch, lambda args: data)
        assert gate.Github("o/r").download_artifact(77, tmp_path / "x") == hashlib.sha256(data).hexdigest()
        assert asked[0][1] == "repos/o/r/actions/artifacts/77/zip" and (tmp_path / "x" / "a.json").exists()

    def test_the_artifacts_of_a_run_are_listed_with_id_name_time_and_digest(self, monkeypatch):
        rows = [
            {"id": 5, "name": "a", "created_at": ARTIFACT_AT, "digest": "sha256:ab"},
            {"id": 6, "name": "a", "created_at": STARTED},
        ]
        self.answering(monkeypatch, lambda args: "\n".join(json.dumps(row) for row in rows) + "\n")
        assert gate.Github("o/r").artifacts(9) == rows

    def test_the_run_carries_the_workflow_path_the_api_states(self, monkeypatch):
        def answer(args: tuple[str, ...]) -> str:
            return (
                "\n.github/workflows/oracle.yml\n" if args[0] == "api" else json.dumps({"headSha": RC3, "jobs": [], "attempt": 2})
            )

        self.answering(monkeypatch, answer)
        run = gate.Github("o/r").run(9)
        assert run["path"] == ".github/workflows/oracle.yml" and run["attempt"] == 2


class TestReads:
    """Every file names the hashes of what it read."""

    def sha256(self, text: str) -> str:
        return hashlib.sha256(text.encode()).hexdigest()

    def test_the_policy_is_named_by_sha256_from_the_tree_the_collector_lives_in(self, tmp_path, monkeypatch):
        policy = tmp_path / "tree" / "eval" / "oracle"
        policy.mkdir(parents=True)
        (policy / "release.toml").write_bytes(b"a = 1\n")
        (policy / "gates.toml").write_bytes(b"b = 2\n")
        monkeypatch.setattr(gate, "ROOT", tmp_path / "tree")
        evidence = as_json(written(tmp_path / "out", "ci", FakeGithub(ci_run())), "ci.json")
        assert evidence["reads"]["policy"] == {"release.toml": self.sha256("a = 1\n"), "gates.toml": self.sha256("b = 2\n")}

    def test_the_repository_policy_is_what_the_collector_names(self, tmp_path):
        policy = as_json(written(tmp_path, "ci", FakeGithub(ci_run())), "ci.json")["reads"]["policy"]
        for name, digest in policy.items():
            assert digest == hashlib.sha256((ROOT / "eval" / "oracle" / name).read_bytes()).hexdigest()
        assert sorted(policy) == ["gates.toml", "release.toml"]

    def test_a_run_gate_names_the_run_it_read_and_the_artifacts_it_took(self, tmp_path):
        files = written(tmp_path, "mutations", FakeGithub(TestMutations().run(), artifacts=VERDICT))
        reads = as_json(files, "mutations.json")["reads"]
        assert reads["run"] == {"id": 1, "attempt": None, "head_sha": SHA}
        assert [(a["name"], a["run"]) for a in reads["artifacts"]] == [("verdict", 1)]

    def test_reads_are_not_written_into_the_report_files_the_judge_takes_whole(self, tmp_path):
        files = written(tmp_path, "oracle", FakeGithub(oracle_run(), plan_log(), MEASURED))
        assert "reads" not in as_json(files, "oracle-default/report.json")


class TestCommandLineRounds:
    def github(
        self, monkeypatch: pytest.MonkeyPatch, run: dict[str, Any], artifacts=MEASURED, corpus: str = "corpus.toml"
    ) -> FakeGithub:
        fake = FakeGithub(run, plan_log(corpus), artifacts)
        monkeypatch.setattr(gate, "Github", lambda repo: fake)
        return fake

    def test_a_round_of_the_commit_before_the_release_is_refused_when_the_release_is_asked_for(self, tmp_path, monkeypatch):
        self.github(monkeypatch, oracle_run(headSha=BEFORE_RC3))
        with pytest.raises(SystemExit, match=f"made on {BEFORE_RC3}, not on {RC3}"):
            main_with(monkeypatch, tmp_path, "oracle", "--run", "1", "--sha", RC3, "--ref", "main")()
        assert not (tmp_path / "evidence").exists()

    def test_a_round_of_the_commit_asked_for_is_written_under_that_commit(self, tmp_path, monkeypatch, capsys):
        self.github(monkeypatch, oracle_run(headSha=RC3))
        assert main_with(monkeypatch, tmp_path, "oracle", "--run", "1", "--sha", RC3, "--ref", "main")() == 0
        printed = {
            Path(line).relative_to(tmp_path / "evidence" / RC3).as_posix() for line in capsys.readouterr().out.splitlines()
        }
        assert (tmp_path / "evidence" / RC3 / "oracle.json").exists() and "oracle-uncapped/report.json" in printed

    def test_an_incomplete_round_writes_nothing_and_exits_one(self, tmp_path, monkeypatch):
        self.github(monkeypatch, with_job(oracle_run(), "Report and gate", "failure"))
        assert main_with(monkeypatch, tmp_path, "oracle", "--run", "1")() == 1

    def test_a_gate_other_than_precise_reads_one_run(self, tmp_path, monkeypatch):
        with pytest.raises(SystemExit):
            main_with(monkeypatch, tmp_path, "oracle", "--run", "1", "--run", "2")()

    def test_precise_without_a_run_or_a_sha_is_refused(self, tmp_path, monkeypatch, capsys):
        with pytest.raises(SystemExit) as refused:
            main_with(monkeypatch, tmp_path, "precise")()
        assert refused.value.code == 2 and "precise needs --run or --sha" in capsys.readouterr().err

    def test_precise_from_a_sha_and_a_binary_writes_the_tier_reading_and_the_phrasing_without_a_run(self, tmp_path, monkeypatch):
        sha = tier_repo(tmp_path / "repo")
        binary = fake_binary(tmp_path / "diffctx", sha)
        args = ["precise", "--sha", sha, "--git-dir", str(tmp_path / "repo"), "--binary", str(binary)]
        assert main_with(monkeypatch, tmp_path, *args)() == 0
        data = json.loads((tmp_path / "evidence" / sha / "precise.json").read_text("utf-8"))
        assert (data["tier_table_sha"], data["readme_mismatch"], data["cells"]) == (sha, 0, [])
        assert (data["phrasing_checks"], data["unconditional_absences"]) == (4, 0)
        assert data["reads"]["binary"]["build"] == sha


ACCEPTED = {
    "ci": {"jobs", "failed", "unfinished", "required", "required_unpassed"},
    "identity_b": {"rc", "passed", "failed", "violations", "remainder"},
    "mutations": {"rc", "killed"},
    "scip_oracle": {"scope", "set"},
    "holdout": {"first_run", "scope", "held_out", "set"},
    "doors": {"hook_property_bash3", "hook_property_bash5", "door_parity_mismatches"},
    "channel_parity": {"channels", "mismatched"},
    "soak": {"partial_deadline", "partial_limit", "mcp_calls", "mcp_failures", "delivery_breaks", "per_repo"},
}


class TestTheJudgeReadsWhatTheCollectorWrites:
    """Each file the collector writes is judged by the real judge over the policy of `release.toml`: every field the policy
    reads is written: none of its rows says "not measured"."""

    def collected(self, name: str, tmp_path: Path) -> dict[str, Any]:
        green = FakeGithub(ci_run())
        if name == "scip_oracle":
            return as_json(written(tmp_path, "oracle", FakeGithub(oracle_run(), plan_log(), MEASURED)), "oracle.json")
        if name == "holdout":
            return as_json(written(tmp_path, "holdout", TestHoldout().github()), "holdout.json")
        if name == "mutations":
            github = FakeGithub(TestMutations().run(), artifacts=VERDICT)
            return as_json(written(tmp_path, "mutations", github), "mutations.json")
        if name == "channel_parity":
            log = (FIXTURES / "channel_parity.log").read_text("utf-8")
            github = FakeGithub(TestChannelParity().run(), TestChannelParity().logs(log))
            return as_json(written(tmp_path, "channel-parity", github), "channel_parity.json")
        if name == "soak":
            hooks = tmp_path / "hook-runs.log"
            hooks.write_text(
                "\n".join([hook_line(T0, "shown", "/r"), hook_line(T0 + 100, "shown", "/r")]) + "\n", encoding="utf-8"
            )
            mcp_log(tmp_path / "mcp", "one", mcp_row(T0 + 1, connected()), mcp_row(T0 + 2, CALL), mcp_row(T0 + 3, DONE))
            options = argparse.Namespace(log=[hooks], version=V, mcp_logs=[tmp_path / "mcp"])
            return gate.soak_files(options, SHA)["soak.json"]
        if name == "identity_b":
            green = FakeGithub(ci_run(), artifacts={"identity-report": {"identity-report.jsonl": account(matches=3, use=3)}})
        return as_json(written(tmp_path, name.replace("_", "-"), green), f"{name}.json")

    def rows(self, name: str, data: dict[str, Any]) -> dict[str, Any]:
        return {row.check: row for row in judge.judged_rows(name, POLICY[name], data, {})}

    @pytest.mark.parametrize("name", sorted(ACCEPTED))
    def test_the_judge_accepts_what_the_collector_wrote_and_leaves_no_row_unmeasured(self, name, tmp_path):
        rows = self.rows(name, self.collected(name, tmp_path))
        unmeasured = {check for check, row in rows.items() if row.verdict == judge.UNMEASURED}
        assert not unmeasured
        assert {check for check, row in rows.items() if row.verdict == judge.GREEN} >= ACCEPTED[name]

    @pytest.mark.parametrize("name", sorted(ACCEPTED))
    def test_the_judge_refuses_each_field_the_collector_wrote_once_it_is_removed(self, name, tmp_path):
        data = self.collected(name, tmp_path)
        measured = [check for check, row in self.rows(name, data).items() if row.verdict != judge.UNMEASURED]
        assert measured
        for field in measured:
            removed = {key: value for key, value in data.items() if key != field}
            assert self.rows(name, removed)[field].verdict == judge.UNMEASURED, field
