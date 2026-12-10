"""The evidence writers of the release gates, over recorded runs.

`gh` is the one thing outside our control: `FakeGithub` answers with the shapes of a finished full CI run (job list and the
log excerpts under `fixtures/gate_evidence/`, taken from the run for rc.2), a mutants verdict artifact and a blind round's
counters. Everything else, the log parsing, the verdicts and the files written, is the real code.
"""

from __future__ import annotations

import importlib.util
import json
import sys
from collections.abc import Callable
from pathlib import Path
from typing import Any

import pytest

ROOT = Path(__file__).parent.parent
FIXTURES = Path(__file__).parent / "fixtures" / "gate_evidence"
SHA = "c" * 40
MACOS = "Rust diffctx tests (macos-latest, platform)"
SHARD = "Rust diffctx tests (ubuntu-latest, {}/3)"
PYTEST = "test (ubuntu-latest, 3.12)"


def _load():
    spec = importlib.util.spec_from_file_location("gate_evidence", ROOT / "scripts" / "gate_evidence.py")
    module = importlib.util.module_from_spec(spec)
    sys.modules["gate_evidence"] = module
    spec.loader.exec_module(module)
    return module


gate = _load()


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


class FakeGithub:
    """`gh` answering from recorded material: job logs by job name, artifacts as {name: {file: content}}."""

    def __init__(self, run: dict[str, Any], logs: dict[str, str] | None = None, artifacts=None, earlier=()) -> None:
        self.runs_by_id = {run.get("databaseId", 1): run}
        self.run_json = run
        self.logs = logs if logs is not None else {name: (FIXTURES / file).read_text("utf-8") for name, file in CI_LOGS.items()}
        self.artifacts = artifacts or {}
        self.earlier = list(earlier)
        self.logs_by_job: dict[int, str] = {}
        self.downloaded: list[str] = []

    def run(self, run_id: int) -> dict[str, Any]:
        return self.runs_by_id[run_id] if run_id in self.runs_by_id else self.run_json

    def job_log(self, job_id: int) -> str:
        if job_id in self.logs_by_job:
            return self.logs_by_job[job_id]
        job = next(j for r in [self.run_json, *self.runs_by_id.values()] for j in r["jobs"] if j["databaseId"] == job_id)
        return self.logs[job["name"]]

    def artifact_names(self, run_id: int) -> list[str]:
        return list(self.artifacts)

    def download(self, run_id: int, name: str, dest: Path) -> None:
        self.downloaded.append(name)
        for relative, content in self.artifacts[name].items():
            target = dest / relative
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text(content if isinstance(content, str) else json.dumps(content), encoding="utf-8")

    def runs(self, workflow: str) -> list[dict[str, Any]]:
        return [{k: v for k, v in r.items() if k != "jobs"} for r in self.earlier]


def job(run: dict[str, Any], name: str) -> dict[str, Any]:
    return next(j for j in run["jobs"] if j["name"] == name)


def written(tmp_path: Path, gate_name: str, github: FakeGithub, run_id: int = 1) -> dict[str, Any]:
    sha, files = gate.produce(gate_name, run_id, github)
    paths = gate.written(tmp_path, sha, files)
    return {p.relative_to(tmp_path).as_posix(): p.read_text("utf-8") for p in paths}


def as_json(files: dict[str, str], name: str) -> dict[str, Any]:
    return json.loads(files[name])


class TestCi:
    def test_a_green_full_run_counts_its_jobs_and_stamps_the_head_sha(self, tmp_path):
        evidence = as_json(written(tmp_path, "ci", FakeGithub(ci_run())), "ci.json")
        assert evidence == {
            "sha": SHA,
            "run": 1,
            "run_conclusion": "success",
            "workflow": "diffctx CI",
            "jobs": 9,
            "failed": 0,
            "unfinished": 0,
            "skipped": 1,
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


class TestIdentityB:
    def test_the_identity_job_gives_its_result_line_and_the_sum_of_its_languages(self, tmp_path):
        evidence = as_json(written(tmp_path, "identity-b", FakeGithub(ci_run())), "identity_b.json")
        assert (evidence["rc"], evidence["passed"], evidence["failed"], evidence["violations"]) == (0, 17, 0, 0)
        assert evidence["cases"] == 1139 and evidence["without_account"] == 87
        assert "remainder" not in evidence, "no CI line carries the remainder: the gate must not read it as 0"

    def test_a_failed_job_has_rc_one(self, tmp_path):
        run = ci_run()
        job(run, "Identity corpus")["conclusion"] = "failure"
        assert as_json(written(tmp_path, "identity-b", FakeGithub(run)), "identity_b.json")["rc"] == 1

    def test_a_log_without_the_result_or_the_tallies_leaves_those_fields_out(self, tmp_path):
        logs = {"Identity corpus": "Identity corpus\tUNKNOWN STEP\t2026-12-03T00:00:00.0000000Z nothing printed\n"}
        evidence = as_json(written(tmp_path, "identity-b", FakeGithub(ci_run(), logs)), "identity_b.json")
        assert set(evidence) == {"sha", "run", "rc"}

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
        assert set(evidence) == {"sha", "run", "rc"} and evidence["rc"] == 1

    def test_a_run_with_no_verdict_job_writes_a_file_with_the_sha_only(self, tmp_path):
        evidence = as_json(written(tmp_path, "mutations", FakeGithub({"headSha": SHA, "jobs": []})), "mutations.json")
        assert set(evidence) == {"sha", "run"}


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


def oracle_run(created: str = "2026-12-03T14:00:00Z", run_id: int = 1) -> dict[str, Any]:
    return {
        "databaseId": run_id,
        "headSha": SHA,
        "createdAt": created,
        "conclusion": "success",
        "jobs": [{"databaseId": 5, "name": "Plan", "conclusion": "success", "status": "completed"}],
    }


def verdict(status: str = "pass") -> list[dict[str, Any]]:
    return [{"gate": "safety.false_fold", "status": status, "source": "go", "value": 0, "limit": "== 0", "detail": ""}]


MEASURED = {
    "oracle-report-full": {
        f"{label}/report.json": {"verdict": verdict(), "silent_loss": {"answers": 3}} for label in ("default", "uncapped")
    }
}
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
        ]
        assert files["oracle-default/sha"] == SHA + "\n"
        assert as_json(files, "oracle-uncapped/report.json")["verdict"] == verdict()

    def test_a_blind_round_is_not_an_oracle_reading(self, tmp_path):
        with pytest.raises(SystemExit, match="blind"):
            written(tmp_path, "oracle", FakeGithub(oracle_run(), plan_log("seeds/seed-3.toml"), BLIND_REPORT))

    def test_an_index_only_round_measured_nothing(self, tmp_path):
        with pytest.raises(SystemExit, match="measured nothing"):
            written(tmp_path, "oracle", FakeGithub(oracle_run(), plan_log(index_only="true"), MEASURED))

    def test_a_run_with_no_report_artifact_writes_nothing(self, tmp_path):
        assert written(tmp_path, "oracle", FakeGithub(oracle_run(), plan_log())) == {}


class TestHoldout:
    def earlier(
        self, run_id: int, created: str, corpus: str, conclusion: str = "success", index_only: str = ""
    ) -> dict[str, Any]:
        run = oracle_run(created, run_id)
        run["conclusion"] = conclusion
        run["jobs"][0]["databaseId"] = run_id * 10
        run["plan"] = plan_log(corpus, index_only)["Plan"]
        return run

    def github(self, earlier=()) -> FakeGithub:
        github = FakeGithub(oracle_run(), plan_log("seeds/seed-3.toml"), BLIND_REPORT, earlier=earlier)
        for run in earlier:
            github.runs_by_id[run["databaseId"]] = run
            github.logs_by_job[run["jobs"][0]["databaseId"]] = run["plan"]
        return github

    def test_a_blind_round_gives_the_counters_verdict_per_budget_and_the_set(self, tmp_path):
        files = written(tmp_path, "holdout", self.github())
        assert as_json(files, "holdout-default/report.json")["verdict"] == verdict()
        assert files["holdout-uncapped/sha"] == SHA + "\n"
        assert as_json(files, "holdout.json") == {"sha": SHA, "set": "seed-3", "first_run": True, "run": 1}

    def test_a_blind_round_downloads_the_joined_report_only(self, tmp_path):
        github = self.github()
        written(tmp_path, "holdout", github)
        assert github.downloaded == ["oracle-report-full"]

    def test_an_earlier_success_of_the_same_corpus_makes_it_not_the_first_run(self, tmp_path):
        files = written(tmp_path, "holdout", self.github([self.earlier(2, "2026-12-03T13:00:00Z", "seeds/seed-3.toml")]))
        assert as_json(files, "holdout.json")["first_run"] is False

    @pytest.mark.parametrize(
        "earlier",
        [
            pytest.param(("2026-12-03T13:00:00Z", "seeds/seed-4.toml", "success", ""), id="another-corpus"),
            pytest.param(("2026-12-03T13:00:00Z", "seeds/seed-3.toml", "failure", ""), id="failed"),
            pytest.param(("2026-12-03T13:00:00Z", "seeds/seed-3.toml", "success", "true"), id="indexes-only"),
            pytest.param(("2026-12-03T15:00:00Z", "seeds/seed-3.toml", "success", ""), id="later"),
        ],
    )
    def test_only_an_earlier_measuring_success_of_this_corpus_spends_it(self, tmp_path, earlier):
        files = written(tmp_path, "holdout", self.github([self.earlier(2, *earlier)]))
        assert as_json(files, "holdout.json")["first_run"] is True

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
        second = oracle_run(run_id=2) | {"headSha": second_sha}
        second["jobs"][0]["databaseId"] = 20
        github.runs_by_id[2] = second
        github.logs_by_job[20] = plan_log("seeds/seed-8.toml")["Plan"]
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

    def test_rounds_of_two_commits_are_not_joined(self, tmp_path):
        with pytest.raises(SystemExit, match="more than one commit"):
            self.evidence(tmp_path, self.github(second_sha="f" * 40))


HOME = Path("/home/u")


NOT_REVIEWS = {"no-trigger", "recorded", "seen", "reminder", "no-landing", "error:launch-127"}


def hook_line(ts: int, outcome: str, repo: str, version: str = "2.0.0-rc.2+source", verb: str = "commit") -> str:
    """One log line as the hook writes it: the review flag and the stop reason are decided with the outcome."""
    review = "0" if outcome in NOT_REVIEWS else "1"
    stop = "deadline" if outcome in {"partial", "timeout"} else "-"
    return f"{ts} sess-1 PostToolUse {verb} - {outcome} 120ms {repo} call=toolu_x roots=- review={review} stop={stop} {version}"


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
        assert soak["per_repo"][0] == {"repo": f"{HOME}/apps/web", "reviews": 9, "partial_deadline": 1}

    def test_only_the_requested_version_is_read_and_an_old_pin_is_not(self, tmp_path):
        lines = [hook_line(1796112000, "shown", "/r"), hook_line(1796112001, "shown", "/r", "2.0.0-rc.1+source")]
        lines += [hook_line(1796112002, "shown", "/r", "2.0.0-rc.20+source"), hook_line(1796112003, "shown", "/r", "2.0.0-rc.2")]
        assert [f["ts"] for f in self.fires(lines, tmp_path)] == [1796112000, 1796112003]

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

    def test_a_log_with_no_review_has_no_share(self, tmp_path):
        soak = gate.soak(self.fires([hook_line(1796112000, "no-trigger", "-")], tmp_path), HOME)
        assert soak["reviews"] == 0 and "partial_deadline_share" not in soak and soak["per_repo"] == []

    def test_the_flags_decide_not_the_outcome_name(self, tmp_path):
        base = 1796112000
        flagged = f"{base} s PostToolUse commit - empty 5ms /r call=c roots=- review=1 stop=limit 2.0.0-rc.2+source"
        withheld = f"{base} s PostToolUse commit - shown 5ms /r call=c roots=- review=1 stop=withheld 2.0.0-rc.2+source"
        deadline = f"{base} s PostToolUse commit - a-new-outcome 5ms /r call=c roots=- review=1 stop=deadline 2.0.0-rc.2+source"
        unflagged = f"{base} s PostToolUse commit - shown 5ms /r call=c roots=- 2.0.0-rc.2+source"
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
        assert main_with(monkeypatch, tmp_path, "soak", "--log", str(log), "--version", "2.0.0-rc.2", "--sha", SHA)() == 0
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
